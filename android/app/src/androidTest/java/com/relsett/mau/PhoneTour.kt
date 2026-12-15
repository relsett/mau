package com.relsett.mau

import android.util.Log
import android.view.KeyEvent
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.test.swipeUp
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.relsett.mau.core.ConnState
import com.relsett.mau.ui.Routes
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TestName
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/**
 * A tour of the app on the real phone against its own Mac (ios/UITests/MauPhoneTour.swift, for
 * what Android has), run by `scripts/phone-test-android`. Every screen it passes is a screenshot
 * (`-e shots 1`), named in order. The Mac's sessions are only read; anything that types, sends,
 * stops, renames or closes happens in a session the tour starts in `-e sandbox` (an absolute
 * folder under ~/mau-sandbox) and closes again.
 *
 * It pairs under the test identity with `-e ticket` (a code of the Mac's, `mau pair`; once that
 * identity is known, an old code does), so the owner's identity, drafts, outbox and list stay as
 * they were. Skipped without `-e ticket`; the steps that write also need `-e sandbox`.
 * Problems that are not the tour's own failures are notes ("TOUR NOTE" in logcat), as on iOS.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class PhoneTour {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val test = TestName()

    private val args = InstrumentationRegistry.getArguments()
    private val ticket: String? = args.getString("ticket")
    private val sandbox: String? = args.getString("sandbox")?.trimEnd('/')
    private val notes = mutableListOf<String>()
    private var step = 0
    private var scenario: ActivityScenario<MainActivity>? = null

    @Before fun setUp() {
        assumeTrue("needs -e ticket (scripts/phone-test-android)", ticket != null)
    }

    @After fun tearDown() {
        scenario?.close()
        say("notes: ${notes.size}")
        for (n in notes) say("  NOTE $n")
    }

    // Helpers

    private fun say(s: String) = Log.i("TOUR", s)

    private fun note(s: String) {
        say("NOTE $s")
        notes += s
    }

    /**
     * A screenshot (`-e shots 1`), numbered in the order taken. Not `Shots.take`: its
     * `waitForIdleSync` never returns while a live list keeps the main thread busy.
     */
    private fun shot(name: String) {
        step += 1
        if (args.getString("shots") != "1") return
        compose.waitForIdle()
        Thread.sleep(400)
        val i = InstrumentationRegistry.getInstrumentation()
        val bitmap = i.uiAutomation.takeScreenshot() ?: return
        val dir = java.io.File(i.targetContext.getExternalFilesDir(null), "shots").apply { mkdirs() }
        java.io.File(dir, "%s-%03d-%s.png".format(test.methodName, step, name)).outputStream().use {
            bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it)
        }
        say("shot $step $name")
    }

    private val extras: Array<Pair<String, String>> get() = arrayOf("MAU_TICKET" to ticket!!)
    /** What the app was started with (`start`): its model is read by them. */
    private var launched: Array<Pair<String, String>> = emptyArray()

    private fun <T> model(read: (AppModel) -> T): T = Ui.model(*launched, read = read)

    /** The app under the test identity, on its list (or `route` over it), once the Mac answers. */
    private fun start(vararg more: Pair<String, String>) {
        launched = arrayOf(*extras, *more)
        scenario = Ui.launch(*launched)
        val online = runCatching {
            compose.waitUntil(60_000) { model { it.connection.state.value is ConnState.Online } }
        }.isSuccess
        if (!online) note("the Mac did not answer in 60 s (the path to the relay drops at times: run again)")
    }

    private fun exists(m: SemanticsMatcher) = compose.onAllNodes(m, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

    private fun has(tag: String, text: String? = null): Boolean =
        exists(if (text == null) hasTestTag(tag) else hasTestTag(tag) and (hasText(text, substring = true) or hasAnyDescendant(hasText(text, substring = true))))

    private fun wait(tag: String, text: String? = null, ms: Long = 10_000): Boolean =
        runCatching { compose.waitUntil(ms) { has(tag, text) } }.isSuccess

    private fun tag(tag: String): SemanticsNodeInteraction = compose.onAllNodes(hasTestTag(tag), useUnmergedTree = true).onFirst()

    /** A message that is exactly `s` (the agent's reply; the message asking for it only contains it). */
    private fun reply(s: String) = exists(hasText(s) or hasText("$s."))

    private fun back() {
        InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        compose.waitForIdle()
        Thread.sleep(500)
    }

    private fun shell(command: String) {
        InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(command).close()
    }

    /** The keyboard down, without a Back that could leave the screen when there is none. */
    private fun hideKeyboard() {
        scenario?.onActivity { a ->
            a.getSystemService(android.view.inputmethod.InputMethodManager::class.java)
                ?.hideSoftInputFromWindow(a.window.decorView.windowToken, 0)
        }
        Thread.sleep(300)
    }

    /** A choice of the agent's question ("choice-<key>") whose words start with `words`. */
    private fun choice(words: String) = SemanticsMatcher("a choice starting '$words'") { node ->
        node.config.getOrElseNullable(SemanticsProperties.TestTag) { null }?.startsWith("choice-") == true
    } and hasAnyDescendant(hasText(words, substring = true))

    /** Waits for the reply `s`, answering the folder-trust question on the way ("Yes…", never "No"). */
    private fun waitFor(s: String, seconds: Int, name: String): Boolean {
        for (i in 0 until seconds) {
            // Not a form's option of the same words: the agent's own reply, once the form is gone.
            if (reply(s) && !has("form")) { shot("$name-came"); return true }
            if (has("question-card") && exists(choice("Yes"))) {
                shot("$name-question")
                compose.onAllNodes(choice("Yes"), useUnmergedTree = true).onFirst().performClick()
                say("answered a question")
                Thread.sleep(2000)
            }
            if (i % 15 == 14) shot("$name-waiting-${i + 1}s")
            Thread.sleep(1000)
        }
        note("$name: '$s' did not come in $seconds s")
        shot("$name-timeout")
        return false
    }

    private fun type(s: String) {
        if (!wait("composer")) return note("no composer")
        tag("composer").performTextReplacement(s)
    }

    private fun send(s: String) {
        type(s)
        if (!wait("send", ms = 5_000)) return note("no Send after typing")
        tag("send").performClick()
        say("sent: $s")
    }

    /** The Mac's sessions on screen that are not the tour's, by title. */
    private fun ownRows(n: Int): List<String> = model { m ->
        m.sessions.value.filter { s -> sandbox == null || !s.cwd.startsWith(sandbox) }.filter { !it.cwd.contains("mau-sandbox") }
            .take(n).map { Format.title(it.title) }
    }

    // A. The list

    @Test fun testA_list() {
        start()
        if (!wait("session-row", ms = 30_000)) return note("no sessions")
        shot("list")
        repeat(3) { i ->
            compose.onAllNodes(hasTestTag("sessions"), useUnmergedTree = true).onFirst().performTouchInput { swipeUp() }
            shot("list-down-${i + 1}")
        }
        repeat(4) { compose.onAllNodes(hasTestTag("sessions"), useUnmergedTree = true).onFirst().performTouchInput { swipeDown() } }
        // The first holder's tab (Herdr's, when the Mac runs it).
        val holder = listOf("herdr", "codex-app", "tmux").firstOrNull { has("tab-$it") }
        if (holder != null) {
            tag("tab-$holder").performClick()
            Thread.sleep(800)
            shot("holder-$holder")
        } else note("no holder tabs")
        if (has("project")) {
            tag("project").performClick(); Thread.sleep(600); shot("project-folded")
            tag("project").performClick(); Thread.sleep(600); shot("project-unfolded")
        } else note("no group headers")
        if (has("more-sessions")) { tag("more-sessions").performClick(); Thread.sleep(600); shot("more-sessions") }
        tag("session-row").performTouchInput { longClick() }
        if (wait("menu-rename", ms = 3_000)) shot("row-menu") else note("no menu on a long press")
        back()
        tag("tab-recent").performClick()
        // Settings: voice and its way back.
        tag("menu").performClick()
        if (wait("menu-voice")) {
            shot("settings")
            tag("menu-voice").performClick(); Thread.sleep(1000); shot("voice-settings")
            back()
            tag("menu-relays").performClick(); Thread.sleep(1500); shot("relays")
            back()
            tag("menu-hosts").performClick(); Thread.sleep(1000); shot("computers")
            back()
        } else note("no Settings")
    }

    // B. A new session, looked at and cancelled

    @Test fun testB_newSessionSheet() {
        start()
        if (!wait("new-session", ms = 30_000)) return note("no + button")
        tag("new-session").performClick()
        if (!wait("folder", ms = 30_000)) note("no folder in 30 s")
        shot("new")
        for (agent in listOf("codex", "omp", "claude")) {
            if (has("agent-$agent")) { tag("agent-$agent").performClick(); Thread.sleep(500); shot("new-$agent") } else note("no agent $agent")
        }
        if (wait("model", ms = 15_000)) { tag("model").performScrollTo().performClick(); Thread.sleep(800); shot("new-model"); back() } else note("no Model row")
        // Under the agents, where it runs.
        for (holder in listOf("tmux", "herdr-gui", "herdr")) {
            if (has("holder-$holder")) { tag("holder-$holder").performScrollTo().performClick(); Thread.sleep(500); shot("new-holder-$holder") }
        }
        if (!has("holder-herdr")) note("no Herdr TUI on the switch")
        if (wait("space", ms = 5_000)) {
            tag("space").performScrollTo().performClick(); Thread.sleep(800); shot("new-spaces")
            // The holder's spaces, then a new one: picked, it asks its name.
            val made = hasTestTag("place-row") and (hasText(Ui.string(R.string.new_workspace)) or hasAnyDescendant(hasText(Ui.string(R.string.new_workspace))))
            if (exists(made)) {
                compose.onAllNodes(made, useUnmergedTree = true).onFirst().performScrollTo().performClick()
                if (wait("space-name", ms = 5_000)) { tag("space-name").performTextInput("Just looking"); shot("new-space-named"); hideKeyboard() } else note("no Name for a new space")
            } else { note("no New workspace among the spaces"); back() }
        } else note("no Workspace row")
        if (has("folder")) {
            tag("folder").performScrollTo().performClick(); Thread.sleep(800); shot("new-folders")
            if (wait("other-folder", ms = 10_000)) {
                tag("other-folder").performScrollTo().performClick()
                if (wait("browse-row", ms = 15_000)) shot("browse-home") else note("the folder browser showed nothing")
                if (has("folder-filter")) { tag("folder-filter").performTextInput("mau"); Thread.sleep(800); shot("browse-filtered") }
                // The keyboard first, then the browser.
                repeat(3) { if (has("choose-folder")) back() }
            } else note("no Other… row")
            if (has("other-folder")) back()
        } else note("no Folder row")
        if (has("prompt")) note("New Session still asks for the first message")
        if (has("past-session")) { tag("past-session").performScrollTo(); shot("new-continue") }
        tag("bar-close").performClick()
        Thread.sleep(800)
        shot("after-new")
        if (has("new-session-sheet")) note("Cancel left the sheet open")
    }

    // C. The Mac's own sessions, only read

    @Test fun testC_readSessions() {
        start()
        if (!wait("session-row", ms = 30_000)) return note("no sessions")
        val n = args.getString("sessions")?.toIntOrNull() ?: 3
        for ((i, name) in ownRows(n).withIndex()) {
            val row = hasTestTag("session-row") and hasAnyDescendant(hasText(name))
            if (!exists(row)) { note("row gone: $name"); continue }
            say("open $name")
            compose.onAllNodes(row, useUnmergedTree = true).onFirst().performScrollTo().performClick()
            if (!wait("session", ms = 10_000)) { note("$name: did not open"); continue }
            Thread.sleep(2500)
            shot("s$i-open")
            if (has("session-header")) {
                tag("session-header").performClick()
                if (wait("session-settings", ms = 3_000)) {
                    tag("session-settings").performClick()
                    if (wait("settings-done", ms = 5_000)) { Thread.sleep(800); shot("s$i-details"); tag("settings-done").performClick(); Thread.sleep(800) }
                } else back()
            } else note("$name: no header")
            if (has("steps")) {
                compose.onAllNodes(hasTestTag("steps"), useUnmergedTree = true).onLast().performClick()
                Thread.sleep(800); shot("s$i-steps-open")
            }
            if (has("changes")) {
                tag("changes").performClick()
                if (wait("changes-list", ms = 3_000)) { shot("s$i-changes"); back() }
            }
            // Nothing typed here: these are the owner's live agents (the composer is tried in D).
            back()
            Thread.sleep(800)
            shot("s$i-back")
        }
    }

    // D. A sandbox Claude session: everything that writes, then renamed and closed

    @Test fun testD_sandboxClaude() {
        val dir = sandbox
        assumeTrue("needs -e sandbox", dir != null)
        start("MAU_OPEN_ROUTE" to Routes.newSession(folder = dir, holder = "herdr"), "MAU_FAKE_DICTATION" to "Reply with exactly: dictated|2")
        // The Folder row shows the path under home as "~/…": the whole of it, not only the folder's name.
        val under = dir!!.replace(Regex("^/(Users|home)/[^/]+"), "~")
        if (!wait("folder", under, ms = 30_000)) return note("the sandbox folder is not in New session")
        // A space of its own, not a tab in one of the owner's: the folder stays the sandbox.
        if (wait("space", ms = 20_000)) {
            tag("space").performScrollTo().performClick()
            val made = hasTestTag("place-row") and (hasText(Ui.string(R.string.new_workspace)) or hasAnyDescendant(hasText(Ui.string(R.string.new_workspace))))
            if (!runCatching { compose.waitUntil(10_000) { exists(made) } }.isSuccess) { back(); return note("no New workspace among the spaces: not starting") }
            compose.onAllNodes(made, useUnmergedTree = true).onFirst().performScrollTo().performClick()
            if (!wait("space-name", ms = 5_000)) note("no Name for a new space")
        } else note("no Workspace row")
        // Only ever in the sandbox: the folder must still be it.
        if (!wait("folder", under, ms = 5_000)) return note("the chosen folder isn't the sandbox: not starting")
        if (has("prompt")) note("New Session still asks for the first message")
        shot("claude-new-filled")
        tag("start").performClick()
        say("started Claude in $dir")
        if (!wait("composer", ms = 60_000)) { shot("claude-not-open"); return note("the session did not open") }
        shot("claude-opened")
        // In a folder new to it the agent asks whether to trust it before it takes a message.
        for (i in 0 until 8) {
            if (has("question-card") && exists(choice("Yes"))) {
                compose.onAllNodes(choice("Yes"), useUnmergedTree = true).onFirst().performClick()
                say("answered a question")
                Thread.sleep(3000)
                break
            }
            Thread.sleep(1000)
        }
        // The first message, typed in the session like any other.
        send("Reply with exactly: tour hello")
        waitFor("tour hello", 120, "claude-first")

        // The composer: "/" and "@" suggestions, a long line, cleared (here, in the sandbox only).
        type("/co"); if (wait("suggestions", ms = 10_000)) shot("claude-slash") else note("no suggestions for /co")
        type("@no"); Thread.sleep(2500); shot("claude-at")
        type("A longer line that wraps onto a second and then a third line, to see the field grow with what is typed")
        Thread.sleep(500); shot("claude-typed")
        tag("composer").performTextClearance()
        hideKeyboard()

        // Working, with a message queued behind the turn.
        send("Write a 600-word essay about the sea, then reply with exactly: essay done")
        if (wait("stop", ms = 20_000)) shot("claude-working") else note("no Working card")
        send("After that, reply with exactly: queued ok")
        Thread.sleep(1500)
        shot("claude-queued")
        if (!has("send-now")) note("no Send now on the queued message")
        hideKeyboard()
        waitFor("queued ok", 180, "claude-queue")

        // A question form.
        send("Use the AskUserQuestion tool to ask me which color I like: red, green or blue. Then reply with exactly the color I chose, in lower case.")
        hideKeyboard()
        if (wait("form-question", ms = 90_000)) {
            Thread.sleep(1000); shot("claude-form")
            if (has("form-option-2")) { tag("form-option-2").performClick(); Thread.sleep(500); shot("claude-form-picked") } else note("form without options")
            if (has("form-next")) { tag("form-next").performClick(); Thread.sleep(2000); shot("claude-form-sent") }
        } else if (has("question-card")) {
            compose.onAllNodes(SemanticsMatcher("a choice") { it.config.getOrElseNullable(SemanticsProperties.TestTag) { null }?.startsWith("choice-") == true }, useUnmergedTree = true)[1].performClick()
            shot("claude-chose")
        } else { note("no question for AskUserQuestion"); shot("claude-no-question") }
        waitFor("green", 90, "claude-answer")

        // A file: the changes card, the file from its card under the message.
        send("Create notes.md here with a heading and three short bullet lines about the sea, then reply with exactly: file done at <its full path>")
        hideKeyboard()
        if (waitFor("file done at $dir/notes.md", 120, "claude-file")) {
            if (wait("changes", ms = 10_000)) {
                tag("changes").performClick()
                if (wait("changes-list", ms = 5_000)) { shot("claude-changes"); back() }
            } else note("no changes card after a file was written")
            val card = hasTestTag("file-card") and hasAnyDescendant(hasText("notes.md"))
            if (!exists(card)) note("no card for notes.md under the message")
            else {
                compose.onAllNodes(card, useUnmergedTree = true).onLast().performClick()
                if (wait("file-markdown", ms = 20_000) || wait("file-content", ms = 1_000)) shot("claude-notes") else note("notes.md did not open")
                back()
            }
        }

        // The session's settings and files.
        tag("session-header").performClick()
        if (wait("session-files", ms = 3_000)) {
            tag("session-files").performClick(); Thread.sleep(1500); shot("claude-files"); back()
        }
        tag("session-header").performClick()
        if (wait("session-settings", ms = 3_000)) {
            tag("session-settings").performClick()
            if (wait("settings-done", ms = 5_000)) { Thread.sleep(800); shot("claude-details"); tag("settings-done").performClick(); Thread.sleep(800) }
        }

        // Dictation: the take (MAU_FAKE_DICTATION) goes to the session.
        if (wait("mic", ms = 5_000)) {
            tag("mic").performClick()
            Thread.sleep(800); shot("claude-dictating")
            if (has("dictation-done")) tag("dictation-done").performClick()
            waitFor("dictated", 90, "claude-dictation")
        } else note("no mic")

        // The attach menu.
        tag("attach").performClick()
        if (wait("attach-photo", ms = 3_000)) { shot("claude-attach-menu"); back() } else note("no attach menu")

        // Stop.
        send("Write a 1500-word essay about the history of sailing.")
        hideKeyboard()
        if (wait("stop", ms = 30_000)) {
            Thread.sleep(2000)
            tag("stop").performClick()
            Thread.sleep(1000); shot("claude-stopping")
            if (!runCatching { compose.waitUntil(30_000) { !has("stop") } }.isSuccess) note("Stop did not stop the turn")
            shot("claude-stopped")
        } else note("no Stop while working")

        back()
        tidy()
    }

    /** Renames the tour's session from the list, then closes it there. */
    private fun tidy() {
        val dir = sandbox ?: return
        if (!wait("session-row", ms = 10_000)) return note("no list to tidy in")
        // The tour's row: the only card naming the run's folder ("and5 · Claude"); the newest, so
        // at the top of Recent. Nothing is renamed or closed unless exactly one card names it.
        // (Not through the search: text typed into it did not take while the test drove the app.)
        val run = dir.substringAfterLast('/')
        fun only(): SemanticsMatcher? {
            Thread.sleep(1500)
            shot("list")
            val mine = hasTestTag("session-row") and hasAnyDescendant(hasText("$run · ", substring = true))
            val n = compose.onAllNodes(mine, useUnmergedTree = true).fetchSemanticsNodes().size
            if (n != 1) { note("$n cards for the sandbox, not one: left as they are"); return null }
            return mine
        }
        val row = only() ?: return
        shot("sandbox-in-list")
        compose.onAllNodes(row, useUnmergedTree = true).onFirst().performTouchInput { longClick() }
        if (wait("menu-rename", ms = 3_000)) {
            tag("menu-rename").performClick()
            if (wait("rename-field", ms = 3_000)) {
                tag("rename-field").performTextReplacement("Phone tour")
                shot("rename")
                tag("rename-save").performClick()
                Thread.sleep(2500)
                shot("renamed")
            }
        } else note("no Rename on a long press")
        val again = only() ?: return
        if (!exists(again and hasAnyDescendant(hasText("Phone tour")))) note("the rename did not show in the list")
        compose.onAllNodes(again, useUnmergedTree = true).onFirst().performTouchInput { longClick() }
        if (wait("menu-close", ms = 3_000)) {
            tag("menu-close").performClick()
            if (wait("confirm-close", ms = 3_000)) {
                shot("close-confirm")
                tag("confirm-close").performClick()
                Thread.sleep(3000)
                shot("closed")
            }
        } else note("no Close on a long press")
    }

    // Z. Whatever the tour left open in its sandbox, closed through the Mac

    @Test fun testZ_cleanup() {
        val dir = sandbox
        assumeTrue("needs -e sandbox", dir != null)
        start()
        // The live list, not the one kept from before: a few seconds after the Mac answers.
        if (!runCatching { compose.waitUntil(60_000) { model { it.connection.state.value is ConnState.Online && it.sessions.value.isNotEmpty() } } }.isSuccess) {
            return note("no list from the Mac: the sandbox ($dir) may still hold sessions")
        }
        Thread.sleep(3000)
        // Only what runs in the sandbox's own folder (or below it): never a session of the owner's.
        val left = model { m -> m.sessions.value.filter { it.cwd.trimEnd('/') == dir || it.cwd.startsWith("$dir/") }.map { it.id } }
        val app = model { it }
        for (id in left) {
            runCatching { runBlocking(Dispatchers.IO) { app.backend.close(id) } }.onFailure { note("could not close $id: ${it.message}") }
        }
        say("closed ${left.size} left in the sandbox")
    }
}
