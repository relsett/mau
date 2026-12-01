package com.relsett.mau

import android.content.Context
import android.content.SharedPreferences
import android.util.Log
import com.relsett.mau.core.MauException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.runInterruptible
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.util.Base64
import java.util.UUID
import kotlin.math.abs
import kotlin.math.sin
import kotlinx.coroutines.Job as CoJob

// Dictation (ios/App/Voice.swift): record a take, turn it into text with Whisper on the phone
// (whisper.cpp, LocalWhisper.kt) or OpenRouter with your key, and hand the text to the session.

enum class VoiceEngine(val raw: String) {
    /** Whisper large-v3 turbo on the phone (whisper.cpp). */
    LOCAL("local"),
    /** A Gemini model through OpenRouter, with the user's own key. */
    OPEN_ROUTER("openRouter");

    companion object {
        fun of(raw: String?) = entries.firstOrNull { it.raw == raw }
    }
}

/** Words for the screen: one of the app's strings, or a text as it came (from a computer, from OpenRouter). */
sealed interface Words {
    data class Res(val id: Int, val args: List<Any> = emptyList()) : Words
    data class Text(val text: String) : Words

    fun resolve(context: Context): String = when (this) {
        is Res -> context.getString(id, *args.toTypedArray())
        is Text -> text
    }

    companion object {
        /** What to tell you of a failure: the core's errors in iOS's words, others as they came. */
        fun of(e: Throwable): Words = when (e) {
            is VoiceException -> e.words
            is MauException.Unreachable -> Res(R.string.voice_cant_reach)
            is MauException.Unpaired -> Res(R.string.voice_connect_first)
            is MauException.TimedOut -> Res(R.string.voice_no_answer)
            is MauException.Outdated -> Res(R.string.voice_update_host)
            // A host from before Android's model knows only the iPhone's.
            is MauException.Rejected -> if (e.text.startsWith("unknown model")) Res(R.string.voice_update_host) else Text(e.text)
            is MauException.Failed -> Text(e.text)
            else -> Text(e.message ?: e.javaClass.simpleName)
        }
    }
}

class VoiceException(val words: Words) : Exception(words.toString())

/** Where the voice settings are kept: SharedPreferences, or a map in tests. */
interface VoicePrefs {
    fun string(key: String): String?
    fun bool(key: String): Boolean?
    fun put(key: String, value: String?)
    fun put(key: String, value: Boolean)

    class Shared(private val p: SharedPreferences) : VoicePrefs {
        override fun string(key: String) = p.getString(key, null)
        override fun bool(key: String) = if (p.contains(key)) p.getBoolean(key, false) else null
        override fun put(key: String, value: String?) = p.edit().apply { if (value == null) remove(key) else putString(key, value) }.apply()
        override fun put(key: String, value: Boolean) = p.edit().putBoolean(key, value).apply()
    }

    class InMemory : VoicePrefs {
        val values = mutableMapOf<String, Any>()
        override fun string(key: String) = values[key] as? String
        override fun bool(key: String) = values[key] as? Boolean
        override fun put(key: String, value: String?) {
            if (value == null) values.remove(key) else values[key] = value
        }
        override fun put(key: String, value: Boolean) {
            values[key] = value
        }
    }
}

/**
 * The engine and its settings (VoiceSettings in Voice.swift). The OpenRouter key is kept sealed
 * in `SecretStore`; the rest in the app's preferences.
 */
class VoiceSettings(private val prefs: VoicePrefs, private val secrets: SecretStore?, private val keyAccount: String = "openrouter") {
    private val key = runCatching { secrets?.read(keyAccount) }.getOrNull() ?: ""
    private val hasKey = key.isNotEmpty()
    private val chosen = VoiceEngine.of(prefs.string("voice.engine")) ?: if (hasKey) VoiceEngine.OPEN_ROUTER else VoiceEngine.LOCAL

