package com.vandam.ink

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import org.json.JSONObject
import kotlin.math.roundToInt

/** The phone's media volume from 0 to 1. Used on the main thread. */
internal class DeviceVolumeAdapter(private val context: Context, private val emit: (String) -> Unit) : NativeAdapter, AutoCloseable {
    private val manager = context.getSystemService(AudioManager::class.java)
    private val lowest = manager.getStreamMinVolume(AudioManager.STREAM_MUSIC)
    private val steps = manager.getStreamMaxVolume(AudioManager.STREAM_MUSIC) - lowest
    private var watching = false
    private var active = true
    private var registered = false
    private var told = -1f
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = changed()
    }

    private fun volume() = ((manager.getStreamVolume(AudioManager.STREAM_MUSIC) - lowest).toFloat() / steps).also { told = it }

    // Android tells of every stream, and of changes to the same volume.
    private fun changed() {
        val before = told
        if (volume() != before) emit(JSONObject().put("type", "device-volume-changed").put("data", told).toString())
    }

    private fun update() {
        val wanted = active && watching
        if (wanted == registered) return
        registered = wanted
        if (wanted) context.registerReceiver(receiver, IntentFilter("android.media.VOLUME_CHANGED_ACTION"), Context.RECEIVER_NOT_EXPORTED)
        else context.unregisterReceiver(receiver)
    }

    fun start() {
        active = true
        update()
        if (watching) changed()
    }

    fun stop() {
        active = false
        update()
    }

    fun reset() {
        watching = false
        update()
    }

    override fun execute(requestId: Long, operation: String, payload: String, complete: NativeResultHandler) {
        try {
            when (operation) {
                "watch" -> watching = true
                "unwatch" -> watching = false
                "set" -> {
                    val value = JSONObject(payload).getDouble("value")
                    require(value in 0.0..1.0) { "Device volume must be between 0 and 1" }
                    manager.setStreamVolume(AudioManager.STREAM_MUSIC, lowest + (value * steps).roundToInt(), 0)
                }
                else -> throw IllegalArgumentException("Unknown volume operation")
            }
            update()
            complete(NativeResult.Success(volume().toString()))
        } catch (error: Exception) {
            complete(NativeResult.Failure(NativeErrorKind.UNAVAILABLE, error.message ?: "Could not use the volume", false))
        }
    }

    override fun cancel(requestId: Long) = Unit
    override fun close() = reset()
}
