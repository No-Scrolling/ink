package com.vandam.ink

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraAccessException
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureFailure
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.hardware.camera2.params.StreamConfigurationMap
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Size
import android.view.Surface
import android.view.TextureView
import java.util.concurrent.Executors
import kotlin.math.max

/**
 * One camera shown in a [TextureView], with a reader of `YUV_420_888` frames. The frames either arrive with the
 * preview, or one at a time when a still is asked for.
 */
internal abstract class InkCamera(
    context: Context,
    private val facing: String,
    threadName: String,
    private val onError: (String, String, Boolean) -> Unit,
) {
    val preview = TextureView(context)
    private val manager = context.getSystemService(CameraManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val workerThread = HandlerThread(threadName).apply { start() }
    private val worker = Handler(workerThread.looper)
    private var connection: Connection? = null
    private var ready: (() -> Unit)? = null
    private var awaited: CameraManager.AvailabilityCallback? = null
    private var wanted = false
    protected var stopped = false
        private set

    /** Whether frames arrive with the preview, rather than when [still] asks for one. */
    protected open val streams = false

    /** Whether to wait for a camera which something else has taken, rather than fail. */
    protected open val waits = false

    protected abstract fun previewSize(map: StreamConfigurationMap): Size
    protected abstract fun frameSize(map: StreamConfigurationMap): Size

    /** Takes a frame from the reader, on the worker thread. */
    protected abstract fun frame(reader: ImageReader)

    protected open fun settings(builder: CaptureRequest.Builder, characteristics: CameraCharacteristics) {
        builder.set(CaptureRequest.CONTROL_MODE, CaptureRequest.CONTROL_MODE_AUTO)
        builder.set(CaptureRequest.CONTROL_AE_MODE, CaptureRequest.CONTROL_AE_MODE_ON)
        val afModes = characteristics.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES) ?: intArrayOf()
        listOf(CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE, CaptureRequest.CONTROL_AF_MODE_AUTO)
            .firstOrNull { it in afModes }
            ?.let { builder.set(CaptureRequest.CONTROL_AF_MODE, it) }
    }

    init {
        preview.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            // The surface appears as the screen draws, which opening the camera would hold up.
            override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
                main.post { if (preview.isAvailable) connect() }
            }
            override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {
                connection?.transform()
            }
            override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
                disconnect()
                return true
            }
            override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
        }
    }

    open fun open(onReady: () -> Unit) {
        if (stopped) return
        wanted = true
        ready = onReady
        if (preview.isAvailable) connect()
    }

    fun release() {
        wanted = false
        ready = null
        disconnect()
    }

    open fun stop() {
        stopped = true
        release()
        cameraExecutor.execute { workerThread.quitSafely() }
    }

    /** Captures one frame, after [prepare] has been told how far the sensor's picture is turned. */
    protected fun still(prepare: (rotation: Int) -> Unit): Boolean = connection?.still(prepare) ?: false

    private fun disconnect() {
        awaited?.let(manager::unregisterAvailabilityCallback)
        awaited = null
        val previous = connection
        connection = null
        previous?.close()
    }

    private fun fail(kind: String, message: String, retryable: Boolean = true) {
        if (!stopped && wanted) onError(kind, message, retryable)
    }

    private fun await(id: String) {
        disconnect()
        ready?.invoke()
        ready = null
        awaited = object : CameraManager.AvailabilityCallback() {
            override fun onCameraAvailable(cameraId: String) {
                if (cameraId != id || awaited !== this) return
                manager.unregisterAvailabilityCallback(this)
                awaited = null
                connect()
            }
        }.also { manager.registerAvailabilityCallback(it, main) }
    }

    @SuppressLint("MissingPermission")
    private fun connect() {
        if (!wanted || stopped || connection != null || awaited != null) return
        try {
            val lens = if (facing == "front") CameraCharacteristics.LENS_FACING_FRONT else CameraCharacteristics.LENS_FACING_BACK
            val id = manager.cameraIdList.firstOrNull {
                manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == lens
            }
            if (id == null) {
                fail("unavailable", "The requested camera is unavailable", false)
                return
            }
            val current = Connection(id, manager.getCameraCharacteristics(id))
            connection = current
            current.prepare()
            cameraExecutor.execute {
                try {
                    manager.openCamera(id, current.callback, main)
                } catch (error: Exception) {
                    main.post {
                        if (connection !== current) return@post
                        val taken = (error as? CameraAccessException)?.reason.let {
                            it == CameraAccessException.CAMERA_IN_USE || it == CameraAccessException.MAX_CAMERAS_IN_USE
                        }
                        if (waits && taken) await(id) else fail("unavailable", error.message ?: "Camera could not be opened")
                    }
                }
            }
        } catch (error: Exception) {
            fail("unavailable", error.message ?: "Camera could not be opened")
        }
    }

    private inner class Connection(private val id: String, private val characteristics: CameraCharacteristics) {
        private var device: CameraDevice? = null
        private var session: CameraCaptureSession? = null
        private var reader: ImageReader? = null
        private var surface: Surface? = null
        private lateinit var previewSize: Size
        private var capturing = false
        private val current get() = connection === this && wanted && !stopped

        val callback = object : CameraDevice.StateCallback() {
            override fun onOpened(camera: CameraDevice) {
                if (!current) {
                    cameraExecutor.execute { camera.close() }
                    return
                }
                device = camera
                try {
                    val stateCallback = object : CameraCaptureSession.StateCallback() {
                        override fun onConfigured(configured: CameraCaptureSession) {
                            if (!current) {
                                configured.close()
                                return
                            }
                            session = configured
                            try {
                                val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                                    addTarget(surface!!)
                                    if (streams) addTarget(reader!!.surface)
                                    settings(this, characteristics)
                                }
                                configured.setRepeatingRequest(request.build(), null, main)
                                ready?.invoke()
                                ready = null
                            } catch (error: Exception) {
                                fail("unavailable", error.message ?: "Camera preview failed")
                            }
                        }
                        override fun onConfigureFailed(failed: CameraCaptureSession) {
                            failed.close()
                            if (current) fail("unavailable", "Camera stream configuration failed")
                        }
                    }
                    camera.createCaptureSession(SessionConfiguration(
                        SessionConfiguration.SESSION_REGULAR,
                        listOf(OutputConfiguration(surface!!), OutputConfiguration(reader!!.surface)),
                        preview.context.mainExecutor,
                        stateCallback,
                    ))
                } catch (error: Exception) {
                    fail("unavailable", error.message ?: "Camera session failed")
                }
            }
            override fun onDisconnected(camera: CameraDevice) {
                cameraExecutor.execute { camera.close() }
                if (!current) return
                if (waits) await(id) else fail("unavailable", "Camera disconnected")
            }
            override fun onError(camera: CameraDevice, error: Int) {
                cameraExecutor.execute { camera.close() }
                if (!current) return
                val taken = error == ERROR_CAMERA_IN_USE || error == ERROR_MAX_CAMERAS_IN_USE
                if (waits && taken) await(id) else fail(
                    if (taken) "busy" else "unavailable",
                    "Camera failed (error $error)",
                    error != ERROR_CAMERA_DISABLED,
                )
            }
        }

        fun prepare() {
            val map = characteristics.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
                ?: error("Camera has no supported streams")
            previewSize = previewSize(map)
            val texture = preview.surfaceTexture ?: error("Camera preview surface is unavailable")
            texture.setDefaultBufferSize(previewSize.width, previewSize.height)
            surface = Surface(texture)
            val frameSize = frameSize(map)
            // Taking the latest frame needs one image to spare.
            reader = ImageReader.newInstance(frameSize.width, frameSize.height, android.graphics.ImageFormat.YUV_420_888, if (streams) 3 else 2).apply {
                setOnImageAvailableListener({ frame(it) }, worker)
            }
            transform()
        }

        private fun rotation(): Int {
            val displayDegrees = when (preview.display?.rotation) {
                Surface.ROTATION_90 -> 90
                Surface.ROTATION_180 -> 180
                Surface.ROTATION_270 -> 270
                else -> 0
            }
            val sensor = characteristics.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
            return (sensor + (if (facing == "front") displayDegrees else -displayDegrees) + 360) % 360
        }

        fun transform() {
            if (preview.width == 0 || preview.height == 0) return
            val swapped = rotation() % 180 != 0
            val sensor = characteristics.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
            val width = preview.width.toFloat()
            val height = preview.height.toFloat()
            val swapDimensions = if (sensor == 0) !swapped else swapped
            val scaleX = width / (if (swapDimensions) previewSize.height else previewSize.width)
            val scaleY = height / (if (swapDimensions) previewSize.width else previewSize.height)
            val scale = max(scaleX, scaleY)
            val matrix = Matrix()
            if (swapped) {
                matrix.setScale(scale / scaleX, scale / scaleY, width / 2, height / 2)
            } else {
                matrix.setScale(
                    height / width / scaleY * scale,
                    width / height / scaleX * scale,
                    width / 2,
                    height / 2,
                )
            }
            // SurfaceTexture already applies sensor orientation; compensate for
            // display rotation here.
            matrix.postRotate(-(preview.display?.rotation ?: Surface.ROTATION_0) * 90f, width / 2, height / 2)
            preview.setTransform(matrix)
        }

        fun still(prepare: (Int) -> Unit): Boolean {
            val camera = device ?: return false
            val active = session ?: return false
            if (!current || capturing) return false
            capturing = true
            prepare(rotation())
            try {
                val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE).apply {
                    addTarget(reader!!.surface)
                    settings(this, characteristics)
                }
                active.capture(request.build(), object : CameraCaptureSession.CaptureCallback() {
                    override fun onCaptureFailed(session: CameraCaptureSession, request: CaptureRequest, failure: CaptureFailure) {
                        if (current) fail("capture", "Photo capture failed (reason ${failure.reason})")
                    }
                }, main)
            } catch (error: Exception) {
                fail("capture", error.message ?: "Photo capture failed")
            }
            return true
        }

        fun close() {
            val oldSession = session
            val oldDevice = device
            val oldReader = reader
            val oldSurface = surface
            cameraExecutor.execute {
                try {
                    oldSession?.close()
                    oldDevice?.close()
                } finally {
                    worker.post {
                        oldReader?.close()
                        oldSurface?.release()
                    }
                }
            }
        }
    }

    private companion object {
        // Serialise reopening with shutdown, including across camera pages.
        val cameraExecutor = Executors.newSingleThreadExecutor()
    }
}
