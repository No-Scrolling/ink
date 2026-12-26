package com.vandam.ink

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.PowerManager

internal enum class AudioState { IDLE, BUFFERING, READY, ENDED }

// The order is saved with queues.
internal enum class AudioRepeat(val value: String) { OFF("off"), TRACK("track"), QUEUE("queue") }

internal const val AUDIO_STATE = 1
internal const val AUDIO_QUEUE = 2

private const val RESTART_AFTER_MS = 3_000L
private const val DUCKED = 0.2f
/** Longer than a source takes to run out of retries. */
private const val AWAKE_MS = 2 * 60_000L

/**
 * The queue and what plays it, on the main thread. Every change ends with the observers being told
 * what moved, once.
 */
internal class AudioPlayer(
    private val context: Context,
    private val name: String,
    private val sessionUsage: AudioUsage,
    private val cache: Boolean,
    preloadNextMs: Long,
    startupBufferMs: Int,
    val effects: AudioEffects,
) : AudioEngineEvents {
    private val handler = Handler(Looper.getMainLooper())
    private val engine = AudioEngine(context, effects, startupBufferMs * 1000L, preloadNextMs * 1000, this)
    private val observers = mutableListOf<(Int) -> Unit>()
    private var changes = 0
    private var changing = 0

    var queue: List<AudioItem> = emptyList()
        private set
    var index = 0
        private set
    var state = AudioState.IDLE
        private set
    var playWhenReady = false
        private set
    var failure: AudioFailure? = null
        private set
    var speed = 1f
        private set
    /** Of this player alone, from 0 to 1. */
    var volume = 1f
        private set
    private var ducked = false
    /** What a radio stream last said that it plays, and in which load. */
    private var announced: Pair<Int, String>? = null
    var shuffle = false
        private set
    var repeat = AudioRepeat.OFF
        private set
    var skipSilence = false
        private set
    /** Whether this item has been ready since it became current. */
    var prepared = false
        private set
    var released = false
        private set
    /** The shuffled order, made when first needed. */
    private var order: MutableList<AudioItem>? = null

    private var serial = 0
    private var spec: AudioSpec? = null
    private var following: Pair<AudioSpec, AudioItem>? = null
    /** Where to start when nothing is loaded. */
    private var resumeMs = 0L
    private var sourceDurationMs = 0L
    /** Reads the start of a network source, where its tags are. */
    var head: () -> ByteArray? = { null }
        private set

    private val manager = context.getSystemService(AudioManager::class.java)
    private var focus: AudioFocusRequest? = null
    private var focusUsage: AudioUsage? = null
    private var suppressed = false
    /** Held until there is sound: from then on the system keeps the phone awake by itself. */
    private val awake = context.getSystemService(PowerManager::class.java)
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "ink:audio").apply { setReferenceCounted(false) }
    private var awakeFor: AudioSpec? = null
    private var noisy = false
    private val becomingNoisy = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = pause()
    }

    val current: AudioItem? get() = queue.getOrNull(index)
    val usage get() = usageOf(current)
    val streamTitle get() = announced?.takeIf { it.first == spec?.serial }?.second?.ifEmpty { null }
    val playing get() = playWhenReady && state == AudioState.READY && !suppressed
    /** Whether a button which plays and pauses would pause. Playback which waits for another app's sound can be asked for again. */
    val going get() = playWhenReady && !suppressed && state != AudioState.ENDED

    val durationMs get() = sourceDurationMs.takeIf { it > 0 } ?: current?.duration ?: 0

    val positionMs: Long get() {
        val loaded = spec ?: return resumeMs
        if (state == AudioState.ENDED && sourceDurationMs > 0) return sourceDurationMs
        return engine.positionUs(loaded.serial)?.let { it / 1000 } ?: resumeMs
    }

    val bufferedMs: Long get() = spec?.let { engine.bufferedUs(it.serial) }?.let { it / 1000 } ?: positionMs

    init {
        players += this
    }

    fun observe(observer: (Int) -> Unit): () -> Unit {
        observers += observer
        return { observers -= observer }
    }

    /** Runs [action] and then reports everything it changed at once. */
    private fun <T> change(flags: Int = AUDIO_STATE, action: () -> T): T {
        changing++
        try {
            return action()
        } finally {
            changes = changes or flags
            if (--changing == 0) {
                follow()
                update()
                val reported = changes
                changes = 0
                if (!released) observers.toList().forEach { it(reported) }
            }
        }
    }

    // Where the queue goes.

    private fun ordered(): List<AudioItem> =
        if (!shuffle) queue else order ?: queue.shuffled().toMutableList().also { order = it }

    private fun adjacent(step: Int, wrap: Boolean): Int? {
        val items = ordered()
        val item = current ?: return null
        var at = (if (shuffle) items.indexOf(item) else index) + step
        if (at !in items.indices) {
            if (!wrap) return null
            at = Math.floorMod(at, items.size)
        }
        return if (shuffle) queue.indexOf(items[at]) else at
    }

    private val nextIndex get() = adjacent(1, repeat == AudioRepeat.QUEUE)
    private val previousIndex get() = adjacent(-1, repeat == AudioRepeat.QUEUE)
    val hasNext get() = nextIndex != null
    val hasPrevious get() = previousIndex != null

    // Loading.

    /** An alarm stays one whatever it plays. */
    private fun usageOf(item: AudioItem?) = item?.usage?.takeIf { sessionUsage != AudioUsage.ALARM } ?: sessionUsage

    private fun specFor(item: AudioItem) =
        AudioSpec(++serial, item.uri, if (cache && item.uri.scheme != "ink-source") "$name:${item.id}" else null, usageOf(item))

    private fun AudioSpec.plays(item: AudioItem) =
        uri == item.uri && usage == usageOf(item)

    /** Loads the current item from [positionMs]. */
    private fun load(positionMs: Long) {
        val item = current ?: return
        val loaded = spec?.takeIf { it.plays(item) }
            // A skip to the next item takes over what was loaded for it.
            ?: (following?.takeIf { it.second.id == item.id && it.first.plays(item) }?.first ?: specFor(item)).also {
                sourceDurationMs = 0
                prepared = false
                head = { null }
            }
        if (following != null && following?.first !== loaded) engine.next(null)
        spec = loaded
        following = null
        resumeMs = positionMs
        failure = null
        state = AudioState.BUFFERING
        engine.load(loaded, positionMs * 1000)
    }

    private fun unload(position: Long) {
        resumeMs = position
        spec = null
        following = null
        state = AudioState.IDLE
        engine.stop()
    }

    /** Tells the engine what comes after the current item. */
    private fun follow() {
        // An ended player stays ended until it is told to seek or play.
        if (spec == null || state == AudioState.ENDED) return
        val item = when {
            repeat == AudioRepeat.TRACK -> current
            else -> nextIndex?.let(queue::get)
        }
        val waiting = following
        if (item == null) {
            following = null
            if (waiting != null) engine.next(null)
        } else if (waiting == null || waiting.second.id != item.id || !waiting.first.plays(item)) {
            val next = specFor(item)
            following = next to item
            engine.next(next)
        }
    }

    /** Focus, the noisy receiver, staying awake and whether sound should move follow the state. */
    private fun update() {
        if (released) return
        val alarm = sessionUsage == AudioUsage.ALARM
        if (playWhenReady && state != AudioState.IDLE && !(alarm && state == AudioState.ENDED)) {
            if (focus == null || focusUsage != usage) requestFocus()
        } else if (alarm) abandonFocus() // Music goes on after an alarm.
        val wanted = playWhenReady && !suppressed && spec != null
        engine.play(wanted)
        effects.countSavings = playWhenReady
        engine.skipSilence(skipSilence)
        engine.speed(speed)
        engine.volume(if (ducked) volume * DUCKED else volume)
        // An alarm goes on through the speaker when headphones are taken out.
        val listen = playWhenReady && !alarm
        if (listen != noisy) {
            noisy = listen
            if (noisy) context.registerReceiver(becomingNoisy, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
                Context.RECEIVER_NOT_EXPORTED)
            else context.unregisterReceiver(becomingNoisy)
        }
        val loading = spec.takeIf { going && state == AudioState.BUFFERING }
        if (loading != awakeFor) {
            awakeFor = loading
            if (loading == null) awake.release() else awake.acquire(AWAKE_MS)
        }
    }

    private fun requestFocus() {
        abandonFocus()
        val request = AudioFocusRequest.Builder(
            if (usage == AudioUsage.ALARM) AudioManager.AUDIOFOCUS_GAIN_TRANSIENT else AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(usage.attributes())
            // Speech pauses where music is lowered.
            .setWillPauseWhenDucked(usage == AudioUsage.SPEECH)
            .setAcceptsDelayedFocusGain(true)
            .setOnAudioFocusChangeListener({ onFocus(it) }, handler)
            .build()
        focus = request
        focusUsage = usage
        when (manager.requestAudioFocus(request)) {
            AudioManager.AUDIOFOCUS_REQUEST_GRANTED -> suppressed = false
            AudioManager.AUDIOFOCUS_REQUEST_DELAYED -> suppressed = true
            else -> playWhenReady = false
        }
    }

    private fun abandonFocus() {
        focus?.let { manager.abandonAudioFocusRequest(it) }
        focus = null
        suppressed = false
        ducked = false
    }

    internal fun onFocus(change: Int) {
        if (released || focus == null) return
        change {
            when (change) {
                AudioManager.AUDIOFOCUS_GAIN -> {
                    suppressed = false
                    ducked = false
                }
                AudioManager.AUDIOFOCUS_LOSS -> {
                    playWhenReady = false
                    abandonFocus()
                }
                AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> suppressed = true
                AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK ->
                    if (usage == AudioUsage.SPEECH) suppressed = true else ducked = true
            }
        }
    }

    // Commands.

    fun setQueue(items: List<AudioItem>, start: Int, positionMs: Long) = change(AUDIO_STATE or AUDIO_QUEUE) {
        queue = items
        order = null
        index = start
        failure = null
        resumeMs = positionMs
        spec = null
        if (items.isEmpty()) unload(0) else if (state != AudioState.IDLE) load(positionMs)
    }

    fun prepare() = change {
        if (queue.isNotEmpty() && state == AudioState.IDLE) load(resumeMs)
    }

    /** Prepares, and lets the current item play once it can. */
    fun play() = change {
        if (queue.isEmpty()) return@change
        if (state == AudioState.ENDED || durationMs > 0 && positionMs >= durationMs) seek(index, 0)
        if (state == AudioState.IDLE) load(resumeMs)
        players.forEach { if (it !== this) it.pause() }
        if (!playWhenReady || suppressed) {
            playWhenReady = true
            if (focus != null) requestFocus()
        }
    }

    fun pause() {
        if (released || !playWhenReady) return
        change {
            resumeMs = positionMs
            playWhenReady = false
        }
    }

    /** Stops loading and keeps the queue and position. */
    fun stop() = change {
        unload(positionMs)
        failure = null
        abandonFocus()
    }

    fun clear() = change(AUDIO_STATE or AUDIO_QUEUE) {
        playWhenReady = false
        failure = null
        abandonFocus()
        queue = emptyList()
        order = null
        index = 0
        sourceDurationMs = 0
        unload(0)
    }

    private fun seek(to: Int, positionMs: Long) {
        if (to != index) {
            index = to
            spec = null
        }
        if (state == AudioState.IDLE) {
            resumeMs = positionMs
            spec = null
        } else load(positionMs)
    }

    fun seekTo(positionMs: Long) = change {
        val end = sourceDurationMs.takeIf { it > 0 } ?: Long.MAX_VALUE
        if (queue.isNotEmpty()) seek(index, positionMs.coerceIn(0, end))
    }

    fun seekBy(deltaMs: Long) = change {
        val end = durationMs.takeIf { it > 0 } ?: Long.MAX_VALUE
        if (queue.isNotEmpty()) seek(index, (positionMs + deltaMs).coerceIn(0, end))
    }

    // Skips start playback. Where there is nowhere to go, nothing changes.

    private fun skip(to: Int, positionMs: Long = 0) = change {
        seek(to, positionMs)
        play()
    }

    /** The next item, from the app. */
    fun next() {
        nextIndex?.let { skip(it) }
    }

    /** The previous item, whatever the position. */
    fun previousItem() {
        previousIndex?.let { skip(it) }
    }

    /** As lock screens and headsets go back: to the start of this item first, once it has played a while. */
    fun previous() {
        if (queue.isEmpty()) return
        val previous = previousIndex
        if (previous != null && positionMs <= RESTART_AFTER_MS) skip(previous) else skip(index)
    }

    fun playAt(at: Int) = change {
        if (at != index) seek(at, 0)
        play()
    }

    /** A queue position chosen from a media controller, which does not start playback. */
    fun select(at: Int) = change {
        if (at in queue.indices) seek(at, 0)
    }

    fun setShuffle(value: Boolean) = change {
        if (shuffle != value) order = null
        shuffle = value
    }

    fun setRepeat(value: AudioRepeat) = change { repeat = value }

    fun setSpeed(value: Float) = change { speed = value }

    fun setVolume(value: Float) = change { volume = value }

    fun setSkipSilence(value: Boolean) = change { skipSilence = value }

    fun setVoiceBoost(value: Boolean) = change {
        effects.setVoiceBoost(value)
        engine.voiceBoostChanged()
    }

    private fun requireIndex(id: String): Int = queue.indexOfFirst { it.id == id }
        .takeIf { it >= 0 } ?: error("Audio item is not in the queue: $id")

    fun indexOf(id: String) = requireIndex(id)

    /** The items that come after the current one. */
    private fun upcoming(): List<AudioItem> {
        val items = ordered()
        val at = if (shuffle) items.indexOf(current) else index
        return items.drop(at + 1) + if (repeat == AudioRepeat.QUEUE) items.take(at) else emptyList()
    }

    /**
     * Takes [items] as the queue. The current item becomes [now] and plays on if that has the same source. If it is
     * null, the first item left of those that came next takes its place, or playback stops.
     */
    private fun edit(items: List<AudioItem>, now: AudioItem?) {
        val byId = items.associateByTo(HashMap(items.size)) { it.id }
        require(byId.size == items.size) { "Audio queue item IDs must be unique" }
        val old = current
        val position = positionMs
        val failed = failure != null
        val next = now ?: if (old == null) null else upcoming().firstNotNullOfOrNull { byId[it.id] }
        order = order?.let { held ->
            val kept = held.mapNotNullTo(ArrayList(items.size)) { byId.remove(it.id) }
            byId.values.forEach { kept.add((0..kept.size).random(), it) }
            kept
        }
        queue = items
        index = (next ?: ordered().firstOrNull())?.let(items::indexOf) ?: 0
        if (old == null) return
        if (now?.uri == old.uri) {
            if (spec?.plays(now) == false) {
                spec = null
                load(position)
            }
            return
        }
        spec = null
        resumeMs = 0
        failure = null
        if (next == null) {
            playWhenReady = false
            unload(0)
            abandonFocus()
            return
        }
        if (now != null && state == AudioState.ENDED) playWhenReady = false
        if (state != AudioState.IDLE || failed) load(0)
    }

    fun add(items: List<AudioItem>, at: Int) = change(AUDIO_STATE or AUDIO_QUEUE) {
        require(at in 0..queue.size) { "Audio insertion index must be within the queue" }
        edit(queue.toMutableList().apply { addAll(at, items) }, current)
    }

    fun remove(id: String) = change(AUDIO_STATE or AUDIO_QUEUE) {
        val at = requireIndex(id)
        edit(queue.filterIndexed { item, _ -> item != at }, current.takeIf { at != index })
    }

    fun move(id: String, to: Int) = change(AUDIO_STATE or AUDIO_QUEUE) {
        val at = requireIndex(id)
        require(to in queue.indices) { "Audio destination index must be within the queue" }
        edit(queue.toMutableList().apply { add(to, removeAt(at)) }, current)
    }

    fun replace(id: String, item: AudioItem) = change(AUDIO_STATE or AUDIO_QUEUE) {
        val at = requireIndex(id)
        val items = queue.toMutableList().apply { set(at, item) }
        require(items.none { it !== item && it.id == item.id }) { "Audio queue item IDs must be unique" }
        order?.replaceAll { if (it.id == id) item else it }
        edit(items, if (at == index) item else current)
    }

    fun updateQueue(items: List<AudioItem>) = change(AUDIO_STATE or AUDIO_QUEUE) {
        edit(items, current?.let { playing -> items.firstOrNull { it.id == playing.id } })
    }

    /** Moves the current item to another source at [positionMs], keeping whether it plays. */
    fun replaceSource(item: AudioItem, positionMs: Long, prepare: Boolean) = change(AUDIO_STATE or AUDIO_QUEUE) {
        val resume = playWhenReady && state != AudioState.ENDED
        if (!prepare) {
            playWhenReady = false
            stop()
        }
        queue = queue.toMutableList().apply { set(index, item) }
        order?.let { it[it.indexOfFirst { held -> held.id == item.id }] = item }
        spec = null
        resumeMs = positionMs
        failure = null
        if (prepare) load(positionMs)
        playWhenReady = prepare && resume
    }

    /** A saved queue, not yet loaded. */
    fun restore(items: List<AudioItem>, at: Int, positionMs: Long, speed: Float, shuffle: Boolean, repeat: AudioRepeat) =
        change(AUDIO_STATE or AUDIO_QUEUE) {
            queue = items
            index = at
            resumeMs = positionMs
            this.speed = speed
            this.shuffle = shuffle
            this.repeat = repeat
        }

    fun release() {
        if (released) return
        released = true
        players -= this
        abandonFocus()
        if (noisy) context.unregisterReceiver(becomingNoisy)
        noisy = false
        awake.release()
        spec = null
        engine.release()
        observers.clear()
    }

    // Engine events.

    override fun onReady(serial: Int, ready: Boolean) {
        if (serial != spec?.serial || released) return
        change {
            state = if (ready) AudioState.READY else AudioState.BUFFERING
            if (ready) prepared = true
        }
    }

    override fun onAdvanced(serial: Int) {
        if (released) return
        val expected = following?.takeIf { it.first.serial == serial }
        if (expected == null) {
            // What follows changed just as the track reached the old choice: the current item takes over.
            val current = spec ?: return
            if (serial > current.serial) change {
                val position = positionMs
                spec = null
                load(position)
            }
            return
        }
        val (next, item) = expected
        change {
            index = queue.indexOfFirst { it.id == item.id }.coerceAtLeast(0)
            spec = next
            following = null
            resumeMs = 0
            sourceDurationMs = 0
            prepared = true
        }
    }

    override fun onEnded(serial: Int) {
        if (serial != spec?.serial || released) return
        // Something which was added as the end was reached follows it.
        following?.let { (_, item) ->
            change {
                index = queue.indexOfFirst { it.id == item.id }.coerceAtLeast(0)
                load(0)
            }
            return
        }
        change {
            resumeMs = durationMs
            state = AudioState.ENDED
            prepared = true
        }
    }

    override fun onFailed(serial: Int, failure: AudioFailure) {
        // The next item can fail before the current one has finished.
        val next = following?.takeIf { it.first.serial == serial }
        if (serial != spec?.serial && next == null || released) return
        change {
            if (next != null) {
                index = queue.indexOfFirst { it.id == next.second.id }.coerceAtLeast(0)
                resumeMs = 0
            } else resumeMs = positionMs
            spec = null
            following = null
            state = AudioState.IDLE
            this.failure = failure
        }
    }

    override fun onTitle(serial: Int, title: String) {
        // A station can announce its title before it takes over from the item before.
        if (serial != spec?.serial && serial != following?.first?.serial || released) return
        change { announced = serial to title }
    }

    override fun onPrepared(serial: Int, durationMs: Long, tags: () -> ByteArray?) {
        if (serial != spec?.serial || released) return
        change {
            sourceDurationMs = durationMs
            head = tags
        }
    }

    companion object {
        /** One session playing pauses the others. */
        private val players = mutableSetOf<AudioPlayer>()
    }
}
