package com.relsett.mau

import androidx.test.platform.app.InstrumentationRegistry
import java.io.File

/**
 * Screenshots for a look at a run: on the phone in the app's external files
 * (`adb pull /sdcard/Android/data/com.relsett.mau/files/shots`), only when the run asks
 * (`-e shots 1`).
 */
object Shots {
    fun take(name: String) {
        val args = InstrumentationRegistry.getArguments()
        if (args.getString("shots") != "1") return
        val i = InstrumentationRegistry.getInstrumentation()
        i.waitForIdleSync()
        Thread.sleep(400)
        val bitmap = i.uiAutomation.takeScreenshot() ?: return
        val dir = File(i.targetContext.getExternalFilesDir(null), "shots").apply { mkdirs() }
        File(dir, "$name.png").outputStream().use { bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
    }
}
