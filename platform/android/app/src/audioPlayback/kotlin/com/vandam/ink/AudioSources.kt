package com.vandam.ink

import android.content.Context
import android.media.MediaDataSource
import android.media.MediaExtractor
import android.net.Uri
import java.io.Closeable
import java.io.FileNotFoundException
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.util.function.BooleanSupplier

/** One open read of a resource from some position. */
internal class OpenedAudio(
    val input: InputStream,
    /** Length of the whole resource, or null when it has no known end. */
    val total: Long?,
    val seek: ((Long) -> Unit)? = null,
    /** A radio stream, which only ever gives what is on now. */
    val live: Boolean = false,
    /** The title that a radio stream last gave for the sound read next. */
    val title: () -> String? = { null },
    private val interrupt: () -> Unit,
) : Closeable {
    override fun close() {
        runCatching(interrupt)
    }
}

/** Opens [position] of a resource. [cancelled] turns true when nothing waits for it any more. */
internal fun interface AudioOpener {
    fun open(position: Long, cancelled: BooleanSupplier): OpenedAudio
}

/** A failure which opening again cannot fix. */
internal class PermanentAudioException(message: String) : IOException(message)

private const val REDIRECTS = 20
private const val TIMEOUT_MS = 8_000

internal fun httpOpener(url: String) = AudioOpener { position, cancelled ->
    var current = URL(url)
    var redirects = 0
    var opened: OpenedAudio? = null
    while (opened == null) {
        if (cancelled.asBoolean) throw PermanentAudioException("Audio source is closed")
        val connection = current.openConnection() as HttpURLConnection
        connection.connectTimeout = TIMEOUT_MS
        connection.readTimeout = TIMEOUT_MS
        connection.instanceFollowRedirects = false
        connection.setRequestProperty("Accept-Encoding", "identity")
        connection.setRequestProperty("Icy-MetaData", "1")
        if (position > 0) connection.setRequestProperty("Range", "bytes=$position-")
        val status = connection.responseCode
        if (status in listOf(300, 301, 302, 303, 307, 308)) {
            val location = connection.getHeaderField("Location")
            connection.disconnect()
            if (location == null || ++redirects > REDIRECTS) throw PermanentAudioException("Audio redirect failed")
            val next = URL(current, location)
            val crossed = next.protocol != current.protocol
            if (next.protocol !in listOf("http", "https") || crossed && !BuildConfig.INK_CLEARTEXT_NETWORK_ENABLED) {
                throw PermanentAudioException("Audio redirect to ${next.protocol} is not allowed")
            }
            current = next
            continue
        }
        val range = connection.getHeaderField("Content-Range")
        val size = range?.substringAfterLast('/')?.toLongOrNull()
        if (status == 416 && size == position) {
            connection.disconnect()
            opened = OpenedAudio("".byteInputStream(), size) {}
            continue
        }
        if (status != 200 && status != 206) {
            connection.disconnect()
            throw IOException("Audio request failed with status $status")
        }
        val length = connection.contentLengthLong.takeIf { it >= 0 }
        val input = connection.inputStream
        val interval = connection.getHeaderFieldInt("icy-metaint", 0)
        if (interval > 0 || length == null && connection.headerFields.keys.any { it?.startsWith("icy-", true) == true }) {
            val icy = if (interval > 0) IcyInput(input, interval) else null
            opened = OpenedAudio(icy ?: input, null, live = true, title = { icy?.title }) { connection.disconnect() }
            continue
        }
        // A server without ranges sends the whole resource again.
        if (status == 200) skipFully(input, position)
        opened = OpenedAudio(input, if (status == 200) length else size ?: length?.plus(position)) { connection.disconnect() }
    }
    opened
}

/** Takes out the titles that a radio stream puts between every [interval] bytes of sound. */
internal class IcyInput(private val input: InputStream, private val interval: Int) : InputStream() {
    var title: String? = null
        private set
    private var left = interval

    override fun read(): Int = ByteArray(1).let { if (read(it, 0, 1) < 0) -1 else it[0].toInt() and 255 }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (left == 0) {
            val size = input.read() * 16
            if (size < 0) return -1
            val block = input.readNBytes(size)
            if (block.size < size) return -1
            streamTitle(block)?.let { title = it }
            left = interval
        }
        val count = input.read(buffer, offset, minOf(length, left))
        if (count > 0) left -= count
        return count
    }

    /** The title in `StreamTitle='…';StreamUrl='…';`, which is empty where the station clears it. */
    private fun streamTitle(block: ByteArray): String? {
        val text = try {
            Charsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(block)).toString()
        } catch (error: CharacterCodingException) {
            block.toString(Charsets.ISO_8859_1)
        }
        val start = text.indexOf("StreamTitle='").takeIf { it >= 0 } ?: return null
        val rest = text.substring(start + "StreamTitle='".length).trimEnd('\u0000')
        // Titles have apostrophes of their own.
        return rest.substringBefore("';", rest.substringBeforeLast('\'')).trim()
    }
}

