package com.vandam.ink

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.util.AtomicFile
import android.util.Base64
import android.graphics.BitmapFactory
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.concurrent.CompletableFuture
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

internal fun allowedImageUrl(url: String): Boolean =
    url.startsWith("https://") || url.startsWith("http://") &&
        (BuildConfig.INK_CLEARTEXT_NETWORK_ENABLED || BuildConfig.DEBUG &&
            Uri.parse(url).host in setOf("localhost", "127.0.0.1", "::1", "10.0.2.2"))

/** Pinned remote images, keyed by exact URL and reference-counted across app-chosen groups. */
internal class InkOfflineImages(context: Context, private val directory: File) {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val index = AtomicFile(File(directory, INDEX))
    private val operations = Executors.newSingleThreadExecutor { Thread(it, "ink-offline-images").apply { isDaemon = true } }
    private val fetcher = Executors.newSingleThreadScheduledExecutor { Thread(it, "ink-offline-fetch").apply { isDaemon = true } }
    private var groups: MutableMap<String, Set<String>>? = null
    private val counts = HashMap<String, Int>()
    private val missing = LinkedHashSet<String>()
    private val failed = LinkedHashSet<String>()
    private var fetching = false
    private var downloading: String? = null
    private val expected = HashMap<String, CompletableFuture<Unit>>()
    private var watching = false
    private var retry: ScheduledFuture<*>? = null
    private var retryDelay = RETRY_MS

    fun file(url: String): File? = target(url).takeIf(File::isFile)

    // A separate transport can offer small previews. Never block the network workers
    // while waiting for bytes, and fall back to the normal URL if the offer expires.
    @Synchronized fun pending(url: String) = expected[url]

