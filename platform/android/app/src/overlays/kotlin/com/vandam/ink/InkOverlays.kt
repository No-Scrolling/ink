package com.vandam.ink

import android.accessibilityservice.AccessibilityService
import android.content.ComponentCallbacks
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.os.Looper
import android.provider.Settings
import android.util.Log
import android.view.WindowManager
import org.json.JSONObject

/** Window options for [InkOverlays.show]. Sizes use Ink layout units. */
sealed class InkOverlayOptions {
    abstract val touchable: Boolean

    /** Cover the whole display, including the status bar area. */
    data class FullScreen(override val touchable: Boolean = true) : InkOverlayOptions()

    /** A window of [height] at the top, centre or bottom of the display, horizontally centred. */
    data class Window(
        val height: Double,
        val width: Double? = null,
        val position: Position = Position.Bottom,
        val offset: Double = 0.0,
        override val touchable: Boolean = true,
    ) : InkOverlayOptions()

    enum class Position { Top, Center, Bottom }

    internal fun toWindowOptions(): OverlayWindowOptions = when (this) {
        is FullScreen -> OverlayWindowOptions.FullScreen(touchable)
        is Window -> OverlayWindowOptions.Sized(height, width, position.name.lowercase(), offset, touchable)
    }
}

/**
 * Shows the app's `[overlays]` entry in a window over other apps. One overlay is visible at a
 * time; showing another ID replaces it. With `host = "accessibility"`, the window also appears
 * above the lock screen.
 *
 * Call these functions on the main thread. They work while the app's screens are closed.
 */
object InkOverlays {
    private var window: OverlayWindow? = null
    private var accessibility: OverlayHost? = null
    private var accessibilityService: AccessibilityService? = null
    private var application: OverlayHost? = null
    /** An application service that was asked to stop; new shows wait for a fresh one. */
    private var retiring: OverlayHost? = null
    private val waitingForService = mutableListOf<(OverlayHost?) -> Unit>()
    private val watchers = mutableSetOf<(String) -> Unit>()
    private var configuration: ComponentCallbacks? = null
    private var nightMode: Int? = null

    /** Shows [id] with [props] once its first frame is ready, replacing any visible overlay. */
    @JvmStatic
    fun show(id: String, props: JSONObject, options: InkOverlayOptions) =
        run(id) { command(InkApplication.context, "show", id, props, options.toWindowOptions(), null, it) }

    /** Replaces the visible overlay's props, its window options, or only its touch mode. */
    @JvmStatic
    @JvmOverloads
    fun update(id: String, props: JSONObject? = null, options: InkOverlayOptions? = null, touchable: Boolean? = null) =
        run(id) { command(InkApplication.context, "update", id, props, options?.toWindowOptions(), touchable, it) }

    /** Hides [id] if it is visible. */
    @JvmStatic
    fun hide(id: String) = run(id) { command(InkApplication.context, "hide", id, null, null, null, it) }

    @JvmStatic
    fun isVisible(id: String): Boolean = window?.let { it.visible && it.id == id } == true

    private fun run(id: String, start: (NativeResultHandler) -> Unit) {
        check(Looper.myLooper() == Looper.getMainLooper()) { "Call InkOverlays on the main thread" }
        var failure: NativeResult.Failure? = null
        var synchronous = true
        start { result ->
            if (result !is NativeResult.Failure) return@start
            if (synchronous) failure = result else Log.w("InkOverlay", "Overlay $id: ${result.message}")
        }
        synchronous = false
        failure?.let { throw IllegalStateException(it.message) }
    }

    internal fun attach(service: AccessibilityService) {
        if (accessibilityService === service) return
        accessibilityService?.let(::detach)
        accessibilityService = service
        accessibility = OverlayHost(service, WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY)
        watchConfiguration(service.applicationContext)
        publishState()
    }

    internal fun detach(service: AccessibilityService) {
        if (accessibilityService !== service) return
        val host = accessibility
        accessibilityService = null
        accessibility = null
        closeWindow(host)
    }

    internal fun command(
        context: Context, operation: String, id: String, props: JSONObject?, options: OverlayWindowOptions?,
        touchable: Boolean?, complete: NativeResultHandler,
    ) {
        try {
            require(id.matches(ID)) { "Invalid overlay ID" }
            when (operation) {
                "hide" -> {
                    val current = window
                    if (current != null && current.id == id) {
                        // Application-host runtimes are released with their window; the service then stops.
                        if (current.host === application) closeWindow(current.host) else current.hide()
                    }
                    publishState()
                    complete(NativeResult.Success("null"))
                }
                "update" -> {
                    val current = window?.takeIf { it.visible && it.id == id }
                        ?: throw IllegalStateException("This overlay is not visible")
                    current.update(props, options, touchable)
                    complete(NativeResult.Success("null"))
                }
                "show" -> {
                    requireNotNull(props) { "show requires props" }
                    requireNotNull(options) { "show requires options" }
                    withHost(context) { host ->
                        if (host == null) {
                            complete(NativeResult.Failure(NativeErrorKind.PERMISSION_DENIED, unavailableMessage(), false))
                            return@withHost
                        }
                        try {
                            // A window from a host that has since changed cannot move; start again on this one.
                            window?.takeIf { it.host !== host }?.let { closeWindow(it.host) }
                            val current = window ?: OverlayWindow(host) { closeWindow(host) }.also { window = it }
                            current.show(id, props, options, complete)
                            publishState()
                        } catch (error: Exception) {
                            complete(failure(error))
                            if (window?.visible != true) closeWindow(host)
                        }
                    }
                }
                else -> complete(NativeResult.Failure(NativeErrorKind.PROTOCOL, "Unknown overlay operation", false))
            }
        } catch (error: Exception) {
            complete(failure(error))
        }
    }

