package com.relsett.mau

import com.relsett.mau.core.AgentModel
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.Completion
import com.relsett.mau.core.Dir
import com.relsett.mau.core.FormAnswer
import com.relsett.mau.core.MauException
import com.relsett.mau.core.Heard
import com.relsett.mau.core.PastSession
import com.relsett.mau.core.Progress
import com.relsett.mau.core.RemoteFile
import com.relsett.mau.core.Role
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.SessionListener
import com.relsett.mau.core.Places
import com.relsett.mau.core.Space
import com.relsett.mau.core.TranscribeListener
import com.relsett.mau.core.Status
import com.relsett.mau.core.WatcherInterface
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

/** A computer that records what it was asked and fails when told to (FakeBackend in ios/Tests/MauTests.swift). */
class FakeBackend : Backend {
    data class Sent(val text: String, val session: String, val sentMs: Long)
    val sent = mutableListOf<Sent>()
    var failNext: Exception? = null

    override fun watch(session: String, chatFrom: ULong, chatKey: String?, listener: SessionListener): WatcherInterface? = null
    override suspend fun send(text: String, session: String, sentMs: Long) {
        sent += Sent(text, session, sentMs)
        failNext?.let {
            failNext = null
            throw it
        }
    }
    override suspend fun upload(name: String, path: String, session: String) = "/Users/me/.config/mau/uploads/$name"
    override suspend fun key(key: String, session: String) {}
    override suspend fun answer(key: String, question: String?, session: String) {}
    override suspend fun answerForm(answers: List<FormAnswer>, requestId: String?, session: String) {}
    override suspend fun setMode(mode: String, session: String) {}
    override suspend fun complete(word: String, session: String): List<Completion> = throw MauException.Unreachable()
    override suspend fun taskOutput(path: String) = ""
    override suspend fun item(idx: ULong, session: String): ChatItem = throw MauException.Unreachable()
    override suspend fun image(path: String, host: String?): File? = null
    override suspend fun fileInfo(path: String, session: String): RemoteFile = throw MauException.Unreachable()
    override suspend fun fetchFile(path: String, session: String, have: Long?, dest: String, progress: Progress): RemoteFile = throw MauException.Unreachable()
    override suspend fun rename(session: String, title: String) {}
    override suspend fun close(session: String) {}
    override suspend fun folders() = emptyList<String>()
    override suspend fun capabilities(host: String?) = com.relsett.mau.core.Capabilities(emptyList(), emptyList(), emptyMap())
    override suspend fun places() = Places(emptyList(), null, null)
    override suspend fun dir(path: String) = Dir(path, emptyList())
    override suspend fun recent() = emptyList<PastSession>()
    override suspend fun newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?) = "new"
    override suspend fun transcribe(path: String, session: String, languages: List<String>, listener: TranscribeListener): Heard = throw MauException.Unreachable()
    override suspend fun keepDictation(id: String, at: Long, text: String, engine: String, path: String) {}
}

private fun msg(idx: Int, role: Role, text: String, at: Long = 0) = ChatItem(idx.toULong(), role, text, null, at, null, false)
private fun chat(vararg items: ChatItem, resume: Int, key: String? = null) = SessionEvent.Chat(items.toList(), false, key, resume.toULong())
private fun storage() = MacStorage("abcdef0123456789", Files.createTempDirectory("mau").toFile())

/** Messages never lost (OutboxTests in ios/Tests/MauTests.swift). */
class OutboxTest {
    private fun model(scope: CoroutineScope): Pair<AppModel, FakeBackend> {
        val fake = FakeBackend()
        return AppModel(Connection(null, scope), SessionList(), fake, null, scope) to fake
    }

    @Test fun questionTapUsesTheCurrentState() {
        val s = SessionStore("demo:1", null)
        val idle = SessionEvent.State(Status.IDLE, emptyList(), null, null, null)
        s.checkQuestion = true
        s.apply(listOf(idle))
        assertTrue(s.questionClosed)
        s.apply(listOf(idle.copy(status = Status.BLOCKED)))
        assertFalse(s.questionClosed)
        s.checkQuestion = true
        s.apply(listOf(idle.copy(status = Status.BLOCKED), idle))
        assertFalse(s.questionClosed)
        s.checkQuestion = true
        s.apply(listOf(SessionEvent.Gone))
        assertTrue(s.gone)
        assertFalse(s.checkQuestion)
        assertTrue(s.form == null)
    }

