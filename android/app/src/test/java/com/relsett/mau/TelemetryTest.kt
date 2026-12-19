package com.relsett.mau

import com.relsett.mau.core.MauException
import com.relsett.mau.core.Status
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.time.ZoneOffset

@OptIn(ExperimentalCoroutinesApi::class)
class TelemetryTest {
    private val system = Telemetry.SystemProps(
        isDebug = true,
        locale = "en",
        osVersion = "16",
        appVersion = "1.0",
        appBuildNumber = "4",
        deviceModel = "Pixel",
    )

    private fun make(
        scope: TestScope,
        prefs: Prefs = Prefs(null),
        clock: () -> Long = { 1_790_000_000_000L },
        statuses: ArrayDeque<Int?> = ArrayDeque(),
        requests: MutableList<Telemetry.Request> = mutableListOf(),
    ): Telemetry = Telemetry(
        prefs = prefs,
        scope = scope,
        nowMs = clock,
        system = { system },
        send = { req ->
            requests += req
            if (statuses.isEmpty()) 200 else statuses.removeFirst()
        },
    )

    @Test
    fun endpointFollowsTheAppKeyRegion() {
        assertEquals("https://eu.aptabase.com/api/v0/events", Telemetry.endpoint("A-EU-1234567890", null))
        assertEquals("https://us.aptabase.com/api/v0/events", Telemetry.endpoint("A-US-1234567890", null))
        assertEquals("https://stats.example.com/api/v0/events", Telemetry.endpoint("A-SH-1234567890", "https://stats.example.com/"))
        assertNull(Telemetry.endpoint("A-SH-1234567890", null))
        assertNull(Telemetry.endpoint("", null))
        assertNull(Telemetry.endpoint("not-a-key", null))
    }

    @Test
    fun nothingIsQueuedWithoutAKeyOrWhenTurnedOff() = runTest {
        val requests = mutableListOf<Telemetry.Request>()
        val prefs = Prefs(null)
        val t = make(this, prefs = prefs, requests = requests)
        t.track(Telemetry.Event.MacForgotten)
        assertTrue(t.queue.isEmpty())

        t.configure("A-EU-1234567890", null)
        prefs.shareStatistics = false
        t.track(Telemetry.Event.MacForgotten)
        t.flush()
        advanceUntilIdle()
        assertTrue(t.queue.isEmpty())
        assertTrue(requests.isEmpty())
    }

    @Test
    fun batchIsPostedInAptabaseFormat() = runTest {
        val requests = mutableListOf<Telemetry.Request>()
        val t = make(this, requests = requests)
        t.configure("A-EU-1234567890", null)
        t.track(Telemetry.Event.DictationCompleted(VoiceEngine.COMPUTER, Telemetry.SpeechLength.of(2.5)))
        t.flush()
        advanceUntilIdle()

        assertEquals(1, requests.size)
        val req = requests[0]
        assertEquals("https://eu.aptabase.com/api/v0/events", req.url)
        assertEquals("A-EU-1234567890", req.appKey)
        val events = JSONArray(req.body)
        assertEquals(1, events.length())
        val event = events.getJSONObject(0)
        assertEquals("dictation_completed", event.getString("eventName"))
        assertTrue(event.getString("sessionId").isNotEmpty())
        assertTrue(Regex("""^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$""").matches(event.getString("timestamp")))
        val props = event.getJSONObject("props")
        assertEquals("computer", props.getString("engine"))
        assertEquals("<5", props.getString("seconds"))
        assertEquals("app", props.getString("from"))
        val sys = event.getJSONObject("systemProps")
        assertEquals("Android", sys.getString("osName"))
        assertEquals("mau-telemetry@1", sys.getString("sdkVersion"))
        assertTrue(t.queue.isEmpty())
    }

    @Test
    fun serverErrorKeepsTheBatchAndRejectionDropsIt() = runTest {
        val requests = mutableListOf<Telemetry.Request>()
        val statuses = ArrayDeque<Int?>(listOf(503, 400))
        val t = make(this, statuses = statuses, requests = requests)
        t.configure("A-EU-1234567890", null)
        t.track(Telemetry.Event.MacForgotten)

        t.flush()
        advanceUntilIdle()
        assertEquals(listOf("mac_forgotten"), t.queue.map { it.eventName })

        t.flush()
        advanceUntilIdle()
        assertTrue(t.queue.isEmpty())
        assertEquals(2, requests.size)
    }

