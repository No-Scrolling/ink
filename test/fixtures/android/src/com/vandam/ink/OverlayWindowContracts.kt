package com.vandam.ink

import android.view.Gravity
import android.view.WindowManager.LayoutParams
import org.json.JSONObject

internal class OverlayWindowContracts {
    fun run(test: (String, () -> Unit) -> Unit) {
        test("full-screen overlays cover the status bar and cutout area", ::fullScreen)
        test("overlay windows take touches and leave keyboard focus with the app behind", ::touch)
        test("overlay options reject full screen with a size and other invalid shapes", ::validation)
    }

    private val type = LayoutParams.TYPE_ACCESSIBILITY_OVERLAY

    private fun fullScreen() {
        val params = OverlayWindowOptions.parse(JSONObject("""{"fullScreen":true}""")).layoutParams(type, 1080, 1240, 2.55f)
        check(params.width == LayoutParams.MATCH_PARENT && params.height == LayoutParams.MATCH_PARENT)
        check(params.flags and LayoutParams.FLAG_LAYOUT_IN_SCREEN != 0)
        check(params.fitInsetsTypes == 0) { "full-screen windows must ignore system bar insets" }
        check(params.layoutInDisplayCutoutMode == LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS)
        check(params.gravity == Gravity.TOP or Gravity.START && params.type == type)
    }

    private fun touch() {
        val params = OverlayWindowOptions.parse(JSONObject("""{"height":40,"position":"top"}""")).layoutParams(type, 1080, 1240, 2.55f)
        check(params.flags and LayoutParams.FLAG_NOT_TOUCHABLE == 0)
        check(params.flags and LayoutParams.FLAG_NOT_FOCUSABLE != 0) { "overlays must leave keyboard focus with the app behind" }
        check(params.flags and LayoutParams.FLAG_NOT_TOUCH_MODAL != 0) { "touches outside the window must reach the app behind" }
        check(runCatching { OverlayWindowOptions.parse(JSONObject("""{"height":40,"touchable":false}""")) }.isFailure)
    }

    private fun validation() {
        // 360 × 100 layout units at the LP3 scale of 2.55 pixels per unit.
        val params = OverlayWindowOptions.parse(JSONObject("""{"width":360,"height":100,"position":"top","offset":12}"""))
            .layoutParams(type, 1080, 1240, 2.55f)
        check(params.width == 918 && params.height == 255 && params.y == 31) { "${params.width}x${params.height}+${params.y}" }
        check(params.gravity == Gravity.CENTER_HORIZONTAL or Gravity.TOP)
        for (invalid in listOf("""{"fullScreen":true,"height":100}""", """{"fullScreen":true,"position":"top"}""",
            """{"fullScreen":false,"height":100}""", """{"width":100}""", """{"height":100,"colour":"red"}""",
            """{"height":100,"position":"left"}""", """{"height":-1}""")) {
            check(runCatching { OverlayWindowOptions.parse(JSONObject(invalid)) }.isFailure) { "Accepted $invalid" }
        }
        check(runCatching { OverlayWindowOptions.parse(JSONObject("""{"height":10000}""")).layoutParams(type, 1080, 1240, 2.55f) }.isFailure)
    }
}
