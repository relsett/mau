package com.relsett.mau

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry

/** What the UI tests share: launching as the iOS tests set the launch environment, and the clipboard. */
object Ui {
    val context: Context get() = ApplicationProvider.getApplicationContext()

    /** The demo's list as on a first launch: Recent, every computer (a holder's tab hides quiet rows in workspaces). */
    fun freshList() {
        context.getSharedPreferences(com.relsett.mau.ui.ListPrefs.DEMO_FILE, 0).edit().clear().commit()
    }

    fun string(id: Int, vararg args: Any): String = context.getString(id, *args)

    /** The app started with `extras` (MAU_DEMO=1, …): a model of its own, nothing of the owner's touched. */
    fun launch(vararg extras: Pair<String, String>): ActivityScenario<MainActivity> {
        val intent = Intent(context, MainActivity::class.java)
        for ((k, v) in extras) intent.putExtra(k, v)
        return ActivityScenario.launch(intent)
    }

    /** The model of the app launched with `extras` (as `launch` started it), read on the main thread; never a new one. */
    fun <T> model(vararg extras: Pair<String, String>, read: (AppModel) -> T): T {
        val intent = Intent(context, MainActivity::class.java)
        for ((k, v) in extras) intent.putExtra(k, v)
        var out: T? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val m = (context.applicationContext as MauApplication).current(Launch.from(intent))
                ?: throw AssertionError("the app runs with other extras than " + extras.joinToString())
            out = read(m)
        }
        @Suppress("UNCHECKED_CAST")
        return out as T
    }

    /**
     * Waits until `done` holds for the app launched with `extras`, asking only the model (on the
     * main thread), never the screen. Polling the screen from the test while the app changes the
     * state it shows can lose that change on this phone: the screen then stays as it was (see
     * KNOWN-ISSUES, "ComposerTest.questionForm").
     */
    fun settle(vararg extras: Pair<String, String>, ms: Long = 10_000, done: (AppModel) -> Boolean) {
        val until = System.currentTimeMillis() + ms
        while (!model(*extras, read = done)) {
            if (System.currentTimeMillis() > until) throw AssertionError("the app's state did not settle in $ms ms")
            Thread.sleep(50)
        }
    }

    /** As if copied on the computer, for the scanner's Paste code. */
    fun copy(text: String) {
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("code", text))
        }
    }

    /** A code of a computer that is nowhere: pairing with it waits, then hears nothing. */
    fun nowhere(seed: Char = '7', name: String? = null) = "mau1:" + seed.toString().repeat(64) + "-" + "0".repeat(32) + (name?.let { "#$it" } ?: "")

    fun ComposeTestRule.waitFor(tag: String, text: String? = null, ms: Long = 10_000) {
        waitUntil(ms) {
            val words = text?.let { hasText(it, substring = true) or hasAnyDescendant(hasText(it, substring = true)) }
            onAllNodes(if (words == null) hasTestTag(tag) else hasTestTag(tag) and words, useUnmergedTree = true)
                .fetchSemanticsNodes().isNotEmpty()
        }
    }

    fun ComposeTestRule.waitForText(text: String, ms: Long = 10_000) {
        waitUntil(ms) { onAllNodes(hasText(text, substring = true), useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty() }
    }

    fun ComposeTestRule.tag(tag: String): SemanticsNodeInteraction = onNode(hasTestTag(tag), useUnmergedTree = true)
}
