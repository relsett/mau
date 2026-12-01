package com.relsett.mau

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Puts `-e clip <text>` on the phone's clipboard, as if copied there, for the scanner's Paste
 * code: pairs the real phone from the Mac (`scripts/phone-test-android pair`). Skipped without it.
 */
@RunWith(AndroidJUnit4::class)
class PhoneClip {
    @Test fun copy() {
        val text = InstrumentationRegistry.getArguments().getString("clip")
        assumeTrue(text != null)
        Ui.copy(text!!)
    }
}