    @Test fun onlyAChangedFormConfirmsAnAnswer() = runBlocking {
        val s = SessionStore("demo:1", null)
        val form = Demo.form(false)
        val asking = SessionEvent.State(Status.BLOCKED, emptyList(), null, null, form)
        s.apply(listOf(asking))
        assertFalse(s.submitForm(form, waitMs = 20) {
            s.apply(listOf(asking.copy(activity = "Working")))
            assertTrue(s.formSending)
            s.submitForm(form) { error("duplicate submission") }
        })
        assertFalse(s.formSending)
        assertTrue(s.submitForm(form) {
            s.apply(listOf(asking.copy(form = null, status = Status.WORKING)))
        })
        assertFalse(s.formSending)
    }

    @Test fun sendCarriesTheTimeOfPressing() = runBlocking {
        val (model, fake) = model(this)
        val s = model.store("tmux:%1")
        val before = System.currentTimeMillis()
        model.send("hi", s)!!.await()
        assertEquals(1, fake.sent.size)
        assertEquals("tmux:%1", fake.sent[0].session)
        assertTrue(fake.sent[0].sentMs in before..System.currentTimeMillis())
        assertTrue("a session without chat drops it once the computer has it", s.outbox.isEmpty())
    }

    @Test fun refusedMessageFailsWithReasonAndRetryIsStampedAnew() = runBlocking {
        val (model, fake) = model(this)
        model.describe = { (it as? MauException.Rejected)?.text ?: "?" }
        val s = model.store("tmux:%1")
        fake.failNext = MauException.Rejected("message too old")
        assertEquals(AppModel.Delivery.Failed("message too old"), model.send("hi", s)!!.await())
        val failed = s.outbox.single()
        assertTrue(failed.failed)
        assertEquals("message too old", failed.error)
        delay(5)
        assertEquals(AppModel.Delivery.Delivered, model.retry(failed.id, s)!!.await())
        assertEquals(2, fake.sent.size)
        assertEquals("hi", fake.sent[1].text)
        assertTrue(fake.sent[1].sentMs > fake.sent[0].sentMs)
        assertTrue(s.outbox.isEmpty())
    }

    @Test fun attachmentsGoUpOnceAndTheMessageNamesThem() = runBlocking {
        val (model, fake) = model(this)
        val s = model.store("tmux:%1")
        model.send("look", s, listOf("a.jpg"))!!.await()
        assertEquals("look\n\n/Users/me/.config/mau/uploads/a.jpg", fake.sent.single().text)
    }

    @Test fun unconfirmedMessagesComeBackFailedAfterARestart() {
        val st = storage()
        SessionStore("tmux:%1", st).updateOutbox(listOf(Outgoing.new("on its way")))
        assertEquals(listOf(true), SessionStore("tmux:%1", st).outbox.map { it.failed })
    }

    /** Herdr gives a closed pane's id to a new pane: the failed messages of the session that had it must not show up in the new one. */
    @Test fun anEarlierSessionsOutboxStaysOutOfANewOne() {
        val st = storage()
        fun info(instance: String?) = SessionInfo("herdr:w1:p1", "herdr", "claude", "t", "/a", Status.IDLE, 1, true, 1, 0, 0, "", null, 0u, instance)
        SessionStore("herdr:w1:p1", st).updateOutbox(listOf(
            Outgoing.new("old", instance = "term_a").copy(failed = true),
            Outgoing.new("before instances").copy(failed = true),
        ))
        val list = SessionList()
        list.stores.use(st)
        list.set(listOf(info("term_a")))
        val s = list.stores.store("herdr:w1:p1")
        assertEquals(listOf("old", "before instances"), s.outbox.map { it.text })
        assertEquals(listOf("term_a", "term_a"), s.outbox.map { it.instance })
        // Another session under the same id: the earlier one's messages go, on disk too.
        list.set(listOf(info("term_b")))
        assertTrue(s.outbox.isEmpty())
        assertTrue(SessionStore("herdr:w1:p1", st).outbox.isEmpty())
        // A list without instances (an older host) leaves everything alone.
        s.updateOutbox(listOf(Outgoing.new("kept", instance = "term_b").copy(failed = true)))
        list.set(listOf(info(null)))
        assertEquals(listOf("kept"), s.outbox.map { it.text })
    }

    @Test fun aNewSessionFromThePhoneIgnoresTheListOfTheOneBefore() {
        val s = SessionStore("herdr:w1:p1", storage())
        s.belongs("term_a")
        s.updateOutbox(listOf(Outgoing.new("old", instance = "term_a").copy(failed = true)))
        s.startedAnew()
        assertTrue(s.outbox.isEmpty())
        assertNull(s.instance)
        s.updateOutbox(s.outbox + Outgoing.new("new", instance = s.instance))
        s.belongs("term_a")
        assertNull("the list from before the start", s.instance)
        s.belongs("term_b")
        assertEquals(listOf("new"), s.outbox.map { it.text })
        assertEquals(listOf("term_b"), s.outbox.map { it.instance })
    }

