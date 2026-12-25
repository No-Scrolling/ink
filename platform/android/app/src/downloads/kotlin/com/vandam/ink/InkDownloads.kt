package com.vandam.ink

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArraySet
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.function.BooleanSupplier
import kotlin.concurrent.thread

internal fun createDownloadsAdapter(context: Context, publish: (Long, String) -> Unit): DownloadsAdapter =
    InkDownloadsAdapter(context, publish)

private class InkDownloadsAdapter(context: Context, private val publish: (Long, String) -> Unit) : DownloadsAdapter {
    private val store = DownloadStore(context.applicationContext)
    private val observers = ConcurrentHashMap<Long, String>()
    private val allObservers = ConcurrentHashMap.newKeySet<Long>()
    private val stopped = AtomicBoolean(false)
    private val pending = ConcurrentHashMap.newKeySet<Long>()
    private val changed: (String, JSONObject?) -> Unit = { id, snapshot ->
        synchronized(DownloadStore.lock) {
            if (!stopped.get() && snapshot != null) {
                val text = snapshot.toString()
                observers.forEach { (controller, observed) -> if (observed == id) publish(controller, text) }
            }
            if (!stopped.get() && allObservers.isNotEmpty()) {
                val update = JSONObject().put("id", id).put("item", snapshot ?: JSONObject.NULL).toString()
                allObservers.forEach { publish(it, update) }
            }
        }
    }
    private val executor = Executors.newSingleThreadExecutor()
    init {
        DownloadStore.listeners.add(changed)
        executor.execute { runCatching { store.recover() } }
    }
    override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) {
        if (stopped.get()) { complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Download adapter is stopped", false)); return }
        pending.add(requestId)
        try { executor.execute task@{
            if (!pending.contains(requestId) || stopped.get()) { pending.remove(requestId); return@task }
            val result = try {
                val input = JSONObject(payload)
                val output = when (operation) {
                    "enqueue" -> store.enqueue(input)
                    "get" -> store.snapshot(store.read(input.getString("id")) ?: error("Download not found"))
                    "pause", "resume", "cancel", "remove" -> {
                        store.control(input.getString("id"), operation)
                        null
                    }
                    else -> error("Unknown download operation")
                }
                NativeResult.Success(output?.toString().orEmpty())
            } catch (error: Exception) {
                NativeResult.Failure(NativeErrorKind.UNEXPECTED, error.message ?: "Download operation failed", false)
            }
            if (pending.remove(requestId) && !stopped.get()) complete(result)
        } } catch (error: java.util.concurrent.RejectedExecutionException) {
            pending.remove(requestId)
            complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Download adapter is stopped", false))
        }
    }
    override fun executeController(controller: Long, operation: String, payload: String, complete: NativeResultHandler) {
        try {
            check(!stopped.get()) { "Download adapter is stopped" }
            synchronized(DownloadStore.lock) { when (operation) {
                "activate" -> {
                    val input = JSONObject(payload)
                    if (input.optBoolean("all")) {
                        allObservers.add(controller)
                        val chunks = store.all().chunked(64).ifEmpty { listOf(emptyList()) }
                        chunks.forEachIndexed { index, items ->
                            publish(controller, JSONObject().put("items", JSONArray(items))
                                .put("reset", index == 0).put("complete", index == chunks.lastIndex).toString())
                        }
                    } else {
                        val id = input.getString("id")
                        val value = store.read(id) ?: error("Download not found")
                        observers[controller] = id
                        publish(controller, store.snapshot(value).toString())
                    }
                }
                "deactivate" -> { observers.remove(controller); allObservers.remove(controller) }
                else -> error("Unknown download observation operation")
            } }
            complete(NativeResult.Success(""))
        } catch (error: Exception) {
            complete(NativeResult.Failure(NativeErrorKind.UNEXPECTED, error.message ?: "Download observation failed", false))
        }
    }
    override fun cancel(requestId: Long) { pending.remove(requestId) }
    override fun stop() {
        if (!stopped.compareAndSet(false, true)) return
        observers.clear()
        allObservers.clear()
        pending.clear()
        DownloadStore.listeners.remove(changed)
        executor.shutdown()
    }
}

