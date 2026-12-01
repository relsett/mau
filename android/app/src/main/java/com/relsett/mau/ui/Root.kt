package com.relsett.mau.ui

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.platform.testTag
import com.relsett.mau.Format
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.ui.Modifier
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import com.relsett.mau.AppModel

/** Where each screen is (Compose Navigation): the workspace's, and the pairing screen's own. */
object Routes {
    const val SESSIONS = "sessions"
    const val SETTINGS = "settings"
    const val COMPUTERS = "computers"
    /** One computer's page: `computer/primary`, or `computer/<16 hex>`. */
    const val COMPUTER = "computer/{host}"
    const val PRIMARY = "primary"
    /** The pairing screen over the workspace, to add a computer. */
    const val ADD = "add"
    const val PAIR = "pair"
    const val SCAN = "scan"
    /** A session's screen, its id encoded: `session/<id>`. */
    const val SESSION = "session/{id}"
    /** New session (its screen comes with the new-session pull request). */
    const val NEW = "new"

    fun computer(host: String?) = "computer/${host ?: PRIMARY}"
    fun session(id: String) = "session/" + Uri.encode(id)
}

/**
 * The app (RootView in ios/App/RootView.swift): the demo while it shows, the pairing screen until
 * a computer is paired (or while you scan a new code for it), the sessions after.
 */
@Composable
fun MauRoot(model: AppModel) {
    val demo by model.demo.collectAsState()
    val ticket by model.ticket.collectAsState()
    val extras by model.extras.collectAsState()
    val repairing by model.repairing.collectAsState()
    // A surface, not a background: the words on the page take its colour in light and dark.
    Surface(Modifier.fillMaxSize(), color = LocalPalette.current.page) {
        val d = demo
        when {
            d != null -> key(d) { Workspace(d) }
            (ticket == null && extras.isEmpty()) || repairing -> key("pairing") { PairingFlow(model) }
            else -> key(model) { Workspace(model) }
        }
    }
}

/** Pairing, before there is a computer: the screen, and the scanner over it. */
@Composable
private fun PairingFlow(model: AppModel) {
    val nav = rememberNavController()
    NavHost(nav, startDestination = Routes.PAIR) {
        composable(Routes.PAIR) {
            PairingScreen(model, adding = false, scan = { nav.navigate(Routes.SCAN) }, close = { model.repairing.value = false })
        }
        composable(Routes.SCAN) { Scanner(model, nav) }
    }
}

/** The sessions and what opens over them, for the computers paired or the demo. */
@Composable
private fun Workspace(model: AppModel) {
    val nav = rememberNavController()
    NavHost(nav, startDestination = Routes.SESSIONS) {
        composable(Routes.SESSIONS) {
            SessionsScreen(
                model,
                openSettings = { nav.navigate(Routes.SETTINGS) },
                onOpen = { id -> nav.navigate(Routes.session(id)) },
                // TODO(android-new-session): nav.navigate(Routes.NEW) with the host, folder and space.
                onNewSession = { _, _, _ -> },
            )
        }
        composable(Routes.SESSION) { entry ->
            val id = entry.arguments?.getString("id") ?: return@composable
            SessionPlaceholder(model, id, back = { nav.popUntil(Routes.SESSION) })
        }
        composable(Routes.SETTINGS) {
            SettingsScreen(model, back = { nav.popUntil(Routes.SETTINGS) }, openComputers = { nav.navigate(Routes.COMPUTERS) })
        }
        composable(Routes.COMPUTERS) {
            ComputersScreen(
                model,
                back = { nav.popUntil(Routes.COMPUTERS) },
                open = { nav.navigate(Routes.computer(it)) },
                // Over the sessions, as the sheet on iOS: done, it goes back to them.
                add = {
                    model.startAdding()
                    nav.navigate(Routes.ADD) { popUpTo(Routes.SESSIONS) }
                },
            )
        }
        composable(Routes.COMPUTER) { entry ->
            val host = entry.arguments?.getString("host")?.takeIf { it != Routes.PRIMARY }
            ComputerScreen(model, host, back = { nav.popUntil(Routes.COMPUTER) })
        }
        composable(Routes.ADD) {
            val adding by model.addingHost.collectAsState()
            // The primary's own code, scanned here, pairs it again and is done with adding.
            LaunchedEffect(adding) { if (!adding) nav.popUntil(Routes.ADD) }
            val close: () -> Unit = {
                model.cancelAdding()
                nav.popUntil(Routes.ADD)
            }
            BackHandler(onBack = close)
            PairingScreen(model, adding = true, scan = { nav.navigate(Routes.SCAN) }, close = close)
        }
        composable(Routes.SCAN) { Scanner(model, nav) }
    }
}

@Composable
private fun Scanner(model: AppModel, nav: NavHostController) {
    ScannerScreen(
        // A scan and a paste, or two taps, at once: only the first is taken.
        onCode = { code -> if (nav.popUntil(Routes.SCAN)) model.pair(code) },
        close = { nav.popUntil(Routes.SCAN) },
    )
}

/**
 * Back from `route` to the screen under it, if `route` is still the one on top: a second tap
 * must not take the screen under it too and leave nothing. False if it was not on top.
 */
private fun NavHostController.popUntil(route: String): Boolean {
    if (currentBackStackEntry?.destination?.route != route) return false
    return popBackStack()
}

/**
 * While a session's screen shows, its replies count as read: as it opens, as news comes, and as it
 * closes (syncWatches in ios/App/AppModel.swift). For the session screen to call.
 */
@Composable
fun SeenWhileOpen(model: AppModel, id: String) {
    DisposableEffect(id) {
        model.list.visible = id
        model.markSeen(id)
        onDispose {
            if (model.list.visible == id) model.list.visible = null
            model.markSeen(id)
        }
    }
}

// TODO(android-session): the session screen (chat, composer, answers) takes this route's place.
@Composable
private fun SessionPlaceholder(model: AppModel, id: String, back: () -> Unit) {
    SeenWhileOpen(model, id)
    val title = model.list.info(id)?.title?.let(Format::title) ?: ""
    Column(Modifier.fillMaxSize().testTag("session")) { TopBar(title, back) }
}
