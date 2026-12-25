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
        contract("an exact time without access to exact alarms is refused", ::refusesExact)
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

    private fun refusesExact() {
        val result = call("schedule", JSONObject(later()).put("exact", true).toString())
        check(result.getString("status") == "error")
        check(result.getJSONObject("error").getString("kind") == "permission-exact")
        check(alarms() == 0)
    }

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
