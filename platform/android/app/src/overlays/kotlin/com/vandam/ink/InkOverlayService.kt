package com.vandam.ink

import android.app.AppOpsManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.hardware.display.DisplayManager
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.provider.Settings
import android.view.Display
import android.view.WindowManager

/** Keeps application-host overlays running, with the notification Android requires. */
class InkOverlayService : Service() {
    private val handler = Handler(Looper.getMainLooper())
    private lateinit var host: OverlayHost
    private val appOps by lazy { getSystemService(AppOpsManager::class.java) }
    private val permissionChanged = AppOpsManager.OnOpChangedListener { _, _ ->
        handler.post { if (!Settings.canDrawOverlays(this)) stopSelf() }
    }

    override fun onCreate() {
        super.onCreate()
        val notifications = getSystemService(NotificationManager::class.java)
        notifications.createNotificationChannel(NotificationChannel(CHANNEL, "Overlays", NotificationManager.IMPORTANCE_LOW))
        val close = PendingIntent.getService(this, 0, Intent(this, InkOverlayService::class.java).setAction(CLOSE), PendingIntent.FLAG_IMMUTABLE)
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val notification = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_menu_view)
            .setContentTitle(applicationInfo.loadLabel(packageManager))
            .setContentText("Overlay displayed")
            .setContentIntent(open).setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Close overlay", close).build()).build()
        startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        appOps.startWatchingMode(AppOpsManager.OPSTR_SYSTEM_ALERT_WINDOW, packageName, permissionChanged)
        val display = getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        val windowContext = createDisplayContext(display).createWindowContext(WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY, null)
        host = OverlayHost(windowContext, WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY)
        InkOverlays.serviceStarted(host)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == CLOSE) stopSelf()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        appOps.stopWatchingMode(permissionChanged)
        handler.removeCallbacksAndMessages(null)
        InkOverlays.serviceStopped(host)
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    companion object {
        private const val CHANNEL = "ink-overlays"
        private const val NOTIFICATION = 0x494e4b
        private const val CLOSE = "com.vandam.ink.CLOSE_OVERLAY"

        internal fun stop(context: Context) { context.stopService(Intent(context, InkOverlayService::class.java)) }
    }
}
