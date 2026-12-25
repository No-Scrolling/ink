package com.vandam.ink

import android.content.Context
import android.util.Log
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest

private const val CACHE_LIMIT = 256L * 1024 * 1024
private const val CHUNK = 256 * 1024

/**
 * Streamed audio kept in chunk files named `<key hash>.<chunk>.<resource length>`, so the names are
 * the whole index. The least recently used chunks go first.
 */
internal class AudioCache(private val directory: File, private val limit: Long = CACHE_LIMIT) {
    private val files = LinkedHashMap<String, Long>(64, .75f, true)
    private val totals = mutableMapOf<String, Long>()
    private var size = 0L

    init {
        if (!directory.isDirectory && !directory.mkdirs()) throw IOException("Cannot create the audio cache")
        directory.listFiles().orEmpty().sortedBy(File::lastModified).forEach { file ->
            val parts = file.name.split('.')
            val total = parts.getOrNull(2)?.toLongOrNull()
            if (parts.size != 3 || total == null) file.delete() else add(file.name, file.length())
        }
        trim()
    }

    private fun add(name: String, length: Long) {
        size += length - (files.put(name, length) ?: 0)
        totals[name.substringBefore('.')] = name.substringAfterLast('.').toLong()
    }

    private fun trim() {
        val oldest = files.entries.iterator()
        while (size > limit && oldest.hasNext()) {
            val entry = oldest.next()
            size -= entry.value
            File(directory, entry.key).delete()
            oldest.remove()
        }
    }

    @Synchronized
    private fun total(hash: String): Long? = totals[hash]?.takeIf { total ->
        files.keys.any { it.startsWith("$hash.") && it.endsWith(".$total") }
    }

    @Synchronized
    private fun find(hash: String, chunk: Long, total: Long): File? {
        val name = "$hash.$chunk.$total"
        if (files[name] == null) return null
        val file = File(directory, name)
        if (!file.isFile) return null
        file.setLastModified(System.currentTimeMillis())
        return file
    }

    @Synchronized
    private fun store(hash: String, chunk: Long, total: Long, bytes: ByteArray, count: Int) {
        val name = "$hash.$chunk.$total"
        runCatching {
            val partial = File(directory, "$name.part.tmp")
            partial.outputStream().use { it.write(bytes, 0, count) }
            if (!partial.renameTo(File(directory, name))) throw IOException("Cannot keep cached audio")
            add(name, count.toLong())
            trim()
        }.onFailure { Log.w("InkAudio", "Audio cache write failed", it) }
    }

    fun opener(key: String, upstream: AudioOpener) = AudioOpener { position, cancelled ->
        val hash = MessageDigest.getInstance("SHA-256").digest(key.toByteArray())
            .take(16).joinToString("") { "%02x".format(it) }
        var first: OpenedAudio? = null
        val total = total(hash) ?: upstream.open(position, cancelled).also { first = it }.total
        // A resource without an end is live, so nothing of it is kept.
        val opened = first
        if (total == null) return@AudioOpener requireNotNull(opened)
        val reader = CachedInput(hash, total, position, upstream, cancelled, first)
        OpenedAudio(reader, total) { reader.interrupt() }
    }

    private inner class CachedInput(
        private val hash: String,
        private val total: Long,
        private var position: Long,
        private val opener: AudioOpener,
        private val cancelled: java.util.function.BooleanSupplier,
        @Volatile private var upstream: OpenedAudio?,
    ) : InputStream() {
        private var upstreamAt = position
        private var file: java.io.RandomAccessFile? = null
        private var fileChunk = -1L
        private val pending = ByteArray(CHUNK)
        private var pendingChunk = -1L
        private var pendingCount = 0
        @Volatile private var interrupted = false

        override fun read(): Int = ByteArray(1).let { if (read(it, 0, 1) < 0) -1 else it[0].toInt() and 255 }

        override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
            if (position >= total) return -1
            val chunk = position / CHUNK
            val within = (position % CHUNK).toInt()
            val wanted = minOf(length.toLong(), CHUNK.toLong() - within, total - position).toInt()
            if (chunk != fileChunk) {
                file?.close()
                file = find(hash, chunk, total)?.let { java.io.RandomAccessFile(it, "r") }
                fileChunk = chunk
            }
            file?.let {
                it.seek(within.toLong())
                val count = it.read(buffer, offset, wanted)
                if (count > 0) {
                    position += count
                    return count
                }
            }
            var source = upstream
            if (source == null || upstreamAt != position) {
                source?.close()
                source = opener.open(position, cancelled)
                upstream = source
                upstreamAt = position
                if (interrupted) source.close()
            }
            val count = source.input.read(buffer, offset, wanted)
            if (count <= 0) return count
            if (within == 0) {
                pendingChunk = chunk
                pendingCount = 0
            }
            if (pendingChunk == chunk && pendingCount == within) {
                buffer.copyInto(pending, within, offset, offset + count)
                pendingCount += count
                if (pendingCount == CHUNK || position + count == total) store(hash, chunk, total, pending, pendingCount)
            }
            position += count
            upstreamAt = position
            return count
        }

        fun interrupt() {
            interrupted = true
            upstream?.close()
            runCatching { file?.close() }
        }
    }

    companion object {
        private var shared: AudioCache? = null
        private var failed = false

        /** The app's cache, or null to stream without one. */
        @Synchronized
        fun get(context: Context): AudioCache? {
            if (shared == null && !failed) {
                shared = runCatching { AudioCache(File(context.cacheDir, "ink-audio-chunks")) }
                    .onFailure { Log.w("InkAudio", "Stream cache unavailable; using network playback", it) }.getOrNull()
                failed = shared == null
                // What earlier versions of Ink cached.
                File(context.cacheDir, "ink-audio").deleteRecursively()
                context.deleteDatabase("exoplayer_internal.db")
            }
            return shared
        }
    }
}
