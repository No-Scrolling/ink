package com.vandam.ink

import android.content.Context
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.util.AtomicFile
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors

internal class AudioQueuePersistence(context: Context, private val name: String, private val player: AudioPlayer) {
    private val preferences = context.getSharedPreferences("ink-audio-queues", Context.MODE_PRIVATE)
    private val file = audioQueueFile(context, name)
    private val positions = context.getSharedPreferences("ink-audio-progress", Context.MODE_PRIVATE)
    private val handler = Handler(Looper.getMainLooper())
    private var skipSilence = false
    private var checkpointScheduled = false
    private var closed = false
    private val checkpoint = object : Runnable {
        override fun run() {
            checkpointScheduled = false
            save()
            scheduleCheckpoint()
        }
    }

    /** Puts back what was saved, paused, and saves what changes from then on. */
    fun restore() {
        // Wait for queued writes so the latest queue is read.
        writes.submit {}.get()
        skipSilence = preferences.getBoolean("skipSilence:$name", false)
        player.setSkipSilence(skipSilence)
        // Queues saved before the queue file existed are read once from preferences, then rewritten as a file.
        val legacy = preferences.getString(name, null)
        if (legacy != null) {
            file.startWrite().apply { write(legacy.toByteArray()); file.finishWrite(this) }
            preferences.edit().remove(name).apply()
        }
        val saved = runCatching { file.readFully().toString(Charsets.UTF_8) }.getOrNull()
        if (saved != null) runCatching {
            val state = JSONObject(positions.getString(name, "{}") ?: "{}")
            val items = JSONArray(saved)
            val queue = List(items.length()) { index ->
                val item = items.getJSONObject(index)
                AudioItem(
                    id = item.getString("id"),
                    src = item.getString("source"),
                    title = item.optString("title"),
                    artist = item.optString("artist"),
                    album = item.optString("album"),
                    artwork = item.optString("artwork"),
                    duration = item.optLong("duration", 0).takeIf { it > 0 },
                    usage = if (item.has("usage")) AudioUsage.from(item.getString("usage")) else null,
                    uri = Uri.parse(item.getString("uri")),
                )
            }
            if (queue.isNotEmpty()) player.restore(
                queue,
                state.optInt("index", 0).coerceIn(queue.indices),
                state.optLong("position", 0L).coerceAtLeast(0),
                state.optDouble("speed", 1.0).toFloat().coerceIn(0.25f, 4f),
                state.optBoolean("shuffle", false),
                AudioRepeat.entries.getOrElse(state.optInt("repeat", 0)) { AudioRepeat.OFF },
            )
        }.onFailure { file.delete() }
        player.observe { changes ->
            if (closed) return@observe
            if (changes and AUDIO_QUEUE != 0) saveQueue()
            if (player.skipSilence != skipSilence) {
                skipSilence = player.skipSilence
                preferences.edit().putBoolean("skipSilence:$name", skipSilence).apply()
            }
            save()
            scheduleCheckpoint()
        }
    }

    private fun scheduleCheckpoint() {
        if (!player.playing) {
            handler.removeCallbacks(checkpoint)
            checkpointScheduled = false
        } else if (!checkpointScheduled) {
            checkpointScheduled = true
            handler.postDelayed(checkpoint, 30_000L)
        }
    }

    fun close() {
        save()
        closed = true
        handler.removeCallbacks(checkpoint)
    }

    private fun save() {
        player.effects.save()
        if (player.queue.isEmpty()) {
            positions.edit().remove(name).apply()
            return
        }
        val state = JSONObject()
            .put("index", player.index)
            .put("position", player.positionMs)
            .put("speed", player.speed)
            .put("shuffle", player.shuffle)
            .put("repeat", player.repeat.ordinal)
        positions.edit().putString(name, state.toString()).apply()
    }

    // The queue is never changed in place, so it is encoded and written on one background thread, in order.
    private fun saveQueue() {
        val queue = player.queue
        writes.execute {
            if (queue.isEmpty()) {
                file.delete()
                return@execute
            }
            val items = JSONArray()
            queue.forEach { item ->
                items.put(item.json().put("source", item.src).put("uri", item.uri.toString()).apply { remove("src") })
            }
            val stream = file.startWrite()
            runCatching { stream.write(items.toString().toByteArray()) }
                .onSuccess { file.finishWrite(stream) }
                .onFailure { file.failWrite(stream) }
        }
    }

    private companion object {
        private val writes = Executors.newSingleThreadExecutor()
    }
}

internal fun audioQueueFile(context: Context, name: String) =
    AtomicFile(File(File(context.filesDir, "ink-audio-queues").apply { mkdirs() }, "$name.json"))
