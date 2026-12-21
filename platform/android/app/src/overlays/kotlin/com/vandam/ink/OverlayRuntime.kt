package com.vandam.ink

import android.content.Context
import android.view.HapticFeedbackConstants
import android.view.View
import org.json.JSONObject

internal class OverlayRuntime(
    context: Context,
    scale: Float,
    private val window: OverlayWindow,
    stop: (String) -> Unit,
) : AutoCloseable {
    private val runtime = InkUiRuntime(context, InkBundle.overlay(context), { InkOverlayModules(context, it, window) }, scale,
        presentOnFirstDraw = true) { error -> stop(error) }
    val view get() = runtime.content

    init {
        try {
            runtime.start()
            runtime.send(InkOverlays.appearanceMessage(context))
        } catch (error: Exception) { runtime.close(); throw error }
    }

    fun setContent(id: String, props: JSONObject, revision: Long) {
        runtime.send(JSONObject().put("type", "overlay-content").put("id", id).put("props", props)
            .put("revision", revision).toString())
    }

    fun send(message: String) = runtime.send(message)

    override fun close() = runtime.close()
}

private class InkOverlayModules(
    private val context: Context,
    private val runtime: InkUiRuntime,
    private val window: OverlayWindow,
) : InkUiModules {
    private val connectivity = ConnectivityAdapter(context) { message -> runtime.send(message) }
    // The app screens own the HTTP cache, which only one engine in a process can open.
    private val network = createNetworkAdapter(context, null)
    private val auth = AuthAdapter(context) { message -> runtime.send(message) }
    private val clipboard = ClipboardAdapter(context)
    private val secureStore = SecureStoreAdapter(context)
    private val app: Map<String, NativeAdapter> = createAppOverlayAdapters(context)
    private val overlays = InkOverlays.Adapter(context, runtime::send) { operation, payload ->
        if (operation == "rendered") {
            window.rendered(JSONObject(payload).getLong("revision"))
            true
        } else false
    }
    private val assets = AssetsAdapter(runtime.bundle)

    override val presentation = object : InkHost.Callbacks {
        override fun presented() = window.presented()
        override fun haptic(view: View) { view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY) }
    }

    override fun adapter(module: String): NativeAdapter? = when (module) {
        "overlays" -> overlays
        "clipboard" -> clipboard
        "secure-store" -> secureStore
        "auth" -> auth
        "connectivity" -> connectivity
        "network" -> network
        else -> app[module]
    }

    override fun scene(request: InkSceneRequest, complete: NativeResultHandler) {
        if (request.kind == 3 && request.module == "assets") assets.execute(request.id, request.operation, request.payload, complete)
        else complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "This native feature is unavailable in an overlay", false))
    }

    override fun cancelScene(requestId: Long) = assets.cancel(requestId)

    override fun resetSession() {
        network.reset()
        connectivity.reset()
    }

    override fun close() {
        connectivity.close()
        network.stop()
        auth.close()
        overlays.stop()
        app.values.forEach { (it as? AutoCloseable)?.close() }
    }
}
