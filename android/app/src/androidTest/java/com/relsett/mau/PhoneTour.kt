package com.relsett.mau

import android.util.Log
import android.view.KeyEvent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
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
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TestName
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters
import java.io.File

/**
 * Full real-phone tour of the Android app against its own Mac (matching ios/UITests/MauPhoneTour.swift
 * for every feature Android has), run by `scripts/phone-test-android`. Every screen it passes is a
 * screenshot (`-e shots 1`), named in order. The Mac's own sessions are only read; anything that
 * types, sends, stops, renames or closes happens in a session the tour starts in `-e sandbox`
 * (an absolute folder under ~/mau-sandbox) and closes again.
 *
 * It pairs under the test identity with `-e ticket` (a code of the Mac's, `mau pair`; once that
 * identity is known, an old code does), so the owner's identity, drafts, outbox and list stay as
 * they were. Skipped without `-e ticket`; the steps that write also need `-e sandbox`.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class PhoneTour {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val test = TestName()

    private val args = InstrumentationRegistry.getArguments()
    private val ticket: String? = args.getString("ticket")
    private val sandbox: String? = args.getString("sandbox")?.trimEnd('/')
    private val speechWav: String? = args.getString("speech")
    private val sandboxHolder: String = args.getString("holder") ?: "herdr"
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
        val dir = File(i.targetContext.getExternalFilesDir(null), "shots").apply { mkdirs() }
        File(dir, "%s-%03d-%s.png".format(test.methodName, step, name)).outputStream().use {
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

    private fun count(m: SemanticsMatcher) = compose.onAllNodes(m, useUnmergedTree = true).fetchSemanticsNodes().size

    private fun has(tag: String, text: String? = null): Boolean =
        exists(if (text == null) hasTestTag(tag) else hasTestTag(tag) and (hasText(text, substring = true) or hasAnyDescendant(hasText(text, substring = true))))

    private fun wait(tag: String, text: String? = null, ms: Long = 10_000): Boolean =
        runCatching { compose.waitUntil(ms) { has(tag, text) } }.isSuccess

    private fun tag(tag: String): SemanticsNodeInteraction = compose.onAllNodes(hasTestTag(tag), useUnmergedTree = true).onFirst()

    /** A message that is exactly `s` (the agent's reply; the message asking for it only contains it). */
    private fun reply(s: String) = exists(
        hasText(s) or hasText("$s.") or SemanticsMatcher("line '$s'") { node ->
            val texts = node.config.getOrElseNullable(SemanticsProperties.Text) { null } ?: return@SemanticsMatcher false
            texts.any { t ->
                t.text.lines().any { line ->
                    val trimmed = line.trim()
                    trimmed.equals(s, ignoreCase = true) || trimmed.equals("$s.", ignoreCase = true)
                }
            }
        },
    )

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

    /** Waits for a reply whose text matches `pattern` (case-insensitive). */
    private fun waitMatch(pattern: Regex, seconds: Int, name: String): Boolean {
        val matcher = SemanticsMatcher("matches $pattern") { node ->
            val texts = node.config.getOrElseNullable(SemanticsProperties.Text) { null } ?: return@SemanticsMatcher false
            texts.any { pattern.matches(it.text.trim()) }
        }
        for (i in 0 until seconds) {
            if (exists(matcher) && !has("form")) { shot("$name-came"); return true }
            if (has("question-card") && exists(choice("Yes"))) {
                compose.onAllNodes(choice("Yes"), useUnmergedTree = true).onFirst().performClick()
                say("answered a question")
                Thread.sleep(2000)
            }
            if (i % 15 == 14) shot("$name-waiting-${i + 1}s")
            Thread.sleep(1000)
        }
        note("$name: nothing matching $pattern in $seconds s")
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

    /**
     * Opens New Session aimed at `sandbox` in a new Herdr workspace, picks `agent`, starts it and
     * accepts an initial folder-trust question if the agent asks one. Never starts outside `sandbox`.
     */
    private fun startSandbox(agent: String, vararg extraLaunch: Pair<String, String>): Boolean {
        val dir = sandbox ?: return false
        start("MAU_OPEN_ROUTE" to Routes.newSession(folder = dir, holder = sandboxHolder), *extraLaunch)
        val under = dir.replace(Regex("^/(Users|home)/[^/]+"), "~")
        if (!wait("folder", under, ms = 30_000)) { note("$agent: sandbox folder not in New session"); return false }
        // Wait for capabilities to load so the agent switch and localized holder names are ready.
        if (!wait("agent-$agent", ms = 30_000)) { note("$agent: agent button not found"); return false }
        if (agent != "claude") {
            tag("agent-$agent").performClick()
            Thread.sleep(500)
        }
        // A space of its own, not a tab in one of the owner's: the folder stays the sandbox.
        if (wait("space", ms = 10_000)) {
            tag("space").performScrollTo().performClick()
            val made = hasTestTag("place-row") and (hasText(Ui.string(R.string.new_workspace)) or hasAnyDescendant(hasText(Ui.string(R.string.new_workspace))))
            if (runCatching { compose.waitUntil(10_000) { exists(made) } }.isSuccess) {
                compose.onAllNodes(made, useUnmergedTree = true).onFirst().performScrollTo().performClick()
                if (wait("space-name", ms = 5_000)) {
                    tag("space-name").performTextReplacement("mau-tour-${dir.substringAfterLast('/')}")
                    hideKeyboard()
                } else note("$agent: no Name for a new space")
            } else {
                back()
                note("$agent: no New workspace among the spaces")
                return false
            }
        }
        if (!wait("folder", under, ms = 5_000)) { note("$agent: chosen folder isn't the sandbox: not starting"); return false }
        if (has("prompt")) note("$agent: New Session still asks for the first message")
        if (!runCatching { compose.waitUntil(15_000) { exists(hasTestTag("start") and isEnabled()) } }.isSuccess) {
            note("$agent: Start button stayed disabled")
            shot("$agent-start-disabled")
            return false
        }
        shot("$agent-new-filled")
        tag("start").performClick()
        say("started $agent in $dir")
        if (!wait("composer", ms = 60_000)) { shot("$agent-not-open"); note("$agent: the session did not open"); return false }
        shot("$agent-opened")
        for (i in 0 until 8) {
            if (has("question-card") && exists(choice("Yes"))) {
                compose.onAllNodes(choice("Yes"), useUnmergedTree = true).onFirst().performClick()
                say("answered a trust question")
                Thread.sleep(3000)
                break
            }
            Thread.sleep(1000)
        }
        return true
    }

    /** Closes any sessions running inside `sandbox` directly through the Mac backend (never touches owner sessions). */
    private fun closeSandboxSessions() {
        val dir = sandbox ?: return
        runCatching {
            val left = model { m -> m.sessions.value.filter { it.cwd.trimEnd('/') == dir || it.cwd.startsWith("$dir/") }.map { it.id } }
            val app = model { it }
            for (id in left) {
                runCatching { runBlocking(Dispatchers.IO) { app.backend.close(id) } }.onFailure { note("could not close $id: ${it.message}") }
            }
            if (left.isNotEmpty()) say("closed ${left.size} sandbox session(s)")
        }
    }

    // A. The list and Settings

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
        val holder = listOf("herdr", "herdr-gui", "codex-app", "tmux").firstOrNull { has("tab-$it") }
        if (holder != null) {
            tag("tab-$holder").performClick()
            Thread.sleep(800)
            shot("holder-$holder")
        } else note("no holder tabs")
        // A workspace opened (its sessions, only read) and back.
        if (has("workspace")) {
            tag("workspace").performClick(); Thread.sleep(800); shot("workspace")
            if (wait("session-row", ms = 5_000)) {
                tag("session-row").performTouchInput { longClick() }
                if (wait("menu-rename", ms = 3_000)) shot("row-menu") else note("no menu on a long press")
                back()
            } else note("an empty workspace")
            tag("back").performClick(); Thread.sleep(600)
        } else note("no workspace rows")
        tag("tab-recent").performClick()
        // Settings: voice, relays, computers, licenses, statistics toggle.
        tag("menu").performClick()
        if (wait("menu-voice")) {
            shot("settings")
            tag("menu-statistics").assertIsOn()
            tag("menu-statistics").performClick()
            tag("menu-statistics").assertIsOff()
            tag("menu-statistics").performClick()
            tag("menu-statistics").assertIsOn()
            tag("menu-voice").performClick(); Thread.sleep(1000); shot("voice-settings")
            back()
            tag("menu-relays").performClick(); Thread.sleep(1500); shot("relays")
            back()
            tag("menu-hosts").performClick(); Thread.sleep(1000); shot("computers")
            back()
            tag("menu-licenses").performScrollTo().performClick(); Thread.sleep(1000); shot("licenses")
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
            back()
            Thread.sleep(800)
            shot("s$i-back")
        }
    }

    // D. A sandbox Claude session: send, suggestions, queue, form, file, dictation, attach, stop, rename, close

    @Test fun testD_sandboxClaude() {
        val dir = sandbox
        assumeTrue("needs -e sandbox", dir != null)
        assertTrue("started claude", startSandbox("claude", "MAU_FAKE_DICTATION" to "Reply with exactly: dictated|2"))
        try {
            send("Reply with exactly: tour hello")
            assertTrue("claude first reply", waitFor("tour hello", 120, "claude-first"))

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
            assertTrue("claude queued reply", waitFor("queued ok", 180, "claude-queue"))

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
        } finally {
            closeSandboxSessions()
        }
    }

    // E. Codex: send, stop, apply_patch + changes, session settings (model & effort)

    @Test fun testE_sandboxCodex() {
        assumeTrue("needs -e sandbox", sandbox != null)
        assertTrue("started codex", startSandbox("codex"))
        try {
            send("Reply with exactly: codex hello")
            assertTrue("codex first reply", waitFor("codex hello", 150, "codex-first"))

            // Stop during a shell sleep.
            send("Run `sleep 30` in the shell, then reply with exactly: codex slept")
            hideKeyboard()
            Thread.sleep(5000)
            if (wait("stop", ms = 25_000)) {
                shot("codex-working")
                if (has("stop")) {
                    tag("stop").performClick()
                    Thread.sleep(5000)
                    shot("codex-stopped")
                }
            } else note("codex: no Stop while working")

            // Edit via apply_patch and inspect Changes card.
            send("Create codex-notes.md with two short lines about rivers using your apply_patch tool. Then reply with exactly: patch done")
            hideKeyboard()
            assertTrue("codex patch reply", waitFor("patch done", 150, "codex-patch"))
            if (wait("changes", ms = 15_000)) {
                tag("changes").performClick()
                if (wait("changes-list", ms = 5_000)) { shot("codex-changes"); back() }
            } else note("codex: no changes card after apply_patch")

            // Session settings: details, model and effort rows.
            tag("session-header").performClick()
            if (wait("session-settings", ms = 5_000)) {
                tag("session-settings").performClick()
                if (wait("settings-done", ms = 5_000)) {
                    Thread.sleep(1000)
                    shot("codex-details")
                    if (!has("model")) note("codex: no Model row in settings")
                    if (!has("effort")) note("codex: no Effort row in settings")
                    tag("settings-done").performClick()
                    Thread.sleep(800)
                }
            }
            back()
        } finally {
            closeSandboxSessions()
        }
    }

    // I. Oh My Pi: send, stop, file + changes, session settings + model catalog

    @Test fun testI_sandboxOmp() {
        assumeTrue("needs -e sandbox", sandbox != null)
        assertTrue("started omp", startSandbox("omp"))
        try {
            send("Reply with exactly: pi ready")
            assertTrue("omp first reply", waitFor("pi ready", 150, "omp-first"))

            // Stop during a shell sleep.
            send("Run `sleep 30` in the shell, then reply with exactly: omp slept")
            hideKeyboard()
            Thread.sleep(4000)
            if (wait("stop", ms = 25_000)) {
                shot("omp-working")
                if (has("stop")) {
                    tag("stop").performClick()
                    Thread.sleep(6000)
                    shot("omp-stopped")
                }
            } else note("omp: no Stop while working")

            // File written + changes card.
            send("Create poem.txt here with three short lines about mountains using your file-writing tool. Then reply with exactly: omp file done")
            hideKeyboard()
            assertTrue("omp file reply", waitFor("omp file done", 150, "omp-file"))
            if (wait("changes", ms = 15_000)) {
                tag("changes").performClick()
                if (wait("changes-list", ms = 5_000)) { shot("omp-changes"); back() }
            } else note("omp: no changes card after writing poem.txt")

            // Session settings: model catalog.
            tag("session-header").performClick()
            if (wait("session-settings", ms = 5_000)) {
                tag("session-settings").performClick()
                if (wait("settings-done", ms = 5_000)) {
                    Thread.sleep(1500)
                    shot("omp-details")
                    if (wait("model", ms = 10_000)) {
                        tag("model").performScrollTo().performClick()
                        Thread.sleep(1000)
                        shot("omp-models")
                        back()
                    } else note("omp: no Model row in settings")
                    tag("settings-done").performClick()
                    Thread.sleep(800)
                }
            }
            back()
        } finally {
            closeSandboxSessions()
        }
    }

    // N1. Picture attachment seen by Claude (MAU_TEST_PHOTO=1 attaches a teal image)

    @Test fun testN1_photo() {
        assumeTrue("needs -e sandbox", sandbox != null)
        assertTrue("started claude", startSandbox("claude", "MAU_TEST_PHOTO" to "1"))
        try {
            if (!wait("attached", ms = 10_000)) {
                note("no picture attached (MAU_TEST_PHOTO=1)")
                shot("n1-no-picture")
                return
            }
            shot("n1-attached")
            send("What is the main colour of the attached picture? Reply with one lowercase word only.")
            hideKeyboard()
            Thread.sleep(2000)
            shot("n1-sent")
            assertTrue(
                "Claude recognised the teal picture",
                waitMatch(Regex("^(teal|cyan|turquoise|aqua|blue|blue-green|green)\\.?$", RegexOption.IGNORE_CASE), 150, "n1-colour"),
            )
            back()
        } finally {
            closeSandboxSessions()
        }
    }

    // N3. Continue a past sandbox conversation from New Session

    @Test fun testN3_continue() {
        val dir = sandbox
        assumeTrue("needs -e sandbox", dir != null)
        val run = dir!!.substringAfterLast('/')
        start("MAU_OPEN_ROUTE" to Routes.newSession(folder = dir, holder = sandboxHolder))
        if (!wait("folder", ms = 30_000)) return note("no folder in New session")
        if (wait("agent-claude", ms = 30_000)) { tag("agent-claude").performClick(); Thread.sleep(500) }
        // Keep the resumed conversation in a sandbox workspace, never one of the owner's.
        if (wait("space", ms = 10_000)) {
            tag("space").performScrollTo().performClick()
            val made = hasTestTag("place-row") and (hasText(Ui.string(R.string.new_workspace)) or hasAnyDescendant(hasText(Ui.string(R.string.new_workspace))))
            if (runCatching { compose.waitUntil(10_000) { exists(made) } }.isSuccess) {
                compose.onAllNodes(made, useUnmergedTree = true).onFirst().performScrollTo().performClick()
                if (wait("space-name", ms = 5_000)) {
                    tag("space-name").performTextReplacement("mau-tour-$run")
                    hideKeyboard()
                }
            } else {
                back()
                note("n3: no New workspace among the spaces")
                return
            }
        }
        val past = hasTestTag("past-session") and hasAnyDescendant(hasText(run, substring = true))
        val found = runCatching { compose.waitUntil(20_000) { exists(past) } }.isSuccess
        shot("n3-continue-list")
        if (!found) {
            note("no past sandbox conversation for '$run' in Continue (run testD_sandboxClaude first)")
            tag("bar-close").performClick()
            return
        }
        try {
            compose.onAllNodes(past, useUnmergedTree = true).onFirst().performScrollTo().performClick()
            assertTrue("continued session opened", wait("composer", ms = 60_000))
            Thread.sleep(4000)
            shot("n3-opened")
            send("Reply with exactly: continued ok")
            hideKeyboard()
            assertTrue("continued session replied", waitFor("continued ok", 120, "n3-reply"))
            back()
        } finally {
            closeSandboxSessions()
        }
    }

    // N7. Background and reconnect: app returns from Home without getting stuck offline

    @Test fun testN7_reconnect() {
        start()
        if (!wait("session-row", ms = 30_000)) return note("no sessions")
        tag("session-row").performClick()
        assertTrue("session opened", wait("session", ms = 10_000))
        Thread.sleep(2000)
        shot("n7-open")
        // Send the app to the background for 15 seconds, then bring the same activity back to front.
        InstrumentationRegistry.getInstrumentation().sendKeyDownUpSync(KeyEvent.KEYCODE_HOME)
        say("in background 15 s")
        Thread.sleep(15_000)
        shell("am start --activity-reorder-to-front -n com.relsett.mau/.MainActivity")
        Thread.sleep(2000)
        shot("n7-back-2s")
        val online = runCatching {
            compose.waitUntil(25_000) { model { it.connection.state.value is ConnState.Online } && !has("connection-lost") }
        }.isSuccess
        shot("n7-back-online")
        assertTrue("reconnected after background", online)
        back()
    }

    // N8. Real computer Whisper dictation (Mac transcribes a real 16 kHz mono WAV pushed to the phone)

    @Test fun testN8_dictateOnComputer() {
        val wav = speechWav
        assumeTrue("needs -e speech <wav> (generated by scripts/phone-test-android)", wav != null && File(wav).isFile)
        val out = File(InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null), "transcribe.txt")
        out.delete()
        start("MAU_TRANSCRIBE_FILE" to wav!!)
        val got = runCatching { compose.waitUntil(120_000) { out.isFile && out.length() > 0 } }.isSuccess
        shot("n8-transcribed")
        assertTrue("computer wrote transcribe.txt within 120 s", got)
        val line = out.readText().trim()
        say("computer Whisper result: $line")
        assertFalse("computer Whisper failed: $line", line.startsWith("failed\t"))
        assertTrue("expected 'hello' or 'android' in Whisper output: $line", line.lowercase().let { "hello" in it || "android" in it })
    }

    // P. Agent files: Markdown + HTML WebView cards under the message, and Session → Files

    @Test fun testP_agentFiles() {
        assumeTrue("needs -e sandbox", sandbox != null)
        assertTrue("started claude", startSandbox("claude"))
        try {
            send("Write two files in this folder: report.md with the heading '# Sea report' and two short lines under it, and page.html, a small HTML page whose h1 says Sea page. Then reply with Markdown links to both files, using their absolute paths.")
            hideKeyboard()
            val card = hasTestTag("file-card")
            var found = false
            for (i in 0 until 180) {
                if (count(card) >= 2) { found = true; break }
                if (has("question-card") && exists(choice("Yes"))) {
                    compose.onAllNodes(choice("Yes"), useUnmergedTree = true).onFirst().performClick()
                    say("answered a question")
                    Thread.sleep(2000)
                }
                if (i % 15 == 14) shot("p-waiting-${i + 1}s")
                Thread.sleep(1000)
            }
            assertTrue("two file cards appeared", found)
            shot("p-cards")

            val md = hasTestTag("file-card") and hasAnyDescendant(hasText("report.md"))
            assertTrue("report.md card exists", exists(md))
            compose.onAllNodes(md, useUnmergedTree = true).onLast().performClick()
            assertTrue("report.md opened as markdown", wait("file-markdown", "Sea report", ms = 30_000))
            shot("p-markdown")
            back()

            val html = hasTestTag("file-card") and hasAnyDescendant(hasText("page.html"))
            assertTrue("page.html card exists", exists(html))
            compose.onAllNodes(html, useUnmergedTree = true).onLast().performClick()
            assertTrue("page.html opened in file viewer", wait("file-content", ms = 30_000))
            assertTrue("page.html offers Load from the web", wait("file-remote", ms = 5_000))
            shot("p-html")
            back()

            // Session → Files list.
            tag("session-header").performClick()
            assertTrue("Files menu item", wait("session-files", ms = 5_000))
            tag("session-files").performClick()
            assertTrue("at least 2 session files listed", runCatching { compose.waitUntil(15_000) { count(hasTestTag("session-file")) >= 2 } }.isSuccess)
            shot("p-files-list")
            tag("session-file").performClick()
            assertTrue("file opened from session files list", wait("file-content", ms = 30_000))
            shot("p-files-list-open")
            back()
            back()
            back()
        } finally {
            closeSandboxSessions()
        }
    }

    // R2. Settings → Relays on the real phone: ours, host picker, standing, bad address, remove & restore

    @Test fun testR2_relays() {
        start()
        if (!wait("menu", ms = 30_000)) return note("no menu")
        tag("menu").performClick()
        assertTrue("Relays in Settings", wait("menu-relays"))
        tag("menu-relays").performClick()
        assertTrue("Mau relay listed", wait("relay-row", Ui.string(R.string.mau_relay)))
        val picker = SemanticsMatcher("host relay picker") {
            it.config.getOrElseNullable(SemanticsProperties.TestTag) { null }?.startsWith("relay-picker-") == true
        }
        assertTrue("host relay picker shown", runCatching { compose.waitUntil(5_000) { exists(picker) } }.isSuccess)
        if (!wait("relay-standing", ms = 10_000)) note("no relay standing shown")
        shot("r2-relays")

        // Bad relay address refused.
        tag("add-relay").performClick()
        assertTrue("relay url field", wait("relay-url"))
        tag("relay-url").performTextInput("not a relay")
        tag("relay-add").performClick()
        assertTrue("bad address refused", wait("relay-problem"))
        shot("r2-bad-address")
        back()

        // Remove Mau relay and put it back.
        tag("remove-relay").performClick()
        try {
            assertTrue("restore Mau relay shown", wait("restore-mau-relay"))
            shot("r2-without-ours")
            tag("restore-mau-relay").performClick()
            assertTrue("Mau relay restored", wait("relay-row", Ui.string(R.string.mau_relay)))
        } finally {
            if (has("restore-mau-relay")) {
                tag("restore-mau-relay").performClick()
                Thread.sleep(800)
            }
        }
        back()
        back()
    }

    // R3. Store & privacy checks: statistics toggle, privacy policy, Add computer cancel, OpenRouter disclosure

    @Test fun testR3_storeNotes() {
        start()
        if (!wait("menu", ms = 30_000)) return note("no menu")
        tag("menu").performClick()
        assertTrue("statistics toggle in Settings", wait("menu-statistics"))
        assertTrue("privacy policy in Settings", wait("menu-privacy"))
        shot("r3-privacy")

        // Computers → Add computer → Cancel returns to sessions.
        tag("menu-hosts").performClick()
        assertTrue("Add computer button", wait("add-host"))
        tag("add-host").performClick()
        assertTrue("Add computer pairing screen", wait("pairing-cancel"))
        shot("r3-add-computer")
        tag("pairing-cancel").performClick()
        assertTrue("back to list after cancel", wait("menu"))

        // Voice → OpenRouter disclosure (Cancel leaves Computer selected).
        tag("menu").performClick()
        assertTrue("Voice in Settings", wait("menu-voice"))
        tag("menu-voice").performClick()
        assertTrue("Voice engine picker", wait("voice-engine"))
        val computer = tag("voice-engine-computer")
        val wasComputer = runCatching { computer.assertIsSelected() }.isSuccess
        if (wasComputer) {
            tag("voice-engine-openRouter").performClick()
            if (wait("voice-cloud-cancel", ms = 3_000)) {
                shot("r3-voice-cloud-question")
                tag("voice-cloud-cancel").performClick()
                computer.assertIsSelected()
                assertFalse("key field hidden after cancel", has("voice-key"))
            } else {
                assertTrue("cloud disclosure shown", wait("voice-cloud-note"))
                shot("r3-voice-cloud-note")
                computer.performClick()
            }
        } else {
            assertTrue("cloud disclosure shown", wait("voice-cloud-note"))
            shot("r3-voice-cloud-note")
        }
        back()
        back()
    }

    // R4. The guide from Settings: all 3 pages and Done

    @Test fun testR4_guide() {
        start()
        if (!wait("menu", ms = 30_000)) return note("no menu")
        tag("menu").performClick()
        assertTrue("How it works in Settings", wait("menu-guide"))
        tag("menu-guide").performScrollTo().performClick()
        assertTrue("guide page 1", wait("guide-next"))
        shot("r4-guide-1")
        tag("guide-next").performClick()
        assertTrue("guide page 2 install command", wait("guide-command"))
        shot("r4-guide-2")
        tag("guide-next").performClick()
        assertTrue("guide page 3 Done", wait("guide-done"))
        shot("r4-guide-3")
        tag("guide-done").performClick()
        assertTrue("back in Settings", wait("settings"))
        back()
    }

    // R. A `! command` suggested by Claude: its Run button runs it and output comes back; long-press copies

    @Test fun testR_runCommand() {
        assumeTrue("needs -e sandbox", sandbox != null)
        assertTrue("started claude", startSandbox("claude"))
        try {
            send("Reply with exactly this line and nothing else: Run `! echo mau-run-\$((6*7))` to check.")
            hideKeyboard()
            var found = false
            for (i in 0 until 150) {
                if (has("run-command")) { found = true; break }
                if (has("question-card") && exists(choice("Yes"))) {
                    compose.onAllNodes(choice("Yes"), useUnmergedTree = true).onFirst().performClick()
                    Thread.sleep(2000)
                }
                if (i % 15 == 14) shot("r-waiting-${i + 1}s")
                Thread.sleep(1000)
            }
            assertTrue("run-command button appeared", found)
            shot("r-button")
            assertFalse("output absent before tapping Run", exists(hasText("mau-run-42", substring = true)))
            tag("run-command").performClick()
            Thread.sleep(1000)
            shot("r-tapped")
            assertTrue(
                "command output mau-run-42 came back",
                runCatching { compose.waitUntil(90_000) { exists(hasText("mau-run-42", substring = true)) } }.isSuccess,
            )
            shot("r-output")

            // Long press Claude's message text (above the Run button) shows Copy & Select.
            compose.onAllNodes(hasTestTag("message"), useUnmergedTree = true).onFirst()
                .performTouchInput { longClick(Offset(centerX, height * 0.2f)) }
            assertTrue("Copy menu item on long press", wait("menu-copy", ms = 5_000))
            shot("r-copy-menu")
            back()
            back()
        } finally {
            closeSandboxSessions()
        }
    }

    /** Renames the tour's session from the list, then closes it there. */
    private fun tidy() {
        val dir = sandbox ?: return
        if (!wait("session-row", ms = 10_000)) return note("no list to tidy in")
        val run = dir.substringAfterLast('/')
        fun only(): SemanticsMatcher? {
            Thread.sleep(1500)
            shot("list")
            val mine = hasTestTag("session-row") and (
                hasAnyDescendant(hasText("mau-tour-$run", substring = true)) or
                    hasAnyDescendant(hasText("$run · ", substring = true))
                )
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
        if (!runCatching { compose.waitUntil(60_000) { model { it.connection.state.value is ConnState.Online && it.sessions.value.isNotEmpty() } } }.isSuccess) {
            return note("no list from the Mac: the sandbox ($dir) may still hold sessions")
        }
        Thread.sleep(3000)
        closeSandboxSessions()
    }
}