    @Test
    fun failureReasonsAreCoarse() {
        assertEquals(Telemetry.Reason.UNREACHABLE, Telemetry.Reason.of(MauException.Unreachable()))
        assertEquals(Telemetry.Reason.REJECTED, Telemetry.Reason.of(MauException.Rejected("the session /Users/me/secret is gone")))
        assertEquals(Telemetry.Reason.NETWORK, Telemetry.Reason.of(IOException("offline")))
        assertEquals(Telemetry.Reason.VOICE, Telemetry.Reason.of(VoiceException(Words.Text("Anything the user said"))))
        assertEquals(Telemetry.Agent.CLAUDE, Telemetry.Agent.of("claude"))
        assertEquals(Telemetry.Agent.CODEX, Telemetry.Agent.of("codex-app"))
        assertEquals(Telemetry.Agent.OTHER, Telemetry.Agent.of("my-private-agent"))
        assertEquals(Telemetry.Mode.PLAN, Telemetry.Mode.of("plan"))
        assertEquals(Telemetry.Mode.OTHER, Telemetry.Mode.of("something-new"))
        assertEquals(Telemetry.SessionState.WAITING, Telemetry.SessionState.of(Status.BLOCKED))
        assertEquals(listOf("0", "1", "2+", "2+"), listOf(0, 1, 2, 5).map { Telemetry.Count.of(it).raw })
        assertEquals(listOf("<5", "5-15", "5-15", "15-60", "60+"), listOf(1.0, 5.0, 14.9, 15.0, 60.0).map { Telemetry.SpeechLength.of(it).raw })
    }

    @Test
    fun testLaunchesSendNothing() {
        val scope = TestScope(StandardTestDispatcher())
        val t = make(scope)
        t.start(Prefs(null), Launch(ticket = "mau1:…"), underTest = false)
        assertNull(t.endpoint)
        t.start(Prefs(null), Launch(demo = true), underTest = false)
        assertNull(t.endpoint)
        t.start(Prefs(null), Launch(), underTest = true)
        assertNull(t.endpoint)
        t.start(Prefs(null), Launch(trace = true), underTest = false)
        assertNotNull(t.endpoint)
        // A later test launch clears an earlier normal start.
        t.start(Prefs(null), Launch(unpaired = true), underTest = false)
        assertNull(t.endpoint)
    }

    @Test
    fun turningItOffDropsWhatIsQueued() = runTest {
        val t = make(this)
        t.configure(Telemetry.APP_KEY, null)
        t.track(Telemetry.Event.MacForgotten)
        assertEquals(1, t.queue.size)
        t.isEnabled = false
        assertFalse(t.enabled.value)
        assertTrue(t.queue.isEmpty())
    }

    @Test
    fun pausedDemoCountsNothing() = runTest {
        val t = make(this)
        t.configure(Telemetry.APP_KEY, null)
        t.paused = true
        t.track(Telemetry.Event.MacForgotten)
        assertTrue(t.queue.isEmpty())
        t.paused = false
        t.track(Telemetry.Event.MacForgotten)
        assertEquals(1, t.queue.size)
    }

    @Test
    fun sessionIdRotatesAfterAnHourOfInactivity() = runTest {
        var now = 1_790_000_000_000L
        val t = make(this, clock = { now })
        t.configure(Telemetry.APP_KEY, null)
        t.track(Telemetry.Event.MacForgotten)
        now += 30 * 60_000L
        t.track(Telemetry.Event.SessionClosed)
        now += 61 * 60_000L
        t.track(Telemetry.Event.AgentStopped)

        assertEquals(3, t.queue.size)
        assertEquals(t.queue[0].sessionId, t.queue[1].sessionId)
        assertNotEquals(t.queue[1].sessionId, t.queue[2].sessionId)
    }

    @Test
    fun activeDayIsSentOncePerDayWithInstallAge() = runTest {
        val t = make(this)
        t.configure("A-EU-1234567890", null)
        val day0 = 1_790_000_000_000L
        t.trackActiveDay(day0, ZoneOffset.UTC)
        t.trackActiveDay(day0 + 3_600_000L, ZoneOffset.UTC)
        t.trackActiveDay(day0 + 86_400_000L * 3, ZoneOffset.UTC)
        t.trackActiveDay(day0 + 86_400_000L * 40, ZoneOffset.UTC)

        val sent = t.queue.filter { it.eventName == "active_day" }
        assertEquals(
            listOf(Telemetry.Value.Str("0"), Telemetry.Value.Str("2-7"), Telemetry.Value.Str("30+")),
            sent.map { it.props["install_age"] },
        )
    }

