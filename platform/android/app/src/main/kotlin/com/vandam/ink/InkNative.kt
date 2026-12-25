package com.vandam.ink

import android.view.Surface
import java.nio.ByteBuffer

internal interface InkJavaScriptHost {
    fun onJavaScriptReady()
}

// The wrappers of `nativeCall` are inlined here because R8 keeps a call which may load the library.
@Suppress("NOTHING_TO_INLINE")
internal object InkNative {
    init {
        System.loadLibrary("ink_android")
    }

    /** The calls which take at most one number and give one back; the numbers are those in `android.rs`. */
    @JvmStatic
    external fun nativeCall(handle: Long, method: Int, argument: Long): Long

    /** Start preparing Vulkan before an engine exists. The next engine with this cache directory adopts it. */
    @JvmStatic
    external fun nativePrewarm(cacheDirectory: String)

    /** Release a prepared renderer that no engine adopted. */
    inline fun nativeDiscardPrewarm() {
        nativeCall(0, 0, 0)
    }

    @JvmStatic
    external fun nativeCreate(cacheDirectory: String): Long

    inline fun nativeSetViewportScale(handle: Long, scale: Float) {
        nativeCall(handle, 15, scale.toRawBits().toLong())
    }

    @JvmStatic
    external fun nativeTakeJavaScriptError(handle: Long): String?

    @JvmStatic
    external fun nativeRefreshJavaScript(handle: Long, source: String): Boolean

    @JvmStatic
    external fun nativeStartJavaScript(
        handle: Long, source: String?, icons: ByteArray?, assets: android.content.res.AssetManager,
        storePath: String, filesPath: String, host: InkJavaScriptHost, bundle: String,
    ): Boolean

    inline fun nativeDrainJavaScript(handle: Long): Boolean = nativeCall(handle, 9, 0) != 0L

    inline fun nativeIsLightAppearance(handle: Long): Boolean = nativeCall(handle, 10, 0) != 0L

    @JvmStatic
    external fun nativeTakeJavaScriptCalls(handle: Long): Array<String>?

    @JvmStatic
    external fun nativeTakeJavaScriptBytes(handle: Long, id: Long): ByteArray?

    @JvmStatic
    external fun nativeJavaScriptReceiveBytes(handle: Long, message: String, bytes: ByteArray): Boolean

    @JvmStatic
    external fun nativePlaybackClock(handle: Long, controller: Long, position: Float, duration: Float, playing: Boolean, speed: Float): Boolean
    @JvmStatic
    external fun nativeCaptureState(handle: Long, controller: Long, value: String): Boolean
    inline fun nativeRemovePlaybackClock(handle: Long, controller: Long) {
        nativeCall(handle, 16, controller)
    }

    @JvmStatic
    external fun nativeJavaScriptReceive(handle: Long, message: String)

    @JvmStatic
    external fun nativePrimaryFont(): ByteBuffer

    inline fun nativePrimaryFontIndex(): Int = nativeCall(0, 1, 0).toInt()

    @JvmStatic
    // 0: failed, 1: attached, 2: renderer preparation pending.
    external fun nativeAttachSurface(
        handle: Long,
        surface: Surface,
        width: Int,
        height: Int,
    ): Int

    inline fun nativeSetKeyboardInset(handle: Long, height: Int): Boolean = nativeCall(handle, 14, height.toLong()) != 0L

    @JvmStatic
    external fun nativeSetDisplayCutouts(handle: Long, bounds: IntArray): Boolean

    @JvmStatic
    external fun nativeResize(handle: Long, width: Int, height: Int)

    inline fun nativeImageWaitRemaining(handle: Long): Long = nativeCall(handle, 5, 0)

    inline fun nativeHasSceneAnimations(handle: Long): Boolean = nativeCall(handle, 6, 0) != 0L
    /** Milliseconds until the scene changes on its own, zero for every frame, or -1 when idle. */
    inline fun nativeNextSceneFrame(handle: Long): Long = nativeCall(handle, 4, 0)
    inline fun nativeAnimateScene(handle: Long): Boolean = nativeCall(handle, 7, 0) != 0L
    /** Queue a buffer for the next frame even if it looks like the one on the screen. */
    inline fun nativeRedraw(handle: Long) {
        nativeCall(handle, 22, 0)
    }
    inline fun nativeFrameReady(handle: Long): Boolean = nativeCall(handle, 8, 0) != 0L

    @JvmStatic
    external fun nativeCanPresentPointerMove(handle: Long, id: Int, y: Float): Boolean

