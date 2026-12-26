package com.vandam.ink

import android.content.Context
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaCodecList
import android.media.MediaFormat
import android.media.PlaybackParams
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.Process
import android.os.SystemClock
import android.util.Log
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.roundToInt
import kotlin.math.roundToLong

/** One thing to play. A new [serial] is a new load, even of the same address. */
internal data class AudioSpec(val serial: Int, val uri: Uri, val cacheKey: String?, val usage: AudioUsage)

internal class AudioFailure(val kind: String, val message: String, val retryable: Boolean)

/** How many frames a track has played since it last counted from zero. Its own count starts again after 2^32 of them. */
internal class FrameCounter {
    private var total = 0L

    fun reset() {
        total = 0
    }

    /** Takes the track's [count]. One from a moment earlier changes nothing. */
    fun played(count: Int): Long {
        total += (count - total.toInt()).coerceAtLeast(0)
        return total
    }
}

/** Called on the main thread with the serial they concern. */
internal interface AudioEngineEvents {
    fun onReady(serial: Int, ready: Boolean)
    fun onAdvanced(serial: Int)
    fun onEnded(serial: Int)
    fun onFailed(serial: Int, failure: AudioFailure)
    fun onPrepared(serial: Int, durationMs: Long, tags: () -> ByteArray?)
    /** A radio stream says what it plays from about now, which is empty for nothing. */
    fun onTitle(serial: Int, title: String)
}

private const val BUFFER_US = 50_000_000L
private const val REBUFFER_US = 2_000_000L
private const val PREROLL_US = 100_000L
private const val STALL_MS = 500L
/** Longer than Bluetooth takes to start. */
private const val CHIP_STALL_MS = 2_500L
/** The longest wait while the chip plays, which also bounds how late a stop is noticed. */
private const val CHIP_CHECK_MS = 1_000L

/**
 * Decodes items, runs the effects and writes to an [AudioTrack] on one playback thread. What the [AudioChip]
 * can play as it is goes there undecoded. The public functions post to the thread, except the positions, which
 * any thread may read.
 */
