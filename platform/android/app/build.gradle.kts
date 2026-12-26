import groovy.json.JsonOutput
import groovy.json.JsonSlurper
import com.android.build.gradle.internal.tasks.OptimizeResourcesTask
import com.android.ide.common.signing.KeystoreHelper
import com.android.signflinger.SignedApk
import com.android.signflinger.SignedApkOptions
import com.android.zipflinger.ZipArchive
import java.io.ByteArrayOutputStream
import org.gradle.api.tasks.Exec
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.tasks.KotlinCompile

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

val repositoryRoot = rootProject.layout.projectDirectory.dir("../..")
providers.gradleProperty("inkBuildRoot").orNull?.let { layout.buildDirectory.set(file(it)) }
val generatedJniRoot = layout.buildDirectory.dir("generated/jniLibs")
val inkAppName = providers.gradleProperty("inkAppName").orElse("Ink")
val inkApplicationId = providers.gradleProperty("inkApplicationId").orElse("com.vandam.ink")
val inkVersionName = providers.gradleProperty("inkVersionName").orElse("0.1.0")
val inkVersionCode = providers.gradleProperty("inkVersionCode").orElse("1")
val inkSigning = providers.gradleProperty("inkSigning").orElse("development")
val inkAndroidResources = providers.gradleProperty("inkAndroidResources")
val inkAndroidAssets = providers.gradleProperty("inkAndroidAssets")
val inkCapabilitiesManifest = providers.gradleProperty("inkCapabilitiesManifest")
val inkCapabilitiesFile = inkCapabilitiesManifest.map(::file)
val inkBenchmark = providers.environmentVariable("INK_BENCHMARK")
    .map { it == "1" }
    .orElse(false)
val inkBridgeTiming = providers.environmentVariable("INK_BRIDGE_TIMING")
    .map { it == "1" }
    .orElse(false)
val inkPresentationTiming = providers.environmentVariable("INK_PRESENTATION_TIMING")
    .map { it == "1" }
    .orElse(false)
val inkMemoryDiagnostics = providers.environmentVariable("INK_MEMORY_DIAGNOSTICS")
    .map { it == "1" }
    .orElse(false)
// For builds which nobody downloads. The APK is a little larger.
val inkQuickPackage = providers.environmentVariable("INK_QUICK_PACKAGE")
    .map { it == "1" }
    .orElse(false)
val inkBenchmarkRevision = providers.environmentVariable("INK_BENCHMARK_REVISION")
    .orElse("unknown")
val inkCapabilityCatalogueFile = repositoryRoot.file("crates/ink-compiler/capabilities-v1.json").asFile
val inkCatalogue = JsonSlurper().parse(inkCapabilityCatalogueFile) as Map<*, *>
val inkCapabilityCatalogue = inkCatalogue["capabilities"] as Map<*, *>
val supportedInkCapabilities = inkCapabilityCatalogue.keys.map { it as String }.toSet()
val inkManifest = providers.provider {
    val source = inkCapabilitiesFile.get()
    if (!source.isFile) {
        error("Ink capability manifest does not exist: $source")
    }
    val manifest = JsonSlurper().parse(source) as? Map<*, *>
        ?: error("Ink capability manifest must be a JSON object")
    if (manifest.keys != setOf("version", "capabilities", "without", "drawnFormats", "scannedFormats")) {
        error("Ink capability manifest has unknown fields")
    }
    val version = (manifest["version"] as? Number)?.toInt()
        ?: error("Ink capability manifest version must be a number")
    if (version != 1) {
        error("Ink capability manifest version $version is unsupported; expected 1")
    }
    val values = manifest["capabilities"] as? List<*>
        ?: error("Ink capability manifest capabilities must be a list")
    val names = values.map { value ->
        value as? String ?: error("Ink capabilities must be strings")
    }
    if (names != names.sorted() || names.size != names.distinct().size) {
        error("Ink capabilities must be sorted and unique")
    }
    val unknown = names.filterNot(supportedInkCapabilities::contains)
    if (unknown.isNotEmpty()) {
        error("Unknown Ink capabilities: ${unknown.joinToString(", ")}")
    }
    manifest
}
val inkCodeFormats = listOf("qr", "aztec", "data-matrix", "pdf417", "codabar", "code-39", "code-93", "code-128", "ean-8", "ean-13", "itf", "upc-a", "upc-e")
val inkCapabilities = inkManifest.map { manifest -> (manifest["capabilities"] as List<*>).map { it as String }.toSet() }
// Groups of elements which a release's program cannot name, for `ink-core` to leave out.
val inkWithout = inkManifest.map { manifest -> (manifest["without"] as List<*>).joinToString(",") }
// The barcode formats the app can draw and scan, whose writers and readers R8 keeps. `null` keeps all of them.
fun inkFormats(use: String) = inkManifest.map { manifest -> (manifest[use] as List<*>?)?.map { it as String } ?: inkCodeFormats }
fun inkUses(capability: String) = inkCapabilities.map { capability in it }
val inkUsesLightSdk = inkUses("light-sdk")
val inkUsesLightSdkRingtone = inkUses("light-sdk-ringtone")
val inkUsesToolManager = inkUses("light-sdk-tool-manager")
val inkUsesLightSdkPush = inkUses("light-sdk-push")
val inkUsesNetwork = inkUses("network")
val inkUsesWebSockets = inkUses("web-sockets")
val inkUsesCleartextNetwork = inkUses("network-cleartext")
val inkUsesAudio = inkUses("audio")
val inkUsesAudioPlayback = inkUses("audio-playback")
val inkUsesExternal = inkUses("external")
val inkUsesDetachedAudio = inkUses("audio-detached")
val inkUsesCameraPermission = inkUses("camera-permission")
val inkUsesPhotoCapture = inkUses("photo-capture")
val inkUsesCodeScanner = inkUses("code-scanner")
val inkUsesBarcodeGenerate = inkUses("barcode-generate")
val inkUsesImage = inkUses("image")
val inkUsesMicrophonePermission = inkUses("microphone-permission")
val inkUsesLocationTracking = inkUses("location-tracking")
val inkUsesNfc = inkUses("nfc")
val inkUsesBackground = inkUses("background")
val inkUsesConnectionsForeground = inkUses("connections-foreground")
val inkUsesNotifications = inkUses("notifications")
val inkUsesScheduledNotifications = inkUses("notifications-schedule")
val inkUsesAlerts = inkUses("notifications-alerts")
val inkUsesOverlays = inkUses("overlays")
val inkUsesApplicationOverlays = inkUses("overlays-application")
val inkUsesAccessibilityOverlays = inkUses("overlays-accessibility-service")
// App-local Kotlin may define overlay hooks by convention, like createAppNativeAdapters.
// Only a declaration at the start of a line counts, so a `//` commented-out hook keeps Ink's fallback.
fun appDefines(function: String): Boolean = rootProject.findProject(":app-native")?.file("kotlin")
    ?.walkTopDown()?.filter { it.extension == "kt" }
    ?.any { Regex("(?m)^[ \\t]*((internal|public)[ \\t]+)?fun[ \\t]+$function[ \\t]*\\(").containsMatchIn(it.readText()) } == true
