package com.vandam.ink

import android.graphics.PixelFormat
import android.view.Gravity
import android.view.WindowManager
import org.json.JSONObject
import kotlin.math.roundToInt

/** Window placement and touch handling for the overlay. Sizes use Ink layout units. */
internal sealed class OverlayWindowOptions {
    abstract val touchable: Boolean
    abstract fun withTouchable(touchable: Boolean): OverlayWindowOptions

    data class FullScreen(override val touchable: Boolean = true) : OverlayWindowOptions() {
        override fun withTouchable(touchable: Boolean) = copy(touchable = touchable)
    }

    data class Sized(
        val height: Double,
        val width: Double? = null,
        val position: String = "bottom",
        val offset: Double = 0.0,
        override val touchable: Boolean = true,
    ) : OverlayWindowOptions() {
        init {
            require(height.isFinite() && height > 0) { "height must be positive" }
            require(width == null || (width.isFinite() && width > 0)) { "width must be positive" }
            require(position in setOf("top", "center", "bottom")) { "Invalid overlay position" }
            require(offset.isFinite() && offset >= 0) { "Invalid overlay offset" }
        }
        override fun withTouchable(touchable: Boolean) = copy(touchable = touchable)
    }

    /** Builds the window's layout. Keyboard focus always stays with the app behind the window. */
    fun layoutParams(type: Int, displayWidth: Int, displayHeight: Int, scale: Float): WindowManager.LayoutParams {
        var flags = WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL
        if (!touchable) flags = flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
        val params = when (this) {
            is FullScreen -> WindowManager.LayoutParams(
                WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT, type,
                flags or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN, PixelFormat.OPAQUE,
            ).apply {
                gravity = Gravity.TOP or Gravity.START
                layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                fitInsetsTypes = 0
            }
            is Sized -> {
                fun pixels(name: String, value: Double, limit: Int): Int {
                    val result = (value * scale).roundToInt()
                    require(result in 1..limit) { "$name exceeds the display" }
                    return result
                }
                val width = pixels("width", width ?: (displayWidth / scale.toDouble()), displayWidth)
                val height = pixels("height", height, displayHeight)
                val maxOffset = (displayHeight - height) / if (position == "center") 2 else 1
                require(offset * scale <= maxOffset) { "Invalid overlay offset" }
                WindowManager.LayoutParams(width, height, type, flags, PixelFormat.OPAQUE).apply {
                    gravity = Gravity.CENTER_HORIZONTAL or when (position) {
                        "top" -> Gravity.TOP
                        "bottom" -> Gravity.BOTTOM
                        else -> Gravity.CENTER_VERTICAL
                    }
                    y = (offset * scale).roundToInt()
                }
            }
        }
        params.title = "Ink overlay"
        return params
    }

    companion object {
        private val sizeKeys = setOf("width", "height", "position", "offset")

        /** Parses JavaScript options. `fullScreen` cannot be combined with size or position. */
        fun parse(json: JSONObject): OverlayWindowOptions {
            val keys = json.keys().asSequence().filter { !json.isNull(it) }.toSet()
            for (key in keys) require(key in sizeKeys || key == "fullScreen" || key == "touchable") { "Unknown overlay option: $key" }
            val touchable = if ("touchable" in keys) json.get("touchable") as? Boolean
                ?: throw IllegalArgumentException("touchable must be true or false") else true
            if ("fullScreen" in keys) {
                require(json.get("fullScreen") == true) { "fullScreen must be true when set" }
                require(keys.none(sizeKeys::contains)) { "fullScreen cannot be combined with width, height, position or offset" }
                return FullScreen(touchable)
            }
            fun number(name: String): Double? = if (name in keys) {
                (json.get(name) as? Number)?.toDouble() ?: throw IllegalArgumentException("$name must be a number")
            } else null
            val position = if ("position" in keys) json.get("position") as? String
                ?: throw IllegalArgumentException("Invalid overlay position") else "bottom"
            return Sized(number("height") ?: throw IllegalArgumentException("height is required unless fullScreen is true"),
                number("width"), position, number("offset") ?: 0.0, touchable)
        }

        /** The new touch mode when [json] only sets `touchable`, as `update(props, { touchable })` does. */
        fun touchOnly(json: JSONObject): Boolean? {
            val keys = json.keys().asSequence().filter { !json.isNull(it) }.toList()
            if (keys != listOf("touchable")) return null
            return json.get("touchable") as? Boolean ?: throw IllegalArgumentException("touchable must be true or false")
        }
    }
}
