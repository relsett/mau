package com.relsett.mau.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.PairingError
import com.relsett.mau.R

/**
 * The way to pair, and the demo for a look without a computer (PairingView in
 * ios/App/RootView.swift). `adding`: over the sessions, to add another computer.
 */
@Composable
fun PairingScreen(model: AppModel, adding: Boolean, scan: () -> Unit, close: () -> Unit) {
    val connected by model.connectedHost.collectAsState()
    val name = connected
    if (adding && name != null) Connected(name, close) else Pairing(model, adding, scan, close)
}

@Composable
private fun Pairing(model: AppModel, adding: Boolean, scan: () -> Unit, close: () -> Unit) {
    val error by model.pairingError.collectAsState()
    val connecting by model.connectingHost.collectAsState()
    val repairing by model.repairing.collectAsState()
    val p = LocalPalette.current
    // As tall as the screen at least, so the spacers centre it; taller (big type), it scrolls.
    BoxWithConstraints(Modifier.fillMaxSize().safeDrawingPadding()) {
    Column(
        Modifier.verticalScroll(rememberScrollState()).heightIn(min = maxHeight).fillMaxWidth().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Image(painterResource(R.drawable.cat_hello), null, Modifier.size(140.dp))
        if (adding) {
            Text(stringResource(R.string.add_computer), style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold)
            // Adding a computer skips the guide: the one command it needs.
            Text(stringResource(R.string.add_hint), color = p.secondary, textAlign = TextAlign.Center)
        } else {
            Text("Mau", style = MaterialTheme.typography.titleMedium, color = p.secondary)
            Text(
                stringResource(R.string.connect_title),
                style = MaterialTheme.typography.headlineSmall,
                fontWeight = FontWeight.Bold,
                textAlign = TextAlign.Center,
            )
        }
        Spacer(Modifier.weight(1f))
        // One button: pasting the code is in the scanner, next to the camera.
        Button(scan, Modifier.fillMaxWidth().heightIn(min = 56.dp).testTag("scan-qr")) {
            Text(stringResource(R.string.scan_qr), style = MaterialTheme.typography.titleMedium)
        }
        error?.let {
            Text(stringResource(it.words), Modifier.testTag("pairing-error"), color = p.danger, textAlign = TextAlign.Center)
        }
        connecting?.let {
            // Scanned: it says so until the computer lets the phone in, or why not.
            Row(Modifier.testTag("connecting-host"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                Text(stringResource(R.string.connecting_to, it))
            }
        }
        if (repairing || adding) {
            TextButton(close, Modifier.heightIn(min = 48.dp).testTag("pairing-cancel")) { Text(stringResource(R.string.cancel)) }
        } else {
            TextButton(model::startDemo, Modifier.heightIn(min = 48.dp).testTag("try-demo")) { Text(stringResource(R.string.try_demo)) }
            // Said before the first connection starts the trial: how long, and that a relay of your
            // own is free. Not the purchase: Android has no way to make it yet. 14 days is
            // push/license.go's trialLength.
            Text(
                stringResource(R.string.trial_note),
                Modifier.testTag("relay-price-note"),
                style = MaterialTheme.typography.bodySmall,
                color = p.secondary,
                textAlign = TextAlign.Center,
            )
        }
    }
    }
}

/** A computer just added let the phone in: said plainly. */
@Composable
private fun Connected(name: String, done: () -> Unit) {
    Column(
        Modifier.fillMaxSize().safeDrawingPadding().padding(24.dp).testTag("host-connected"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Spacer(Modifier.weight(1f))
        Icon(Icons.Filled.CheckCircle, null, Modifier.size(72.dp), tint = LocalPalette.current.added)
        Text(
            stringResource(R.string.connected_to, name),
            style = MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.Bold,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.weight(1f))
        Button(done, Modifier.fillMaxWidth().heightIn(min = 56.dp).testTag("host-connected-done")) {
            Text(stringResource(R.string.done), style = MaterialTheme.typography.titleMedium)
        }
    }
}

/** The line that says why the pairing screen is back. */
val PairingError.words: Int
    get() = when (this) {
        PairingError.NotACode -> R.string.not_a_code
        PairingError.Refused -> R.string.refused
        PairingError.NoAnswer -> R.string.no_answer
    }
