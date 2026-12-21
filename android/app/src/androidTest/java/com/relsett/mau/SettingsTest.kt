package com.relsett.mau

import android.Manifest
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.rule.GrantPermissionRule
import com.relsett.mau.Ui.tag
import com.relsett.mau.Ui.waitFor
import com.relsett.mau.Ui.waitForText
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Settings and its pages against the demo, and the guide (MauDemoTests' testGuide* on iOS). */
@RunWith(AndroidJUnit4::class)
class SettingsTest {
    @get:Rule val compose = createEmptyComposeRule()
    @get:Rule val camera: GrantPermissionRule = GrantPermissionRule.grant(Manifest.permission.CAMERA)

    @Before fun fresh() = Ui.freshList()

    private fun openSettings() {
        compose.waitFor("menu")
        compose.tag("menu").performClick()
        compose.waitFor("settings")
    }

    @Test fun everyRow() {
        Ui.launch("MAU_DEMO" to "1").use {
            openSettings()
            for (t in listOf("menu-hosts", "menu-relays", "menu-statistics", "menu-privacy", "menu-guide", "menu-log", "menu-verbose", "menu-licenses")) compose.waitFor(t)
            compose.tag("menu-statistics").assertIsOn()
            compose.tag("menu-statistics").performClick()
            compose.tag("menu-statistics").assertIsOff()
            compose.tag("menu-statistics").performClick()
            compose.tag("menu-statistics").assertIsOn()
            Shots.take("settings")
        }
    }

    /** Ours can be taken out of the list and put back; an address that is none is said so, from the phone. */
    @Test fun relays() {
        Ui.launch("MAU_DEMO" to "1").use {
            openSettings()
            compose.tag("menu-relays").performClick()
            compose.waitFor("relay-row", Ui.string(R.string.mau_relay))
            Shots.take("relays")
            // The demo's computer is not there to move.
            compose.onAllNodes(hasTestTag("relay-picker-"), useUnmergedTree = true).assertCountEquals(0)
            compose.tag("remove-relay").performClick()
            compose.waitFor("restore-mau-relay")
            compose.onAllNodesWithTag("relay-row", useUnmergedTree = true).assertCountEquals(0)
            compose.tag("restore-mau-relay").performClick()
            compose.waitFor("relay-row", Ui.string(R.string.mau_relay))
            compose.tag("add-relay").performClick()
            compose.tag("relay-url").performTextInput("not a relay")
            compose.tag("relay-add").performClick()
            compose.waitFor("relay-problem", Ui.string(R.string.not_relay_address))
            Shots.take("relays-add")
        }
    }

    /**
     * Where the phone stands with our relay, under it in Relays (iOS's testDemoRelayScreen and
     * MauRelayLicenseTests; the purchase is `relayPurchase`): the trial, the last day, a license, and the
     * trial over with the free way on.
     */
    @Test fun relayStanding() {
        val cases = listOf(
            "trial" to Ui.context.resources.getQuantityString(R.plurals.relay_trial_days, 5, 5),
            "lastday" to Ui.string(R.string.relay_last_day),
            "licensed" to Ui.string(R.string.relay_licensed),
            "over" to Ui.string(R.string.relay_trial_over),
        )
        for ((name, words) in cases) {
            Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_LICENSE" to name).use {
                openSettings()
                compose.tag("menu-relays").performClick()
                compose.waitFor("relay-standing", words)
                if (name == "over") {
                    compose.waitFor("relay-own-guide", Ui.string(R.string.relay_own_free))
                    Shots.take("relays-trial-over")
                } else {
                    compose.onAllNodesWithTag("relay-own-guide", useUnmergedTree = true).assertCountEquals(0)
                }
            }
        }
        // The demo on its own says nothing of it: no computer of it is on our relay.
        Ui.launch("MAU_DEMO" to "1").use {
            openSettings()
            compose.tag("menu-relays").performClick()
            compose.waitFor("relay-row", Ui.string(R.string.mau_relay))
            compose.onAllNodesWithTag("relay-standing", useUnmergedTree = true).assertCountEquals(0)
        }
    }

    /**
     * The purchase where the store sells it (RuStore on a phone, `DemoStore` here): Buy with its
     * price and Restore while not licensed; Restore with nothing bought says so; a purchase
     * licenses the phone and both go. Without a store (a debug build, a test) neither shows.
     */
    @Test fun relayPurchase() {
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_LICENSE" to "trial").use {
            openSettings()
            compose.tag("menu-relays").performClick()
            compose.waitFor("relay-standing")
            compose.onAllNodesWithTag("relay-buy", useUnmergedTree = true).assertCountEquals(0)
            compose.onAllNodesWithTag("relay-restore", useUnmergedTree = true).assertCountEquals(0)
        }
        Ui.launch("MAU_DEMO" to "1", "MAU_DEMO_LICENSE" to "over", "MAU_DEMO_PRICE" to "1 000 ₽").use {
            openSettings()
            compose.tag("menu-relays").performClick()
            compose.waitFor("relay-buy", Ui.string(R.string.relay_buy))
            compose.waitForText("1 000 ₽")
            compose.waitFor("relay-own-guide")
            Shots.take("relays-purchase")
            compose.tag("relay-restore").performClick()
            compose.waitFor("nothing-to-restore")
            compose.tag("nothing-to-restore-ok").performClick()
            compose.tag("relay-buy").performClick()
            compose.waitFor("relay-standing", Ui.string(R.string.relay_licensed))
            compose.waitUntil(5_000) { compose.onAllNodesWithTag("relay-buy", useUnmergedTree = true).fetchSemanticsNodes().isEmpty() }
            compose.onAllNodesWithTag("relay-restore", useUnmergedTree = true).assertCountEquals(0)
            compose.onAllNodesWithTag("relay-own-guide", useUnmergedTree = true).assertCountEquals(0)
        }
    }

    @Test fun licenses() {
        Ui.launch("MAU_DEMO" to "1").use {
            openSettings()
            compose.tag("menu-licenses").performScrollTo().performClick()
            compose.waitForText(Ui.string(R.string.third_party))
            compose.waitForText("ZXing")
            Shots.take("licenses")
        }
    }

    /** The guide from Settings, over the sessions: it only shows, and closes. */
    @Test fun guideFromSettings() {
        Ui.launch("MAU_DEMO" to "1").use {
            openSettings()
            compose.tag("menu-guide").performScrollTo().performClick()
            compose.waitFor("guide-next")
            compose.onAllNodesWithTag("guide-demo", useUnmergedTree = true).assertCountEquals(0)
            compose.tag("guide-next").performClick()
            compose.tag("guide-next").performClick()
            compose.waitFor("guide-done")
            compose.tag("guide-done").performClick()
            compose.waitFor("settings")
        }
    }

    /** The first launch: three pages, the command to copy, and Scan QR opens the scanner over the pairing screen. */
    @Test fun guideOnFirstLaunch() {
        Ui.launch("MAU_UNPAIRED" to "1", "MAU_SHOW_GUIDE" to "1").use {
            compose.waitFor("guide-next")
            compose.waitFor("guide-demo")
            Shots.take("guide-1")
            compose.tag("guide-next").performClick()
            compose.waitFor("guide-command", "install.sh | sh")
            compose.waitFor("guide-share")
            compose.tag("guide-copy").performClick()
            Shots.take("guide-2")
            compose.tag("guide-next").performClick()
            compose.waitFor("guide-scan")
            Shots.take("guide-3")
            compose.tag("guide-scan").performClick()
            compose.waitFor("paste-code")
            compose.tag("bar-close").performClick()
            compose.waitFor("scan-qr")
        }
    }

    @Test fun tryTheDemoFromTheGuide() {
        Ui.launch("MAU_UNPAIRED" to "1", "MAU_SHOW_GUIDE" to "1").use {
            compose.waitFor("guide-demo")
            compose.tag("guide-demo").performClick()
            compose.waitFor("session-row")
            openSettings()
            compose.waitFor("settings-leave-demo")
            // The demo from pairing has no computers of yours.
            compose.onAllNodesWithTag("menu-hosts", useUnmergedTree = true).assertCountEquals(0)
            compose.tag("settings-leave-demo").performClick()
            compose.waitFor("scan-qr")
        }
    }
}
