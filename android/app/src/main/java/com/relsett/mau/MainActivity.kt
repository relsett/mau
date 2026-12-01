package com.relsett.mau

import android.app.Application
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.annotation.StringRes
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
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
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.AndroidViewModel
import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.ConnState
import com.relsett.mau.core.Listener
import com.relsett.mau.core.Mau
import com.relsett.mau.core.Relay
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import java.security.SecureRandom

class MainActivity : ComponentActivity() {
    private val link: Link by viewModels()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            MaterialTheme(colorScheme = if (isSystemInDarkTheme()) darkColorScheme() else lightColorScheme()) {
                Surface(Modifier.fillMaxSize()) { Root(link) }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        link.wake()
    }
}

/**
 * The first step of the port: pair by a pasted code and watch the Mac's sessions. The phone's
 * key sits in the app's preferences for now; it moves to the Keystore with the real app shell.
 * It lives as long as the app's screen, across rotations: one `Mau`, one connection.
 */
class Link(app: Application) : AndroidViewModel(app), Listener {
    /** Null while there is no code to connect with: the pairing screen. */
    val state = MutableStateFlow<ConnState?>(null)
    val sessions = MutableStateFlow<List<SessionInfo>>(emptyList())
    /** Why the pairing screen is back, once a code failed. */
    val problem = MutableStateFlow<Int?>(null)

    private val prefs = app.getSharedPreferences("link", Context.MODE_PRIVATE)
    private val main = Handler(Looper.getMainLooper())
    private var mau: Mau? = null
    private val network = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) { mau?.setNetwork(null) }
        override fun onLost(network: Network) { mau?.setNetwork(null) }
    }

    init {
        prefs.getString("ticket", null)?.let(::connect)
        app.getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(network)
    }

    fun pair(code: String) {
        val ticket = code.trim()
        prefs.edit().putString("ticket", ticket).apply()
        connect(ticket)
    }

    private fun connect(ticket: String) {
        val key = prefs.getString("key", null) ?: ByteArray(32).also { SecureRandom().nextBytes(it) }
            .joinToString("") { "%02x".format(it) }
            .also { prefs.edit().putString("key", it).apply() }
        mau?.close()
        mau = try {
            Mau(ticket, key, null, null, emptyList(), this).also {
                problem.value = null
                state.value = ConnState.Connecting
            }
        } catch (e: Exception) {
            forget(R.string.not_a_code)
            null
        }
    }

    /** Back to the pairing screen, saying why. */
    private fun forget(@StringRes why: Int) {
        prefs.edit().remove("ticket").apply()
        mau?.close()
        mau = null
        sessions.value = emptyList()
        state.value = null
        problem.value = why
    }

    fun wake() = mau?.wake()

    override fun connection(state: ConnState) {
        // The core stops for good once the computer turns the phone away; a new code is the way back.
        if (state is ConnState.Unpaired) main.post { forget(R.string.refused) } else this.state.value = state
    }

    override fun sessions(list: List<SessionInfo>) { sessions.value = list }
    override fun usage(usage: List<AgentUsage>) {}
    override fun relayMoved(relay: Relay?) {}

    override fun onCleared() {
        getApplication<Application>().getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(network)
        mau?.close()
    }
}

@Composable
private fun Root(link: Link) {
    val state by link.state.collectAsState()
    val sessions by link.sessions.collectAsState()
    val problem by link.problem.collectAsState()
    when (val s = state) {
        null -> Pairing(problem, link::pair)
        else -> Sessions(s, sessions, link::wake)
    }
}

@Composable
private fun Pairing(@StringRes problem: Int?, connect: (String) -> Unit) {
    var code by remember { mutableStateOf("") }
    Column(
        Modifier.fillMaxSize().safeDrawingPadding().padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text("Mau", style = MaterialTheme.typography.headlineLarge)
        OutlinedTextField(
            code, { code = it },
            Modifier.fillMaxWidth().testTag("code"),
            label = { Text(stringResource(R.string.code)) },
            singleLine = true,
        )
        problem?.let {
            Text(stringResource(it), Modifier.testTag("problem"), color = MaterialTheme.colorScheme.error)
        }
        Button({ connect(code) }, Modifier.testTag("connect"), enabled = code.isNotBlank()) {
            Text(stringResource(R.string.connect))
        }
    }
}

@Composable
private fun Sessions(state: ConnState, sessions: List<SessionInfo>, retry: () -> Unit) {
    // Connecting is said only when it lasts; being online is not said at all.
    var slow by remember { mutableStateOf(false) }
    LaunchedEffect(state is ConnState.Connecting) {
        slow = false
        if (state is ConnState.Connecting) { delay(1500); slow = true }
    }
    LazyColumn(Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 16.dp)) {
        item {
            when {
                state is ConnState.Offline -> Row(
                    Modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("offline"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(stringResource(R.string.no_connection), style = MaterialTheme.typography.titleMedium)
                    TextButton(retry) { Text(stringResource(R.string.try_again)) }
                }
                state is ConnState.Connecting && slow -> Text(
                    stringResource(R.string.connecting),
                    Modifier.padding(vertical = 12.dp),
                    style = MaterialTheme.typography.titleMedium,
                )
            }
        }
        items(sessions.sortedByDescending { it.lastMessageMs }, key = { it.id }) { s ->
            val status = when (s.status) {
                Status.WORKING -> stringResource(R.string.working)
                Status.BLOCKED -> stringResource(R.string.waiting)
                else -> ""
            }
            Column(Modifier.fillMaxWidth().padding(vertical = 8.dp).testTag("session")) {
                Text(s.title.ifBlank { s.agent }, style = MaterialTheme.typography.bodyLarge)
                Text(listOf(s.group, status).filter { it.isNotBlank() }.joinToString(" · "), style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}
