package com.vandam.ink

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Log
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.TimeUnit
import kotlin.random.Random

internal fun createConnectionsAdapter(context: Context, emit: ((String) -> Unit)?): NativeAdapter =
    InkConnectionsAdapter(context.applicationContext, emit)

/** Restores connections that were started before the process stopped. */
internal fun restoreConnections(context: Context) = InkConnections.restore(context.applicationContext, foregroundOnly = false)

private class InkConnectionsAdapter(private val context: Context, emit: ((String) -> Unit)?) : NativeAdapter, AutoCloseable {
    private val views = ConcurrentHashMap<String, String>()
    private val notice: ((String, String) -> Unit)? = emit?.let { send ->
        { id, value -> if (id in watched) send(JSONObject().put("type", "connection-notice").put("id", id).put("value", value).toString()) }
    }
    private val watched = CopyOnWriteArraySet<String>()
    private val listener: ((String, JSONObject) -> Unit)? = emit?.let { send ->
        { id, state -> if (id in watched) send(JSONObject().put("type", "connection-state").put("id", id).put("state", state).toString()) }
    }

    init {
        listener?.let(InkConnections::subscribe)
        notice?.let { InkConnections.views[it] = views }
    }

    override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) {
        try {
            val request = JSONObject(payload)
            val id = request.getString("id")
            require(id.matches(ID)) { "Invalid connection ID" }
            when (operation) {
                "start" -> InkConnections.start(context, id, request.optJSONObject("foreground"), complete)
                "stop" -> InkConnections.stop(context, id, complete)
                "reconnect" -> InkConnections.reconnect(context, id, complete)
                "state" -> InkConnections.state(context, id, complete)
                "view" -> {
                    require(notice != null)
                    if (request.isNull("view")) views.remove(id) else views[id] = request.getString("view")
                    complete(NativeResult.Success("null"))
                }
                "watch" -> {
                    if (listener == null) throw IllegalStateException("Connection state is not observable here")
                    watched.add(id)
                    InkConnections.state(context, id, complete)
                }
                "unwatch" -> { watched.remove(id); complete(NativeResult.Success("null")) }
                else -> throw IllegalArgumentException("Unknown connection operation")
            }
        } catch (error: Exception) {
            complete(NativeResult.Failure(NativeErrorKind.PROTOCOL, error.message ?: "Invalid connection request", false))
        }
    }

    override fun executeBytes(requestId: Long, operation: String, payload: String, bytes: ByteArray, complete: NativeResultHandler) {
        try {
            require(operation == "send") { "Unknown connection operation" }
            val request = JSONObject(payload)
            val id = request.getString("id")
            require(id.matches(ID)) { "Invalid connection ID" }
            InkConnections.send(context, id, request.getBoolean("text"), bytes, complete)
        } catch (error: Exception) {
            complete(NativeResult.Failure(NativeErrorKind.PROTOCOL, error.message ?: "Invalid connection request", false))
        }
    }

    override fun cancel(requestId: Long) = Unit

    override fun close() {
        views.clear()
        notice?.let { InkConnections.views.remove(it) }
        watched.clear()
        listener?.let(InkConnections::unsubscribe)
    }

    companion object { val ID = Regex("[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}") }
}

/**
 * Owns one socket per started connection for the whole process. Every field is confined to [handler]'s
 * thread; OkHttp, network and runtime callbacks post onto it and check the attempt [Entry.generation].
 */
internal object InkConnections {
    private const val TAG = "InkConnections"
    private const val PREFERENCES = "ink-connections"
    private const val MAX_FRAME = 256 * 1024
    private const val MAX_SEND_QUEUE = 512 * 1024L
    private const val MAX_QUEUE_EVENTS = 256
    private const val MAX_QUEUE_BYTES = 4 * 1024 * 1024
    private const val MAX_BATCH_EVENTS = 64
    private const val MAX_BATCH_BYTES = 512 * 1024
    private const val CONNECT_TIMEOUT_MS = 60_000L
    private const val STABLE_MS = 30_000L
    private const val MAX_BACKOFF_MS = 300_000L

