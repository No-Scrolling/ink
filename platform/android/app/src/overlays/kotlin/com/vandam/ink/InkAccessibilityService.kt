package com.vandam.ink

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.view.KeyEvent
import android.view.accessibility.AccessibilityEvent

/**
 * App code that runs inside Ink's accessibility service, for apps built with
 * `host = "accessibility"`. Return one from `createAppAccessibility` in `android/kotlin/`.
 */
interface AppAccessibility {
    /** Accessibility event types to receive, such as [AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED]. */
    val eventTypes: Int get() = 0
    fun onAccessibilityEvent(event: AccessibilityEvent) {}
    /** Return `true` to consume the key so other apps do not receive it. */
    fun onKeyEvent(event: KeyEvent): Boolean = false
    fun onScreenOn() {}
    fun onScreenOff() {}
    /** The user unlocked the keyguard. */
    fun onUserPresent() {}
    /** The service is stopping; release anything [AppAccessibility] holds. */
    fun onDestroy() {}
}

/** Hosts the overlay above the lock screen and runs the app's [AppAccessibility], if it has one. */
class InkAccessibilityService : AccessibilityService() {
    private var app: AppAccessibility? = null
    private val screen = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val app = app ?: return
            when (intent.action) {
                Intent.ACTION_SCREEN_ON -> app.onScreenOn()
                Intent.ACTION_SCREEN_OFF -> app.onScreenOff()
                Intent.ACTION_USER_PRESENT -> app.onUserPresent()
            }
        }
    }

    override fun onServiceConnected() {
        InkOverlays.attach(this)
        val app = createAppAccessibility(this) ?: return
        this.app = app
        serviceInfo = serviceInfo.apply {
            eventTypes = app.eventTypes
            // Ink declares key filtering only for apps that define createAppAccessibility.
            if (BuildConfig.INK_ACCESSIBILITY_KEYS) flags = flags or AccessibilityServiceInfo.FLAG_REQUEST_FILTER_KEY_EVENTS
        }
        registerReceiver(screen, IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_ON)
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_USER_PRESENT)
        }, RECEIVER_EXPORTED)
    }

    override fun onKeyEvent(event: KeyEvent): Boolean = app?.onKeyEvent(event) == true

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        if (event != null) app?.onAccessibilityEvent(event)
    }

    override fun onInterrupt() {}

    override fun onUnbind(intent: Intent?): Boolean {
        stop()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        stop()
        super.onDestroy()
    }

    private fun stop() {
        app?.let {
            unregisterReceiver(screen)
            it.onDestroy()
        }
        app = null
        InkOverlays.detach(this)
    }
}
