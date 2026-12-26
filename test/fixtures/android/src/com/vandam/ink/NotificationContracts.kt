package com.vandam.ink

import android.Manifest
import android.app.Instrumentation
import android.app.Notification
import android.app.NotificationManager
import android.content.Intent
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import org.json.JSONObject

/** Drives the adapter as an app without a window does, and asks Android what is shown and which alarms are set. */
internal class NotificationContracts(private val instrumentation: Instrumentation) {
    private val context = instrumentation.targetContext
    private val notifications get() = context.getSystemService(NotificationManager::class.java)
    private val adapter = createWorkerNotificationsAdapter(context)

    fun run(test: (String, () -> Unit) -> Unit) {
        instrumentation.uiAutomation.grantRuntimePermission(context.packageName, Manifest.permission.POST_NOTIFICATIONS)
        fun contract(name: String, body: () -> Unit) = test(name) {
            try { body() } finally { call("cancel", ID) }
        }
        contract("a notification is shown at once, replaced and cancelled", ::shows)
        contract("a scheduled notification waits for its alarm", ::waits)
        contract("showing a scheduled notification takes back its alarm", ::showsEarly)
        contract("a restart sets the alarms of notifications that were not shown", ::restarts)
        contract("an exact time needs nothing from the user", ::exact)
        contract("an alert is posted as LightOS looks for it", ::alerts)
        contract("opening an alert leads to its route and leaves it shown", ::opensAlert)
        contract("a restart shows an alert again until it is cancelled", ::restartsAlert)
        contract("an alert without a route is refused", ::refusesAlert)
    }

    private fun shows() {
        succeed("show", TITLED)
        check(title(shown()) == "First")
        succeed("show", """{"id":"$ID","title":"Second","body":"Body"}""")
        eventually("The notification was not replaced") { title(shown()) == "Second" }
        check(alarms() == 0)
        succeed("cancel", ID)
        eventually("The notification was not cancelled") { active() == null }
    }

    private fun waits() {
        succeed("schedule", """{"id":"$ID","title":"First","body":"Body","triggerAtMs":${System.currentTimeMillis() + 3_000}}""")
        check(alarms() == 1)
        check(active() == null)
        check(title(shown()) == "First")
        eventually("The alarm stayed") { alarms() == 0 }
    }

    private fun showsEarly() {
        succeed("schedule", later())
        check(alarms() == 1)
        succeed("show", TITLED)
        shown()
        check(alarms() == 0)
    }

    private fun restarts() {
        succeed("schedule", later())
        // Android forgets every alarm when the phone restarts.
        cancelNotificationAlarm(context, ID)
        check(alarms() == 0)
        InkNotificationBootReceiver().onReceive(context, Intent(Intent.ACTION_BOOT_COMPLETED))
        check(alarms() == 1)
        succeed("show", TITLED)
        shown()
        InkNotificationBootReceiver().onReceive(context, Intent(Intent.ACTION_BOOT_COMPLETED))
        check(alarms() == 0)
    }

    private fun exact() {
        succeed("schedule", JSONObject(later()).put("exact", true).toString())
        check(alarms() == 1)
    }

    // The names and values here are those of the Light SDK's own client and notification listener.
    private fun alerts() {
        succeed("schedule", alert(System.currentTimeMillis() + 3_000))
        check(alarms() == 1)
        check(active() == null)
        val shown = shown()
        check(shown.extras.getString("com.thelightphone.sdk.extra.ALERT_ID") == ID)
        check(shown.category == "alarm")
        check(shown.visibility == Notification.VISIBILITY_PUBLIC)
        check(shown.flags and Notification.FLAG_ONGOING_EVENT != 0)
        check(shown.flags and Notification.FLAG_AUTO_CANCEL == 0)
        val channel = notifications.getNotificationChannel(shown.channelId)
        check(channel.importance == NotificationManager.IMPORTANCE_HIGH)
        check(channel.sound == null)
        check(!channel.shouldVibrate())
        succeed("cancel", ID)
        eventually("The alert was not cancelled") { active() == null }
    }

