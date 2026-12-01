package com.relsett.mau

import com.relsett.mau.core.MauException
import com.relsett.mau.core.ModelFile
import com.relsett.mau.core.ModelInfo
import com.relsett.mau.core.Progress
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import java.io.File
import java.io.RandomAccessFile
import java.lang.reflect.Proxy
import java.nio.file.Files
import java.util.concurrent.Executors

/** The speech model from the Mac, and Whisper on the phone with a stand-in model. */
@OptIn(ExperimentalCoroutinesApi::class)
class LocalWhisperTest {
    private val main = Executors.newSingleThreadExecutor().asCoroutineDispatcher()
    private val scope = CoroutineScope(SupervisorJob() + main)
    private lateinit var dir: File
    private val prefs = VoicePrefs.InMemory()

    /** The computer: only what the model needs of it. */
    private class Mac(
        val info: suspend (String) -> ModelInfo,
        val fetch: suspend (path: String, offset: ULong, dest: String, progress: Progress) -> ULong = { _, _, _, _ -> 0u },
    ) : Backend by nothing() {
        override suspend fun modelInfo(name: String) = info(name)
        override suspend fun fetchModelFile(name: String, path: String, offset: ULong, dest: String, progress: Progress) = fetch(path, offset, dest, progress)
    }

    /** Transcribes to what it is told, saying which language it was asked for. */
    private class Stand(var detected: String = "en", var text: String = " Run the tests. ") : LocalWhisper.Model {
        val asked = mutableListOf<String>()
        var closed = false
        override fun transcribe(samples: FloatArray, language: String, threads: Int, call: Long): Pair<String, String> {
            asked += language
            return text to (if (language == "auto") detected else language)
        }
        override fun abort(call: Long) {}
        override fun close() {
            closed = true
        }
    }

    @Before fun setUp() {
        dir = Files.createTempDirectory("models").toFile()
    }

    @After fun tearDown() {
        scope.cancel()
        main.close()
    }

    private fun whisper(stand: Stand = Stand(), languages: List<String> = listOf("en"), override: File? = null) =
        LocalWhisper(dir, prefs, scope, { VoiceEngine.LOCAL }, { false }, loader = { stand }, override = override, languages = { languages })

    private fun <T> onMain(block: suspend CoroutineScope.() -> T): T = runBlocking { withTimeout(20_000) { withContext(main, block) } }

    private suspend fun LocalWhisper.settled(): LocalWhisper.State =
        state.first { it is LocalWhisper.State.Ready || it is LocalWhisper.State.Failed || it == LocalWhisper.State.NotDownloaded }

    private val size = 1_000L
    private val file get() = File(dir, "${LocalWhisper.VARIANT}/${LocalWhisper.FILE}")

    private fun info(ready: Boolean, done: Long, error: String? = null) = ModelInfo(
        "huggingface.co/ggerganov/whisper.cpp", ready, listOf(ModelFile(LocalWhisper.FILE, size.toULong())), done.toULong(), size.toULong(), error,
    )

    /** Copies what is missing from `offset` on, the bytes counting up from 0. */
    private val copy: suspend (String, ULong, String, Progress) -> ULong = { path, offset, dest, progress ->
        assertEquals(LocalWhisper.FILE, path)
        RandomAccessFile(dest, "rw").use { f ->
            for (i in offset.toLong() until size) {
                f.seek(i)
                f.write(i.toInt() and 0xff)
            }
        }
        progress.bytes(size.toULong())
        // Long enough for the screen to see it.
        delay(50)
        size.toULong()
    }

    @Test fun theMacFetchesThenThePhoneCopies() = onMain {
        var asked = 0
        val seen = mutableListOf<LocalWhisper.State>()
        val w = whisper()
        val watching = launch { w.state.collect { seen += it } }
        w.prepare(Mac({ name ->
            assertEquals("ggml-large-v3-turbo-q8_0", name)
            asked++
            info(ready = asked > 1, done = if (asked > 1) size else 400)
        }, copy))
        assertEquals(LocalWhisper.State.Ready, w.settled())
        watching.cancel()
        // Before the Mac says, the bar is against the real model's size.
        assertTrue(seen.toString(), LocalWhisper.State.MacFetching(0, LocalWhisper.SIZE) in seen)
        assertTrue(seen.toString(), LocalWhisper.State.MacFetching(400, LocalWhisper.SIZE) in seen)
        assertTrue(seen.toString(), seen.any { it is LocalWhisper.State.Copying })
        assertTrue(seen.toString(), LocalWhisper.State.Preparing in seen)
        assertEquals(size, file.length())
        assertTrue(w.isDownloaded)
        assertEquals("huggingface.co/ggerganov/whisper.cpp", w.source.value)
    }

    @Test fun aCopyCutShortResumes() = onMain {
        file.parentFile!!.mkdirs()
        file.writeBytes(ByteArray(300) { it.toByte() })
        var from = -1L
        val w = whisper()
        w.prepare(Mac({ info(true, size) }) { path, offset, dest, progress ->
            from = offset.toLong()
            copy(path, offset, dest, progress)
        })
        assertEquals(LocalWhisper.State.Ready, w.settled())
        assertEquals(300L, from)
        assertEquals((size - 1).toInt() and 0xff, file.readBytes().last().toInt() and 0xff)
    }

