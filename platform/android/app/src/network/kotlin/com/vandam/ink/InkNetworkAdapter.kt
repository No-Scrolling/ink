package com.vandam.ink

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.net.http.HttpEngine
import android.net.http.HttpException
import android.net.http.UrlRequest
import android.net.http.UrlResponseInfo
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors

internal fun createNetworkAdapter(context: Context, cacheName: String? = "ink-http"): NetworkAdapter =
    InkNetworkAdapter(context.applicationContext, cacheName)

private class InkNetworkAdapter(private val context: Context, cacheName: String?) : NetworkAdapter {
    private val handler = Handler(Looper.getMainLooper())
    private val executor = Executors.newFixedThreadPool(2)
    private val requests = ConcurrentHashMap<Long, UrlRequest>()
    private val lookups = ConcurrentHashMap.newKeySet<Long>()
    private val httpEngine = lazy {
        HttpEngine.Builder(context)
            .apply {
                if (cacheName != null) {
                    val storage = File(context.cacheDir, cacheName).apply { mkdirs() }
                    setStoragePath(storage.absolutePath)
                    setEnableHttpCache(HttpEngine.Builder.HTTP_CACHE_DISK, CACHE_BYTES)
                }
            }
            .setEnableBrotli(true)
            .setEnableHttp2(true)
            .setEnableQuic(true)
            .build()
    }
    private val engine by httpEngine
    private val offline by lazy { InkOfflineImages.get(context) }

    override fun warm() {
        executor.execute { runCatching { engine } }
        offline.resume()
    }

    private val streamTransport = lazy { InkFetchStreams(context, engine, executor, handler) }
    private val streams by streamTransport
    private val socketTransport = lazy { InkWebSockets(handler) }
    private val sockets by socketTransport

    override fun execute(
        requestId: Long,
        operation: String,
        payload: String,
        complete: NativeResultHandler,
    ) {
        if (operation.startsWith("stream-")) {
            streams.execute(requestId, operation, payload, complete)
            return
        }
        if (operation.startsWith("socket-")) {
            sockets.execute(requestId, operation, payload, complete)
            return
        }
        if (operation.startsWith("images-")) {
            offline.execute(operation, payload, complete)
            return
        }
        if (operation != IMAGE_OPERATION) {
            complete(protocol("Unknown network operation: $operation"))
            return
        }
        val recipe = runCatching { JSONObject(payload) }.getOrElse {
            complete(protocol("Ink produced an invalid network request"))
            return
        }
        val url = recipe.optString(URL_KEY)
        if (!allowedImageUrl(url)) {
            complete(protocol("Network requests require HTTPS"))
            return
        }
        val generation = offline.generation
        lookups.add(requestId)
        executor.execute {
            if (!lookups.remove(requestId)) return@execute
            val saved = offline.file(url)
            if (saved != null) complete(NativeResult.File(saved.path, deleteAfterRead = false, thumbnailDir = offline.thumbnailDirectory(generation)))
            else startRequest(requestId, url, generation, complete)
        }
    }

    override fun executeBytes(requestId: Long, operation: String, payload: String, bytes: ByteArray, complete: NativeResultHandler) {
        when (operation) {
            "stream-upload-write" -> streams.execute(requestId, operation, payload, complete, bytes)
            "socket-send" -> sockets.execute(requestId, operation, payload, complete, bytes)
            else -> complete(protocol("Unknown binary network operation: $operation"))
        }
    }

    override fun cancel(requestId: Long) {
        if (streamTransport.isInitialized()) streams.cancel(requestId)
        if (socketTransport.isInitialized()) sockets.cancel(requestId)
        lookups.remove(requestId)
        requests.remove(requestId)?.cancel()
    }

    override fun reset() {
        if (streamTransport.isInitialized()) streams.stop()
        if (socketTransport.isInitialized()) sockets.reset()
        lookups.clear()
        requests.values.forEach(UrlRequest::cancel)
        requests.clear()
    }

    override fun stop() {
        reset()
        if (socketTransport.isInitialized()) sockets.stop()
        if (httpEngine.isInitialized()) engine.shutdown()
        executor.shutdownNow()
    }

    private fun startRequest(requestId: Long, url: String, generation: Long, complete: NativeResultHandler) {
        val callback = RequestCallback(requestId, generation, complete)
        val request = runCatching {
            engine.newUrlRequestBuilder(url, executor, callback)
                .addHeader("Accept", "image/*")
                .build()
        }.getOrElse {
            complete(protocol("Image request was invalid"))
            return
        }
        requests[requestId] = request
        callback.request = request
        request.start()
    }