    private val _engine = MutableStateFlow(chosen)
    val engine: StateFlow<VoiceEngine> = _engine
    private val _model = MutableStateFlow(prefs.string("voice.model") ?: OpenRouter.DEFAULT_MODEL)
    val model: StateFlow<String> = _model
    private val _apiKey = MutableStateFlow(key)
    val apiKey: StateFlow<String> = _apiKey
    private val _sendAtOnce = MutableStateFlow(prefs.bool("voice.sendAtOnce") ?: true)
    /** A finished dictation goes to the agent at once; off, it waits in the field for edits. */
    val sendAtOnce: StateFlow<Boolean> = _sendAtOnce
    private val _keepRecordings = MutableStateFlow(prefs.bool("voice.keepRecordings") ?: false)
    /** Each dictation and its text go to the Mac, for training speech models. */
    val keepRecordings: StateFlow<Boolean> = _keepRecordings
    private val _openRouterAgreed = MutableStateFlow(prefs.bool("voice.openRouterAgreed") == true || chosen == VoiceEngine.OPEN_ROUTER || hasKey)
    /** The person has agreed that takes go to OpenRouter and the model's provider: asked the first time they choose it. */
    val openRouterAgreed: StateFlow<Boolean> = _openRouterAgreed

    fun setEngine(e: VoiceEngine) {
        _engine.value = e
        prefs.put("voice.engine", e.raw)
    }

    fun setModel(m: String) {
        _model.value = m
        prefs.put("voice.model", m)
    }

    fun setApiKey(k: String) {
        _apiKey.value = k
        // Not kept (the Keystore failing for a moment): it stays for this run, and is written with the next change.
        if (secrets?.write(k, keyAccount) == false) Log.i("mau", "voice: the key was not kept")
    }

    fun setSendAtOnce(on: Boolean) {
        _sendAtOnce.value = on
        prefs.put("voice.sendAtOnce", on)
    }

    fun setKeepRecordings(on: Boolean) {
        _keepRecordings.value = on
        prefs.put("voice.keepRecordings", on)
    }

    fun agreeToOpenRouter() {
        _openRouterAgreed.value = true
        prefs.put("voice.openRouterAgreed", true)
        setEngine(VoiceEngine.OPEN_ROUTER)
    }
}

/**
 * A take on its way to text, one recording at a time (Dictation in Voice.swift). There is one
 * microphone: once a recording is done its take becomes its session's job, and the microphone is
 * free for the next. Takes go on when their session's screen closes; the text goes to the session
 * all the same (`deliver`). Whisper on the phone takes them one after another, OpenRouter side by
 * side. On the main thread.
 */
