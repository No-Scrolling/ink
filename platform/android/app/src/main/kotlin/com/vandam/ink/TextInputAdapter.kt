package com.vandam.ink

internal sealed interface TextEdit {
    data class Update(val payload: String) : TextEdit
    data object Submit : TextEdit
    data object Dismiss : TextEdit
}

internal interface TextInputAdapter {
    val hasEditor: Boolean get() = false
    fun sync(active: Boolean, action: Int, numeric: Boolean)
    fun setLightAppearance(light: Boolean)
    fun dismiss(): Boolean
    fun syncContext(context: String) {}
    /** Called before each frame of Ink's, which then shows the editor's present state. */
    fun beforeFrame() {}
    fun framePresented() {}
    fun pause() { close() }
    fun close() {}
}

internal typealias TextEditHandler = (TextEdit) -> Unit
/** Takes the place and the premultiplied pixels of the editor, or null once it has closed. */
internal typealias EditorPixelsHandler = (x: Int, y: Int, width: Int, height: Int, pixels: java.nio.ByteBuffer?) -> Unit
