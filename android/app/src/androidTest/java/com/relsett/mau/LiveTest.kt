package com.relsett.mau

import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import com.relsett.mau.ui.Routes
import com.relsett.mau.core.ConnState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * New session, files and relays against a real test host (its code in `-e ticket`, a folder
 * of its own in `-e folder`, a file there in `-e file`; with `-e relay <url>`, a relay to move
 * the host to and back). Skipped without them. The session it starts is closed again.
 */
@RunWith(AndroidJUnit4::class)
class LiveTest {
    @get:Rule val compose = createEmptyComposeRule()

    private val args = InstrumentationRegistry.getArguments()
    private val ticket: String? = args.getString("ticket")
    private val folder: String? = args.getString("folder")

    private fun model(vararg extras: Pair<String, String>): AppModel {
        val launch = Launch(ticket = ticket, openRoute = extras.firstOrNull { it.first == "MAU_OPEN_ROUTE" }?.second)
        lateinit var m: AppModel
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            m = (Ui.context.applicationContext as MauApplication).model(launch, fresh = false)
        }
        return m
    }

    @Test fun startASessionAndOpenItsFile() {
        assumeTrue(ticket != null && folder != null)
        val dir = folder!!
        val file = args.getString("file")!!
        val route = Routes.newSession(folder = dir, holder = "herdr")
        var id: String? = null
        try {
            Ui.launch("MAU_TICKET" to ticket!!, "MAU_OPEN_ROUTE" to route).use {
                val m = model("MAU_OPEN_ROUTE" to route)
                compose.waitFor("folder", Format.folder(dir), ms = 30_000)
                compose.waitFor("model", ms = 20_000)
                // In a Herdr: a space of its own, not a tab in one that is there; the folder stays the one asked for.
                if (runCatching { compose.waitFor("space", ms = 20_000) }.isSuccess) {
                    compose.tag("space").performScrollTo().performClick()
                    val made = Ui.string(R.string.new_workspace)
                    compose.waitFor("place-row", made)
                    compose.onNode(hasTestTag("place-row") and (hasText(made) or hasAnyDescendant(hasText(made))), useUnmergedTree = true).performScrollTo().performClick()
                    compose.waitFor("space-name")
                    compose.waitFor("folder", Format.folder(dir))
                }
                Shots.take("live-new-session")
                val before = m.sessions.value.map { it.id }.toSet()
                compose.tag("start").performClick()
                // Its screen opens at once, and it is in the list under its own id.
                try {
                    compose.waitUntil(30_000) {
                        id = m.sessions.value.firstOrNull { it.id !in before && it.cwd.trimEnd('/') == dir.trimEnd('/') }?.id
                        id != null && compose.onAllNodes(hasTestTag("new-session-sheet"), useUnmergedTree = true).fetchSemanticsNodes().isEmpty()
                    }
                } catch (e: Throwable) {
                    Shots.take("live-start-failed")
                    val said = compose.onAllNodes(hasTestTag("start-error"), useUnmergedTree = true).fetchSemanticsNodes()
                        .joinToString { it.config.getOrElseNullable(androidx.compose.ui.semantics.SemanticsProperties.Text) { null }?.joinToString().orEmpty() }
                    throw AssertionError("no session: $said", e)
                }
                // Its first message is typed in the session; the agent names the file: the computer hands it over.
                compose.waitFor("composer", ms = 30_000)
                compose.tag("composer").performTextInput("The report is at $file")
                compose.waitFor("send")
                compose.tag("send").performClick()
                val started = id!!
                compose.waitUntil(30_000) { runBlocking(Dispatchers.IO) { runCatching { m.backend.fileInfo(file, started) }.isSuccess } }
            }
            Ui.launch("MAU_TICKET" to ticket, "MAU_OPEN_ROUTE" to Routes.file(file, id!!)).use {
                compose.waitFor("file-content", ms = 30_000)
                compose.waitForText("hello from the report")
                Shots.take("live-file")
            }
        } finally {
            // The session the test started is closed again, whatever happened.
            id?.let { started ->
                Ui.launch("MAU_TICKET" to ticket!!).use {
                    val m = model()
                    compose.waitUntil(30_000) { m.connection.state.value is ConnState.Online }
                    runBlocking(Dispatchers.IO) { m.backend.close(started) }
                }
            }
        }
    }

    private fun choose(relay: String) {
        compose.waitFor("relay-choice", relay)
        compose.onNode(hasTestTag("relay-choice") and hasAnyDescendant(hasText(relay)), useUnmergedTree = true).performClick()
    }

    /** The relay the host is on; with `-e relay`, the host moved there (checked from the phone first) and back. */
    @Test fun moveTheHostToAnotherRelayAndBack() {
        assumeTrue(ticket != null)
        val relay = args.getString("relay")
        Ui.launch("MAU_TICKET" to ticket!!, "MAU_OPEN_ROUTE" to Routes.RELAYS).use {
            compose.waitFor("relay-picker-", Ui.string(R.string.mau_relay), ms = 20_000)
            if (relay == null) return
            val m = model("MAU_OPEN_ROUTE" to Routes.RELAYS)
            compose.waitUntil(30_000) { m.connection.state.value is ConnState.Online }
            compose.tag("add-relay").performClick()
            compose.tag("relay-url").performTextInput(relay)
            compose.tag("relay-add").performClick()
            val name = relay.removePrefix("http://").removePrefix("https://").trimEnd('/')
            compose.waitFor("relay-row", name, ms = 30_000)
            compose.tag("relay-picker-").performClick()
            choose(name)
            compose.tag("confirm-move").performClick()
            compose.waitFor("relay-picker-", name, ms = 60_000)
            Shots.take("live-relays-moved")
            // Back to ours; the phone follows it.
            compose.waitUntil(60_000) { m.connection.state.value is ConnState.Online }
            compose.tag("relay-picker-").performClick()
            choose(Ui.string(R.string.mau_relay))
            compose.tag("confirm-move").performClick()
            compose.waitFor("relay-picker-", Ui.string(R.string.mau_relay), ms = 60_000)
            compose.waitUntil(60_000) { m.connection.state.value is ConnState.Online }
            // The phone's list as it was: the test's relay goes.
            InstrumentationRegistry.getInstrumentation().runOnMainSync {
                m.relays.state.value.own.filter { it.url.contains(name) }.forEach { m.relays.remove(it.url) }
            }
        }
    }
}
