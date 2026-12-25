package com.vandam.ink

import android.content.Context
import android.os.Binder
import android.os.Process
import java.io.File

/** Lends ringtones to LightOS. */
class InkLightFileProvider : FolderProvider() {
    override fun folder(context: Context): File {
        val uid = Binder.getCallingUid()
        if (uid != Process.SYSTEM_UID && uid != Process.myUid()
            && context.packageManager.getPackagesForUid(uid)?.contains(BuildConfig.INK_LIGHT_SERVER_PACKAGE) != true) {
            throw SecurityException("Shared Light files are available only to the configured LightOS host")
        }
        return File(context.filesDir, "shared")
    }
}
