package com.relsett.mau.ui

import android.content.res.Resources
import android.graphics.BitmapFactory
import android.provider.Settings
import androidx.compose.animation.core.withInfiniteAnimationFrameNanos
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.graphics.ColorMatrix
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import com.relsett.mau.R
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Mau's cat, the app icon's character (ios/App/Cat.swift): a still picture for each moment, and
 * two that move. Light and dark are the resources' (drawable-night).
 */
enum class Cat(val res: Int) {
    /** The first screen: the guide's first page. */
    Hello(R.drawable.cat_hello),
    /** A question waits for you. */
    Waiting(R.drawable.cat_waiting),
    /** Nothing here yet. */
    Thinking(R.drawable.cat_thinking),
}

/** A still cat. One beside words that say what it means has no `label`; one that stands for words says them. */
@Composable
fun CatImage(cat: Cat, size: Dp, label: String? = null, modifier: Modifier = Modifier) {
    Image(painterResource(cat.res), label, modifier.size(size))
}

/**
 * The cat in motion, one sheet of frames per moment (24 a second):
 * - reading: it reads word by word and blinks at the end of a page, while the agent works;
 * - dozing: it waited, nods off and wakes with a start, while a reply waits to be read.
 * Still when animations are off on the phone, or when the status is only the last thing the
 * computer said.
 */
enum class Moment(val res: Int, val columns: Int, val count: Int) {
    Reading(R.drawable.cat_reading, 12, 144),
    Dozing(R.drawable.cat_dozing, 14, 168),
}

@Composable
fun MovingCat(moment: Moment, size: Dp, still: Boolean = false, phase: Double = 0.0, label: String? = null, modifier: Modifier = Modifier) {
    val sheet = CatSheets.sheet(moment)
    val context = LocalContext.current
    val calm = remember { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
    // Where in its turn the cat starts: cats side by side don't nod in step.
    val start = (phase * moment.count).toInt() % moment.count
    val frame = remember(moment) { mutableIntStateOf(start) }
    if (!still && !calm) {
        LaunchedEffect(moment, start) {
            while (true) {
                withInfiniteAnimationFrameNanos { t -> frame.intValue = ((t / FRAME_NS + start) % moment.count).toInt() }
            }
        }
    }
    val grey = remember(still) { if (still) ColorFilter.colorMatrix(ColorMatrix().apply { setToSaturation(0f) }) else null }
    Canvas(modifier.size(size).semantics { if (label != null) contentDescription = label }) {
        val img = sheet ?: return@Canvas
        val side = img.width / moment.columns
        val f = frame.intValue
        drawImage(
            img,
            srcOffset = IntOffset((f % moment.columns) * side, (f / moment.columns) * side),
            srcSize = IntSize(side, side),
            dstSize = IntSize(this.size.width.toInt(), this.size.height.toInt()),
            colorFilter = grey,
            filterQuality = FilterQuality.Medium,
        )
    }
}

private const val FRAME_NS = 1_000_000_000L / 24

/**
 * The sheets, decoded once per appearance off the main thread and shared by every cat on
 * screen (a sheet is some 10 MB of pixels). A cat whose sheet is not ready yet is empty a moment.
 */
private object CatSheets {
    private val decoded = mutableStateMapOf<Pair<Moment, Boolean>, ImageBitmap>()
    private val loading = mutableSetOf<Pair<Moment, Boolean>>()

    @Composable
    fun sheet(moment: Moment): ImageBitmap? {
        val dark = isSystemInDarkTheme()
        val key = moment to dark
        val resources = LocalContext.current.resources
        decoded[key]?.let { return it }
        LaunchedEffect(key) {
            if (!loading.add(key)) return@LaunchedEffect
            // The cat that asked may leave before the sheet is ready: the next one asks again.
            try {
                val img = withContext(Dispatchers.Default) { decode(resources, moment.res) }
                // The other appearance's sheet goes.
                decoded.keys.filter { it.second != dark }.forEach { decoded.remove(it) }
                img?.let { decoded[key] = it }
            } finally {
                loading.remove(key)
            }
        }
        return null
    }

    private fun decode(resources: Resources, res: Int): ImageBitmap? = runCatching {
        BitmapFactory.decodeResource(resources, res, BitmapFactory.Options().apply { inScaled = false })?.asImageBitmap()
    }.getOrNull()
}