    /** A store let go and made again from disk while its message is on its way must not fail that message. */
    @Test fun aMessageOnItsWaySurvivesItsStore() {
        val st = storage()
        val list = SessionList()
        list.stores.use(st)
        val s = list.stores.store("tmux:%1")
        val o = Outgoing.new("on its way")
        s.updateOutbox(listOf(o))
        SessionStore.inFlight += o.id
        try {
            list.stores.evict(keeping = emptySet(), spare = 0)
            assertSame("not let go while a message is on its way", s, list.stores.current(s))
            list.stores.use(st)
            val again = list.stores.current(s)
            assertNotSame(s, again)
            assertEquals(listOf(o.id), again.outbox.map { it.id })
            assertEquals(listOf(false), again.outbox.map { it.failed })
        } finally {
            SessionStore.inFlight -= o.id
        }
    }

    @Test fun aWipedComputerTakesNoLateWrites() {
        val st = storage()
        val s = SessionStore("tmux:%1", st)
        s.updateOutbox(listOf(Outgoing.new("on its way")))
        st.wipe()
        s.failed(s.outbox[0].id, "no")
        s.draft = "late"
        assertFalse(st.dataDir.exists())
    }

    @Test fun peerMessagesDoNotMatchOrInvalidateOutbox() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.ASSISTANT, "hello"), key = "k", resume = 1)))
        val sent = System.currentTimeMillis() - 20_000
        val o = Outgoing.new("DONE: ok").copy(sentAt = sent, sentMs = sent)
        s.updateOutbox(listOf(o))
        s.delivered(o.id)
        val peer = ChatItem(1uL, Role.USER, "DONE: ok", null, System.currentTimeMillis(), null, false, "t77")
        s.apply(listOf(chat(peer, resume = 2)))
        assertEquals(1, s.outbox.size)
        assertFalse(s.outbox[0].failed)
        val o2 = Outgoing.new("DONE: ok").copy(sentAt = sent, sentMs = sent)
        s.updateOutbox(s.outbox + o2)
        s.delivered(o2.id)
        assertEquals(2, s.outbox.size)
    }

    @Test fun photosOfUnsentMessagesAreKept() {
        val st = storage()
        st.setOutbox(Outgoing.encode(listOf(
            Outgoing.new("look", listOf("a.jpg")).copy(failed = true),
            Outgoing.new("done", listOf("b.jpg"), deliveredAt = 1),
        )), "tmux:%1")
        assertEquals(setOf("a.jpg"), MacStorage.unsentUploads(st.dataDir.parentFile!!))
    }

    @Test fun whatYouTypedSurvivesTheSession() {
        val st = storage()
        st.setDraft("half a thought", "tmux:%3")
        st.setOutbox(Outgoing.encode(listOf(Outgoing.new("never arrived").copy(failed = true))), "tmux:%4")
        st.setOutbox(Outgoing.encode(listOf(Outgoing.new("arrived", deliveredAt = 1))), "tmux:%5")
        st.writeChat(byteArrayOf(1), "tmux:%3")
        st.prune(setOf("tmux:%1"), 1_000_000)
        val gone = st.prune(setOf("tmux:%1"), 1_000_000 + MacStorage.GRACE_MS + 1)
        assertEquals(setOf("tmux:%5"), gone)
        assertEquals("half a thought", st.draft("tmux:%3"))
        assertTrue(st.outbox("tmux:%4") != null)
        assertFalse("the cache still goes", st.chatFile("tmux:%3").exists())
    }

    /** A draft left by a session that ended does not show up in a new one under the same id. */
    @Test fun anEarlierSessionsDraftStaysOutOfANewOne() {
        val st = storage()
        val s = SessionStore("tmux:%12", st)
        s.draft = "before anyone knew"
        s.belongs("pid_1")
        assertEquals("before anyone knew", SessionStore("tmux:%12", st).draft)
        assertEquals("pid_1", st.draftInstance("tmux:%12"))
        SessionStore("tmux:%12", st).belongs("pid_2")
        assertEquals("", SessionStore("tmux:%12", st).draft)
    }

    @Test fun anOutboxReadsBackAsItWasWritten() {
        val box = listOf(
            Outgoing.new("multi\nline\ttab ü", listOf("a.jpg", "b_c.pdf"), "term_a"),
            Outgoing.new("").copy(failed = true, error = "why\nnot", remote = emptyList(), deliveredAt = 5),
        )
        assertEquals(box, Outgoing.decode(Outgoing.encode(box)))
        assertNull(Outgoing.decode("not an outbox".toByteArray()))
    }
}

