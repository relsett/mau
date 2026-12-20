package com.relsett.mau.ui

import android.Manifest
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.relsett.mau.QrDecoder
import com.relsett.mau.R
import com.relsett.mau.Telemetry
import java.util.concurrent.Executors

/** Why the camera is not there to scan with. */
private sealed interface Problem {
    data object Denied : Problem
    data object Unsupported : Problem
    data class Failed(val message: String) : Problem
}

/**
 * The scanner (QRScanSheet in ios/App/QRScanner.swift): the camera when it can be had, else why
 * not (with the way to Settings when the camera was turned down), the code pasted instead, and
 * always a way out.
 */
@Composable
fun ScannerScreen(onCode: (String, Telemetry.PairVia) -> Unit, close: () -> Unit) {
    val context = LocalContext.current
    val hasCamera = remember { context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) }
    var granted by remember { mutableStateOf(allowed(context)) }
    var problem by remember { mutableStateOf<Problem?>(null) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok ->
        granted = ok
        if (!ok) problem = Problem.Denied
    }
    LaunchedEffect(Unit) {
        if (!hasCamera) problem = Problem.Unsupported else if (!granted) ask.launch(Manifest.permission.CAMERA)
    }
    // Back from Settings with the camera allowed.
    LifecycleResumeEffect(Unit) {
        if (!granted && allowed(context)) {
            granted = true
            if (problem == Problem.Denied) problem = null
        }
        onPauseOrDispose {}
    }
    Column(Modifier.fillMaxSize()) {
        TopBar(stringResource(R.string.scan_title), close, close = stringResource(R.string.close))
        Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            val p = problem
            when {
                p != null -> ProblemView(p, retry = { problem = null })
                granted -> Camera({ onCode(it, Telemetry.PairVia.QR) }, failed = { problem = Problem.Failed(it) })
                else -> CircularProgressIndicator(Modifier.size(26.dp))
            }
        }
        // The code copied on the computer, in place of a scan.
        Button(
            { onCode(clipboard(context), Telemetry.PairVia.PASTE) },
            Modifier.align(Alignment.CenterHorizontally).navigationBarsPadding().padding(16.dp).heightIn(min = 48.dp).testTag("paste-code"),
        ) { Text(stringResource(R.string.paste_code)) }
    }
}

private fun allowed(context: Context) =
    ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

private fun clipboard(context: Context): String {
    val clip = context.getSystemService(ClipboardManager::class.java)?.primaryClip ?: return ""
    return if (clip.itemCount > 0) clip.getItemAt(0).coerceToText(context)?.toString() ?: "" else ""
}

@Composable
private fun ProblemView(problem: Problem, retry: () -> Unit) {
    val context = LocalContext.current
    val p = LocalPalette.current
    Column(
        Modifier.padding(32.dp).testTag("scanner-problem"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val (title, line) = when (problem) {
            Problem.Denied -> stringResource(R.string.no_camera_access) to stringResource(R.string.allow_camera)
            Problem.Unsupported -> stringResource(R.string.cant_scan) to stringResource(R.string.paste_instead)
            is Problem.Failed -> stringResource(R.string.camera_failed) to problem.message
        }
        Text(title, style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
        if (line.isNotEmpty()) Text(line, color = p.secondary, textAlign = TextAlign.Center)
        when (problem) {
            Problem.Denied -> Button({
                context.startActivity(
                    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
            }, Modifier.testTag("open-settings")) { Text(stringResource(R.string.open_settings)) }
            is Problem.Failed -> Button(retry) { Text(stringResource(R.string.try_again)) }
            Problem.Unsupported -> {}
        }
    }
}

/** The camera's picture, read for a QR code until one is found. */
@Composable
private fun Camera(onCode: (String) -> Unit, failed: (String) -> Unit) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val found by rememberUpdatedState(onCode)
    val fail by rememberUpdatedState(failed)
    val view = remember { PreviewView(context).apply { scaleType = PreviewView.ScaleType.FILL_CENTER } }
    DisposableEffect(owner) {
        val main = Handler(Looper.getMainLooper())
        val work = Executors.newSingleThreadExecutor()
        val future = ProcessCameraProvider.getInstance(context)
        var provider: ProcessCameraProvider? = null
        var gone = false
        future.addListener({
            if (gone) return@addListener
            try {
                val p = future.get().also { provider = it }
                val preview = Preview.Builder().build().also { it.setSurfaceProvider(view.surfaceProvider) }
                val analysis = ImageAnalysis.Builder().setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST).build()
                analysis.setAnalyzer(work, QrAnalyzer { code -> main.post { if (!gone) found(code) } })
                val camera = if (p.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)) CameraSelector.DEFAULT_BACK_CAMERA else CameraSelector.DEFAULT_FRONT_CAMERA
                p.unbindAll()
                p.bindToLifecycle(owner, camera, preview, analysis)
            } catch (e: Exception) {
                fail(e.localizedMessage ?: "")
            }
        }, ContextCompat.getMainExecutor(context))
        onDispose {
            gone = true
            provider?.unbindAll()
            work.shutdown()
        }
    }
    AndroidView({ view }, Modifier.fillMaxSize().testTag("camera"))
}

/** Reads each frame's brightness for a QR code; calls `found` once, with the first one. */
private class QrAnalyzer(private val found: (String) -> Unit) : ImageAnalysis.Analyzer {
    private val decoder = QrDecoder()
    private var done = false

    override fun analyze(image: ImageProxy) {
        image.use {
            if (done) return
            val plane = it.planes[0]
            val buffer = plane.buffer.duplicate().apply { rewind() }
            val luma = ByteArray(buffer.remaining()).also(buffer::get)
            decoder.decode(luma, plane.rowStride, it.width, it.height)?.let { text ->
                done = true
                found(text)
            }
        }
    }
}
