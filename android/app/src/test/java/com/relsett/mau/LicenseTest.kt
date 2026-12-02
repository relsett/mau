package com.relsett.mau

import com.relsett.mau.core.Standing
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Where the phone stands with our relays, from the server's answer (RelayLicenseTests' phases on iOS). */
class LicenseTest {
    private val now = 1_800_000_000L
    private val day = 24 * 3600L
    private fun standing(licensed: Boolean = false, trialEnds: Long = 0, until: Long = 0) = Standing(licensed, trialEnds, true, until)

    @Test fun phases() {
        assertNull(RelayStanding.of(null, now))
        // A grant or a computer's license; one until a date is licensed all the same.
        assertEquals(RelayStanding.Licensed, RelayStanding.of(standing(licensed = true), now))
        assertEquals(RelayStanding.Licensed, RelayStanding.of(standing(licensed = true, trialEnds = now - day, until = now + day), now))
        assertEquals(RelayStanding.NotStarted, RelayStanding.of(standing(), now))
        assertEquals(RelayStanding.Trial(14), RelayStanding.of(standing(trialEnds = now + 14 * day), now))
        assertEquals(RelayStanding.Trial(2), RelayStanding.of(standing(trialEnds = now + day + 1), now))
        assertEquals(RelayStanding.LastDay, RelayStanding.of(standing(trialEnds = now + day - 1), now))
        assertEquals(RelayStanding.Over, RelayStanding.of(standing(trialEnds = now), now))
    }

    @Test fun theTestsStandings() {
        for ((name, phase) in listOf("trial" to RelayStanding.Trial(5), "lastday" to RelayStanding.LastDay, "over" to RelayStanding.Over, "licensed" to RelayStanding.Licensed)) {
            assertEquals(name, phase, RelayStanding.of(RelayStanding.pretend(name, now), now))
        }
        assertNull(RelayStanding.pretend("bought", now))
    }
}
