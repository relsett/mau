package com.relsett.mau

import android.os.LocaleList
import android.util.Log
import com.relsett.mau.core.Progress
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import java.io.Closeable
import java.io.File
import java.util.concurrent.Executors
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Job as CoJob

/**
 * Whisper large-v3 turbo on the phone, through whisper.cpp (LocalWhisper in ios/App/Voice.swift).
 * The model (874 MB, 8-bit) comes from the Mac, which fetches it from Hugging Face; the phone
 * copies it over the Mau link and keeps it in `noBackupFilesDir`. It is loaded when dictation is
 * near (about 1.5 s) and let go when the app goes to the background. On the main thread; the model
 * itself loads and runs on a thread of its own, one thing at a time.
 */
class LocalWhisper(
    /** Models live in `<dir>/<VARIANT>/`. */
    private val dir: File,
    private val prefs: Prefs,
    private val scope: CoroutineScope,
    private val engine: () -> VoiceEngine,
    /** Some take is being transcribed: the model is not let go under it. */
    private val transcribing: () -> Boolean,
    private val loader: (File) -> Model = WHISPER,
    /** MAU_WHISPER_MODEL (debug): a model file to use as it is, instead of the one from the Mac. */
    private val override: File? = null,
    private val languages: () -> List<String> = { Speech.languages(LocaleList.getDefault().let { l -> List(l.size()) { l[it] } }) },
) {
    /** What transcribes: whisper.cpp, or a stand-in. */
    interface Model : Closeable {
        /** The text and the language it was read in; null once call number `call` was stopped by `abort`. */
        fun transcribe(samples: FloatArray, language: String, threads: Int, call: Long): Pair<String, String>?
        fun abort(call: Long)
    }

    sealed interface State {
        data object NotDownloaded : State
        /** On the phone, not loaded (it loads when dictation is near: `preload`). */
        data object Downloaded : State
        /** The Mac is fetching the model from Hugging Face: bytes it has of the total. */
        data class MacFetching(val done: Long, val total: Long) : State
        /** The phone is copying it from the Mac. */
        data class Copying(val done: Long, val total: Long) : State
        data object Preparing : State
        data object Ready : State
        data class Failed(val words: Words) : State
    }

    private val _state = MutableStateFlow<State>(if (isDownloaded) State.Downloaded else State.NotDownloaded)
    val state: StateFlow<State> = _state
    private val _source = MutableStateFlow("huggingface.co/ggerganov/whisper.cpp")
    /** Where the Mac gets the model. */
    val source: StateFlow<String> = _source
    /** When the copy started and what the phone had then, for its speed. */
    var copyStarted: Pair<Long, Long>? = null
        private set
    /** How long the last load and transcriptions took (for the log). */
    var timings = ""
        private set

    private val folder get() = File(dir, VARIANT)
    private val file get() = override ?: File(folder, FILE)

    /** The copy from the Mac finished (the key) and the file is there. */
    val isDownloaded: Boolean get() = override?.exists() ?: (prefs.voiceModelReady && file.exists())

    private var model: Model? = null
    private var preparation: CoJob? = null
    /** Asked while the preparation ran: let go of the model once it is loaded, or delete it. */
    private var releaseWhenLoaded = false
    private var removeWhenPrepared = false
    /** Transcriptions waiting for the model, and running on it (it is not let go under them). */
    private var waiting = 0
    private var running = 0
    /** Let go once the takes under way are through (the app went to the background meanwhile). */
    private var releaseWhenIdle = false
    private val thread = Executors.newSingleThreadExecutor { Thread(it, "mau-whisper") }

    // `app`: the computers the model comes through (the app's backend), null without one.

    /** Loads a downloaded model when dictation is near (the field is focused, the mic pressed). */
    fun preload(app: Backend?) {
        if (engine() != VoiceEngine.LOCAL || !isDownloaded) return
        prepare(app)
    }

    /** Still loading: dictation waits for it. */
    val loading: Boolean get() = model == null && (_state.value == State.Preparing || preparation != null)

    /**
     * Downloads the model if needed and loads it. There is only ever one preparation: a second copy
     * or load of 874 MB alongside would be too much for the phone.
     */
    fun prepare(app: Backend?) {
        releaseWhenLoaded = false
        releaseWhenIdle = false
        if (preparation != null || model != null) return
        // Set at once: callers waiting on the state must not see "not downloaded" meanwhile.
        _state.value = if (isDownloaded) State.Preparing else State.MacFetching(0, SIZE)
        val p = scope.launch(start = CoroutineStart.LAZY) {
            try {
                runPreparation(app)
            } finally {
                prepared()
            }
        }
        preparation = p
        p.start()
    }

    private fun prepared() {
        preparation = null
        if (removeWhenPrepared) {
            removeWhenPrepared = false
            remove()
        } else if (releaseWhenLoaded) {
            releaseWhenLoaded = false
            unload()
        }
    }

    /**
     * Lets go of the loaded model. A load under way lets go when done; takes being transcribed
     * keep it until they are through (in the background too: holding a gigabyte there gets the
     * app stopped).
     */
    fun unload() {
        val m = model
        if (m == null) {
            if (preparation != null) releaseWhenLoaded = true
            return
        }
        if (waiting > 0 || running > 0 || transcribing()) {
            releaseWhenIdle = true
            return
        }
        release()
    }

    /** Back in front: a model the background asked to let go stays. */
    fun keep() {
        releaseWhenIdle = false
        releaseWhenLoaded = false
    }

    private fun release() {
        val m = model ?: return
        releaseWhenIdle = false
        model = null
        thread.execute { m.close() }
        if (isDownloaded) _state.value = State.Downloaded
        Log.i("mau", "whisper: unloaded")
    }

    /** Deletes the model (also a copy that stopped half way). */
    fun remove() {
        preparation?.let {
            // Files are being written, or loaded: they go once that has stopped.
            it.cancel()
            removeWhenPrepared = true
            return
        }
        model?.let { m -> thread.execute { m.close() } }
        model = null
        folder.deleteRecursively()
        prefs.voiceModelReady = false
        _state.value = State.NotDownloaded
    }

    private suspend fun runPreparation(app: Backend?) {
        try {
            val f = if (isDownloaded) {
                file
            } else {
                fetchThroughMac(app)
                prefs.voiceModelReady = true
                file
            }
            _state.value = State.Preparing
            val started = System.nanoTime()
            val m = onThread(dispose = { it.close() }) { loader(f) }
            val took = (System.nanoTime() - started) / 1e9
            timings += "load %.1f s\n".format(took)
            Log.i("mau", "whisper: loaded in %.1f s".format(took))
            model = m
            _state.value = State.Ready
        } catch (e: CancellationException) {
            _state.value = if (isDownloaded) State.Downloaded else State.NotDownloaded
            throw e
        } catch (e: Throwable) {
            // Never delete the model over a failed load: the copy resumes and checks sizes anyway.
            Log.i("mau", "whisper: ${e.javaClass.simpleName}")
            _state.value = State.Failed(Words.of(e))
        }
    }

    private suspend fun fetchThroughMac(app: Backend?) {
        if (app == null) throw VoiceException(Words.Res(R.string.error_unpaired))
        folder.mkdirs()
        // 1. The Mac gets the file (or already has it).
        // The core answers on its own thread: called off the main one, resumed on it.
        var info = withContext(Dispatchers.IO) { app.modelInfo(VARIANT) }
        while (!info.ready) {
            _source.value = info.source
            info.error?.let { throw VoiceException(Words.Res(R.string.voice_host_error, listOf(it))) }
            _state.value = State.MacFetching(info.done.toLong(), maxOf(info.total.toLong(), SIZE))
            delay(1_000)
            info = withContext(Dispatchers.IO) { app.modelInfo(VARIANT) }
        }
        _source.value = info.source
        // 2. Copy it here, resuming a partial file.
        val total = info.total.toLong()
        var base = 0L
        val start = info.files.sumOf { minOf(File(folder, safe(it.path)).length(), it.size.toLong()) }
        copyStarted = System.currentTimeMillis() to start
        _state.value = State.Copying(start, total)
        for (f in info.files) {
            val size = f.size.toLong()
            val dest = File(folder, safe(f.path))
            var have = dest.length()
            if (have > size) {
                dest.delete()
                have = 0
            }
            if (have < size) {
                dest.parentFile?.mkdirs()
                if (!dest.exists()) dest.createNewFile()
                val done = base
                // From the core's thread.
                val progress = object : Progress {
                    override fun bytes(have: ULong) {
                        _state.update { if (it is State.Copying) State.Copying(done + have.toLong(), total) else it }
                    }
                }
                val got = withContext(Dispatchers.IO) { app.fetchModelFile(VARIANT, f.path, have.toULong(), dest.path, progress) }
                if (got.toLong() != size) throw VoiceException(Words.Res(R.string.voice_incomplete, listOf(f.path)))
            }
            base += size
            _state.value = State.Copying(base, total)
        }
        copyStarted = null
    }

    /** A path the Mac named, kept inside the model's folder. */
    private fun safe(path: String): String {
        if (path.isEmpty() || path.startsWith("/") || path.split('/').any { it == ".." }) throw VoiceException(Words.Text("bad path $path"))
        return path
    }

    /** The text of a take (16 kHz mono WAV), loading the model first if needed. */
    suspend fun transcribe(app: Backend?, take: File): String {
        val samples = withContext(Dispatchers.IO) { Speech.padded(Wav.samples(take)) }
        running++
        try {
            return try {
                run(loaded(app), samples)
            } catch (e: CancellationException) {
                throw e
            } catch (e: VoiceException) {
                throw e
            } catch (e: Exception) {
                // Memory taken back, a load gone wrong: load it afresh and try once more.
                Log.i("mau", "whisper: transcription failed, reloading: ${e.javaClass.simpleName}")
                model?.let { m -> thread.execute { m.close() } }
                model = null
                run(loaded(app), samples)
            }
        } finally {
            running--
            if (releaseWhenIdle && running == 0 && waiting == 0) release()
        }
    }

    /** The loaded model, loading it if needed; a failed load gets one more go before the error reaches you. */
    private suspend fun loaded(app: Backend?): Model {
        // Only a model on the phone loads here: the download is Settings' to start (a retry
        // does not set off 874 MB). One under way is waited for.
        if (model == null && preparation == null && !isDownloaded) throw VoiceException(Words.Res(R.string.voice_download_first))
        waiting++
        try {
            prepare(app)
            var retried = false
            while (true) {
                model?.let { return it }
                when (val s = _state.value) {
                    is State.Failed -> {
                        if (retried) throw VoiceException(s.words)
                        if (preparation != null) {
                            delay(200)
                        } else {
                            retried = true
                            prepare(app)
                        }
                    }
                    State.NotDownloaded -> throw VoiceException(Words.Res(R.string.voice_download_first))
                    else -> {
                        if (preparation == null) prepare(app)
                        delay(200)
                    }
                }
            }
        } finally {
            waiting--
        }
    }

    private suspend fun run(m: Model, samples: FloatArray): String {
        val started = System.nanoTime()
        val langs = languages()
        val threads = Speech.threads(Runtime.getRuntime().availableProcessors())
        var (text, language) = whisper(m, samples, if (langs.size == 1) langs[0] else "auto", threads)
        if (langs.size > 1 && language !in langs) text = whisper(m, samples, langs[0], threads).first
        val took = (System.nanoTime() - started) / 1e9
        val seconds = samples.size.toDouble() / Speech.RATE
        timings += "decode %.1f s of audio in %.1f s\n".format(seconds, took)
        Log.i("mau", "whisper: %.1f s of audio in %.1f s, %d threads".format(seconds, took, threads))
        return Speech.clean(text)
    }

    private var calls = 0L

    /** One transcription on the model's thread, stopped when the coroutine is cancelled. */
    private suspend fun whisper(m: Model, samples: FloatArray, language: String, threads: Int): Pair<String, String> {
        val call = ++calls
        return onThread(cancel = { m.abort(call) }) { m.transcribe(samples, language, threads, call) }
            // Only a cancelled call is stopped, and its result goes nowhere.
            ?: throw CancellationException("stopped")
    }

    /**
     * `work` on the model's thread. Cancelled, `cancel` stops it under way; a result that comes
     * after all is handed to `dispose`.
     */
    private suspend fun <T> onThread(cancel: () -> Unit = {}, dispose: (T) -> Unit = {}, work: () -> T): T =
        suspendCancellableCoroutine { cont ->
            thread.execute {
                if (!cont.isActive) return@execute
                val r = runCatching(work)
                r.onSuccess { v -> cont.resume(v) { _, value, _ -> dispose(value) } }
                r.onFailure { cont.resumeWithException(it) }
            }
            cont.invokeOnCancellation { cancel() }
        }

    /** Debug (MAU_TRANSCRIBE_FILE): transcribes a WAV twice and writes the texts and timings to `report`. */
    fun debugTranscribe(wav: File, report: File) {
        scope.launch {
            val out = StringBuilder()
            for (n in 1..2) {
                val started = System.nanoTime()
                try {
                    val text = transcribe(null, wav)
                    out.append("run $n: %.1f s: %s\n".format((System.nanoTime() - started) / 1e9, text))
                } catch (e: Throwable) {
                    out.append("run $n failed: $e\n")
                }
            }
            out.append(timings)
            Log.i("mau", "whisper debug:\n$out")
            runCatching { report.writeText(out.toString()) }
        }
    }

    /** Lets everything go (a test's launch replaces it). */
    fun close() {
        preparation?.cancel()
        model?.let { m -> thread.execute { m.close() } }
        model = null
        thread.shutdown()
    }

    companion object {
        /** The variant the Mac offers Android (host/src/models.rs). */
        const val VARIANT = "ggml-large-v3-turbo-q8_0"
        const val FILE = "ggml-large-v3-turbo-q8_0.bin"
        /** Its size, for the download button and the progress before the Mac says (models.rs checks it too). */
        const val SIZE = 874_188_075L

        val WHISPER: (File) -> Model = { f ->
            val w = Whisper.load(f)
            object : Model {
                override fun transcribe(samples: FloatArray, language: String, threads: Int, call: Long) = w.transcribe(samples, language, threads, call)
                override fun abort(call: Long) = w.abort(call)
                override fun close() = w.close()
            }
        }
    }
}