private class DownloadStore(private val context: Context) {
    private val db get() = database(context)
    fun read(id: String): JSONObject? = synchronized(lock) { runs[id]?.takeUnless { it.stopped.get() }?.value ?: find("id = ?", id) }
    fun all(): List<JSONObject> = synchronized(lock) { query(null, emptyArray()).map { snapshot(current(it)) } }
    fun write(value: JSONObject) {
        synchronized(lock) {
            val id = value.getString("id")
            if (db.update("downloads", values(value), "id = ?", arrayOf(id)) > 0) notify(id, snapshot(value))
        }
    }
    fun progress(run: DownloadRun, received: Long) {
        run.value.put("received", received)
        if (System.nanoTime() - run.saved < 5_000_000_000L) notify(run.id, snapshot(run.value))
        else { run.saved = System.nanoTime(); write(run.value) }
    }
    fun snapshot(value: JSONObject): JSONObject = JSONObject()
        .put("id", value.getString("id")).put("state", value.getString("state"))
        .put("received", value.optLong("received")).put("total", value.opt("total") ?: JSONObject.NULL)
        .put("error", value.opt("error") ?: JSONObject.NULL)
        .put("file", value.opt("file") ?: JSONObject.NULL)

    fun enqueue(input: JSONObject): JSONObject = synchronized(lock) {
        val key = input.getString("key")
        val url = input.getString("url")
        val name = input.getString("name")
        val network = input.optString("network", "connected")
        require(key.length in 1..256 && name.length in 1..256) { "Invalid download key or name" }
        validateUrl(url)
        require(network == "connected" || network == "unmetered") { "Invalid network constraint" }
        val existing = find("key = ?", key)
        if (existing != null) {
            require(existing.getString("url") == url && existing.getString("network") == network && existing.getString("name") == name) {
                "Download key already identifies different content"
            }
            return@synchronized snapshot(current(existing))
        }
        val value = JSONObject().put("id", UUID.randomUUID().toString()).put("key", key)
            .put("url", url).put("name", name).put("network", network)
            .put("state", "queued").put("received", 0)
        check(db.insert("downloads", null, values(value)) != -1L) { "Could not save download state" }
        notify(value.getString("id"), snapshot(value))
        scheduleOrFail(value)
        snapshot(value)
    }
    fun control(id: String, operation: String) = synchronized(lock) {
        val value = read(id) ?: error("Download not found")
        if (operation == "resume") {
            require(value.getString("state") in listOf("paused", "failed", "queued")) { "Download cannot be resumed" }
            write(value.put("state", "queued").put("error", JSONObject.NULL).put("retryAttempts", 0).put("readyAt", 0))
            scheduleOrFail(value)
        } else {
            if (operation == "pause") require(value.getString("state") in listOf("queued", "running", "paused")) { "Download cannot be paused" }
            if (operation == "cancel") require(value.getString("state") != "completed") { "Use remove for a completed download" }
            runs[id]?.stop()
            write(value.put("state", if (operation == "pause") "paused" else "cancelled"))
            if (operation != "pause") {
                partial(id).delete()
                if (operation == "remove") {
                    val uri = Uri.parse(value.getString("url"))
                    if (uri.scheme == "ink-source") InkMediaSources.source(context, uri).removed(uri, id)
                    value.optJSONObject("file")?.let { InkManagedFiles(context).remove(it.getString("id")) }
                    write(value.put("file", JSONObject.NULL).put("received", 0))
                    check(db.delete("downloads", "id = ?", arrayOf(id)) > 0) { "Could not remove download" }
                    notify(id, null)
                }
            }
            lock.notifyAll()
        }
    }
    fun recover() = synchronized(lock) {
        query("state = 'running'", emptyArray()).filter { value -> runs[value.getString("id")]?.stopped?.get() != false }
            .forEach { write(it.put("state", "queued")) }
        schedule()
    }
    fun ready(now: Long, unmetered: Boolean, limit: Int): List<JSONObject> = if (limit <= 0) emptyList() else
        query("state = 'queued' AND ready_at <= $now" + if (unmetered) "" else " AND network = 'connected'", emptyArray(), limit + runs.size)
            .filter { !runs.containsKey(it.getString("id")) }.take(limit)
    fun nextReady(unmetered: Boolean): Long? = db.rawQuery("SELECT MIN(ready_at) FROM downloads WHERE state = 'queued'" +
        if (unmetered) "" else " AND network = 'connected'", null).use { if (it.moveToFirst() && !it.isNull(0)) it.getLong(0) else null }
    fun hasQueued() = db.rawQuery("SELECT 1 FROM downloads WHERE state = 'queued' LIMIT 1", null).use { it.moveToFirst() }
    fun schedule() = synchronized(lock) {
        if (worker != null) { lock.notifyAll(); return@synchronized }
        val next = db.rawQuery("SELECT network, MIN(ready_at) FROM downloads WHERE state = 'queued' GROUP BY network", null).use { cursor ->
            HashMap<String, Long>().apply { while (cursor.moveToNext()) put(cursor.getString(0), cursor.getLong(1)) }
        }
        val connected = next["connected"]
        val unmeteredAt = next["unmetered"]
        if (connected == null && unmeteredAt == null) {
            if (scheduled != null) scheduler(context).cancel(JOB_ID)
            scheduled = null
            return@synchronized
        }
        val network = if (connected == null) "unmetered" else "connected"
        val at = when {
            connected == null -> unmeteredAt!!
            unmeteredAt != null && unmetered() -> minOf(connected, unmeteredAt)
            else -> connected
        }
        val delay = at - System.currentTimeMillis()
        val plan = network to if (delay > 0) at else 0L
        if (plan == scheduled) return@synchronized
        val job = JobInfo.Builder(JOB_ID, ComponentName(context, InkDownloadJobService::class.java))
            .setRequiredNetworkType(if (network == "unmetered") JobInfo.NETWORK_TYPE_UNMETERED else JobInfo.NETWORK_TYPE_ANY)
            .setPersisted(true)
            .setBackoffCriteria(10_000, JobInfo.BACKOFF_POLICY_LINEAR)
            .apply { if (delay > 0) setMinimumLatency(delay) }
            .build()
        check(scheduler(context).schedule(job) == JobScheduler.RESULT_SUCCESS) { "Android could not schedule the download" }
        scheduled = plan
    }
    private fun scheduleOrFail(value: JSONObject) = try { schedule() } catch (error: Exception) {
        write(value.put("state", "failed").put("error", "Android could not schedule the download"))
        throw error
    }
    fun unmetered(): Boolean {
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        return connectivity.getNetworkCapabilities(connectivity.activeNetwork)?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) == true
    }
    fun partial(id: String): File = File(context.filesDir, "ink-downloads/$id.part").also { it.parentFile!!.mkdirs() }
    fun validateUrl(url: String) {
        val source = Uri.parse(url)
        if (source.scheme == "ink-source") {
            InkMediaSources.source(context, source)
            return
        }
        val parsed = URI(url)
        require(parsed.userInfo == null && parsed.host != null && (parsed.scheme == "https" ||
            (parsed.scheme == "http" && (BuildConfig.INK_CLEARTEXT_NETWORK_ENABLED ||
                (BuildConfig.DEBUG && parsed.host in listOf("localhost", "127.0.0.1", "[::1]", "10.0.2.2")))))) {
            "Downloads require HTTPS"
        }
    }
    private fun current(value: JSONObject) = runs[value.getString("id")]?.takeUnless { it.stopped.get() }?.value ?: value
    private fun find(selection: String, argument: String) = query(selection, arrayOf(argument), 1).firstOrNull()
    private fun query(selection: String?, arguments: Array<String>, limit: Int? = null): List<JSONObject> =
        db.query("downloads", columns, selection, arguments, null, null, "rowid", limit?.toString()).use { cursor ->
            ArrayList<JSONObject>().apply { while (cursor.moveToNext()) add(record(cursor)) }
        }
    private fun record(cursor: Cursor) = JSONObject()
        .put("id", cursor.getString(0)).put("key", cursor.getString(1)).put("url", cursor.getString(2))
        .put("name", cursor.getString(3)).put("network", cursor.getString(4)).put("state", cursor.getString(5))
        .put("received", cursor.getLong(6)).put("total", if (cursor.isNull(7)) JSONObject.NULL else cursor.getLong(7))
        .put("file", if (cursor.isNull(8)) JSONObject.NULL else JSONObject(cursor.getString(8)))
        .put("error", cursor.getString(9) ?: JSONObject.NULL)
        .apply { cursor.getString(10)?.let { put("validator", it) } }
        .put("retryAttempts", cursor.getInt(11)).put("readyAt", cursor.getLong(12))
    private fun values(value: JSONObject) = ContentValues().apply {
        listOf("id", "key", "url", "name", "network", "state").forEach { put(it, value.getString(it)) }
        put("received", value.optLong("received"))
        put("total", if (value.isNull("total")) null else value.getLong("total"))
        put("file", value.optJSONObject("file")?.toString())
        put("error", if (value.isNull("error")) null else value.getString("error"))
        put("validator", if (value.isNull("validator")) null else value.getString("validator"))
        put("attempts", value.optInt("retryAttempts"))
        put("ready_at", value.optLong("readyAt"))
    }
    private fun notify(id: String, snapshot: JSONObject?) = listeners.forEach { listener -> runCatching { listener(id, snapshot) } }

    companion object {
        const val JOB_ID = 0
        val lock = java.lang.Object()
        val listeners = CopyOnWriteArraySet<(String, JSONObject?) -> Unit>()
        val runs = ConcurrentHashMap<String, DownloadRun>()
        var worker: DownloadDrain? = null
        private var scheduled: Pair<String, Long>? = null
        private var database: SQLiteDatabase? = null
        private val columns = arrayOf("id", "key", "url", "name", "network", "state", "received", "total", "file", "error", "validator", "attempts", "ready_at")
        fun scheduler(context: Context): JobScheduler = context.getSystemService(JobScheduler::class.java).forNamespace("ink.downloads")
        fun started() { scheduled = null }
        private fun database(context: Context): SQLiteDatabase = synchronized(lock) { database ?: open(context).also { database = it } }
        private fun open(context: Context): SQLiteDatabase {
            val file = context.getDatabasePath("ink-downloads.db").also { it.parentFile?.mkdirs() }
            val options = SQLiteDatabase.OpenParams.Builder()
                .addOpenFlags(SQLiteDatabase.CREATE_IF_NECESSARY or SQLiteDatabase.NO_LOCALIZED_COLLATORS)
                .setJournalMode("WAL")
                .setSynchronousMode("FULL")
                .build()
            val database = SQLiteDatabase.openDatabase(file, options)
            try {
                when (database.version) {
                    0 -> {
                        database.beginTransactionNonExclusive()
                        try {
                            database.execSQL("CREATE TABLE downloads (id TEXT PRIMARY KEY NOT NULL, key TEXT NOT NULL UNIQUE, url TEXT NOT NULL, name TEXT NOT NULL, " +
                                "network TEXT NOT NULL, state TEXT NOT NULL, received INTEGER NOT NULL, total INTEGER, file TEXT, error TEXT, validator TEXT, " +
                                "attempts INTEGER NOT NULL, ready_at INTEGER NOT NULL)")
                            database.execSQL("CREATE INDEX downloads_queue ON downloads (state, ready_at)")
                            database.version = 1
                            database.setTransactionSuccessful()
                        } finally { database.endTransaction() }
                        context.deleteSharedPreferences("ink-downloads")
                        scheduler(context).cancelAll()
                        File(context.filesDir, "ink-downloads").listFiles()?.forEach { it.delete() }
                    }
                    1 -> Unit
                    else -> error("Unsupported downloads database version")
                }
                return database
            } catch (error: Exception) {
                database.close()
                throw error
            }
        }
    }
}

