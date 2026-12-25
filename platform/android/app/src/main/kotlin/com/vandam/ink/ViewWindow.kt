package com.vandam.ink

import android.annotation.SuppressLint
import android.app.Activity
import android.graphics.PixelFormat
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.FrameLayout

/**
 * Where the camera, videos and maps go when Ink fills the activity's own window, in which Android draws no
 * views. A window over that one holds them, and exists only while one of them is visible.
 */
internal class ViewWindow(private val activity: Activity) : FrameLayout(activity) {
    private val windows = activity.getSystemService(WindowManager::class.java)
    private var shown = false
    private val removeWhenEmpty = Runnable { if (!hasVisibleView()) remove() }

    init {
        // The lowest view takes the touches that the others leave, as Ink's own view does under them.
        addView(object : View(activity) {
            @SuppressLint("ClickableViewAccessibility")
            override fun dispatchTouchEvent(event: MotionEvent) = activity.dispatchTouchEvent(event)
        }, LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    }

    override fun onViewAdded(child: View) {
        super.onViewAdded(child)
        update()
    }

    override fun onViewRemoved(child: View) {
        super.onViewRemoved(child)
        update()
    }

    private fun visibleViews() = (1 until childCount).map(::getChildAt).filter { it.visibility == VISIBLE }

    private fun hasVisibleView() = visibleViews().isNotEmpty()

    override fun onWindowVisibilityChanged(visibility: Int) {
        super.onWindowVisibilityChanged(visibility)
        // A paused video has no new frame to show after the app was away. Its texture takes up the last one
        // again only when its own visibility changes.
        if (visibility == VISIBLE) visibleViews().forEach {
            it.visibility = INVISIBLE
            it.visibility = VISIBLE
        }
    }

    /** Call after views in here were shown or hidden. */
    fun update() {
        if (!hasVisibleView()) {
            // A view may only be changing its place.
            if (shown) { removeCallbacks(removeWhenEmpty); post(removeWhenEmpty) }
            return
        }
        val owner = activity.window.decorView
        if (shown) return
        if (!owner.isAttachedToWindow) {
            owner.post { update() }
            return
        }
        shown = true
        windows.addView(this, WindowManager.LayoutParams(WindowManager.LayoutParams.TYPE_APPLICATION_PANEL,
            WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED or WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT).apply {
            token = owner.windowToken
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            setFitInsetsTypes(0)
        })
    }

    fun remove() {
        if (!shown) return
        shown = false
        removeCallbacks(removeWhenEmpty)
        windows.removeViewImmediate(this)
    }
}