    private inner class RequestCallback(
        private val requestId: Long,
        private val generation: Long,
        private val complete: NativeResultHandler,
    ) : UrlRequest.Callback {
        var request: UrlRequest? = null
        private val buffer = ByteBuffer.allocateDirect(BUFFER_BYTES)
        private var body = ByteArray(BUFFER_BYTES)
        private var redirects = 0
        private var receivedBytes = 0

        override fun onRedirectReceived(
            request: UrlRequest,
            info: UrlResponseInfo,
            newLocationUrl: String,
        ) {
            redirects += 1
            if (redirects > REDIRECT_LIMIT) {
                finishFailure(protocol("Network request followed too many redirects"))
                request.cancel()
            } else if (allowedImageUrl(newLocationUrl)) {
                request.followRedirect()
            } else {
                finishFailure(protocol("Network redirect did not use HTTPS"))
                request.cancel()
            }
        }

        override fun onResponseStarted(request: UrlRequest, info: UrlResponseInfo) {
            request.read(buffer)
        }

        override fun onReadCompleted(
            request: UrlRequest,
            info: UrlResponseInfo,
            byteBuffer: ByteBuffer,
        ) {
            byteBuffer.flip()
            val size = receivedBytes + byteBuffer.remaining()
            if (size > IMAGE_LIMIT) {
                finishFailure(protocol("Network response exceeded Ink's size limit"))
                request.cancel()
                return
            }
            if (size > body.size) body = body.copyOf(maxOf(size, minOf(body.size * 2, IMAGE_LIMIT)))
            byteBuffer.get(body, receivedBytes, byteBuffer.remaining())
            receivedBytes = size
            byteBuffer.clear()
            request.read(byteBuffer)
        }

        override fun onSucceeded(request: UrlRequest, info: UrlResponseInfo) {
            val status = info.httpStatusCode
            if (status in 200..299) {
                val cache = if (status == 200 && redirects == 0 && canKeepThumbnail(info)) {
                    offline.thumbnailDirectory(generation)
                } else ""
                finish(NativeResult.EncodedImage(body, receivedBytes, cache))
            } else {
                finishFailure(
                    NativeResult.Failure(
                        if (status >= 500) NativeErrorKind.UNAVAILABLE else NativeErrorKind.PROTOCOL,
                        "HTTP $status ${info.httpStatusText}".trim(),
                        status >= 500 || status == 408 || status == 429,
                    ),
                )
            }
        }

        override fun onFailed(
            request: UrlRequest,
            info: UrlResponseInfo?,
            error: HttpException,
        ) {
            finishFailure(
                NativeResult.Failure(
                    NativeErrorKind.UNAVAILABLE,
                    error.message ?: "Network request failed",
                    true,
                ),
            )
        }

        override fun onCanceled(request: UrlRequest, info: UrlResponseInfo?) {
            requests.remove(requestId, request)
        }

        private fun finish(result: NativeResult) {
            if (requests.remove(requestId, request)) complete(result)
        }

        private fun finishFailure(failure: NativeResult.Failure) {
            finish(failure)
        }
    }

    private fun canKeepThumbnail(info: UrlResponseInfo): Boolean {
        val headers = info.headers.asMap
        if (headers.containsKey("set-cookie") || headers.containsKey("vary")) return false
        val controls = headers["cache-control"] ?: return false
        var reusable = false
        for (header in controls) for (directive in header.split(',')) {
            when (directive.substringBefore('=').trim().lowercase()) {
                "public" -> reusable = true
                "max-age" -> if ((directive.substringAfter('=').trim().toLongOrNull() ?: 0) > 0) reusable = true
                "private", "no-store", "no-cache" -> return false
            }
        }
        return reusable
    }

    private companion object {
        private const val IMAGE_OPERATION = "image"
        private const val URL_KEY = "url"
        private const val BUFFER_BYTES = 32 * 1024
        private const val REDIRECT_LIMIT = 5
        private const val IMAGE_LIMIT = 16 * 1024 * 1024
        private const val CACHE_BYTES = 16L * 1024L * 1024L

        private fun protocol(message: String) = NativeResult.Failure(
            NativeErrorKind.PROTOCOL,
            message,
            false,
        )
    }
}
