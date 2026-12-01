package com.relsett.mau.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

/**
 * Mau's colours (ios/LiveShared/Palette.swift). Blue is only for what you press and for your own
 * messages; the one warm colour means "you are needed".
 */
@Immutable
data class Palette(
    /** What you press, and your messages. */
    val accent: Color,
    /** The accent under white words (the main button): deeper in the dark. */
    val fill: Color,
    /** The agent waits for you; a limit is close. */
    val attention: Color,
    /** Something failed; Stop; a removed line. */
    val danger: Color,
    /** An added line, a finished task. */
    val added: Color,
    /** The page under everything. */
    val page: Color,
    /** A card on the page: a session, the agent's message. */
    val surface: Color,
    /** Set into a surface or the page: code, steps, a quiet button. */
    val sunken: Color,
    val text: Color,
    val secondary: Color,
) {
    companion object {
        val light = Palette(
            accent = Color(0xFF1F57E8), fill = Color(0xFF1F57E8), attention = Color(0xFFE07A12),
            danger = Color(0xFFE5484D), added = Color(0xFF2B9A5A), page = Color(0xFFECEDF1),
            surface = Color(0xFFFFFFFF), sunken = Color(0xFFE3E5EA), text = Color(0xFF111113),
            secondary = Color(0xFF6E6E76),
        )
        val dark = Palette(
            accent = Color(0xFF5485FF), fill = Color(0xFF3366F0), attention = Color(0xFFFF9F43),
            danger = Color(0xFFFF6369), added = Color(0xFF4CC38A), page = Color(0xFF111113),
            surface = Color(0xFF1F1F22), sunken = Color(0xFF19191C), text = Color(0xFFF2F2F5),
            secondary = Color(0xFF9A9AA2),
        )
    }
}

/** Two corner radii: inside a card, and the card itself. Everything else is a capsule. */
object Radius {
    val inner = 12.dp
    val card = 18.dp
}

val LocalPalette = staticCompositionLocalOf { Palette.light }

/** Mau's palette for the screen's appearance, through `LocalPalette` and Material 3's colour scheme. */
@Composable
fun MauTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val p = if (dark) Palette.dark else Palette.light
    val base = if (dark) darkColorScheme() else lightColorScheme()
    val scheme = base.copy(
        primary = p.fill, onPrimary = Color.White,
        secondary = p.accent, onSecondary = Color.White,
        background = p.page, onBackground = p.text,
        surface = p.page, onSurface = p.text,
        surfaceVariant = p.sunken, onSurfaceVariant = p.secondary,
        surfaceContainerLowest = p.surface, surfaceContainerLow = p.surface, surfaceContainer = p.surface,
        surfaceContainerHigh = p.surface, surfaceContainerHighest = p.sunken,
        error = p.danger, onError = Color.White,
        outline = p.secondary, outlineVariant = p.sunken,
    )
    val shapes = Shapes(
        small = RoundedCornerShape(Radius.inner),
        medium = RoundedCornerShape(Radius.inner),
        large = RoundedCornerShape(Radius.card),
        extraLarge = RoundedCornerShape(Radius.card),
    )
    CompositionLocalProvider(LocalPalette provides p) {
        MaterialTheme(colorScheme = scheme, shapes = shapes, content = content)
    }
}
