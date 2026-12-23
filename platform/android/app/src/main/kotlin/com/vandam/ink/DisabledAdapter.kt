package com.vandam.ink

/** Answers for a module which the app does not package. */
internal class DisabledAdapter(private val message: String, private val retryable: Boolean = false) : NativeControllerAdapter {
    override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) =
        complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, message, retryable))
    override fun executeController(controller: Long, operation: String, payload: String, complete: NativeResultHandler) =
        execute(controller, operation, payload, complete)
    override fun cancel(requestId: Long) = Unit
}

// One function for each module, so that R8 drops the answers of packaged modules.
internal fun disabledAudio() = DisabledAdapter("Audio is not enabled")
internal fun disabledBackground() = DisabledAdapter("Background work is not enabled")
internal fun disabledBarcode() = DisabledAdapter("Barcode generation is not enabled")
internal fun disabledCamera() = DisabledAdapter("Camera is not enabled")
internal fun disabledConnections() = DisabledAdapter("Connections are not enabled")
internal fun disabledContacts() = DisabledAdapter("Contacts are not enabled for this app")
internal fun disabledDownloads() = DisabledAdapter("Downloads are not enabled")
internal fun disabledFiles() = DisabledAdapter("Files are not included in this app")
internal fun disabledLightSdk() = DisabledAdapter("Light SDK is not enabled", true)
internal fun disabledLocation() = DisabledAdapter("Location is not enabled")
internal fun disabledMaps() = DisabledAdapter("Maps are not enabled")
internal fun disabledNetwork() = DisabledAdapter("Networking is not enabled", true)
internal fun disabledNfc() = DisabledAdapter("NFC is not enabled for this app")
internal fun disabledNotifications() = DisabledAdapter("Notifications are not packaged")
internal fun disabledOverlays() = DisabledAdapter("Overlay support is not included in this app")
internal fun disabledToolManager() = DisabledAdapter("Tool Manager is not enabled")
internal fun disabledVibration() = DisabledAdapter("Vibration is not enabled for this app")
internal fun disabledVideo() = DisabledAdapter("Video playback is not enabled")
