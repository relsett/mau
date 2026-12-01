package com.relsett.mau

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.After
import org.junit.Before
import org.junit.Test
import java.io.File
import java.nio.file.Files

/** A take from the microphone to the session's text, as Dictation in Voice.swift. */
/** The level the recorder reports. */
private var meter: (Float) -> Unit = {}

@OptIn(ExperimentalCoroutinesApi::class)
class DictationTest {
    private lateinit var dir: File
    private lateinit var settings: VoiceSettings
    private val heard = mutableListOf<Pair<String, String>>()

    /** Writes a second of silence. */
    private class Mic : Recorder {
        override fun start(file: File, level: (Float) -> Unit) {
            file.writeBytes(Wav.header(32_000) + ByteArray(32_000))
            meter = level
        }
        override fun stop() {}
    }

    /** Dictation's own scope runs on the test's clock, and goes with the test. */
    private lateinit var scope: CoroutineScope

    @After fun tearDown() {
        if (::scope.isInitialized) scope.cancel()
    }

    @Before fun setUp() {
        dir = Files.createTempDirectory("takes").toFile()
        settings = VoiceSettings(Prefs(null), null)
        heard.clear()
    }

    private fun TestScope.dictation(transcriber: suspend (Dictation.Take) -> String): Dictation {
        scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        val d = Dictation(scope, dir, settings, null, recorder = ::Mic)
        d.transcriber = transcriber
        for (s in listOf("a", "b")) d.listen(s, s) { heard += s to it }
        return d
    }

    private val yes: suspend () -> Boolean = { true }

    @Test fun aTakeBecomesItsSessionsText() = runTest {
        val gate = CompletableDeferred<Unit>()
        val d = dictation { take ->
            assertTrue(take.file.length() > 44)
            assertEquals(VoiceEngine.COMPUTER, take.engine)
            // For the computer the session is on.
            assertEquals("a", take.session)
            gate.await()
            "Run the tests"
        }
        d.start(null, "a", yes)
        assertEquals(Dictation.Phase.Recording, d.state.value.phase("a"))
        assertEquals(Dictation.Phase.Idle, d.state.value.phase("b"))
        meter(0.5f)
        assertEquals(0.5f, d.levels.value.last())
        assertEquals(0f, d.levels.value.first())
        d.finish(null, "a")
        advanceUntilIdle()
        assertEquals(Dictation.Phase.Transcribing, d.state.value.phase("a"))
        // The microphone is free for another session meanwhile.
        d.start(null, "b", yes)
        assertEquals(Dictation.Phase.Recording, d.state.value.phase("b"))
        d.cancel("b")
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals(listOf("a" to "Run the tests"), heard)
        assertEquals(Dictation.Phase.Idle, d.state.value.phase("a"))
        // Its take is gone with "Keep recordings" off.
        assertEquals(emptyList<String>(), dir.list()!!.toList())
    }

    @Test fun noMicrophoneSaysWhereToAllowIt() = runTest {
        val d = dictation { _ -> "never" }
        d.start(null, "a") { false }
        val phase = d.state.value.phase("a")
        assertEquals(Dictation.Phase.Failed(Words.Res(R.string.voice_allow_microphone)), phase)
        // Retry has no take to transcribe: back to the microphone.
        d.retry(null, "a")
        assertEquals(Dictation.Phase.Idle, d.state.value.phase("a"))
    }

    @Test fun aFailureKeepsTheTakeForARetry() = runTest {
        var fail = true
        val d = dictation { _ -> if (fail) throw VoiceException(Words.Text("OpenRouter: No auth")) else "Again" }
        d.start(null, "a", yes)
        d.finish(null, "a")
        advanceUntilIdle()
        assertEquals(Dictation.Phase.Failed(Words.Text("OpenRouter: No auth")), d.state.value.phase("a"))
        assertEquals(1, dir.list()!!.size)
        fail = false
        d.retry(null, "a")
        advanceUntilIdle()
        assertEquals(listOf("a" to "Again"), heard)
    }

    @Test fun cancelDropsATakeOnItsWay() = runTest {
        val gate = CompletableDeferred<Unit>()
        val d = dictation { _ ->
            gate.await()
            "Too late"
        }
        d.start(null, "a", yes)
        d.finish(null, "a")
        advanceUntilIdle()
        d.cancel("a")
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals(emptyList<Pair<String, String>>(), heard)
        assertEquals(Dictation.Phase.Idle, d.state.value.phase("a"))
        assertEquals(emptyList<String>(), dir.list()!!.toList())
    }

    @Test fun leavingWhileRecordingDropsTheRecording() = runTest {
        val d = dictation { _ -> "never" }
        d.start(null, "a", yes)
        // Another session's screen closing does not touch it.
        d.cancelRecording("b")
        assertEquals(Dictation.Phase.Recording, d.state.value.phase("a"))
        d.cancelRecording("a")
        assertEquals(Dictation.Phase.Idle, d.state.value.phase("a"))
        assertEquals(emptyList<String>(), dir.list()!!.toList())
    }

    /** A start cancelled while the permission is asked does not record. */
    @Test fun cancelledWhileAskingForTheMicrophone() = runTest {
        val d = dictation { _ -> "never" }
        val answer = CompletableDeferred<Boolean>()
        val start = scope.async { d.start(null, "a") { answer.await() } }
        advanceUntilIdle()
        d.cancelRecording("a")
        answer.complete(true)
        start.await()
        assertFalse(d.state.value.recording)
        assertEquals(Dictation.Phase.Idle, d.state.value.phase("a"))
    }

