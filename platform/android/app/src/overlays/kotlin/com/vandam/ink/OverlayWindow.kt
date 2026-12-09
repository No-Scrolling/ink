package com.vandam.ink

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.WindowManager
import org.json.JSONObject

/** Where the overlay window is attached: Ink's accessibility service or the application overlay service. */
internal class OverlayHost(val context: android.content.Context, val type: Int) {
    val windows: WindowManager = context.getSystemService(WindowManager::class.java)
    val scale: Float get() = windows.maximumWindowMetrics.bounds.width() / 1080f * 2.55f
}

/**
 * The overlay window and its Ink runtime. The runtime renders before the window is added, and the
 * window stays hidden until its first frame is presented, so it never appears blank. The runtime
 * stays loaded while the window is hidden, so showing again only adds the window.
 */
internal class OverlayWindow(val host: OverlayHost, private val failed: () -> Unit) {
    private val handler = Handler(Looper.getMainLooper())
    private var runtime: OverlayRuntime? = null
    var id: String? = null
        private set
    var visible = false
        private set
    private var props: JSONObject? = null
    private var options: OverlayWindowOptions? = null
    private var revision = 0L
    private var renderedRevision = 0L
    private var requestedAt = 0L
    private val showing = mutableListOf<NativeResultHandler>()
    private val renderTimeout = Runnable {
        Log.w(TAG, "Overlay $id did not render within ${RENDER_TIMEOUT_MS}ms; showing it anyway")
        renderedRevision = revision
        addWindow()
    }

    /** Shows [id], replacing any other content. Completes when the first frame is on screen. */
    fun show(id: String, props: JSONObject, options: OverlayWindowOptions, complete: NativeResultHandler) {
        if (!visible && showing.isEmpty()) requestedAt = SystemClock.uptimeMillis()
        val current = runtime ?: OverlayRuntime(host.context, host.scale, this) { error ->
            Log.e(TAG, "Overlay $id stopped: $error")
            failed()
        }.also { runtime = it }
        val layout = layout(options)
        if (visible) host.windows.updateViewLayout(current.view, layout)
        this.options = options
        setContent(id, props)
        if (visible) { complete(NativeResult.Success("null")); return }
        showing += complete
        if (renderedRevision == revision) addWindow()
        else {
            handler.removeCallbacks(renderTimeout)
            handler.postDelayed(renderTimeout, RENDER_TIMEOUT_MS)
        }
    }

    /** Changes the visible overlay's props, its options, or only its touch mode. */
    fun update(props: JSONObject?, options: OverlayWindowOptions?, touchable: Boolean?) {
        val next = options ?: touchable?.let { this.options?.withTouchable(it) }
        if (next != null) {
            host.windows.updateViewLayout(runtime!!.view, layout(next))
            this.options = next
        }
        if (props != null) setContent(id!!, props)
    }

    private fun setContent(id: String, props: JSONObject) {
        if (revision != 0L && id == this.id && props.toString() == this.props?.toString()) return
        this.id = id
        this.props = props
        revision++
        runtime?.setContent(id, props, revision)
    }

    fun hide() {
        handler.removeCallbacks(renderTimeout)
        if (visible) {
            try { host.windows.removeViewImmediate(runtime!!.view) }
            catch (error: Exception) { Log.w(TAG, "Could not remove overlay $id", error) }
        }
        visible = false
        complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "The overlay was hidden before it appeared", false))
    }

    fun sendAppearance(context: android.content.Context) { runtime?.send(InkOverlays.appearanceMessage(context)) }

    fun close() {
        hide()
        runtime?.close()
        runtime = null
    }

    /** JavaScript committed the content for [revision]. */
    internal fun rendered(revision: Long) {
        if (revision != this.revision) return
        renderedRevision = revision
        if (showing.isNotEmpty()) addWindow()
    }

    private fun addWindow() {
        handler.removeCallbacks(renderTimeout)
        if (visible) return
        val current = runtime ?: return
        try { host.windows.addView(current.view, layout(options!!)) }
        catch (error: Exception) {
            complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, error.message ?: "Could not add the overlay window", false))
            return
        }
        visible = true
        InkOverlays.publishState()
    }

    /** A frame is on screen; the first one after adding the window completes `show`. */
    internal fun presented() {
        if (!visible || showing.isEmpty()) return
        Log.i(TAG, "Overlay $id shown ${SystemClock.uptimeMillis() - requestedAt}ms after the request")
        complete(NativeResult.Success("null"))
    }

    private fun complete(result: NativeResult) {
        val pending = showing.toList()
        showing.clear()
        pending.forEach { it(result) }
    }

    private fun layout(options: OverlayWindowOptions): WindowManager.LayoutParams {
        val bounds = host.windows.maximumWindowMetrics.bounds
        val params = options.layoutParams(host.type, bounds.width(), bounds.height(), host.scale)
        // Keep the hardware acceleration Android added when the window was first attached.
        (runtime?.view?.layoutParams as? WindowManager.LayoutParams)?.let {
            params.flags = params.flags or (it.flags and WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED)
        }
        return params
    }

    private companion object {
        const val TAG = "InkOverlay"
        const val RENDER_TIMEOUT_MS = 1_500L
    }
}
