package com.vandam.ink

import android.content.Context
import android.graphics.ImageFormat
import android.graphics.Rect
import android.graphics.SurfaceTexture
import android.graphics.YuvImage
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.StreamConfigurationMap
import android.media.Image
import android.media.ImageReader
import android.os.Handler
import android.os.Looper
import android.util.Size
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.max

internal class InkDirectPhotoCamera(
    context: Context,
    facing: String,
    private val onReview: (NativeResult.Pixels) -> Unit,
    private val onPhoto: (ByteArray, Int, Int, Long) -> Unit,
    private val onError: (String, String, Boolean) -> Unit,
) : InkCamera(context, facing, "InkPhotoEncoder", onError) {
    private val main = Handler(Looper.getMainLooper())
    private var captureVersion = 0
    @Volatile private var photoVersion = 0
    @Volatile private var captureRotation = 0
    @Volatile private var capturedAt = 0L

    override fun open(onReady: () -> Unit) {
        captureVersion++
        super.open(onReady)
    }

    override fun stop() {
        captureVersion++
        super.stop()
    }

    fun capture(): Boolean = still { rotation ->
        photoVersion = ++captureVersion
        captureRotation = rotation
        capturedAt = System.currentTimeMillis()
    }

    private fun largest(map: StreamConfigurationMap): Size =
        map.getOutputSizes(ImageFormat.YUV_420_888)?.maxByOrNull { it.width.toLong() * it.height }
            ?: error("Camera has no YUV capture stream")

    override fun frameSize(map: StreamConfigurationMap) = largest(map)

    override fun previewSize(map: StreamConfigurationMap): Size {
        val photoSize = largest(map)
        val sizes = map.getOutputSizes(SurfaceTexture::class.java).toList()
        val bounded = sizes.filter { max(it.width, it.height) <= 1920 }.ifEmpty { sizes }
        val ratio = photoSize.width.toDouble() / photoSize.height
        return bounded.minWith(compareBy<Size> { abs(it.width.toDouble() / it.height - ratio) }
            .thenByDescending { it.width.toLong() * it.height })
    }

    override fun settings(builder: CaptureRequest.Builder, characteristics: CameraCharacteristics) {
        builder.set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
        builder.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
        builder.set(CaptureRequest.CONTROL_AWB_MODE, CaptureRequest.CONTROL_AWB_MODE_AUTO)
        builder.set(CaptureRequest.FLASH_MODE, CaptureRequest.FLASH_MODE_OFF)
        builder.set(CaptureRequest.CONTROL_ENABLE_ZSL, false)
        val afModes = characteristics.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES) ?: intArrayOf()
        if (CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE in afModes) {
            builder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
        }
        if (CaptureRequest.NOISE_REDUCTION_MODE_OFF in (characteristics.get(CameraCharacteristics.NOISE_REDUCTION_AVAILABLE_NOISE_REDUCTION_MODES) ?: intArrayOf())) {
            builder.set(CaptureRequest.NOISE_REDUCTION_MODE, CaptureRequest.NOISE_REDUCTION_MODE_OFF)
        }
        if (CaptureRequest.EDGE_MODE_OFF in (characteristics.get(CameraCharacteristics.EDGE_AVAILABLE_EDGE_MODES) ?: intArrayOf())) {
            builder.set(CaptureRequest.EDGE_MODE, CaptureRequest.EDGE_MODE_OFF)
        }
    }

    override fun frame(reader: ImageReader) {
        var image: Image? = null
        try {
            image = reader.acquireNextImage()
            if (image != null) {
                val rotation = captureRotation
                val time = capturedAt
                val width = if (rotation % 180 == 0) image.width else image.height
                val height = if (rotation % 180 == 0) image.height else image.width
                val version = photoVersion
                val review = reviewPixels(image, rotation)
                main.post {
                    if (!stopped && captureVersion == version) onReview(review)
                }
                val bytes = encode(image, rotation)
                image.close()
                image = null
                main.post {
                    if (!stopped && captureVersion == version) {
                        onPhoto(bytes, width, height, time)
                    }
                }
            }
        } catch (error: Exception) {
            val version = photoVersion
            main.post {
                if (!stopped && captureVersion == version) onError("capture", error.message ?: "Photo encoding failed", true)
            }
        } finally {
            image?.close()
        }
    }

    private companion object {
        @JvmStatic
        private external fun nativeReviewPixels(
            y: ByteBuffer, yRow: Int, yPixel: Int,
            u: ByteBuffer, uRow: Int, uPixel: Int,
            v: ByteBuffer, vRow: Int, vPixel: Int,
            sourceWidth: Int, sourceHeight: Int, width: Int, height: Int, rotation: Int,
        ): ByteArray
    }

    private fun reviewPixels(image: Image, rotation: Int): NativeResult.Pixels {
        val uprightW = if (rotation % 180 == 0) image.width else image.height
        val uprightH = if (rotation % 180 == 0) image.height else image.width
        val scale = minOf(1.0, 1440.0 / max(uprightW, uprightH))
        val width = maxOf(1, (uprightW * scale).toInt())
        val height = maxOf(1, (uprightH * scale).toInt())
        val planes = image.planes
        val rgba = nativeReviewPixels(
            planes[0].buffer.slice(), planes[0].rowStride, planes[0].pixelStride,
            planes[1].buffer.slice(), planes[1].rowStride, planes[1].pixelStride,
            planes[2].buffer.slice(), planes[2].rowStride, planes[2].pixelStride,
            image.width, image.height, width, height, rotation,
        )
        return NativeResult.Pixels(width, height, rgba)
    }

    // Copy each plane using its own strides, rotating before JPEG encoding so all
    // consumers see upright pixels without relying on EXIF orientation support.
    private fun encode(image: Image, rotation: Int): ByteArray {
        val width = if (rotation % 180 == 0) image.width else image.height
        val height = if (rotation % 180 == 0) image.height else image.width
        val bytes = ByteArray(width * height * 3 / 2)
        image.planes.forEachIndexed { planeIndex, plane ->
            val chroma = planeIndex != 0
            val sourceW = if (chroma) image.width / 2 else image.width
            val sourceH = if (chroma) image.height / 2 else image.height
            val pixelStep = if (chroma) 2 else 1
            val offset = if (chroma) width * height + (if (planeIndex == 1) 1 else 0) else 0
            val targetStep = when (rotation) {
                90 -> width
                180 -> -pixelStep
                270 -> -width
                else -> pixelStep
            }
            val buffer = plane.buffer.duplicate()
            val rowStride = plane.rowStride
            val pixelStride = plane.pixelStride
            // Bulk-read short strips, then rotate in tiles to keep writes local.
            val strip = ByteArray(rowStride * minOf(32, sourceH))
            var top = 0
            while (top < sourceH) {
                val rows = minOf(32, sourceH - top)
                buffer.get(strip, 0, minOf(rowStride * rows, buffer.remaining()))
                var left = 0
                while (left < sourceW) {
                    val columns = minOf(32, sourceW - left)
                    for (row in 0 until rows) {
                        val y = top + row
                        val dx = when (rotation) { 90 -> sourceH - 1 - y; 180 -> sourceW - 1 - left; 270 -> y; else -> left }
                        val dy = when (rotation) { 90 -> left; 180 -> sourceH - 1 - y; 270 -> sourceW - 1 - left; else -> y }
                        var target = offset + dy * width + dx * pixelStep
                        var source = row * rowStride + left * pixelStride
                        repeat(columns) {
                            bytes[target] = strip[source]
                            source += pixelStride
                            target += targetStep
                        }
                    }
                    left += columns
                }
                top += rows
            }
        }
        return ByteArrayOutputStream().use { output ->
            check(YuvImage(bytes, ImageFormat.NV21, width, height, null).compressToJpeg(Rect(0, 0, width, height), 95, output)) {
                "Photo could not be encoded"
            }
            output.toByteArray()
        }
    }
}
