package com.relsett.mau

import android.content.ContentResolver
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.provider.OpenableColumns
import com.relsett.mau.core.maxUploadBytes
import java.io.File
import java.util.UUID

/**
 * Photos and files you attach (ios/App/Uploads.swift): kept on the phone (to show in the chat)
 * and sent to the computer, which saves them under ~/.config/mau/uploads and the message names
 * the path for the agent. Until the computer has them they wait in `pending` (a failed message's
 * Retry needs them); delivered, they move to `sent`, where they only serve to show the chat.
 */
object Uploads {
    /** Where they live: set at launch (out of backups); null in unit tests. */
    var root: File? = null

    private val pending get() = root?.let { File(it, "pending") }
    private val sent get() = root?.let { File(it, "sent") }

    /** The file of an attachment, wherever it is now. */
    fun file(name: String): File? {
        val waiting = pending?.let { File(it, name) } ?: return null
        return if (waiting.exists()) waiting else sent?.let { File(it, name) }
    }

    /** A JPEG of at most 2048 px on the long side; returns its file name. Off the main thread. */
    fun savePhoto(resolver: ContentResolver, uri: Uri): String? = runCatching {
        val source = ImageDecoder.createSource(resolver, uri)
        val bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            val longest = maxOf(info.size.width, info.size.height)
            if (longest > 2048) {
                val scale = 2048.0 / longest
                decoder.setTargetSize((info.size.width * scale).toInt(), (info.size.height * scale).toInt())
            }
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
        }
        saveBitmap(bitmap)
    }.getOrNull()

    /** As a JPEG under a new name. */
    fun saveBitmap(bitmap: Bitmap): String? {
        val dir = pending ?: return null
        dir.mkdirs()
        val name = UUID.randomUUID().toString().replace("-", "").take(12) + ".jpg"
        return runCatching {
            File(dir, name).outputStream().use { bitmap.compress(Bitmap.CompressFormat.JPEG, 82, it) }
            name
        }.getOrNull()
    }

    /** It is larger than the computer takes. */
    class TooLarge(val name: String) : Exception(name)

    /** The biggest file the computer takes, in MB. */
    val maxMB: Long get() = (maxUploadBytes() shr 20).toLong()

    /**
     * A file picked in the documents picker, copied in as "<id>_<its name>". Refused before
     * copying if the computer would not take it.
     */
    fun saveFile(resolver: ContentResolver, uri: Uri): String {
        val dir = pending ?: throw IllegalStateException("no folder")
        var display = "file"
        var size = -1L
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                c.getString(0)?.let { display = it }
                if (!c.isNull(1)) size = c.getLong(1)
            }
        }
        if (size >= 0 && size.toULong() > maxUploadBytes()) throw TooLarge(display)
        dir.mkdirs()
        val name = UUID.randomUUID().toString().take(6) + "_" + display.replace(' ', '_').replace('/', '_')
        val dest = File(dir, name)
        resolver.openInputStream(uri)?.use { input -> dest.outputStream().use { input.copyTo(it) } } ?: throw IllegalStateException(display)
        if (dest.length().toULong() > maxUploadBytes()) {
            dest.delete()
            throw TooLarge(display)
        }
        return name
    }

    /** The computer has them: they move to `sent`, to show in the chat. */
    fun delivered(names: List<String>) {
        val from = pending ?: return
        val to = sent ?: return
        to.mkdirs()
        for (n in names) {
            val f = File(from, n)
            if (f.exists()) {
                File(to, n).delete()
                f.renameTo(File(to, n))
            }
        }
    }

    /** Deletes waiting files no unsent message holds (a failed message deleted, a photo picked and never sent), once they are a day old. */
    fun prune(keeping: Set<String>, now: Long = System.currentTimeMillis()) {
        for (f in pending?.listFiles() ?: emptyArray()) {
            if (f.name !in keeping && now - f.lastModified() > 86_400_000) f.delete()
        }
    }

    /** Every attachment kept here (the computer forgotten). */
    fun removeAll() {
        pending?.deleteRecursively()
        sent?.deleteRecursively()
    }

    fun isImage(name: String): Boolean = name.substringAfterLast('.', "").lowercase() in setOf("jpg", "jpeg", "png", "heic", "gif", "webp")

    /** The name to show: the file's own, without our prefix. */
    fun display(name: String): String {
        val i = name.indexOf('_')
        return if (i == 6) name.substring(7) else name
    }

    private val path = Regex("\\S*/\\.config/mau/uploads/([A-Za-z0-9._-]+)")
    private val imageMark = Regex("\\[Image #\\d+\\]")

    /** The text with upload paths and Claude's "[Image #1]" marks taken out, and the computer's file names it mentioned. */
    fun strip(text: String): Pair<String, List<String>> {
        val files = path.findAll(text).map { it.groupValues[1] }.toList()
        return text.replace(path, "").replace(imageMark, "").trim() to files
    }

    /** A small decoded copy of an attachment for a tile. */
    fun thumbnail(name: String, px: Int): Bitmap? {
        val f = file(name) ?: return null
        if (!f.exists()) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(f.path, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= px) sample *= 2
        return BitmapFactory.decodeFile(f.path, BitmapFactory.Options().apply { inSampleSize = sample })
    }
}