class Dictation(
    private val scope: CoroutineScope,
    /** Takes live here until their text is out: one left behind can be transcribed on the next launch. */
    val takes: File,
    private val settings: VoiceSettings,
    private val whisper: LocalWhisper?,
    private val kept: KeptDictations?,
    private val recorder: () -> Recorder = ::MicRecorder,
    /** MAU_FAKE_DICTATION (UI tests): no microphone, a set text after a while. */
    private val fake: Fake? = null,
    private val now: () -> Long = System::currentTimeMillis,
) {
    sealed interface Phase {
        data object Idle : Phase
        data object Recording : Phase
        data object Transcribing : Phase
        /** Kept with the take so a retry needs no new one. */
        data class Failed(val words: Words) : Phase
    }

    /** "<text>|<seconds>": every take "transcribes" to the text after that many seconds. */
    data class Fake(val text: String, val seconds: Double) {
        companion object {
            fun parse(v: String?): Fake? {
                if (v.isNullOrEmpty()) return null
                val parts = v.split("|", limit = 2)
                return Fake(parts[0], parts.getOrNull(1)?.toDoubleOrNull() ?: 3.0)
            }
        }
    }

    /** What the screens see. */
    data class State(
        /** The session recording now. */
        val owner: String? = null,
        val recording: Boolean = false,
        /** Takes transcribing or failed, one per session. */
        val jobs: Map<String, Phase> = emptyMap(),
        /** A take from an earlier run whose text never came out. */
        val leftover: File? = null,
    ) {
        /** The phase as `session` sees it: its recording, or its take on the way to text. */
        fun phase(session: String): Phase = if (recording && owner == session) Phase.Recording else jobs[session] ?: Phase.Idle
        val transcribing: Boolean get() = jobs.values.any { it == Phase.Transcribing }
    }

    private class Job(val id: Long, val take: File, var phase: Phase, val app: AppModel?, val mac: MacStorage?, var run: CoJob? = null)

    private var owner: String? = null
    private var recording = false
    private val jobs = mutableMapOf<String, Job>()
    private var leftover: File? = null
    private val _state = MutableStateFlow(State())
    val state: StateFlow<State> = _state

    /** Recent levels, newest last, and when the recording began. */
    private val _levels = MutableStateFlow(FloatArray(BARS))
    val levels: StateFlow<FloatArray> = _levels
    var started = 0L
        private set

    /** The app on screen: text for a session whose composer is closed goes to it, if it is still the one. */
    var current: AppModel? = null
    /** Speech to text with the engine chosen when the take was done, unless a test says otherwise. */
    var transcriber: suspend (File, VoiceEngine) -> String = { take, engine -> transcribeWithEngine(take, engine) }
    /**
     * Where the text of a session whose composer is closed goes (`AppModel.dictated` on iOS): into
     * its draft, or sent at once. The session screen's pull request points it at its own drafts and outbox.
     */
    var elsewhere: (AppModel, String, String) -> Unit = ::dictated

    private val listeners = mutableMapOf<String, Pair<Any, (String) -> Unit>>()
    private var lastLocal: CoJob? = null
    private var nextId = 0L
    private var rec: Recorder? = null
    private var take: File? = null
    private var meter: CoJob? = null
    /** Bumped when a recording is cancelled: a start still asking for the microphone does not record. */
    private var generation = 0
    /** Between the tap and recording (the permission is asked meanwhile): a second tap does nothing. */
    private var starting = false

    init {
        takes.mkdirs()
        val files = takes.listFiles()?.toList() ?: emptyList()
        val day = 86_400_000L
        // A day later it is no longer what you meant to say.
        for (f in files) if (now() - f.lastModified() > day) f.delete()
        leftover = files.filter { it.exists() && now() - it.lastModified() <= day && it.length() > 8_000 }.maxByOrNull { it.lastModified() }
        // The app was stopped while recording: its header still says there is nothing in it.
        leftover?.let { runCatching { Wav.repair(it) } }
        publish()
    }

    private fun publish() {
        _state.value = State(owner, recording, jobs.mapValues { it.value.phase }, leftover)
    }

    /** The composer of `session` is on screen and takes its text; `id` tells one composer from another. */
    fun listen(session: String, id: Any, take: (String) -> Unit) {
        listeners[session] = id to take
    }

    fun stopListening(session: String, id: Any) {
        if (listeners[session]?.first == id) listeners.remove(session)
    }

    /** Text left for `session` while its composer was closed and dictations wait for edits. */
    private val drafts = mutableMapOf<String, String>()

    /** That text, for the composer to put in its field (once). */
    fun takeDraft(session: String): String? = drafts.remove(session)

    /** Transcribes the leftover take for `session`, as if it had just been recorded there. */
    fun recover(app: AppModel?, session: String) {
        val l = leftover ?: return
        if (jobs[session]?.phase == Phase.Transcribing) return
        leftover = null
        transcribe(app, l, session)
    }

    fun discardLeftover() {
        leftover?.delete()
        leftover = null
        publish()
    }

    /** `permission`: asks for the microphone if needed, true once it may be used. */
    suspend fun start(app: AppModel?, session: String, permission: suspend () -> Boolean) {
        if (recording || starting || jobs[session]?.phase == Phase.Transcribing) return
        starting = true
        try {
            val mine = generation
            owner = session
            // A failed take of this session gives way to the new one.
            jobs.remove(session)?.let { if (it.take.name != NONE) it.take.delete() }
            publish()
            if (fake != null) {
                startFake()
                return
            }
            if (!permission()) {
                if (mine != generation) return
                owner = null
                jobs[session] = Job(nextId++, File(takes, NONE), Phase.Failed(Words.Res(R.string.voice_allow_microphone)), app, null)
                publish()
                return
            }
            // Cancelled (the screen closed) while the permission was asked.
            if (mine != generation) return
            try {
                discardLeftover()
                val f = File(takes, "dictation-${UUID.randomUUID()}.wav")
                val r = recorder()
                r.start(f) { level -> sample(level) }
                rec = r
                take = f
                began()
                whisper?.preload(app?.backend)
            } catch (e: Exception) {
                Log.i("mau", "dictation: recording failed: $e")
                owner = null
                jobs[session] = Job(nextId++, File(takes, NONE), Phase.Failed(Words.Res(R.string.voice_couldnt_record)), app, null)
                publish()
            }
        } finally {
            starting = false
        }
    }

    private fun began() {
        started = now()
        _levels.value = FloatArray(BARS)
        recording = true
        publish()
    }

    /** From the recording thread. */
    private fun sample(level: Float) {
        _levels.update { old -> FloatArray(BARS) { i -> if (i < BARS - 1) old[i + 1] else level } }
    }

    private fun startFake() {
        val fake = fake ?: return
        val f = File(takes, "dictation-${UUID.randomUUID()}.wav")
        f.writeBytes(Wav.header(0))
        take = f
        began()
        // Bars like a voice, for the screenshots.
        meter = scope.launch {
            while (isActive) {
                val t = (now() - started) / 1000.0
                sample((0.15 + 0.7 * abs(sin(t * 5.3) * sin(t * 1.9 + 0.4))).toFloat())
                delay(50)
            }
        }
        transcriber = { _, _ ->
            delay((fake.seconds * 1000).toLong())
            fake.text
        }
    }

    /** Stops recording and sends the take off to be transcribed; the text comes to the session later. */
    fun finish(app: AppModel?, session: String) {
        val t = take ?: return
        if (!recording || owner != session) return
        stopRecorder()
        take = null
        owner = null
        transcribe(app, t, session)
    }

    fun retry(app: AppModel?, session: String) {
        val job = jobs[session] ?: return
        if (job.phase !is Phase.Failed) return
        // Nothing was recorded (the microphone was refused): back to the microphone button.
        if (!job.take.exists()) {
            jobs.remove(session)
            publish()
            return
        }
        transcribe(job.app ?: app, job.take, session)
    }

    /** Throws away the recording if it is `session`'s (its screen closed, or its Cancel). Its takes on the way go on. */
    fun cancelRecording(session: String) {
        if (owner != session) return
        generation++
        stopRecorder()
        take?.delete()
        take = null
        owner = null
        publish()
    }

    /** Cancel on `session`'s screen: its recording, or its take on the way to text, is dropped. */
    fun cancel(session: String) {
        if (owner == session) {
            cancelRecording(session)
        } else {
            val job = jobs.remove(session) ?: return
            job.run?.cancel()
            if (job.take.name != NONE) job.take.delete()
            publish()
        }
    }

    private fun stopRecorder() {
        meter?.cancel()
        meter = null
        rec?.stop()
        rec = null
        recording = false
        publish()
    }

    /**
     * Transcribes `take` for `session` in the background: the text goes to the session's composer
     * if it is on screen, otherwise to the app; a failure stays with the session for a retry. A
     * take whose job was cancelled or replaced meanwhile is dropped.
     */
    fun transcribe(app: AppModel?, take: File, session: String) {
        val job = Job(nextId++, take, Phase.Transcribing, app, app?.list?.storage)
        jobs[session] = job
        publish()
        val engine = settings.engine.value
        val transcriber = transcriber
        // Whisper on the phone: after the take before it. OpenRouter: at once.
        val after = if (engine == VoiceEngine.LOCAL) lastLocal else null
        val run = scope.launch(start = CoroutineStart.LAZY) {
            after?.join()
            if (jobs[session]?.id != job.id) return@launch
            try {
                val text = transcriber(take, engine)
                if (jobs[session]?.id != job.id) return@launch
                jobs.remove(session)
                publish()
                if (kept != null) kept.keep(take, text, engine, app) else take.delete()
                if (text.isNotEmpty()) deliver(text, session, job)
            } catch (e: Throwable) {
                // Cancelled (Cancel, or the app let it go): nothing to say. A stop it did not ask for is a failure.
                if (e is CancellationException && !isActive) throw e
                Log.i("mau", "dictation: transcription failed: ${e.javaClass.simpleName}")
                if (jobs[session]?.id != job.id) return@launch
                job.phase = Phase.Failed(Words.of(e))
                publish()
            }
        }
        job.run = run
        if (engine == VoiceEngine.LOCAL) lastLocal = run
        run.start()
    }

    /**
     * The text of a take: into the session's field when its composer is on screen, otherwise to the
     * app. Dropped when that is no longer the same place: the app was replaced (the demo opened),
     * the computer paired anew (its session ids may mean other sessions now), or the session is gone.
     */
    private fun deliver(text: String, session: String, job: Job) {
        val l = listeners[session]
        if (l != null) {
            l.second(text)
            return
        }
        val app = job.app
        if (app != null && app === current && app.list.storage === job.mac && app.sessions.value.any { it.id == session }) {
            elsewhere(app, session, text)
        } else {
            Log.i("mau", "dictation: its session is gone, the text is dropped")
        }
    }

    /** Into the session's draft, or sent with it at once. */
    private fun dictated(app: AppModel, session: String, spoken: String) {
        val text = append(spoken, drafts[session] ?: "")
        if (!settings.sendAtOnce.value) {
            drafts[session] = text
            return
        }
        drafts.remove(session)
        val sentMs = now()
        app.scope.launch {
            runCatching { app.backend.send(text.trimEnd('\n'), session, sentMs) }
                .onFailure { Log.i("mau", "dictation: not sent: ${it.javaClass.simpleName}") }
        }
    }

    private suspend fun transcribeWithEngine(take: File, engine: VoiceEngine): String = when (engine) {
        VoiceEngine.LOCAL -> whisper?.transcribe(current?.backend, take) ?: throw VoiceException(Words.Res(R.string.voice_download_first))
        VoiceEngine.OPEN_ROUTER -> OpenRouter.transcribe(take, settings.apiKey.value, settings.model.value)
    }

    /** Lets everything go (a test's launch replaces it). */
    fun close() {
        rec?.stop()
        rec = null
        jobs.values.forEach { it.run?.cancel() }
    }

    companion object {
        const val BARS = 24
        /** A job with no take: the microphone was refused or did not start. */
        private const val NONE = "none.wav"

        /** What is in the field with what was said after it. */
        fun append(spoken: String, text: String): String =
            if (text.isEmpty()) spoken else text + (if (text.endsWith(" ") || text.endsWith("\n")) "" else " ") + spoken
    }
}