    @Test fun anOlderHostSaysToUpdateMau() = onMain {
        val w = whisper()
        w.prepare(Mac({ name -> throw MauException.Rejected("unknown model $name") }))
        assertEquals(LocalWhisper.State.Failed(Words.Res(R.string.voice_update_host)), w.settled())
        assertFalse(w.isDownloaded)
    }

    @Test fun theMacsFailureIsSaid() = onMain {
        val w = whisper()
        w.prepare(Mac({ info(false, 10, "ggml-large-v3-turbo-q8_0.bin did not match its pinned SHA-256") }))
        assertEquals(
            LocalWhisper.State.Failed(Words.Res(R.string.voice_host_error, listOf("ggml-large-v3-turbo-q8_0.bin did not match its pinned SHA-256"))),
            w.settled(),
        )
    }

    @Test fun withoutAComputer() = onMain {
        val w = whisper()
        w.prepare(null)
        assertEquals(LocalWhisper.State.Failed(Words.Res(R.string.voice_connect_first)), w.settled())
    }

    @Test fun aPathOutsideTheModelsFolderIsRefused() = onMain {
        val w = whisper()
        w.prepare(Mac({ ModelInfo("x", true, listOf(ModelFile("../evil.bin", 10u)), 10u, 10u, null) }, copy))
        assertEquals(LocalWhisper.State.Failed(Words.Text("bad path ../evil.bin")), w.settled())
        assertFalse(File(dir, "evil.bin").exists())
    }

    @Test fun removedAndLetGo() = onMain {
        val stand = Stand()
        val w = whisper(stand)
        w.prepare(Mac({ info(true, size) }, copy))
        assertEquals(LocalWhisper.State.Ready, w.settled())
        w.unload()
        assertEquals(LocalWhisper.State.Downloaded, w.state.value)
        w.preload(null)
        assertEquals(LocalWhisper.State.Ready, w.state.first { it == LocalWhisper.State.Ready })
        w.remove()
        assertEquals(LocalWhisper.State.NotDownloaded, w.state.value)
        assertFalse(file.exists())
        assertFalse(w.isDownloaded)
    }

    private fun take(): File = File.createTempFile("take", ".wav").apply {
        writeBytes(Wav.header(3_200) + ByteArray(3_200))
        deleteOnExit()
    }

    @Test fun oneLanguageIsSet() = onMain {
        val model = File.createTempFile("model", ".bin")
        val stand = Stand()
        val w = whisper(stand, listOf("ru"), override = model)
        assertEquals("Run the tests.", w.transcribe(null, take()))
        assertEquals(listOf("ru"), stand.asked)
    }

    /** With more than one, Whisper tells which; one outside them is read in the first. */
    @Test fun severalLanguagesAreDetected() = onMain {
        val model = File.createTempFile("model", ".bin")
        val stand = Stand(detected = "en")
        val w = whisper(stand, listOf("ru", "en"), override = model)
        w.transcribe(null, take())
        assertEquals(listOf("auto"), stand.asked)
        stand.detected = "de"
        stand.asked.clear()
        w.transcribe(null, take())
        assertEquals(listOf("auto", "ru"), stand.asked)
    }

    @Test fun noModelNoTranscription() = onMain {
        val w = whisper()
        try {
            w.transcribe(null, take())
            throw AssertionError("transcribed")
        } catch (e: VoiceException) {
            assertEquals(Words.Res(R.string.voice_download_first), e.words)
        }
        // And nothing was set off to fetch it.
        assertEquals(LocalWhisper.State.NotDownloaded, w.state.value)
    }

    /** A stopped call returns nothing; a failure is said, and is not taken for a stop. */
    @Test fun aStopIsForItsOwnCallOnly() = onMain {
        val model = File.createTempFile("model", ".bin")
        var stopped = -1L
        val failing = object : LocalWhisper.Model {
            var fail = true
            override fun transcribe(samples: FloatArray, language: String, threads: Int, call: Long): Pair<String, String>? {
                if (stopped == call) return null
                if (fail) throw IllegalStateException("whisper.cpp failed")
                return "ok" to language
            }
            override fun abort(call: Long) {
                stopped = call
            }
            override fun close() {}
        }
        val w = LocalWhisper(dir, prefs, scope, { VoiceEngine.LOCAL }, { false }, loader = { failing }, override = model, languages = { listOf("en") })
        // It fails twice (a reload and one more go): the error, not a cancellation.
        try {
            w.transcribe(null, take())
            throw AssertionError("transcribed")
        } catch (e: IllegalStateException) {
            assertEquals("whisper.cpp failed", e.message)
        }
        failing.fail = false
        assertEquals("ok", w.transcribe(null, take()))
    }

    companion object {
        /** A backend whose every method fails: the tests override what they use. */
        fun nothing(): Backend = Proxy.newProxyInstance(Backend::class.java.classLoader, arrayOf(Backend::class.java)) { _, m, _ ->
            throw UnsupportedOperationException(m.name)
        } as Backend
    }
}
