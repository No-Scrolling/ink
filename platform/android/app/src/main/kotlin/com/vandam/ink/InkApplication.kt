package com.vandam.ink

import android.app.ActivityManager
import android.app.Application
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.Process

class InkApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        context = this
        // Prepare Vulkan while Android creates the activity. Receivers and services that start
        // the process in the background skip this.
        val state = ActivityManager.RunningAppProcessInfo()
        ActivityManager.getMyMemoryState(state)
        if (state.importance > ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND) return
        val cache = codeCacheDir.absolutePath
        Thread({
            // The first frame waits for this, so it runs just below the UI thread.
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_DISPLAY)
            InkNative.nativePrewarm(cache, assets)
        }, "Ink prewarm").start()
        Handler(Looper.getMainLooper()).postDelayed(InkNative::nativeDiscardPrewarm, PREWARM_LIFETIME_MS)
    }

    internal companion object {
        private const val PREWARM_LIFETIME_MS = 5_000L

        /** The application, for components that run without an activity. */
        lateinit var context: Context
            private set
    }
}