    @Test
    fun ageBuckets() {
        assertEquals(
            listOf("0", "1", "2-7", "2-7", "8-30", "8-30", "30+"),
            listOf(0, 1, 2, 7, 8, 30, 31).map { Telemetry.InstallAge.of(it).raw },
        )
    }

    @Test
    fun eventsSendOnlyEnumeratedWords() {
        val failed = Telemetry.Event.DictationFailed(
            VoiceEngine.OPEN_ROUTER,
            null,
            reason = Telemetry.DictationFailure.Error(Telemetry.Reason.NETWORK),
        )
        assertEquals("dictation_failed", failed.name)
        assertEquals(
            mapOf(
                "engine" to Telemetry.Value.Str("openRouter"),
                "from" to Telemetry.Value.Str("app"),
                "reason" to Telemetry.Value.Str("network"),
            ),
            failed.props,
        )
        val sent = Telemetry.Event.MessageSent(Telemetry.Input.VOICE, images = Telemetry.Count.MANY, agent = Telemetry.Agent.OTHER)
        assertEquals(
            mapOf(
                "input" to Telemetry.Value.Str("voice"),
                "from" to Telemetry.Value.Str("app"),
                "images" to Telemetry.Value.Str("2+"),
                "agent" to Telemetry.Value.Str("other"),
            ),
            sent.props,
        )
        assertEquals(
            mapOf("kind" to Telemetry.Value.Str("choice"), "from" to Telemetry.Value.Str("app")),
            Telemetry.Event.QuestionAnswered(Telemetry.AnswerKind.CHOICE).props,
        )
        assertEquals(listOf("<5", "5-30", "5-30", "30+"), listOf(0.5, 5.0, 29.9, 30.0).map { Telemetry.PairTime.of(it).raw })
    }

    @Test
    fun batchAutoFlushesAndDrainsMultiBatchQueue() = runTest {
        val requests = mutableListOf<Telemetry.Request>()
        val t = make(this, requests = requests)
        t.configure("A-EU-1234567890", null)
        repeat(Telemetry.BATCH_SIZE + 5) { t.track(Telemetry.Event.MacForgotten) }
        advanceUntilIdle()

        assertEquals(2, requests.size)
        assertEquals(Telemetry.BATCH_SIZE, JSONArray(requests[0].body).length())
        assertEquals(5, JSONArray(requests[1].body).length())
        assertTrue(t.queue.isEmpty())
    }

    @Test
    fun queueLimitDropsOldestAndNetworkExceptionKeepsBatch() = runTest {
        var fail = true
        val requests = mutableListOf<Telemetry.Request>()
        val t = Telemetry(
            prefs = Prefs(null),
            scope = this,
            nowMs = { 1_790_000_000_000L },
            system = { system },
            send = { req ->
                requests += req
                if (fail) throw IOException("offline")
                200
            },
        )
        t.configure("A-EU-1234567890", null)
        t.track(Telemetry.Event.SessionClosed)
        t.flush()
        advanceUntilIdle()
        assertEquals(listOf("session_closed"), t.queue.map { it.eventName })

        // Fill beyond QUEUE_LIMIT while offline: queue stays bounded.
        repeat(Telemetry.QUEUE_LIMIT + 10) { t.track(Telemetry.Event.AgentStopped) }
        advanceUntilIdle()
        assertTrue(t.queue.size <= Telemetry.QUEUE_LIMIT)
        fail = false
    }

    @Test
    fun optOutDuringInFlightFailureDoesNotRequeue() = runTest {
        val gate = CompletableDeferred<Int?>()
        val t = Telemetry(
            prefs = Prefs(null),
            scope = this,
            nowMs = { 1_790_000_000_000L },
            system = { system },
            send = { gate.await() },
        )
        t.configure("A-EU-1234567890", null)
        t.track(Telemetry.Event.MacForgotten)
        t.flush()
        // Disable while the request is in flight, then fail with 503.
        t.isEnabled = false
        gate.complete(503)
        advanceUntilIdle()
        assertTrue(t.queue.isEmpty())
    }
}
