package com.relsett.mau

import android.content.Context
import android.os.Build
import com.relsett.mau.core.MauException
import com.relsett.mau.core.Status
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.temporal.ChronoUnit
import java.util.Locale
import kotlin.random.Random

/**
 * Anonymous usage counts, sent in batches to Aptabase (EU) (ios/App/Telemetry.swift).
 *
 * Only event names and small enumerated or bucketed properties ever leave the phone: never a
 * message, a transcript, a session's title, a path, a computer's name or a key. That is checked by
 * type: what can be counted is `Event`, whose cases carry only flags and the closed enums below.
 * There is no user or device identifier; a session is a random number that changes after an hour of
 * inactivity, as in Aptabase's SDK. Off when the person turns it off (Settings → Privacy), and in
 * tests and the demo.
 */
class Telemetry(
    private var prefs: Prefs = Prefs(null),
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Default),
    private val nowMs: () -> Long = System::currentTimeMillis,
    private val system: () -> SystemProps = { defaultSystemProps() },
    private val send: suspend (Request) -> Int? = { defaultSend(it) },
) {
    /** A property's value as sent: a word from one of the enums below, or a flag. */
    sealed interface Value {
        data class Str(val value: String) : Value
        data class Flag(val value: Boolean) : Value
    }

    data class SystemProps(
        val isDebug: Boolean,
        val locale: String,
        val osName: String = "Android",
        val osVersion: String,
        val appVersion: String,
        val appBuildNumber: String,
        val sdkVersion: String = "mau-telemetry@1",
        val deviceModel: String,
    )

    data class Record(
        val timestampMs: Long,
        val sessionId: String,
        val eventName: String,
        val systemProps: SystemProps,
        val props: Map<String, Value>,
    ) {
        fun toJson(): JSONObject = JSONObject().apply {
            put("timestamp", ISO_UTC.format(Instant.ofEpochMilli(timestampMs)))
            put("sessionId", sessionId)
            put("eventName", eventName)
            put(
                "systemProps",
                JSONObject().apply {
                    put("isDebug", systemProps.isDebug)
                    put("locale", systemProps.locale)
                    put("osName", systemProps.osName)
                    put("osVersion", systemProps.osVersion)
                    put("appVersion", systemProps.appVersion)
                    put("appBuildNumber", systemProps.appBuildNumber)
                    put("sdkVersion", systemProps.sdkVersion)
                    put("deviceModel", systemProps.deviceModel)
                },
            )
            put(
                "props",
                JSONObject().apply {
                    for ((k, v) in props) {
                        when (v) {
                            is Value.Str -> put(k, v.value)
                            is Value.Flag -> put(k, v.value)
                        }
                    }
                },
            )
        }
    }

    data class Request(val url: String, val appKey: String, val body: String)

    private val lock = Any()

    @Volatile var endpoint: String? = null
        private set

    /** The demo is on screen: what happens in it is nobody's use of Mau, so nothing is counted. */
    @Volatile var paused = false

    private var key = ""
    private val _queue = ArrayDeque<Record>()
    val queue: List<Record> get() = synchronized(lock) { _queue.toList() }
    private var sending = false
    private var ticker: Job? = null
    private var sessionId = newSessionId(nowMs())
    private var lastEventMs = nowMs()

    private val _enabled = MutableStateFlow(prefs.shareStatistics)
    val enabled: StateFlow<Boolean> = _enabled

    var isEnabled: Boolean
        get() = synchronized(lock) { prefs.shareStatistics }
        set(value) {
            synchronized(lock) {
                prefs.shareStatistics = value
                _enabled.value = value
                if (!value) _queue.clear()
            }
        }

    /** Starts sending for a normal launch (`MAU_TRACE=1` alone still counts; any other test flag or instrumentation run sends nothing). */
    fun start(prefs: Prefs, launch: Launch, underTest: Boolean = runningUnderTest()) {
        synchronized(lock) {
            this.prefs = prefs
            _enabled.value = prefs.shareStatistics
            // Reset configuration on a test launch so a shared singleton cannot leak from an earlier normal start.
            if (underTest || launch.copy(trace = false) != Launch()) {
                stopLocked()
                return
            }
            recordInstallDateLocked(nowMs())
            configureLocked(APP_KEY, null)
            ticker?.cancel()
            ticker = scope.launch {
                while (isActive) {
                    delay(FLUSH_INTERVAL_MS)
                    flush()
                }
            }
        }
    }

    private fun stopLocked() {
        ticker?.cancel()
        ticker = null
        endpoint = null
        key = ""
        _queue.clear()
    }

    fun configure(appKey: String, host: String?) = synchronized(lock) { configureLocked(appKey, host) }

    private fun configureLocked(appKey: String, host: String?) {
        endpoint = endpoint(appKey, host)
        key = if (endpoint == null) "" else appKey
    }

    fun track(event: Event) {
        val shouldFlush = synchronized(lock) {
            if (endpoint == null || !prefs.shareStatistics || paused) return
            val now = nowMs()
            if (now - lastEventMs > SESSION_TIMEOUT_MS) sessionId = newSessionId(now)
            lastEventMs = now
            _queue.addLast(Record(now, sessionId, event.name, system(), event.props))
            while (_queue.size > QUEUE_LIMIT) _queue.removeFirst()
            _queue.size >= BATCH_SIZE
        }
        if (shouldFlush) flush()
    }

    /**
     * Daily and weekly active users without any identifier: each phone reports `active_day` at
     * most once per calendar day, remembered only here, with a coarse age since installation.
     */
    fun trackActiveDay(now: Long = nowMs(), zone: ZoneId = ZoneId.systemDefault()) {
        val event = synchronized(lock) {
            if (endpoint == null || !prefs.shareStatistics || paused) return
            val today = Instant.ofEpochMilli(now).atZone(zone).toLocalDate()
            val stamp = today.toString()
            if (prefs.telemetryLastActiveDay == stamp) return
            val installedMs = recordInstallDateLocked(now)
            val installedDay = Instant.ofEpochMilli(installedMs).atZone(zone).toLocalDate()
            val days = ChronoUnit.DAYS.between(installedDay, today).toInt()
            prefs.telemetryLastActiveDay = stamp
            Event.ActiveDay(InstallAge.of(days))
        }
        track(event)
    }

    private fun recordInstallDateLocked(now: Long): Long {
        val kept = prefs.telemetryInstallDate
        if (kept > 0L) return kept
        prefs.telemetryInstallDate = now
        return now
    }

    /**
     * Sends what is queued. A server error or a lost connection puts the batch back;
     * a rejected request (4xx) is dropped, as Aptabase's SDK does.
     */
    fun flush() {
        val (request, batch) = synchronized(lock) {
            val url = endpoint ?: return
            if (sending || _queue.isEmpty()) return
            if (!prefs.shareStatistics) {
                _queue.clear()
                return
            }
            val taken = ArrayList<Record>(minOf(BATCH_SIZE, _queue.size))
            repeat(minOf(BATCH_SIZE, _queue.size)) { taken.add(_queue.removeFirst()) }
            val body = JSONArray().apply { taken.forEach { put(it.toJson()) } }.toString()
            sending = true
            Request(url, key, body) to taken
        }
        scope.launch {
            val status = try {
                send(request)
            } catch (e: CancellationException) {
                synchronized(lock) {
                    sending = false
                    if (prefs.shareStatistics && endpoint != null) {
                        for (i in batch.lastIndex downTo 0) _queue.addFirst(batch[i])
                        while (_queue.size > QUEUE_LIMIT) _queue.removeLast()
                    }
                }
                throw e
            } catch (_: Exception) {
                null
            }
            val flushMore = synchronized(lock) {
                sending = false
                if (status == null || status >= 500) {
                    if (prefs.shareStatistics && endpoint != null) {
                        for (i in batch.lastIndex downTo 0) _queue.addFirst(batch[i])
                        while (_queue.size > QUEUE_LIMIT) _queue.removeLast()
                    }
                    false
                } else {
                    prefs.shareStatistics && endpoint != null && _queue.isNotEmpty()
                }
            }
            if (flushMore) flush()
        }
    }

    /** Off to the background: flush what is queued now. */
    fun flushInBackground() {
        val hasWork = synchronized(lock) { endpoint != null && _queue.isNotEmpty() }
        if (hasWork) flush()
    }

    // What is counted (matches ios/App/Telemetry.swift event names and property values)

    sealed interface Event {
        val name: String
        val props: Map<String, Value>

        data class AppStarted(val paired: Boolean, val engine: VoiceEngine, val watch: Boolean = false, val notifications: Boolean) : Event {
            override val name = "app_started"
            override val props = mapOf(
                "paired" to Value.Flag(paired),
                "engine" to Value.Str(engine.raw),
                "watch" to Value.Flag(watch),
                "notifications" to Value.Flag(notifications),
            )
        }

        data class ActiveDay(val installAge: InstallAge) : Event {
            override val name = "active_day"
            override val props = mapOf("install_age" to Value.Str(installAge.raw))
        }

        data class NotificationsPermission(val granted: Boolean) : Event {
            override val name = "notifications_permission"
            override val props = mapOf("granted" to Value.Flag(granted))
        }

        data object VoiceSettingsOpened : Event {
            override val name = "voice_settings_opened"
            override val props = emptyMap<String, Value>()
        }

        data class PairStarted(val via: PairVia) : Event {
            override val name = "pair_started"
            override val props = mapOf("via" to Value.Str(via.raw))
        }

        data class PairFailed(val reason: PairFailure) : Event {
            override val name = "pair_failed"
            override val props = mapOf("reason" to Value.Str(reason.raw))
        }

        data class PairSucceeded(val seconds: PairTime) : Event {
            override val name = "pair_succeeded"
            override val props = mapOf("seconds" to Value.Str(seconds.raw))
        }

        data object MacForgotten : Event {
            override val name = "mac_forgotten"
            override val props = emptyMap<String, Value>()
        }

        data class SessionOpened(val from: OpenSource, val status: SessionState) : Event {
            override val name = "session_opened"
            override val props = mapOf("from" to Value.Str(from.raw), "status" to Value.Str(status.raw))
        }

        data class SessionCreated(val agent: Agent, val resumed: Boolean, val withPrompt: Boolean) : Event {
            override val name = "session_created"
            override val props = mapOf(
                "agent" to Value.Str(agent.raw),
                "resumed" to Value.Flag(resumed),
                "with_prompt" to Value.Flag(withPrompt),
            )
        }

        data object SessionClosed : Event {
            override val name = "session_closed"
            override val props = emptyMap<String, Value>()
        }

        data class MessageSent(val input: Input, val from: Origin = Origin.APP, val images: Count, val agent: Agent) : Event {
            override val name = "message_sent"
            override val props = mapOf(
                "input" to Value.Str(input.raw),
                "from" to Value.Str(from.raw),
                "images" to Value.Str(images.raw),
                "agent" to Value.Str(agent.raw),
            )
        }

        data object MessageRetried : Event {
            override val name = "message_retried"
            override val props = emptyMap<String, Value>()
        }

        data class MessageFailed(val reason: Reason) : Event {
            override val name = "message_failed"
            override val props = mapOf("reason" to Value.Str(reason.raw))
        }

        data class QuestionAnswered(val kind: AnswerKind, val from: AnswerSource = AnswerSource.APP) : Event {
            override val name = "question_answered"
            override val props = mapOf("kind" to Value.Str(kind.raw), "from" to Value.Str(from.raw))
        }

        data object AgentStopped : Event {
            override val name = "agent_stopped"
            override val props = emptyMap<String, Value>()
        }

        data class ModeChanged(val mode: Mode) : Event {
            override val name = "mode_changed"
            override val props = mapOf("mode" to Value.Str(mode.raw))
        }

        data class DictationCompleted(val engine: VoiceEngine, val seconds: SpeechLength, val from: SpeechSource = SpeechSource.APP) : Event {
            override val name = "dictation_completed"
            override val props = mapOf(
                "engine" to Value.Str(engine.raw),
                "seconds" to Value.Str(seconds.raw),
                "from" to Value.Str(from.raw),
            )
        }

        data class DictationFailed(
            val engine: VoiceEngine,
            val seconds: SpeechLength?,
            val from: SpeechSource = SpeechSource.APP,
            val reason: DictationFailure,
        ) : Event {
            override val name = "dictation_failed"
            override val props = buildMap {
                put("engine", Value.Str(engine.raw))
                put("from", Value.Str(from.raw))
                put("reason", Value.Str(reason.word))
                if (seconds != null) put("seconds", Value.Str(seconds.raw))
            }
        }
    }

    enum class Input(val raw: String) { TYPED("typed"), VOICE("voice"), RUN("run") }
    enum class Origin(val raw: String) { APP("app") }
    enum class AnswerSource(val raw: String) { APP("app") }
    enum class OpenSource(val raw: String) { LIST("list"), NOTIFICATION("notification") }
    enum class SpeechSource(val raw: String) { APP("app") }
    enum class PairVia(val raw: String) { PASTE("paste"), QR("qr") }
    enum class AnswerKind(val raw: String) { CHOICE("choice"), FORM("form") }

    enum class PairFailure(val raw: String) { INVALID_CODE("invalid_code"), REJECTED("rejected"), TIMEOUT("timeout") }

    enum class PairTime(val raw: String) {
        UNDER5("<5"), FROM5TO30("5-30"), OVER30("30+");

        companion object {
            fun of(seconds: Double): PairTime = when {
                seconds < 5.0 -> UNDER5
                seconds < 30.0 -> FROM5TO30
                else -> OVER30
            }
        }
    }

    enum class SessionState(val raw: String) {
        WORKING("working"), WAITING("waiting"), IDLE("idle");

        companion object {
            fun of(status: Status?): SessionState = when (status) {
                Status.WORKING -> WORKING
                Status.BLOCKED -> WAITING
                else -> IDLE
            }
        }
    }

    /** A coarse reason for a failure; never its message. */
    enum class Reason(val raw: String) {
        UNREACHABLE("unreachable"), UNPAIRED("unpaired"), TIMEOUT("timeout"), REJECTED("rejected"),
        FAILED("failed"), NETWORK("network"), CANCELLED("cancelled"), VOICE("voice"), OTHER("other");

        companion object {
            fun of(error: Throwable): Reason = when (error) {
                is MauException.Unreachable -> UNREACHABLE
                is MauException.Unpaired -> UNPAIRED
                is MauException.TimedOut -> TIMEOUT
                is MauException.Rejected -> REJECTED
                is MauException -> FAILED
                is CancellationException -> CANCELLED
                is VoiceException -> VOICE
                is IOException -> NETWORK
                else -> OTHER
            }
        }
    }

    sealed interface DictationFailure {
        val word: String

        data object Microphone : DictationFailure {
            override val word = "microphone"
        }

        data object Empty : DictationFailure {
            override val word = "empty"
        }

        data class Error(val reason: Reason) : DictationFailure {
            override val word get() = reason.raw
        }
    }

    /** The agents Mau knows by name; any other is "other", so a custom name never leaves. */
    enum class Agent(val raw: String) {
        CLAUDE("claude"), CODEX("codex"), OMP("omp"), GEMINI("gemini"), OPENCODE("opencode"), OTHER("other");

        companion object {
            fun of(name: String): Agent = if (name == "codex-app") CODEX else entries.firstOrNull { it.raw == name } ?: OTHER
        }
    }

    /** Claude's permission modes; any other is "other". */
    enum class Mode(val raw: String) {
        DEFAULT("default"), ACCEPT_EDITS("acceptEdits"), PLAN("plan"), AUTO("auto"), BYPASS_PERMISSIONS("bypassPermissions"), OTHER("other");

        companion object {
            fun of(mode: String): Mode = entries.firstOrNull { it.raw == mode } ?: OTHER
        }
    }

    enum class Count(val raw: String) {
        ZERO("0"), ONE("1"), MANY("2+");

        companion object {
            fun of(n: Int): Count = when {
                n <= 0 -> ZERO
                n == 1 -> ONE
                else -> MANY
            }
        }
    }

    enum class SpeechLength(val raw: String) {
        UNDER5("<5"), FROM5TO15("5-15"), FROM15TO60("15-60"), OVER60("60+");

        companion object {
            fun of(seconds: Double): SpeechLength = when {
                seconds < 5.0 -> UNDER5
                seconds < 15.0 -> FROM5TO15
                seconds < 60.0 -> FROM15TO60
                else -> OVER60
            }
        }
    }

    enum class InstallAge(val raw: String) {
        DAY0("0"), DAY1("1"), DAYS2TO7("2-7"), DAYS8TO30("8-30"), OLDER("30+");

        companion object {
            fun of(days: Int): InstallAge = when {
                days < 1 -> DAY0
                days == 1 -> DAY1
                days <= 7 -> DAYS2TO7
                days <= 30 -> DAYS8TO30
                else -> OLDER
            }
        }
    }

    companion object {
        /** Aptabase's App Key for Mau (eu.aptabase.com). Not a secret: every copy of the app has it. */
        const val APP_KEY = "A-EU-1872137933"
        const val ENABLED_KEY = "shareUsageStatistics"
        const val BATCH_SIZE = 25
        const val QUEUE_LIMIT = 500
        private const val SESSION_TIMEOUT_MS = 60 * 60 * 1000L
        private const val FLUSH_INTERVAL_MS = 60_000L
        private val ISO_UTC: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.US).withZone(ZoneId.of("UTC"))

        val shared: Telemetry by lazy { Telemetry() }

        fun endpoint(appKey: String, host: String?): String? {
            val parts = appKey.split("-")
            if (parts.size != 3 || parts[0] != "A") return null
            val base = when (parts[1]) {
                "EU" -> "https://eu.aptabase.com"
                "US" -> "https://us.aptabase.com"
                "SH" -> host?.trim()?.trimEnd('/')
                else -> null
            }
            if (base.isNullOrEmpty()) return null
            return "$base/api/v0/events"
        }

        private fun newSessionId(nowMs: Long): String =
            ((nowMs / 1000L) * 100_000_000L + Random.nextLong(0, 100_000_000L)).toString()

        private fun runningUnderTest(): Boolean =
            runCatching { Class.forName("androidx.test.platform.app.InstrumentationRegistry") }.isSuccess

        private fun defaultSystemProps(): SystemProps = SystemProps(
            isDebug = BuildConfig.DEBUG,
            locale = Locale.getDefault().language,
            osVersion = Build.VERSION.RELEASE ?: "",
            appVersion = BuildConfig.VERSION_NAME,
            appBuildNumber = BuildConfig.VERSION_CODE.toString(),
            deviceModel = Build.MODEL?.takeIf { it.isNotEmpty() } ?: "Android",
        )

        private suspend fun defaultSend(request: Request): Int? = withContext(Dispatchers.IO) {
            val conn = (URL(request.url).openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                connectTimeout = 10_000
                readTimeout = 10_000
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
                setRequestProperty("App-Key", request.appKey)
            }
            try {
                conn.outputStream.use { it.write(request.body.toByteArray(Charsets.UTF_8)) }
                conn.responseCode.takeIf { it > 0 }
            } finally {
                conn.disconnect()
            }
        }
    }
}
