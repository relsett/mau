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
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.Modifier
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavGraphBuilder
import androidx.navigation.NavHostController
import androidx.navigation.navArgument
import com.relsett.mau.Trace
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
    /** A holder's workspace on a screen of its own: its holder and `SessionList.Group.key`. */
    const val WORKSPACE = "workspace?holder={holder}&key={key}"
    fun computer(host: String?) = "computer/${host ?: PRIMARY}"
    fun session(id: String) = "session/" + Uri.encode(id)
    fun workspace(ref: WorkspaceRef) = "workspace?holder=${q(ref.holder)}&key=${q(ref.key)}"

    // New session, files, relays, licenses, the guide

    /** New Session, filled in from a workspace's "+" when it has any of these. */
    const val NEW = "new?folder={folder}&space={space}&host={host}&holder={holder}"
    /** A file an agent wrote or named (`path` as it wrote it), in its session. */
    const val FILE = "file?path={path}&session={session}"
    /** Every file of a session. */
    const val FILES = "files?session={session}"
    const val RELAYS = "relays"
    const val LICENSES = "licenses"
    /** Settings → Voice. */
    const val VOICE = "voice"
    /** The guide from Settings: it only shows, and closes. */
    const val GUIDE = "guide"

    fun newSession(folder: String? = null, space: String? = null, host: String? = null, holder: String? = null) =
        "new?folder=${q(folder)}&space=${q(space)}&host=${q(host)}&holder=${q(holder)}"

    fun file(path: String, session: String) = "file?path=${q(path)}&session=${q(session)}"
    fun files(session: String) = "files?session=${q(session)}"

    private fun q(v: String?) = Uri.encode(v ?: "")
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
    val guide by model.showingGuide.collectAsState()
    // A surface, not a background: the words on the page take its colour in light and dark.
    Surface(Modifier.fillMaxSize(), color = LocalPalette.current.page) {
        val d = demo
        when {
            d != null -> key(d) { Workspace(d) }
            guide -> key("guide") { GuideScreen(model, inSettings = false, close = {}) }
            (ticket == null && extras.isEmpty()) || repairing -> key("pairing") { PairingFlow(model) }
            else -> key(model) { Workspace(model) }
        }
    }
}

/** Pairing, before there is a computer: the screen, and the scanner over it. */
@Composable
private fun PairingFlow(model: AppModel) {
    val nav = rememberNavController()
    // The guide's last page: straight to the scanner.
    LaunchedEffect(Unit) {
        if (model.scanOnPairing) {
            model.scanOnPairing = false
            nav.navigate(Routes.SCAN)
        }
    }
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
    LaunchedEffect(Unit) { model.openAtLaunch?.let { model.openAtLaunch = null; nav.navigate(it) } }
    SessionsOnScreen(model, nav)
    // The list's and Settings' (which hides holders from it); a test on a computer keeps none.
    val context = LocalContext.current
    val listPrefs = remember(model) { if (model.isTest && !model.isDemo) ListPrefs(null) else ListPrefs.of(context, demo = model.isDemo) }
    NavHost(nav, startDestination = Routes.SESSIONS) {
        composable(Routes.SESSIONS) {
            SessionsScreen(
                model,
                listPrefs,
                openSettings = { nav.navigate(Routes.SETTINGS) },
                onOpen = { id -> nav.navigate(Routes.session(id)) },
                onNewSession = { host, folder, space, holder -> nav.navigate(Routes.newSession(folder, space, host, holder)) },
                onOpenWorkspace = { nav.navigate(Routes.workspace(it)) },
            )
        }
        composable(Routes.WORKSPACE, arguments = listOf("holder", "key").map { navArgument(it) { defaultValue = "" } }) { entry ->
            val ref = WorkspaceRef(entry.arguments?.getString("holder") ?: "", entry.arguments?.getString("key") ?: "")
            SessionsScreen(
                model,
                listPrefs,
                openSettings = {},
                onOpen = { id -> nav.navigate(Routes.session(id)) },
                onNewSession = { host, folder, space, holder -> nav.navigate(Routes.newSession(folder, space, host, holder)) },
                workspace = ref,
                back = { nav.popEntry(entry.id) },
            )
        }
        composable(Routes.SESSION) { entry ->
            val id = entry.arguments?.getString("id") ?: return@composable
            val openSubagent: (String) -> Unit = { nav.navigate(Routes.session(it)) }
            val session = id.substringBefore('#')
            val openFile: (String) -> Unit = { path -> nav.navigate(Routes.file(path, session)) }
            if (id.contains('#')) {
                SubagentScreen(model, id, back = { nav.popEntry(entry.id) }, openSubagent = openSubagent, openFile = openFile)
            } else {
                SeenWhileOpen(model, id)
                SessionScreen(
                    model, id,
                    back = { nav.popEntry(entry.id) },
                    openSubagent = openSubagent,
                    openFile = openFile,
                    openFiles = { nav.navigate(Routes.files(id)) },
                    openVoiceSettings = { nav.navigate(Routes.VOICE) },
                )
            }
        }
        composable(Routes.SETTINGS) {
            SettingsScreen(model, listPrefs, back = { nav.popUntil(Routes.SETTINGS) }, open = { nav.navigate(it) })
        }
        composable(Routes.VOICE) { VoiceSettingsScreen(back = { nav.popUntil(Routes.VOICE) }) }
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
        moreRoutes(model, nav)
    }
}

