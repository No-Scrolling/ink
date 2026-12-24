package com.vandam.ink

import android.content.Context
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import android.os.Process
import java.nio.ByteBuffer

internal class AudioSample(val data: ByteArray, val timeUs: Long)

private const val BUFFER_US = 50_000_000L
private const val BUFFER_BYTES = 16 * 1024 * 1024
/** Shorter sounds end before the chip has saved anything. */
private const val MINIMUM_CHIP_US = 10_000_000L

/**
 * Reads an item's compressed samples on its own thread, so a blocked read never stops the sound.
 * With a [chipUsage], it first listens to the end of a local item that the [AudioChip] could play, to set [runsOn].
 * [changed] is called from that thread when there is something new for the player.
 */
internal class AudioLoader(
    private val context: Context,
    private val uri: Uri,
    private val cacheKey: String?,
    private val startUs: Long,
    @Volatile var limitUs: Long,
    private val chipUsage: AudioUsage?,
    private val changed: () -> Unit,
) : Thread("InkAudioLoader") {
    private val lock = Object()
    private val samples = java.util.ArrayDeque<AudioSample>()
    private var bytes = 0
    private var seekUs: Long? = null
    private var closed = false
    @Volatile private var source: AudioStreamSource? = null
    @Volatile private var input: AudioInput? = null
    /** Set once the source is readable. */
    @Volatile var format: MediaFormat? = null
        private set
    @Volatile var failure: Exception? = null
        private set
    @Volatile var ended = false
        private set
    @Volatile var full = false
        private set
    /** Where the extractor's times sit against the item's: a joined DASH segment may count from zero. */
    @Volatile var shiftUs = 0L
        private set
    @Volatile var durationUs = 0L
        private set
    @Volatile var lastUs = 0L
        private set
    /** Whether the item may run into the next one without a pause. This cannot be known of a network item. */
    var runsOn = true
        private set
    /** An MP4 edit list already puts the encoder's delay before zero. */
    var delayInTimes = false
        private set
    val network get() = uri.scheme == "http" || uri.scheme == "https" || uri.scheme == "ink-source"
    /** A DASH stream is joined at a segment, so a seek opens it again. */
    val seekable get() = input?.dash?.parts.isNullOrEmpty()

    /** The tags at the start of a network source. */
    fun tags(): ByteArray? = input?.stream?.tags()

    fun poll(): AudioSample? = synchronized(lock) {
        if (seekUs != null) return null
        samples.pollFirst()?.also {
            bytes -= it.data.size
            if (full) {
                full = false
                lock.notifyAll()
            }
        }
    }

    val size get() = synchronized(lock) { bytes }

    val empty get() = synchronized(lock) { samples.isEmpty() || seekUs != null }

    fun resize(limit: Long) = synchronized(lock) {
        limitUs = limit
        full = false
        lock.notifyAll()
    }

    fun seek(timeUs: Long) = synchronized(lock) {
        seekUs = timeUs
        samples.clear()
        bytes = 0
        ended = false
        full = false
        lastUs = timeUs
        lock.notifyAll()
    }

    fun close() {
        synchronized(lock) {
            closed = true
            samples.clear()
            lock.notifyAll()
        }
        source?.close()
        input?.interrupt()
    }

    override fun run() {
        Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
        try {
            load()
        } catch (error: Exception) {
            fail(source?.error ?: error)
        } catch (error: OutOfMemoryError) {
            fail(UnsupportedOperationException("Audio needs too much memory"))
        } finally {
            input?.release()
        }
    }

    private fun fail(error: Exception) {
        if (synchronized(lock) { closed }) return
        failure = error
        changed()
    }

    private fun load() {
        val opened = openAudioInput(context, uri, cacheKey, startUs) {
            source = it
            if (synchronized(lock) { closed }) it.close()
        }
        input = opened
        val extractor = opened.extractor
        val track = (0 until extractor.trackCount).firstOrNull {
            extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME).orEmpty().startsWith("audio/")
        } ?: throw UnsupportedOperationException("No audio track")
        extractor.selectTrack(track)
        val found = extractor.getTrackFormat(track)
        val dash = opened.dash
        delayInTimes = extractor.sampleTime < 0
        durationUs = dash?.durationUs?.takeIf { it > 0 }
            ?: if (found.containsKey(MediaFormat.KEY_DURATION)) found.getLong(MediaFormat.KEY_DURATION) else 0
        if (dash != null && dash.parts.isNotEmpty()) {
            val first = extractor.sampleTime.coerceAtLeast(0)
            val expected = opened.partStartUs + dash.offsetUs
            shiftUs = (if (kotlin.math.abs(first - expected) < first) 0 else opened.partStartUs) - dash.offsetUs
        } else {
            val listen = chipUsage != null && !network && durationUs > MINIMUM_CHIP_US && AudioChip.plays(found, chipUsage)
            runsOn = if (listen) runCatching { endsWithSound(extractor, found, durationUs) }.getOrDefault(true) else !network
            if (listen || startUs > 0) extractor.seekTo(startUs, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
        }
        lastUs = startUs
        // The file says this itself. A sample that turns out larger is a playback error.
        val largest = if (found.containsKey(MediaFormat.KEY_MAX_INPUT_SIZE)) found.getInteger(MediaFormat.KEY_MAX_INPUT_SIZE).coerceIn(64 * 1024, BUFFER_BYTES)
            else 1024 * 1024
        format = found
        changed()
        val buffer = ByteBuffer.allocateDirect(largest)
        var startedUs = startUs
        while (true) {
            synchronized(lock) {
                while (!closed && seekUs == null && (ended || full)) lock.wait()
                if (closed) return
                seekUs?.let {
                    extractor.seekTo(it, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
                    startedUs = it
                    seekUs = null
                }
            }
            val size = extractor.readSampleData(buffer, 0)
            if (size < 0) {
                // The extractor reports a failed read as the end.
                opened.stream?.error?.let { throw it }
                synchronized(lock) { if (seekUs == null) ended = true }
                changed()
                continue
            }
            val data = ByteArray(size)
            buffer.position(0)
            buffer.get(data)
            buffer.clear()
            val timeUs = extractor.sampleTime + shiftUs
            extractor.advance()
            val first = synchronized(lock) {
                if (seekUs != null) return@synchronized false
                samples.addLast(AudioSample(data, timeUs))
                bytes += data.size
                lastUs = timeUs
                full = bytes >= BUFFER_BYTES || timeUs - maxOf(samples.peekFirst()!!.timeUs, startedUs) >= limitUs
                samples.size == 1 || full
            }
            if (first) changed()
        }
    }
}