val inkAppAccessibility = appDefines("createAppAccessibility")
val inkAppOverlayAdapters = appDefines("createAppOverlayAdapters")
val inkUsesNotificationPermission = inkUses("notification-permission")
val inkLightServerPackage = providers.gradleProperty("inkLightServerPackage").orElse("com.lightos")
val inkUsesDownloads = inkUses("downloads")
val inkUsesMaps = inkUses("maps")
val inkUsesFiles = inkUses("files")
// Maps, videos and the camera are shown in a TextureView, which stays blank without hardware acceleration.
val inkUsesTextureView = inkCapabilities.map { capabilities ->
    val cameraSession = ((inkCatalogue["androidCameraSources"] as Map<*, *>)["session"] as Map<*, *>)["capabilities"] as List<*>
    (cameraSession + "maps" + "video").any(capabilities::contains)
}
// Android draws no views in a window whose surface Ink takes. An app's own Kotlin or Java can only add one with
// one of these names, or through a library, whose code cannot be seen here.
val inkAppAddsViews = rootProject.findProject(":app-native")?.projectDir?.walkTopDown()
    ?.onEnter { it.name != "build" }
    ?.filter { it.extension in setOf("kt", "java", "kts", "gradle") }
    ?.any { file ->
        val names = if (file.extension in setOf("kt", "java")) {
            "\\bandroid\\.(view|widget|webkit|opengl)\\b|\\bandroidx\\b|ContentView|[wW]indow|[fF]ragment|\\bR\\.(id|layout)\\b"
        } else "\\bdependencies\\b"
        Regex(names).containsMatchIn(file.readText())
    } == true
