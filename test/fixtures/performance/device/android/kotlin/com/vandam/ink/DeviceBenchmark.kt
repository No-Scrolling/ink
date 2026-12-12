package com.vandam.ink

import android.app.Instrumentation
import android.graphics.BitmapFactory
import android.os.Bundle
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.MotionEvent
import java.io.File
import java.security.MessageDigest
import org.json.JSONArray
import org.json.JSONObject

internal fun createAppNativeAdapters(activity: MainActivity): Map<String, NativeAdapter> =
    mapOf("device-benchmark" to DeviceBenchmark(activity))

class MotionBenchmark : Instrumentation() {
    override fun onCreate(arguments: Bundle) {
        super.onCreate(arguments)
        val count = requireNotNull(arguments.getString("count")).toInt()
        val hz = requireNotNull(arguments.getString("hz")).toInt()
        val restMs = arguments.getString("rest_ms")?.toLong() ?: 150L
        onGallery = {
            onGallery = null
            Thread({
                try {
                    // Give the host time to verify two stable gallery captures.
                    SystemClock.sleep(5000)
                    swipe(count, hz, restMs)
                } catch (error: Exception) {
                    Log.e("Ink", "INK_DEVICE_ERROR $error")
                }
            }, "Ink input fixture").start()
        }
    }

    companion object {
        var onGallery: (() -> Unit)? = null
            private set
    }

    // Send through Android's input dispatcher, including normal batching. The
    // caller and target share a process, so CPU time includes the injector.
    private fun swipe(count: Int, hz: Int, restMs: Long) {
        require(count in 1..48 && (hz == 60 || hz == 120))
        val start = SystemClock.uptimeMillis()
        val cpu = Process.getElapsedCpuTime()
        val steps = hz * 3 / 10
        repeat(count) { index ->
            val down = SystemClock.uptimeMillis()
            val up = index / 8 % 2 == 0
            for (step in 0..steps) {
                val target = down + step * 1000 / hz
                val delay = target - SystemClock.uptimeMillis()
                if (delay > 0) SystemClock.sleep(delay)
                val action = when (step) {
                    0 -> MotionEvent.ACTION_DOWN
                    steps -> MotionEvent.ACTION_UP
                    else -> MotionEvent.ACTION_MOVE
                }
                val y = 372f + 682f * (if (up) steps - step else step) / steps
                val event = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, 540f, y, 0)
                try { sendPointerSync(event) } finally { event.recycle() }
            }
            SystemClock.sleep(if (index + 1 < count) restMs else 150L)
        }
        Log.i("Ink", "PacedInput elapsed_ms=${SystemClock.uptimeMillis() - start} cpu_ms=${Process.getElapsedCpuTime() - cpu}")
    }
}

// Image requests still pass through the production assets, files and network adapters.
private class DeviceBenchmark(private val activity: MainActivity) : NativeAdapter {
    override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) {
        try {
            val input = JSONObject(payload)
            val result = when (operation) {
                "prepare" -> {
                    val sources = input.getJSONArray("sources")
                    val observations = JSONArray()
                    val directory = File(activity.filesDir, "ink-files").apply { check(isDirectory || mkdirs()) }
                    for (index in 0 until sources.length()) {
                        val source = sources.getString(index)
                        require(source.startsWith("asset://"))
                        val bytes = activity.openBundleAsset(source.removePrefix("asset://")).use { it.readBytes() }
                        val digest = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
                        val dimensions = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, dimensions)
                        check(dimensions.outWidth == 512 && dimensions.outHeight == 512)
                        // Untimed independent encoded-file validation; this bitmap never enters Ink's image completion path.
                        val decoded = checkNotNull(BitmapFactory.decodeByteArray(bytes, 0, bytes.size))
                        val decodedWidth = decoded.width
                        val decodedHeight = decoded.height
                        decoded.recycle()
                        check(decodedWidth == 512 && decodedHeight == 512)
                        val id = "device-benchmark-$index"
                        val file = File(directory, "$id.data")
                        if (!file.isFile || !file.readBytes().contentEquals(bytes)) file.writeBytes(bytes)
                        val reference = InkManagedFiles(activity).adopt(file, "image/png", "$index.png", id, 512, 512)
                        val observation = JSONObject().put("index", index).put("asset", source)
                            .put("file", reference).put("path", file.canonicalPath).put("sha256", digest)
                            .put("bytes", bytes.size).put("width", dimensions.outWidth).put("height", dimensions.outHeight)
                            .put("validationDecodedWidth", decodedWidth).put("validationDecodedHeight", decodedHeight)
                        observations.put(observation)
                        Log.i("Ink", "InkDeviceFile $observation")
                    }
                    JSONObject().put("version", 1).put("images", observations)
                }
                "mark" -> input.put("bootBeforeNs", SystemClock.elapsedRealtimeNanos())
                    .put("ns", System.nanoTime()).put("bootAfterNs", SystemClock.elapsedRealtimeNanos())
                    .also {
                        Log.i("Ink", "InkDeviceMark $it")
                        val epoch = it.optString("epoch")
                        if (it.optString("mode") == "labels" && (epoch == "buffers" || epoch == "scroll")) {
                            DisplayProbe(activity, scroll = epoch == "scroll").start()
                        }
                        if (it.optString("mode") == "gallery") MotionBenchmark.onGallery?.invoke()
                    }
                else -> error("Unknown device benchmark operation")
            }
            complete(NativeResult.Success(result.toString()))
        } catch (error: Exception) {
            complete(NativeResult.Failure(NativeErrorKind.PROTOCOL, error.message ?: "Device fixture failed", false))
        }
    }

    override fun cancel(requestId: Long) = Unit
}