    @Synchronized private fun expect(url: String) {
        require(allowedImageUrl(url))
        if (url in expected || expected.size >= 8 || url == downloading || target(url).isFile) return
        val ready = CompletableFuture<Unit>()
        expected[url] = ready
        android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
            operations.execute { synchronized(this) { if (expected[url] === ready) finish(url) } }
        }, 1500)
    }

    private fun finish(url: String) {
        expected.remove(url)?.complete(Unit)
        if (url in counts && !target(url).isFile && url != downloading) {
            missing.add(url)
            fetch()
        }
    }

    @Synchronized private fun supply(group: String, url: String, encoded: String) {
        if (url !in expected) return
        try {
            if (encoded.isEmpty()) return
            require(encoded.length <= 43692)
            val bytes = Base64.decode(encoded, Base64.NO_WRAP)
            require(bytes.size <= 32768)
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            require(bounds.outWidth in 1..1024 && bounds.outHeight in 1..1024)
            val previous = load()[group].orEmpty()
            directory.mkdirs()
            val temporary = File.createTempFile("preview", ".part", directory)
            try {
                temporary.writeBytes(bytes)
                check(temporary.renameTo(target(url)))
                missing.remove(url)
                failed.remove(url)
                replace(group, (listOf(url) + previous).distinct().take(24).toSet())
            } finally { temporary.delete() }
        } finally { finish(url) }
    }

    fun resume() = operations.execute { synchronized(this) { if (index.baseFile.exists()) load(); fetch() } }

    fun execute(operation: String, payload: String, complete: NativeResultHandler) = operations.execute {
        complete(try {
            val input = JSONObject(payload)
            when (operation) {
                "images-expect" -> {
                    val urls = input.getJSONArray("urls")
                    for (i in 0 until urls.length()) expect(urls.getString(i))
                }
                "images-supply" -> supply(input.getString("group"), input.getString("url"), input.optString("base64"))
                "images-keep" -> {
                    val urls = input.getJSONArray("urls").let { urls -> (0 until urls.length()).mapTo(LinkedHashSet(), urls::getString) }
                    require(urls.all(::allowedImageUrl)) { "Offline images require HTTPS URLs" }
                    replace(input.getString("group"), urls)
                }
                "images-release" -> replace(input.getString("group"), emptySet())
                "images-clear" -> clear()
                else -> throw IllegalArgumentException("Unknown offline image operation: $operation")
            }
            NativeResult.Success("null")
        } catch (error: Exception) {
            val invalid = error is IllegalArgumentException || error is JSONException
            NativeResult.Failure(if (invalid) NativeErrorKind.PROTOCOL else NativeErrorKind.UNAVAILABLE,
                error.message ?: "Offline images could not be saved", !invalid)
        })
    }

    @Synchronized private fun replace(group: String, urls: Set<String>) {
        val previous = load()[group].orEmpty()
        val next = LinkedHashMap(load()).apply { if (urls.isEmpty()) remove(group) else put(group, urls) }
        save(next)
        groups = next
        urls.forEach(::pin)
        previous.forEach(::unpin)
        fetch()
    }

    @Synchronized private fun clear() {
        groups = LinkedHashMap()
        counts.clear(); missing.clear(); failed.clear()
        expected.values.forEach { it.complete(Unit) }
        expected.clear()
        index.delete()
        directory.listFiles()?.forEach(File::delete)
    }

    private fun pin(url: String) {
        if (counts.merge(url, 1) { count, _ -> count + 1 } == 1 && url != downloading && url !in expected && !target(url).isFile) missing.add(url)
    }

    private fun unpin(url: String) {
        val count = counts.getValue(url) - 1
        if (count > 0) { counts[url] = count; return }
        counts.remove(url); missing.remove(url); failed.remove(url)
        target(url).delete()
    }

    private fun load(): MutableMap<String, Set<String>> = groups ?: LinkedHashMap<String, Set<String>>().also { loaded ->
        groups = loaded
        val saved = try { JSONObject(index.readFully().decodeToString()).getJSONObject("groups") } catch (_: Exception) { null }
        saved?.keys()?.forEach { group -> loaded[group] = saved.getJSONArray(group).let { urls -> (0 until urls.length()).mapTo(LinkedHashSet(), urls::getString) } }
        loaded.values.forEach { it.forEach(::pin) }
        val names = counts.keys.mapTo(HashSet(), ::name)
        directory.listFiles()?.forEach { if (!it.name.startsWith(INDEX) && it.name !in names) it.delete() }
    }

    private fun save(groups: Map<String, Set<String>>) {
        if (groups.isEmpty()) { index.delete(); return }
        directory.mkdirs()
        val stream = index.startWrite()
        try {
            val saved = JSONObject()
            for ((group, urls) in groups) saved.put(group, JSONArray(urls))
            stream.write(JSONObject().put("version", 1).put("groups", saved).toString().toByteArray())
            index.finishWrite(stream)
        } catch (error: Exception) {
            index.failWrite(stream)
            throw error
        }
    }

    @Synchronized private fun fetch() {
        if (fetching || missing.isEmpty()) return
        fetching = true
        fetcher.execute(::drain)
    }

    private fun drain() {
        while (true) {
            val url = synchronized(this) {
                if (connectivity?.activeNetwork == null) { failed.addAll(missing); missing.clear() }
                missing.firstOrNull()?.also { missing.remove(it); downloading = it } ?: run { fetching = false; scheduleRetry(); return }
            }
            val partial = File(directory, "${name(url)}.part")
            val result = download(url, partial)
            synchronized(this) {
                if (url in counts) when (result) {
                    true -> if (partial.renameTo(target(url))) retryDelay = RETRY_MS else failed.add(url)
                    false -> failed.add(url)
                    null -> Unit
                }
                partial.delete()
                downloading = null
            }
        }
    }

    // True when saved, false to retry later and null when the response can never be kept.
    private fun download(url: String, partial: File): Boolean? {
        val connection = try { URL(url).openConnection() as HttpURLConnection } catch (_: Exception) { return null }
        return try {
            connection.connectTimeout = TIMEOUT_MS
            connection.readTimeout = TIMEOUT_MS
            connection.setRequestProperty("Accept", "image/*")
            val status = connection.responseCode
            when {
                status !in 200..299 -> if (status >= 500 || status == 408 || status == 429) false else null
                connection.contentType?.startsWith("text/") == true -> null
                else -> {
                    directory.mkdirs()
                    var size = 0L
                    connection.inputStream.use { input ->
                        partial.outputStream().use { output ->
                            val buffer = ByteArray(32 * 1024)
                            while (true) {
                                val count = input.read(buffer)
                                if (count < 0) break
                                size += count
                                if (size > IMAGE_LIMIT) return null
                                output.write(buffer, 0, count)
                            }
                        }
                    }
                    true
                }
            }
        } catch (_: IOException) {
            false
        } finally {
            connection.disconnect()
        }
    }

    private fun scheduleRetry() {
        if (failed.isEmpty() || retry != null) return
        if (!watching) {
            watching = runCatching {
                connectivity?.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(network: Network) = reconnect()
                })
            }.isSuccess
        }
        retry = fetcher.schedule(::retryFailed, retryDelay, TimeUnit.MILLISECONDS)
        retryDelay = (retryDelay * 2).coerceAtMost(MAX_RETRY_MS)
    }

    @Synchronized private fun reconnect() {
        if (failed.isEmpty()) return
        retry?.cancel(false)
        retryDelay = RETRY_MS
        retryFailed()
    }

    @Synchronized private fun retryFailed() {
        retry = null
        missing.addAll(failed)
        failed.clear()
        fetch()
    }

    private fun target(url: String) = File(directory, name(url))

    private fun name(url: String) =
        MessageDigest.getInstance("SHA-256").digest(url.toByteArray()).joinToString("") { "%02x".format(it) }

    companion object {
        private const val INDEX = "pins.json"
        private const val TIMEOUT_MS = 20_000
        private const val RETRY_MS = 30_000L
        private const val MAX_RETRY_MS = 30 * 60_000L
        private const val IMAGE_LIMIT = 16 * 1024 * 1024
        @Volatile private var shared: InkOfflineImages? = null

        fun get(context: Context): InkOfflineImages = shared ?: synchronized(this) {
            shared ?: InkOfflineImages(context.applicationContext, File(context.applicationContext.filesDir, "ink-offline-images")).also { shared = it }
        }
    }
}
