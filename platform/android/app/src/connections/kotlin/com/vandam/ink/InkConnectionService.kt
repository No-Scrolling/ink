package com.vandam.ink

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.util.Log
import org.json.JSONObject

/** Keeps the process eligible to run while a connection with `foreground` content is started. */
class InkConnectionService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // The saved connections decide whether the service runs: a connection can stop between
        // startForegroundService and this call. A null intent is a restart after the process stopped.
        val saved = InkConnections.foregroundContent(this)
        val content = saved ?: intent?.getStringExtra(CONTENT)?.let(::JSONObject)
        try {
            // Android requires startForeground after startForegroundService, even when stopping at once.
            if (content != null) startForeground(NOTIFICATION, notification(this, content), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } catch (error: Exception) {
            Log.w("InkConnections", "Could not keep connections in the foreground", error)
            stopSelf()
            return START_NOT_STICKY
        }
        if (saved == null) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        InkConnections.serviceActive = true
        InkConnections.serviceChanged()
        InkConnections.restore(this, foregroundOnly = true)
        return START_STICKY
    }

    override fun onDestroy() {
        InkConnections.serviceActive = false
        InkConnections.serviceChanged()
        super.onDestroy()
    }

    companion object {
        private const val CHANNEL = "ink-connections"
        private const val NOTIFICATION = 0x494E4B43
        private const val CONTENT = "content"

        private fun notification(context: Context, content: JSONObject): Notification {
            context.getSystemService(NotificationManager::class.java)
                .createNotificationChannel(NotificationChannel(CHANNEL, "Connections", NotificationManager.IMPORTANCE_LOW))
            val launch = context.packageManager.getLaunchIntentForPackage(context.packageName)
            val open = launch?.let { PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE) }
            return Notification.Builder(context, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_notify_sync_noanim)
                .setContentTitle(content.getString("title"))
                .apply { content.optString("text").takeIf { it.isNotEmpty() }?.let(::setContentText) }
                .setContentIntent(open)
                .setOngoing(true)
                .setShowWhen(false)
                .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
                .build()
        }

        /** Starts the service, or updates its notification if it is already running. */
        fun show(context: Context, content: JSONObject) {
            if (InkConnections.serviceActive) {
                context.getSystemService(NotificationManager::class.java).notify(NOTIFICATION, notification(context, content))
                return
            }
            context.startForegroundService(Intent(context, InkConnectionService::class.java).putExtra(CONTENT, content.toString()))
        }

        fun stop(context: Context) { context.stopService(Intent(context, InkConnectionService::class.java)) }
    }
}

/** Restarts foreground connections after a reboot or app update. */
class InkConnectionBootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED && intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        val content = InkConnections.foregroundContent(context) ?: return
        try {
            context.startForegroundService(Intent(context, InkConnectionService::class.java).putExtra("content", content.toString()))
        } catch (error: Exception) {
            Log.w("InkConnections", "Could not restart connections", error)
        }
    }
}