private class DownloadRun(val value: JSONObject) {
    val id: String = value.getString("id")
    val stopped = AtomicBoolean(false)
    @Volatile var connection: HttpURLConnection? = null
    @Volatile var stream: InkMediaStream? = null
    var saved = System.nanoTime()
    fun stop() { stopped.set(true); connection?.disconnect(); runCatching { stream?.close() } }
}

private class DownloadDrain(val params: JobParameters) {
    val active = HashMap<String, DownloadRun>()
    var stopped = false
}

class InkDownloadJobService : JobService() {
    private val executor = Executors.newFixedThreadPool(2)
    private var drain: DownloadDrain? = null
    override fun onStartJob(params: JobParameters): Boolean {
        if (params.jobId != DownloadStore.JOB_ID) return false
        val job = DownloadDrain(params)
        synchronized(DownloadStore.lock) {
            drain?.let { stop(it) }
            drain = job
            DownloadStore.worker = job
            DownloadStore.started()
        }
        thread(name = "ink-downloads") { drain(job) }
        return true
    }
    override fun onStopJob(params: JobParameters): Boolean = synchronized(DownloadStore.lock) {
        val job = drain ?: return false
        stop(job)
        DownloadStore(this).hasQueued()
    }
    override fun onDestroy() {
        synchronized(DownloadStore.lock) { drain?.let { stop(it) } }
        executor.shutdown()
        super.onDestroy()
    }
    private fun stop(job: DownloadDrain) {
        job.stopped = true
        if (drain === job) drain = null
        if (DownloadStore.worker === job) DownloadStore.worker = null
        val store = DownloadStore(this)
        job.active.values.forEach { requeue(store, it) }
        job.active.clear()
        DownloadStore.lock.notifyAll()
    }
    private fun requeue(store: DownloadStore, run: DownloadRun) {
        if (run.stopped.get()) return
        run.stop()
        if (run.value.optString("state") == "running") store.write(run.value.put("state", "queued"))
    }
    private fun drain(job: DownloadDrain) {
        val store = DownloadStore(this)
        val started = System.nanoTime()
        synchronized(DownloadStore.lock) {
            try {
                store.recover()
                while (!job.stopped) {
                    val now = System.currentTimeMillis()
                    val unmetered = store.unmetered()
                    if (!unmetered) job.active.values.filter { it.value.getString("network") == "unmetered" }.forEach { requeue(store, it) }
                    val starting = System.nanoTime() - started < 480_000_000_000L
                    if (starting) store.ready(now, unmetered, 2 - job.active.size).forEach { start(job, store, it) }
                    if (job.active.isEmpty() && DownloadStore.runs.isEmpty()) break
                    val wait = if (starting && job.active.size < 2) store.nextReady(unmetered)?.minus(now) ?: 5_000 else 5_000
                    DownloadStore.lock.wait(wait.coerceIn(10, 5_000))
                }
            } finally {
                if (!job.stopped) {
                    stop(job)
                    jobFinished(job.params, false)
                    runCatching { store.schedule() }
                }
            }
        }
    }
    private fun start(job: DownloadDrain, store: DownloadStore, value: JSONObject) {
        val run = DownloadRun(value)
        DownloadStore.runs.put(run.id, run)?.stop()
        job.active[run.id] = run
        store.write(value.put("state", "running").put("error", JSONObject.NULL))
        executor.execute {
            try { transfer(store, run) }
            finally {
                synchronized(DownloadStore.lock) {
                    DownloadStore.runs.remove(run.id, run)
                    job.active.remove(run.id, run)
                    DownloadStore.lock.notifyAll()
                }
            }
        }
    }
    private fun transfer(store: DownloadStore, run: DownloadRun) {
        val id = run.id
        val value = run.value
        if (run.stopped.get()) return
        val partial = store.partial(id)
        var connection: HttpURLConnection? = null
        try {
            val validator = value.optString("validator")
            var offset = if (validator.isNotEmpty() && partial.exists()) partial.length() else 0L
            var url = value.getString("url")
            if (Uri.parse(url).scheme == "ink-source") {
                transferSource(store, run, partial, offset, validator)
                return
            }
            var responseTotal: Long? = null
            for (redirect in 0..5) {
                store.validateUrl(url)
                connection = URL(url).openConnection() as HttpURLConnection
                val current = connection!!
                run.connection = current
                current.connectTimeout = 15000
                current.readTimeout = 30000
                current.instanceFollowRedirects = false
                current.setRequestProperty("Accept-Encoding", "identity")
                if (offset > 0) {
                    current.setRequestProperty("Range", "bytes=$offset-")
                    current.setRequestProperty("If-Range", validator)
                }
                if (run.stopped.get()) return
                val status = current.responseCode
                if (status == 416 && offset > 0) {
                    // A process may stop after the final byte but before committing the file.
                    require(redirect < 5) { "Could not restart an expired range" }
                    offset = 0
                    current.disconnect()
                    continue
                }
                if (status in listOf(301, 302, 303, 307, 308)) {
                    require(redirect < 5) { "Too many redirects" }
                    url = URL(URL(url), current.getHeaderField("Location") ?: error("Missing redirect destination")).toString()
                    current.disconnect()
                    continue
                }
                require(status == 200 || status == 206) { "Download failed (HTTP $status)" }
                if (status == 206) {
                    val range = Regex("bytes ([0-9]+)-([0-9]+)/([0-9]+|\\*)").matchEntire(current.getHeaderField("Content-Range").orEmpty())
                    require(range != null && range.groupValues[1].toLongOrNull() == offset) { "Invalid partial response" }
                    val end = requireNotNull(range.groupValues[2].toLongOrNull()) { "Invalid partial response" }
                    val total = range.groupValues[3].toLongOrNull()
                    require(end >= offset && total != null && end == total - 1) { "Partial response does not contain the complete remaining file" }
                    require(current.contentLengthLong < 0 || current.contentLengthLong == end - offset + 1) { "Invalid partial response length" }
                    responseTotal = total
                } else offset = 0
                break
            }
            val current = connection ?: error("No download connection")
            val length = current.contentLengthLong
            val total = responseTotal ?: if (length >= 0) offset + length else null
            val etag = current.getHeaderField("ETag")?.takeUnless { it.startsWith("W/") }
            synchronized(DownloadStore.lock) {
                if (run.stopped.get()) return
                store.write(value.put("validator", etag ?: current.getHeaderField("Last-Modified").orEmpty())
                    .put("total", total ?: JSONObject.NULL).put("received", offset))
            }
            var received = offset
            var checkpoint = System.nanoTime()
            current.inputStream.use { input ->
                java.io.FileOutputStream(partial, offset > 0).use { output ->
                    val buffer = ByteArray(65536)
                    while (!run.stopped.get()) {
                        val size = input.read(buffer)
                        if (size < 0) break
                        output.write(buffer, 0, size)
                        received += size
                        if (System.nanoTime() - checkpoint > 1_000_000_000L) {
                            synchronized(DownloadStore.lock) { if (!run.stopped.get()) store.progress(run, received) }
                            checkpoint = System.nanoTime()
                        }
                    }
                    output.fd.sync()
                }
            }
            if (run.stopped.get()) return
            require(total == null || received == total) { "Download ended before completion" }
            synchronized(DownloadStore.lock) {
                if (run.stopped.get()) return
                val file = File(filesDir, "ink-files/$id").also { it.parentFile!!.mkdirs() }
                check(partial.renameTo(file)) { "Could not save downloaded file" }
                try {
                    val metadata = InkManagedFiles(this).adopt(file, current.contentType?.substringBefore(';') ?: "application/octet-stream", value.getString("name"), id)
                    store.write(value.put("state", "completed").put("received", received).put("file", metadata))
                } catch (error: Exception) {
                    runCatching { InkManagedFiles(this).remove(id) }
                    file.delete()
                    value.remove("file")
                    throw error
                }
            }
        } catch (error: Exception) {
            synchronized(DownloadStore.lock) {
                if (!run.stopped.get()) {
                    val attempt = value.optInt("retryAttempts")
                    val delay = when (error) {
                        is InkMediaRetryException -> if (attempt < error.maxRetries) error.retryAfterMillis else null
                        is IOException -> if (attempt < 3) longArrayOf(1_000, 3_000, 10_000)[attempt] else null
                        else -> null
                    }
                    if (delay != null) {
                        store.write(value.put("state", "queued").put("error", JSONObject.NULL).put("retryAttempts", attempt + 1)
                            .put("readyAt", System.currentTimeMillis() + delay))
                    } else store.write(value.put("state", "failed").put("error", error.message ?: "Download failed"))
                }
            }
        } finally {
            connection?.disconnect()
            run.connection = null
            synchronized(DownloadStore.lock) {
                if (run.stopped.get() && DownloadStore.runs[id] === run && store.read(id)?.optString("state") in listOf(null, "cancelled")) partial.delete()
            }
        }
    }

