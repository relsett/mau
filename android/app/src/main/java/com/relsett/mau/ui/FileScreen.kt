package com.relsett.mau.ui

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.pdf.PdfRenderer
import android.os.ParcelFileDescriptor
import android.text.format.Formatter
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import com.relsett.mau.SafeLinks
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberUpdatedState
import kotlinx.coroutines.launch
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import com.relsett.mau.AgentFiles
import com.relsett.mau.AppModel
import com.relsett.mau.FileCache
import com.relsett.mau.R
import com.relsett.mau.sayFor
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File

/**
 * A file an agent wrote or named, opened (ios/App/FileViewer.swift): Markdown as in the chat,
 * text and code as text, a web page as a page, pictures, PDF pages (PdfRenderer); anything else opens in another
 * app. Share sends it on. Fetched into the cache with its progress; offline, the copy from before.
 */
@Composable
fun FileScreen(model: AppModel, session: String, path: String, back: () -> Unit) {
    val context = LocalContext.current
    val cache = remember(context) { FileCache.of(context.cacheDir) }
    var phase by remember(session, path) { mutableStateOf<Phase>(Phase.Loading) }
    val have = remember(session, path) { MutableStateFlow(0L) }
    var attempt by remember { mutableIntStateOf(0) }
    /** A web page may load from the web: you asked. */
    var remote by remember { mutableStateOf(false) }
    var link by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(session, path, attempt) {
        if (phase !is Phase.Ready) phase = Phase.Loading
        phase = try {
            val r = cache.load(path, session, model.backend) { have.value = it }
            Phase.Ready(r.file, r.stale, withContext(Dispatchers.IO) { kind(r.file) })
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Phase.Failed(e.sayFor(context))
        }
    }

    val p = LocalPalette.current
    val ready = phase as? Phase.Ready
    Column(Modifier.fillMaxSize().background(p.page).testTag("file")) {
        Row(Modifier.fillMaxWidth().statusBarsPadding().heightIn(min = 56.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(back, Modifier.testTag("back")) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) }
            Text(
                AgentFiles.name(path),
                Modifier.weight(1f),
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.MiddleEllipsis,
                textAlign = TextAlign.Center,
            )
            if (ready != null && ready.kind == Kind.WEB && !remote) {
                TextButton({ remote = true }, Modifier.testTag("file-remote")) { Text(stringResource(R.string.load_from_web)) }
            }
            if (ready != null) {
                IconButton({ Outside.share(context, ready.file) }, Modifier.testTag("file-share")) { Icon(Icons.Filled.Share, stringResource(R.string.share)) }
            } else {
                Spacer(Modifier.size(48.dp))
            }
        }
        when (val ph = phase) {
            Phase.Loading -> {
                val bytes by have.collectAsState()
                Column(Modifier.fillMaxSize().testTag("file-loading"), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                    CircularProgressIndicator(Modifier.size(28.dp), strokeWidth = 2.5.dp)
                    if (bytes > 0) Text(Formatter.formatShortFileSize(context, bytes), Modifier.padding(top = 12.dp), color = p.secondary, style = MaterialTheme.typography.bodySmall)
                }
            }
            is Phase.Failed -> Column(
                Modifier.fillMaxSize().padding(24.dp).testTag("file-failed"),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterVertically),
            ) {
                Text(stringResource(R.string.cant_open_file), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                Text(ph.message, color = p.secondary, textAlign = TextAlign.Center)
                TextButton({ attempt++ }) { Text(stringResource(R.string.try_again)) }
            }
            is Phase.Ready -> Column(Modifier.fillMaxSize()) {
                if (ph.stale) {
                    Text(
                        stringResource(R.string.saved_copy),
                        Modifier.fillMaxWidth().background(p.sunken).padding(horizontal = 16.dp, vertical = 8.dp),
                        color = p.secondary,
                        style = MaterialTheme.typography.bodySmall,
                        textAlign = TextAlign.Center,
                    )
                }
                Box(Modifier.fillMaxSize().testTag("file-content")) {
                    when (ph.kind) {
                        Kind.MARKDOWN -> MarkdownFile(ph.file) { link = it }
                        Kind.TEXT -> TextFile(ph.file)
                        Kind.WEB -> WebFile(ph.file, remote) { link = it }
                        Kind.IMAGE -> ImageFile(ph.file)
                        Kind.PDF -> PdfFile(ph.file)
                        Kind.OTHER -> OtherFile(ph.file)
                    }
                }
            }
        }
    }
    link?.let { url ->
        AlertDialog(
            onDismissRequest = { link = null },
            title = { Text(stringResource(R.string.open_q, android.net.Uri.parse(url).host ?: url)) },
            text = { Text(url.take(400)) },
            // Another app's scheme is never opened from here, only copied (SafeLinks).
            confirmButton = {
                if (SafeLinks.opens(url)) TextButton({
                    link = null
                    Outside.open(context, url)
                }) { Text(stringResource(R.string.file_open)) }
            },
            dismissButton = {
                Row {
                    TextButton({
                        link = null
                        Outside.copy(context, url)
                    }) { Text(stringResource(R.string.file_copy_link)) }
                    TextButton({ link = null }) { Text(stringResource(R.string.cancel)) }
                }
            },
        )
    }
}

