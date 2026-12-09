package com.vandam.ink

import android.accessibilityservice.AccessibilityService

// Used when the app's android/kotlin/ does not define createAppAccessibility.
internal fun createAppAccessibility(service: AccessibilityService): AppAccessibility? = null
