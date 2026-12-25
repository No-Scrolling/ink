package com.vandam.ink

import android.graphics.ImageFormat
import android.graphics.SurfaceTexture
import android.hardware.camera2.params.StreamConfigurationMap
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.Looper
import android.util.Size
import android.view.WindowManager
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONArray
import org.json.JSONObject

internal fun createCodeScannerFeature(
    host: CameraSessionHost,
    config: JSONObject,
): CameraSessionFeature? = InkCodeScannerFeature(host, config)

private class InkCodeScannerFeature(
    private val host: CameraSessionHost,
    config: JSONObject,
) : CameraSessionFeature {
    private val formats = config.getJSONArray("formats").let { values ->
        (0 until values.length()).map { values.getString(it) }
    }
    private val continuous = config.optBoolean("continuous", false)
    private val intervalMs = config.optLong("intervalMs", 1000L).coerceIn(100L, 60_000L)
    private var lastCode: String? = null
    private var lastScanAt = 0L
    private val decoder = InkCodeDecoder(formats)
    private val handler = Handler(Looper.getMainLooper())
    private val completed = AtomicBoolean(false)
    private val timeout = Runnable {
        if (completed.compareAndSet(false, true)) {
            host.fail("timeout", "No code was found before the scanner timed out", true)
        }
    }
    override val camera: InkCamera = object : InkCamera(host.activity, host.facing, "InkCodeScanner", ::fail) {
        override val streams = true
        // Another app which takes the camera gives it back.
        override val waits = true

        // The largest 4:3 stream with no more pixels than the screen, which fills it.
        override fun previewSize(map: StreamConfigurationMap): Size {
            val screen = host.activity.getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
            val sizes = fourByThree(map.getOutputSizes(SurfaceTexture::class.java))
            return sizes.filter { area(it) <= screen.width() * screen.height() }.maxByOrNull(::area)
                ?: sizes.minBy(::area)
        }

        // 640 × 480 where the camera has it, and decides how small a code can be read.
        override fun frameSize(map: StreamConfigurationMap): Size {
            val sizes = fourByThree(map.getOutputSizes(ImageFormat.YUV_420_888))
            return sizes.filter { it.width >= 640 && it.height >= 480 }.minByOrNull(::area) ?: sizes.maxBy(::area)
        }

        override fun frame(reader: ImageReader) = analyse(reader)
    }

    private fun area(size: Size) = size.width * size.height

    private fun fourByThree(sizes: Array<Size>?): List<Size> {
        val all = sizes?.takeIf { it.isNotEmpty() } ?: error("Camera has no supported streams")
        return all.filter { it.width * 3 == it.height * 4 }.ifEmpty { all.toList() }
    }

    override fun start() {
        camera.preview.contentDescription = "Scanning for a code"
        if (!continuous) handler.postDelayed(timeout, SCAN_TIMEOUT_MS)
    }

    override fun execute(operation: String): Boolean = false

    override fun stop() {
        completed.set(true)
        handler.removeCallbacks(timeout)
        camera.stop()
    }

    private fun analyse(reader: ImageReader) {
        var image: Image? = null
        val decoded = runCatching {
            image = reader.acquireLatestImage()
            image?.takeUnless { completed.get() }?.let {
                val plane = it.planes[0]
                decoder.decode(plane.buffer, plane.rowStride, it.width, it.height)
            }
        }
        image?.close()
        decoded.onSuccess { result ->
            if (result != null && !completed.get()) {
                val now = android.os.SystemClock.elapsedRealtime()
                val key = "${result.format}:${result.text}"
                if (continuous && key == lastCode && now - lastScanAt < intervalMs) return@onSuccess
                if (!continuous && !completed.compareAndSet(false, true)) return@onSuccess
                lastCode = key
                lastScanAt = now
                host.activity.runOnUiThread {
                    handler.removeCallbacks(timeout)
                    val value = JSONObject()
                        .put("text", result.text)
                        .put("format", result.format)
                        .put("rawBytes", result.rawBytes?.let { bytes ->
                            JSONArray(bytes.map { it.toInt() and 0xff })
                        } ?: JSONObject.NULL)
                    if (continuous) {
                        if (!completed.get()) host.emit(value)
                    } else host.finish(value)
                }
            }
        }.onFailure { error ->
            if (completed.compareAndSet(false, true)) {
                fail("decoder", error.message ?: "Code decoder failed", true)
            }
        }
    }

    private fun fail(kind: String, message: String, retryable: Boolean) {
        host.activity.runOnUiThread {
            handler.removeCallbacks(timeout)
            host.fail(kind, message, retryable)
        }
    }

    private companion object {
        private const val SCAN_TIMEOUT_MS = 60_000L
    }
}