private sealed interface Phase {
    data object Loading : Phase
    data class Ready(val file: File, val stale: Boolean, val kind: Kind) : Phase
    data class Failed(val message: String) : Phase
}

/** How a file is shown here. */
enum class Kind { MARKDOWN, TEXT, WEB, IMAGE, PDF, OTHER }

private val markdownExtensions = setOf("md", "markdown", "mdown", "mkd")

/** Past this a Markdown file shows as text: drawn as the chat draws it, all at once, it would stall. */
private const val MARKDOWN_MAX = 256L shl 10

private val textExtensions = setOf(
    "md", "markdown", "mdown", "mkd", "txt", "log", "csv", "tsv", "json", "jsonl", "yaml", "yml", "toml", "xml", "ipynb",
    "rs", "swift", "kt", "kts", "java", "py", "js", "ts", "tsx", "jsx", "go", "rb", "sh", "zsh", "c", "h", "cpp", "m", "css", "sql", "diff", "patch",
)

/** What to show `file` as: by its name, or, unknown ("Makefile", ".lock"), text when it reads as text. */
fun kind(file: File): Kind {
    val e = file.extension.lowercase()
    return when {
        e in setOf("html", "htm", "xhtml", "svg") -> Kind.WEB
        e in setOf("png", "jpg", "jpeg", "gif", "webp", "heic", "bmp") -> Kind.IMAGE
        e == "pdf" -> Kind.PDF
        // A big one as text: in pieces, it stays quick.
        e in markdownExtensions && file.length() <= MARKDOWN_MAX -> if (readText(file) != null) Kind.MARKDOWN else Kind.OTHER
        // Too big or not UTF-8: another app may read it.
        e in textExtensions -> if (readText(file) != null) Kind.TEXT else Kind.OTHER
        e in AgentFiles.documents -> Kind.OTHER
        readText(file) != null -> Kind.TEXT
        else -> Kind.OTHER
    }
}

/** The file as text, if it is UTF-8 and not too big to show (5 MB). */
fun readText(file: File): String? {
    if (file.length() > 5L shl 20) return null
    val data = runCatching { file.readBytes() }.getOrNull() ?: return null
    if (data.take(8000).any { it == 0.toByte() }) return null
    val decoder = Charsets.UTF_8.newDecoder()
    return runCatching { decoder.decode(java.nio.ByteBuffer.wrap(data)).toString() }.getOrNull()
}

/** Markdown as the chat shows it, selectable; a link asks first (`link`: open a web or mail one, copy any). */
@Composable
private fun MarkdownFile(file: File, link: (String) -> Unit) {
    var text by remember(file) { mutableStateOf<String?>(null) }
    LaunchedEffect(file) { text = withContext(Dispatchers.IO) { readText(file) ?: "" } }
    val t = text ?: return
    CompositionLocalProvider(LocalLinkHandler provides link) {
        SelectionContainer {
            MarkdownView(t, modifier = Modifier.verticalScroll(rememberScrollState()).padding(16.dp).testTag("file-markdown"))
        }
    }
}

