package com.relsett.mau.ui

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/**
 * What the sessions list keeps across launches (@AppStorage in ios/App/SessionsView.swift): the
 * tab, the groups folded to their header, and the computer picked above the list. Nothing in it
 * says what a session is called; group keys are the computer's space ids and folder paths, and
 * they stay on the phone (no backup).
 */
class ListPrefs(private val prefs: SharedPreferences?) {
    enum class Tab { Recent, Spaces }

    var tab by mutableStateOf(prefs?.getString(TAB, null)?.let { runCatching { Tab.valueOf(it) }.getOrNull() } ?: Tab.Recent)
        private set

    fun choose(t: Tab) {
        tab = t
        prefs?.edit()?.putString(TAB, t.name)?.apply()
    }

    /** Groups folded to their header, by `SessionList.Group.key`. */
    var folded by mutableStateOf(prefs?.getStringSet(FOLDED, null)?.toSet() ?: emptySet())
        private set

    fun fold(key: String, on: Boolean) {
        folded = if (on) folded + key else folded - key
        prefs?.edit()?.putStringSet(FOLDED, folded)?.apply()
    }

    /** Sessions of one computer only: "" every computer, "mac" the primary's, else a computer's 16 hex digits. */
    var host by mutableStateOf(prefs?.getString(HOST, null) ?: "")
        private set

    fun pick(h: String) {
        host = h
        prefs?.edit()?.putString(HOST, h)?.apply()
    }

    companion object {
        /** A new key, as on iOS ("sessionsTab2"): Recent is the default. */
        private const val TAB = "sessionsTab2"
        private const val FOLDED = "foldedGroups"
        private const val HOST = "hostFilter"
        const val FILE = "list"
        /** The demo's, apart: trying it leaves the list of your computers as it was. */
        const val DEMO_FILE = "list-demo"

        fun of(context: Context, demo: Boolean) = ListPrefs(context.getSharedPreferences(if (demo) DEMO_FILE else FILE, Context.MODE_PRIVATE))
    }
}
