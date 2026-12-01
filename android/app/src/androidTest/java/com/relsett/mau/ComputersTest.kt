package com.relsett.mau

import android.Manifest
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.rule.GrantPermissionRule
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Settings → Computers with computers that are nowhere (MAU_UNPAIRED: a test identity, nothing
 * kept): rename one, add another and give up on it, forget the first.
 */
@RunWith(AndroidJUnit4::class)
class ComputersTest {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val camera: GrantPermissionRule = GrantPermissionRule.grant(Manifest.permission.CAMERA)

    private fun pair(code: String) {
        Ui.copy(code)
        compose.tag("scan-qr").performClick()
        compose.tag("paste-code").performClick()
    }

    private fun openComputers() {
        compose.waitFor("menu")
        compose.tag("menu").performClick()
        compose.tag("menu-hosts").performClick()
        compose.waitFor("computers")
    }

    @Test fun renameAddAndForget() {
        Ui.launch("MAU_UNPAIRED" to "1", "MAU_ADMISSION_MS" to "120000").use {
            // The name comes with the code.
            pair(Ui.nowhere('7', "Studio"))
            openComputers()
            compose.waitFor("host", "Studio")

            // Rename it.
            compose.tag("host").performClick()
            compose.tag("rename-host").performClick()
            compose.tag("host-name-field").performTextClearance()
            compose.tag("host-name-field").performTextInput("Desk")
            compose.tag("save-name").performClick()
            compose.tag("back").performClick()
            compose.waitFor("host", "Desk")

            // Add another: it is connecting until it answers; Cancel gives it up.
            compose.tag("add-host").performClick()
            compose.waitForText(Ui.string(R.string.add_computer))
            pair(Ui.nowhere('8', "Server"))
            compose.waitFor("connecting-host", Ui.string(R.string.connecting_to, "Server"))
            // Another code meanwhile: the first is given up, not said to be connected.
            pair(Ui.nowhere('9', "Lab"))
            compose.waitFor("connecting-host", Ui.string(R.string.connecting_to, "Lab"))
            compose.onAllNodes(hasTestTag("host-connected"), useUnmergedTree = true).assertCountEquals(0)
            compose.tag("pairing-cancel").performClick()
            compose.waitFor("sessions")
            openComputers()
            compose.onAllNodes(hasTestTag("host"), useUnmergedTree = true).assertCountEquals(1)

            // Forget the first: back to pairing.
            compose.tag("host").performClick()
            compose.tag("forget-host").performClick()
            compose.tag("confirm-forget").performClick()
            compose.waitFor("scan-qr")
        }
    }
}