/**
 * Dictations with their text, waiting here until the Mac has them (~/.config/mau/dictations
 * there): only with "Keep recordings" on.
 */
class KeptDictations(val dir: File, private val settings: VoiceSettings, private val scope: CoroutineScope) {
    data class Meta(val at: Long, val text: String, val engine: String)

    private var flushing = false

    init {
        dir.mkdirs()
    }

    /** Keeps a transcribed take if the setting is on, otherwise deletes it. */
    fun keep(take: File, text: String, engine: VoiceEngine, app: AppModel?) {
        if (!settings.keepRecordings.value || text.isEmpty()) {
            take.delete()
            return
        }
        val recorded = take.lastModified() - (Wav.seconds(take) * 1000).toLong()
        val id = UUID.randomUUID().toString().uppercase()
        val wav = File(dir, "$id.wav")
        val ok = take.renameTo(wav) || runCatching { take.copyTo(wav, overwrite = true); take.delete() }.isSuccess
        if (!ok) {
            take.delete()
            return
        }
        val meta = JSONObject().put("at", recorded).put("text", text).put("engine", engine.raw)
        File(dir, "$id.json").writeText(meta.toString())
        trim()
        flush(app)
    }

    /** What waits, oldest first, by id. */
    fun waiting(): List<Pair<String, Meta>> {
        val metas = dir.listFiles { f -> f.name.endsWith(".json") }?.toList() ?: emptyList()
        return metas.mapNotNull { f ->
            val id = f.name.removeSuffix(".json")
            val m = runCatching {
                val o = JSONObject(f.readText())
                Meta(o.getLong("at"), o.getString("text"), o.getString("engine"))
            }.getOrNull()
            if (m == null) drop(id)
            m?.let { id to it }
        }.sortedBy { it.second.at }
    }

