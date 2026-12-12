package com.vandam.ink

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

// A local HTTP peer; pinning, fetching, lookup and deletion use the production network adapter.
internal class OfflineImageContracts(private val context: Context) {
    fun run(test: (String, () -> Unit) -> Unit) {
        test("offline images share pinned files, survive restart and serve image requests", ::offlineImages)
    }

    private fun equal(expected: Any?, actual: Any?) = check(expected == actual) { "Expected <$expected>, got <$actual>" }

    private fun call(adapter: NativeAdapter, operation: String, input: JSONObject): NativeResult =
        call(operation) { complete -> adapter.execute(1, operation, input.toString(), complete) }
    private fun call(images: InkOfflineImages, operation: String, input: JSONObject): NativeResult =
        call(operation) { complete -> images.execute(operation, input.toString(), complete) }
    private fun call(operation: String, start: (NativeResultHandler) -> Unit): NativeResult {
        val results = LinkedBlockingQueue<NativeResult>()
        start { results.add(it) }
        return checkNotNull(results.poll(10, TimeUnit.SECONDS)) { "$operation did not complete" }
    }

    private fun success(result: NativeResult) = check(result is NativeResult.Success) { "Expected success, got $result" }

    private fun waitFor(condition: () -> Boolean) {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
        while (!condition()) {
            check(System.nanoTime() < deadline) { "Condition did not hold within 10 seconds" }
            Thread.sleep(50)
        }
    }

    private fun offlineImages() {
        val server = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
        val requests = ConcurrentHashMap<String, Int>()
        val releaseAlbum = CountDownLatch(1)
        val serverThread = thread {
            while (true) {
                val socket = try { server.accept() } catch (_: Exception) { break }
                thread {
                    socket.use {
                        val reader = it.getInputStream().bufferedReader()
                        val path = reader.readLine().split(" ")[1]
                        while (!reader.readLine().isNullOrEmpty()) Unit
                        requests.merge(path, 1) { count, _ -> count + 1 }
                        if (path == "/album") releaseAlbum.await(15, TimeUnit.SECONDS)
                        val body = if (path == "/missing") ByteArray(0) else path.toByteArray()
                        val status = if (path == "/missing") "404 Not Found" else "200 OK"
                        val control = when (path) {
                            "/public" -> "public, max-age=60"
                            "/private" -> "private, max-age=60"
                            else -> "public, no-store"
                        }
                        it.getOutputStream().write("HTTP/1.1 $status\r\nCache-Control: $control\r\nContent-Type: image/png\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray() + body)
                    }
                }
            }
        }
        val base = "http://127.0.0.1:${server.localPort}"
        val adapter = createNetworkAdapter(context, null)
        val images = InkOfflineImages.get(context)
        val directory = File(context.cacheDir, "offline-image-contract").apply { deleteRecursively() }
        try {
            success(call(adapter, "images-clear", JSONObject()))
            success(call(adapter, "images-keep", JSONObject().put("group", "album").put("urls", JSONArray(listOf("$base/album", "$base/shared", "$base/shared")))))
            success(call(adapter, "images-keep", JSONObject().put("group", "playlist").put("urls", JSONArray(listOf("$base/shared")))))
            waitFor { images.file("$base/shared") != null }
            equal(null, images.file("$base/album"))
            releaseAlbum.countDown()
            waitFor { images.file("$base/album") != null }
            equal(1, requests["/shared"])
            val image = call(adapter, "image", JSONObject().put("url", "$base/shared"))
            check(image is NativeResult.File && !image.deleteAfterRead && File(image.path).readBytes().contentEquals("/shared".toByteArray())) { "Expected the kept file, got $image" }
            equal(1, requests["/shared"])
            success(call(adapter, "images-release", JSONObject().put("group", "album")))
            equal(null, images.file("$base/album"))
            check(images.file("$base/shared") != null) { "A file kept by another group was deleted" }
            success(call(adapter, "images-release", JSONObject().put("group", "playlist")))
            equal(null, images.file("$base/shared"))
            val rejected = call(adapter, "images-keep", JSONObject().put("group", "cleartext").put("urls", JSONArray(listOf("http://example.com/a.png"))))
            check(rejected is NativeResult.Failure && rejected.kind == NativeErrorKind.PROTOCOL) { "Expected a protocol failure, got $rejected" }

            fun response(path: String): NativeResult.EncodedImage {
                val result = call(adapter, "image", JSONObject().put("url", "$base/$path"))
                check(result is NativeResult.EncodedImage) { "Expected image bytes, got $result" }
                return result
            }
            equal("", response("private").thumbnailDir)
            equal("", response("no-store").thumbnailDir)
            val cache = response("public").thumbnailDir
            check(cache.isNotEmpty() && File(cache).isDirectory)
            val generation = images.generation
            success(call(adapter, "images-clear", JSONObject()))
            check(!File(cache).exists())
            equal("", images.thumbnailDirectory(generation))
            check(response("public").thumbnailDir != cache)

            val first = InkOfflineImages(context, directory)
            success(call(first, "images-keep", JSONObject().put("group", "saved").put("urls", JSONArray(listOf("$base/one", "$base/two", "$base/missing")))))
            waitFor { first.file("$base/one") != null && first.file("$base/two") != null && requests["/missing"] == 1 }
            equal(null, first.file("$base/missing"))
            check(first.file("$base/two")!!.delete())
            val restarted = InkOfflineImages(context, directory)
            restarted.resume()
            waitFor { restarted.file("$base/two") != null && requests["/missing"] == 2 }
            equal(1, requests["/one"])
            equal(2, requests["/two"])
            success(call(restarted, "images-release", JSONObject().put("group", "saved")))
            equal(listOf<String>(), directory.list()?.toList())
        } finally {
            releaseAlbum.countDown()
            call(adapter, "images-clear", JSONObject())
            adapter.stop()
            server.close()
            serverThread.join(5_000)
            directory.deleteRecursively()
        }
    }
}
