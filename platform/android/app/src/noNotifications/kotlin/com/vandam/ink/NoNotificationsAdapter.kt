package com.vandam.ink

import android.app.Activity
import android.content.Context

internal fun createNotificationsAdapter(_activity: Activity, _haptic: () -> Unit, _update: (Long, String) -> Unit): NotificationsAdapter? = null

internal fun createWorkerNotificationsAdapter(_context: Context): NativeAdapter? = null