    private val handler by lazy { Handler(HandlerThread("ink-connections").apply { start() }.looper) }
    private val client by lazy {
        OkHttpClient.Builder()
            .connectTimeout(30, TimeUnit.SECONDS)
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .build()
    }
    private val listeners = CopyOnWriteArraySet<(String, JSONObject) -> Unit>()
    val views = ConcurrentHashMap<(String, String) -> Unit, Map<String, String>>()
    private val entries = mutableMapOf<String, Entry>()
    private lateinit var context: Context
    private var restored = false
    private var runtime: Runtime? = null
    private var runtimeFailures = 0
    private var runtimeRestart: Runnable? = null
    private var watchingNetwork = false
    private var network: Network? = null
    private var blocked = false
    private var batches = 0L
    private var serviceActive = false

    private class Inbound(val event: JSONObject, val bytes: ByteArray?)

    private class Entry(val id: String) {
        var started = false
        var foreground: JSONObject? = null
        var status = "stopped"
        var attempt = 0
        var changedAt = System.currentTimeMillis()
        var openedAt: Long? = null
        var openedUptime = 0L
        var closedAt: Long? = null
        var lastMessageAt: Long? = null
        var retryAt: Long? = null
        var error: JSONObject? = null
        var generation = 0
        var awaitingTarget = false
        var socket: WebSocket? = null
        var closing: WebSocket? = null
        var socketNetwork: Network? = null
        var open = false
        var timer: Runnable? = null
        val queue = ArrayDeque<Inbound>()
        var queuedBytes = 0
        var inFlight: List<Inbound>? = null
        var batch = 0L
        var publishScheduled = false
    }

    fun subscribe(listener: (String, JSONObject) -> Unit) { listeners.add(listener) }
    fun unsubscribe(listener: (String, JSONObject) -> Unit) { listeners.remove(listener) }

    private fun post(context: Context, complete: NativeResultHandler? = null, action: () -> Unit) {
        handler.post {
            if (!::context.isInitialized) this.context = context.applicationContext
            try { action() } catch (error: Exception) {
                Log.e(TAG, "Connection operation failed", error)
                complete?.invoke(NativeResult.Failure(NativeErrorKind.PROTOCOL, error.message ?: "Connection operation failed", false))
            }
        }
    }

    fun restore(context: Context, foregroundOnly: Boolean) = post(context) {
        if (restored && foregroundOnly) return@post
        val saved = JSONObject(this.context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getString("started", "{}") ?: "{}")
        if (!foregroundOnly) restored = true
        if (!InkWorker.isInstalled(context)) {
            Log.w(TAG, "Not restoring connections: the app has no background entry")
            return@post
        }
        val restoring = saved.keys().asSequence().mapNotNull { id ->
            val foreground = saved.getJSONObject(id).optJSONObject("foreground")
            val entry = entries.getOrPut(id) { Entry(id) }
            if (entry.started || foregroundOnly && foreground == null) null
            else entry.also { it.started = true; it.foreground = foreground }
        }.toList()
        if (restoring.isNotEmpty()) {
            watchNetwork()
            updateForeground()
            restoring.forEach { Log.i(TAG, "Restoring ${it.id}"); connect(it) }
        }
        refreshDevelopmentRuntime()
    }

