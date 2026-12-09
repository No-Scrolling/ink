package com.vandam.ink

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.Settings

internal fun createOverlaysAdapter(activity: Activity, emit: (String) -> Unit): OverlaysAdapter = InkOverlaysAdapter(activity, emit)

/** The app screen's `overlays` module, which can also open the access settings. */
private class InkOverlaysAdapter(private val activity: Activity, emit: (String) -> Unit) : OverlaysAdapter {
    private val overlays = InkOverlays.Adapter(activity, emit)
    private var permission: Pair<Long, NativeResultHandler>? = null

    override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) {
        if (operation != "request-permission") { overlays.execute(requestId, operation, payload, complete); return }
        if (InkOverlays.allowed) { complete(NativeResult.Success("null")); return }
        if (permission != null) { complete(NativeResult.Failure(NativeErrorKind.BUSY, "Overlay access settings are already open", true)); return }
        try {
            permission = requestId to complete
            activity.startActivity(
                if (BuildConfig.INK_OVERLAY_APPLICATION) Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:${activity.packageName}"))
                else Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        } catch (error: Exception) {
            permission = null
            complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, error.message ?: "Overlay settings are unavailable", false))
        }
    }

    override fun resume() {
        val current = permission ?: return
        permission = null
        current.second(NativeResult.Success("null"))
    }

    override fun cancel(requestId: Long) {
        if (permission?.first == requestId) permission = null
    }

    override fun stop() {
        overlays.stop()
        permission = null
    }
}
