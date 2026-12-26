package com.vandam.ink

import android.app.Instrumentation
import android.media.AudioManager
import android.os.SystemClock
import org.json.JSONObject

internal class DeviceVolumeContracts(private val instrumentation: Instrumentation) {
    private val manager = instrumentation.targetContext.getSystemService(AudioManager::class.java)
    private var volume: Int
        get() = manager.getStreamVolume(AudioManager.STREAM_MUSIC)
        set(value) = manager.setStreamVolume(AudioManager.STREAM_MUSIC, value, 0)

    fun run(test: (String, () -> Unit) -> Unit) = test("the device volume follows the app, the buttons and nothing else once it is let go", ::follows)

    private fun follows() {
        val before = volume
        val top = manager.getStreamMaxVolume(AudioManager.STREAM_MUSIC)
        val heard = mutableListOf<Double>()
        val adapter = instrumentation.onMain {
            DeviceVolumeAdapter(instrumentation.targetContext) { heard += JSONObject(it).getDouble("data") }
        }
        fun execute(operation: String, payload: String = "{}"): Double = instrumentation.onMain {
            var result: NativeResult? = null
            adapter.execute(1, operation, payload) { result = it }
            (result as NativeResult.Success).value.toDouble()
        }
        fun last(expected: Double) {
            val deadline = SystemClock.elapsedRealtime() + 5_000
            while (instrumentation.onMain { heard.lastOrNull() } != expected) {
                check(SystemClock.elapsedRealtime() < deadline) { "Expected $expected, heard $heard" }
                SystemClock.sleep(20)
            }
        }
        try {
            volume = 0
            SystemClock.sleep(300)
            equal(0.0, execute("watch"))
            equal(1.0, execute("set", """{"value":1}"""))
            equal(top, volume)
            // As the buttons do.
            volume = 0
            last(0.0)
            execute("unwatch")
            heard.clear()
            volume = top
            SystemClock.sleep(500)
            equal(emptyList<Double>(), instrumentation.onMain { heard.toList() })
        } finally {
            instrumentation.onMain { adapter.close() }
            volume = before
        }
    }
}
