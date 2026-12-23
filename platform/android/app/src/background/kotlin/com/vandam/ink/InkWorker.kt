package com.vandam.ink

import android.content.Context
import android.os.SystemClock
import android.os.Handler
import android.os.Looper
import android.util.Log
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicLong

internal class InkWorker(private val context: Context, private val bundle: String? = null) : AutoCloseable {
    private val handle = AtomicLong()
    private val requests = NativeRequests(handler) { id, result -> reply(handle.get(), id, result) }
    private val stopAfterCancel = Runnable { close() }

    fun run(task: String, input: Any?): JSONObject {
        // A release has its worker linked into the native library, so it ignores a bundle pinned by an earlier one.
        val source = if (!BuildConfig.DEBUG) null else if (bundle != null) {
            require(bundle.matches(Regex("[a-f0-9]{64}"))) { "Invalid worker bundle" }
            java.io.File(context.filesDir, "ink-workers/$bundle.js").readBytes()
        } else installedBundle(context)
        val runtime = nativeStart(source, context.assets, context.getDatabasePath("ink-store.db").path, context.filesDir.path)
        check(runtime != 0L) { "Could not start background JavaScript" }
        check(handle.compareAndSet(0, runtime)) {
            nativeStop(runtime)
            "Worker is already running or closed"
        }
        val secureStore by lazy { if (BuildConfig.INK_SECURE_STORE_ENABLED) SecureStoreAdapter(context) else null }
        val auth by lazy { if (BuildConfig.INK_AUTH_ENABLED) AuthAdapter(context) else null }
        val connectivity by lazy { if (BuildConfig.INK_CONNECTIVITY_ENABLED) ConnectivityAdapter(context) {} else null }
        var downloads: DownloadsAdapter? = null
        var network: NetworkAdapter? = null
        var toolManager: ToolManagerAdapter? = null
        var background: BackgroundAdapter? = null
        var notifications: NativeAdapter? = null
        var location: LocationAdapter? = null
        val deadline = SystemClock.elapsedRealtime() + 120_000
        try {
            while (handle.get() == runtime && !Thread.currentThread().isInterrupted) {
                check(SystemClock.elapsedRealtime() < deadline) { "Background worker timed out" }
                val message = nativeNext(runtime)
                if (message.isEmpty()) continue
                val event = JSONObject(message)
                when (event.getString("type")) {
                    "worker-ready" -> check(nativeReceive(runtime, JSONObject()
                        .put("type", "run-task").put("task", task).put("input", input ?: JSONObject.NULL).toString()))
                    "task-result" -> return event.getJSONObject("result")
                    "worker-error" -> error(event.getString("message"))
                    "worker-stopped" -> error("Background JavaScript stopped without a result")
                    "log" -> Log.println(if (event.optString("level") == "error") Log.ERROR else Log.INFO,
                        "InkWorker", event.optString("message"))
                    "cancel" -> {
                        val id = event.getLong("id")
                        requests.cancel(id)
                    }
                    "call" -> {
                        val id = event.getLong("id")
                        val bytes = if (event.optBoolean("binary")) nativeTakeJavaScriptBytes(runtime, id) else null
                        if (event.optBoolean("binary") && bytes == null) {
                            reply(runtime, id, NativeResult.Failure(NativeErrorKind.PROTOCOL, "Missing binary request data", false))
                            continue
                        }
                        val operation = event.getString("operation")
                        val module = event.getString("module")
                        val adapter = when (module) {
                            "permissions" -> if (operation == "status" && event.optJSONObject("payload")?.optString("permission") == "notifications") {
                                notifications ?: createWorkerNotificationsAdapter(context).also { notifications = it } ?: disabledNotifications()
                            } else null
                            "tool-manager" -> toolManager ?: createToolManagerAdapter(context).also { toolManager = it } ?: disabledToolManager()
                            "background" -> background ?: createBackgroundAdapter(context).also { background = it } ?: disabledBackground()
                            "notifications" -> notifications ?: createWorkerNotificationsAdapter(context).also { notifications = it } ?: disabledNotifications()
                            "location" -> if (operation == "current") location ?: createWorkerLocationAdapter(context).also { location = it } ?: disabledLocation() else null
                            "secure-store" -> secureStore
                            "auth" -> auth
                            "connectivity" -> if (operation == "snapshot") connectivity else null
                            "downloads" -> downloads ?: createDownloadsAdapter(context) { _, _ -> }.also { downloads = it } ?: disabledDownloads()
                            "network" -> network ?: createNetworkAdapter(context, null).also { network = it } ?: disabledNetwork()
                            else -> null
                        }
                        if (adapter == null || event.has("controller")) {
                            reply(runtime, id, NativeResult.Failure(NativeErrorKind.UNAVAILABLE,
                                "This native operation is not available in a background worker", false))
                            continue
                        }
                        requests.execute(id, event.optLong("timeoutMs", 30_000), { adapter.cancel(id) }) { complete ->
                            val payload = (event.opt("payload") ?: JSONObject.NULL).toString()
                            if (bytes != null) adapter.executeBytes(id, operation, payload, bytes, complete)
                            else adapter.execute(id, if (module == "permissions") "permission-status" else operation, payload, complete)
                        }
                    }
                    else -> error("Unknown background JavaScript message")
                }
            }
            throw InterruptedException("Background worker was cancelled")
        } finally {
            close()
            toolManager?.stop()
            background?.stop()
            location?.stop()
            network?.stop()
            auth?.close()
            downloads?.stop()
        }
    }

    private fun reply(runtime: Long, id: Long, result: NativeResult) {
        val message = javascriptResult(id, result)
        if (runtime > 0 && handle.get() == runtime && !(if (result is NativeResult.Binary) nativeJavaScriptReceiveBytes(runtime, message, result.bytes) else nativeReceive(runtime, message))) {
            Log.e("InkWorker", "Could not deliver native result to worker")
            close()
        }
    }

    override fun close() {
        handler.removeCallbacks(stopAfterCancel)
        requests.close()
        val runtime = handle.getAndSet(-1)
        if (runtime > 0) nativeStop(runtime)
    }

    fun cancel() {
        val runtime = handle.get()
        if (runtime <= 0 || !nativeReceive(runtime, "{\"type\":\"cancel-task\"}")) close()
        else handler.postDelayed(stopAfterCancel, 250)
    }

    companion object {
        private val handler = Handler(Looper.getMainLooper())
        init { System.loadLibrary("ink_android") }
        fun installedBundle(context: Context): ByteArray = context.assets.open("worker.js").use { it.readBytes() }
        @JvmStatic private external fun nativeStart(
            bundle: ByteArray?, assets: android.content.res.AssetManager, storePath: String, filesPath: String,
        ): Long
        @JvmStatic private external fun nativeNext(handle: Long): String
        @JvmStatic private external fun nativeTakeJavaScriptBytes(handle: Long, id: Long): ByteArray?
        @JvmStatic private external fun nativeJavaScriptReceiveBytes(handle: Long, message: String, bytes: ByteArray): Boolean
        @JvmStatic private external fun nativeReceive(handle: Long, message: String): Boolean
        @JvmStatic private external fun nativeStop(handle: Long)
    }
}
