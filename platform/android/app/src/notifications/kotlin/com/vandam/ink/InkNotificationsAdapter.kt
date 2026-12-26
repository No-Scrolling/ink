package com.vandam.ink

import android.app.Activity
import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.util.AtomicFile
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.lang.ref.WeakReference

internal fun createNotificationsAdapter(
    activity: Activity,
    haptic: () -> Unit,
    update: (Long, String) -> Unit,
): NotificationsAdapter = InkNotificationsAdapter(activity, update, activity, haptic)

internal fun createWorkerNotificationsAdapter(context: Context): NativeAdapter =
    InkNotificationsAdapter(context, { _, _ -> })

private class InkNotificationsAdapter(
    private val context: Context,
    private val update: (Long, String) -> Unit,
    private val activity: Activity? = null,
    haptic: () -> Unit = {},
) : NotificationsAdapter {
    private var tapController: Long? = null
    private var opened = false
    private val lightPush = activity?.let { createLightPushAdapter(it, haptic, update) }

    override fun start() { lightPush?.start() }

    override fun stop() { lightPush?.stop() }

    override fun execute(
        requestId: Long,
        operation: String,
        payload: String,
        complete: NativeResultHandler,
    ) {
        if (activity == null && operation !in setOf("show", "schedule", "cancel", "permission-status")) {
            complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "This notification operation requires an active app", false))
            return
        }
        when (operation) {
            "show" -> complete(NativeResult.Success(show(payload).toString()))
            "schedule" -> complete(NativeResult.Success(schedule(null, payload).toString()))
            "cancel" -> complete(NativeResult.Success(cancel(null, payload).toString()))
            "permission-status" -> complete(NativeResult.Success(permissionStatus()))
            "request-permission" -> {
                val activity = requireNotNull(activity)
                activity
                    .getSharedPreferences(PERMISSION_PREFS, Context.MODE_PRIVATE)
                    .edit()
                    .putBoolean(PERMISSION_REQUESTED, true)
                    .apply()
                activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), PERMISSION_REQUEST_CODE)
                complete(NativeResult.Success(""))
            }
            else -> complete(
                NativeResult.Failure(NativeErrorKind.PROTOCOL, "Unknown notifications operation: $operation", false),
            )
        }
    }

    override fun executeController(
        controller: Long,
        operation: String,
        payload: String,
        complete: NativeResultHandler,
    ) {
        if (lightPush?.executeController(controller, operation, payload) == true) {
            complete(NativeResult.Success(""))
            return
        }
        if (operation == "activate") {
            when (JSONObject(payload).optString("kind")) {
                "local-notifications" -> {
                    updateOperation(controller, "", "", null)
                }
                "notification-tap" -> {
                    if (tapController != null && tapController != controller) {
                        complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Notification taps already have an owner", true))
                        return
                    }
                    tapController = controller
                    updateTap()
                }
                else -> {
                    complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, "Unsupported notification controller", false))
                    return
                }
            }
            complete(NativeResult.Success(""))
            return
        }
        if (operation == "deactivate") {
            if (tapController == controller) tapController = null
            complete(NativeResult.Success(""))
            return
        }
        when (operation) {
            "schedule" -> schedule(controller, payload)
            "cancel" -> cancel(controller, payload)
            "consume" -> {
                val error = runCatching { InkNotificationStore(context).consumeEvent() }.exceptionOrNull()
                if (error != null) {
                    complete(NativeResult.Failure(NativeErrorKind.UNEXPECTED, error.message ?: "Could not consume notification tap", true))
                    return
                }
                updateTap()
            }
            else -> updateOperation(
                controller,
                operation,
                "",
                OperationError("protocol", "Unknown notifications controller operation: $operation", false),
            )
        }
        complete(NativeResult.Success(""))
    }

    override fun cancel(requestId: Long) = Unit

    override fun refreshEvents() {
        updateTap()
        lightPush?.refresh()
    }

    override fun handleIntent(intent: Intent) {
        intent.getStringExtra(EXTRA_NOTIFICATION_ID)?.let { id ->
            runCatching { InkNotificationStore(context).recordTap(id) }
            InkNotificationPresenter.cancel(context, id)
            intent.removeExtra(EXTRA_NOTIFICATION_ID)
        }
        if (BuildConfig.INK_ALERTS_ENABLED && intent.component?.className == LIGHT_ACTIVITY) openAlert(intent)
        opened = true
        lightPush?.handleIntent(intent)
    }

    /**
     * LightOS names an alert when it arrives, and none when it brings the app back as the screen turns off. Then the
     * app stays where it is, unless it was closed. Any app can send this intent, so only alerts that are shown count.
     */
    private fun openAlert(intent: Intent) {
        val alerts = runCatching { InkNotificationStore(context).alerts() }.getOrNull() ?: return
        val id = intent.getStringExtra(EXTRA_ALERT_ID)
        intent.removeExtra(EXTRA_ALERT_ID)
        InkAlertScreen.show(requireNotNull(activity))
        val alert = if (id == null && !opened) alerts.maxByOrNull { it.triggerAtMs } else alerts.find { it.id == id }
        if (alert != null) {
            intent.putExtra(EXTRA_NOTIFICATION_HREF, alert.href)
                .putExtra(EXTRA_NOTIFICATION_PARAMS, alert.params?.toString())
        }
    }

    private fun show(payload: String): JSONObject = post(null, "show", payload, { it.put("delayMs", 0) }) { request ->
        cancelNotificationAlarm(context, request.id)
        presentNow(context, request.id)
    }

    private fun schedule(controller: Long?, payload: String): JSONObject = post(controller, "schedule", payload) { request ->
        check(scheduleNotification(context, request.id, request.triggerAtMs, request.exact)) { "Scheduled notifications are not included in this app" }
    }

    /** Stores a notification for when it is tapped or has to be scheduled again, and hands it over. */
    private fun post(
        controller: Long?,
        operation: String,
        payload: String,
        prepare: (JSONObject) -> JSONObject = { it },
        deliver: (LocalNotification) -> Unit,
    ): JSONObject {
        val request = runCatching { LocalNotification.parse(prepare(JSONObject(payload))) }.getOrElse {
            return updateOperation(
                controller,
                operation,
                runCatching { JSONObject(payload).optString("id") }.getOrDefault(""),
                OperationError("invalid-request", it.message ?: "Invalid notification", false),
            )
        }
        val permission = permissionStatus()
        if (permission != "granted") {
            return updateOperation(
                controller,
                operation,
                request.id,
                OperationError("permission-$permission", "Notification permission is $permission", false),
            )
        }
        val error = runCatching {
            InkNotificationStore(context).upsert(request)
            deliver(request)
            if (BuildConfig.INK_ALERTS_ENABLED) InkAlertScreen.refresh()
        }.exceptionOrNull()
        return updateOperation(
            controller,
            operation,
            request.id,
            error?.let {
                val kind = if (it is NotificationCapacityException) "capacity" else "storage"
                OperationError(kind, it.message ?: "Could not $operation notification", kind == "storage")
            },
        )
    }

    private fun cancel(controller: Long?, payload: String): JSONObject {
        val id = runCatching { JSONObject(payload).getString("id") }.getOrDefault("")
        val validation = runCatching { LocalNotification.validateId(id) }.exceptionOrNull()
        if (validation != null) {
            return updateOperation(
                controller,
                "cancel",
                id,
                OperationError("invalid-request", validation.message ?: "Invalid notification ID", false),
            )
        }
        val error = runCatching {
            InkNotificationStore(context).remove(id)
            cancelNotificationAlarm(context, id)
            InkNotificationPresenter.cancel(context, id)
            if (BuildConfig.INK_ALERTS_ENABLED) InkAlertScreen.refresh()
        }.exceptionOrNull()
        return updateOperation(
            controller,
            "cancel",
            id,
            error?.let { OperationError("storage", it.message ?: "Could not cancel notification", true) },
        )
    }

    private fun updateOperation(controller: Long?, operation: String, id: String, error: OperationError?): JSONObject {
        val state = JSONObject()
            .put("status", if (error == null) "idle" else "error")
            .put("operation", operation)
            .put("id", id)
            .put(
                "error",
                inkError(
                    error?.kind ?: "unexpected",
                    error?.message.orEmpty(),
                    error?.retryable ?: false,
                ),
            )
        if (controller != null) update(controller, state.toString())
        return state
    }

    private fun updateTap() {
        val controller = tapController ?: return
        val event = runCatching { InkNotificationStore(context).firstEvent() }.getOrElse {
            update(controller, JSONObject().put("status", "error")
                .put("error", inkError("storage", it.message ?: "Could not read notification taps", true)).toString())
            return
        }
        val value = JSONObject()
            .put("id", event?.id.orEmpty())
            .put("data", event?.data.orEmpty())
        update(
            controller,
            JSONObject()
                .put("status", if (event == null) "empty" else "ready")
                .put("value", value)
                .toString(),
        )
    }

    private fun permissionStatus(): String {
        if (context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) {
            return "granted"
        }
        val requested = context
            .getSharedPreferences(PERMISSION_PREFS, Context.MODE_PRIVATE)
            .getBoolean(PERMISSION_REQUESTED, false)
        return if (requested && activity != null && !activity.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)) {
            "blocked"
        } else {
            "denied"
        }
    }

    private data class OperationError(val kind: String, val message: String, val retryable: Boolean)

    private companion object {
        const val PERMISSION_PREFS = "ink-notification-permission"
        const val PERMISSION_REQUESTED = "requested"
        const val PERMISSION_REQUEST_CODE = 4102
    }
}