    private fun opensAlert() {
        val activity = instrumentation.startActivitySync(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        val taps = mutableListOf<String>()
        fun app() = createNotificationsAdapter(activity, {}) { _, value -> taps.add(JSONObject(value).getString("status")) }
        /** Opens the app as LightOS does, and returns the route that leads to. */
        fun NotificationsAdapter.open(id: String?): String? {
            val intent = Intent().setClassName(context, "com.thelightphone.sdk.LightActivity")
            if (id != null) intent.putExtra("com.thelightphone.sdk.extra.BRING_FORWARD", true).putExtra("com.thelightphone.sdk.extra.ALERT_ID", id)
            instrumentation.runOnMainSync { handleIntent(intent); refreshEvents() }
            return intent.getStringExtra(EXTRA_NOTIFICATION_HREF)
        }
        try {
            val app = app()
            app.executeController(1, "activate", """{"kind":"notification-tap"}""") {}
            succeed("schedule", alert(System.currentTimeMillis() + 3_600_000))
            check(app.open(ID) == null) { "An alert that has not arrived was opened" }
            succeed("schedule", alert(System.currentTimeMillis()))
            shown()
            check(app.open(ID) == "/alarm")
            check(app.open("another") == null)
            check(app.open(null) == null) { "The app was moved from where it was" }
            check(app().open(null) == "/alarm") { "A closed app did not return to its alert" }
            check(active() != null)
            check(taps.isNotEmpty() && taps.all { it == "empty" })
            succeed("cancel", ID)
            check(app().open(ID) == null)
        } finally {
            instrumentation.runOnMainSync { activity.finish() }
        }
    }

    private fun restartsAlert() {
        succeed("schedule", alert(System.currentTimeMillis()))
        shown()
        // Android takes down every notification when the phone restarts.
        notifications.cancelAll()
        eventually("The notification stayed") { active() == null }
        InkNotificationBootReceiver().onReceive(context, Intent(Intent.ACTION_BOOT_COMPLETED))
        check(title(shown()) == "Alarm")
        succeed("cancel", ID)
        eventually("The alert was not cancelled") { active() == null }
        InkNotificationBootReceiver().onReceive(context, Intent(Intent.ACTION_BOOT_COMPLETED))
        SystemClock.sleep(500)
        check(active() == null)
    }

    private fun refusesAlert() {
        val result = call("schedule", JSONObject(later()).put("alert", true).toString())
        check(result.getJSONObject("error").getString("kind") == "invalid-request")
        check(alarms() == 0)
    }

    private fun alert(at: Long) = """{"id":"$ID","title":"Alarm","body":"Body","href":"/alarm","alert":true,"triggerAtMs":$at}"""

    private fun later() = """{"id":"$ID","title":"Later","body":"Body","triggerAtMs":${System.currentTimeMillis() + 3_600_000}}"""

    private fun call(operation: String, payload: String): JSONObject {
        var result: NativeResult? = null
        adapter.execute(1, operation, if (payload == ID) """{"id":"$ID"}""" else payload) { result = it }
        return JSONObject((result as NativeResult.Success).value)
    }

    private fun succeed(operation: String, payload: String) {
        val result = call(operation, payload)
        check(result.getString("status") == "idle") { "$operation: $result" }
    }

    private fun title(notification: Notification) = notification.extras.getString(Notification.EXTRA_TITLE)

    private fun active() = notifications.activeNotifications.singleOrNull { it.tag == ID }?.notification

    // Android lists a notification shortly after notify returns.
    private fun shown(): Notification {
        eventually("The notification was not shown") { active() != null }
        return active()!!
    }

    private fun eventually(message: String, condition: () -> Boolean) {
        val deadline = SystemClock.elapsedRealtime() + 20_000
        while (!condition()) {
            check(SystemClock.elapsedRealtime() < deadline) { message }
            SystemClock.sleep(50)
        }
    }

    /** How many alarms Android holds for the app's notifications. */
    private fun alarms(): Int {
        val dump = ParcelFileDescriptor.AutoCloseInputStream(instrumentation.uiAutomation.executeShellCommand("dumpsys alarm"))
            .bufferedReader().use { it.readText() }
        // The list of what is pending comes first, and later ones tell of the past.
        return dump.lineSequence().count { it.trimStart().startsWith("RTC_WAKEUP #") && it.contains(" ${context.packageName}}") }
    }

    private companion object {
        const val ID = "contract"
        const val TITLED = """{"id":"$ID","title":"First","body":"Body"}"""
    }
}