/** Text and code, monospaced and wrapped, selectable; in pieces, so a big file stays quick. */
@Composable
private fun TextFile(file: File) {
    val notText = stringResource(R.string.not_text)
    var pieces by remember(file) { mutableStateOf<List<String>?>(null) }
    LaunchedEffect(file) {
        pieces = withContext(Dispatchers.IO) {
            val text = readText(file) ?: return@withContext listOf(notText)
            text.split('\n').chunked(40).map { it.joinToString("\n") }
        }
    }
    val list = pieces ?: return
    SelectionContainer {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = androidx.compose.foundation.layout.PaddingValues(start = 12.dp, end = 12.dp, top = 16.dp, bottom = 32.dp)) {
            items(list) { Text(it, fontFamily = FontFamily.Monospace, fontSize = 13.sp, lineHeight = 18.sp) }
        }
    }
}

/**
 * A page the agent made. It stays within itself: nothing from the network loads, its scripts do
 * not run (WebRTC could reach any server without a load), and it goes nowhere by itself; a link
 * you tap asks first. "Load from the web" lets it load and run what it needs, once you ask.
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun WebFile(file: File, remote: Boolean, link: (String) -> Unit) {
    var html by remember(file) { mutableStateOf<String?>(null) }
    LaunchedEffect(file) { html = withContext(Dispatchers.IO) { runCatching { file.readText() }.getOrDefault("") } }
    val page = html ?: return
    AndroidView(
        factory = { context ->
            WebView(context).apply {
                // White under the page, as in a browser: a page without colours of its own has black text.
                setBackgroundColor(android.graphics.Color.WHITE)
                settings.allowFileAccess = false
                settings.allowContentAccess = false
                settings.setGeolocationEnabled(false)
                settings.builtInZoomControls = true
                settings.displayZoomControls = false
                webViewClient = object : WebViewClient() {
                    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                        // An anchor on the page itself moves within it.
                        val url = request.url.toString()
                        if (url.startsWith("about:") || url.startsWith("data:")) return false
                        if (request.hasGesture() && Outside.opens(url)) link(url)
                        return true
                    }
                }
            }
        },
        update = { v ->
            val key = "${file.path}|$remote"
            if (v.tag != key) {
                v.tag = key
                v.settings.javaScriptEnabled = remote
                v.settings.blockNetworkLoads = !remote
                v.loadDataWithBaseURL(null, page, "text/html", "utf-8", null)
            }
        },
        modifier = Modifier.fillMaxSize().navigationBarsPadding(),
    )
}

/** A picture, to pinch and move. */
@Composable
private fun ImageFile(file: File) {
    var bitmap by remember(file) { mutableStateOf<Bitmap?>(null) }
    var failed by remember(file) { mutableStateOf(false) }
    LaunchedEffect(file) {
        bitmap = withContext(Dispatchers.IO) { decode(file, 2048) }
        failed = bitmap == null
    }
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(androidx.compose.ui.geometry.Offset.Zero) }
    val state = rememberTransformableState { zoom, pan, _ ->
        scale = (scale * zoom).coerceIn(1f, 8f)
        offset = if (scale == 1f) androidx.compose.ui.geometry.Offset.Zero else offset + pan
    }
    val b = bitmap
    when {
        b != null -> Image(
            b.asImageBitmap(),
            AgentFiles.name(file.path),
            Modifier.fillMaxSize().transformable(state).graphicsLayer(scaleX = scale, scaleY = scale, translationX = offset.x, translationY = offset.y),
            contentScale = ContentScale.Fit,
        )
        failed -> OtherFile(file)
    }
}

/** A picture no wider or taller than `max` pixels. */
private fun decode(file: File, max: Int): Bitmap? = runCatching {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(file.path, bounds)
    var sample = 1
    while (bounds.outWidth / sample > max || bounds.outHeight / sample > max) sample *= 2
    BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = sample })
}.getOrNull()

