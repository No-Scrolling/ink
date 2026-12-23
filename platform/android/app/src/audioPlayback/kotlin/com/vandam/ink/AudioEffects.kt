package com.vandam.ink

import android.content.Context
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicLong

/** A step over 16-bit PCM in native order. Each call returns its output, which is valid until the next call. */
internal abstract class PcmProcessor {
    private var buffer = ByteBuffer.allocateDirect(0)
    protected var output: ByteBuffer = buffer

    protected fun replaceOutput(size: Int): ByteBuffer {
        if (buffer.capacity() < size) buffer = ByteBuffer.allocateDirect(size).order(ByteOrder.nativeOrder())
        buffer.clear()
        output = buffer
        return buffer
    }

    /** Consumes some or all of [input]. */
    abstract fun process(input: ByteBuffer): ByteBuffer

    /** Returns what is still held, at the end of a stream. */
    abstract fun finish(): ByteBuffer

    /** Frames taken in and not yet returned. */
    abstract val held: Int
}

internal class AudioEffects private constructor(context: Context, private val name: String) {
    private val preferences = context.getSharedPreferences("ink-audio-queues", Context.MODE_PRIVATE)
    @Volatile var voiceBoost = preferences.getBoolean("voiceBoost:$name", false)
        private set

    @Volatile var countSavings = false
    private val savedUs = AtomicLong(preferences.getLong("silenceSavedUs:$name", 0))
    private var persistedUs = savedUs.get()
    val silenceSavedMs: Long get() = savedUs.get() / 1000

    fun addSavedTime(microseconds: Long) {
        if (countSavings) savedUs.addAndGet(microseconds)
    }

    fun save() {
        val total = savedUs.get()
        if (total == persistedUs) return
        preferences.edit().putLong("silenceSavedUs:$name", total).apply()
        persistedUs = total
    }

    fun setVoiceBoost(enabled: Boolean) {
        if (voiceBoost == enabled) return
        voiceBoost = enabled
        preferences.edit().putBoolean("voiceBoost:$name", enabled).apply()
    }

    companion object {
        private val sessions = mutableMapOf<String, AudioEffects>()
        fun get(context: Context, name: String): AudioEffects =
            sessions.getOrPut(name) { AudioEffects(context.applicationContext, name) }
    }
}
