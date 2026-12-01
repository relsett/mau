package com.relsett.mau

import android.Manifest
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.rule.GrantPermissionRule
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The pairing screen, under MAU_UNPAIRED: whatever this phone has paired stays as it is, and what
 * is paired here goes under a test identity and is not kept.
 */
@RunWith(AndroidJUnit4::class)
class PairingTest {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val camera: GrantPermissionRule = GrantPermissionRule.grant(Manifest.permission.CAMERA)

    /** A code that is not one says so and stays on pairing, instead of a dead session list. */
    @Test fun aBadCodeStaysOnPairing() {
        Ui.launch("MAU_UNPAIRED" to "1").use {
            Ui.copy("mau1:abc")
            compose.tag("scan-qr").performClick()
            compose.tag("paste-code").performClick()
            compose.waitFor("pairing-error", Ui.string(R.string.not_a_code))
            compose.tag("scan-qr").assertIsDisplayed()
        }
    }

    /** As on iOS: the trial's length is on the pairing screen, and the demo is a tap away and back. */
    @Test fun tryTheDemoFromPairing() {
        Ui.launch("MAU_UNPAIRED" to "1").use {
            compose.waitFor("relay-price-note", "14")
            compose.tag("try-demo").performClick()
            compose.waitFor("demo-banner")
            compose.waitForText("Fix flaky login test on CI")
            compose.tag("leave-demo").performClick()
            compose.waitFor("scan-qr")
        }
    }

    /** A computer that never answers: the sessions wait for it, then pairing comes back saying so. */
    @Test fun aComputerThatDoesNotAnswer() {
        Ui.launch("MAU_UNPAIRED" to "1", "MAU_ADMISSION_MS" to "4000").use {
            Ui.copy(Ui.nowhere(name = "Nowhere"))
            compose.tag("scan-qr").performClick()
            compose.tag("paste-code").performClick()
            compose.waitFor("sessions")
            compose.waitFor("connecting")
            compose.waitFor("pairing-error", Ui.string(R.string.no_answer), ms = 15_000)
            compose.tag("try-demo").assertIsDisplayed()
        }
    }

    /** The scanner always has a way out. */
    @Test fun theScannerCloses() {
        Ui.launch("MAU_UNPAIRED" to "1").use {
            compose.tag("scan-qr").performClick()
            compose.waitFor("paste-code")
            compose.tag("bar-close").performClick()
            compose.waitFor("scan-qr")
        }
    }
}