/** A PDF, page under page, each drawn when it comes on screen (PdfRenderer opens one page at a time). */
@Composable
private fun PdfFile(file: File) {
    // PdfRenderer opens one page at a time: every use of it, closing too, goes under `lock`.
    val lock = remember(file) { Mutex() }
    var doc by remember(file) { mutableStateOf<Pair<PdfRenderer, List<Pair<Int, Int>>>?>(null) }
    var failed by remember(file) { mutableStateOf(false) }
    LaunchedEffect(file) {
        // Opened, but the screen left before it showed: closed here, not by the screen.
        var made: PdfRenderer? = null
        try {
            doc = withContext(Dispatchers.IO) {
                val fd = runCatching { ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY) }.getOrNull() ?: return@withContext null
                val r = runCatching { PdfRenderer(fd) }.getOrNull()
                if (r == null) {
                    fd.close()
                    return@withContext null
                }
                made = r
                runCatching { r to lock.withLock { (0 until r.pageCount).map { i -> r.openPage(i).use { it.width.coerceAtLeast(1) to it.height.coerceAtLeast(1) } } } }.getOrNull()
            }
            if (doc != null) made = null
            failed = doc == null
        } finally {
            made?.let { r -> closeLater(r, lock) }
        }
    }
    val closing = rememberUpdatedState(doc?.first)
    DisposableEffect(file) {
        onDispose {
            val r = closing.value ?: return@onDispose
            // After a page being drawn is done with.
            closeLater(r, lock)
        }
    }
    if (failed) {
        OtherFile(file)
        return
    }
    val (renderer, sizes) = doc ?: return
    LazyColumn(
        Modifier.fillMaxSize().background(LocalPalette.current.sunken),
        contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        items(sizes.size) { i ->
            val (w, h) = sizes[i]
            var page by remember(i) { mutableStateOf<Bitmap?>(null) }
            LaunchedEffect(i) {
                page = withContext(Dispatchers.IO) {
                    lock.withLock {
                        runCatching {
                            renderer.openPage(i).use { pg ->
                                // Twice the page's points across: sharp on the phone's screen.
                                val scale = 2f.coerceAtMost(4096f / maxOf(w, h))
                                val bmp = Bitmap.createBitmap((w * scale).toInt().coerceAtLeast(1), (h * scale).toInt().coerceAtLeast(1), Bitmap.Config.ARGB_8888)
                                bmp.eraseColor(android.graphics.Color.WHITE)
                                pg.render(bmp, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
                                bmp
                            }
                        }.getOrNull()
                    }
                }
            }
            Box(Modifier.fillMaxWidth().aspectRatio(w.toFloat() / h).background(Color.White).testTag("pdf-page")) {
                page?.let { Image(it.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit) }
            }
        }
    }
}

/** Closes `r` once the page being drawn, if any, is done with. */
@OptIn(kotlinx.coroutines.DelicateCoroutinesApi::class)
private fun closeLater(r: PdfRenderer, lock: Mutex) {
    kotlinx.coroutines.GlobalScope.launch(Dispatchers.IO) { lock.withLock { runCatching { r.close() } } }
}

/** A file the phone cannot show here: its name and size, and the app to open it in. */
@Composable
private fun OtherFile(file: File) {
    val context = LocalContext.current
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
    ) {
        ExtBadge(file.name, big = true)
        Text(file.name, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
        Text(Formatter.formatShortFileSize(context, file.length()), color = LocalPalette.current.secondary, style = MaterialTheme.typography.bodySmall)
        Button({ Outside.openFile(context, file) }, Modifier.heightIn(min = 48.dp).testTag("file-open")) { Text(stringResource(R.string.file_open)) }
    }
}

/** The kind of file as its extension in a small tile ("PDF"), where iOS has a symbol. */
@Composable
fun ExtBadge(name: String, big: Boolean = false) {
    val p = LocalPalette.current
    val e = AgentFiles.ext(name).take(4).uppercase().ifEmpty { "•" }
    Box(
        Modifier.size(if (big) 64.dp else 32.dp).background(p.accent.copy(alpha = 0.12f), RoundedCornerShape(if (big) Radius.inner else 8.dp)),
        contentAlignment = Alignment.Center,
    ) {
        Text(e, color = p.accent, fontWeight = FontWeight.Bold, fontSize = if (big) 16.sp else 10.sp, maxLines = 1)
    }
}
