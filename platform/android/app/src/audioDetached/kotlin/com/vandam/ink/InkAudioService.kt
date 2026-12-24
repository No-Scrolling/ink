package com.vandam.ink

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log

private const val NOTIFICATION = 1001
private const val CHANNEL = "default_channel_id"
private const val ACTION = "com.vandam.ink.audio."
private const val SESSION = "ink.session"
private const val FOREGROUND_MS = 10 * 60_000L
private const val IDLE_STOP_MS = 15 * 60_000L

/**
 * Keeps the process in the foreground while detached audio plays and shows its notification. The
 * sessions live beside it, so an activity reaches them directly.
 */
internal class InkAudioService : Service() {
    private val handler = Handler(Looper.getMainLooper())
    private val idleStop = Runnable { stopSelf() }
    private val leaveForeground = Runnable {
        if (foreground) stopForeground(STOP_FOREGROUND_DETACH)
        foreground = false
    }
    private var foreground = false
    private var shown: AudioSession? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        running = this
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel(CHANNEL, "Now playing", NotificationManager.IMPORTANCE_LOW))
        refresh()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val session = sessions[intent?.getStringExtra(SESSION)]
        val player = session?.player
        when (intent?.action) {
            ACTION + "previous" -> player?.previous()
            ACTION + "play" -> player?.play()
            ACTION + "pause" -> player?.pause()
            ACTION + "next" -> player?.next()
            ACTION + "stop" -> player?.stop()
        }
        refresh()
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        if (sessions.values.none { it.player.playWhenReady }) stopSelf()
    }

    override fun onDestroy() {
        running = null
        handler.removeCallbacksAndMessages(null)
        // The next activity may have joined already, and started the service again.
        if (attached == 0) {
            sessions.values.forEach(AudioSession::release)
            sessions.clear()
        }
        getSystemService(NotificationManager::class.java).cancel(NOTIFICATION)
        super.onDestroy()
    }

    private fun refresh() {
        handler.removeCallbacks(idleStop)
        if (sessions.values.none { it.player.playWhenReady } && attached == 0) handler.postDelayed(idleStop, IDLE_STOP_MS)
        val visible = sessions.values.filter { it.player.state != AudioState.IDLE && it.player.current != null }
        val session = visible.firstOrNull { it.player.playWhenReady } ?: shown?.takeIf { it in visible } ?: visible.firstOrNull()
        shown = session
        val manager = getSystemService(NotificationManager::class.java)
        if (session == null) {
            handler.removeCallbacks(leaveForeground)
            if (foreground) stopForeground(STOP_FOREGROUND_REMOVE)
            foreground = false
            manager.cancel(NOTIFICATION)
            return
        }
        val player = session.player
        val engaged = player.playWhenReady && (player.state == AudioState.READY || player.state == AudioState.BUFFERING)
        val notification = notification(session)
        if (engaged) {
            handler.removeCallbacks(leaveForeground)
            if (!foreground) runCatching {
                startForegroundService(Intent(this, InkAudioService::class.java))
                startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
                foreground = true
            }.onFailure { Log.w("InkAudio", "Playback cannot run in the foreground", it) }
        } else if (foreground && !handler.hasCallbacks(leaveForeground)) {
            // A pause keeps the process for a while, so playing again needs no permission to start.
            handler.postDelayed(leaveForeground, FOREGROUND_MS)
        }
        manager.notify(NOTIFICATION, notification)
    }

    private fun notification(session: AudioSession): Notification {
        val player = session.player
        fun action(icon: Int, title: String, operation: String) = Notification.Action.Builder(
            Icon.createWithResource("android", icon), title, pending(session, operation)).build()
        val playing = player.playWhenReady && player.state != AudioState.ENDED
        val builder = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.ic_media_play)
            .setContentTitle(session.tags.title)
            .setContentText(session.tags.artist)
            .setLargeIcon(session.tags.artwork)
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setOnlyAlertOnce(true)
            .setDeleteIntent(pending(session, "stop"))
            .setShowWhen(player.playing && player.speed == 1f)
            .setUsesChronometer(player.playing && player.speed == 1f)
            .setWhen(System.currentTimeMillis() - player.positionMs)
            .setStyle(Notification.MediaStyle().setMediaSession(session.media.sessionToken).setShowActionsInCompactView(0, 1, 2))
            .addAction(action(android.R.drawable.ic_media_previous, "Seek to previous item", "previous"))
            .addAction(if (playing) action(android.R.drawable.ic_media_pause, "Pause", "pause")
                else action(android.R.drawable.ic_media_play, "Play", "play"))
            .addAction(action(android.R.drawable.ic_media_next, "Seek to next item", "next"))
        session.media.controller.sessionActivity?.let(builder::setContentIntent)
        return builder.build()
    }

    private fun pending(session: AudioSession, operation: String): PendingIntent = PendingIntent.getService(
        this, session.name.hashCode() * 31 + operation.hashCode(),
        Intent(this, InkAudioService::class.java).setAction(ACTION + operation).putExtra(SESSION, session.name),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)

    companion object {
        private val sessions = LinkedHashMap<String, AudioSession>()
        private var running: InkAudioService? = null
        private var attached = 0
        /** Bound while an activity is joined, as Android stops a started service once its app has been in the background for a minute. */
        private val connection = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, service: IBinder) = Unit
            override fun onServiceDisconnected(name: ComponentName) = Unit
        }

        /** The session [name], started if need be. Null if it runs with other options or there are too many. */
        fun session(context: Context, name: String, options: AudioSessionOptions): AudioSession? {
            val existing = sessions[name]
            if (existing != null && existing.options != options) return null
            if (existing == null && sessions.size >= 8) return null
            context.startService(Intent(context, InkAudioService::class.java))
            return existing ?: AudioSession(context.applicationContext, name, options, detached = true).also { session ->
                sessions[name] = session
                session.player.observe { running?.refresh() }
                session.onTags { running?.refresh() }
                running?.refresh()
            }
        }

        /** An activity has joined (1) or left (-1) a session. Sessions stay while any is joined. */
        fun attach(context: Context, change: Int) {
            val application = context.applicationContext
            if (attached == 0) application.bindService(Intent(application, InkAudioService::class.java), connection, BIND_AUTO_CREATE)
            attached += change
            if (attached == 0) application.unbindService(connection)
            running?.refresh()
        }
    }
}