// Apps that place views of their own over Ink keep a SurfaceView; others render into the window's own surface.
val inkUsesWindowSurface = !inkAppAddsViews
val inkAuthRedirectUri = providers.gradleProperty("inkAuthRedirectUri").orElse("")
val inkLightSdkVersion = "0.4.8"
val inkCapabilityFingerprint = inkCapabilities.map { it.sorted().joinToString(",") }
val inkPermissions = inkCapabilities.get().flatMap { name ->
    val declaration = inkCapabilityCatalogue[name] as Map<*, *>
    (declaration["permissions"] as List<*>).map { it as String }
}.distinct().sorted()
// MapLibre asks for these in every app, but Ink's maps work without them. Removing one takes it from
// every library, so what the app's own native code declares stays.
val inkUnusedPermissions = if (inkUsesMaps.get()) {
    val native = rootProject.findProject(":app-native")?.file("src/main/AndroidManifest.xml")?.takeIf { it.isFile }?.readText().orEmpty()
    listOf("ACCESS_WIFI_STATE", "ACCESS_COARSE_LOCATION", "ACCESS_FINE_LOCATION").map { "android.permission.$it" }
        .filter { it !in inkPermissions && it !in native }
} else emptyList()
val inkFeatures = buildList {
    if (inkUsesCameraPermission.get()) {
        add("android.hardware.camera")
    }
}
val inkPermissionManifest = layout.buildDirectory.file("generated/ink/AndroidManifest.xml")
val generateInkPermissionManifest by tasks.registering {
    inputs.property("inkApplicationId", inkApplicationId)
    inputs.file(inkCapabilitiesFile)
    inputs.file(inkCapabilityCatalogueFile)
    inputs.property("permissions", inkPermissions.joinToString())
    inputs.property("unusedPermissions", inkUnusedPermissions.joinToString())
    inputs.property("features", inkFeatures.joinToString())
    inputs.property("nfc", inkUsesNfc)
    inputs.property("overlayHost", inkUsesApplicationOverlays.zip(inkUsesAccessibilityOverlays) { application, accessibility -> "$application,$accessibility" })
    inputs.property("background", inkUsesBackground)
    inputs.property("connectionsForeground", inkUsesConnectionsForeground)
    inputs.property(
        "components",
        listOf(
            inkUsesNotifications.get(),
            inkUsesScheduledNotifications.get(),
            inkUsesAlerts.get(),
            inkUsesLocationTracking.get(),
            inkUsesLightSdkRingtone.get(),
            inkUsesLightSdkPush.get(),
            inkUsesToolManager.get(),
        ).joinToString(","),
    )
    outputs.file(inkPermissionManifest)
    inputs.property("external", inkUsesExternal)
    inputs.property("detachedAudio", inkUsesDetachedAudio)
    inputs.property("authRedirectUri", inkAuthRedirectUri)
    doLast {
        val output = inkPermissionManifest.get().asFile
        output.parentFile.mkdirs()
        output.writeText(buildString {
            appendLine("<?xml version=\"1.0\" encoding=\"utf-8\"?>")
            appendLine("<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" xmlns:tools=\"http://schemas.android.com/tools\">")
            inkPermissions.forEach { permission ->
                appendLine("    <uses-permission android:name=\"$permission\" />")
            }
            inkUnusedPermissions.forEach { permission ->
                appendLine("    <uses-permission android:name=\"$permission\" tools:node=\"remove\" />")
            }
            inkFeatures.forEach { feature ->
                appendLine("    <uses-feature android:name=\"$feature\" android:required=\"false\" />")
            }
            if (inkUsesNfc.get()) {
                appendLine(
                    "    <uses-feature android:name=\"android.hardware.nfc\" android:required=\"false\" />",
                )
            }
            val hasInkComponents = inkUsesDetachedAudio.get() || inkUsesBackground.get() ||
                inkUsesOverlays.get() ||
                inkUsesNotifications.get() ||
                inkUsesLightSdkRingtone.get() || inkUsesLightSdkPush.get() || inkUsesToolManager.get() ||
                inkUsesLocationTracking.get() || inkUsesNfc.get() || inkUsesNetwork.get() ||
                inkUsesDownloads.get() || inkUsesFiles.get() || inkAuthRedirectUri.get().isNotEmpty()
            if (hasInkComponents) {
                val networkSecurity = if (inkUsesLightSdkPush.get() || inkUsesNetwork.get()) {
                    " android:networkSecurityConfig=\"@xml/ink_network_security\""
                } else {
                    ""
                }
                appendLine("    <application$networkSecurity>")
            }
            if (inkUsesBackground.get()) {
                appendLine("        <service android:name=\".InkWorkerJobService\" android:exported=\"true\" android:permission=\"android.permission.BIND_JOB_SERVICE\" />")
            }
            if (inkUsesConnectionsForeground.get()) {
                appendLine("        <service android:name=\".InkConnectionService\" android:exported=\"false\" android:foregroundServiceType=\"specialUse\">")
                appendLine("            <property android:name=\"android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE\" android:value=\"Keep a user-enabled connection to the app's server open to receive messages\" />")
                appendLine("        </service>")
                appendLine("        <receiver android:name=\".InkConnectionBootReceiver\" android:exported=\"true\">")
                appendLine("            <intent-filter>")
                appendLine("                <action android:name=\"android.intent.action.BOOT_COMPLETED\" />")
                appendLine("                <action android:name=\"android.intent.action.MY_PACKAGE_REPLACED\" />")
                appendLine("            </intent-filter>")
                appendLine("        </receiver>")
            }
            if (inkUsesDownloads.get()) {
                appendLine("        <service android:name=\".InkDownloadJobService\" android:exported=\"true\" android:permission=\"android.permission.BIND_JOB_SERVICE\" />")
            }
            if (inkUsesFiles.get()) {
                appendLine("        <provider android:name=\".InkShareProvider\" android:authorities=\"${inkApplicationId.get()}.ink.files\" android:exported=\"false\" android:grantUriPermissions=\"true\" />")
            }
            if (inkAuthRedirectUri.get().isNotEmpty()) {
                val scheme = inkAuthRedirectUri.get().substringBefore(':')
                require(scheme.matches(Regex("[A-Za-z][A-Za-z0-9+.-]*")) && scheme !in listOf("http", "https"))
                appendLine("        <activity android:name=\".MainActivity\"><intent-filter>")
                appendLine("            <action android:name=\"android.intent.action.VIEW\" />")
                appendLine("            <category android:name=\"android.intent.category.DEFAULT\" />")
                appendLine("            <category android:name=\"android.intent.category.BROWSABLE\" />")
                appendLine("            <data android:scheme=\"$scheme\" />")
                appendLine("        </intent-filter></activity>")
            }
            if (inkUsesDetachedAudio.get()) {
                appendLine("        <service android:name=\".InkAudioService\" android:exported=\"false\" android:foregroundServiceType=\"mediaPlayback\" />")
            }
            if (inkUsesAccessibilityOverlays.get()) {
                appendLine("        <service android:name=\"com.vandam.ink.InkAccessibilityService\" android:exported=\"true\" android:label=\"@string/app_name\" android:permission=\"android.permission.BIND_ACCESSIBILITY_SERVICE\">")
                appendLine("            <intent-filter><action android:name=\"android.accessibilityservice.AccessibilityService\" /></intent-filter>")
                appendLine("            <meta-data android:name=\"android.accessibilityservice\" android:resource=\"@xml/ink_accessibility_service\" />")
                appendLine("        </service>")
            }
            if (inkUsesApplicationOverlays.get()) {
                appendLine("        <service android:name=\".InkOverlayService\" android:exported=\"false\" android:foregroundServiceType=\"specialUse\">")
                appendLine("            <property android:name=\"android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE\" android:value=\"Display an interactive window over other apps at the user's request\" />")
                appendLine("        </service>")
            }
            if (inkUsesLocationTracking.get()) {
                appendLine("        <service android:name=\"com.vandam.ink.InkLocationService\" android:exported=\"false\" android:foregroundServiceType=\"location\" />")
            }
            if (inkUsesNfc.get()) {
                appendLine("        <service android:name=\".InkHostApduService\" android:exported=\"true\" android:permission=\"android.permission.BIND_NFC_SERVICE\">")
                appendLine("            <intent-filter><action android:name=\"android.nfc.cardemulation.action.HOST_APDU_SERVICE\" /></intent-filter>")
                appendLine("            <meta-data android:name=\"android.nfc.cardemulation.host_apdu_service\" android:resource=\"@xml/ink_host_apdu_service\" />")
                appendLine("        </service>")
            }
            if (inkUsesNotifications.get()) {
                appendLine("        <receiver android:name=\"com.vandam.ink.InkNotificationDismissReceiver\" android:exported=\"false\" />")
            }
            if (inkUsesScheduledNotifications.get()) {
                appendLine("        <receiver android:name=\"com.vandam.ink.InkNotificationAlarmReceiver\" android:exported=\"false\" />")
                appendLine("        <receiver android:name=\"com.vandam.ink.InkNotificationBootReceiver\" android:exported=\"true\">")
                appendLine("            <intent-filter>")
                appendLine("                <action android:name=\"android.intent.action.BOOT_COMPLETED\" />")
                if (inkUsesAlerts.get()) {
                    appendLine("                <action android:name=\"android.intent.action.MY_PACKAGE_REPLACED\" />")
                }
                appendLine("            </intent-filter>")
                appendLine("        </receiver>")
            }
            if (inkUsesAlerts.get()) {
                // LightOS looks for the first, and opens the second when an alert arrives.
                appendLine("        <meta-data android:name=\"com.thelightphone.sdk.CAPABILITY_ALERTS\" android:value=\"true\" />")
                appendLine("        <activity-alias android:name=\"com.thelightphone.sdk.LightActivity\" android:exported=\"true\" android:targetActivity=\".MainActivity\" />")
            }
            if (inkUsesToolManager.get()) {
                appendLine("        <provider android:name=\"com.vandam.ink.InkToolManagerProvider\" android:authorities=\"${inkApplicationId.get()}.lightfileprovider\" android:exported=\"true\">")
                appendLine("            <meta-data android:name=\"com.thelightphone.toolmanager.TOOL_MANAGER_PROVIDER\" android:value=\"true\" />")
                appendLine("        </provider>")
            }
            if (inkUsesLightSdkRingtone.get()) {
                appendLine("        <provider android:name=\"com.vandam.ink.InkLightFileProvider\" android:authorities=\"${inkApplicationId.get()}.lightfiles\" android:exported=\"true\" />")
            }
            if (inkUsesLightSdkPush.get()) {
                appendLine("        <receiver android:name=\"com.vandam.ink.InkLightPushReceiver\" android:enabled=\"true\" android:exported=\"true\">")
                appendLine("            <intent-filter>")
                appendLine("                <action android:name=\"org.unifiedpush.android.connector.MESSAGE\" />")
                appendLine("                <action android:name=\"org.unifiedpush.android.connector.NEW_ENDPOINT\" />")
                appendLine("                <action android:name=\"org.unifiedpush.android.connector.UNREGISTERED\" />")
                appendLine("                <action android:name=\"org.unifiedpush.android.connector.REGISTRATION_FAILED\" />")
                appendLine("                <action android:name=\"org.unifiedpush.android.connector.TEMP_UNAVAILABLE\" />")
                appendLine("            </intent-filter>")
                appendLine("        </receiver>")
                appendLine("        <receiver android:name=\"com.vandam.ink.InkLightPushDismissReceiver\" android:exported=\"false\" />")
                // The push connector's own, which the check of a release only accepts if Ink names them.
                appendLine("        <service android:name=\"org.unifiedpush.android.connector.internal.RaiseToForegroundService\" android:exported=\"true\" />")
                appendLine("        <receiver android:name=\"org.unifiedpush.android.connector.internal.MessagingReceiverImpl\" android:exported=\"true\" />")
            }
            if (hasInkComponents) {
                appendLine("    </application>")
            }
            if (inkUsesExternal.get()) {
                appendLine("    <queries>")
                appendLine("        <intent><action android:name=\"android.support.customtabs.action.CustomTabsService\" /></intent>")
                appendLine("        <intent><action android:name=\"android.intent.action.VIEW\" /><data android:scheme=\"https\" /></intent>")
                appendLine("    </queries>")
            }
            appendLine("</manifest>")
        })
    }
}

