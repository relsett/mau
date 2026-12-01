package com.relsett.mau

import com.relsett.mau.core.ConnState

/**
 * How the link to the computer stands, for the line under the list's title (LinkState in
 * ios/App/RootView.swift). Said only when it is not fine: "Connecting…" only once it lasts,
 * nothing when online, "No connection" with Try again when it is down or the computer has not
 * answered for a while.
 */
enum class LinkState {
    Fine, Connecting, Offline;

    companion object {
        /** How long a state other than Fine waits before it is said: a quick reconnect never flashes. */
        const val SAY_AFTER_MS = 1200L

        fun of(state: ConnState, lost: Boolean): LinkState = when {
            state is ConnState.Online -> Fine
            // The unpaired card says it instead.
            state is ConnState.Unpaired -> Fine
            lost -> Offline
            state is ConnState.Connecting -> Connecting
            else -> Offline
        }
    }
}