internal data class LocalNotification(
    val id: String,
    val title: String,
    val body: String,
    val href: String,
    val data: String,
    val triggerAtMs: Long,
    val displayed: Boolean = false,
    val exact: Boolean = false,
    private val alert: Boolean = false,
    val params: JSONObject? = null,
) {
    // Asks the build first, so that R8 can leave alerts out of apps that have none.
    val isAlert get() = BuildConfig.INK_ALERTS_ENABLED && alert

    fun json(): JSONObject = JSONObject()
        .put("id", id)
        .put("title", title)
        .put("body", body)
        .put("href", href)
        .put("data", data)
        .put("triggerAtMs", triggerAtMs)
        .put("displayed", displayed)
        .put("exact", exact)
        .apply { if (isAlert) put("alert", true) }
        .put("params", params)

    companion object {
        private val idPattern = Regex("[A-Za-z0-9][A-Za-z0-9._-]{0,63}")

        fun parse(json: JSONObject): LocalNotification {
            val id = json.getString("id")
            validateId(id)
            val title = json.getString("title")
            val body = json.getString("body")
            val destination = json.optJSONObject("href")
            val href = if (destination == null) json.optString("href") else destination.getString("path")
            val params = destination?.optJSONObject("params")
            require(params == null || params.toString().toByteArray().size <= 8192) { "Route parameters exceed 8 KiB" }
            require(destination == null || !destination.has("params") || params != null) { "Route parameters must be an object" }
            val data = json.optString("data")
            require(title.isNotBlank() && title.toByteArray().size <= 120) { "title must be 1–120 bytes" }
            require(body.isNotBlank() && body.toByteArray().size <= 512) { "body must be 1–512 bytes" }
            require(href.toByteArray().size <= 256 && (href.isEmpty() || validRoute(href))) {
                "href must be an Ink route of at most 256 bytes"
            }
            val alert = alertIn(json)
            require(!alert || href.isNotEmpty()) { "An alert needs an href to open" }
            require(data.toByteArray().size <= 1_800) { "data must be at most 1800 bytes" }
            require(json.toString().toByteArray().size <= 12_288) { "Notification payload must be at most 12 KiB" }
            val hasDelay = json.has("delayMs")
            val hasTrigger = json.has("triggerAtMs")
            require(hasDelay.xor(hasTrigger)) { "exactly one of delayMs or triggerAtMs is required" }
            val now = System.currentTimeMillis()
            val trigger = if (hasDelay) {
                val delay = numberAsLong(json, "delayMs")
                require(delay in 0..MAX_FUTURE_MS) { "delayMs must be between 0 and $MAX_FUTURE_MS" }
                now + delay
            } else {
                numberAsLong(json, "triggerAtMs")
            }
            require(trigger in 0..(now + MAX_FUTURE_MS)) { "triggerAtMs is outside the supported range" }
            return LocalNotification(id, title, body, href, data, trigger,
                exact = alert || json.optBoolean("exact"), alert = alert, params = params)
        }

        fun fromJson(json: JSONObject): LocalNotification = LocalNotification(
            json.getString("id"),
            json.getString("title"),
            json.getString("body"),
            json.optString("href"),
            json.optString("data"),
            json.getLong("triggerAtMs"),
            json.optBoolean("displayed"),
            json.optBoolean("exact"),
            alertIn(json),
            json.optJSONObject("params"),
        )

        private fun alertIn(json: JSONObject) = BuildConfig.INK_ALERTS_ENABLED && json.optBoolean("alert")

        fun validateId(id: String) {
            require(idPattern.matches(id)) { "notification IDs must match [A-Za-z0-9][A-Za-z0-9._-]{0,63}" }
        }

        private fun validRoute(href: String): Boolean =
            href.startsWith('/') &&
                !href.contains("//") &&
                (href == "/" || !href.endsWith('/')) &&
                !href.contains('?') &&
                !href.contains('#')

        private fun numberAsLong(json: JSONObject, name: String): Long {
            val number = json.getDouble(name)
            require(number.isFinite() && number >= 0.0 && number % 1.0 == 0.0) { "$name must be a non-negative integer" }
            return number.toLong()
        }

        private const val MAX_FUTURE_MS = 366L * 24 * 60 * 60 * 1000
    }
}

