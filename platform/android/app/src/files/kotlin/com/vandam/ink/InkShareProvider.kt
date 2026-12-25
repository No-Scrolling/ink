package com.vandam.ink

import android.content.Context
import android.net.Uri
import java.io.File

/** Lends copies of the files which the user shares or opens elsewhere to the app that gets them. */
class InkShareProvider : FolderProvider() {
    override fun folder(context: Context): File = shares(context)

    companion object {
        fun shares(context: Context) = File(context.cacheDir, "ink-shares")

        /** What another app reads [file] of [shares] by. */
        fun uri(context: Context, file: File): Uri = Uri.Builder().scheme("content").authority("${context.packageName}.ink.files")
            .path(file.relativeTo(shares(context)).path).build()
    }
}
