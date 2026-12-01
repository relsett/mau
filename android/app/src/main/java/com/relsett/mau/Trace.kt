package com.relsett.mau

import android.content.Context
import android.os.Debug
import android.os.Handler
import android.os.Looper
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Debug tooling (ios/App/Trace.swift): with MAU_TRACE=1 (debug builds), timed events, what the
 * app costs and the main thread going silent go to files/trace.txt, written about once a second.
 * Read it with `adb exec-out run-as com.relsett.mau cat files/trace.txt`.
 */
object Trace {
    @Volatile private var file: File? = null
    private val pending = StringBuilder()
    private val writer = Executors.newSingleThreadScheduledExecutor { Thread(it, "trace").apply { isDaemon = true } }
    @Volatile private var mainSeen = System.currentTimeMillis()

    val on: Boolean get() = file != null

    /** Starts the trace over for this launch. */
    fun start(context: Context, on: Boolean) {
        if (!on || file != null) return
        val f = File(context.filesDir, "trace.txt")
        f.delete()
        file = f
        val main = Handler(Looper.getMainLooper())
        writer.scheduleWithFixedDelay({ beat(main) }, 1, 1, TimeUnit.SECONDS)
    }

    /** One timed line. */
    fun event(text: String) {
        if (file == null) return
        val line = "${stamp("HH:mm:ss.SSS")} $text\n"
        synchronized(pending) { pending.append(line) }
    }

    /** Once a second: memory, and a line when the main thread has not answered for a while (a hang). */
    private fun beat(main: Handler) {
        val lag = System.currentTimeMillis() - mainSeen
        val rt = Runtime.getRuntime()
        val mb = (rt.totalMemory() - rt.freeMemory()) / 1_048_576 + Debug.getNativeHeapAllocatedSize() / 1_048_576
        synchronized(pending) {
            pending.append("${stamp("HH:mm:ss")} res mem=${mb}MB\n")
            if (lag > 1500) pending.append("${stamp("HH:mm:ss.SSS")} main thread silent for ${(lag - 1000) / 1000} s\n")
        }
        main.post { mainSeen = System.currentTimeMillis() }
        flush()
    }

    private fun flush() {
        val f = file ?: return
        val text = synchronized(pending) { pending.toString().also { pending.setLength(0) } }
        if (text.isNotEmpty()) runCatching { f.appendText(text) }
    }

    private fun stamp(pattern: String) = SimpleDateFormat(pattern, Locale.US).format(Date())
}
