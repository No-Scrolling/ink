package com.vandam.ink

import android.graphics.Bitmap
import android.hardware.HardwareBuffer
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Choreographer
import android.view.PixelCopy
import android.view.SurfaceControl
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import androidx.annotation.Keep

/** Isolates Android presentation of a captured Ink frame from layout and drawing. */
@Keep
internal class DisplayProbe(private val activity: MainActivity, private val scroll: Boolean) {
    private val handler = Handler.createAsync(Looper.getMainLooper())
    private external fun copyPixels(bitmap: Bitmap, buffer: HardwareBuffer, offset: Int): Boolean
    private external fun observe(transaction: SurfaceControl.Transaction, id: Int, timeline: Long)

    fun start() {
        System.loadLibrary("ink_display_probe")
        // Probe both composition routes before attempting to update an attached buffer.
        val front = HardwareBuffer.USAGE_FRONT_BUFFER or HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE
        for (writer in listOf(HardwareBuffer.USAGE_CPU_WRITE_OFTEN, HardwareBuffer.USAGE_GPU_COLOR_OUTPUT)) {
            val flags = front or writer
            val sampled = HardwareBuffer.isSupported(80, 80, HardwareBuffer.RGBA_8888, 1, flags)
            val overlay = HardwareBuffer.isSupported(80, 80, HardwareBuffer.RGBA_8888, 1, flags or HardwareBuffer.USAGE_COMPOSER_OVERLAY)
            val path = if (writer == HardwareBuffer.USAGE_CPU_WRITE_OFTEN) "cpu" else "gpu"
            Log.i("Ink", "FrontSupport writer=$path sampled=$sampled overlay=$overlay")
        }
        handler.postDelayed({
            val view = surface(activity.window.decorView) ?: error("Missing Ink surface")
            val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
            PixelCopy.request(view, bitmap, { status ->
                check(status == PixelCopy.SUCCESS)
                present(view, bitmap)
            }, handler)
        }, 3000)
    }

    private fun surface(view: View): SurfaceView? {
        if (view is SurfaceView) return view
        if (view is ViewGroup) for (i in 0 until view.childCount) {
            surface(view.getChildAt(i))?.let { return it }
        }
        return null
    }

    private fun present(view: SurfaceView, bitmap: Bitmap) {
        val usage = HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE or HardwareBuffer.USAGE_COMPOSER_OVERLAY or
            HardwareBuffer.USAGE_CPU_WRITE_OFTEN
        // The taller layer contains the same wrapped strip as the second ready buffer.
        val height = bitmap.height + if (scroll) 64 else 0
        val buffers = List(if (scroll) 1 else 2) { i ->
            HardwareBuffer.create(bitmap.width, height, HardwareBuffer.RGBA_8888, 1, usage).also {
                check(copyPixels(bitmap, it, i * 64))
            }
        }
        bitmap.recycle()
        val layer = SurfaceControl.Builder().setName("Ink display test").setParent(view.surfaceControl).build()
        val choreographer = Choreographer.getInstance()
        fun frame(id: Int) {
            choreographer.postVsyncCallback { data ->
                val timeline = data.preferredFrameTimeline
                val target = timeline.vsyncId
                val deadline = timeline.deadlineNanos
                handler.postAtTime({
                    val start = System.nanoTime()
                    SurfaceControl.Transaction().use { tx ->
                        if (id == 1) tx.setVisibility(layer, true)
                        if (scroll) {
                            if (id == 1) tx.setBuffer(layer, buffers.first())
                            tx.setPosition(layer, 0f, if (id % 2 == 1) -64f else 0f)
                        } else {
                            tx.setBuffer(layer, buffers[id % 2])
                        }
                        observe(tx, id, if (id % 4 < 2) target else -1L)
                        tx.apply()
                    }
                    Log.i("Ink", "LayerSubmit id=$id start_ns=$start submitted_ns=${System.nanoTime()}")
                    if (id < 121) frame(id + 1) else {
                        buffers.forEach { it.close() }
                        Log.i("Ink", "LayerReady")
                        handler.postDelayed({
                            SurfaceControl.Transaction().use { it.reparent(layer, null).apply() }
                            layer.release()
                            Log.i("Ink", "LayerRemoved")
                        }, 2000)
                    }
                }, (deadline - 4_000_000L) / 1_000_000L)
            }
        }
        frame(1)
    }
}