    private fun transferSource(store: DownloadStore, run: DownloadRun, partial: File, offset: Long, validator: String) {
        val id = run.id
        val value = run.value
        val uri = Uri.parse(value.getString("url"))
        val source = InkMediaSources.source(this, uri)
        val stream = source.open(uri, offset, validator.takeIf(String::isNotEmpty), InkMediaPurpose.DOWNLOAD, BooleanSupplier { run.stopped.get() })
        run.stream = stream
        try {
            stream.use {
                require(stream.position == 0L || (stream.position == offset && stream.identity == validator)) { "Media source returned an invalid download range" }
                var received = stream.position
                synchronized(DownloadStore.lock) {
                    if (run.stopped.get()) return
                    store.write(value.put("validator", stream.identity).put("total", stream.total ?: JSONObject.NULL).put("received", received))
                }
                var checkpoint = System.nanoTime()
                java.io.FileOutputStream(partial, stream.position > 0).use { output ->
                    val buffer = ByteArray(65536)
                    while (!run.stopped.get()) {
                        val count = stream.input.read(buffer)
                        if (count < 0) break
                        output.write(buffer, 0, count)
                        received += count
                        require(stream.total == null || received <= stream.total) { "Media source exceeded its declared length" }
                        if (System.nanoTime() - checkpoint > 1_000_000_000L) {
                            synchronized(DownloadStore.lock) { if (!run.stopped.get()) store.progress(run, received) }
                            checkpoint = System.nanoTime()
                        }
                    }
                    output.fd.sync()
                }
                if (run.stopped.get()) return
                require(stream.total == null || received == stream.total) { "Download ended before completion" }
                synchronized(DownloadStore.lock) {
                    if (run.stopped.get()) return
                    val file = File(filesDir, "ink-files/$id").also { it.parentFile!!.mkdirs() }
                    check(partial.renameTo(file)) { "Could not save downloaded file" }
                    try {
                        val metadata = InkManagedFiles(this).adopt(file, stream.mimeType, value.getString("name"), id)
                        source.downloaded(uri, id, file)
                        store.write(value.put("state", "completed").put("received", received).put("file", metadata))
                    } catch (error: Exception) {
                        runCatching { source.removed(uri, id) }
                        runCatching { InkManagedFiles(this).remove(id) }
                        file.delete()
                        value.remove("file")
                        throw error
                    }
                }
            }
        } finally { run.stream = null }
    }
}