/** New session, files, relays, licenses and the guide over the sessions. */
private fun NavGraphBuilder.moreRoutes(model: AppModel, nav: NavHostController) {
    fun arg(entry: NavBackStackEntry, name: String) = entry.arguments?.getString(name)?.ifEmpty { null }
    composable(Routes.NEW, arguments = listOf("folder", "space", "host", "holder").map { navArgument(it) { defaultValue = "" } }) { entry ->
        val preset = NewSessionPreset(arg(entry, "folder"), arg(entry, "space"), arg(entry, "host"), arg(entry, "holder"))
        val close = { nav.popUntil(Routes.NEW) }
        NewSessionScreen(model, preset, close = { close() }, onStart = { id ->
            close()
            Trace.event("new session")
            nav.navigate(Routes.session(id))
        })
    }
    composable(Routes.FILE, arguments = listOf("path", "session").map { navArgument(it) { defaultValue = "" } }) { entry ->
        FileScreen(model, session = arg(entry, "session") ?: "", path = arg(entry, "path") ?: "", back = { nav.popUntil(Routes.FILE) })
    }
    composable(Routes.FILES, arguments = listOf(navArgument("session") { defaultValue = "" })) { entry ->
        val session = arg(entry, "session") ?: ""
        SessionFilesScreen(model, session, back = { nav.popUntil(Routes.FILES) }, open = { nav.navigate(Routes.file(it, session)) })
    }
    composable(Routes.RELAYS) { RelaysScreen(model, back = { nav.popUntil(Routes.RELAYS) }) }
    composable(Routes.LICENSES) { LicensesScreen(back = { nav.popUntil(Routes.LICENSES) }) }
    composable(Routes.GUIDE) { GuideScreen(model, inSettings = true, close = { nav.popUntil(Routes.GUIDE) }) }
}

@Composable
private fun Scanner(model: AppModel, nav: NavHostController) {
    ScannerScreen(
        // A scan and a paste, or two taps, at once: only the first is taken.
        onCode = { code, via -> if (nav.popUntil(Routes.SCAN)) model.pair(code, via) },
        close = { nav.popUntil(Routes.SCAN) },
    )
}

/**
 * The session screens on the back stack are the ones watched (`AppModel.showing`); sessions asked
 * for from outside the screens (`AppModel.toOpen`) open.
 */
@Composable
private fun SessionsOnScreen(model: AppModel, nav: NavHostController) {
    val stack by nav.currentBackStack.collectAsState()
    LaunchedEffect(stack) {
        model.showing(stack.filter { it.destination.route == Routes.SESSION }.mapNotNull { it.arguments?.getString("id") })
        model.onTop = stack.lastOrNull()?.takeIf { it.destination.route == Routes.SESSION }?.arguments?.getString("id")
    }
    val toOpen by model.toOpen.collectAsState()
    LaunchedEffect(toOpen) {
        val ids = toOpen ?: return@LaunchedEffect
        model.toOpen.value = null
        for (id in ids) nav.navigate(Routes.session(id))
    }
    // A notification's session takes the place of whatever was open over the list (iOS's path = [id]).
    val alone by model.toOpenAlone.collectAsState()
    LaunchedEffect(alone) {
        val id = alone ?: return@LaunchedEffect
        model.toOpenAlone.value = null
        nav.navigate(Routes.session(id)) { popUpTo(Routes.SESSIONS) }
    }
}

/** Back from the screen of back stack entry `id`, if it is still the one on top (see `popUntil(route)`). */
private fun NavHostController.popEntry(entry: String): Boolean {
    if (currentBackStackEntry?.id != entry) return false
    return popBackStack()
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