    /** The computer says it is getting its speech model ready, then reads the take: the row shows how far, then stops. */
    @Test fun theComputerGettingReadyIsShown() = runTest {
        val gate = CompletableDeferred<Unit>()
        val reading = CompletableDeferred<Unit>()
        val d = dictation { take ->
            take.preparing(250, 1000)
            gate.await()
            take.transcribing()
            reading.await()
            "Ready"
        }
        d.start(null, "a", yes)
        d.finish(null, "a")
        advanceUntilIdle()
        assertEquals(Dictation.Phase.Transcribing, d.state.value.phase("a"))
        assertEquals(mapOf("a" to 0.25f), d.state.value.preparing)
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals(emptyMap<String, Float>(), d.state.value.preparing)
        reading.complete(Unit)
        advanceUntilIdle()
        assertEquals(listOf("a" to "Ready"), heard)
    }

    /** A computer too old to transcribe: said so, with the take kept for a retry. */
    @Test fun anOldComputerIsToldToUpdate() = runTest {
        val d = dictation { _ -> throw com.relsett.mau.core.MauException.Outdated() }
        d.start(null, "a", yes)
        d.finish(null, "a")
        advanceUntilIdle()
        val phase = d.state.value.phase("a") as Dictation.Phase.Failed
        assertTrue(phase.words is Words.Error && (phase.words as Words.Error).error is com.relsett.mau.core.MauException.Outdated)
        assertEquals(1, dir.list()!!.size)
    }

    /** An engine from before (Whisper on the phone) is the computer now. */
    @Test fun whisperOnThePhoneBecomesTheComputer() {
        val prefs = Prefs(null)
        prefs.voiceEngine = "local"
        assertEquals(VoiceEngine.COMPUTER, VoiceSettings(prefs, null).engine.value)
        assertEquals(VoiceEngine.COMPUTER, VoiceSettings(Prefs(null), null).engine.value)
        prefs.voiceEngine = "openRouter"
        assertEquals(VoiceEngine.OPEN_ROUTER, VoiceSettings(prefs, null).engine.value)
    }

    @Test fun takesGoSideBySide() = runTest {
        settings.agreeToOpenRouter()
        var running = 0
        var most = 0
        val gate = CompletableDeferred<Unit>()
        val d = dictation { take ->
            assertEquals(VoiceEngine.OPEN_ROUTER, take.engine)
            running++
            most = maxOf(most, running)
            gate.await()
            running--
            "ok"
        }
        d.start(null, "a", yes)
        d.finish(null, "a")
        d.start(null, "b", yes)
        d.finish(null, "b")
        advanceUntilIdle()
        assertEquals(2, most)
        gate.complete(Unit)
        advanceUntilIdle()
        assertEquals(setOf("a" to "ok", "b" to "ok"), heard.toSet())
    }

    @Test fun textForAClosedSessionWithNoAppIsDropped() = runTest {
        val d = dictation { _ -> "Nobody hears" }
        d.stopListening("a", "a")
        d.start(null, "a", yes)
        d.finish(null, "a")
        advanceUntilIdle()
        assertEquals(emptyList<Pair<String, String>>(), heard)
        assertNull(d.takeDraft("a"))
    }

    @Test fun aTakeLeftByAnEarlierRunCanBeTranscribed() = runTest {
        val old = File(dir, "dictation-old.wav").apply { writeBytes(ByteArray(100)); setLastModified(System.currentTimeMillis() - 2 * 86_400_000L) }
        val small = File(dir, "dictation-small.wav").apply { writeBytes(ByteArray(100)) }
        val left = File(dir, "dictation-left.wav").apply { writeBytes(Wav.header(16_000) + ByteArray(16_000)) }
        val d = dictation { take ->
            assertEquals(left, take.file)
            "Left over"
        }
        assertFalse("a day later it goes", old.exists())
        assertEquals(left, d.state.value.leftover)
        d.recover(null, "a")
        advanceUntilIdle()
        assertEquals(listOf("a" to "Left over"), heard)
        assertNull(d.state.value.leftover)
        assertTrue(small.exists())
    }

    @Test fun aFakeDictationNeedsNoMicrophone() = runTest {
        scope = CoroutineScope(SupervisorJob() + StandardTestDispatcher(testScheduler))
        val d = Dictation(scope, dir, settings, null, recorder = { error("no microphone") }, fake = Dictation.Fake.parse("Hello|0.5|1"))
        d.listen("a", "a") { heard += "a" to it }
        d.start(null, "a") { error("not asked") }
        assertEquals(Dictation.Phase.Recording, d.state.value.phase("a"))
        d.finish(null, "a")
        // The computer first gets its model ready (a second), then reads it.
        testScheduler.advanceTimeBy(500)
        testScheduler.runCurrent()
        assertTrue(d.state.value.preparing.containsKey("a"))
        advanceUntilIdle()
        assertEquals(listOf("a" to "Hello"), heard)
        assertEquals(Dictation.Fake("x", 3.0), Dictation.Fake.parse("x"))
        assertEquals(Dictation.Fake("x", 1.0, 2.0), Dictation.Fake.parse("x|1|2"))
        assertNull(Dictation.Fake.parse(""))
    }

    @Test fun spokenTextFollowsWhatWasTyped() {
        assertEquals("Hi", Dictation.append("Hi", ""))
        assertEquals("Look at it and fix it", Dictation.append("fix it", "Look at it and"))
        assertEquals("Look:\nfix it", Dictation.append("fix it", "Look:\n"))
        assertEquals("a b", Dictation.append("b", "a "))
    }
}
