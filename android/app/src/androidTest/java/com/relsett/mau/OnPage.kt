package com.relsett.mau

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import com.relsett.mau.ui.LocalPalette
import com.relsett.mau.ui.MauTheme

/** A screen shown alone, as the app shows it: in Mau's theme, on the page (MauRoot's surface). */
@Composable
fun OnPage(content: @Composable () -> Unit) {
    MauTheme { Surface(Modifier.fillMaxSize(), color = LocalPalette.current.page) { content() } }
}
