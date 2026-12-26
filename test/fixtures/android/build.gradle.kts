plugins {
    id("com.android.application") version "8.12.3"
    id("org.jetbrains.kotlin.android") version "2.3.20"
}

android {
    namespace = "com.vandam.ink"
    compileSdk = 36
    defaultConfig {
        applicationId = "com.vandam.ink.contracttests"
        minSdk = 34
        targetSdk = 36
        versionCode = 1
        versionName = "1"
        buildConfigField("boolean", "INK_CLEARTEXT_NETWORK_ENABLED", "false")
        buildConfigField("boolean", "INK_ALERTS_ENABLED", "true")
        buildConfigField("boolean", "INK_IMAGE_ENABLED", "true")
        buildConfigField("boolean", "INK_LIGHT_SDK_ENABLED", "true")
        buildConfigField("boolean", "INK_WINDOW_SURFACE", "true")
        for (name in listOf("QR", "AZTEC", "DATA_MATRIX", "PDF417", "CODABAR", "CODE_39", "CODE_93", "CODE_128", "EAN_8", "EAN_13", "ITF", "UPC_A", "UPC_E")) {
            buildConfigField("boolean", "INK_DRAW_$name", "true")
            buildConfigField("boolean", "INK_SCAN_$name", "true")
        }
        buildConfigField("String", "INK_LIGHT_SDK_VERSION", "\"0.2.3\"")
        buildConfigField("String", "INK_LIGHT_SERVER_PACKAGE", "\"com.vandam.ink.contracttests\"")
    }
    buildFeatures { buildConfig = true }
    sourceSets.getByName("main") {
        manifest.srcFile("AndroidManifest.xml")
        assets.srcDirs("assets", "audio")
        res.srcDir("../../../platform/android/app/src/main/res")
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
kotlin {
    compilerOptions { jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17) }
    sourceSets.getByName("main").kotlin.apply {
        setSrcDirs(listOf("src", "../../../platform/android/app/src/main/kotlin", "../../../platform/android/app/src/network/kotlin",
            "../../../platform/android/app/src/audioPlayback/kotlin", "../../../platform/android/app/src/audioDetached/kotlin", "../../../platform/android/app/src/lightSdkPush/kotlin",
            "../../../platform/android/app/src/notifications/kotlin", "../../../platform/android/app/src/notificationsSchedule/kotlin", "../../../platform/android/app/src/crypto/kotlin",
            "../../../platform/android/app/src/noBackground/kotlin", "../../../platform/android/app/src/lightSdkToolManager/kotlin",
            "../../../platform/android/app/src/vibration/kotlin", "../../../platform/android/app/src/lightSdk/kotlin",
            "../../../platform/android/app/src/noLightSdkRingtone/kotlin", "../../../platform/android/app/src/contacts/kotlin",
            "../../../platform/android/app/src/webSockets/kotlin", "../../../platform/android/app/src/overlays/kotlin",
            "../../../platform/android/app/src/barcode/kotlin", "../../../platform/android/app/src/codeScanner/kotlin",
            "../../../platform/android/app/src/files/kotlin", "../../../platform/android/app/src/textInput/kotlin",
            "../../../platform/android/app/src/intl/kotlin", "../../../platform/android/app/src/intlDates/kotlin", "../../../platform/android/app/src/intlNumbers/kotlin"))
        include(
            "**/ContractInstrumentation.kt", "**/ContractTests.kt", "**/NativeAdapter.kt",
            "**/PermissionsAdapter.kt", "**/LightSdkAdapter.kt", "**/PermissionContracts.kt",
            "**/NativeRequests.kt", "**/InkFetchStreams.kt", "**/InkManagedFiles.kt", "**/InkShareProvider.kt", "**/FolderProvider.kt", "**/SecureStoreAdapter.kt",
            "**/SplineFling.kt", "**/SplineFlingContracts.kt",
            "**/AudioItem.kt", "**/AudioPlayer.kt", "**/AudioEngine.kt", "**/AudioChip.kt", "**/AudioLoader.kt", "**/AudioSession.kt", "**/AudioCache.kt", "**/AudioDash.kt",
            "**/AudioSources.kt", "**/AudioQueuePersistence.kt", "**/AudioEffects.kt", "**/AudioContracts.kt", "**/AudioHarness.kt", "**/AudioPlaybackContracts.kt",
            "**/InkAudioPlayback.kt", "**/AudioPlayback.kt", "**/AudioAdapter.kt", "**/InkBundle.kt",
            "**/InkAudioService.kt", "**/VoiceAudioProcessor.kt", "**/QuietAudioProcessor.kt",
            "**/AudioSource.kt", "**/DeviceVolumeAdapter.kt", "**/DeviceVolumeContracts.kt", "**/InkMediaSources.kt", "**/AudioContractProvider.kt",
            "**/NotificationContracts.kt", "**/PushContracts.kt", "**/InkLightPushAdapter.kt", "**/LightPushAdapter.kt",
            "**/InkNotificationsAdapter.kt", "**/InkNotificationSchedule.kt", "**/NotificationsAdapter.kt", "**/InkCipher.kt",
            "**/ToolManagerContracts.kt", "**/ToolManagerAdapter.kt", "**/InkSharedFiles.kt", "**/InkToolManagerAdapter.kt",
            "**/NoBackgroundAdapter.kt", "**/BackgroundAdapter.kt",
            "**/VibrationContracts.kt", "**/VibrationAdapter.kt", "**/InkVibrationAdapter.kt",
            "**/InkLightSdkAdapter.kt", "**/RingtoneFiles.kt", "**/NoRingtoneFiles.kt",
            "**/ContactsContracts.kt", "**/ContactsAdapter.kt", "**/InkContactsAdapter.kt",
            "**/CodeContracts.kt", "**/InkCodeDecoder.kt", "**/InkBarcodeAdapter.kt", "**/BarcodeAdapter.kt",
            "**/TextEditorContracts.kt", "**/TextInputAdapter.kt", "**/SystemKeyboardAdapter.kt", "**/EditorPixels.kt",
            "**/OverlayWindowContracts.kt", "**/OverlayWindowOptions.kt",
            "**/IntlContracts.kt", "**/InkIntl.kt", "**/IntlDates.kt", "**/IntlNumbers.kt",
            "**/OfflineImageContracts.kt", "**/InkOfflineImages.kt", "**/InkNetworkAdapter.kt", "**/NetworkAdapter.kt", "**/InkWebSockets.kt", "**/WebSocketClient.kt", "**/WebSocketContracts.kt",
        )
    }
}

dependencies {
    implementation("com.google.zxing:core:3.5.4")
    implementation("org.unifiedpush.android:connector:3.3.2")
}
