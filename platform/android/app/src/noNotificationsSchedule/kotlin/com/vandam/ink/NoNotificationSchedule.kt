package com.vandam.ink

import android.content.Context

internal fun scheduleNotification(_context: Context, _id: String, _triggerAtMs: Long, _exact: Boolean): Boolean = false

internal fun cancelNotificationAlarm(_context: Context, _id: String) = Unit
