package com.vandam.ink

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Rect
import android.view.View
import android.view.ViewParent
import android.widget.FrameLayout
import java.nio.ByteBuffer
import kotlin.math.ceil
import kotlin.math.floor

/**
 * Holds the editor in a window whose surface Ink draws. Android draws no views there, so this draws the
 * editor into a bitmap of its own size whenever it changes, and Ink shows that in its next frame.
 */
internal class EditorPixels(
    context: Context,
    private val requestFrame: () -> Unit,
    private val show: EditorPixelsHandler,
) : FrameLayout(context) {
    private var changed = false
    private var preparing = false
    private var bitmap: Bitmap? = null
    private var canvas: Canvas? = null
    private var buffer: ByteBuffer? = null

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun invalidateChildInParent(location: IntArray?, dirty: Rect?): ViewParent? {
        editorChanged()
        return super.invalidateChildInParent(location, dirty)
    }

    override fun requestLayout() {
        super.requestLayout()
        editorChanged()
    }

    private fun editorChanged() {
        if (preparing) return
        changed = true
        if (bitmap != null || getChildAt(0)?.visibility == View.VISIBLE) requestFrame()
    }

    fun update(editor: View) {
        if (editor.visibility != View.VISIBLE) {
            changed = false
            val last = bitmap ?: return
            last.recycle()
            bitmap = null
            canvas = null
            buffer = null
            show(0, 0, 0, 0, null)
            return
        }
        if (!changed || width == 0) return
        preparing = true
        // Ink's frame comes before the window's own layout, which would leave the editor a frame behind.
        if (isLayoutRequested) {
            measure(MeasureSpec.makeMeasureSpec(width, MeasureSpec.EXACTLY), MeasureSpec.makeMeasureSpec(height, MeasureSpec.EXACTLY))
            layout(left, top, right, bottom)
        }
        // Here the editor scrolls to its caret.
        viewTreeObserver.dispatchOnPreDraw()
        preparing = false
        changed = false
        val top = floor(editor.y).toInt()
        val height = ceil(editor.y + editor.height).toInt() - top
        if (editor.width == 0 || height == 0) return
        val target = bitmap?.takeIf { it.width == editor.width && it.height == height }
            ?: Bitmap.createBitmap(editor.width, height, Bitmap.Config.ARGB_8888).also {
                bitmap = it
                canvas = Canvas(it)
                buffer = ByteBuffer.allocateDirect(it.byteCount)
            }
        target.eraseColor(0)
        canvas!!.run {
            save()
            translate(-editor.left.toFloat(), -top.toFloat())
            draw(this)
            restore()
        }
        val pixels = buffer!!
        pixels.rewind()
        target.copyPixelsToBuffer(pixels)
        show(editor.left, top, target.width, height, pixels)
    }
}
