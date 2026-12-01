package com.relsett.mau

import android.content.Context
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.relsett.mau.core.ConnState
import com.relsett.mau.core.Listener
import com.relsett.mau.core.Mau
import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.Relay
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import kotlinx.coroutines.flow.MutableStateFlow
import java.security.SecureRandom

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) {
                Surface(Modifier.fillMaxSize()) { Root() }
            }
        }
    }
}

/**
 * The first step of the port: pair by a pasted code and watch the Mac's sessions. The phone's
 * key sits in the app's preferences for now; it moves to the Keystore with the real app shell.
 */
class Link : ViewModel(), Listener {
    val state = MutableStateFlow<ConnState?>(null)
    val sessions = MutableStateFlow<List<SessionInfo>>(emptyList())
    private var mau: Mau? = null

    fun start(context: Context, ticket: String? = null) {
        val prefs = context.getSharedPreferences("link", Context.MODE_PRIVATE)
        ticket?.let { prefs.edit().putString("ticket", it.trim()).apply() }
        val saved = prefs.getString("ticket", null) ?: return
        val key = prefs.getString("key", null) ?: ByteArray(32).also { SecureRandom().nextBytes(it) }
            .joinToString("") { "%02x".format(it) }
            .also { prefs.edit().putString("key", it).apply() }
        mau?.close()
        mau = try {
            Mau(saved, key, null, null, emptyList(), this)
        } catch (e: Exception) {
            prefs.edit().remove("ticket").apply()
            state.value = ConnState.Offline(e.message ?: "")
            null
        }
    }

    fun wake() = mau?.wake()

    override fun connection(state: ConnState) { this.state.value = state }
    override fun sessions(list: List<SessionInfo>) { sessions.value = list }
    override fun usage(usage: List<AgentUsage>) {}
    override fun relayMoved(relay: Relay?) {}

    override fun onCleared() { mau?.close() }
}

@Composable
private fun Root(link: Link = viewModel()) {
    val context = androidx.compose.ui.platform.LocalContext.current
    remember { link.start(context); true }
    val state by link.state.collectAsState()
    val sessions by link.sessions.collectAsState()
    if (state == null) Pairing { link.start(context, it) } else Sessions(state!!, sessions)
}

@Composable
private fun Pairing(connect: (String) -> Unit) {
    var code by remember { mutableStateOf("") }
    Column(
        Modifier.fillMaxSize().safeDrawingPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text("Mau", style = MaterialTheme.typography.headlineLarge)
        OutlinedTextField(
            code, { code = it },
            Modifier.fillMaxWidth().testTag("code"),
            label = { Text("Code from mau pair") },
            singleLine = true,
        )
        Button({ connect(code) }, Modifier.testTag("connect"), enabled = code.isNotBlank()) { Text("Connect") }
    }
}

@Composable
private fun Sessions(state: ConnState, sessions: List<SessionInfo>) {
    LazyColumn(Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 16.dp)) {
        item {
            Text(
                when (state) {
                    is ConnState.Connecting -> "Connecting"
                    is ConnState.Online -> if (state.direct) "Connected" else "Connected via relay"
                    is ConnState.Offline -> "No connection"
                    is ConnState.Unpaired -> "Not paired"
                },
                Modifier.padding(vertical = 12.dp).testTag("state"),
                style = MaterialTheme.typography.titleMedium,
            )
        }
        items(sessions.sortedByDescending { it.lastMessageMs }, key = { it.id }) { s ->
            Column(Modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("session")) {
                Text(s.title.ifBlank { s.agent }, style = MaterialTheme.typography.bodyLarge)
                Text(
                    "${s.group} · ${if (s.status == Status.BLOCKED) "waiting" else s.status.name.lowercase()}",
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }
    }
}
