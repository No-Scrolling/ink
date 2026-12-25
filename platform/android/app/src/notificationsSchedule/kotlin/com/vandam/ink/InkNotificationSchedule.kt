package com.vandam.ink

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri

/** Shows a stored notification at its time, and returns whether the app has what that takes. */
internal fun scheduleNotification(context: Context, id: String, triggerAtMs: Long, exact: Boolean): Boolean {
    cancelNotificationAlarm(context, id)
    if (triggerAtMs <= System.currentTimeMillis()) {
        presentNow(context, id)
        return true
    }
    InkNotificationPresenter.cancel(context, id)
    val alarms = context.getSystemService(AlarmManager::class.java)
    if (exact) {
        alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, triggerAtMs, alarmIntent(context, id))
    } else {
        alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, triggerAtMs, alarmIntent(context, id))
    }
    return true
}

internal fun cancelNotificationAlarm(context: Context, id: String) {
    context.getSystemService(AlarmManager::class.java).cancel(alarmIntent(context, id))
}

private fun alarmIntent(context: Context, id: String): PendingIntent = PendingIntent.getBroadcast(
    context,
    id.hashCode(),
    Intent(context, InkNotificationAlarmReceiver::class.java)
        .setData(Uri.parse("ink-notification://alarm/${Uri.encode(id)}"))
        .putExtra(EXTRA_NOTIFICATION_ID, id),
    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
)

class InkNotificationAlarmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(EXTRA_NOTIFICATION_ID) ?: return
        val notification = runCatching { InkNotificationStore(context).markDisplayed(id) }.getOrNull() ?: return
        InkNotificationPresenter.present(context, notification)
    }
}

class InkNotificationBootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED &&
            intent.action != AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED) return
        runCatching { InkNotificationStore(context).scheduled() }
            .getOrDefault(emptyList())
            .forEach { notification ->
                if (!notification.exact || context.getSystemService(AlarmManager::class.java).canScheduleExactAlarms()) {
                    runCatching { scheduleNotification(context, notification.id, notification.triggerAtMs, notification.exact) }
                        .onFailure { android.util.Log.w("InkNotifications", "Could not restore scheduled notification", it) }
                }
            }
    }
}
