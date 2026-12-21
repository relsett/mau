package com.relsett.mau

import com.relsett.mau.core.Standing

/**
 * Where this phone stands with our relays (ios/App/RelayLicense.swift's `Phase`), as our server
 * says (push/license.go): its 14-day trial, a purchase in RuStore (`RelayPurchase.kt`), a license
 * the owner granted, or the license of a computer it is paired with (the computer names it).
 */
sealed interface RelayStanding {
    data object Licensed : RelayStanding
    /** The trial starts with the first connection through our relay. */
    data object NotStarted : RelayStanding
    data class Trial(val daysLeft: Int) : RelayStanding
    /** Less than a day left. */
    data object LastDay : RelayStanding
    data object Over : RelayStanding

    companion object {
        private const val DAY = 24 * 3600L

        /**
         * What the server's answer comes to at `nowSec` (Unix seconds); null before it answered.
         * A purchase the server has not had yet (`unsent`) shows as bought, as on iOS.
         */
        fun of(s: Standing?, nowSec: Long, unsent: Boolean = false): RelayStanding? {
            if (unsent) return Licensed
            if (s == null) return null
            if (s.licensed) return Licensed
            if (s.trialEnds == 0L) return NotStarted
            val left = s.trialEnds - nowSec
            return when {
                left <= 0 -> Over
                left < DAY -> LastDay
                else -> Trial(((left + DAY - 1) / DAY).toInt())
            }
        }

        /** MAU_DEMO_LICENSE=trial|lastday|over|licensed: a standing for the UI tests; nothing is asked. */
        fun pretend(name: String, nowSec: Long): Standing? = when (name) {
            "trial" -> Standing(licensed = false, trialEnds = nowSec + 5 * DAY - 60, enforced = true, until = 0, reason = null)
            "lastday" -> Standing(licensed = false, trialEnds = nowSec + DAY / 2, enforced = true, until = 0, reason = null)
            "over" -> Standing(licensed = false, trialEnds = nowSec - DAY, enforced = true, until = 0, reason = null)
            "licensed" -> Standing(licensed = true, trialEnds = 0, enforced = true, until = 0, reason = null)
            else -> null
        }

        /** How to run a relay of one's own: free for good. */
        const val OWN_RELAY_GUIDE = "https://github.com/relsett/mau#your-own-relay"
    }
}
