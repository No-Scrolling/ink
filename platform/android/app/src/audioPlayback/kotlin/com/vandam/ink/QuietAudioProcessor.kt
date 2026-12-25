package com.vandam.ink

import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.roundToInt

/** Shortens quiet regions with channel-linked, crossfaded cuts. */
internal class QuietAudioProcessor(
    private val rate: Int,
    private val channels: Int,
    private val onSkipped: (Long, Int) -> Unit,
) : PcmProcessor() {
    var skippedFrames = 0L
        private set
    private var frames = 0
    // Preserve the same time windows at other decoder sample rates.
    private val scale = rate / 44100.0
    private val blockFrames = (4096 * scale).roundToInt()
    private val windowFrames = (148 * scale).roundToInt().coerceAtLeast(3)
    private val cutFrames = (102 * scale).roundToInt().coerceIn(1, windowFrames - 2)
    private val samples = ShortArray(blockFrames * channels)
    private val quiet = BooleanArray(blockFrames)

    override val held get() = frames

    override fun process(inputBuffer: ByteBuffer): ByteBuffer {
        val count = minOf(inputBuffer.remaining() / (channels * 2), blockFrames - frames)
        for (i in frames * channels until (frames + count) * channels) {
            samples[i] = inputBuffer.short
        }
        frames += count
        return if (frames == blockFrames) outputBlock() else replaceOutput(0).also { it.limit(0) }
    }

    override fun finish(): ByteBuffer = if (frames > 0) outputBlock() else replaceOutput(0).also { it.limit(0) }

    private fun outputBlock(): ByteBuffer {
        val previousSkipped = skippedFrames
        val output = replaceOutput(frames * channels * 2)
        for (frame in 0 until frames) {
            var peak = 0
            for (channel in 0 until channels) {
                peak = maxOf(peak, abs(samples[frame * channels + channel].toInt()))
            }
            // −48 dBFS; compare against the unrounded amplitude threshold.
            quiet[frame] = peak <= 130.45177
        }
        var read = 0
        var loudFrames = 0
        for (i in 0 until minOf(windowFrames, frames)) {
            if (!quiet[i]) loudFrames++
        }
        val fadeFrames = windowFrames - cutFrames
        while (read + windowFrames < frames) {
            if (loudFrames == 0) {
                for (i in 0 until fadeFrames) {
                    val mix = i.toFloat() / (fadeFrames - 1)
                    for (channel in 0 until channels) {
                        val start = samples[(read + i) * channels + channel].toInt()
                        val end = samples[(read + cutFrames + i) * channels + channel].toInt()
                        output.putShort((start + (end - start) * mix).roundToInt().toShort())
                    }
                }
                skippedFrames += cutFrames
                read += windowFrames
                loudFrames = 0
                for (i in read until minOf(read + windowFrames, frames)) {
                    if (!quiet[i]) loudFrames++
                }
            } else {
                for (channel in 0 until channels) output.putShort(samples[read * channels + channel])
                if (!quiet[read]) loudFrames--
                if (!quiet[read + windowFrames]) loudFrames++
                read++
            }
        }
        for (i in read * channels until frames * channels) output.putShort(samples[i])
        val removed = skippedFrames - previousSkipped
        if (removed > 0) onSkipped(removed, rate)
        frames = 0
        output.flip()
        return output
    }
}
