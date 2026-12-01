package com.relsett.mau

import android.content.Context
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PairingTest {
    @get:Rule val compose = createEmptyComposeRule()
    private val context: Context = ApplicationProvider.getApplicationContext()

    private val prefs = context.getSharedPreferences("link", Context.MODE_PRIVATE)
    private var saved: String? = null

    // On the real phone the app is paired with the owner's Mac: put its code back afterwards.
    @Before fun noCode() {
        saved = prefs.getString("ticket", null)
        prefs.edit().remove("ticket").commit()
    }

    @After fun codeBack() {
        prefs.edit().putString("ticket", saved).commit()
    }

    /** A code that is not one says so and keeps the code field, instead of a dead session list. */
    @Test fun aBadCodeStaysOnPairing() {
        ActivityScenario.launch(MainActivity::class.java).use {
            compose.onNodeWithTag("code").performTextInput("mau1:abc")
            compose.onNodeWithTag("connect").performClick()
            compose.onNodeWithText(context.getString(R.string.not_a_code)).assertIsDisplayed()
            compose.onNodeWithTag("code").assertIsDisplayed()
        }
    }
}
