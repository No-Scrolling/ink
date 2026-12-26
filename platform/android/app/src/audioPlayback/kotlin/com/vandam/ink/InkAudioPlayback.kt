package com.vandam.ink

import android.app.Activity
import android.media.MediaCodecList
import android.os.Handler
import android.os.Looper
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

internal fun createAudioPlayback(
    activity: Activity,
    updateController: (Long, String) -> Unit,
    bundle: InkBundle,
    clock: PlaybackClock,
): AudioPlayback = InkAudioPlayback(activity, updateController, bundle, clock)

private val warmed = AtomicBoolean(false)

private class InkAudioPlayback(
    private val activity: Activity,
    private val updateController: (Long, String) -> Unit,
    private val bundle: InkBundle,
    private val clock: PlaybackClock,
) : AudioPlayback {
    private val sessions = mutableMapOf<String, AudioSessionPlayback>()
    private val controllers = mutableMapOf<Long, String>()

    // The first look at the decoders is slow, so it happens before anything plays.
    override fun warm() {
        if (warmed.compareAndSet(false, true)) thread(name = "InkAudioCodecs", isDaemon = true) {
            MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
        }
    }

    override fun activate(controller: Long, config: String): NativeResult {
        warm()
        val values = runCatching { JSONObject(config) }.getOrNull()
            ?: return protocol("Invalid audio configuration")
        val name = values.optString("session", "main")
        val mode = values.optString("playback", "attached")
        val usage = values.optString("usage", "music")
        if (AudioUsage.entries.none { it.value == usage }) return protocol("Audio usage must be music, speech or alarm")
        val startupBuffer = values.optInt("startupBuffer", 1000)
        val preloadNext = values.optLong("preloadNext", 0)
        if (startupBuffer !in 0..30_000) return protocol("Invalid audio startup buffer")
        if (preloadNext !in 0..30_000) return protocol("Invalid audio preload duration")
        if (!Regex("[A-Za-z0-9._-]{1,64}").matches(name)) return protocol("Invalid audio session name")
        val options = AudioSessionOptions(AudioUsage.from(usage), values.optBoolean("cache", false), preloadNext, startupBuffer)
        val detached = mode == "detached"
        var entry = sessions[name]
        if (entry != null && (entry.detached != detached || entry.options != options)) {
            return protocol("Audio session options must agree")
        }
        if (entry == null) {
            if (sessions.size >= 8) {
                return NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Too many audio sessions", false)
            }
            val session = if (detached) {
                InkAudioService.session(activity, name, options)
                    ?: return NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Detached playback is unavailable", false)
            } else AudioSession(activity, name, options, detached = false)
            entry = AudioSessionPlayback(activity, updateController, bundle, clock, session, detached)
            sessions[name] = entry
        }
        controllers[controller] = name
        entry.activate(controller)
        return NativeResult.Success("")
    }

    override fun execute(controller: Long, operation: String, payload: String, complete: NativeResultHandler) {
        val playback = sessions[controllers[controller]]
        if (playback == null) complete(protocol("Audio player is not active"))
        else complete(playback.execute(controller, operation, payload))
    }

    override fun reportFailure(controller: Long, kind: String, message: String, retryable: Boolean) {
        sessions[controllers[controller]]?.reportFailure(AudioFailure(kind, message, retryable))
    }

    override fun deactivate(controller: Long) {
        val name = controllers.remove(controller) ?: return
        sessions[name]?.deactivate(controller)
        if (name !in controllers.values) sessions.remove(name)?.release()
    }

    override fun pause() = sessions.values.forEach { it.pause() }

    override fun stop() {
        controllers.keys.toList().forEach(::deactivate)
    }

    private fun protocol(message: String) = NativeResult.Failure(NativeErrorKind.PROTOCOL, message, false)
}

private const val PROGRESS_INTERVAL_MS = 250L

