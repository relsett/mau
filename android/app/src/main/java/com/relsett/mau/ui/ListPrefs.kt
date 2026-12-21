package com.relsett.mau.ui

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/**
 * What the sessions list keeps across launches (@AppStorage in ios/App/SessionsView.swift): the
 * tab, the holders hidden in Settings and the computer picked above the list; and while the app
 * runs, where each list was scrolled to. Nothing in it says what a session is called. One for the
 * list and Settings, which hides holders from it.
 */
class ListPrefs(private val prefs: SharedPreferences?) {
    /**
     * "recent": one list of what ran lately, or a holder's sessions grouped its way (`Holders`).
     * "spaces", from before the holders had tabs (Workspaces), is the first holder's.
     */
    var tab by mutableStateOf(prefs?.getString(TAB, null)?.let(::fromBefore) ?: RECENT)
        private set

    fun choose(t: String) {
        tab = t
        prefs?.edit()?.putString(TAB, t)?.apply()
    }

    /** Holders hidden in Settings: their tab and their sessions, everywhere in the list. */
    var hidden by mutableStateOf(prefs?.getStringSet(HIDDEN, null)?.toSet() ?: emptySet())
        private set

    fun show(holder: String, on: Boolean) {
        hidden = if (on) hidden - holder else hidden + holder
        prefs?.edit()?.putStringSet(HIDDEN, hidden)?.apply()
    }

    // Keep the first visible item's key and offset even when navigation removes the list from
    // composition. LazyColumn follows that key through inserts and falls back to its index
    // when the row goes away. Search has its own, temporary list. `tab`: a tab, or a
    // workspace's screen (`Routes.workspace`).
    private val positions = mutableMapOf<Pair<String, String>, LazyListState>()

    fun position(host: String, tab: String): LazyListState =
        positions.getOrPut(host to tab) { LazyListState() }

    /** Sessions of one computer only: "" every computer, "mac" the primary's, else a computer's 16 hex digits. */
    var host by mutableStateOf(prefs?.getString(HOST, null) ?: "")
        private set

    fun pick(h: String) {
        host = h
        prefs?.edit()?.putString(HOST, h)?.apply()
    }

    companion object {
        const val RECENT = "recent"
        private const val SPACES = "spaces"

        /** The tab to show: the one picked while its holder is there, else Recent. */
        fun current(tab: String, holders: List<String>): String {
            if (tab == SPACES) return holders.firstOrNull() ?: RECENT
            return if (tab in holders) tab else RECENT
        }

        /** The tabs as they were kept before the holders had theirs ("Recent", "Spaces"). */
        private fun fromBefore(kept: String) = when (kept) {
            "Recent" -> RECENT
            "Spaces" -> SPACES
            else -> kept
        }

        /** A new key, as on iOS ("sessionsTab2"): Recent is the default. */
        private const val TAB = "sessionsTab2"
        private const val HIDDEN = "hiddenHolders"
        private const val HOST = "hostFilter"
        const val FILE = "list"
        /** The demo's, apart: trying it leaves the list of your computers as it was. */
        const val DEMO_FILE = "list-demo"

        fun of(context: Context, demo: Boolean) = ListPrefs(context.getSharedPreferences(if (demo) DEMO_FILE else FILE, Context.MODE_PRIVATE))
    }
}