/** The transcript's copy takes over a sent message (SessionStoreTests.testMessage* in ios/Tests). */
class SentMessagesTest {
    private val now get() = System.currentTimeMillis()

    @Test fun transcriptCopyReplacesADeliveredMessage() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.ASSISTANT, "hello"), resume = 1, key = "k")))
        val o = Outgoing.new("fix   the test")
        s.updateOutbox(listOf(o))
        s.delivered(o.id)
        assertEquals("kept until the transcript has it", 1, s.outbox.size)
        s.apply(listOf(chat(msg(1, Role.USER, "fix the test", now), resume = 2)))
        assertTrue(s.outbox.isEmpty())
        assertTrue("the copy takes the place of the sent message", 1uL in s.tookOver)
    }

    @Test fun messageInAnEmptyChatStaysUntilTheTranscriptHasIt() {
        val s = SessionStore("s", null)
        val o = Outgoing.new("first")
        s.updateOutbox(listOf(o))
        s.delivered(o.id)
        assertEquals(1, s.outbox.size)
        s.apply(listOf(chat(msg(0, Role.USER, "first", now), msg(1, Role.ASSISTANT, "ok"), resume = 2, key = "k")))
        assertTrue(s.outbox.isEmpty())
    }

    /** The transcript moved on without this one: it says it did not reach the chat (Retry, Edit, Delete), instead of sitting as "Sent" under everything newer. */
    @Test fun messageTheTranscriptSkippedSaysSoWhenANewerOneComes() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.ASSISTANT, "hello"), resume = 1, key = "k")))
        val sent = now - 20_000
        val o = Outgoing.new("lost in a dialog", now = sent)
        s.updateOutbox(listOf(o))
        s.delivered(o.id)
        // Something else of yours, a moment after it: may still come (typed on the computer).
        s.apply(listOf(chat(msg(1, Role.USER, "typed on the Mac", sent + 1000), resume = 2)))
        assertEquals(listOf(false), s.outbox.map { it.failed })
        s.apply(listOf(chat(msg(2, Role.USER, "a later one", now), resume = 3)))
        assertEquals(listOf(true), s.outbox.map { it.failed })
        assertEquals(SessionStore.notInChat, s.outbox.single().error)
        // A copy that comes after all still takes its place.
        s.apply(listOf(chat(msg(3, Role.USER, "lost in a dialog", now), resume = 4)))
        assertTrue(s.outbox.isEmpty())
    }

    /** After Stop, Claude Code put the stopped prompt back and an older host typed the next message after it: the chat has the two joined. That copy is this message's. */
    @Test fun aMessageJoinedToAnotherIsTakenByThatCopy() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.ASSISTANT, "hello"), resume = 1, key = "k")))
        val sent = now - 60_000
        s.updateOutbox(listOf(Outgoing.new("and now this", now = sent, deliveredAt = sent), Outgoing.new("ok", now = sent, deliveredAt = sent)))
        s.apply(listOf(chat(msg(1, Role.USER, "Write a poem about catsand now this", now), resume = 2)))
        assertEquals("a short one is not taken for the end of a word", listOf("ok"), s.outbox.map { it.text })
        // Queued ones Claude takes together.
        s.updateOutbox(listOf(Outgoing.new("first thing", now = sent, deliveredAt = sent), Outgoing.new("second thing", now = sent, deliveredAt = sent)))
        s.apply(listOf(chat(msg(2, Role.USER, "first thing\nsecond thing", now), resume = 3)))
        assertTrue(s.outbox.isEmpty())
    }

    /** A message the computer took before one that is already in the chat will not come: it says so (Retry, Edit, Delete), and Retry sends it as new. */
    @Test fun aMessagePassedByALaterOneSaysSo() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.ASSISTANT, "hello"), resume = 1, key = "k")))
        val sent = now - 60_000
        val lost = Outgoing.new("lost in a dialog", now = sent, deliveredAt = sent + 1_000)
        val later = Outgoing.new("a later one", now = sent + 30_000, deliveredAt = sent + 31_000)
        // Its photos still going up: the computer takes it after the later one.
        val slow = Outgoing.new("with photos", now = sent + 2_000, deliveredAt = sent + 40_000)
        s.updateOutbox(listOf(lost, slow, later))
        s.apply(listOf(chat(msg(1, Role.USER, "a later one", sent + 31_000), resume = 2)))
        assertEquals(listOf("lost in a dialog", "with photos"), s.outbox.map { it.text })
        assertEquals(listOf(true, false), s.outbox.map { it.failed })
        assertEquals(SessionStore.notInChat, s.outbox[0].error)
        assertTrue(s.retrying(lost.id))
        val again = s.outbox[0]
        assertNull(again.deliveredAt)
        assertFalse(again.failed)
        assertTrue(again.sentAt!! > sent)
    }

    /** Confirmed a quarter of an hour ago and never in the chat: it says so once the agent is not working (a long turn may still hold it queued). */
    @Test fun aMessageNeverSeenForAQuarterOfAnHourSaysSo() {
        val s = SessionStore("s", null)
        val old = Outgoing.new("long ago", now = now - 1_001_000, deliveredAt = now - 1_000_000)
        val recent = Outgoing.new("just now", deliveredAt = now)
        s.updateOutbox(listOf(old, recent))
        s.status = Status.WORKING
        s.apply(listOf(chat(msg(0, Role.ASSISTANT, "news"), resume = 1, key = "k")))
        assertEquals(listOf(false, false), s.outbox.map { it.failed })
        s.status = Status.IDLE
        s.apply(listOf(chat(msg(1, Role.ASSISTANT, "done"), resume = 2)))
        assertEquals(listOf(true, false), s.outbox.map { it.failed })
    }

    @Test fun queuedMessagesTakeTheirOwnPlaces() {
        val s = SessionStore("s", null)
        s.apply(listOf(chat(msg(0, Role.ASSISTANT, "hello"), resume = 1, key = "k")))
        val a = Outgoing.new("first", now = now - 60_000)
        val b = Outgoing.new("second", now = now - 50_000)
        s.updateOutbox(listOf(a, b))
        s.delivered(a.id)
        s.delivered(b.id)
        s.apply(listOf(chat(msg(1, Role.USER, "first", now), resume = 2)))
        assertEquals(listOf("second"), s.outbox.map { it.text })
        assertEquals("sent after the first: it comes next", listOf(false), s.outbox.map { it.failed })
        s.apply(listOf(chat(msg(2, Role.USER, "second", now), resume = 3)))
        assertTrue(s.outbox.isEmpty())
        assertEquals(setOf(1uL, 2uL), s.tookOver)
    }

    @Test fun chatlessSessionLetsTheMessageGo() {
        val s = SessionStore("s", null)
        val o = Outgoing.new("ls")
        s.updateOutbox(listOf(o))
        s.delivered(o.id, chatless = true)
        assertTrue(s.outbox.isEmpty())
    }

    @Test fun photosStandForTheirPaths() {
        val t = UserText.of("look at this /Users/me/.config/mau/uploads/x1.jpg [Image #2]", null, mapOf("x1.jpg" to "ours.jpg"))
        assertEquals("look at this", t.text)
        assertEquals(listOf("ours.jpg"), t.photos)
        assertEquals(1, t.missing)
    }
}

