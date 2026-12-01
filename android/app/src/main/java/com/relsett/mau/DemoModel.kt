package com.relsett.mau

import com.relsett.mau.core.MauException
import com.relsett.mau.core.ModelFile
import com.relsett.mau.core.ModelInfo
import com.relsett.mau.core.Progress
import kotlinx.coroutines.delay
import java.io.File
import java.io.RandomAccessFile

/**
 * The demo's computer and the speech model. As on iOS it cannot be reached, unless a UI test asks
 * for MAU_DEMO_MODEL=1: then it fetches the model for two seconds and hands over a small stand-in,
 * which "transcribes" every take to the fake dictation's text.
 */
object DemoModel {
    @Volatile var enabled = false
        set(on) {
            field = on
            asked = null
        }
    /** The stand-in's size: a copy with a few steps of progress. */
    const val SIZE = 2_000_000L
    @Volatile private var asked: Long? = null

    suspend fun info(name: String): ModelInfo {
        if (!enabled) throw MauException.Unreachable()
        if (name != LocalWhisper.VARIANT) throw MauException.Rejected("unknown model $name")
        val first = asked ?: System.currentTimeMillis().also { asked = it }
        val done = ((System.currentTimeMillis() - first) * SIZE / 2_000).coerceAtMost(SIZE)
        return ModelInfo(
            "huggingface.co/ggerganov/whisper.cpp", done >= SIZE,
            listOf(ModelFile(LocalWhisper.FILE, SIZE.toULong())), done.toULong(), SIZE.toULong(), null,
        )
    }

    suspend fun fetch(name: String, path: String, offset: ULong, dest: String, progress: Progress): ULong {
        info(name)
        RandomAccessFile(File(dest), "rw").use { f ->
            var have = offset.toLong()
            f.seek(have)
            val chunk = ByteArray(200_000)
            while (have < SIZE) {
                delay(100)
                val n = minOf(chunk.size.toLong(), SIZE - have).toInt()
                f.write(chunk, 0, n)
                have += n
                progress.bytes(have.toULong())
            }
        }
        return SIZE.toULong()
    }

    /** The model "loaded": every take is `text`. */
    class Stand(private val text: String) : LocalWhisper.Model {
        override fun transcribe(samples: FloatArray, language: String, threads: Int, call: Long) = text to language
        override fun abort(call: Long) {}
        override fun close() {}
    }
}
