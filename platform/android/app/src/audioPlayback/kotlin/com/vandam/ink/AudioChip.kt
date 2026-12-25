package com.vandam.ink

import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.os.SystemClock
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.abs

/**
 * The phone's audio chip, which takes MP3 as it is and decodes it while the processor idles. One track in the
 * whole system can have it.
 */
internal object AudioChip {
    /** Rates that have played on a Light Phone III. It claims others, and AAC, which locks it until a restart. */
    private val rates = setOf(22_050, 44_100, 48_000)

    /** Once it has stopped by itself it is left alone. */
    @Volatile var failed = false
    @Volatile private var freeAt = 0L

    val free get() = SystemClock.elapsedRealtime() >= freeAt

    fun plays(track: MediaFormat, usage: AudioUsage): Boolean {
        val rate = track.getInteger(MediaFormat.KEY_SAMPLE_RATE)
        val channels = track.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
        return !failed && track.getString(MediaFormat.KEY_MIME) == MediaFormat.MIMETYPE_AUDIO_MPEG && rate in rates && channels in 1..2 &&
            AudioManager.getPlaybackOffloadSupport(format(rate, channels), usage.attributes()) != AudioManager.PLAYBACK_OFFLOAD_NOT_SUPPORTED
    }

    private fun format(rate: Int, channels: Int) = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_MP3).setSampleRate(rate)
        .setChannelMask(if (channels == 1) AudioFormat.CHANNEL_OUT_MONO else AudioFormat.CHANNEL_OUT_STEREO).build()

    /** A track on the chip, or null while something else has it. */
    fun open(rate: Int, channels: Int, usage: AudioUsage): AudioTrack? = try {
        AudioTrack.Builder().setAudioAttributes(usage.attributes()).setAudioFormat(format(rate, channels))
            .setTransferMode(AudioTrack.MODE_STREAM).setOffloadedPlayback(true).setBufferSizeInBytes(CHIP_BYTES).build()
    } catch (error: UnsupportedOperationException) {
        release()
        null
    }

    /** The system keeps the chip for some seconds after a track has let go of it. */
    fun release() {
        freeAt = SystemClock.elapsedRealtime() + 5_000
    }
}

/** What the system holds for the chip, and so what is worth writing at once. */
internal const val CHIP_BYTES = 32 * 1024

private const val WRAP = 1L shl 32

/**
 * How many frames the chip has played of those written. Its own count falls to zero when it runs out of them, and
 * after a restart it shows an old value for a moment, so a count is held against the time that has passed.
 */
internal class ChipClock(private val rate: Int, private var checked: Long) {
    private var written = 0L
    private var before = 0L
    private var counted = 0L

    @Synchronized fun wrote(frames: Long) {
        written = frames
    }

    /** The chip said that it has played everything. */
    @Synchronized fun ended(now: Long) {
        before = written
        counted = 0
        checked = now
    }

    /** Takes the chip's [count] at the time [now], in milliseconds. */
    @Synchronized fun played(count: Long, now: Long, paused: Boolean): Long {
        val most = ((if (paused) 0 else now - checked) + 200) * rate / 1000
        // The count has 32 bits.
        if (count < counted && count + WRAP - counted <= most) {
            before += WRAP
            counted -= WRAP
        }
        val restarted = count < counted
        // Neither what comes next nor a new start, such as a count that another thread read a moment earlier.
        if (count - (if (restarted) 0 else counted) > most) return before + counted
        // A chip that was taken away counts from zero too, long before it could have played everything.
        if (restarted) before = minOf(written, before + counted + most)
        counted = count
        checked = now
        return minOf(before + counted, written)
    }
}

/**
 * Whether there is still sound at the end of a track, as where one song runs into the next. The chip also plays the
 * silence that encoders add there, so those two would be heard apart.
 */
internal fun endsWithSound(extractor: MediaExtractor, format: MediaFormat, durationUs: Long): Boolean {
    extractor.seekTo((durationUs - 300_000).coerceAtLeast(0), MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
    val codec = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)!!)
    val sound = ByteArrayOutputStream()
    try {
        codec.configure(format, null, null, 0)
        codec.start()
        val info = MediaCodec.BufferInfo()
        var samples = 0
        var ended = false
        while (true) {
            val input = if (ended) -1 else codec.dequeueInputBuffer(0)
            if (input >= 0) {
                val size = extractor.readSampleData(codec.getInputBuffer(input)!!, 0)
                ended = size < 0
                codec.queueInputBuffer(input, 0, maxOf(size, 0), 0, if (ended) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0)
                extractor.advance()
                // The seek landed far from the end.
                if (++samples > 200) return true
            }
            val output = codec.dequeueOutputBuffer(info, 5_000)
            if (output < 0) continue
            val part = ByteArray(info.size)
            codec.getOutputBuffer(output)!!.apply { position(info.offset) }.get(part)
            sound.write(part)
            codec.releaseOutputBuffer(output, false)
            if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
        }
    } finally {
        codec.release()
    }
    val values = ByteBuffer.wrap(sound.toByteArray()).order(ByteOrder.nativeOrder()).asShortBuffer()
    // Longer than what any encoder adds.
    val end = format.getInteger(MediaFormat.KEY_SAMPLE_RATE) * format.getInteger(MediaFormat.KEY_CHANNEL_COUNT) / 10
    return (maxOf(0, values.limit() - end) until values.limit()).any { abs(values.get(it).toInt()) > QUIET }
}

/** 48 dB below the loudest. */
private const val QUIET = 128