/** The composer's words and the question card's labels. */
class ComposingTest {
    @Test fun theWordBeingCompleted() {
        assertEquals("/mo", Composing.word("/mo"))
        assertNull(Composing.word("/model x"))
        assertEquals("@src/ma", Composing.word("look at @src/ma"))
        assertNull(Composing.word("look at @src/main "))
        assertNull(Composing.word("plain words"))
        assertEquals("look at @src/main.kt ", Composing.accept("look at @src/ma", "@src/main.kt"))
        assertEquals("/model ", Composing.accept("/mo", "/model"))
    }

    @Test fun whatSendSends() {
        assertEquals("hi\nthere", Composing.message("hi\nthere\n\n", 0))
        assertNull(Composing.message("  \n", 0))
        assertEquals("", Composing.message("", 1))
    }

    @Test fun choicesInThePhonesWords() {
        assertTrue(Composing.refuses("No, and tell Claude what to do differently (esc)"))
        assertFalse(Composing.refuses("Nothing to add"))
        assertTrue(Composing.asksForWords("No, and tell Claude what to do differently"))
        assertEquals("No, and tell Claude what to do differently", Composing.plain("No, and tell Claude what to do differently (esc)"))
        assertEquals("Yes, allow all edits", Composing.plain("Yes, allow all edits (shift+tab)"))
        assertEquals("- old\n+ new\nctx", Composing.compact("-     old\n+     new\n   ctx"))
    }
}
