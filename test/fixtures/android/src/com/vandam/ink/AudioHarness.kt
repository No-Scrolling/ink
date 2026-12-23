package com.vandam.ink

import android.app.Instrumentation
import android.content.Context
import android.content.Intent
import android.media.session.MediaController
import android.os.SystemClock
import java.io.Closeable
import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import org.json.JSONArray
import org.json.JSONObject

internal fun equal(expected: Any?, actual: Any?) {
    check(expected == actual) { "Expected <$expected>, got <$actual>" }
}

internal fun <T> Instrumentation.onMain(action: () -> T): T {
    var result: Result<T>? = null
    runOnMainSync { result = runCatching(action) }
    return checkNotNull(result).getOrThrow()
}

/** Thirty seconds of silence. */
internal fun wav(seconds: Int): ByteArray {
    val pcmBytes = seconds * 8000 * 2
    return ByteBuffer.allocate(44 + pcmBytes).order(ByteOrder.LITTLE_ENDIAN)
        .put("RIFF".toByteArray()).putInt(36 + pcmBytes).put("WAVEfmt ".toByteArray())
        .putInt(16).putShort(1).putShort(1).putInt(8000).putInt(16000).putShort(2).putShort(16)
        .put("data".toByteArray()).putInt(pcmBytes).array()
}

/** An item which plays the content provider's file of that name. */
internal fun item(id: String, file: String = id) =
    JSONObject().put("id", id).put("src", "content://com.vandam.ink.contracttests.audio/$file?id=$id").put("title", id)

internal fun ids(state: JSONObject): List<String> {
    val queue = state.getJSONArray("queue")
    return List(queue.length()) { queue.getJSONObject(it).getString("id") }
}