android {
    namespace = "com.vandam.ink"
    compileSdk = 36
    ndkVersion = "29.0.14206865"

    defaultConfig {
        buildConfigField("boolean", "INK_TEXT_INPUT_ENABLED", inkUses("text-input").get().toString())
        for (name in inkCodeFormats) {
            val constant = name.uppercase().replace('-', '_')
            buildConfigField("boolean", "INK_DRAW_$constant", (name in inkFormats("drawnFormats").get()).toString())
            buildConfigField("boolean", "INK_SCAN_$constant", (name in inkFormats("scannedFormats").get()).toString())
        }
        for (name in listOf("auth", "clipboard", "connectivity", "device-volume", "image", "secure-store")) {
            buildConfigField("boolean", "INK_${name.uppercase().replace('-', '_')}_ENABLED", inkUses(name).get().toString())
        }
        // @ink/auth signs in through the external window.
        buildConfigField("boolean", "INK_EXTERNAL_ENABLED", (inkUsesExternal.get() || inkUses("auth").get()).toString())
        buildConfigField("boolean", "INK_CAMERA_ENABLED", inkUsesCameraPermission.get().toString())
        buildConfigField("boolean", "INK_VIDEO_ENABLED", inkUses("video").get().toString())
        buildConfigField("boolean", "INK_MAPS_ENABLED", inkUsesMaps.get().toString())
        buildConfigField("boolean", "INK_MEDIA_LIBRARY_ENABLED", inkUses("media-library").get().toString())
        buildConfigField("boolean", "INK_WINDOW_SURFACE", inkUsesWindowSurface.toString())
        buildConfigField("boolean", "INK_VIEW_WINDOW", (inkUsesWindowSurface && inkUsesTextureView.get()).toString())
        buildConfigField("boolean", "INK_PRESENTATION_TIMING", (inkBridgeTiming.get() || inkPresentationTiming.get()).toString())
        buildConfigField("boolean", "INK_CLEARTEXT_NETWORK_ENABLED", inkUsesCleartextNetwork.get().toString())
        buildConfigField("boolean", "INK_CONNECTIONS_FOREGROUND", inkUsesConnectionsForeground.get().toString())
        buildConfigField("boolean", "INK_FILE_IMAGES_ENABLED", inkUses("file-images").get().toString())
        buildConfigField("boolean", "INK_OVERLAY_APPLICATION", inkUsesApplicationOverlays.get().toString())
        buildConfigField("boolean", "INK_ALERTS_ENABLED", inkUsesAlerts.get().toString())
        buildConfigField("boolean", "INK_ACCESSIBILITY_KEYS", inkAppAccessibility.toString())
        applicationId = inkApplicationId.get()
        minSdk = 34
        ndk { abiFilters += "arm64-v8a" }
        targetSdk = 36
        versionCode = inkVersionCode.get().toInt()
        versionName = inkVersionName.get()
        resValue("string", "app_name", inkAppName.get())
        manifestPlaceholders["inkHardwareAcceleration"] = inkUsesTextureView.get()
        manifestPlaceholders["inkLightSdkVersion"] = inkLightSdkVersion
        manifestPlaceholders["inkLightServerPackage"] = inkLightServerPackage.get()
        buildConfigField(
            "String",
            "INK_LIGHT_SERVER_PACKAGE",
            "\"${inkLightServerPackage.get()}\"",
        )
        buildConfigField("String", "INK_LIGHT_SDK_VERSION", "\"$inkLightSdkVersion\"")
        buildConfigField("boolean", "INK_LIGHT_SDK_ENABLED", inkUsesLightSdk.get().toString())
    }

    signingConfigs {
        if (inkSigning.get() == "release") {
            create("inkRelease") {
                storeFile = file(
                    providers.gradleProperty("inkStoreFile").orNull
                        ?: error("Ink release signing requires inkStoreFile"),
                )
                keyAlias = providers.gradleProperty("inkKeyAlias").orNull
                    ?: error("Ink release signing requires inkKeyAlias")
                storePassword = providers.environmentVariable("INK_KEYSTORE_PASSWORD").orNull
                    ?: error("Ink release signing requires INK_KEYSTORE_PASSWORD")
                keyPassword = providers.environmentVariable("INK_KEY_PASSWORD").orElse(
                    providers.environmentVariable("INK_KEYSTORE_PASSWORD"),
                ).orNull ?: error("Ink release signing requires INK_KEY_PASSWORD")
            }
        }
    }

    packaging.resources.excludes += setOf("kotlin/*.kotlin_builtins", "kotlin/**/*.kotlin_builtins", "kotlin-tooling-metadata.json")
    // The SDK Ink was built with, which nothing on the phone reads.
    androidResources.additionalParameters += "--no-compile-sdk-metadata"
    // Already compressed, as the kinds which Android's tools know to store are.
    androidResources.noCompress += listOf("mov", "flac", "opus")

    sourceSets {
        val appNative = rootProject.findProject(":app-native")
        getByName("main").java.srcDir(appNative?.file("kotlin") ?: file("src/noAppNative/kotlin"))
        val audioSource = if (inkUses("audio-capture").get()) "audioCapture" else if (inkUsesAudio.get()) "audioPlaybackAdapter" else "noAudio"
        getByName("main").java.srcDir("src/$audioSource/kotlin")
        getByName("main").res.srcDir(inkAndroidResources)
        if (inkUsesNfc.get()) getByName("main").res.srcDir("src/nfc/res")
        if (inkUsesAccessibilityOverlays.get()) {
            getByName("main").res.srcDir("src/overlaysAccessibilityService/res")
            getByName("main").res.srcDir("src/overlaysAccessibilityService/" + if (inkAppAccessibility) "keys" else "plain")
        }
        if (inkUsesOverlays.get()) {
            if (!inkAppAccessibility) getByName("main").java.srcDir("src/noAppAccessibility/kotlin")
            if (!inkAppOverlayAdapters) getByName("main").java.srcDir("src/noAppOverlayAdapters/kotlin")
        }
        getByName("main").assets.srcDir(inkAndroidAssets)
        getByName("debug").manifest.srcFile(inkPermissionManifest)
        getByName("release").manifest.srcFile(inkPermissionManifest)
        inkCapabilityCatalogue.forEach { (name, value) ->
            val group = (value as Map<*, *>)["androidSourceGroup"] as? Map<*, *>
            if (group != null) {
                val selected = group[if (name in inkCapabilities.get()) "enabled" else "disabled"] as String
                getByName("main").java.srcDir("src/$selected/kotlin")
            }
        }
        val camera = inkCatalogue["androidCameraSources"] as Map<*, *>
        val session = camera["session"] as Map<*, *>
        val cameraSession = (session["capabilities"] as List<*>).any { it in inkCapabilities.get() }
        val cameraSource = if (cameraSession) session["enabled"] else session["disabled"]
        getByName("main").java.srcDir("src/$cameraSource/kotlin")
        if (cameraSession) {
            for (kind in listOf("photo", "scanner")) {
                val group = camera[kind] as Map<*, *>
                val selected = group[if (group["capability"] in inkCapabilities.get()) "enabled" else "disabled"]
                getByName("main").java.srcDir("src/$selected/kotlin")
            }
        }
        if (inkUsesLightSdkPush.get() || inkUsesNetwork.get()) {
            getByName("main").res.srcDir(
                if (inkUsesCleartextNetwork.get()) "src/networkCleartext/res" else "src/networkSecurity/res",
            )
        }
        getByName("debug").jniLibs.srcDir(generatedJniRoot.map { it.dir("debug") })
        getByName("release").jniLibs.srcDir(generatedJniRoot.map { it.dir("release") })
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            vcsInfo.include = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            if (inkSigning.get() == "release") {
                signingConfig = signingConfigs.getByName("inkRelease")
            }
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = true
    }
}