    private fun drop(id: String) {
        File(dir, "$id.wav").delete()
        File(dir, "$id.json").delete()
    }

    /** Lets the oldest go beyond `BACKLOG` (a Mac that has been away for long). */
    private fun trim() {
        val all = waiting()
        for ((id, _) in all.take(maxOf(0, all.size - BACKLOG))) drop(id)
    }

    /**
     * Hands what is waiting to the Mac, oldest first. One the Mac refuses goes (it would be refused
     * every time and hold up the rest); when the Mac is not reached, all of them wait.
     */
    fun flush(app: AppModel?) {
        if (flushing || app == null) return
        val pending = waiting()
        if (pending.isEmpty()) return
        flushing = true
        scope.launch {
            try {
                for ((id, m) in pending) {
                    val wav = File(dir, "$id.wav")
                    if (!wav.exists()) {
                        drop(id)
                        continue
                    }
                    try {
                        app.backend.keepDictation(id, m.at, m.text, m.engine, wav.path)
                    } catch (e: MauException.Rejected) {
                        Log.i("mau", "dictation: the host refused a kept one, dropped")
                    } catch (e: MauException.Failed) {
                        // Something about this one (the file, the Mac's disk): the next is tried, and it is again next time.
                        continue
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        return@launch
                    }
                    drop(id)
                }
            } finally {
                flushing = false
            }
        }
    }

