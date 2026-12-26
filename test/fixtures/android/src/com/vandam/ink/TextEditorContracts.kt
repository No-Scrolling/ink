package com.vandam.ink

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.os.Bundle
import android.view.Choreographer
import android.view.SurfaceHolder
import android.widget.FrameLayout
import org.json.JSONObject
import java.nio.ByteBuffer

/** A window whose surface the app takes, in which Android draws no views. */
class TextEditorContractActivity : Activity() {
    internal class Frame(val x: Int, val y: Int, val width: Int, val height: Int, val pixels: ByteArray) {
        fun hasInk(from: Int, until: Int) = (0 until height).any { y -> (from until until).any { x -> pixels[(y * width + x) * 4 + 3] != 0.toByte() } }
    }

    internal lateinit var adapter: TextInputAdapter
    /** What each of Ink's frames would show, or null where the field has closed. */
    internal val frames = mutableListOf<Frame?>()
    internal val edits = mutableListOf<TextEdit>()
    internal var inset = 0
    private var requested = false

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        window.setDecorFitsSystemWindows(false)
        window.takeSurface(object : SurfaceHolder.Callback2 {
            override fun surfaceCreated(holder: SurfaceHolder) = Unit
            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = Unit
            override fun surfaceDestroyed(holder: SurfaceHolder) = Unit
            override fun surfaceRedrawNeeded(holder: SurfaceHolder) = Unit
        })
        val root = FrameLayout(this)
        adapter = createTextInputAdapter(this, root, { edits += it }, { Typeface.DEFAULT }, { inset = it }, ::requestFrame) { x, y, width, height, pixels ->
            frames += pixels?.let { Frame(x, y, width, height, bytes(it, width * height * 4)) }
        }
        setContentView(root)
    }

    private fun bytes(buffer: ByteBuffer, size: Int) = ByteArray(size).also { buffer.duplicate().apply { rewind() }.get(it) }

    private fun requestFrame() {
        if (requested) return
        requested = true
        Choreographer.getInstance().postFrameCallback { requested = false; adapter.beforeFrame(); adapter.framePresented() }
    }

    override fun onDestroy() {
        adapter.close()
        super.onDestroy()
    }
}

internal class TextEditorContracts(private val instrumentation: Instrumentation) {
    fun run(test: (String, () -> Unit) -> Unit) {
        test("a text field in Ink's own window opens the keyboard and shows what is typed", ::typing)
        test("a long text shows its caret in the first frame after it changes", ::scrolling)
        test("a password shows as dots, whatever its letters", ::password)
        test("a closed text field leaves with the frame that replaces it and draws no more", ::closing)
    }

    private val left = 94
    private val width = 600

    private fun context(id: Int, text: String) = JSONObject().put("id", id).put("text", text).put("placeholder", "")
        .put("hintColour", Color.GRAY).put("cursor", text.length).put("nativeEditor", true)
        .put("editor", JSONObject().put("x", left).put("y", 150).put("width", width).put("height", 70).put("fontSize", 60)
            .put("lineHeight", 70).put("baseline", 54.0).put("bottomPadding", 20)).toString()

    private fun <T> onMain(action: () -> T): T {
        var result: Result<T>? = null
        instrumentation.runOnMainSync { result = runCatching(action) }
        return result!!.getOrThrow()
    }

    private fun waitFor(message: String, condition: () -> Boolean) {
        repeat(100) {
            if (onMain(condition)) return
            Thread.sleep(50)
        }
        error(message)
    }

    private fun withField(text: String, mode: Int = 0, test: (TextEditorContractActivity) -> Unit) {
        val activity = instrumentation.startActivitySync(Intent(instrumentation.targetContext, TextEditorContractActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) as TextEditorContractActivity
        try {
            waitFor("The window did not take focus") { activity.hasWindowFocus() }
            onMain {
                activity.adapter.sync(true, 2, mode)
                activity.adapter.syncContext(context(1, text))
            }
            waitFor("The field was not drawn") { activity.frames.isNotEmpty() }
            test(activity)
        } finally {
            onMain { activity.finish() }
            instrumentation.waitForIdleSync()
        }
    }

    private fun typing() = withField("") { activity ->
        waitFor("The keyboard did not open") { activity.inset > 0 }
        check(onMain { activity.frames.last()!!.run { x == left && y in 100..150 && width == this@TextEditorContracts.width } })
        instrumentation.sendStringSync("ink")
        waitFor("The typed text did not arrive") {
            activity.edits.filterIsInstance<TextEdit.Update>().lastOrNull()?.let { JSONObject(it.payload).getString("value").lowercase() } == "ink"
        }
        // Past the caret of an empty field, but within three letters of this size.
        waitFor("The typed text was not drawn") { activity.frames.last()!!.hasInk(30, 60) }
    }

    private fun scrolling() = withField("short") { activity ->
        waitFor("The keyboard did not open") { activity.inset > 0 }
        check(!onMain { activity.frames.last()!!.hasInk(width - 60, width) })
        val before = onMain {
            activity.adapter.syncContext(context(1, "a text that is far too long for its field to show at once"))
            activity.frames.size
        }
        waitFor("The new text was not drawn") { activity.frames.size > before }
        check(onMain { activity.frames[before]!!.hasInk(width - 60, width) }) { "The first frame did not show the end of the text" }
    }

    private fun password() {
        // A letter which was just typed shows for a moment.
        fun picture(text: String, mode: Int): ByteArray {
            var last = ByteArray(0)
            withField(text, mode) { activity ->
                Thread.sleep(2000)
                // Without the caret at the end, which blinks.
                last = onMain { activity.frames.last()!!.run { ByteArray(height * 60) { pixels[(it / 60 * width + it % 60) * 4 + 3] } } }
            }
            return last
        }
        check(picture("WWWW", 0).any { it != 0.toByte() }) { "The text was not drawn" }
        check(!picture("WWWW", 0).contentEquals(picture("iiii", 0))) { "Different text looks the same" }
        check(picture("WWWW", 3).any { it != 0.toByte() }) { "The password was not drawn" }
        check(picture("WWWW", 3).contentEquals(picture("iiii", 3))) { "The password can be read" }
    }

    private fun closing() = withField("text") { activity ->
        waitFor("The keyboard did not open") { activity.inset > 0 }
        val last = onMain {
            activity.adapter.sync(false, 2, 0)
            activity.adapter.syncContext("")
            check(activity.frames.last() != null) { "The field left before the frame that replaces it" }
            activity.adapter.beforeFrame()
            check(activity.frames.last() == null) { "The frame that replaces the field still showed it" }
            activity.frames.size
        }
        Thread.sleep(1500)
        check(onMain { activity.frames.size } == last) { "A closed field was drawn again" }
        check(!onMain { activity.adapter.hasEditor })
        check(onMain { activity.inset } == 0)
    }
}
