package com.relsett.mau

import org.junit.Assert.assertEquals
import org.junit.Test

/** What Whisper makes up on silence, dropped from OpenRouter's text too (the computer drops its own). */
class SpeechTest {
    @Test fun whatWhisperInventsOnSilenceGoes() {
        assertEquals("", Speech.clean(" Продолжение следует... "))
        assertEquals("", Speech.clean("Thank you for watching!"))
        assertEquals("", Speech.clean("you"))
        assertEquals("Run the tests.", Speech.clean("  Run the tests.\n"))
        assertEquals("Thank you for watching the build", Speech.clean("Thank you for watching the build"))
    }
}