    companion object {
        /** At most this many wait for the Mac (a minute of speech is about 2 MB). */
        const val BACKLOG = 100
    }
}

/** Speech to text through OpenRouter with the user's key: the take goes there and to the model's provider. */
object OpenRouter {
    const val DEFAULT_MODEL = "~google/gemini-flash-latest"
    const val ENDPOINT = "https://openrouter.ai/api/v1/chat/completions"

    const val PROMPT = "Transcribe this dictation from a software developer to a coding agent. Write exactly what " +
        "was said, in the language it was said: often Russian with English technical terms, which " +
        "stay in Latin script as they are normally written (pull request, tmux, API, Claude). Add " +
        "punctuation. Output only the transcript. If there is no speech, output nothing."

    /** The request: the prompt, then the take as base64 WAV. */
    fun body(wav: ByteArray, model: String): JSONObject = JSONObject()
        .put("model", model)
        .put("temperature", 0)
        .put(
            "messages",
            JSONArray()
                .put(JSONObject().put("role", "system").put("content", PROMPT))
                .put(
                    JSONObject().put("role", "user").put(
                        "content",
                        JSONArray().put(
                            JSONObject().put("type", "input_audio")
                                .put("input_audio", JSONObject().put("data", Base64.getEncoder().encodeToString(wav)).put("format", "wav")),
                        ),
                    ),
                ),
        )