    @JvmStatic
    external fun nativePointer(
        handle: Long,
        action: Int,
        id: Int,
        x: Float,
        y: Float,
    ): Int

    @JvmStatic
    external fun nativeImagePinchBegin(handle: Long, x: Float, y: Float): Int

    @JvmStatic
    external fun nativeImagePinchUpdate(
        handle: Long,
        scale: Float,
        x: Float,
        y: Float,
    ): Int

    inline fun nativeImagePinchEnd(handle: Long) {
        nativeCall(handle, 18, 0)
    }

    @JvmStatic
    external fun nativeImageZoomTarget(handle: Long, x: Float, y: Float): Long

    @JvmStatic
    external fun nativeImageDoubleTap(
        handle: Long,
        x: Float,
        y: Float,
    ): Int

    @JvmStatic
    external fun nativeScrollBy(handle: Long, delta: Float): Int

    @JvmStatic
    external fun nativeRender(handle: Long): String

    @JvmStatic
    external fun nativeInstallSystemGlyph(
        handle: Long,
        requestId: Long,
        pixels: IntArray,
    ): Boolean

    inline fun nativeBack(handle: Long): Boolean = nativeCall(handle, 11, 0) != 0L

    @JvmStatic
    external fun nativeCameraPortal(handle: Long): String?

    @JvmStatic
    external fun nativeCompletePixels(handle: Long, requestId: Long, width: Int, height: Int, rgba: ByteArray): Boolean

    inline fun nativeCameraReviewReady(handle: Long): Boolean = nativeCall(handle, 3, 0) != 0L

    @JvmStatic
    external fun nativeVideoPortal(handle: Long): String?
    @JvmStatic
    external fun nativeMapPortal(handle: Long): String?

    inline fun nativeTextInputState(handle: Long): Int = nativeCall(handle, 17, 0).toInt()

    @JvmStatic
    external fun nativeTextInputContext(handle: Long): String

    @JvmStatic
    external fun nativeTextInput(handle: Long, action: Int, value: String?): Boolean

    /** Draw these premultiplied pixels over the scene, or nothing for a null buffer. */
    @JvmStatic
    external fun nativeTextEditor(handle: Long, x: Int, y: Int, width: Int, height: Int, pixels: ByteBuffer?)

    @JvmStatic
    external fun nativeNextRequest(handle: Long): String?

    @JvmStatic
    external fun nativeCompleteFile(
        handle: Long,
        requestId: Long,
        path: String,
    ): Int

    @JvmStatic
    external fun nativeCompleteAsset(
        handle: Long,
        requestId: Long,
        assets: android.content.res.AssetManager,
        path: String,
    ): Int

    @JvmStatic
    external fun nativeCompleteEncoded(
        handle: Long,
        requestId: Long,
        bytes: ByteArray,
        size: Int,
    ): Int

    @JvmStatic
    external fun nativeFailRequest(
        handle: Long,
        requestId: Long,
        kind: Int,
        message: String,
        retryable: Boolean,
    ): Boolean

    inline fun nativeCompleteAction(handle: Long, requestId: Long): Boolean = nativeCall(handle, 13, requestId) != 0L

    @JvmStatic
    external fun nativeMediaPreviewNeeded(url: String): Boolean

    @JvmStatic
    external fun nativeMediaPreviewStore(url: String, bytes: ByteArray): Boolean

    @JvmStatic
    external fun nativeAudioActivate(
        handle: Long,
        controller: Long,
        kind: String,
        config: String,
    ): Boolean

    inline fun nativeAudioDeactivate(handle: Long, controller: Long) {
        nativeCall(handle, 19, controller)
    }

    inline fun nativeAudioSetEnabled(handle: Long, controller: Long, enabled: Boolean): Boolean = nativeCall(handle, 20, controller shl 1 or if (enabled) 1L else 0L) != 0L

    inline fun nativeAudioObserve(handle: Long, controller: Long, observed: Boolean): Boolean = nativeCall(handle, 21, controller shl 1 or if (observed) 1L else 0L) != 0L

    @JvmStatic
    external fun nativeAudioSamples(
        handle: Long,
        samples: ShortArray,
        sampleRate: Int,
    ): Boolean

    inline fun nativeDetachSurface(handle: Long) {
        nativeCall(handle, 12, 0)
    }

    inline fun nativeDestroy(handle: Long) {
        nativeCall(handle, 2, 0)
    }

}
