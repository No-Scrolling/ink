package com.vandam.ink

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaDataSource
import android.media.MediaDescription
import android.media.MediaMetadata
import android.media.MediaMetadataRetriever
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.ViewConfiguration
import java.net.URL
import java.util.concurrent.Executors

internal data class AudioSessionOptions(
    val usage: AudioUsage,
    val cache: Boolean,
    val preloadNext: Long,
    val startupBuffer: Int,
)

/** What lock screens and notifications show of the current item. */
internal class AudioTags(val title: String, val artist: String, val album: String, val artwork: Bitmap?)

/** A player, its saved queue and the media session other apps and headsets reach it through. */
internal class AudioSession(
    private val context: Context,
    val name: String,
    val options: AudioSessionOptions,
    detached: Boolean,
) {
    val player = AudioPlayer(context, name, options.usage, options.cache, options.preloadNext, options.startupBuffer,
        AudioEffects.get(context, name))
    private val handler = Handler(Looper.getMainLooper())
    private val persistence = AudioQueuePersistence(context, name, player).apply { restore() }
    val media = MediaSession(context, "${context.packageName}:$name" + if (detached) "" else ":attached")
    var tags = AudioTags("", "", "", null)
        private set
    private var tagged: Any? = null
    /** Whether the tags were looked for since the item loaded. */
    private var retried = false
    private var shownDuration = -1L
    /** What a radio station says it plays, or else the item's own title. */
    val title get() = player.streamTitle ?: tags.title
    private var shownTitle = ""
    private var usage: AudioUsage? = null
    private var queuePublished = false
    private val artworkChanged = mutableListOf<() -> Unit>()

    private class Gesture(val presses: Int, val index: Int, val positionMs: Long, val going: Boolean)

    private var presses = 0
    private var pressedAt = 0L
    /** The gesture just acted on, and what it began from, in case another of its presses arrives late. */
    private var acted: Gesture? = null
    private val gesture = Runnable {
        val count = presses
        presses = 0
        acted = if (count < 3) Gesture(count, player.index, player.positionMs, player.going) else null
        when (count) {
            1 -> toggle()
            2 -> player.next()
            3 -> player.previous()
        }
    }

    init {
        context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
            media.setSessionActivity(PendingIntent.getActivity(context, 0, it,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE))
        }
        // Buttons, transport controls and queue commands, as earlier versions of Ink declared them.
        @Suppress("DEPRECATION")
        media.setFlags(7)
        media.setCallback(Callback(), handler)
        player.observe { changes ->
            if (changes and AUDIO_QUEUE != 0) publishQueue()
            publish()
        }
        publishQueue()
        publish()
        media.isActive = true
    }

    /** Runs [changed] when the artwork or tags arrive. */
    fun onTags(changed: () -> Unit) {
        artworkChanged += changed
    }

    fun release() {
        handler.removeCallbacks(gesture)
        persistence.close()
        media.release()
        player.release()
    }

    private fun toggle() {
        if (player.going && player.state != AudioState.IDLE) player.pause()
        else player.play()
    }

    private fun publishQueue() {
        if (queuePublished) return
        queuePublished = true
        // After the command which changed it, so a long queue does not delay it.
        handler.post {
            queuePublished = false
            if (player.released) return@post
            media.setQueue(player.queue.mapIndexed { index, item ->
                MediaSession.QueueItem(MediaDescription.Builder().setMediaId(item.id).setTitle(item.title)
                    .setSubtitle(item.artist.ifEmpty { null }).build(), index.toLong())
            })
        }
    }

    private fun publish() {
        val next = player.usage
        if (next != usage) {
            usage = next
            media.setPlaybackToLocal(next.attributes())
            media.setExtras(Bundle().apply { putString(SESSION_USAGE_EXTRA, next.value) })
        }
        val item = player.current
        val head = player.head
        val key = item?.let { listOf(it.uri, it.title, it.artist, it.album, it.artwork) }
        val changed = key != tagged
        if (changed) {
            tagged = key
            tags = AudioTags(item?.title.orEmpty(), item?.artist.orEmpty(), item?.album.orEmpty(), null)
        }
        if (changed) retried = false
        // A network source only has its tags once loaded.
        val loaded = item != null && player.prepared && !retried
        if (loaded) retried = true
        if (item != null && (changed || loaded && tags.artwork == null)) loadTags(item, head)
        if (changed || player.durationMs != shownDuration || title != shownTitle) publishMetadata()
        media.setPlaybackState(state())
    }

    private fun publishMetadata() {
        shownDuration = player.durationMs
        shownTitle = title
        val item = player.current ?: return media.setMetadata(null)
        val metadata = MediaMetadata.Builder()
            .putString(MediaMetadata.METADATA_KEY_MEDIA_ID, item.id)
            .putString(MediaMetadata.METADATA_KEY_MEDIA_URI, item.uri.toString())
            .putString(MediaMetadata.METADATA_KEY_TITLE, title)
        if (tags.artist.isNotEmpty()) metadata.putString(MediaMetadata.METADATA_KEY_ARTIST, tags.artist)
        if (tags.album.isNotEmpty()) metadata.putString(MediaMetadata.METADATA_KEY_ALBUM, tags.album)
        if (shownDuration > 0) metadata.putLong(MediaMetadata.METADATA_KEY_DURATION, shownDuration)
        if (item.artwork.isNotEmpty()) {
            metadata.putString(MediaMetadata.METADATA_KEY_ART_URI, item.artwork)
                .putString(MediaMetadata.METADATA_KEY_ALBUM_ART_URI, item.artwork)
                .putString(MediaMetadata.METADATA_KEY_DISPLAY_ICON_URI, item.artwork)
        }
        tags.artwork?.let {
            metadata.putBitmap(MediaMetadata.METADATA_KEY_DISPLAY_ICON, it)
                .putBitmap(MediaMetadata.METADATA_KEY_ALBUM_ART, it)
        }
        media.setMetadata(metadata.build())
    }

    /** Fills what the item does not say from the file itself, and fetches its artwork. */
    private fun loadTags(item: AudioItem, head: () -> ByteArray?) {
        val key = tagged
        loading.execute {
            var title = item.title
            var artist = item.artist
            var album = item.album
            var picture = item.artwork.takeIf { it.isNotEmpty() }?.let { runCatching { read(Uri.parse(it)) }.getOrNull() }
            if (title.isEmpty() || artist.isEmpty() || album.isEmpty() || item.artwork.isEmpty()) runCatching {
                MediaMetadataRetriever().use { retriever ->
                    when (item.uri.scheme) {
                        "file", "content" -> retriever.setDataSource(context, item.uri)
                        "asset" -> context.assets.openFd(item.uri.path.orEmpty().removePrefix("/")).use {
                            retriever.setDataSource(it.fileDescriptor, it.startOffset, it.length)
                        }
                        else -> retriever.setDataSource(Bytes(head()?.takeIf { it.isNotEmpty() } ?: return@runCatching))
                    }
                    fun tag(key: Int) = retriever.extractMetadata(key).orEmpty()
                    title = title.ifEmpty { tag(MediaMetadataRetriever.METADATA_KEY_TITLE) }
                    artist = artist.ifEmpty { tag(MediaMetadataRetriever.METADATA_KEY_ARTIST) }
                    album = album.ifEmpty { tag(MediaMetadataRetriever.METADATA_KEY_ALBUM) }
                    if (item.artwork.isEmpty()) picture = retriever.embeddedPicture
                }
            }
            val bitmap = picture?.let(::decode)
            handler.post {
                if (player.released || key != tagged) return@post
                tags = AudioTags(title, artist, album, bitmap)
                publishMetadata()
                artworkChanged.forEach { it() }
            }
        }
    }

    private fun read(uri: Uri): ByteArray? {
        val input = when (uri.scheme) {
            "http", "https" -> URL(uri.toString()).openConnection().apply {
                connectTimeout = 8_000
                readTimeout = 8_000
            }.getInputStream()
            "asset" -> context.assets.open(uri.path.orEmpty().removePrefix("/"))
            else -> context.contentResolver.openInputStream(uri)
        }
        return input?.use { it.readNBytes(16 * 1024 * 1024) }
    }

    private fun decode(bytes: ByteArray): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 1024) sample *= 2
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    private class Bytes(private val bytes: ByteArray) : MediaDataSource() {
        override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
            if (position >= bytes.size) return -1
            val count = minOf(size, bytes.size - position.toInt())
            bytes.copyInto(buffer, offset, position.toInt(), position.toInt() + count)
            return count
        }
        override fun getSize() = bytes.size.toLong()
        override fun close() = Unit
    }

    private fun state(): PlaybackState {
        val failure = player.failure
        val paused = !player.playing
        val state = when {
            failure != null -> PlaybackState.STATE_ERROR
            player.state == AudioState.IDLE -> PlaybackState.STATE_NONE
            player.state == AudioState.ENDED -> PlaybackState.STATE_STOPPED
            player.state == AudioState.BUFFERING -> if (player.playWhenReady) PlaybackState.STATE_BUFFERING else PlaybackState.STATE_PAUSED
            paused -> PlaybackState.STATE_PAUSED
            else -> PlaybackState.STATE_PLAYING
        }
        val showsPlay = !player.going || player.state == AudioState.IDLE
        var actions = PlaybackState.ACTION_STOP or PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_PREPARE or
            PlaybackState.ACTION_SET_PLAYBACK_SPEED or
            if (showsPlay) PlaybackState.ACTION_PLAY else PlaybackState.ACTION_PAUSE
        if (player.current != null) {
            actions = actions or PlaybackState.ACTION_SEEK_TO or PlaybackState.ACTION_SKIP_TO_QUEUE_ITEM
            actions = actions or if (player.usage == AudioUsage.SPEECH) {
                PlaybackState.ACTION_REWIND or PlaybackState.ACTION_FAST_FORWARD
            } else {
                PlaybackState.ACTION_SKIP_TO_PREVIOUS or if (player.hasNext) PlaybackState.ACTION_SKIP_TO_NEXT else 0
            }
        }
        return PlaybackState.Builder()
            .setState(state, player.positionMs, if (player.playing) player.speed else 0f, SystemClock.elapsedRealtime())
            .setActions(actions)
            .setBufferedPosition(player.bufferedMs)
            .setActiveQueueItemId(if (player.current == null) -1 else player.index.toLong())
            .setErrorMessage(failure?.message)
            .build()
    }

    private inner class Callback : MediaSession.Callback() {
        override fun onPlay() = player.play()
        override fun onPause() = player.pause()
        override fun onStop() = player.stop()
        override fun onPrepare() = player.prepare()
        override fun onSeekTo(position: Long) = player.seekTo(position)
        override fun onSkipToQueueItem(id: Long) = player.select(id.toInt())
        override fun onSetPlaybackSpeed(speed: Float) = player.setSpeed(speed.coerceIn(0.25f, 4f))
        override fun onSkipToNext() {
            if (player.usage == AudioUsage.MUSIC) player.next()
        }
        override fun onSkipToPrevious() {
            if (player.usage == AudioUsage.MUSIC) player.previous()
        }
        override fun onRewind() {
            if (player.usage == AudioUsage.SPEECH) player.seekBy(-AUDIO_SEEK_INCREMENT_MS)
        }
        override fun onFastForward() {
            if (player.usage == AudioUsage.SPEECH) player.seekBy(AUDIO_SEEK_INCREMENT_MS)
        }

        // Every key is handled here: skips work for speech too, and a headset's one button counts to three.
        override fun onMediaButtonEvent(intent: Intent): Boolean {
            val event = intent.getParcelableExtra(Intent.EXTRA_KEY_EVENT, KeyEvent::class.java) ?: return false
            val code = event.keyCode
            if (code !in KEYS) return false
            if (event.action != KeyEvent.ACTION_DOWN) return true
            val earlier = acted
            acted = null
            if (code == KeyEvent.KEYCODE_HEADSETHOOK || code == KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE) {
                // A held key does not count.
                if (event.repeatCount != 0) {
                    flush()
                    return true
                }
                // A busy phone can deliver presses late or all at once, so their own times say which belong together.
                // Bluetooth sends them without a time.
                val timeout = ViewConfiguration.getDoubleTapTimeout().toLong()
                val at = event.eventTime.takeIf { it > 0 } ?: SystemClock.uptimeMillis()
                val joins = at - pressedAt <= timeout
                pressedAt = at
                if (!joins) flush()
                else if (presses == 0 && earlier != null) resume(earlier)
                handler.removeCallbacks(gesture)
                if (++presses == 3) gesture.run()
                else handler.postDelayed(gesture, timeout)
                return true
            }
            flush()
            when (code) {
                KeyEvent.KEYCODE_MEDIA_NEXT -> player.next()
                KeyEvent.KEYCODE_MEDIA_PREVIOUS -> player.previous()
                else -> if (event.repeatCount == 0) when (code) {
                    KeyEvent.KEYCODE_MEDIA_PLAY -> player.play()
                    KeyEvent.KEYCODE_MEDIA_PAUSE -> player.pause()
                    KeyEvent.KEYCODE_MEDIA_STOP -> player.stop()
                    KeyEvent.KEYCODE_MEDIA_FAST_FORWARD, KeyEvent.KEYCODE_MEDIA_SKIP_FORWARD -> player.seekBy(AUDIO_SEEK_INCREMENT_MS)
                    KeyEvent.KEYCODE_MEDIA_REWIND, KeyEvent.KEYCODE_MEDIA_SKIP_BACKWARD -> player.seekBy(-AUDIO_SEEK_INCREMENT_MS)
                }
            }
            return true
        }

        private fun flush() {
            if (presses == 0) return
            handler.removeCallbacks(gesture)
            gesture.run()
            acted = null
        }

        private fun resume(gesture: Gesture) {
            presses = gesture.presses
            if (player.index != gesture.index) {
                player.select(gesture.index)
                player.seekTo(gesture.positionMs)
            }
            if (gesture.going) player.play() else player.pause()
        }
    }

    private companion object {
        private val loading = Executors.newSingleThreadExecutor()
        private val KEYS = setOf(
            KeyEvent.KEYCODE_HEADSETHOOK, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, KeyEvent.KEYCODE_MEDIA_PLAY,
            KeyEvent.KEYCODE_MEDIA_PAUSE, KeyEvent.KEYCODE_MEDIA_STOP, KeyEvent.KEYCODE_MEDIA_NEXT,
            KeyEvent.KEYCODE_MEDIA_PREVIOUS, KeyEvent.KEYCODE_MEDIA_FAST_FORWARD, KeyEvent.KEYCODE_MEDIA_SKIP_FORWARD,
            KeyEvent.KEYCODE_MEDIA_REWIND, KeyEvent.KEYCODE_MEDIA_SKIP_BACKWARD,
        )
    }
}
