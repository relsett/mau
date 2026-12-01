package com.relsett.mau

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test
import java.util.Locale

/** How Whisper runs on the phone: the encoder's window, threads, languages, the CPU's build. */
class SpeechTest {
    private fun ctx(seconds: Double) = Speech.audioCtx((seconds * Speech.RATE).toInt())

    @Test fun theWindowFitsTheTakeButNeverBelow512() {
        assertEquals(512, ctx(0.0))
        assertEquals(512, ctx(3.0))
        // 8.81 s: 441 frames and the margin is still under the floor (shorter loops the model).
        assertEquals(512, ctx(8.81))
        assertEquals(564, ctx(10.0))
        assertEquals(1464, ctx(28.0))
        // Whisper's whole window at 30 s and beyond.
        assertEquals(1500, ctx(30.0))
        assertEquals(1500, ctx(120.0))
        // A part of a frame counts as a frame.
        assertEquals(565, Speech.audioCtx(10 * Speech.RATE + 1))
    }

    @Test fun sixThreadsOnAnEightCorePhone() {
        assertEquals(6, Speech.threads(8))
        assertEquals(6, Speech.threads(12))
        assertEquals(4, Speech.threads(6))
        assertEquals(2, Speech.threads(4))
        assertEquals(1, Speech.threads(2))
        assertEquals(1, Speech.threads(1))
    }

    @Test fun aShortTakeIsPaddedWithSilence() {
        val half = FloatArray(Speech.RATE / 2) { 0.5f }
        val padded = Speech.padded(half)
        assertEquals(2 * Speech.RATE, padded.size)
        assertEquals(0.5f, padded[0])
        assertEquals(0f, padded.last())
        val long = FloatArray(3 * Speech.RATE)
        assertEquals(long.size, Speech.padded(long).size)
    }

    @Test fun thePhonesLanguagesAsWhisperCodes() {
        assertEquals(listOf("ru", "en"), Speech.languages(listOf(Locale.forLanguageTag("ru-RU"), Locale.US, Locale.UK)))
        // Java's old codes, and a language Whisper does not know.
        assertEquals(listOf("he", "id"), Speech.languages(listOf(Locale.forLanguageTag("iw"), Locale.forLanguageTag("in"), Locale.forLanguageTag("xx"))))
        assertEquals(listOf("no"), Speech.languages(listOf(Locale.forLanguageTag("nb-NO"))))
        assertEquals(listOf("en"), Speech.languages(emptyList()))
        assertEquals(listOf("en"), Speech.languages(listOf(Locale.forLanguageTag("xx"))))
    }

    @Test fun whatWhisperInventsOnSilenceGoes() {
        assertEquals("", Speech.clean(" Продолжение следует... "))
        assertEquals("", Speech.clean("Thank you for watching!"))
        assertEquals("", Speech.clean("you"))
        assertEquals("Run the tests.", Speech.clean("  Run the tests.\n"))
        assertEquals("Thank you for watching the build", Speech.clean("Thank you for watching the build"))
    }

    @Test fun theBuildEveryCoreCanRun() {
        // Xiaomi 17 Pro Max (SM8850): the int8 matrix build.
        val sm8850 = "Features\t: fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics fphp asimdhp cpuid asimdrdm jscvt fcma lrcpc dcpop sha3 sm3 sm4 asimddp sha512 asimdfhm dit uscat ilrcpc flagm sb paca pacg dcpodp flagm2 frint i8mm bf16"
        assertEquals(WhisperTier.I8MM, WhisperTier.of(WhisperTier.features(sm8850)))
        // The emulator on an M-series Mac: SVE's i8mm, not NEON's.
        val emulator = "Features\t: fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics fphp asimdhp cpuid asimdrdm jscvt fcma lrcpc dcpop sha3 asimddp sha512 asimdfhm dit uscat ilrcpc flagm sb paca pacg dcpodp sve2 flagm2 frint svei8mm svebf16 bf16"
        assertEquals(WhisperTier.DOTPROD, WhisperTier.of(WhisperTier.features(emulator)))
        // Cortex-A53.
        assertEquals(WhisperTier.BASE, WhisperTier.of(WhisperTier.features("Features\t: fp asimd evtstrm aes pmull sha1 sha2 crc32")))
        assertEquals(WhisperTier.BASE, WhisperTier.of(WhisperTier.features("")))
        // A core without i8mm holds every core back: the build may run on any of them.
        val mixed = "processor\t: 0\nFeatures\t: fp asimd fphp asimdhp asimddp i8mm\n\nprocessor\t: 1\nFeatures\t: fp asimd fphp asimdhp asimddp\n"
        assertEquals(setOf("fp", "asimd", "fphp", "asimdhp", "asimddp"), WhisperTier.features(mixed))
        assertEquals(WhisperTier.DOTPROD, WhisperTier.of(WhisperTier.features(mixed)))
        assertArrayEquals(arrayOf("mauwhisper_i8mm", "mauwhisper_dotprod", "mauwhisper_base"), WhisperTier.entries.map { it.library }.toTypedArray())
    }
}
