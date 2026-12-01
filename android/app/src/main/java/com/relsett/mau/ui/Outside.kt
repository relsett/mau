package com.relsett.mau.ui

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import java.io.File

/**
 * What goes out of the app, always by your tap: a web page into the browser, a file to share
 * or to open in another app (through the FileProvider, `res/xml/file_paths.xml`: only the agents'
 * files and the log), a text to the clipboard.
 */
object Outside {
    /** Links a tap may open: the web and mail, nothing that starts another app by itself. */
    fun opens(url: String): Boolean = Uri.parse(url).scheme?.lowercase() in setOf("http", "https", "mailto")

    /** False when no app on the phone takes it. */
    fun open(context: Context, url: String): Boolean = start(context, Intent(Intent.ACTION_VIEW, Uri.parse(url)))

    fun share(context: Context, file: File, type: String = mime(file)) {
        val send = Intent(Intent.ACTION_SEND).apply {
            this.type = type
            putExtra(Intent.EXTRA_STREAM, uri(context, file))
            clipData = ClipData.newRawUri(file.name, uri(context, file))
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        start(context, Intent.createChooser(send, null))
    }

    fun shareText(context: Context, text: String) {
        val send = Intent(Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(Intent.EXTRA_TEXT, text)
        }
        start(context, Intent.createChooser(send, null))
    }

    /** Opens `file` in an app that shows its kind (the system's chooser says so when there is none). */
    fun openFile(context: Context, file: File) {
        val view = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri(context, file), mime(file))
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        start(context, Intent.createChooser(view, null))
    }

    fun copy(context: Context, text: String) {
        context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText("", text))
    }

    fun mime(file: File): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: when (file.extension.lowercase()) {
            "md", "markdown", "log" -> "text/plain"
            else -> "application/octet-stream"
        }

    private fun uri(context: Context, file: File): Uri = FileProvider.getUriForFile(context, "${context.packageName}.files", file)

    private fun start(context: Context, intent: Intent): Boolean = try {
        if (context !is android.app.Activity) intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        context.startActivity(intent)
        true
    } catch (e: ActivityNotFoundException) {
        false
    }
}