    fun start(context: Context, id: String, foreground: JSONObject?, complete: NativeResultHandler) = post(context, complete) {
        val content = foreground?.let {
            val title = it.getString("title")
            val text = it.optString("text", "")
            require(title.isNotBlank() && title.length <= 64 && text.length <= 240) { "Foreground titles need 1–64 characters and text at most 240" }
            JSONObject().put("title", title).put("text", text)
        }
        if (!InkWorker.isInstalled(context)) {
            complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE,
                "Connections need a [background] entry in ink.toml that imports the connection definition", false))
            return@post
        }
        val entry = entries.getOrPut(id) { Entry(id) }
        val changed = entry.foreground?.toString() != content?.toString()
        entry.foreground = content
        if (!entry.started) {
            Log.i(TAG, "Starting $id")
            entry.started = true
            entry.attempt = 0
            entry.error = null
            save()
            watchNetwork()
            updateForeground()
            connect(entry)
        } else if (changed) {
            save()
            updateForeground()
        }
        complete(NativeResult.Success(state(entry).toString()))
    }

    fun stop(context: Context, id: String, complete: NativeResultHandler) = post(context, complete) {
        val entry = entries[id]
        if (entry != null && entry.started) {
            Log.i(TAG, "Stopping $id")
            entry.started = false
            save()
            terminate(entry, 1000, "Stopped", deliver = false)
            entry.queue.clear()
            entry.queuedBytes = 0
            entry.inFlight = null
            entry.attempt = 0
            entry.retryAt = null
            runtime?.send(JSONObject().put("type", "connection-stopped").put("id", id).toString())
            setStatus(entry, "stopped")
            updateForeground()
            if (entries.values.none { it.started }) shutdown()
        }
        complete(NativeResult.Success(state(entry ?: Entry(id)).toString()))
    }

    fun reconnect(context: Context, id: String, complete: NativeResultHandler) = post(context, complete) {
        val entry = entries[id]
        if (entry == null || !entry.started) {
            complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Connection is not started", false))
            return@post
        }
        Log.i(TAG, "Reconnecting $id")
        terminate(entry, 1000, "Reconnecting", deliver = true)
        entry.attempt = 0
        connect(entry)
        complete(NativeResult.Success(state(entry).toString()))
    }

    fun state(context: Context, id: String, complete: NativeResultHandler) = post(context, complete) {
        complete(NativeResult.Success(state(entries[id] ?: Entry(id)).toString()))
    }

    fun send(context: Context, id: String, text: Boolean, bytes: ByteArray, complete: NativeResultHandler) = post(context, complete) {
        val entry = entries[id]
        val socket = entry?.socket
        when {
            entry == null || socket == null || !entry.open ->
                complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Connection is not open", true))
            bytes.size > MAX_FRAME ->
                complete(NativeResult.Failure(NativeErrorKind.PROTOCOL, "Connection messages are limited to 256 KiB", false))
            socket.queueSize() + bytes.size > MAX_SEND_QUEUE ->
                complete(NativeResult.Failure(NativeErrorKind.BUSY, "Connection send queue is full", true))
            !(if (text) socket.send(bytes.toString(Charsets.UTF_8)) else socket.send(bytes.toByteString())) ->
                complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Connection is closing", true))
            else -> complete(NativeResult.Success("null"))
        }
    }

    // Lifecycle

    private fun save() {
        val saved = JSONObject()
        entries.values.filter { it.started }.forEach { saved.put(it.id, JSONObject().put("foreground", it.foreground ?: JSONObject.NULL)) }
        check(context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit().putString("started", saved.toString()).commit()) {
            "Could not save connection state"
        }
    }

    private fun shutdown() {
        runtimeRestart?.let(handler::removeCallbacks)
        runtimeRestart = null
        runtime?.close()
        runtime = null
        runtimeFailures = 0
        if (watchingNetwork) {
            context.getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(networkCallback)
            watchingNetwork = false
        }
    }

    fun foregroundContent(context: Context): JSONObject? {
        val saved = JSONObject(context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getString("started", "{}") ?: "{}")
        return saved.keys().asSequence().mapNotNull { saved.getJSONObject(it).optJSONObject("foreground") }.firstOrNull()
    }

    private fun updateForeground() {
        val wanted = entries.values.filter { it.started && it.foreground != null }
        if (!BuildConfig.INK_CONNECTIONS_FOREGROUND) {
            wanted.forEach { fail(it, "foreground", "The foreground service is not packaged. Add foreground to a connection definition in the app source.") }
            return
        }
        if (wanted.isEmpty()) {
            if (serviceActive) {
                // A start during teardown must launch a new service rather than update this one.
                serviceActive = false
                InkConnectionService.stop(context)
            }
            return
        }
        val content = wanted.first().foreground!!
        try {
            InkConnectionService.show(context, content, serviceActive)
        } catch (error: Exception) {
            // Android refuses foreground services started while the app is in the background.
            Log.w(TAG, "Could not start the connection service", error)
            wanted.forEach { fail(it, "foreground", error.message ?: "Android did not allow the foreground service to start") }
        }
        wanted.forEach(::publish)
    }

    /** Main-thread service callbacks post here, so only the manager thread changes [serviceActive]. */
    internal fun serviceDestroyed() = handler.post {
        serviceActive = false
        entries.values.filter { it.started && it.foreground != null }.forEach(::publish)
    }

    /** Runs after the service is foreground, in order with stop(), so it stops if nothing still needs it. */
    internal fun serviceStarted(context: Context) {
        // Android has already promoted the service, so restore must not request it again.
        post(context) { serviceActive = true }
        restore(context, foregroundOnly = true)
        post(context) {
            if (entries.values.none { it.started && it.foreground != null }) {
                serviceActive = false
                InkConnectionService.stop(this.context)
            } else {
                serviceActive = true
                updateForeground()
            }
        }
    }

    private fun refreshDevelopmentRuntime() {
        val current = runtime ?: return
        if (!BuildConfig.DEBUG) return
        val digest = digest(InkWorker.currentBundle(context))
        if (digest == current.digest) return
        Log.i(TAG, "Reloading connection handlers")
        restartRuntime(current, null)
    }

    // Network

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) { handler.post { networkChanged(network, false) } }
        override fun onLost(network: Network) { handler.post { if (this@InkConnections.network == network) networkChanged(null, false) } }
        override fun onBlockedStatusChanged(network: Network, blocked: Boolean) {
            handler.post { if (this@InkConnections.network == network) networkChanged(network, blocked) }
        }
    }

    private fun online() = network != null && !blocked

    private fun watchNetwork() {
        if (watchingNetwork) return
        val manager = context.getSystemService(ConnectivityManager::class.java)
        network = manager.activeNetwork
        blocked = false
        manager.registerDefaultNetworkCallback(networkCallback, handler)
        watchingNetwork = true
    }

    private fun networkChanged(next: Network?, nextBlocked: Boolean) {
        val wasOnline = online()
        val previous = network
        network = next
        blocked = nextBlocked
        if (wasOnline == online() && previous == next) return
        Log.i(TAG, "Network ${if (online()) "available" else "unavailable"}")
        for (entry in entries.values.filter { it.started && it.status != "suspended" }) {
            if (!online()) {
                terminate(entry, 1006, "", deliver = true, error = error("network", "The network is unavailable"))
                setStatus(entry, "offline")
            } else if (entry.socket != null && entry.socketNetwork != next) {
                terminate(entry, 1006, "", deliver = true, error = error("network", "The default network changed"))
                entry.attempt = 0
                connect(entry)
            } else if (entry.status == "offline" || entry.status == "retrying") {
                entry.attempt = 0
                connect(entry)
            }
        }
    }

    // Connection attempts

    private fun error(kind: String, message: String, code: Int? = null): JSONObject =
        JSONObject().put("kind", kind).put("message", message).put("at", System.currentTimeMillis()).apply { if (code != null) put("code", code) }

    private fun fail(entry: Entry, kind: String, message: String, code: Int? = null) {
        entry.error = error(kind, message, code)
        publish(entry)
    }

    private fun cancelTimer(entry: Entry) {
        entry.timer?.let(handler::removeCallbacks)
        entry.timer = null
    }

    private fun connect(entry: Entry) {
        cancelTimer(entry)
        entry.retryAt = null
        if (!entry.started) return
        if (!online()) {
            setStatus(entry, "offline")
            return
        }
        val generation = ++entry.generation
        entry.awaitingTarget = true
        setStatus(entry, "connecting")
        entry.timer = Runnable {
            if (entry.generation == generation && !entry.open) {
                terminate(entry, 1006, "", deliver = false, error = error("network", "The connection did not open within 60 seconds"))
                retry(entry)
            }
        }.also { handler.postDelayed(it, CONNECT_TIMEOUT_MS) }
        val current = try { ensureRuntime() } catch (failure: Exception) {
            terminate(entry, 1006, "", deliver = false, error = error("handler", failure.message ?: "Could not load the connection handlers"))
            setStatus(entry, "suspended")
            return
        }
        if (current.ready) requestTarget(current, entry)
    }

    private fun requestTarget(runtime: Runtime, entry: Entry) {
        runtime.send(JSONObject().put("type", "connection-connect").put("id", entry.id)
            .put("generation", entry.generation).put("attempt", entry.attempt).toString())
    }

    private fun target(id: String, generation: Int, message: JSONObject) {
        val entry = entries[id] ?: return
        if (!entry.started || entry.generation != generation || !entry.awaitingTarget) return
        entry.awaitingTarget = false
        val failure = message.optJSONObject("error")
        if (failure != null) {
            val unknown = failure.optString("kind") == "unknown-connection"
            terminate(entry, 1006, "", deliver = false, error = error(if (unknown) "handler" else "connect", failure.optString("message", "connect() failed")))
            if (unknown) { cancelTimer(entry); setStatus(entry, "suspended") } else retry(entry)
            return
        }
        val target = message.optJSONObject("target")
        if (target == null) {
            cancelTimer(entry)
            setStatus(entry, "suspended")
            return
        }
        val request = try { request(target) } catch (invalid: Exception) {
            cancelTimer(entry)
            fail(entry, "connect", invalid.message ?: "Invalid connection target")
            setStatus(entry, "suspended")
            return
        }
        val selected = network
        val builder = client.newBuilder()
            .pingInterval(target.optLong("pingIntervalMs", 60_000L).coerceIn(1000L, Int.MAX_VALUE.toLong()), TimeUnit.MILLISECONDS)
        if (selected != null) {
            builder.socketFactory(selected.socketFactory)
                .dns { host -> selected.getAllByName(host).toList() }
        }
        val transport = builder.build()
        entry.socketNetwork = selected
        entry.closing?.cancel()
        entry.closing = null
        entry.socket = transport.newWebSocket(request, Listener(entry.id, generation))
    }

    private fun request(target: JSONObject): Request {
        val url = target.getString("url").replaceFirst(Regex("^https://", RegexOption.IGNORE_CASE), "wss://")
        val uri = Uri.parse(url)
        val loopback = uri.host in setOf("localhost", "127.0.0.1", "::1", "[::1]")
        require(uri.scheme == "wss" || uri.scheme == "ws" && loopback && (BuildConfig.DEBUG || BuildConfig.INK_CLEARTEXT_NETWORK_ENABLED)) {
            "Connections require a wss:// URL"
        }
        require(uri.userInfo == null && uri.fragment == null) { "Connection URLs cannot contain credentials or fragments" }
        val builder = Request.Builder().url(url)
        target.optJSONObject("headers")?.let { headers ->
            for (name in headers.keys()) {
                val value = headers.getString(name)
                require(name.matches(Regex("[!#$%&'*+.^_`|~0-9A-Za-z-]+")) && value.none { it == '\r' || it == '\n' || it == '\u0000' }) { "Invalid connection header" }
                require(!name.lowercase().let { it.startsWith("sec-websocket-") || it in setOf("connection", "upgrade", "host") }) {
                    "Connection header $name is set by Ink"
                }
                builder.addHeader(name, value)
            }
        }
        target.optJSONArray("protocols")?.takeIf { it.length() > 0 }?.let { protocols ->
            builder.header("Sec-WebSocket-Protocol", (0 until protocols.length()).joinToString(", ") { protocols.getString(it) })
        }
        return builder.build()
    }

    private fun retry(entry: Entry) {
        cancelTimer(entry)
        if (!entry.started) return
        if (!online()) {
            setStatus(entry, "offline")
            return
        }
        val ceiling = minOf(MAX_BACKOFF_MS, 1_000L shl minOf(entry.attempt, 9))
        val delay = ceiling / 2 + Random.nextLong(ceiling / 2 + 1)
        entry.attempt++
        entry.retryAt = System.currentTimeMillis() + delay
        setStatus(entry, "retrying")
        Log.i(TAG, "Retrying ${entry.id} in ${delay}ms")
        entry.timer = Runnable { entry.timer = null; connect(entry) }.also { handler.postDelayed(it, delay) }
    }

    /** Ends the current attempt. Callbacks from its socket are ignored afterwards. */
    private fun terminate(entry: Entry, code: Int, reason: String, deliver: Boolean, error: JSONObject? = null) {
        cancelTimer(entry)
        entry.generation++
        entry.awaitingTarget = false
        entry.socket?.let { socket ->
            if (code == 1000 && !entry.started) {
                socket.close(code, reason)
                entry.closing = socket
                handler.postDelayed({ socket.cancel(); if (entry.closing === socket) entry.closing = null }, 2_000)
            } else socket.cancel()
        }
        entry.socket = null
        entry.socketNetwork = null
        if (error != null) entry.error = error
        if (entry.open) {
            entry.open = false
            entry.closedAt = System.currentTimeMillis()
            if (SystemClock.uptimeMillis() - entry.openedUptime >= STABLE_MS) entry.attempt = 0
            if (deliver) enqueue(entry, closeEvent(code, reason, error), null, force = true)
        }
    }

    private fun closeEvent(code: Int, reason: String, error: JSONObject?) =
        JSONObject().put("type", "close").put("code", code).put("reason", reason).put("error", error ?: JSONObject.NULL)

    private class Listener(private val id: String, private val generation: Int) : WebSocketListener() {
        private fun current(always: () -> Unit = {}, action: (Entry) -> Unit) {
            handler.post {
                always()
                val entry = entries[id]
                if (entry != null && entry.generation == generation) action(entry)
            }
        }

        override fun onOpen(webSocket: WebSocket, response: Response) = current { entry ->
            cancelTimer(entry)
            entry.open = true
            entry.openedAt = System.currentTimeMillis()
            entry.openedUptime = SystemClock.uptimeMillis()
            entry.error = null
            Log.i(TAG, "Opened $id")
            setStatus(entry, "open")
            enqueue(entry, JSONObject().put("type", "open").put("protocol", response.header("Sec-WebSocket-Protocol") ?: ""), null)
        }

        override fun onMessage(webSocket: WebSocket, text: String) = message(text.toByteArray(Charsets.UTF_8), true)
        override fun onMessage(webSocket: WebSocket, bytes: ByteString) = message(bytes.toByteArray(), false)

        // Frames wait on the manager thread before the queue check, so reserve their bytes first.
        private val posted = java.util.concurrent.atomic.AtomicInteger()
        private val overflowed = java.util.concurrent.atomic.AtomicBoolean()

        private fun message(bytes: ByteArray, text: Boolean) {
            val size = bytes.size + 64
            if (overflowed.get()) return
            if (posted.addAndGet(size) > MAX_QUEUE_BYTES) {
                posted.addAndGet(-size)
                // Close once; this socket's later frames are dropped.
                if (overflowed.compareAndSet(false, true)) {
                    current { entry -> closed(entry, 1008, "", error("queue", "Handlers fell behind, so Ink reconnected")) }
                }
                return
            }
            current(always = { posted.addAndGet(-size) }) { entry -> received(entry, bytes, text) }
        }

        private fun received(entry: Entry, bytes: ByteArray, text: Boolean) {
            if (bytes.size > MAX_FRAME) {
                closed(entry, 1009, "", error("network", "A received message exceeded 256 KiB"))
                return
            }
            entry.lastMessageAt = System.currentTimeMillis()
            enqueue(entry, JSONObject().put("type", "message").put("text", text), bytes)
            schedulePublish(entry)
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) { webSocket.close(if (code == 1005) 1000 else code, reason) }
        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = current { entry ->
            closed(entry, code, reason, error("closed", "The server closed the connection", code))
        }
        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = current { entry ->
            val failure = if (response != null) error("handshake", "The server responded with HTTP ${response.code}", response.code)
                else error("network", t.message ?: "The connection failed")
            closed(entry, 1006, "", failure)
        }
    }

    private fun closed(entry: Entry, code: Int, reason: String, error: JSONObject) {
        Log.i(TAG, "Closed ${entry.id}: ${error.optString("message")}")
        terminate(entry, code, reason, deliver = true, error = error)
        retry(entry)
    }

    // Handler delivery

    private fun enqueue(entry: Entry, event: JSONObject, bytes: ByteArray?, force: Boolean = false) {
        val size = (bytes?.size ?: 0) + 64
        if (force && entry.queue.size + (entry.inFlight?.size ?: 0) >= MAX_QUEUE_EVENTS + 8) return
        if (!force && (entry.queue.size + (entry.inFlight?.size ?: 0) >= MAX_QUEUE_EVENTS || entry.queuedBytes + size > MAX_QUEUE_BYTES)) {
            Log.w(TAG, "Handlers for ${entry.id} fell behind")
            closed(entry, 1008, "", error("queue", "Handlers fell behind, so Ink reconnected"))
            return
        }
        entry.queue.addLast(Inbound(event, bytes))
        entry.queuedBytes += size
        deliver(entry)
    }

    private fun deliver(entry: Entry) {
        val current = runtime
        if (entry.inFlight != null || entry.queue.isEmpty() || current == null || !current.ready) return
        val batch = mutableListOf<Inbound>()
        val events = JSONArray()
        val bytes = java.io.ByteArrayOutputStream()
        while (entry.queue.isNotEmpty() && batch.size < MAX_BATCH_EVENTS) {
            val next = entry.queue.first()
            val length = next.bytes?.size ?: 0
            if (batch.isNotEmpty() && bytes.size() + length > MAX_BATCH_BYTES) break
            entry.queue.removeFirst()
            batch.add(next)
            val event = JSONObject(next.event.toString())
            event.put("view", views.values.firstNotNullOfOrNull { it[entry.id] })
            if (next.bytes != null) {
                event.put("offset", bytes.size()).put("length", length)
                bytes.write(next.bytes)
            }
            events.put(event)
        }
        entry.inFlight = batch
        entry.batch = ++batches
        val message = JSONObject().put("type", "connection-events").put("id", entry.id).put("batch", entry.batch).put("events", events).toString()
        if (!current.send(message, bytes.toByteArray())) restartRuntime(current, "Connection handlers stopped")
    }

    private fun acknowledged(id: String, batch: Long) {
        val entry = entries[id] ?: return
        val delivered = entry.inFlight
        if (entry.batch != batch || delivered == null) return
        entry.queuedBytes -= delivered.sumOf { (it.bytes?.size ?: 0) + 64 }
        entry.inFlight = null
        deliver(entry)
    }

    // Handler runtime

    private class Runtime(val digest: String?, val worker: InkWorker) {
        var ready = false
        @Volatile var closed = false
        fun send(message: String, bytes: ByteArray? = null) = worker.send(message, bytes)
        fun close() { closed = true; worker.close() }
    }

    private fun digest(bytes: ByteArray?) = bytes?.let { java.security.MessageDigest.getInstance("SHA-256").digest(it).joinToString("") { byte -> "%02x".format(byte) } }

    private fun ensureRuntime(): Runtime {
        runtime?.let { return it }
        val source = InkWorker.currentBundle(context)
        val created = Runtime(digest(source), InkWorker(context, source = source))
        runtime = created
        Thread({
            var failure: String? = null
            try {
                created.worker.serve(24 * 60 * 60 * 1000L) { event ->
                    handler.post { runtimeMessage(created, event) }
                    true
                }
            } catch (error: Throwable) {
                failure = error.message ?: error.javaClass.simpleName
            }
            if (!created.closed) handler.post { restartRuntime(created, failure ?: "Connection handlers stopped") }
        }, "ink-connection-handlers").start()
        return created
    }

    private fun runtimeMessage(source: Runtime, event: JSONObject) {
        if (runtime !== source) return
        when (event.getString("type")) {
            "worker-ready" -> {
                source.ready = true
                runtimeFailures = 0
                for (entry in entries.values.filter { it.started }) {
                    if (entry.awaitingTarget) requestTarget(source, entry)
                    deliver(entry)
                }
            }
            "connection-notice" -> views.keys.forEach { notify -> notify(event.getString("id"), event.getString("value")) }
            "connection-target" -> target(event.getString("id"), event.getInt("generation"), event)
            "connection-ack" -> acknowledged(event.getString("id"), event.getLong("batch"))
            "connection-error" -> entries[event.getString("id")]?.let { fail(it, "handler", event.optString("message", "A handler failed")) }
            else -> Log.w(TAG, "Unknown connection runtime message")
        }
    }

    /** Replaces a stopped runtime. Events it had not acknowledged are delivered again in order. */
    private fun restartRuntime(source: Runtime, failure: String?) {
        if (runtime !== source) return
        source.close()
        runtime = null
        for (entry in entries.values) {
            entry.inFlight?.let { batch -> batch.asReversed().forEach(entry.queue::addFirst) }
            entry.inFlight = null
            if (failure != null && entry.started) fail(entry, "handler", failure)
        }
        if (entries.values.none { it.started }) return
        if (failure == null) { ensureRuntime(); return }
        Log.e(TAG, "Connection handlers stopped: $failure")
        val delay = minOf(MAX_BACKOFF_MS, 1_000L shl minOf(runtimeFailures++, 9))
        runtimeRestart = Runnable {
            runtimeRestart = null
            if (runtime == null && entries.values.any { it.started }) ensureRuntime()
        }.also { handler.postDelayed(it, delay) }
    }

    // State

    private fun setStatus(entry: Entry, status: String) {
        if (entry.status != status) {
            entry.status = status
            entry.changedAt = System.currentTimeMillis()
        }
        publish(entry)
    }

    private fun schedulePublish(entry: Entry) {
        if (entry.publishScheduled) return
        entry.publishScheduled = true
        handler.postDelayed({ entry.publishScheduled = false; publish(entry) }, 1_000)
    }

    private fun publish(entry: Entry) {
        if (listeners.isEmpty()) return
        val state = state(entry)
        listeners.forEach { it(entry.id, state) }
    }

    private fun state(entry: Entry): JSONObject = JSONObject()
        .put("status", entry.status)
        .put("attempt", entry.attempt)
        .put("changedAt", entry.changedAt)
        .put("openedAt", entry.openedAt ?: JSONObject.NULL)
        .put("closedAt", entry.closedAt ?: JSONObject.NULL)
        .put("lastMessageAt", entry.lastMessageAt ?: JSONObject.NULL)
        .put("retryAt", entry.retryAt ?: JSONObject.NULL)
        .put("foreground", entry.started && entry.foreground != null && serviceActive)
        .put("error", entry.error ?: JSONObject.NULL)
}
