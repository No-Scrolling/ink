package com.vandam.ink

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.fonts.Font
import android.graphics.fonts.FontFamily
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import org.json.JSONObject

internal class InkActivityBindings(
    private val activity: Activity,
    private val runtime: InkUiRuntime,
    private val createAppAdapters: () -> Map<String, NativeAdapter>,
) : InkUiModules {
    // Parts which are created on first use keep a plain field, so that R8 can drop each unused one.
    // Text fields draw with Ink's own primary font, so editing matches the text around them.
    private var typeface: Typeface? = null
    private val primaryTypeface get() = typeface ?: run {
        val font = Font.Builder(InkNative.nativePrimaryFont()).setTtcIndex(InkNative.nativePrimaryFontIndex()).build()
        Typeface.CustomFallbackBuilder(FontFamily.Builder(font).build()).build()
    }.also { typeface = it }
    private val engineHandle get() = runtime.handle
    private val inkView get() = runtime.view
    val root = FrameLayout(activity).apply {
        addView(runtime.content, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    }
    private var clipboardInstance: ClipboardAdapter? = null
    private val clipboardAdapter get() = clipboardInstance ?: ClipboardAdapter(activity).also { clipboardInstance = it }
    private var permissionsInstance: PermissionsAdapter? = null
    private val permissionsAdapter get() = permissionsInstance ?: PermissionsAdapter(activity, lightSdkAdapter!!).also { permissionsInstance = it }
    private var usesPermissions = false
    private val lightSdkAdapter: LightSdkAdapter?
    private var contacts: ContactsAdapter? = null
    private val contactsAdapter get() = contacts ?: createContactsAdapter(activity).also { contacts = it }
    private var vibrationInstance: VibrationAdapter? = null
    private val vibrationAdapter get() = vibrationInstance ?: createVibrationAdapter(activity) { lightSdkAdapter?.hapticsEnabled != false }.also { vibrationInstance = it }
    private var assetsInstance: AssetsAdapter? = null
    private val assetsAdapter get() = assetsInstance ?: AssetsAdapter(runtime.bundle).also { assetsInstance = it }
    private var barcode: BarcodeAdapter? = null
    private val barcodeAdapter get() = barcode ?: createBarcodeAdapter(activity).also { barcode = it }
    private val networkAdapter: NetworkAdapter?
    private val audioAdapter: AudioAdapter?
    private val locationAdapter: LocationAdapter?
    private val nfcAdapter: NfcAdapter?
    private val backgroundAdapter: BackgroundAdapter?
    private val cameraAdapter: CameraAdapter?
    private val mapsAdapter: MapsAdapter?
    private val videoAdapter: VideoAdapter?
    private var cameraPortal: CameraPortal? = null
    private var videoPortal: VideoPortal? = null
    private var mapPortal: MapPortal? = null
    private var toolManager: ToolManagerAdapter? = null
    private val toolManagerAdapter get() = toolManager ?: createToolManagerAdapter(activity).also { toolManager = it }
    private var files: FilesAdapter? = null
    private val filesAdapter get() = files ?: createFilesAdapter(activity, { runtime.send(it) }).also { files = it }
    private var appAdapters: Map<String, NativeAdapter>? = null
    private val appNativeAdapters get() = appAdapters ?: createAppAdapters().also { appAdapters = it }
    private var secureStoreInstance: SecureStoreAdapter? = null
    private val secureStoreAdapter get() = secureStoreInstance ?: SecureStoreAdapter(activity).also { secureStoreInstance = it }
    private var authInstance: AuthAdapter? = null
    private val authAdapter get() = authInstance ?: AuthAdapter(activity, { runtime.send(it) }).also { authInstance = it }
    private var externalInstance: ExternalAdapter? = null
    private val externalAdapter get() = externalInstance ?: ExternalAdapter(activity).also { externalInstance = it }
    private var overlays: OverlaysAdapter? = null
    private val overlaysAdapter get() = overlays ?: createOverlaysAdapter(activity, { runtime.send(it) }).also { overlays = it }
    private var downloads: DownloadsAdapter? = null
    private val downloadsAdapter get() = downloads ?: createDownloadsAdapter(activity, { controller, value -> runtime.updateController(controller, value) }).also { downloads = it }
    private var connectivityInstance: ConnectivityAdapter? = null
    private val connectivityAdapter get() = connectivityInstance ?: ConnectivityAdapter(activity, { runtime.send(it) }).also { connectivityInstance = it }
    private val textInputAdapter: TextInputAdapter?
    private val notificationsAdapter: NotificationsAdapter?
    private var adaptersWarmed = false
    override val presentation = object : InkHost.Callbacks {
        override fun changed() { syncNativePortals(); syncTextInput() }
        override fun beforeRender() { if (textInputAdapter?.hasEditor == true) syncTextInput() }
        override fun presented() {
            textInputAdapter?.framePresented()
            if (!adaptersWarmed) {
                adaptersWarmed = true
                networkAdapter?.warm()
                audioAdapter?.warm()
            }
        }
        override fun haptic(view: View) = performHaptic(view)
    }

    init {
        textInputAdapter = createTextInputAdapter(activity, root, { handleTextEdit(it) }, { primaryTypeface }, { setKeyboardInset(it) })
        lightSdkAdapter = createLightSdkAdapter(activity, { controller, value -> runtime.updateController(controller, value) })
        networkAdapter = createNetworkAdapter(activity)
        mapsAdapter = createMapsAdapter(activity, root, { controller, value -> runtime.updateController(controller, value) })
        videoAdapter = createVideoAdapter(activity, root, { controller, value -> runtime.updateController(controller, value) }, runtime.bundle, runtime)
        locationAdapter = createLocationAdapter(activity)
        nfcAdapter = createNfcAdapter(activity)
        backgroundAdapter = createBackgroundAdapter(activity)
        cameraAdapter = createCameraAdapter(
            activity,
            root,
            { controller, value -> runtime.updateController(controller, value) },
            { controller, source ->
                runtime.updateController(controller, JSONObject()
                    .put("status", if (source == null) "active" else "review")
                    .put("reviewSource", source.orEmpty()).toString())
            },
            { controller ->
                openCameraController(
                    automaticCameraRequestId(controller),
                    controller,
                    "{}",
                ) {}
            },
        )
        audioAdapter = createAudioAdapter(activity, runtime.bundle, runtime, runtime, { controller, value -> runtime.updateController(controller, value) })
        notificationsAdapter = createNotificationsAdapter(activity, { performHaptic(inkView) }, { controller, value -> runtime.updateController(controller, value) })
        lightSdkAdapter?.start()
        notificationsAdapter?.start()
    }

    private fun performHaptic(view: View) {
        val lightSdk = lightSdkAdapter
        if (lightSdk != null) lightSdk.performHaptic(view) else view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
    }

    override fun adapter(module: String): NativeAdapter? = when (module) {
        "permissions" -> if (BuildConfig.INK_LIGHT_SDK_ENABLED) { usesPermissions = true; permissionsAdapter } else null
        "clipboard" -> if (BuildConfig.INK_CLIPBOARD_ENABLED) clipboardAdapter else null
        "vibration" -> vibrationAdapter ?: disabledVibration()
        "contacts" -> contactsAdapter ?: disabledContacts()
        "connectivity" -> if (BuildConfig.INK_CONNECTIVITY_ENABLED) connectivityAdapter else null
        "tool-manager" -> toolManagerAdapter ?: disabledToolManager()
        "files" -> filesAdapter ?: disabledFiles()
        "secure-store" -> if (BuildConfig.INK_SECURE_STORE_ENABLED) secureStoreAdapter else null
        "auth" -> if (BuildConfig.INK_AUTH_ENABLED) authAdapter else null
        "external" -> externalAdapter
        "overlays" -> overlaysAdapter ?: disabledOverlays()
        "downloads" -> downloadsAdapter ?: disabledDownloads()
        "video" -> videoAdapter ?: disabledVideo()
        "maps" -> mapsAdapter ?: disabledMaps()
        NETWORK_MODULE -> networkAdapter ?: disabledNetwork()
        LIGHT_SDK_MODULE -> lightSdkAdapter ?: disabledLightSdk()
        AUDIO_MODULE -> audioAdapter ?: disabledAudio()
        LOCATION_MODULE -> locationAdapter ?: disabledLocation()
        NFC_MODULE -> nfcAdapter ?: disabledNfc()
        CAMERA_MODULE -> cameraAdapter ?: disabledCamera()
        NOTIFICATIONS_MODULE -> notificationsAdapter ?: disabledNotifications()
        BACKGROUND_MODULE -> backgroundAdapter ?: disabledBackground()
        else -> appNativeAdapters[module]
    }

    override fun controller(requestId: Long, controller: Long, module: String, operation: String, payload: String, complete: NativeResultHandler) {
        val camera = cameraAdapter
        when {
            module == AUDIO_MODULE -> audioAdapter?.executeController(controller, operation, payload, complete)
                ?: super.controller(requestId, controller, module, operation, payload, complete)
            module == NOTIFICATIONS_MODULE -> notificationsAdapter?.executeController(controller, operation, payload, complete)
                ?: super.controller(requestId, controller, module, operation, payload, complete)
            module == "maps" -> mapsAdapter?.executeController(requestId, controller, operation, payload, complete)
                ?: super.controller(requestId, controller, module, operation, payload, complete)
            module == "video" -> videoAdapter?.executeController(requestId, controller, operation, payload, complete)
                ?: super.controller(requestId, controller, module, operation, payload, complete)
            module == "downloads" -> downloadsAdapter?.executeController(controller, operation, payload, complete)
                ?: super.controller(requestId, controller, module, operation, payload, complete)
            module == CAMERA_MODULE && camera != null ->
                if (operation == OPEN_OPERATION) openCameraController(requestId, controller, payload, complete)
                else camera.executeController(requestId, controller, operation, payload, complete)
            else -> super.controller(requestId, controller, module, operation, payload, complete)
        }
    }

    override fun resetSession() {
        networkAdapter?.reset()
        if (BuildConfig.INK_CONNECTIVITY_ENABLED) connectivityAdapter.reset()
        overlaysAdapter?.stop()
    }

    override fun appearanceChanged(light: Boolean) {
        textInputAdapter?.setLightAppearance(light)
        externalAdapter.setLightAppearance(light)
        val barColour = if (light) Color.WHITE else Color.BLACK
        if (activity.window.statusBarColor != barColour) activity.window.statusBarColor = barColour
        if (activity.window.navigationBarColor != barColour) activity.window.navigationBarColor = barColour
    }

    fun forwardDeviceKey(event: KeyEvent) = lightSdkAdapter?.forwardDeviceKey(event) == true
    fun back(): Boolean {
        inkView.stopScrolling()
        return textInputAdapter?.dismiss() == true || runtime.back()
    }

    fun resume() {
        overlaysAdapter?.resume()
        externalAdapter.onResume()
        if (BuildConfig.INK_CONNECTIVITY_ENABLED) connectivityAdapter.start()
        filesAdapter?.resume()
        mapsAdapter?.resume()
        videoAdapter?.resume()
        audioAdapter?.resume()
        locationAdapter?.resume()
        lightSdkAdapter?.refresh()

        cameraAdapter?.resume()
        syncNativePortals()
        nfcAdapter?.resume()
        notificationsAdapter?.refreshEvents()
        syncTextInput()
        runtime.send("{\"type\":\"resume\"}")
    }

    fun activityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        filesAdapter?.onActivityResult(requestCode, resultCode, data)
        permissionResult(requestCode)
    }

    fun permissionResult(requestCode: Int) { if (BuildConfig.INK_LIGHT_SDK_ENABLED && usesPermissions) permissionsAdapter.result(requestCode) }

    fun pause() {
        runtime.send("{\"type\":\"pause\"}")
        textInputAdapter?.pause()
        externalAdapter.onPause()
        if (BuildConfig.INK_CONNECTIVITY_ENABLED) connectivityAdapter.stop()
        mapsAdapter?.pause()
        videoAdapter?.pause()
        audioAdapter?.pause()
        nfcAdapter?.pause()
        cameraAdapter?.pause()
        locationAdapter?.pause()
    }

    private fun handleTextEdit(edit: TextEdit) {
        if (engineHandle == 0L) {
            return
        }
        val action = when (edit) {
            is TextEdit.Update -> TEXT_INPUT_UPDATE
            TextEdit.Submit -> TEXT_INPUT_SUBMIT
            TextEdit.Dismiss -> TEXT_INPUT_DISMISS
        }
        val value = (edit as? TextEdit.Update)?.payload
        if (InkNative.nativeTextInput(engineHandle, action, value)) {
            inkView.requestFrame()
        }
        syncTextInput()
    }

    internal fun setKeyboardInset(height: Int) {
        if (engineHandle == 0L) return
        if (InkNative.nativeSetKeyboardInset(engineHandle, height)) {
            if (BuildConfig.DEBUG) android.util.Log.d("InkResource", "Keyboard inset=$height surface=${inkView.width}x${inkView.height}")
            syncTextInput()
            inkView.requestFrame()
        }
    }

    private fun syncTextInput() {
        if (!BuildConfig.INK_TEXT_INPUT_ENABLED || engineHandle == 0L) return
        val state = InkNative.nativeTextInputState(engineHandle)
        textInputAdapter?.sync(state and 1 != 0, state ushr 2, state and 2 != 0)
        textInputAdapter?.syncContext(InkNative.nativeTextInputContext(engineHandle))
    }

    private fun syncNativePortals() {
        if (engineHandle == 0L) {
            return
        }
        // Null means unchanged; still sync adapters so recreated views can mount.
        if (BuildConfig.INK_CAMERA_ENABLED) {
            val encoded = InkNative.nativeCameraPortal(engineHandle)
            if (encoded != null) cameraPortal = if (encoded.isEmpty()) {
                null
            } else {
                runCatching {
                    val value = JSONObject(encoded)
                    CameraPortal(
                        controller = value.getLong("controller"),
                        kind = value.getString("kind"),
                        x = value.getInt("x"),
                        y = value.getInt("y"),
                        width = value.getInt("width"),
                        height = value.getInt("height"),
                        light = value.getBoolean("light"),
                    )
                }.getOrNull()
            }
            cameraAdapter?.syncPortal(cameraPortal, InkNative.nativeCameraReviewReady(engineHandle))
        }
        if (BuildConfig.INK_VIDEO_ENABLED) {
            val video = InkNative.nativeVideoPortal(engineHandle)
            if (video != null) videoPortal = if (video.isEmpty()) null else {
                val value = JSONObject(video)
                VideoPortal(value.getLong("controller"), value.getInt("x"), value.getInt("y"), value.getInt("width"), value.getInt("height"),
                    android.graphics.Rect(value.getInt("clipX"), value.getInt("clipY"),
                        value.getInt("clipX") + value.getInt("clipWidth"), value.getInt("clipY") + value.getInt("clipHeight")))
            }
            videoAdapter?.syncPortal(videoPortal)
        }
        if (BuildConfig.INK_MAPS_ENABLED) {
            val map = InkNative.nativeMapPortal(engineHandle)
            if (map != null) mapPortal = if (map.isEmpty()) null else {
                val value = JSONObject(map)
                MapPortal(value.getLong("controller"), value.getInt("x"), value.getInt("y"), value.getInt("width"), value.getInt("height"))
            }
            mapsAdapter?.syncPortal(mapPortal)
        }
    }

    private fun openCameraController(
        requestId: Long,
        controller: Long,
        payload: String,
        complete: NativeResultHandler,
    ) {
        val camera = cameraAdapter ?: return disabledCamera().execute(requestId, OPEN_OPERATION, payload, complete)
        (lightSdkAdapter ?: disabledLightSdk()).execute(
            requestId,
            PERMISSION_STATUS_OPERATION,
            CAMERA_PERMISSION,
        ) { result ->
            activity.runOnUiThread {
                when {
                    result is NativeResult.Failure &&
                        result.kind == NativeErrorKind.UNAVAILABLE ->
                        camera.executeController(
                            requestId,
                            controller,
                            OPEN_OPERATION,
                            payload,
                            complete,
                        )
                    result is NativeResult.Success && result.value == GRANTED_PERMISSION ->
                        camera.executeController(
                            requestId,
                            controller,
                            OPEN_OPERATION,
                            payload,
                            complete,
                        )
                    result is NativeResult.Success -> camera.permissionDenied(
                        requestId,
                        controller,
                        result.value == BLOCKED_PERMISSION,
                        complete,
                    )
                    else -> complete(result)
                }
            }
        }
    }

    private fun automaticCameraRequestId(controller: Long): Long =
        if (controller < 0) Long.MIN_VALUE - controller else -(controller + 1L)

    override fun cancelScene(requestId: Long) {
        lightSdkAdapter?.cancel(requestId)
        barcode?.cancel(requestId)
        networkAdapter?.cancel(requestId)
        audioAdapter?.cancel(requestId)
        locationAdapter?.cancel(requestId)
        nfcAdapter?.cancel(requestId)
        backgroundAdapter?.cancel(requestId)
        notificationsAdapter?.cancel(requestId)
        cameraAdapter?.cancel(requestId)
        toolManagerAdapter?.cancel(requestId)
        filesAdapter?.cancel(requestId)
    }

    override fun scene(request: InkSceneRequest, complete: NativeResultHandler) {
        val requestId = request.id
        val module = request.module
        val operation = request.operation
        val payload = request.payload
        val controller = request.controller
        val lightAudioPermission = module == AUDIO_MODULE &&
            controller < 0L &&
            (operation == PERMISSION_STATUS_OPERATION ||
                operation == REQUEST_PERMISSION_OPERATION)
        val lightCameraPermission = module == CAMERA_MODULE &&
            controller < 0L &&
            (operation == PERMISSION_STATUS_OPERATION ||
                operation == REQUEST_PERMISSION_OPERATION)
        val adapter = when (module) {
            "tool-manager", "files", LIGHT_SDK_MODULE, NETWORK_MODULE, LOCATION_MODULE, NFC_MODULE,
            BACKGROUND_MODULE, NOTIFICATIONS_MODULE, CAMERA_MODULE -> adapter(module)
            "assets" -> assetsAdapter
            "barcode" -> barcodeAdapter ?: disabledBarcode()
            AUDIO_MODULE -> if (lightAudioPermission) lightSdkAdapter ?: disabledLightSdk() else adapter(module)
            else -> null
        }
        if (adapter == null) {
            complete(NativeResult.Failure(NativeErrorKind.PROTOCOL, "Unknown native module: $module", false))
            return
        }
        val lightSdk = lightSdkAdapter
        val audio = audioAdapter
        val camera = cameraAdapter
        val location = locationAdapter
        val notifications = notificationsAdapter
        if (lightCameraPermission && lightSdk != null) {
            lightSdk.execute(requestId, operation, CAMERA_PERMISSION) { result ->
                if (result is NativeResult.Failure &&
                    result.kind == NativeErrorKind.UNAVAILABLE
                ) {
                    activity.runOnUiThread {
                        (camera ?: disabledCamera()).execute(requestId, operation, payload, complete)
                    }
                } else {
                    complete(result)
                }
            }
        } else if (lightAudioPermission && lightSdk != null) {
            lightSdk.execute(requestId, operation, MICROPHONE_PERMISSION) { result ->
                if (result is NativeResult.Failure &&
                    result.kind == NativeErrorKind.UNAVAILABLE
                ) {
                    activity.runOnUiThread {
                        (audio ?: disabledAudio()).execute(requestId, operation, payload, complete)
                    }
                } else {
                    complete(result)
                }
            }
        } else if (controller >= 0L && audio != null && adapter === audio) {
            audio.executeController(controller, operation, payload, complete)
        } else if (controller >= 0L && lightSdk != null && adapter === lightSdk) {
            lightSdk.executeController(
                requestId,
                controller,
                operation,
                payload,
                complete,
            )
        } else if (controller >= 0L && notifications != null && adapter === notifications) {
            notifications.executeController(controller, operation, payload, complete)
        } else if (controller >= 0L && camera != null && adapter === camera) {
            if (operation != OPEN_OPERATION) {
                camera.executeController(
                    requestId,
                    controller,
                    operation,
                    payload,
                    complete,
                )
            } else {
                openCameraController(
                    requestId,
                    controller,
                    payload,
                    complete,
                )
            }
        } else if (location != null && adapter === location) {
            location.execute(requestId, operation, payload) { result ->
                val permission = if (
                    result is NativeResult.Failure &&
                    result.kind == NativeErrorKind.PERMISSION_DENIED
                ) {
                    location.requiredPermission(payload)
                } else {
                    null
                }
                if (permission == null) {
                    complete(result)
                } else {
                    (lightSdk ?: disabledLightSdk()).execute(
                        requestId,
                        PERMISSION_STATUS_OPERATION,
                        permission,
                    ) { permissionResult ->
                        complete(
                            if (
                                permissionResult is NativeResult.Success &&
                                permissionResult.value == BLOCKED_PERMISSION
                            ) {
                                NativeResult.Failure(
                                    NativeErrorKind.PERMISSION_BLOCKED,
                                    "Location permission is blocked by LightOS",
                                    false,
                                )
                            } else {
                                result
                            },
                        )
                    }
                }
            }
        } else {
            adapter.execute(requestId, operation, payload, complete)
        }
    }

    fun intent(intent: Intent?) {
        if (intent != null) externalAdapter.handleIntent(intent)
        intent?.let { notificationsAdapter?.handleIntent(it) }
        notificationsAdapter?.refreshEvents()
        val href = intent?.getStringExtra(EXTRA_NOTIFICATION_HREF).orEmpty()
        if (href.isNotEmpty() && engineHandle != 0L) {
            val message = JSONObject().put("type", "navigate").put("path", href)
            intent?.getStringExtra(EXTRA_NOTIFICATION_PARAMS)?.let { params ->
                if (params.toByteArray().size <= 8192) {
                    runCatching { JSONObject(params) }.getOrNull()?.let { message.put("params", it) }
                }
            }
            runtime.send(message.toString())
        }
        intent?.removeExtra(EXTRA_NOTIFICATION_HREF)
        intent?.removeExtra(EXTRA_NOTIFICATION_PARAMS)
    }

    override fun close() {
        textInputAdapter?.close()
        if (BuildConfig.INK_LIGHT_SDK_ENABLED && usesPermissions) permissionsAdapter.stop()
        lightSdkAdapter?.stop()
        notificationsAdapter?.stop()
        barcode?.stop()
        networkAdapter?.stop()
        audioAdapter?.stop()
        locationAdapter?.stop()
        nfcAdapter?.stop()
        vibrationAdapter?.stop()
        contacts?.stop()
        backgroundAdapter?.stop()
        cameraAdapter?.stop()
        mapsAdapter?.stop()
        videoAdapter?.stop()
        toolManagerAdapter?.stop()
        filesAdapter?.stop()
        externalAdapter.close()
        if (BuildConfig.INK_AUTH_ENABLED) authAdapter.close()
        if (BuildConfig.INK_CONNECTIVITY_ENABLED) connectivityAdapter.close()
        downloadsAdapter?.stop()
    }

    private companion object {
        private const val TEXT_INPUT_SUBMIT = 2
        private const val TEXT_INPUT_DISMISS = 3
        private const val TEXT_INPUT_UPDATE = 4
        private const val LIGHT_SDK_MODULE = "light-sdk"
        private const val NETWORK_MODULE = "network"
        private const val AUDIO_MODULE = "audio"
        private const val LOCATION_MODULE = "location"
        private const val NFC_MODULE = "nfc"
        private const val BACKGROUND_MODULE = "background"
        private const val NOTIFICATIONS_MODULE = "notifications"
        private const val CAMERA_MODULE = "camera"
        private const val PERMISSION_STATUS_OPERATION = "permission-status"
        private const val REQUEST_PERMISSION_OPERATION = "request-permission"
        private const val MICROPHONE_PERMISSION = "microphone"
        private const val CAMERA_PERMISSION = "camera"
        private const val GRANTED_PERMISSION = "granted"
        private const val BLOCKED_PERMISSION = "blocked"
        private const val OPEN_OPERATION = "open"

    }
}