internal class AudioEngine(
    private val context: Context,
    private val effects: AudioEffects,
    private val startupBufferUs: Long,
    private val preloadNextUs: Long,
    private val events: AudioEngineEvents,
) {
    private val thread = HandlerThread("InkAudio", Process.THREAD_PRIORITY_AUDIO).apply { start() }
    private val handler = Handler(thread.looper)
    private val main = Handler(Looper.getMainLooper())
    private val work = Runnable { work() }

    private var current: Stream? = null
    private var next: AudioSpec? = null
    private var nextLoader: AudioLoader? = null
    private var playing = false
    private var speed = 1f
    @Volatile private var volume = 1f
    private var skipSilence = false

    private var track: AudioTrack? = null
    private var trackRate = 0
    private var trackChannels = 0
    private var trackUsage = AudioUsage.MUSIC
    /** Set while [track] is on the audio chip. */
    @Volatile private var clock: ChipClock? = null
    /** The chip was told that nothing follows. Without that it holds back the last part for a while. */
    private var chipStopped = false
    private var written = 0L
    private val frames = FrameCounter()
    private var lastHead = 0L
    private var headMoved = 0L
    /** The next item's format differs, so the track before is playing out. */
    private var draining = false
    private var pending = ByteBuffer.allocateDirect(64 * 1024).order(ByteOrder.nativeOrder()).apply { limit(0) }
    private var pendingEndUs = 0L
    /** How many frames of sound [pending] is, on the chip. */
    private var pendingFrames = 0L

    private var ready = false
    private var rebuffering = false
    private var ended = false

    /** Which media time of which load sits at a frame of the track. */
    private class Mark(val frame: Long, val mediaUs: Long, val serial: Int)
    private val marks = ArrayList<Mark>()
    private var shown: AudioTrack? = null
    private var bufferedSerial = 0
    private var bufferedUs = 0L
    private val boundaries = ArrayList<Mark>()
    /** The last position of a load whose marks have gone. */
    private var retired: Mark? = null
    /** The load which the player was last told is playing. */
    private var heard: AudioSpec? = null

    fun load(spec: AudioSpec, positionUs: Long) {
        synchronized(marks) {
            marks.clear()
            marks.add(Mark(0, positionUs, spec.serial))
            shown = null
            bufferedSerial = spec.serial
            bufferedUs = positionUs
        }
        handler.post { start(spec, positionUs) }
    }

    fun next(spec: AudioSpec?) = post { setNext(spec) }
    fun play(value: Boolean) = post { playing = value }
    fun speed(value: Float) = post {
        if (speed != value) {
            speed = value
            leaveChip()
            if (clock == null) track?.let(::applySpeed)
        }
    }
    fun volume(value: Float) {
        if (value == volume) return
        volume = value
        post { track?.setVolume(value) }
    }
    fun skipSilence(value: Boolean) = post {
        skipSilence = value
        leaveChip()
    }
    fun voiceBoostChanged() = post { leaveChip() }
    fun stop() {
        synchronized(marks) {
            marks.clear()
            shown = null
        }
        post { reset() }
    }

    fun release() {
        stop()
        handler.post { thread.quit() }
    }

    fun positionUs(serial: Int): Long? = synchronized(marks) {
        val head = shown?.let(::head) ?: 0
        var before: Mark? = null
        var after: Mark? = null
        for (mark in marks) {
            if (mark.serial != serial) continue
            if (mark.frame <= head) before = mark else {
                after = mark
                break
            }
        }
        val from = before ?: return@synchronized after?.mediaUs ?: retired?.takeIf { it.serial == serial }?.mediaUs
        val to = after ?: return@synchronized from.mediaUs
        from.mediaUs + (to.mediaUs - from.mediaUs) * (head - from.frame) / (to.frame - from.frame)
    }

    fun bufferedUs(serial: Int): Long? = synchronized(marks) { bufferedUs.takeIf { serial == bufferedSerial } }

    private fun post(action: () -> Unit) {
        handler.post {
            action()
            wake()
        }
    }

    private fun wake() {
        handler.removeCallbacks(work)
        handler.post(work)
    }

    private fun emit(action: () -> Unit) {
        main.post(action)
    }

    private fun loader(spec: AudioSpec, startUs: Long, limitUs: Long) =
        AudioLoader(context, spec.uri, spec.cacheKey, startUs, limitUs, spec.usage.takeIf { soundUnchanged }) { wake() }.apply { start() }

    /** Whether what is decoded is played as it is. */
    private val soundUnchanged get() = speed == 1f && !skipSilence && !effects.voiceBoost

    /** The chip cannot change the sound, so the app decodes the item from here on. */
    private fun leaveChip() {
        if (!soundUnchanged && (clock != null || current?.onChip == true)) startOver()
    }

    /** Starts the item being heard again from its position. */
    private fun startOver(positionUs: Long? = null) {
        val playingNow = heard ?: return
        val from = positionUs ?: positionUs(playingNow.serial) ?: 0
        val following = current?.spec?.takeIf { it != playingNow }
        if (following != null) next = null
        start(playingNow, from)
        if (following != null) setNext(following)
    }

    private fun start(spec: AudioSpec, positionUs: Long) {
        val old = current
        val from = (positionUs - PREROLL_US).coerceAtLeast(0)
        flush()
        current = if (old != null && old.spec == spec && old.loader.seekable && old.loader.failure == null) {
            old.apply { restart(positionUs) }.also { it.loader.seek(from) }
        } else {
            old?.release()
            val preloaded = nextLoader?.takeIf { next == spec && positionUs == 0L }
            if (preloaded != null) {
                nextLoader = null
                preloaded.resize(BUFFER_US)
            }
            if (next == spec) {
                if (preloaded == null) nextLoader?.close()
                nextLoader = null
                next = null
            }
            Stream(spec, preloaded ?: loader(spec, from, BUFFER_US), positionUs)
        }
        heard = spec
        synchronized(marks) {
            marks.clear()
            marks.add(Mark(0, positionUs, spec.serial))
            shown = track
        }
        wake()
    }

    private fun setNext(spec: AudioSpec?) {
        // What already follows in the track is no longer what comes next: the item playing starts over from here.
        val playingNow = heard
        if (boundaries.isNotEmpty() && spec?.serial != boundaries[boundaries.lastIndex].serial && playingNow != null) {
            next = null
            start(playingNow, positionUs(playingNow.serial) ?: 0)
        }
        if (spec == next) return
        nextLoader?.close()
        nextLoader = null
        next = spec
    }

    private fun flush() {
        track?.let {
            if (clock != null) {
                emptyChip(it)
                startClock()
                return@let
            }
            it.pause()
            restart(it::flush)
            it.setStartThresholdInFrames(trackRate / 10)
        }
        written = 0
        pending.limit(0)
        boundaries.clear()
        ready = false
        rebuffering = false
        ended = false
    }

    private fun releaseTrack() {
        synchronized(marks) { shown = null }
        track?.release()
        track = null
        frames.reset()
        written = 0
        chipStopped = false
        if (clock != null) AudioChip.release()
        clock = null
    }

    /** The track counts from zero after [action], and no other thread may read it in between. */
    private fun restart(action: () -> Unit) = synchronized(frames) {
        action()
        frames.reset()
    }

    private fun startClock() {
        clock = ChipClock(trackRate, SystemClock.elapsedRealtime())
    }

    private fun stopChip(track: AudioTrack) {
        if (!chipStopped) track.stop()
        chipStopped = true
    }

    /** Makes the chip ready to take data and play again. */
    private fun emptyChip(track: AudioTrack) {
        track.pause()
        // The first only pauses the stop, and a track that is still stopping takes nothing.
        if (chipStopped) track.pause()
        track.flush()
        track.setStartThresholdInFrames(1)
        chipStopped = false
    }

    private fun reset() {
        flush()
        current?.release()
        current = null
        heard = null
        setNext(null)
        releaseTrack()
        handler.removeCallbacks(work)
    }

    private fun head(track: AudioTrack): Long = try {
        clock?.played(track.playbackHeadPosition.toLong() and 0xffffffffL, SystemClock.elapsedRealtime(),
            track.playState == AudioTrack.PLAYSTATE_PAUSED) ?: synchronized(frames) { frames.played(track.playbackHeadPosition) }
    } catch (error: IllegalStateException) {
        0
    }

    /**
     * The mixer may leave the last part of a buffer unread unless the track stops, so a small rest
     * which has stopped moving counts as played.
     */
    private fun playedOut(output: AudioTrack): Boolean {
        val head = head(output)
        val now = SystemClock.elapsedRealtime()
        if (head != lastHead || !playing || output.playState != AudioTrack.PLAYSTATE_PLAYING) {
            lastHead = head
            headMoved = now
        }
        val rest = written - head
        return rest <= trackRate / 50 || rest < trackRate / 4 && now - headMoved >= STALL_MS
    }

    private fun work() {
        handler.removeCallbacks(work)
        val stream = current ?: return
        val delay = try {
            step(stream)
        } catch (error: MediaCodec.CodecException) {
            // Another app may take the decoder; it is opened again at the same position.
            if ((error.isTransient || error.isRecoverable) && !stream.retried) {
                stream.retried = true
                stream.dropCodec()
                start(stream.spec, positionUs(stream.spec.serial) ?: 0)
                return
            }
            fail(stream, AudioFailure("unsupported", error.message ?: "Audio cannot be decoded", false))
            return
        } catch (error: OutputFailure) {
            fail(stream, AudioFailure("output", error.message ?: "Audio output failed", false))
            return
        } catch (error: Exception) {
            Log.w("InkAudio", "Playback failed", error)
            fail(stream, failure(error))
            return
        }
        if (delay != null && current != null) {
            handler.removeCallbacks(work)
            handler.postDelayed(work, delay)
        }
    }

    private fun failure(error: Exception): AudioFailure = when (error) {
        is java.io.IOException, is SecurityException -> AudioFailure("source", error.message ?: "Audio source failed", true)
        is UnsupportedOperationException, is MediaCodec.CodecException, is IllegalArgumentException ->
            AudioFailure("unsupported", error.message ?: "Audio cannot be decoded", false)
        else -> AudioFailure("unexpected", error.message ?: "Audio playback failed", false)
    }

    private fun fail(stream: Stream, failure: AudioFailure) {
        val serial = stream.spec.serial
        reset()
        emit { events.onFailed(serial, failure) }
    }

    private class OutputFailure(message: String) : Exception(message)

    /** Moves audio one step along, and returns how long to wait, or null to wait for a command. */
    private fun step(entered: Stream): Long? {
        var stream = entered
        var progressed = false
        if (!pending.hasRemaining()) progressed = stream.decode()
        if (!pending.hasRemaining() && stream.outputDone && !stream.finished) {
            stream.finish()
            progressed = true
        }
        // Nothing follows once the end has been told.
        if (!pending.hasRemaining() && stream.finished && !ended) next?.let { spec ->
            val following = nextLoader ?: loader(spec, 0, BUFFER_US)
            following.resize(BUFFER_US)
            nextLoader = null
            next = null
            stream.release()
            stream = Stream(spec, following, 0, stream.runsOn)
            current = stream
            val boundary = Mark(written, 0, spec.serial)
            boundaries.add(boundary)
            synchronized(marks) { marks.add(boundary) }
            progressed = true
        }
        if (!ended) next?.let { spec ->
            if (nextLoader == null && (stream.loader.ended || preloadNextUs > 0 && stream.loader.full)) {
                nextLoader = loader(spec, 0, if (stream.loader.ended) BUFFER_US else preloadNextUs)
            }
        }
        draining = false
        if (pending.hasRemaining()) progressed = write(stream) || progressed

        var output = track
        var head = output?.let(::head) ?: 0
        advance(stream, head)
        synchronized(marks) {
            // Keep the last mark at or before the head, to measure from.
            while (marks.size > 1 && marks[1].frame <= head) {
                val gone = marks.removeAt(0)
                if (gone.serial != marks[0].serial) retired = gone
            }
            bufferedSerial = stream.spec.serial
            bufferedUs = if (stream.loader.ended) stream.loader.durationUs else maxOf(stream.loader.lastUs, stream.startUs)
        }

        val loader = stream.loader
        val queued = if (trackRate > 0) (written - head).coerceAtLeast(0) * 1_000_000 / trackRate else 0
        val played = output?.let(::playedOut) ?: true
        if (clock != null && playing && ready && (!played || chipStopped) && SystemClock.elapsedRealtime() - headMoved >= CHIP_STALL_MS) {
            Log.w("InkAudio", "The audio chip stopped after $head of $written frames, so the app decodes from now on")
            AudioChip.failed = true
            val position = heard?.let { positionUs(it.serial) }
            releaseTrack()
            startOver(position)
            return null
        }
        val serial = stream.spec.serial
        loader.failure?.let { error ->
            // What was loaded plays first.
            if (loader.empty && !pending.hasRemaining() && (played || !playing || !ready)) throw error
        }
        val waiting = !ready
        if (waiting) {
            val threshold = if (rebuffering) { if (loader.network) REBUFFER_US else 0 }
                else if (loader.network) startupBufferUs else 0
            val buffered = queued + (loader.lastUs - stream.decodedUs).coerceAtLeast(0)
            if ((written > 0 || stream.finished) &&
                (stream.finished || loader.ended || loader.full || pending.hasRemaining() || buffered >= threshold)) {
                ready = true
            }
        } else if (playing && !stream.finished && !pending.hasRemaining() && played && loader.empty && !loader.ended && !progressed) {
            ready = false
            rebuffering = true
            output?.pause()
            emit { events.onReady(serial, false) }
        }
        val drained = stream.finished && !pending.hasRemaining() && next == null
        if (output != null && !ended) {
            if (ready && playing) {
                // What is shorter than the threshold would otherwise never start.
                if (drained) output.setStartThresholdInFrames(1)
                if (output.playState != AudioTrack.PLAYSTATE_PLAYING && !(clock != null && drained && played)) output.play()
                if (clock != null && drained && !played && written - head <= trackRate) stopChip(output)
            } else if (output.playState == AudioTrack.PLAYSTATE_PLAYING) {
                output.pause()
            }
            head = head(output)
        }
        // Once the track plays, as the player then stops keeping the phone awake.
        if (waiting && ready) emit { events.onReady(serial, true) }
        if (drained && !ended && (written == 0L || playing && played)) {
            ended = true
            // A stopped track reads as at its start, so the position is kept without it.
            synchronized(marks) {
                if (marks.isNotEmpty()) retired = marks[marks.lastIndex]
                marks.clear()
                shown = null
            }
            // This also plays what the mixer had left, and the app no longer counts as playing.
            if (clock == null) output?.let { restart(it::stop) } else if (!chipStopped) output?.let(::emptyChip)
            emit { events.onEnded(serial) }
        }
        output = track
        return when {
            progressed -> 0
            ended -> null
            !playing && ready && (pending.hasRemaining() || stream.finished) -> null
            // The chip asks for more by itself.
            clock != null && playing && ready -> {
                val event = if ((drained || draining) && !chipStopped) written - trackRate
                    else boundaries.firstOrNull()?.frame?.minus(trackRate / 50) ?: written
                val still = SystemClock.elapsedRealtime() - headMoved
                minOf((event - head) * 1000 / trackRate, CHIP_CHECK_MS, CHIP_STALL_MS - still).coerceAtLeast(10)
            }
            playing && ready && output != null && pending.hasRemaining() && !draining -> (100 / speed.coerceAtLeast(1f)).toLong()
            draining -> 10
            !loader.ended && loader.empty -> 50
            else -> 10
        }
    }

    /** Tells of the items that have begun to be heard at [head]. */
    private fun advance(stream: Stream, head: Long) {
        while (boundaries.firstOrNull()?.let { head >= it.frame - trackRate / 50 } == true) {
            val serial = boundaries.removeAt(0).serial
            if (serial == stream.spec.serial) heard = stream.spec
            emit { events.onAdvanced(serial) }
            // It was opened while the item before was still the one heard.
            if (serial == stream.spec.serial) stream.announce()
        }
    }

    private fun applySpeed(track: AudioTrack) {
        track.playbackParams = PlaybackParams().allowDefaults().setSpeed(speed).setPitch(1f)
    }

    private fun write(stream: Stream): Boolean {
        var output = track
        if (output == null || trackRate != stream.rate || trackChannels != stream.channels || trackUsage != stream.spec.usage ||
            (clock != null) != stream.onChip) {
            // The track before plays out first.
            if (output != null && !ended && !playedOut(output)) {
                draining = true
                if (playing) {
                    output.setStartThresholdInFrames(1)
                    // Playing again would undo the stop.
                    if (output.playState != AudioTrack.PLAYSTATE_PLAYING) output.play()
                    if (clock != null && written - head(output) <= trackRate) stopChip(output)
                }
                return false
            }
            val position = written
            // While its track is there, so that the item before does not seem to go back.
            advance(stream, position)
            releaseTrack()
            output = if (stream.onChip) openChip(stream) else createTrack(stream)
            if (output == null) {
                // Something else has the chip, so the app decodes this one.
                startOver()
                return false
            }
            // Marks and boundaries count the frames of the new track.
            synchronized(marks) {
                val moved = marks.filter { it.serial == stream.spec.serial }.map { Mark(it.frame - position, it.mediaUs, it.serial) }
                marks.clear()
                marks.addAll(moved)
                shown = output
            }
            for (index in boundaries.indices) boundaries[index] = Mark(boundaries[index].frame - position, 0, boundaries[index].serial)
        }
        // More came after all, which the chip takes only once it has ended.
        if (chipStopped) return false
        val frame = trackChannels * 2
        val from = pending.position()
        val size = pending.limit()
        // Notices a chip that ran out of data before there is more to count.
        if (clock != null) head(output)
        val count = output.write(pending, pending.remaining(), AudioTrack.WRITE_NON_BLOCKING)
        if (count == AudioTrack.ERROR_DEAD_OBJECT) {
            if (clock != null) {
                lostChip()
                return false
            }
            releaseTrack()
            start(stream.spec, positionUs(stream.spec.serial) ?: stream.startUs)
            return false
        }
        if (count < 0) throw OutputFailure("Audio output failed: $count")
        written += if (stream.onChip) pendingFrames * (from + count) / size - pendingFrames * from / size else (count / frame).toLong()
        clock?.wrote(written)
        if (count > 0) tap?.invoke(pending.duplicate().apply { limit(from + count).position(from) })
        if (count > 0 && !pending.hasRemaining()) {
            synchronized(marks) { marks.add(Mark(written, pendingEndUs, stream.spec.serial)) }
        }
        return count > 0
    }

    private fun openChip(stream: Stream): AudioTrack? {
        val output = AudioChip.open(stream.rate, stream.channels, stream.spec.usage) ?: return null
        output.registerStreamEventCallback(handler::post, object : AudioTrack.StreamEventCallback() {
            override fun onDataRequest(from: AudioTrack, size: Int) = wake()
            override fun onPresentationEnded(from: AudioTrack) {
                if (from !== track || !chipStopped) return
                emptyChip(from)
                clock?.ended(SystemClock.elapsedRealtime())
                wake()
            }
            override fun onTearDown(from: AudioTrack) {
                if (from === track) lostChip()
            }
        })
        output.setStartThresholdInFrames(1)
        output.setVolume(volume)
        track = output
        trackRate = stream.rate
        trackChannels = stream.channels
        trackUsage = stream.spec.usage
        startClock()
        return output
    }

    /** The system took the chip away, for example because the sound goes elsewhere now. */
    private fun lostChip() {
        val position = heard?.let { positionUs(it.serial) }
        releaseTrack()
        startOver(position)
    }

    private fun createTrack(stream: Stream): AudioTrack {
        val mask = when (stream.channels) {
            1 -> AudioFormat.CHANNEL_OUT_MONO
            2 -> AudioFormat.CHANNEL_OUT_STEREO
            6 -> AudioFormat.CHANNEL_OUT_5POINT1
            8 -> AudioFormat.CHANNEL_OUT_7POINT1_SURROUND
            else -> throw OutputFailure("Unsupported channel count: ${stream.channels}")
        }
        val format = AudioFormat.Builder().setSampleRate(stream.rate).setChannelMask(mask)
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT).build()
        val output = try {
            val minimum = AudioTrack.getMinBufferSize(stream.rate, mask, AudioFormat.ENCODING_PCM_16BIT)
            AudioTrack.Builder()
                .setAudioAttributes(stream.spec.usage.attributes())
                .setAudioFormat(format)
                .setTransferMode(AudioTrack.MODE_STREAM)
                // A second holds four times the speed and lets the CPU sleep.
                .setBufferSizeInBytes(maxOf(minimum * 4, stream.rate * stream.channels * 2))
                .build()
        } catch (error: Exception) {
            throw OutputFailure(error.message ?: "Audio output is unavailable")
        }
        output.setStartThresholdInFrames(stream.rate / 10)
        output.setVolume(volume)
        track = output
        trackRate = stream.rate
        trackChannels = stream.channels
        trackUsage = stream.spec.usage
        if (speed != 1f) applySpeed(output)
        return output
    }

    companion object {
        /** Device contracts read the PCM which the track takes. */
        @Volatile var tap: ((ByteBuffer) -> Unit)? = null
    }

    /**
     * One item's decoder and effects, from a position. With [joined] it goes on from the item before without a
     * pause, which only decoded sound can do.
     */
    private inner class Stream(val spec: AudioSpec, val loader: AudioLoader, var startUs: Long, private var joined: Boolean = false) {
        private var codec: MediaCodec? = null
        private var raw = false
        private var configured = false
        /** Its samples go to the audio chip as they are. */
        var onChip = false
            private set
        val runsOn get() = !onChip && loader.runsOn
        private var inputDone = false
        var outputDone = false
            private set
        var finished = false
            private set
        var retried = false
        var rate = 0
            private set
        var channels = 0
            private set
        private var encoding = AudioFormat.ENCODING_PCM_16BIT
        private var delayUs = 0L
        private var paddingBytes = 0
        private var padding = 0
        /** The media time of the next decoded frame. */
        var anchorUs = startUs
            private set
        private var anchored = false
        val decodedUs get() = if (anchored) anchorUs + delayUs else startUs
        private var tail = ByteArray(0)
        private var tailSize = 0
        private var quiet: QuietAudioProcessor? = null
        private var voice: VoiceAudioProcessor? = null
        private val info = MediaCodec.BufferInfo()
        private var sample: AudioSample? = null

        fun restart(positionUs: Long) {
            startUs = positionUs
            anchorUs = positionUs
            anchored = false
            inputDone = false
            outputDone = false
            finished = false
            sample = null
            tailSize = 0
            quiet = null
            voice = null
            joined = false
            if (configured && onChip != suitsChip()) dropCodec() else codec?.flush()
        }

        private fun suitsChip(): Boolean {
            val format = loader.format ?: return false
            return soundUnchanged && !joined && !loader.runsOn &&
                // A track on the chip is replaced only some time after it has gone.
                (if (clock != null) trackRate == rate && trackChannels == channels && trackUsage == spec.usage else AudioChip.free) &&
                AudioChip.plays(format, spec.usage)
        }

        fun dropCodec() {
            runCatching { codec?.release() }
            codec = null
            configured = false
        }

        fun release() {
            dropCodec()
            loader.close()
        }

        private fun configure(found: MediaFormat) {
            val mime = found.getString(MediaFormat.KEY_MIME).orEmpty()
            val inputRate = found.getInteger(MediaFormat.KEY_SAMPLE_RATE)
            val delay = if (found.containsKey(MediaFormat.KEY_ENCODER_DELAY)) found.getInteger(MediaFormat.KEY_ENCODER_DELAY) else 0
            padding = if (found.containsKey(MediaFormat.KEY_ENCODER_PADDING)) found.getInteger(MediaFormat.KEY_ENCODER_PADDING) else 0
            // That much is held in memory, and no encoder adds as much as a second.
            if (padding !in 0..inputRate) padding = 0
            delayUs = if (loader.delayInTimes) 0 else delay * 1_000_000L / inputRate
            rate = inputRate
            channels = found.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
            if (found.containsKey(MediaFormat.KEY_PCM_ENCODING)) encoding = found.getInteger(MediaFormat.KEY_PCM_ENCODING)
            // The gap is trimmed here, so that seeking does not trim it again.
            // The loader's own format stays whole for a decoder which has to be opened again.
            val format = MediaFormat(found)
            format.removeKey(MediaFormat.KEY_ENCODER_DELAY)
            format.removeKey(MediaFormat.KEY_ENCODER_PADDING)
            raw = mime == MediaFormat.MIMETYPE_AUDIO_RAW
            onChip = suitsChip()
            if (!raw && !onChip) {
                encoding = AudioFormat.ENCODING_PCM_16BIT
                val name = MediaCodecList(MediaCodecList.REGULAR_CODECS).findDecoderForFormat(
                    MediaFormat.createAudioFormat(mime, inputRate, channels))
                    ?: throw UnsupportedOperationException("No decoder for $mime")
                codec = MediaCodec.createByCodecName(name).also {
                    it.configure(format, null, null, 0)
                    it.start()
                }
            }
            paddingBytes = padding * channels * 2
            configured = true
            announce()
        }

        fun announce() {
            if (!configured) return
            val duration = loader.durationUs / 1000
            val serial = spec.serial
            emit { events.onPrepared(serial, duration, loader::tags) }
        }

        private fun poll(): AudioSample? = loader.poll()?.also { next ->
            next.title?.let { emit { events.onTitle(spec.serial, it) } }
        }

        /** Decodes until there is something to write, and returns whether anything moved. */
        fun decode(): Boolean {
            if (outputDone) return false
            if (!configured) configure(loader.format ?: return false)
            if (onChip) return gather()
            var moved = false
            if (raw) {
                val next = poll()
                if (next != null) accept(ByteBuffer.wrap(next.data).order(ByteOrder.nativeOrder()), next.timeUs)
                else if (loader.ended) outputDone = true
                return next != null || outputDone
            }
            val decoder = codec ?: return false
            while (!inputDone) {
                val waiting = sample ?: poll()
                sample = waiting
                if (waiting == null && !(loader.ended && loader.empty)) break
                val index = decoder.dequeueInputBuffer(0)
                if (index < 0) break
                if (waiting == null) {
                    decoder.queueInputBuffer(index, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                    inputDone = true
                } else {
                    requireNotNull(decoder.getInputBuffer(index)).put(waiting.data)
                    decoder.queueInputBuffer(index, 0, waiting.data.size, waiting.timeUs, 0)
                    sample = null
                }
                moved = true
            }
            while (!pending.hasRemaining() && !outputDone) {
                val index = decoder.dequeueOutputBuffer(info, 0)
                if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    val output = decoder.outputFormat
                    rate = output.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                    channels = output.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                    encoding = if (output.containsKey(MediaFormat.KEY_PCM_ENCODING)) output.getInteger(MediaFormat.KEY_PCM_ENCODING)
                        else AudioFormat.ENCODING_PCM_16BIT
                    paddingBytes = padding * channels * 2
                    moved = true
                    continue
                }
                if (index < 0) break
                if (info.size > 0) {
                    retried = false
                    val buffer = requireNotNull(decoder.getOutputBuffer(index))
                    buffer.position(info.offset).limit(info.offset + info.size)
                    accept(buffer.order(ByteOrder.nativeOrder()), info.presentationTimeUs)
                }
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) outputDone = true
                decoder.releaseOutputBuffer(index, false)
                moved = true
            }
            return moved
        }

        /** Takes the chip's next samples as they are, enough for the processor to idle in between. */
        private fun gather(): Boolean {
            if (!loader.ended && !loader.full && loader.size < CHIP_BYTES / 4 && clock != null && track?.let { written - head(it) > 4 * rate } == true) return false
            begin()
            pendingFrames = 0
            var moved = false
            val frames = if (rate < 32_000) 576 else 1152
            while (pending.position() < CHIP_BYTES) {
                val next = poll() ?: break
                moved = true
                val endUs = next.timeUs - delayUs + frames * 1_000_000L / rate
                if (endUs <= startUs) continue
                append(ByteBuffer.wrap(next.data))
                pendingFrames += frames
                anchored = true
                anchorUs = endUs
                pendingEndUs = endUs
            }
            pending.flip()
            if (!moved && loader.ended && loader.empty) outputDone = true
            return moved || outputDone
        }

        /** Takes decoded audio at [timeUs], in the extractor's time. */
        private fun accept(decoded: ByteBuffer, timeUs: Long) {
            val pcm = shorts(decoded)
            val frame = channels * 2
            if (!anchored) {
                anchorUs = timeUs - delayUs
                anchored = true
            }
            // Drops the encoder's delay, and what comes before a seek's position.
            if (anchorUs < startUs) {
                val drop = minOf((startUs - anchorUs) * rate / 1_000_000.0, (pcm.remaining() / frame).toDouble()).roundToInt()
                pcm.position(pcm.position() + drop * frame)
                anchorUs += drop * 1_000_000L / rate
                if (!pcm.hasRemaining()) return
                anchorUs = maxOf(anchorUs, startUs)
            }
            val frames = pcm.remaining() / frame
            anchorUs += frames * 1_000_000L / rate
            if (paddingBytes == 0) return process(pcm)
            // The encoder's padding is at the end, so that much is always held back.
            val total = tailSize + pcm.remaining()
            val release = total - paddingBytes
            if (tail.size < total) tail = tail.copyOf(total)
            pcm.get(tail, tailSize, pcm.remaining())
            tailSize = total
            if (release > 0) {
                process(ByteBuffer.wrap(tail, 0, release).slice().order(ByteOrder.nativeOrder()))
                tail.copyInto(tail, 0, release, total)
                tailSize = paddingBytes
            }
        }

        private fun shorts(decoded: ByteBuffer): ByteBuffer {
            val size = when (encoding) {
                AudioFormat.ENCODING_PCM_16BIT -> return decoded
                AudioFormat.ENCODING_PCM_8BIT -> 1
                AudioFormat.ENCODING_PCM_24BIT_PACKED -> 3
                AudioFormat.ENCODING_PCM_32BIT, AudioFormat.ENCODING_PCM_FLOAT -> 4
                else -> throw UnsupportedOperationException("Unsupported sample encoding: $encoding")
            }
            val count = decoded.remaining() / size
            val output = ByteBuffer.allocate(count * 2).order(ByteOrder.nativeOrder())
            val start = decoded.position()
            repeat(count) {
                val at = start + it * size
                val value = when {
                    encoding == AudioFormat.ENCODING_PCM_FLOAT -> (decoded.getFloat(at) * 32768).roundToInt().coerceIn(-32768, 32767)
                    encoding == AudioFormat.ENCODING_PCM_8BIT -> ((decoded.get(at).toInt() and 255) - 128) shl 8
                    // The two highest bytes, in little-endian order.
                    else -> decoded.getShort(at + size - 2).toInt()
                }
                output.putShort(value.toShort())
            }
            output.flip()
            return output
        }

        private fun process(input: ByteBuffer) {
            begin()
            if (skipSilence) {
                val processor = quiet ?: QuietAudioProcessor(rate, channels, ::saved).also { quiet = it }
                while (input.hasRemaining()) level(processor.process(input))
            } else {
                quiet?.let { level(it.finish()) }
                quiet = null
                level(input)
            }
            end(anchorUs)
        }

        fun finish() {
            finished = true
            if (onChip) return
            begin()
            tailSize = 0
            quiet?.let { level(it.finish()) }
            voice?.let { append(it.finish()) }
            quiet = null
            voice = null
            end(anchorUs)
        }

        private fun saved(frames: Long, sampleRate: Int) {
            effects.addSavedTime((frames * 1_000_000.0 / sampleRate / speed).roundToLong())
        }

        private fun level(input: ByteBuffer) {
            if (!input.hasRemaining()) return
            if (channels > 2) return append(input)
            val processor = voice ?: VoiceAudioProcessor(rate, channels) { effects.voiceBoost }.also { voice = it }
            append(processor.process(input))
        }

        private fun begin() {
            pending.clear()
        }

        private fun append(output: ByteBuffer) {
            if (pending.remaining() < output.remaining()) {
                val grown = ByteBuffer.allocateDirect((pending.position() + output.remaining()) * 2).order(ByteOrder.nativeOrder())
                pending.flip()
                grown.put(pending)
                pending = grown
            }
            pending.put(output)
        }

        private fun end(inputEndUs: Long) {
            pending.flip()
            val held = (quiet?.held ?: 0) + (voice?.held ?: 0)
            pendingEndUs = maxOf(startUs, inputEndUs - if (rate > 0) held * 1_000_000L / rate else 0)
        }
    }
}
