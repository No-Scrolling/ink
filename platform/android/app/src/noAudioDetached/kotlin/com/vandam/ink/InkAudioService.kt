package com.vandam.ink

import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.IBinder

internal class InkAudioService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        // Also built into apps without audio, which have none of its types.
        fun session(_context: Context, _name: String, _options: Any): Nothing? = null
        fun attach(_context: Context, _change: Int) = Unit
    }
}