private fun skipFully(input: InputStream, count: Long) {
    val buffer = ByteArray(16 * 1024)
    var remaining = count
    while (remaining > 0) {
        val read = input.read(buffer, 0, minOf(remaining, buffer.size.toLong()).toInt())
        if (read < 0) throw PermanentAudioException("Audio position is past the end")
        remaining -= read
    }
}

internal fun providerOpener(context: Context, uri: Uri) = AudioOpener { position, cancelled ->
    val stream = InkMediaSources.source(context, uri).open(uri, position, null, InkMediaPurpose.PLAYBACK, cancelled)
    if (stream.position != position) {
        stream.close()
        throw PermanentAudioException("Media source did not honour the requested position")
    }
    OpenedAudio(stream.input, stream.total, stream.seek, interrupt = stream::close)
}

private const val WINDOW = 2 * 1024 * 1024
private const val SKIP = 1024 * 1024
private const val HEAD = 1024 * 1024
/** Enough to tell what a radio stream is, and less than stations send at once. */
private const val LIVE_HEAD = 32 * 1024

/**
 * A resource read by position. Recent bytes are kept for short backward seeks, a lost connection
 * opens again where it stopped, and [close] interrupts a read that is waiting.
 */
internal class AudioStreamSource(private val opener: AudioOpener) : MediaDataSource(), BooleanSupplier {
    @Volatile private var closed = false
    @Volatile private var opened: OpenedAudio? = null
    /** The first failure which reading could not recover from. */
    @Volatile var error: Exception? = null
        private set
    /** The start of the resource, where its tags are. */
    @Volatile var head = ByteArray(0)
        private set
    private var headBytes = java.io.ByteArrayOutputStream()
    private val window = ByteArray(WINDOW)
    private var windowStart = 0L
    private var offset = 0L
    private var total: Long? = null
    private var failures = 0
    /** Whether this is a radio stream. It ends with its connection, as an extractor cannot follow the jump to another. */
    @Volatile var live = false
        private set
    private var over = false
    /**
     * Set while an extractor finds out what this is, when a live stream seems to end after [LIVE_HEAD]. The Light
     * Phone's own extractor would read 500 KB, which takes a station half a minute to send.
     */
    @Volatile var opening = false
    /** The title of what was read last. */
    @Volatile var title: String? = null
        private set
    private var titleAhead: String? = null
    private val titles = ArrayDeque<Pair<Long, String?>>()
    private val scratch = ByteArray(64 * 1024)
    private val wait = Object()

    override fun getAsBoolean() = closed

    override fun getSize(): Long = synchronized(window) {
        if (opened == null && total == null) attempt { connect(0) }
        total ?: -1
    }

    override fun readAt(position: Long, buffer: ByteArray, at: Int, size: Int): Int = synchronized(window) {
        if (size == 0) return 0
        var result = -1
        attempt { result = read(position, buffer, at, size) }
        result
    }

    private fun read(position: Long, buffer: ByteArray, at: Int, size: Int): Int {
        total?.let { if (position >= it) return -1 }
        if (position < windowStart || position > offset + SKIP) reposition(position)
        while (position >= offset) {
            if (over || opening && live && position >= LIVE_HEAD) return -1
            if (opened == null) connect(offset)
            val current = requireNotNull(opened)
            val count = try {
                current.input.read(scratch)
            } catch (failure: IOException) {
                if (live) -1 else throw failure
            }
            if (current.title() != titleAhead) {
                titleAhead = current.title()
                titles.addLast(offset to titleAhead)
            }
            if (count < 0) {
                over = live
                if (over) return -1
                // Ending early is a lost connection.
                if (total?.let { offset < it } == true) throw IOException("Audio stream ended early")
                return -1
            }
            keep(scratch, count)
            failures = 0
        }
        while (titles.isNotEmpty() && titles.first().first <= position) title = titles.removeFirst().second
        val count = minOf(size.toLong(), offset - position).toInt()
        val from = (position % WINDOW).toInt()
        val first = minOf(count, WINDOW - from)
        window.copyInto(buffer, at, from, from + first)
        window.copyInto(buffer, at + first, 0, count - first)
        return count
    }

    private fun keep(bytes: ByteArray, count: Int) {
        if (offset == headBytes.size().toLong() && headBytes.size() < HEAD) {
            headBytes.write(bytes, 0, minOf(count, HEAD - headBytes.size()))
        }
        val to = (offset % WINDOW).toInt()
        val first = minOf(count, WINDOW - to)
        bytes.copyInto(window, to, 0, first)
        bytes.copyInto(window, 0, first, count)
        offset += count
        windowStart = maxOf(windowStart, offset - WINDOW)
    }

    fun tags(): ByteArray = synchronized(window) { headBytes.toByteArray() }

    private fun reposition(position: Long) {
        val current = opened
        val seek = current?.seek
        if (seek != null) seek(position) else disconnect()
        windowStart = position
        offset = position
    }

