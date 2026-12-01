package com.relsett.mau

import android.util.Log
import com.relsett.mau.core.Mau
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import java.io.File
import java.security.MessageDigest

/**
 * Pictures on the computer that the agent's messages point at (absolute paths), fetched when shown
 * and kept in the app's cache (ios/App/RemoteImages.swift). A file the agent may have redrawn is
 * fetched again once per launch.
 */
object RemoteImages {
    /** Where the copies are: set at launch (the app's cache folder); null in unit tests. */
    var dir: File? = null

    private val pattern = Regex(
        "(?<![\\w.~])(/[^\\s`'\"()<>\\[\\]{}|*]+?\\.(?:png|jpe?g|gif|webp|heic))(?=$|[\\s`'\"()<>\\[\\],.;:!?*])",
        RegexOption.IGNORE_CASE,
    )
    private val found = HashMap<String, List<String>>()
    private val fresh = HashSet<String>()
    private val inFlight = HashMap<String, CompletableDeferred<File?>>()

    /** How many pictures of a message are fetched without asking. */
    const val AUTOMATIC = 8

    /** Picture paths in a message, in order, without repeats. */
    fun paths(text: String): List<String> = synchronized(found) {
        found[text]?.let { return it }
        val out = mutableListOf<String>()
        for (m in pattern.findAll(text)) {
            val p = m.groupValues[1]
            if (p !in out) out += p
        }
        if (found.size > 2000) found.clear()
        found[text] = out
        out
    }

    /** Whether the picture at `index` comes from the computer: one of the first few, or asked for. */
    fun fetches(index: Int, path: String, asked: Set<String>): Boolean = index < AUTOMATIC || path in asked

    /** One path on two computers is two pictures: another computer's path is keyed with it. */
    private fun key(path: String, host: String?) = host?.let { "$it:$path" } ?: path

    private fun file(path: String, host: String?): File? {
        val dir = dir ?: return null
        val hash = MessageDigest.getInstance("SHA-256").digest(key(path, host).toByteArray()).take(12).joinToString("") { "%02x".format(it) }
        return File(dir, "$hash.${path.substringAfterLast('.').lowercase()}")
    }

    /** The copy here, if there is one. */
    fun cachedFile(path: String, host: String? = null): File? = file(path, host)?.takeIf { it.exists() }

    /**
     * The picture as a file here: fetched from the computer once per launch (the agent may have
     * redrawn it), else the copy from before. On the main thread.
     */
    suspend fun load(path: String, host: String?, mau: Mau?): File? {
        val key = key(path, host)
        if (mau == null || key in fresh) return cachedFile(path, host)
        inFlight[key]?.let { return it.await() }
        val dest = file(path, host) ?: return null
        val done = CompletableDeferred<File?>()
        inFlight[key] = done
        val tmp = File(dest.path + ".part")
        // To its end even if the row that asked scrolls away: others may wait for the same picture.
        return withContext(NonCancellable) {
            try {
                dest.parentFile?.mkdirs()
                tmp.delete()
                withContext(kotlinx.coroutines.Dispatchers.IO) { mau.fetchImage(path, tmp.path) }
                dest.delete()
                if (!tmp.renameTo(dest)) throw java.io.IOException("not moved")
                fresh += key
            } catch (e: Exception) {
                Log.i("mau", "image not fetched: ${e.javaClass.simpleName}")
                tmp.delete()
            }
            val out = cachedFile(path, host)
            inFlight.remove(key)
            done.complete(out)
            out
        }
    }
}