internal data class NotificationEvent(val id: String, val data: String) {
    fun json(): JSONObject = JSONObject().put("id", id).put("data", data)
}

private class NotificationCapacityException(message: String) : IllegalStateException(message)

internal class InkNotificationStore(context: Context) {
    private val file = AtomicFile(File(context.noBackupFilesDir, "ink-notifications-v1.json"))

    fun upsert(notification: LocalNotification) = locked {
        val state = read()
        val replacing = state.notifications.any { it.id == notification.id }
        if (!replacing && state.notifications.size + state.events.size >= MAX_RECORDS) {
            throw NotificationCapacityException("At most $MAX_RECORDS notifications and tap events may be retained")
        }
        state.notifications.removeAll { it.id == notification.id }
        state.notifications.add(notification)
        write(state)
    }

    fun remove(id: String) = locked {
        val state = read()
        if (state.notifications.removeAll { it.id == id }) write(state)
    }

    fun markDisplayed(id: String): LocalNotification? = locked {
        val state = read()
        val index = state.notifications.indexOfFirst { it.id == id }
        if (index < 0) return@locked null
        val value = state.notifications[index].copy(displayed = true)
        state.notifications[index] = value
        write(state)
        value
    }

    fun recordTap(id: String): NotificationEvent? = locked {
        val state = read()
        val notification = state.notifications.find { it.id == id } ?: return@locked null
        state.notifications.removeAll { it.id == id }
        val event = NotificationEvent(notification.id, notification.data)
        state.events.add(event)
        write(state)
        event
    }