    private fun connect(position: Long) {
        val next = opener.open(position, this)
        opened = next
        if (closed) {
            disconnect()
            throw PermanentAudioException("Audio source is closed")
        }
        total = next.total
        live = next.live
        // A provider may only be able to seek a stream which it opened from the start.
        if (position != offset) {
            offset = position
            windowStart = position
        }
    }

    private fun attempt(action: () -> Unit) {
        while (true) {
            error?.let { throw IOException(it.message, it) }
            try {
                action()
                return
            } catch (failure: Exception) {
                disconnect()
                val delay = retryDelay(failure, ++failures)
                if (closed || delay == null) {
                    error = failure
                    throw IOException(failure.message, failure)
                }
                synchronized(wait) { if (!closed && delay > 0) wait.wait(delay) }
            }
        }
    }

    private fun retryDelay(failure: Exception, count: Int): Long? = when (failure) {
        is InkMediaRetryException -> failure.retryAfterMillis.takeIf { count <= failure.maxRetries }
        is PermanentAudioException, is FileNotFoundException -> null
        is IOException -> minOf((count - 1) * 1000L, 5000L).takeIf { count <= 3 }
        else -> null
    }

    private fun disconnect() {
        val current = opened ?: return
        opened = null
        current.close()
    }

    override fun close() {
        closed = true
        synchronized(wait) { wait.notifyAll() }
        opened?.close()
    }
}

/** An extractor over one item's bytes, and what went wrong reading them. */
internal class AudioInput(
    val extractor: MediaExtractor,
    val stream: AudioStreamSource?,
    private val closeFile: () -> Unit = {},
    val dash: DashAudio? = null,
    /** The media time at which a DASH stream was joined. */
    val partStartUs: Long = 0,
) {
    /** Unblocks a read on the loading thread, from any thread. */
    fun interrupt() {
        stream?.close()
    }

    fun release() {
        stream?.close()
        extractor.release()
        runCatching(closeFile)
    }
}

/**
 * Opens [uri] on the calling thread, from the DASH segment which holds [startUs]. [register] sees a
 * network source before it can block.
 */
internal fun openAudioInput(
    context: Context,
    uri: Uri,
    cacheKey: String?,
    startUs: Long,
    register: (AudioStreamSource) -> Unit,
): AudioInput {
    fun http(url: String, key: String?): AudioOpener {
        val upstream = httpOpener(url)
        return if (key == null) upstream else AudioCache.get(context)?.opener(key, upstream) ?: upstream
    }
    val extractor = MediaExtractor()
    try {
        when (uri.scheme) {
            "http", "https", "ink-source" -> {
                var opener = if (uri.scheme == "ink-source") providerOpener(context, uri) else http(uri.toString(), cacheKey)
                var dash: DashAudio? = null
                var partStartUs = 0L
                if (uri.scheme != "ink-source" && uri.path.orEmpty().endsWith(".mpd")) {
                    // Segments are cached by their own addresses.
                    val manifests = AudioStreamSource(http(uri.toString(), if (cacheKey == null) null else uri.toString()))
                    register(manifests)
                    val manifest = try {
                        parseDash(uri.toString(), readManifest(manifests))
                    } finally {
                        manifests.close()
                    }
                    dash = manifest
                    opener = if (manifest.parts.isEmpty()) {
                        http(manifest.url, if (cacheKey == null) null else manifest.url)
                    } else {
                        val first = manifest.parts.indexOfLast { it.startUs <= startUs }.coerceAtLeast(0)
                        partStartUs = manifest.parts[first].startUs
                        joinedOpener(listOfNotNull(manifest.initialisation) + manifest.parts.drop(first)) {
                            http(it.url, if (cacheKey == null) null else it.url + (it.range?.let { range -> "#$range" } ?: ""))
                        }
                    }
                }
                val stream = AudioStreamSource(opener)
                register(stream)
                stream.opening = true
                try {
                    extractor.setDataSource(stream)
                } catch (error: Exception) {
                    throw stream.error ?: error
                } finally {
                    stream.opening = false
                }
                return AudioInput(extractor, stream, dash = dash, partStartUs = partStartUs)
            }
            "asset" -> {
                val file = context.assets.openFd(uri.path.orEmpty().removePrefix("/"))
                extractor.setDataSource(file.fileDescriptor, file.startOffset, file.length)
                return AudioInput(extractor, null, { file.close() })
            }
            else -> {
                val file = context.contentResolver.openAssetFileDescriptor(uri, "r")
                    ?: throw FileNotFoundException("Audio is unavailable: $uri")
                if (file.declaredLength < 0) extractor.setDataSource(file.fileDescriptor)
                else extractor.setDataSource(file.fileDescriptor, file.startOffset, file.declaredLength)
                return AudioInput(extractor, null, { file.close() })
            }
        }
    } catch (error: Exception) {
        extractor.release()
        throw error
    }
}