/** What this activity's controllers see of a session. */
private class AudioSessionPlayback(
    private val activity: Activity,
    private val updateController: (Long, String) -> Unit,
    private val bundle: InkBundle,
    private val clock: PlaybackClock,
    private val session: AudioSession,
    val detached: Boolean,
) {
    val options = session.options
    private val player = session.player
    private val handler = Handler(Looper.getMainLooper())
    private val controllers = mutableSetOf<Long>()
    private var queue = player.queue
    private var queueRevision = 0
    private val sentQueueRevisions = mutableMapOf<Long, Int>()
    private var publishScheduled = false
    private val publishScheduledState = Runnable { publishNow() }
    private var failure: AudioFailure? = null
    private var playerFailed = false
    private val progress: Runnable = object : Runnable {
        override fun run() {
            updateClocks()
            if (player.playing) handler.postDelayed(this, PROGRESS_INTERVAL_MS)
        }
    }
    private var progressing = false
    private val unobserve = player.observe {
        if (playerFailed && player.failure == null) failure = null
        playerFailed = player.failure != null
        if (player.playing != progressing) {
            progressing = player.playing
            handler.removeCallbacks(progress)
            if (progressing) handler.post(progress)
        }
        publish()
    }

    init {
        if (detached) InkAudioService.attach(activity, 1)
        progressing = player.playing
        if (progressing) handler.postDelayed(progress, PROGRESS_INTERVAL_MS)
    }

    fun activate(controller: Long) {
        if (controllers.add(controller)) publishNow()
    }

    fun deactivate(controller: Long) {
        if (!controllers.remove(controller)) return
        sentQueueRevisions.remove(controller)
        clock.removePlaybackClock(-controller)
    }

    fun release() {
        unobserve()
        handler.removeCallbacks(progress)
        handler.removeCallbacks(publishScheduledState)
        if (detached) InkAudioService.attach(activity, -1) else session.release()
    }

    fun pause() {
        if (!detached) {
            player.pause()
            publish()
        }
    }

    fun reportFailure(reported: AudioFailure) {
        failure = reported
        publish()
    }

    fun execute(controller: Long, operation: String, payload: String): NativeResult {
        if (controller !in controllers) return NativeResult.Failure(NativeErrorKind.PROTOCOL, "Audio player is not active", false)
        val editing = operation in QUEUE_OPERATIONS
        return try {
            val body = JSONObject(payload.ifEmpty { "{}" })
            if (operation == "getState") {
                refreshQueue()
                return NativeResult.Success(snapshot().put("queue", queueJson()).toString())
            }
            if (editing) edit(controller, operation, body) else command(controller, operation, body)
            publishNow()
            NativeResult.Success("")
        } catch (error: Exception) {
            val message = error.message ?: "Audio playback failed"
            if (editing) {
                publishNow()
                return NativeResult.Failure(NativeErrorKind.PROTOCOL, message, false)
            }
            failure = AudioFailure("unexpected", message, false)
            publishNow()
            NativeResult.Failure(NativeErrorKind.UNEXPECTED, message, false)
        }
    }

    private fun command(controller: Long, operation: String, body: JSONObject) {
        when (operation) {
            "play" -> {
                body.optJSONObject("item")?.let { setQueue(listOf(audioItem(activity, bundle, it)), 0) }
                player.play()
            }
            "prepare" -> player.prepare()
            "setQueue" -> {
                val items = items(body)
                setQueue(items, body.optInt("startIndex"), body.optLong("startPosition", 0), body.optBoolean("prepare", true))
                sent(controller, items)
            }
            "pause" -> player.pause()
            "toggle" -> if (player.going) player.pause() else player.play()
            "stop" -> {
                failure = null
                player.clear()
            }
            "seekTo" -> {
                player.seekTo(body.getDouble("value").toLong().coerceAtLeast(0))
                player.prepare()
            }
            "seekBy" -> player.seekBy(body.getLong("value"))
            "skipBack" -> player.seekBy(-AUDIO_SEEK_INCREMENT_MS)
            "skipForward" -> player.seekBy(AUDIO_SEEK_INCREMENT_MS)
            "setShuffle" -> player.setShuffle(body.getBoolean("value"))
            "setRepeat" -> {
                val value = body.getString("value")
                player.setRepeat(requireNotNull(AudioRepeat.entries.firstOrNull { it.value == value }) { "Invalid repeat mode" })
            }
            "setSkipSilence" -> player.setSkipSilence(body.getBoolean("value"))
            "setVoiceBoost" -> player.setVoiceBoost(body.getBoolean("value"))
            "setSpeed" -> {
                val speed = body.getDouble("value").toFloat()
                require(speed in 0.25f..4f) { "Playback speed must be between 0.25 and 4" }
                player.setSpeed(speed)
            }
            "setVolume" -> {
                val volume = body.getDouble("value").toFloat()
                require(volume in 0f..1f) { "Playback volume must be between 0 and 1" }
                player.setVolume(volume)
            }
            "replaceSource" -> replaceSource(body)
            else -> error("Unknown audio player operation: $operation")
        }
    }

    private fun edit(controller: Long, operation: String, body: JSONObject) {
        fun item() = audioItem(activity, bundle, requireNotNull(body.optJSONObject("item")) { "Audio queue edit requires an item" })
        fun position(field: String): Int {
            val value = body.getDouble(field)
            require(value.isFinite() && value >= 0 && value <= Int.MAX_VALUE && value % 1 == 0.0) { "Audio queue index must be a non-negative integer" }
            return value.toInt()
        }
        when (operation) {
            "next" -> player.next()
            "previous" -> if (body.optBoolean("restart")) player.previous() else player.previousItem()
            "playItem" -> player.playAt(player.indexOf(body.getString("id")))
            "add" -> player.add(items(body), when {
                !body.has("at") -> player.queue.size
                body.opt("at") == "next" -> if (player.queue.isEmpty()) 0 else player.index + 1
                else -> position("at")
            })
            "updateQueue" -> {
                val items = items(body)
                require(items.isNotEmpty()) { "Audio queues cannot be empty" }
                player.updateQueue(items)
                sent(controller, items)
            }
            "remove" -> player.remove(body.getString("id"))
            "move" -> player.move(body.getString("id"), position("index"))
            "replace" -> player.replace(body.getString("id"), item())
        }
    }

    private fun setQueue(items: List<AudioItem>, start: Int, positionMs: Long = 0, prepare: Boolean = true) {
        require(items.isNotEmpty()) { "Audio queues cannot be empty" }
        require(positionMs >= 0) { "Start position must be non-negative" }
        require(start in items.indices) { "Start index must reference an audio item" }
        require(items.mapTo(HashSet(items.size)) { it.id }.size == items.size) { "Audio queue item IDs must be unique" }
        failure = null
        if (!prepare) {
            player.pause()
            player.stop()
        }
        player.setQueue(items, start, positionMs)
        if (prepare) player.prepare()
    }

    private fun items(body: JSONObject) = AudioItem.list(body.getJSONArray("items")) { audioSourceUri(activity, it, bundle::audioUri) }

    /** The sender keeps the items it sent, so it learns only the revision, even for an identical queue. */
    private fun sent(controller: Long, items: List<AudioItem>) {
        queue = items
        queueRevision++
        sentQueueRevisions[controller] = queueRevision
    }

    private fun replaceSource(body: JSONObject) {
        require(!body.has("position") || !body.has("offset")) { "Choose a position or an offset" }
        val current = requireNotNull(player.current) { "No current audio item" }
        require(current.id == body.getString("id")) { "The current audio item has changed" }
        val duration = player.durationMs
        val position = if (body.has("position")) body.getDouble("position").also {
            require(it.isFinite() && it >= 0) { "Audio position must be non-negative milliseconds" }
        }.toLong() else player.positionMs + body.optLong("offset", 0)
        val src = body.getString("src")
        val replacement = current.copy(src = src, duration = duration.takeIf { it > 0 },
            uri = audioSourceUri(activity, src, bundle::audioUri))
        player.replaceSource(replacement, position.coerceIn(0, duration.takeIf { it > 0 } ?: Long.MAX_VALUE),
            body.optBoolean("prepare", true))
    }

    private fun updateClocks() {
        val duration = player.durationMs
        controllers.forEach { clock.updatePlaybackClock(-it, player.positionMs, duration, player.playing, player.speed) }
    }

    // Changes arrive in bursts, so they share one update per main-looper turn.
    private fun publish() {
        if (controllers.isEmpty() || publishScheduled) return
        publishScheduled = true
        handler.post(publishScheduledState)
    }

    private fun refreshQueue() {
        if (player.queue === queue) return
        if (player.queue != queue) queueRevision++
        queue = player.queue
    }

    // Commands publish before completing, so JavaScript sees their state when the promise resolves.
    private fun publishNow() {
        handler.removeCallbacks(publishScheduledState)
        publishScheduled = false
        if (controllers.isEmpty()) return
        refreshQueue()
        updateClocks()
        val state = snapshot()
        val encoded = state.toString()
        val queued = if (controllers.all { sentQueueRevisions[it] == queueRevision }) null
            else state.put("queue", queueJson()).toString()
        controllers.forEach { controller ->
            val sent = sentQueueRevisions.put(controller, queueRevision) == queueRevision
            updateController(controller, queued.takeUnless { sent } ?: encoded)
        }
    }

    private fun queueJson() = JSONArray().apply { queue.forEach { put(it.json()) } }

    private fun snapshot(): JSONObject {
        val item = player.current
        val error = failure ?: player.failure
        return JSONObject()
            .put("ready", true)
            .put("status", when {
                error != null -> "error"
                item == null -> "idle"
                player.state == AudioState.BUFFERING -> "loading"
                player.state == AudioState.ENDED -> "ended"
                player.playing -> "playing"
                else -> "paused"
            })
            .put("loading", player.state == AudioState.BUFFERING && !player.prepared)
            .put("playWhenReady", player.playWhenReady && player.state != AudioState.ENDED)
            .put("id", item?.id.orEmpty())
            .put("src", item?.src.orEmpty())
            .put("title", item?.title.orEmpty())
            .put("artist", item?.artist.orEmpty())
            .put("album", item?.album.orEmpty())
            .put("artwork", item?.artwork.orEmpty())
            .put("usage", item?.usage?.value)
            .put("index", if (item == null) -1 else player.index)
            .put("queueRevision", queueRevision)
            .put("positionMs", player.positionMs)
            .put("durationMs", player.durationMs)
            .put("bufferedMs", player.bufferedMs)
            .put("speed", player.speed)
            .put("volume", player.volume)
            .put("streamTitle", player.streamTitle)
            .put("shuffle", player.shuffle)
            .put("repeat", player.repeat.value)
            .put("silenceSavedMs", player.effects.silenceSavedMs)
            .put("voiceBoost", player.effects.voiceBoost)
            .put("skipSilence", player.skipSilence)
            .put("error", inkError(error?.kind ?: "unexpected", error?.message.orEmpty(), error?.retryable ?: false))
    }

    private companion object {
        private val QUEUE_OPERATIONS = setOf("add", "updateQueue", "remove", "move", "replace", "playItem", "next", "previous")
    }
}