    suspend fun transcribe(file: File, key: String, model: String, endpoint: String = ENDPOINT): String = runInterruptible(Dispatchers.IO) {
        val conn = URL(endpoint).openConnection() as HttpURLConnection
        try {
            conn.requestMethod = "POST"
            conn.connectTimeout = 20_000
            conn.readTimeout = 60_000
            conn.doOutput = true
            conn.setRequestProperty("Authorization", "Bearer ${key.trim()}")
            conn.setRequestProperty("Content-Type", "application/json")
            conn.setRequestProperty("X-Title", "Mau")
            conn.outputStream.use { it.write(body(file.readBytes(), model).toString().toByteArray()) }
            val status = conn.responseCode
            val text = (if (status >= 400) conn.errorStream else conn.inputStream)?.use { String(it.readBytes()) } ?: ""
            val json = runCatching { JSONObject(text) }.getOrNull()
            if (status >= 300) {
                val message = (json?.optJSONObject("error")?.opt("message") as? String)?.takeIf { it.isNotEmpty() } ?: "HTTP $status"
                throw VoiceException(Words.Text("OpenRouter: $message"))
            }
            // `opt`, not `optString`: Android's turns a JSON null into "null".
            val content = json?.optJSONArray("choices")?.optJSONObject(0)?.optJSONObject("message")?.opt("content") as? String ?: ""
            Speech.clean(content)
        } finally {
            conn.disconnect()
        }
    }
}

/**
 * Dictation's parts for the app: one per process, kept apart from the owner's settings and files
 * for a test's launch.
 */
class Voice private constructor(context: Context, launch: Launch) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val fake = Dictation.Fake.parse(launch.fakeDictation)
    val settings: VoiceSettings
    val whisper: LocalWhisper
    val dictation: Dictation
    val kept: KeptDictations

    init {
        val test = launch.isTest
        val base = if (test) File(context.cacheDir, "voice-test").apply { deleteRecursively() } else context.noBackupFilesDir
        val prefs = context.getSharedPreferences(if (test) "voice.test" else "voice", Context.MODE_PRIVATE)
        if (test) prefs.edit().clear().commit()
        val secrets = SecretStore.keystore(context.noBackupFilesDir)
        val account = if (test) "openrouter.test" else "openrouter"
        if (test) secrets.write("", account)
        settings = VoiceSettings(VoicePrefs.Shared(prefs), secrets, account)
        DemoModel.enabled = launch.demoModel
        var dictation: Dictation? = null
        whisper = LocalWhisper(
            File(base, "models"),
            VoicePrefs.Shared(prefs),
            scope,
            engine = { settings.engine.value },
            transcribing = { dictation?.state?.value?.transcribing == true },
            loader = if (launch.demoModel) { _ -> DemoModel.Stand(fake?.text ?: "") } else LocalWhisper.WHISPER,
            override = launch.whisperModel?.let(::File),
        )
        kept = KeptDictations(File(base, "kept"), settings, scope)
        this.dictation = Dictation(scope, File(base, "takes"), settings, whisper, kept, fake = fake)
        dictation = this.dictation
        if (BuildConfig.DEBUG) launch.transcribeFile?.let { whisper.debugTranscribe(File(it), File(context.getExternalFilesDir(null), "transcribe.txt")) }
    }

    /** Ready to transcribe without asking anything first; otherwise the mic opens Voice settings. */
    val isReady: Boolean get() = fake != null || when (settings.engine.value) {
        VoiceEngine.LOCAL -> whisper.isDownloaded
        VoiceEngine.OPEN_ROUTER -> settings.apiKey.value.isNotBlank()
    }

    /** The app is in front with `app` on screen: kept takes go to its computer. */
    fun foreground(app: AppModel) {
        dictation.current = app
        whisper.keep()
        kept.flush(app)
    }

    /** The app went to the background: the model's memory is let go, unless a take is using it. */
    fun background() = whisper.unload()

    private fun close() {
        dictation.close()
        whisper.close()
        scope.cancel()
    }

    companion object {
        @Volatile private var instance: Voice? = null
        private var launch: Launch? = null

        fun get(context: Context): Voice = instance ?: synchronized(this) {
            instance ?: Voice(context.applicationContext, Launch()).also {
                instance = it
                launch = Launch()
            }
        }

        /** As `MauApplication.model`: a test's launch gets dictation of its own each time it starts the screen. */
        @Synchronized
        fun forLaunch(context: Context, launch: Launch, fresh: Boolean) {
            if (instance != null && launch == this.launch && !(fresh && launch.isTest)) return
            instance?.close()
            instance = Voice(context.applicationContext, launch)
            this.launch = launch
        }
    }
}
