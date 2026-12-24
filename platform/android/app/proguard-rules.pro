-keepclasseswithmembernames class com.vandam.ink.InkNative {
    native <methods>;
}

# Called from Rust through JNI when JavaScript has queued work.
-keep interface com.vandam.ink.InkJavaScriptHost { *; }
-keepclassmembers class * implements com.vandam.ink.InkJavaScriptHost {
    public void onJavaScriptReady();
}

-keepclasseswithmembernames class com.vandam.ink.InkDirectPhotoCamera {
    native <methods>;
}

# Constructed and called by Rust database workers.
-keep class com.vandam.ink.InkDatabases { public *; }
-keep class com.vandam.ink.InkDatabaseConnection { public *; }

# Constructed and called by the threads that run JavaScript.
-keep class com.vandam.ink.InkIntl { public *; }

# Kotlin checks parameters and platform values for null with the names of both as text. Debug builds
# keep the checks.
-assumenosideeffects class kotlin.jvm.internal.Intrinsics {
    static void checkNotNullParameter(java.lang.Object, java.lang.String);
    static void checkNotNullExpressionValue(java.lang.Object, java.lang.String);
    static void checkNotNull(java.lang.Object, java.lang.String);
    static void throwUninitializedPropertyAccessException(java.lang.String);
}