/** The production audio adapter for one session of one activity, and what it tells JavaScript. */
internal class AudioHarness(
    private val instrumentation: Instrumentation,
    val name: String,
    private val detached: Boolean = false,
    private val options: JSONObject = JSONObject(),
    clear: Boolean = true,
) : Closeable {
    private val context: Context = instrumentation.targetContext
    private val activity = instrumentation.startActivitySync(
        Intent(context, PermissionContractActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    /** Read on the main thread. */
    val sent = mutableListOf<Pair<Long, JSONObject>>()
    private val clock = object : PlaybackClock {
        override fun updatePlaybackClock(controller: Long, position: Long, duration: Long, playing: Boolean, speed: Float) = Unit
        override fun removePlaybackClock(controller: Long) = Unit
    }
    val config: String
    val playback: AudioPlayback

    init {
        context.cacheDir.resolve("audio-content-contract.wav").writeBytes(wav(30))
        if (clear) clearSaved()
        config = JSONObject(options.toString()).put("session", name).put("playback", if (detached) "detached" else "attached").toString()
        playback = instrumentation.onMain {
            createAudioPlayback(activity, { controller, value -> sent += controller to JSONObject(value) }, InkBundle(activity, "contract"), clock)
        }
        activate(1)
    }

    fun activate(controller: Long) {
        val result = instrumentation.onMain { playback.activate(controller, config) }
        check(result is NativeResult.Success) { "Activation failed: $result" }
    }

    fun since(start: Int) = instrumentation.onMain { sent.drop(start) }

    fun attempt(operation: String, payload: JSONObject = JSONObject(), controller: Long = 1): NativeResult {
        val results = LinkedBlockingQueue<NativeResult>()
        instrumentation.onMain { playback.execute(controller, operation, payload.toString()) { results.add(it) } }
        return checkNotNull(results.poll(10, TimeUnit.SECONDS)) { "$operation did not complete" }
    }

    fun execute(operation: String, payload: JSONObject = JSONObject(), controller: Long = 1): String {
        val result = attempt(operation, payload, controller)
        check(result is NativeResult.Success) { "$operation failed: $result" }
        return result.value
    }

    fun setQueue(vararg items: JSONObject, start: Int = 0, position: Long = 0) = execute("setQueue",
        JSONObject().put("items", JSONArray(items.toList())).put("startIndex", start).put("startPosition", position))

    fun state() = JSONObject(execute("getState"))

    fun eventually(description: String, predicate: (JSONObject) -> Boolean): JSONObject {
        val deadline = SystemClock.elapsedRealtime() + 10_000
        while (true) {
            val state = state()
            if (predicate(state)) return state
            check(SystemClock.elapsedRealtime() < deadline) { "$name $description: $state" }
            SystemClock.sleep(20)
        }
    }

    fun status(status: String, description: String = status) = eventually(description) { it.getString("status") == status }

    /** The session as lock screens and headsets reach it. Only detached sessions are reachable from outside. */
    fun controller(): MediaController = instrumentation.onMain {
        val saved = JSONObject(config)
        val session = checkNotNull(InkAudioService.session(context, name, AudioSessionOptions(
            AudioUsage.from(saved.optString("usage", "music")), saved.optBoolean("cache"), saved.optLong("preloadNext"),
            saved.optInt("startupBuffer", 1000))))
        MediaController(context, session.media.sessionToken)
    }

    fun clearSaved() {
        audioQueueFile(context, name).delete()
        for (preferences in listOf("ink-audio-queues", "ink-audio-progress")) {
            val saved = context.getSharedPreferences(preferences, Context.MODE_PRIVATE)
            val editor = saved.edit()
            saved.all.keys.filter { it == name || it.endsWith(":$name") }.forEach(editor::remove)
            editor.commit()
        }
    }

    /** Stops the adapter, as leaving the app does. Detached playback goes on. */
    fun leave() {
        instrumentation.onMain {
            playback.stop()
            activity.finish()
        }
    }

    /** Stops the adapter and the service and keeps what was saved. */
    fun shutdown() {
        leave()
        if (detached) {
            context.stopService(Intent(context, InkAudioService::class.java))
            instrumentation.waitForIdleSync()
        }
    }

    override fun close() {
        shutdown()
        clearSaved()
    }
}

/** Counts what the track takes, the only step a contract may watch in place of hearing it. */
internal class TrackSamples : Closeable {
    private val chunks = CopyOnWriteArrayList<ByteArray>()

    init {
        // A player which has just been released may still be writing.
        SystemClock.sleep(200)
        AudioEngine.tap = { buffer -> chunks.add(ByteArray(buffer.remaining()).also(buffer::get)) }
    }

    val bytes get() = chunks.sumOf { it.size }

    override fun close() {
        AudioEngine.tap = null
    }
}

/** A local HTTP server which records each request's path and range. */
internal class AudioServer(private val answer: (path: String, from: Long, request: Int, OutputStream) -> Unit) : Closeable {
    private val server = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
    val requests = CopyOnWriteArrayList<Pair<String, Long>>()
    val url get() = "http://127.0.0.1:${server.localPort}"

    init {
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = try {
                    server.accept()
                } catch (error: IOException) {
                    break
                }
                thread(isDaemon = true) {
                    runCatching {
                        socket.use {
                            val reader = it.getInputStream().bufferedReader()
                            val path = reader.readLine().split(' ')[1]
                            var from = 0L
                            while (true) {
                                val line = reader.readLine()
                                if (line.isNullOrEmpty()) break
                                if (line.startsWith("Range:", true)) from = line.substringAfter('=').substringBefore('-').toLong()
                            }
                            requests.add(path to from)
                            answer(path, from, requests.size, it.getOutputStream())
                        }
                    }
                }
            }
        }
    }

    override fun close() = server.close()
}

/** Writes [body] from [from], claiming the whole length, and stops after [limit] bytes. */
internal fun OutputStream.respond(body: ByteArray, from: Long, limit: Int = Int.MAX_VALUE) {
    val length = body.size - from.toInt()
    val status = if (from > 0) "206 Partial Content\r\nContent-Range: bytes $from-${body.size - 1}/${body.size}" else "200 OK"
    write("HTTP/1.1 $status\r\nContent-Length: $length\r\nConnection: close\r\n\r\n".toByteArray())
    write(body, from.toInt(), minOf(length, limit))
    flush()
}

internal fun Context.asset(name: String): ByteArray = assets.open(name).use { it.readBytes() }

internal fun cacheDirectory(context: Context) = File(context.cacheDir, "ink-audio-chunks")