    fun firstEvent(): NotificationEvent? = locked { read().events.firstOrNull() }

    fun consumeEvent() = locked {
        val state = read()
        if (state.events.isNotEmpty()) {
            state.events.removeAt(0)
            write(state)
        }
    }

    /** What a restart has to set or show again. */
    fun scheduled(): List<LocalNotification> = locked { read().notifications.filter { !it.displayed || it.isAlert } }

    /** The alerts which were shown and not cancelled. */
    fun alerts(): List<LocalNotification> = locked { read().notifications.filter { it.displayed && it.isAlert } }

    private fun read(): StoreState {
        if (!file.baseFile.exists()) return StoreState(mutableListOf(), mutableListOf())
        val root = JSONObject(file.readFully().toString(Charsets.UTF_8))
        val notifications = root.optJSONArray("notifications") ?: JSONArray()
        val events = root.optJSONArray("events") ?: JSONArray()
        return StoreState(
            MutableList(notifications.length()) { LocalNotification.fromJson(notifications.getJSONObject(it)) },
            MutableList(events.length()) {
                val event = events.getJSONObject(it)
                NotificationEvent(event.getString("id"), event.optString("data"))
            },
        )
    }

    private fun write(state: StoreState) {
        val notifications = JSONArray().also { array -> state.notifications.forEach { array.put(it.json()) } }
        val events = JSONArray().also { array -> state.events.forEach { array.put(it.json()) } }
        val bytes = JSONObject().put("notifications", notifications).put("events", events).toString().toByteArray()
        val output = file.startWrite()
        try {
            output.write(bytes)
            output.fd.sync()
            file.finishWrite(output)
        } catch (error: Throwable) {
            file.failWrite(output)
            throw error
        }
    }

    private data class StoreState(
        val notifications: MutableList<LocalNotification>,
        val events: MutableList<NotificationEvent>,
    )

    private inline fun <T> locked(action: () -> T): T = synchronized(lock) { action() }

    companion object {
        private const val MAX_RECORDS = 128
        private val lock = Any()
    }
}

/** Shows a stored notification, and marks it as shown. */
internal fun presentNow(context: Context, id: String) {
    InkNotificationPresenter.cancel(context, id)
    InkNotificationPresenter.present(context, InkNotificationStore(context).markDisplayed(id) ?: return)
}

/** The activity that an alert opened. It stays above the lock screen until no alert is left, and never turns the screen on. */
private object InkAlertScreen {
    private var activity: WeakReference<Activity>? = null

    @Synchronized
    fun show(activity: Activity) {
        this.activity = WeakReference(activity)
        refresh()
    }