// People download releases as plain files, so theirs are compressed. Android unpacks them when it installs the app.
androidComponents {
    onVariants(selector().withBuildType("release")) { variant ->
        variant.packaging.jniLibs.useLegacyPackaging.set(true)
        variant.packaging.dex.useLegacyPackaging.set(true)
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

tasks.withType<KotlinCompile>().configureEach {
    inputs.property("inkCapabilityFingerprint", inkCapabilityFingerprint)
}

/**
 * Rust's description of an arm64 Android phone suits the oldest ones: functions keep a frame pointer, which nothing
 * reads, thread-local variables go through a library, and reference counts change in a loop. This describes the Light
 * Phone III instead. cargo-ndk takes targets only by name, so a script between Cargo and rustc swaps them.
 */
val lightPhone = mapOf(
    "features" to "+v8.2a,+rcpc,+neon",
    "frame-pointer" to "may-omit",
    "has-thread-local" to true,
    "tls-model" to "global-dynamic",
)

fun writeRustWrapper(script: File) {
    val target = script.resolveSibling("aarch64-linux-android.json")
    val description = ByteArrayOutputStream()
    project.exec {
        workingDir(repositoryRoot)
        environment("RUSTC_BOOTSTRAP", "1")
        commandLine("rustc", "-Zunstable-options", "--print", "target-spec-json", "--target", target.nameWithoutExtension)
        standardOutput = description
    }
    val known = JsonSlurper().parseText(description.toString()) as Map<*, *>
    script.parentFile.mkdirs()
    target.writeText(JsonOutput.toJson(known - "metadata" + lightPhone))
    script.writeText(
        """
        #!/bin/sh
        for argument do
          shift
          [ "${'$'}argument" = ${target.nameWithoutExtension} ] && argument='${target.absolutePath}'
          set -- "${'$'}@" "${'$'}argument"
        done
        exec "${'$'}@"
        """.trimIndent() + "\n",
    )
    script.setExecutable(true)
}

val removedKotlin = layout.buildDirectory.file("outputs/mapping/release/usage.txt")

/** The Rust functions whose Kotlin declarations are gone, from R8's list of each class and what it lost. */
fun removedNativeFunctions(usage: File): List<String> {
    var type = ""
    return usage.readLines().mapNotNull { line ->
        if (!line.startsWith(" ")) type = line.removeSuffix(":")
        Regex(" native .* (\\w+)\\(").find(line)?.let { "Java_${type.replace('.', '_')}_${it.groupValues[1]}" }
    }
}

fun registerCargoBuild(variant: String, profile: List<String>) = tasks.register<Exec>(
    "cargoBuild" + variant.replaceFirstChar(Char::uppercaseChar),
) {
    group = "rust"
    description = "Builds the Ink runtime for the LP3 arm64 ABI."
    workingDir(repositoryRoot)
    environment("CARGO_TARGET_DIR", repositoryRoot.dir("target").asFile.absolutePath)
    inputs.property("inkBenchmark", inkBenchmark)
    inputs.property("inkBridgeTiming", inkBridgeTiming)
    inputs.property("inkPresentationTiming", inkPresentationTiming)
    inputs.property("inkMemoryDiagnostics", inkMemoryDiagnostics)
    inputs.property("inkBenchmarkRevision", inkBenchmarkRevision)
    environment("INK_BENCHMARK_REVISION", inkBenchmarkRevision.get())
    commandLine(buildList {
        addAll(listOf(
            "cargo", "ndk", "-t", "arm64-v8a",
            "--platform", android.defaultConfig.minSdk.toString(),
            "-o", generatedJniRoot.get().dir(variant).asFile.absolutePath,
            "build", "--locked",
        ))
        addAll(listOf("--manifest-path", providers.gradleProperty("inkRustManifest").get()))
        addAll(profile)
        // Releases rebuild std for size, and without the code that prints backtraces.
        if (variant == "release") {
            addAll(listOf("-Zbuild-std=std,panic_abort", "-Zbuild-std-features=optimize_for_size"))
        }
        // Release builds link the compiled app; debug builds run its JavaScript.
        addAll(listOf("--features", if (variant == "release") "compiled" else "quickjs"))
        for ((feature, enabled) in listOf(
            "ui-lists" to inkUses("ui-lists"),
            "ui-playing" to inkUses("ui-playing"),
            "ui-messages" to inkUses("ui-messages"),
            "ui-canvas" to inkUses("ui-canvas"),
            "text-input" to inkUses("text-input"),
            "camera" to inkUsesCameraPermission,
            "video" to inkUses("video"),
            "maps" to inkUsesMaps,
            "network" to inkUsesNetwork,
            "intl" to inkUses("intl"),
            "store" to inkUses("store"),
            "crypto" to inkUses("crypto"),
            "image" to inkUsesImage,
            "media-library" to inkUses("media-library"),
            "audio" to inkUses("audio-microphone"),
            "audio-capture" to inkUses("audio-capture"),
            "background" to inkUsesBackground,
            "overlays" to inkUsesOverlays,
            "camera-photo" to inkUsesPhotoCapture,
            "benchmark" to inkBenchmark,
            "bridge-timing" to inkBridgeTiming,
            "presentation-timing" to inkPresentationTiming,
            "memory-diagnostics" to inkMemoryDiagnostics,
        )) {
            if (enabled.get()) addAll(listOf("--features", feature))
        }
        // Only native modules and the app's own Kotlin can pass the program a fraction.
        val integersOnly = setOf("external", "image", "intl", "intl-dates", "intl-numbers", "ui-canvas", "ui-lists", "ui-messages", "ui-playing")
        if (rootProject.findProject(":app-native") != null || inkCapabilities.get().any { it !in integersOnly }) {
            addAll(listOf("--features", "json-numbers"))
        }
    })
    val rustWrapper = layout.buildDirectory.file("rust/rustc").get().asFile
    if (variant == "release") {
        inputs.property("inkWithout", inkWithout)
        environment("INK_WITHOUT", inkWithout.get())
        inputs.file(removedKotlin).withPathSensitivity(PathSensitivity.NONE)
        // The pinned toolchain is stable, and rebuilding std needs its unstable flags.
        environment("RUSTC_BOOTSTRAP", "1")
        environment("RUSTC_WRAPPER", rustWrapper.absolutePath)
        environment(
            "RUSTFLAGS",
            listOfNotNull(
                System.getenv("RUSTFLAGS"),
                "-Cforce-unwind-tables=no",
                // A panic traps where it happens, without its message.
                "-Zunstable-options -Cpanic=immediate-abort",
                // Nor does anything print where a panic was, or a value as `{:?}` shows it.
                "-Zlocation-detail=none -Zfmt-debug=none",
                // The Light Phone's fast cores reorder instructions themselves. Left as they are chosen, the
                // same steps come out as the same bytes, which compress better.
                "-Cllvm-args=-enable-post-misched=false",
                // Small functions which run often say themselves that they are worth copying into their callers.
                "-Cllvm-args=-inline-threshold=10",
                // Rust's library says so of nearly all of its own, so of these only the smallest are copied.
                "-Cllvm-args=-inlinehint-threshold=60",
                // Cargo rebuilds everything when its flags change, and does not know about the wrapper.
                "--cfg=light_phone_${lightPhone.hashCode().toUInt()}",
            ).joinToString(" "),
        )
    }
    doFirst {
        delete(generatedJniRoot.get().dir(variant))
        if (variant == "release") {
            writeRustWrapper(rustWrapper)
            environment("INK_REMOVED_NATIVE", removedNativeFunctions(removedKotlin.get().asFile).joinToString(" "))
        }
        val prebuilt = android.ndkDirectory.resolve("toolchains/llvm/prebuilt")
            .listFiles()!!.single { it.isDirectory }
        val sysroot = prebuilt.resolve("sysroot")
        environment("ANDROID_NDK_HOME", android.ndkDirectory.absolutePath)
        environment(
            "BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android",
            "--sysroot=$sysroot -I$sysroot/usr/include/aarch64-linux-android",
        )
    }
    doLast {
        val directory = generatedJniRoot.get().dir("$variant/arm64-v8a").asFile
        val combined = directory.resolve("lib${providers.gradleProperty("inkRustLibraryName").get()}.so")
        check(combined.isFile) { "Ink Rust build did not produce ${combined.name}" }
        val library = directory.resolve("libink_android.so")
        combined.copyTo(library, overwrite = true)
        // The one in the APK is stripped later.
        if (variant == "release") {
            combined.copyTo(layout.buildDirectory.file("outputs/symbols/libink_android.so").get().asFile, overwrite = true)
            // Stripping leaves the names of the compilers, which Android never reads.
            val objcopy = android.ndkDirectory.resolve("toolchains/llvm/prebuilt")
                .listFiles()!!.single { it.isDirectory }.resolve("bin/llvm-objcopy")
            project.exec { commandLine(objcopy, "--remove-section=.comment", library) }
        }
        combined.delete()
    }
}

val cargoBuildDebug = registerCargoBuild("debug", listOf("--profile", "ink-dev"))
val cargoBuildRelease = registerCargoBuild("release", listOf("--profile", "ink-release"))
cargoBuildRelease.configure { dependsOn("minifyReleaseWithR8") }

tasks.configureEach {
    when (name) {
        "processDebugMainManifest", "processReleaseMainManifest" ->
            dependsOn(generateInkPermissionManifest)
        "mergeDebugJniLibFolders" -> dependsOn(cargoBuildDebug)
        "mergeReleaseJniLibFolders" -> dependsOn(cargoBuildRelease)
        "optimizeReleaseResources" -> {
            val optimise = this as OptimizeResourcesTask
            inputs.property("inkCompactResourceEntries", rootProject.findProject(":app-native") == null)
            doLast {
                val aapt2 = optimise.aapt2.binaryDirectory.singleFile.resolve("aapt2")
                // Shrinking converts the table back to binary, so compact its final output.
                outputs.files.asFileTree.matching { include("**/*.ap_") }.forEach { resource ->
                    val compact = temporaryDir.resolve(resource.name)
                    project.exec {
                        // Nothing in Ink looks a resource up by name, but an app's own Kotlin may.
                        val names = if (rootProject.findProject(":app-native") == null) listOf("--collapse-resource-names") else emptyList()
                        commandLine(listOf(aapt2, "optimize", "--enable-compact-entries") + names + listOf("-o", compact, resource))
                    }
                    compact.copyTo(resource, overwrite = true)
                }
            }
        }
        "packageRelease" -> android.signingConfigs.findByName("inkRelease")?.let { signing ->
            val zipalign = file(providers.gradleProperty("inkBuildTools").get()).resolve("zipalign")
            inputs.property("zipalign", zipalign.path)
            inputs.property("inkQuickPackage", inkQuickPackage)
            doLast {
                val key = KeystoreHelper.getCertificateInfo(
                    signing.storeType, signing.storeFile!!, signing.storePassword!!, signing.keyPassword!!, signing.keyAlias!!,
                )
                val options = SignedApkOptions.Builder()
                    .setV2Enabled(true)
                    .setMinSdkVersion(android.defaultConfig.minSdk!!)
                    .setPrivateKey(key.key)
                    .setCertificates(listOf(key.certificate))
                    .build()
                outputs.files.asFileTree.matching { include("**/*.apk") }.forEach { apk ->
                    val packed = temporaryDir.resolve(apk.name)
                    // The version of the Android plugin, which nothing on the phone reads.
                    ZipArchive(apk.toPath()).use { it.delete("META-INF/com/android/build/gradle/app-metadata.properties") }
                    // Zopfli finds shorter forms of the same compressed files. Repacking them drops the signature.
                    val zopfli = if (inkQuickPackage.get()) emptyList() else listOf("-z")
                    project.exec { commandLine(listOf(zipalign, "-f") + zopfli + listOf("4", apk, packed)) }
                    SignedApk(packed, options).close()
                    packed.copyTo(apk, overwrite = true)
                }
            }
        }
    }
}

dependencies {
    if (inkUsesToolManager.get()) {
        implementation("com.github.lightphone.light-tool-manager:client-android:v0.0.25")
    }
    rootProject.findProject(":app-native")?.let { implementation(project(it.path)) }
    if (inkUsesMaps.get()) {
        implementation("org.maplibre.gl:android-sdk:11.11.0")
    }
    if (inkUsesLightSdkPush.get()) {
        implementation("org.unifiedpush.android:connector:3.3.2")
    }
    if (inkUsesCodeScanner.get() || inkUsesBarcodeGenerate.get()) {
        implementation("com.google.zxing:core:3.5.4")
    }
}