    private fun failure(error: Exception) = NativeResult.Failure(
        if (error is IllegalArgumentException || error is org.json.JSONException) NativeErrorKind.PROTOCOL else NativeErrorKind.UNAVAILABLE,
        error.message ?: "Could not show overlay", false)

    private fun withHost(context: Context, use: (OverlayHost?) -> Unit) {
        accessibility?.let { use(it); return }
        if (!BuildConfig.INK_OVERLAY_APPLICATION || !Settings.canDrawOverlays(context)) { use(null); return }
        application?.let { use(it); return }
        waitingForService += use
        // A retiring service starts the next one when it is destroyed.
        if (waitingForService.size == 1 && retiring == null) startService(context)
    }

    private fun startService(context: Context) {
        try { context.startForegroundService(Intent(context, InkOverlayService::class.java)) }
        catch (error: Exception) {
            Log.e("InkOverlay", "Could not start the overlay service", error)
            serviceStarted(null)
        }
    }

    private fun unavailableMessage() = if (BuildConfig.INK_OVERLAY_APPLICATION) "Display over other apps permission is required"
        else "Turn on this app's accessibility service to show overlays"

    internal fun serviceStarted(host: OverlayHost?) {
        application = host
        val pending = waitingForService.toList()
        waitingForService.clear()
        pending.forEach { it(host) }
        if (host != null) {
            watchConfiguration(host.context.applicationContext)
            if (window?.host !== host) retire(host)
        }
    }

    /** Asks the application service to stop. It no longer hosts windows from this point. */
    private fun retire(host: OverlayHost) {
        if (application === host) application = null
        retiring = host
        InkOverlayService.stop(host.context)
    }

    /** The application service that owned [host] was destroyed. */
    internal fun serviceStopped(host: OverlayHost) {
        if (host === application) {
            // Closed from its notification, or access was revoked.
            application = null
            closeWindow(host)
            serviceStarted(null)
        }
        if (host === retiring) {
            retiring = null
            if (waitingForService.isNotEmpty()) startService(host.context.applicationContext)
        }
    }

    private fun closeWindow(host: OverlayHost?) {
        val current = window?.takeIf { host != null && it.host === host } ?: return
        window = null
        current.close()
        if (host != null && host === application && waitingForService.isEmpty()) retire(host)
        publishState()
    }

    internal val allowed: Boolean get() = accessibility != null ||
        (BuildConfig.INK_OVERLAY_APPLICATION && Settings.canDrawOverlays(InkApplication.context))

    internal fun state(): JSONObject {
        val visible = window?.takeIf { it.visible }
        return JSONObject().put("visible", visible != null).put("id", visible?.id ?: JSONObject.NULL)
    }

    internal fun watch(emit: (String) -> Unit): () -> Unit {
        watchers.add(emit)
        return { watchers.remove(emit) }
    }

    internal fun publishState() {
        val message = JSONObject().put("type", "overlays-changed").put("data", state()).toString()
        watchers.toList().forEach { it(message) }
    }

    internal fun appearanceMessage(context: Context): String {
        val night = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        return JSONObject().put("type", "overlay-appearance")
            .put("colourScheme", if (night == Configuration.UI_MODE_NIGHT_YES) "dark" else "light").toString()
    }

    private fun watchConfiguration(context: Context) {
        if (configuration != null) return
        nightMode = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        configuration = object : ComponentCallbacks {
            override fun onConfigurationChanged(newConfig: Configuration) {
                val mode = newConfig.uiMode and Configuration.UI_MODE_NIGHT_MASK
                if (mode == nightMode) return
                nightMode = mode
                window?.sendAppearance(context)
            }
            @Deprecated("Deprecated in Android")
            override fun onLowMemory() {}
        }.also(context::registerComponentCallbacks)
    }

    private val ID = Regex("[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}")

    /** The `overlays` native module, shared by app screens and the overlay runtime. */
    internal class Adapter(
        private val context: Context,
        private val emit: (String) -> Unit,
        private val local: (operation: String, payload: String) -> Boolean = { _, _ -> false },
    ) : NativeAdapter {
        private var unwatch: (() -> Unit)? = null

        override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) {
            when (operation) {
                "permission" -> complete(NativeResult.Success(allowed.toString()))
                "state" -> complete(NativeResult.Success(state().toString()))
                "watch" -> {
                    if (unwatch == null) unwatch = watch(emit)
                    complete(NativeResult.Success(state().toString()))
                }
                "unwatch" -> {
                    stop()
                    complete(NativeResult.Success("null"))
                }
                else -> {
                    if (local(operation, payload)) { complete(NativeResult.Success("null")); return }
                    if (payload.toByteArray().size > 8192) {
                        complete(NativeResult.Failure(NativeErrorKind.PROTOCOL, "Overlay content exceeds 8 KiB", false))
                        return
                    }
                    try {
                        val input = JSONObject(payload)
                        val options = input.optJSONObject("options")
                        val touchable = options?.takeIf { operation == "update" }?.let(OverlayWindowOptions::touchOnly)
                        command(context, operation, input.getString("id"), input.optJSONObject("props"),
                            options?.takeIf { touchable == null }?.let(OverlayWindowOptions::parse), touchable, complete)
                    } catch (error: Exception) { complete(failure(error)) }
                }
            }
        }

        // Overlay requests complete when the window appears or fails; there is nothing to cancel.
        override fun cancel(requestId: Long) {}

        fun stop() {
            unwatch?.invoke()
            unwatch = null
        }
    }
}
