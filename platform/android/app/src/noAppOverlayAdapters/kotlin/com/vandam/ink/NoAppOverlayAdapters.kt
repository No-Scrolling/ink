package com.vandam.ink

import android.content.Context

// Used when the app's android/kotlin/ does not define createAppOverlayAdapters.
internal fun createAppOverlayAdapters(context: Context): Map<String, NativeAdapter> = java.util.Collections.emptyMap()
