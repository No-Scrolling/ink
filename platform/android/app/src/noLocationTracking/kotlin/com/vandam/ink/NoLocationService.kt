package com.vandam.ink

import android.app.Activity
import android.content.Context
import org.json.JSONObject

/** Stands in for the service of apps which never track. */
internal object InkLocationService {
    fun start(_activity: Activity, _id: Long, _options: JSONObject, _complete: NativeResultHandler): Unit =
        error("Location tracking is not included in this app")

    fun cancel(_id: Long) = Unit

    fun stop(_context: Context) = Unit

    fun status(_context: Context): JSONObject =
        JSONObject().put("running", false).put("fix", JSONObject.NULL).put("error", JSONObject.NULL)
}