    @Synchronized
    fun refresh() {
        val activity = activity?.get() ?: return
        val alerting = InkNotificationStore(activity).alerts().isNotEmpty()
        activity.setShowWhenLocked(alerting)
        if (!alerting) this.activity = null
    }
}

internal object InkNotificationPresenter {
    private const val CHANNEL_ID = "ink-reminders"
    private const val ALERT_CHANNEL_ID = "ink-alerts"
    private const val PUSH_CHANNEL_ID = "ink-messages"

    fun present(context: Context, notification: LocalNotification) {
        val alert = notification.isAlert
        if (alert) ensureChannel(context, ALERT_CHANNEL_ID, "Alerts", silent = true) else ensureChannel(context, CHANNEL_ID, "Reminders")
        val tapIntent = PendingIntent.getActivity(
            context,
            notification.id.hashCode(),
            Intent(context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
                .setData(Uri.parse("ink-notification://tap/${Uri.encode(notification.id)}"))
                .apply {
                    if (alert) {
                        setClassName(context, LIGHT_ACTIVITY).putExtra(EXTRA_ALERT_ID, notification.id)
                    } else {
                        putExtra(EXTRA_NOTIFICATION_ID, notification.id)
                            .putExtra(EXTRA_NOTIFICATION_HREF, notification.href)
                            .putExtra(EXTRA_NOTIFICATION_PARAMS, notification.params?.toString())
                    }
                },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val value = Notification.Builder(context, if (alert) ALERT_CHANNEL_ID else CHANNEL_ID)
            .setContentTitle(notification.title)
            .setContentText(notification.body)
            .setSmallIcon(android.R.drawable.ic_popup_reminder)
            .setCategory(if (alert) Notification.CATEGORY_ALARM else Notification.CATEGORY_REMINDER)
            .setAutoCancel(!alert)
            .setContentIntent(tapIntent)
            .setDeleteIntent(
                PendingIntent.getBroadcast(
                    context,
                    notification.id.hashCode(),
                    Intent(context, InkNotificationDismissReceiver::class.java)
                        .setData(Uri.parse("ink-notification://dismiss/${Uri.encode(notification.id)}"))
                        .putExtra(EXTRA_NOTIFICATION_ID, notification.id),
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                ),
            )
            .apply {
                if (alert) {
                    setOngoing(true)
                    setVisibility(Notification.VISIBILITY_PUBLIC)
                    addExtras(Bundle().apply { putString(EXTRA_ALERT_ID, notification.id) })
                }
            }
            .build()
        context.getSystemService(NotificationManager::class.java).notify(notification.id, 0, value)
    }

    fun presentPush(
        context: Context,
        key: String,
        title: String,
        body: String,
        contentIntent: PendingIntent,
        deleteIntent: PendingIntent,
    ) {
        ensureChannel(context, PUSH_CHANNEL_ID, "Messages")
        val value = Notification.Builder(context, PUSH_CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(body)
            .setSmallIcon(android.R.drawable.ic_dialog_email)
            .setCategory(Notification.CATEGORY_MESSAGE)
            .setAutoCancel(true)
            .setContentIntent(contentIntent)
            .setDeleteIntent(deleteIntent)
            .build()
        context.getSystemService(NotificationManager::class.java)
            .notify("ink-push:$key", 0, value)
    }

    fun cancelPush(context: Context, key: String) {
        context.getSystemService(NotificationManager::class.java).cancel("ink-push:$key", 0)
    }

    fun cancel(context: Context, id: String) {
        context.getSystemService(NotificationManager::class.java).cancel(id, 0)
    }

    private fun ensureChannel(context: Context, id: String, name: String, silent: Boolean = false) {
        context.getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(id, name, NotificationManager.IMPORTANCE_HIGH).apply {
                enableVibration(!silent)
                if (silent) setSound(null, null)
                setShowBadge(true)
            },
        )
    }
}

class InkNotificationDismissReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getStringExtra(EXTRA_NOTIFICATION_ID) ?: return
        runCatching {
            InkNotificationStore(context).remove(id)
            if (BuildConfig.INK_ALERTS_ENABLED) InkAlertScreen.refresh()
        }
    }
}

internal const val EXTRA_NOTIFICATION_ID = "com.vandam.ink.notification.ID"

// From the Light SDK. LightOS opens this name, which the manifest gives to MainActivity, when it sees the extra.
private const val LIGHT_ACTIVITY = "com.thelightphone.sdk.LightActivity"
private const val EXTRA_ALERT_ID = "com.thelightphone.sdk.extra.ALERT_ID"
