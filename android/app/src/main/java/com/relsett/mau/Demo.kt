package com.relsett.mau

import com.relsett.mau.core.AgentModel
import com.relsett.mau.core.AgentSpec
import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.Capabilities
import com.relsett.mau.core.Named
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.Choice
import com.relsett.mau.core.Completion
import com.relsett.mau.core.Dir
import com.relsett.mau.core.FormAnswer
import com.relsett.mau.core.Heard
import com.relsett.mau.core.Limit
import com.relsett.mau.core.MauException
import com.relsett.mau.core.PastSession
import com.relsett.mau.core.Progress
import com.relsett.mau.core.TranscribeListener
import com.relsett.mau.core.RemoteFile
import com.relsett.mau.core.Role
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.SessionListener
import com.relsett.mau.core.Places
import com.relsett.mau.core.Space
import com.relsett.mau.core.Status
import com.relsett.mau.core.Tool
import com.relsett.mau.core.ToolState
import com.relsett.mau.core.WatcherInterface
import com.relsett.mau.core.BgTask
import com.relsett.mau.core.Meta
import com.relsett.mau.core.PlanStep
import com.relsett.mau.core.QuestionForm
import com.relsett.mau.core.StepState
import com.relsett.mau.core.UsageCount
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.io.File
import java.util.UUID

/**
 * The computer, played (ios/App/Demo.swift): "Try the demo" on the pairing screen, and the UI
 * tests' MAU_DEMO. Everything stays on the phone. Its chats stream as a computer's would
 * (`watch`); a message lands in the chat a moment after it is sent, a choice starts the agent
 * working, Escape stops it.
 */
class DemoBackend(
    private val list: SessionList,
    private val ru: Boolean,
    /** MAU_DEMO_SLOW_RECENT: a computer with many transcripts, for checking New Session doesn't wait on them. */
    private val slowRecent: Boolean = false,
    /** The debug launch's MAU_DEMO_* asks for the chats (`Demo.make`). */
    private val flags: Set<String> = emptySet(),
    /** Where the played computer's news comes from (the main thread unless said; made when first needed). */
    scope: CoroutineScope? = null,
) : Backend {
    private val scope: CoroutineScope by lazy { scope ?: CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate) }

    /** The demo's chats, by session id. */
    val seeds: Map<String, Demo.Seed> = Demo.make(ru, flags = flags).second

    /** A chat as the played computer has it now, and who watches it. */
    private class Chat(seed: Demo.Seed) {
        val items = seed.items.toMutableList()
        var status = seed.status
        var choices = seed.choices
        var activity = seed.activity
        var question = seed.question
        var form = seed.form
        var meta = seed.meta
        val watching = mutableListOf<SessionListener>()

        val next: ULong get() = items.lastOrNull()?.let { it.idx + 1u } ?: 0u

        fun state(l: SessionListener) = l.state(status, choices, activity, question, form)
    }

    private val chats = HashMap<String, Chat>()
    /** Chats whose news has started coming. */
    private val playing = HashSet<String>()

    private fun chat(session: String): Chat = chats.getOrPut(session) { Chat(seeds[session] ?: Demo.Seed()) }

    /** What the chat holds from `chatFrom` on (all of it, as a new transcript, for a key of another), then its state. */
    override fun watch(session: String, chatFrom: ULong, chatKey: String?, listener: SessionListener): WatcherInterface {
        val c = chat(session)
        val again = chatKey == KEY
        listener.chat(if (again) c.items.filter { it.idx >= chatFrom } else c.items.toList(), !again, KEY, c.next)
        c.state(listener)
        c.meta?.let(listener::meta)
        c.watching += listener
        // News the demo has in store for this chat (MAU_DEMO_LATER), as an agent at work.
        if (playing.add(session)) Demo.later(session, flags, c.next)?.let { later ->
            scope.launch {
                for (item in later) {
                    delay(500)
                    if (c.items.any { it.idx == item.idx }) continue
                    c.items += item
                    for (l in c.watching.toList()) l.chat(listOf(item), false, null, c.next)
                }
            }
        }
        return object : WatcherInterface {
            override fun stop() {
                c.watching.remove(listener)
            }
        }
    }

    /** As the computer does it: it confirms at once, and the transcript has the message a moment later. */
    override suspend fun send(text: String, session: String, sentMs: Long) {
        delay(300)
        scope.launch {
            delay(1500)
            val c = chat(session)
            val item = ChatItem(c.next, Role.USER, text, null, System.currentTimeMillis(), null, false)
            c.items += item
            for (l in c.watching.toList()) l.chat(listOf(item), false, null, c.next)
        }
    }

    private fun setState(session: String, status: Status, activity: String?) {
        val c = chat(session)
        c.status = status
        c.choices = emptyList()
        c.activity = activity
        c.question = null
        c.form = null
        for (l in c.watching.toList()) c.state(l)
    }

    override suspend fun key(key: String, session: String) {
        when (key) {
            "SendNow" -> return
            "Escape" -> {
                delay(800)
                setState(session, Status.IDLE, null)
            }
            else -> {
                delay(600)
                setState(session, Status.WORKING, "Working… 1s")
            }
        }
    }

    override suspend fun answer(key: String, question: String?, session: String) = key(key, session)
    override suspend fun answerForm(answers: List<FormAnswer>, requestId: String?, session: String) = key("1", session)

    override suspend fun setMode(mode: String, session: String) {
        val c = chat(session)
        val meta = (c.meta ?: Meta(null, null, emptyList(), emptyList(), emptyList(), null)).copy(mode = mode)
        c.meta = meta
        for (l in c.watching.toList()) l.meta(meta)
    }

    /** Photos stay on the phone in the demo. */
    override suspend fun upload(name: String, path: String, session: String) = ""

    /** None: the app falls back to the agent's usual commands. */
    override suspend fun complete(word: String, session: String): List<Completion> = throw MauException.Unreachable()

    override suspend fun taskOutput(path: String) =
        (1..40).joinToString("\n") { "Test Case 'test$it' passed (${(it % 7) + 9.5} seconds)." }

    override suspend fun item(idx: ULong, session: String): ChatItem = throw MauException.Unreachable()
    /** The pictures the demo's agent names: none, unless a test asks for one (MAU_DEMO_PICTURE). */
    override suspend fun image(path: String, host: String?): File? {
        if ("PICTURE" !in flags || path != Demo.PICTURE) return RemoteImages.cachedFile(path, host)
        delay(300)
        return Demo.picture(path)
    }

    override suspend fun fileInfo(path: String, session: String): RemoteFile {
        val text = Demo.files[path] ?: throw MauException.Rejected("$path: not a file the agent named")
        return RemoteFile(path, text.toByteArray().size.toULong(), Demo.FILES_MS)
    }

    override suspend fun fetchFile(path: String, session: String, have: Long?, dest: String, progress: Progress): RemoteFile {
        val info = fileInfo(path, session)
        delay(400)
        if (have != info.modifiedMs) File(dest).writeText(Demo.files[path] ?: "")
        return info
    }

    /** The new name shows at once; an empty one gives back the agent's own. */
    override suspend fun rename(session: String, title: String) {
        val (host, id) = HostID.split(session)
        val own = (if (host == null) Demo.make(ru, flags = flags).first else Demo.server(ru)).firstOrNull { it.id == id }?.title ?: return
        val h = hosts().firstOrNull { it.host == host }
        if (h != null) h.didList(h.sessions.map { if (it.id == id) it.copy(title = title.ifEmpty { own }) else it })
        list.set(list.sessions.value.map { if (it.id == session) it.copy(title = title.ifEmpty { own }) else it })
    }
    override suspend fun close(session: String) {
        val (host, id) = HostID.split(session)
        // The second computer lists it no more either.
        hosts().firstOrNull { it.host == host }?.let { h -> h.didList(h.sessions.filterNot { it.id == id }) }
        list.remove(session)
    }

    /** The demo's other computers (MAU_DEMO_HOSTS). */
    var hosts: () -> List<ExtraHost> = { emptyList() }
    override suspend fun folders() = Demo.folders

    /** CODEX_APP: a computer with Codex Desktop, which starts Codex in its app too. */
    override suspend fun capabilities(host: String?) = Demo.capabilities.let { c ->
        if ("CODEX_APP" !in flags) c else c.copy(
            agents = c.agents + c.agents.first { it.id == "codex" }.copy(id = "codex-app", name = "agent.codex-app"),
            words = c.words + ("en" to c.words.getValue("en") + ("agent.codex-app" to "Codex app")),
        )
    }

    override suspend fun places() = Places(
        listOf(Space("w1", "Mau", 1u, "herdr", "/Users/me/src/mau"), Space("w2", Demo.t(ru, "Notes", "Заметки"), 2u, "herdr", "/Users/me/notes")),
        listOf("herdr", "tmux"),
        listOf("herdr"),
    )
    override suspend fun dir(path: String) = Dir(path.ifEmpty { "/Users/me" }, listOf("notes", "src"))

    override suspend fun recent(): List<PastSession> {
        if (slowRecent) delay(20_000)
        val now = System.currentTimeMillis()
        return listOf(
            PastSession("claude", "a1", "/Users/me/src/mau", Demo.t(ru, "Fix flaky login test on CI", "Нестабильный тест логина на CI"), now - 3_600_000),
            PastSession("codex", "b2", "/Users/me/src/website", Demo.t(ru, "Migrate settings screen", "Перевести экран настроек"), now - 86_400_000),
        )
    }

    override suspend fun newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?) =
        "demo:" + UUID.randomUUID().toString().take(4)

    /** The demo's computer "reads" every take as the same request, after a moment. */
    override suspend fun transcribe(path: String, session: String, languages: List<String>, listener: TranscribeListener): Heard {
        listener.transcribing()
        delay(1_200)
        return Heard(Demo.t(ru, "Run the tests again and tell me which ones failed.", "Запусти тесты ещё раз и скажи, какие упали."), if (ru) "ru" else "en")
    }
    override suspend fun keepDictation(id: String, at: Long, text: String, engine: String, path: String) = throw MauException.Unreachable()

    companion object {
        /** The demo's one transcript key: a watch with another starts the chat over. */
        const val KEY = "demo"

        /** Sets the stage: the sessions and the limits. */
        fun stage(model: AppModel, ru: Boolean, empty: Boolean = false, lost: Boolean = false, flags: Set<String> = emptySet()) {
            model.connection.pretendOnline()
            Catalog.shared.demo = Demo.capabilities
            val sessions = if (empty) emptyList() else Demo.make(ru, flags = flags).first
            // Oh My Pi is done with a reply not yet read: the list knew the session from before.
            model.list.set(sessions.map { if (it.id == Demo.UNREAD) it.copy(lastReplyMs = it.lastReplyMs - 60_000) else it })
            model.list.set(sessions)
            model.list.fresh = true
            val resets = System.currentTimeMillis() + 2 * 3_600_000
            model.list.usage.value = listOf(
                AgentUsage(
                    "claude",
                    listOf(Limit("5h", 34.0, resets, "limit.5h"), Limit("7d", 61.0, resets + 3 * 86_400_000, "limit.7d")),
                    counts = listOf(UsageCount("count.today", 48_200_000u), UsageCount("count.7d", 610_000_000u)),
                ),
                AgentUsage(
                    "codex",
                    listOf(Limit("7d", 88.0, resets + 86_400_000, "limit.7d")),
                    counts = listOf(UsageCount("count.today", 9_400_000u), UsageCount("count.7d", 230_000_000u)),
                ),
                // An agent and a kind of limit the app has no idea of.
                AgentUsage("kimi", listOf(Limit("K2 30d", 40.0, resets + 9 * 86_400_000, "limit.30d", "K2", "$12")), "Kimi"),
            )
            // MAU_DEMO_LOST: the computer stops answering.
            if (lost) model.connection.pretendLost()
        }

        /** MAU_DEMO_HOSTS: a second computer with sessions of its own. */
        fun stageHost(model: AppModel, ru: Boolean) {
            model.addDemoHost("MacBook", Demo.t(ru, "Server", "Сервер"), Demo.server(ru))
            (model.backend as? DemoBackend)?.hosts = { model.extras.value }
        }
    }
}

/** Sample data for the demo. Nothing here is used with a computer. */
object Demo {
    /** What the demo's computer says about its agents and holders, as a host does (host/src/capabilities.rs). */
    val capabilities: Capabilities by lazy {
        fun named(kind: String, ids: List<String>) = ids.map { Named(it, "$kind.$it") }
        val efforts = named("effort", listOf("low", "medium", "high", "max"))
        fun agent(
            id: String, models: List<Pair<String, String>>, switchModel: String, idleOnly: Boolean, effort: String,
            modes: List<String> = emptyList(), compact: Boolean, sendNow: Boolean = false, commands: List<String>,
        ) = AgentSpec(
            id = id, name = "agent.$id", starts = true, chat = true, models = models.map { AgentModel(id, it.first, it.second) },
            switchModel = switchModel, idleOnly = idleOnly, efforts = efforts, effortCommand = effort, modes = named("mode", modes),
            compact = if (compact) "/compact" else null, sendNow = sendNow, shell = sendNow, commands = commands,
        )
        Capabilities(
            agents = listOf(
                agent("claude", listOf("fable" to "Fable", "opus" to "Opus", "sonnet" to "Sonnet", "haiku" to "Haiku"), "/model {}", false, "/effort {}",
                    listOf("default", "acceptEdits", "plan", "auto"), compact = true, sendNow = true,
                    commands = listOf("/compact", "/clear", "/context", "/model", "/effort", "/review", "/init", "/cost")),
                agent("codex", listOf("gpt-6-astra" to "GPT-6-Astra", "gpt-6-sol" to "GPT-6-Sol"), "/model {}", true, "/model --reasoning={}",
                    compact = true, commands = listOf("/compact", "/new", "/model", "/approvals", "/review", "/status", "/init")),
                agent("omp", emptyList(), "/switch {}", true, "/effort {}", compact = false,
                    commands = listOf("/compact", "/clear", "/new", "/model", "/switch", "/effort", "/plan")),
            ),
            holders = named("holder", listOf("herdr", "herdr-gui", "codex-app", "tmux")),
            words = mapOf(
                "en" to mapOf(
                    "agent.claude" to "Claude", "agent.codex" to "Codex", "agent.omp" to "Oh My Pi",
                    "holder.herdr" to "Herdr", "holder.herdr-gui" to "Herdr GUI", "holder.codex-app" to "Codex", "holder.tmux" to "tmux",
                    "mode.default" to "Ask", "mode.acceptEdits" to "Edits", "mode.plan" to "Plan", "mode.auto" to "Auto",
                    "effort.low" to "Low", "effort.medium" to "Medium", "effort.high" to "High", "effort.max" to "Max",
                    "limit.5h" to "5 hours", "limit.7d" to "Week", "limit.30d" to "Month", "count.today" to "Tokens today", "count.7d" to "Tokens in 7 days",
                ),
                "ru" to mapOf(
                    "mode.default" to "Спрашивать", "mode.acceptEdits" to "Правки", "mode.plan" to "План", "mode.auto" to "Авто",
                    "effort.low" to "Низкое", "effort.medium" to "Среднее", "effort.high" to "Высокое", "effort.max" to "Макс.",
                    "limit.5h" to "5 часов", "limit.7d" to "Неделя", "limit.30d" to "Месяц", "count.today" to "Токены сегодня", "count.7d" to "Токены за 7 дней",
                ),
            ),
        )
    }

    data class Seed(
        val items: List<ChatItem> = emptyList(),
        val status: Status = Status.IDLE,
        val choices: List<Choice> = emptyList(),
        val activity: String? = null,
        val question: String? = null,
        val form: QuestionForm? = null,
        /** Model, context, mode, plan and background tasks. */
        val meta: Meta? = null,
    )

    val folders = listOf("/Users/me/src/mau", "/Users/me/src/website", "/Users/me/notes")

    /** The sample text in the app's language: Russian when it runs in Russian, else English. */
    fun t(ru: Boolean, en: String, rus: String) = if (ru) rus else en

    /** The session done with a reply you have not read. */
    const val UNREAD = "demo:11"

    const val FILES_MS = 1_795_000_000_000L

    /** What the agent of "Release notes" wrote. */
    val files = mapOf(
        "/Users/me/notes/release-notes.md" to """
            # Mau 2.4

            ## New
            - **Files from the agents.** A report, a page or a PDF an agent made opens on the phone: from its card under the message, or from the session's files.
            - Each message shows its time.

            ## Fixed
            - The login test no longer fails on slow CI runners.
            - Reconnecting after a long sleep takes a second, not a minute.

            | Area | Changes |
            |---|---|
            | Chat | 4 |
            | Sessions | 2 |
        """.trimIndent(),
        "/Users/me/notes/release-notes.html" to """
            <!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
            <style>body{font:17px sans-serif;margin:24px;line-height:1.45;color:#1d1d1f;background:#fff}
            h1{font-size:28px}li{margin:6px 0}@media(prefers-color-scheme:dark){body{color:#f5f5f7;background:#111}}</style></head>
            <body><h1>Mau 2.4</h1><h2>New</h2><ul><li><b>Files from the agents</b> open on the phone.</li><li>Each message shows its time.</li></ul>
            <h2>Fixed</h2><ul><li>The login test no longer fails on slow CI runners.</li><li>Reconnecting after a long sleep takes a second.</li></ul></body></html>
        """.trimIndent(),
    )

    /** The second computer's sessions (MAU_DEMO_HOSTS), in tmux folders. */
    fun server(ru: Boolean, now: Long = System.currentTimeMillis()): List<SessionInfo> {
        fun info(id: String, title: String, cwd: String, status: Status, ago: Long) = SessionInfo(
            id = id, backend = "tmux", agent = "codex", title = title, cwd = cwd, status = status,
            activityMs = now - ago, hasChat = true, lastMessageMs = now - ago, lastReplyMs = now - ago,
            seenMs = now, group = "", space = null, spaceOrder = 0u,
        )
        return listOf(
            info("tmux:%1", t(ru, "Nightly backup check", "Проверка ночного бэкапа"), "/home/me/ops", Status.WORKING, 20_000),
            info("tmux:%2", t(ru, "Rotate the TLS certificates", "Обновить TLS-сертификаты"), "/home/me/ops", Status.IDLE, 2_400_000),
        )
    }

    /** The sessions, and the chats of those that have one to show. */
    fun make(ru: Boolean, now: Long = System.currentTimeMillis(), flags: Set<String> = emptySet()): Pair<List<SessionInfo>, Map<String, Seed>> {
        fun t(en: String, rus: String) = t(ru, en, rus)
        // Herdr spaces in sidebar order: Mau 1, Notes 2, Website 3.
        val spaces = mapOf(
            "/Users/me/src/mau" to Triple("w1", "Mau", 1u),
            "/Users/me/notes" to Triple("w2", t("Notes", "Заметки"), 2u),
            "/Users/me/src/website" to Triple("w3", t("Website", "Сайт"), 3u),
        )
        fun info(id: String, agent: String, title: String, cwd: String, status: Status, ago: Long, seen: Boolean = true): SessionInfo {
            val space = spaces[cwd]
            return SessionInfo(
                id = id, backend = "herdr", agent = agent, title = title, cwd = cwd, status = status,
                activityMs = now - ago, hasChat = true, lastMessageMs = now - ago, lastReplyMs = now - ago,
                seenMs = if (seen) now else 0, group = space?.second ?: Format.folder(cwd),
                space = space?.first, spaceOrder = space?.third ?: 0u,
            )
        }
        var list = listOf(
            info("demo:1", "claude", t("✳ Fix flaky login test on CI", "✳ Нестабильный тест логина на CI"), "/Users/me/src/mau", Status.BLOCKED, 40_000, seen = false),
            info("demo:2", "codex", t("Migrate settings screen to the new design system", "Перевести экран настроек на новую дизайн-систему"), "/Users/me/src/website", Status.WORKING, 5_000, seen = false),
            info(UNREAD, "omp", t("Speed up search on the docs site", "Ускорить поиск по документации"), "/Users/me/src/website", Status.IDLE, 1_500_000, seen = false),
            info("demo:3", "claude", t("✳ Release notes", "✳ Заметки к выпуску"), "/Users/me/notes", Status.IDLE, 3_600_000),
            info("demo:4", "claude", t("✳ Relay reconnect backoff", "✳ Быстрое переподключение к реле"), "/Users/me/src/mau", Status.IDLE, 900_000),
            info("demo:5", "codex", t("Live Activity sizes", "Размеры Live Activity"), "/Users/me/src/mau", Status.IDLE, 7_200_000),
            info("demo:6", "claude", t("✳ Push buttons for plan approval", "✳ Кнопки одобрения плана в пушах"), "/Users/me/src/mau", Status.IDLE, 26_000_000),
            info("demo:7", "codex", t("Whisper warm-up on launch", "Прогрев Whisper при запуске"), "/Users/me/src/mau", Status.IDLE, 90_000_000),
            info("demo:8", "claude", t("✳ Pairing QR one-time secret", "✳ Одноразовый секрет в QR для пары"), "/Users/me/src/mau", Status.IDLE, 430_000_000),
            info("demo:10", "codex", t("Trip packing list", "Список вещей в поездку"), "/Users/me/notes", Status.IDLE, 900_000_000),
            info("demo:9", "claude", t("✳ Pricing page copy", "✳ Текст страницы с ценами"), "/Users/me/src/website", Status.IDLE, 10_000_000, seen = false),
        )
        if ("MANY" in flags) {
            list = list + (1..30).map { n ->
                info("demo:many$n", "claude", "Notes #$n", "/Users/me/src/mau", Status.IDLE, 30_000_000L + n * 1000)
            }
        }
        // Two holders for the tests of their tabs (MAU_DEMO_TMUX): tmux's sessions, by its own.
        if ("TMUX" in flags || "HOLDERS" in flags) {
            fun tmux(id: String, title: String, cwd: String, session: String, ago: Long) = SessionInfo(
                id = id, backend = "tmux", agent = "claude", title = title, cwd = cwd, status = Status.IDLE,
                activityMs = now - ago, hasChat = true, lastMessageMs = now - ago, lastReplyMs = now - ago,
                seenMs = now, group = Format.folder(cwd), space = null, spaceOrder = 1u, holderGroup = session,
            )
            list = list + listOf(
                tmux("demo:t1", "✳ Nightly backup script", "/Users/me/ops", "ops", 600_000),
                tmux("demo:t2", "✳ Disk usage report", "/Users/me/ops/reports", "ops", 1_200_000),
            )
        }
        // All four holders besides Recent (MAU_DEMO_HOLDERS), to exercise horizontal tab scrolling.
        if ("HOLDERS" in flags) {
            list = list + listOf(
                SessionInfo(
                    id = "demo:g1", backend = "herdr-gui", agent = "claude", title = "✳ Desktop window layout",
                    cwd = "/Users/me/src/mau", status = Status.IDLE, activityMs = now - 500_000, hasChat = true,
                    lastMessageMs = now - 500_000, lastReplyMs = now - 500_000, seenMs = now, group = "Desktop",
                    space = "gui1", spaceOrder = 0u,
                ),
                SessionInfo(
                    id = "demo:c1", backend = "codex-app", agent = "codex", title = "Codex thread review",
                    cwd = "/Users/me/src/mau", status = Status.IDLE, activityMs = now - 700_000, hasChat = true,
                    lastMessageMs = now - 700_000, lastReplyMs = now - 700_000, seenMs = now, group = "mau",
                    space = null, spaceOrder = 0u,
                ),
            )
        }
        fun msg(i: Int, role: Role, text: String) = ChatItem(i.toULong(), role, text, null, now, null, false)
        /** An edit names its file (`file`, the computer's path). */
        fun step(i: Int, name: String, text: String, detail: String?, state: ToolState, output: String? = null, file: String? = null, agent: String? = null) =
            ChatItem(i.toULong(), Role.TOOL, text, detail, now, Tool(name, state, output, agent, listOfNotNull(file)), false)
        fun wrote(i: Int, path: String) = ChatItem(
            i.toULong(), Role.TOOL, "Write ${Format.folder(path)}", files[path]?.let { "+" + it.replace("\n", "\n+") }, now,
            Tool("Write", ToolState.DONE, null, null, listOf(path)), false,
        )

        val first = Seed(
            items = listOf(
                msg(0, Role.USER, t("The login test fails about once in ten runs on CI. Find out why.",
                    "Тест логина падает на CI примерно в одном запуске из десяти. Выясни почему.")),
                msg(1, Role.ASSISTANT, t("I'll read the test first, and have a subagent go through the recent CI failures meanwhile.",
                    "Сначала прочитаю тест, а субагент пока разберёт недавние падения на CI.")),
                step(2, "Agent", t("Agent: Find recent CI failures", "Agent: Найти недавние падения на CI"), null, ToolState.DONE, agent = "toolu_demo"),
                step(3, "Read", "Read LoginTests.swift", null, ToolState.DONE,
                    "func testLogin() async throws {\n    let app = try await launch()\n    try await app.login(user: \"demo\")\n    XCTAssertTrue(app.isLoggedIn)\n}"),
                step(4, "Bash", "$ rg -n \"sleep\" Tests", "rg -n \"sleep\" Tests", ToolState.DONE,
                    "Tests/LoginTests.swift:41: try await Task.sleep(for: .milliseconds(200))"),
                step(5, "Bash", "$ gh run view 4417 --log-failed", "gh run view 4417 --log-failed", ToolState.FAILED, "error: could not find run 4417"),
                step(6, "Bash", "$ gh run list --workflow ci.yml -L 20", "gh run list --workflow ci.yml -L 20", ToolState.DONE,
                    "✓ main  CI  4419\nX main  CI  4418\n✓ main  CI  4416"),
                msg(7, Role.ASSISTANT, t("## Cause\nThe test waits a fixed **200 ms** for the session cookie. On a slow runner the cookie arrives later, so `isLoggedIn` is still false. Two of the last 50 runs failed this way.\n\n## Fix\n- wait for the cookie instead of sleeping\n- add a 5 s timeout",
                    "## Причина\nТест ждёт cookie сессии ровно **200 мс**. На медленном раннере cookie приходит позже, и `isLoggedIn` ещё false. Так упали два из последних 50 запусков.\n\n## Исправление\n- ждать cookie, а не спать\n- добавить таймаут 5 с")),
                step(8, "Edit", "Edit LoginTests.swift",
                    "-     try await Task.sleep(for: .milliseconds(200))\n+     try await app.waitForCookie(timeout: .seconds(5))", ToolState.RUNNING,
                    file = "/Users/me/src/mau/Tests/LoginTests.swift"),
            ),
            status = Status.BLOCKED,
            question = "Do you want to make this edit to LoginTests.swift?",
            choices = listOf(
                Choice("1", "Yes", true),
                Choice("2", "Yes, and don't ask again for this file", false),
                Choice("3", "No, and tell Claude what to do differently", false),
            ),
        )
        val second = Seed(
            items = listOf(
                msg(0, Role.USER, t("Move the settings screen to the new components.", "Переведи экран настроек на новые компоненты.")),
                msg(1, Role.ASSISTANT, if (ru) {
                    "Что куда переезжает:\n\n| Экран | Было | Стало |\n|---|---|---|\n| Настройки | `List` со своими строками | `Form` с `LabeledContent` |\n| Профиль | таблица UIKit | SwiftUI `Form` |\n| О программе | статичный HTML | `Text` с Markdown |\n\nИ тесты:\n\n| Тест | Итог | Время | Запуски | Заметки |\n|:--|:-:|--:|--:|---|\n| SettingsTests | прошёл | 1,2 с | 3 | |\n| ProfileTests | упал | 0,8 с | 3 | снимок отличается на 2 px |\n\nСейчас делаю `SettingsView`."
                } else {
                    "Here is what moves where:\n\n| Screen | Old | New |\n|---|---|---|\n| Settings | `List` with custom rows | `Form` with `LabeledContent` |\n| Profile | UIKit table | SwiftUI `Form` |\n| About | static HTML | `Text` with Markdown |\n\nAnd the tests:\n\n| Test | Status | Time | Runs | Notes |\n|:--|:-:|--:|--:|---|\n| SettingsTests | passed | 1.2 s | 3 | |\n| ProfileTests | failed | 0.8 s | 3 | snapshot differs by 2 px |\n\nWorking on `SettingsView` now."
                }),
                step(2, "exec", "$ rg -l SettingsView", "rg -l SettingsView", ToolState.DONE, "Sources/Settings/SettingsView.swift\nSources/App/RootView.swift"),
                step(3, "Edit", "Edit SettingsView.swift", "-     List {\n+     Form {", ToolState.DONE, file = "/Users/me/src/website/Sources/Settings/SettingsView.swift"),
                step(4, "exec", "$ swift build", "swift build", ToolState.DONE, "Build complete! (14.2s)"),
                msg(5, Role.ASSISTANT, t("Settings is on `Form` now and builds. Next: the colors and type move to tokens.",
                    "Настройки уже на `Form` и собираются. Дальше цвета и шрифты переезжают в токены.")),
                step(6, "exec", "$ rg -n \"Color\\(red:\" Sources/Settings", "rg -n \"Color\\(red:\" Sources/Settings", ToolState.DONE,
                    "Sources/Settings/SettingsView.swift:88: .foregroundStyle(Color(red: 0.2, green: 0.4, blue: 1))\nSources/Settings/ProfileRow.swift:21: .background(Color(red: 0.95, green: 0.95, blue: 0.97))"),
                step(7, "Edit", "Edit ProfileRow.swift", "-     .background(Color(red: 0.95, green: 0.95, blue: 0.97))\n+     .background(Tokens.surface)", ToolState.DONE,
                    file = "/Users/me/src/website/Sources/Settings/ProfileRow.swift"),
                step(8, "exec", "$ swift test --filter Settings", "swift test --filter Settings", ToolState.RUNNING,
                    "Test Case 'SettingsTests.testToggles' passed (0.41 seconds)\nTest Case 'SettingsTests.testDarkMode' passed (0.38 seconds)\nTest Case 'ProfileTests.testRow' started"),
            ),
            status = Status.WORKING,
            activity = t("Working 42s", "Работает 42 с"),
        )
        val third = Seed(
            items = listOf(
                msg(0, Role.USER, t("Write the release notes for 2.4 from the merged PRs: Markdown, and a page I can send.",
                    "Напиши заметки к выпуску 2.4 по слитым PR: Markdown и страницу, которую можно отправить.")),
                step(1, "Bash", "$ gh pr list --state merged -L 30", "gh pr list --state merged -L 30", ToolState.DONE,
                    "#212 Files from the agents\n#209 Each message shows its time\n#205 Wait for the cookie in testLogin"),
                wrote(2, "/Users/me/notes/release-notes.md"),
                wrote(3, "/Users/me/notes/release-notes.html"),
                msg(4, Role.ASSISTANT, t("Done: [release-notes.md](/Users/me/notes/release-notes.md) has the notes, and `/Users/me/notes/release-notes.html` is the page to send.",
                    "Готово: заметки в [release-notes.md](/Users/me/notes/release-notes.md), а `/Users/me/notes/release-notes.html` — страница для отправки.")),
                msg(5, Role.ASSISTANT, t("To put the page online, run this here: the upload asks for your SSH key.\n\n```\n! scripts/publish-notes 2.4\n```\n\nTo see what goes out first: `! git log --oneline v2.3..v2.4`. Or tell me where to publish with `! <command>`.",
                    "Чтобы выложить страницу, запустите это здесь: загрузка спросит ваш SSH-ключ.\n\n```\n! scripts/publish-notes 2.4\n```\n\nЧто уйдёт, можно сначала посмотреть: `! git log --oneline v2.3..v2.4`. Или скажите, куда публиковать, через `! <command>`.")),
            ),
        )
        val sub = Seed(
            items = listOf(
                msg(0, Role.USER, t("Find the CI runs of the last week where LoginTests failed, and what the failures say.",
                    "Найди запуски CI за неделю, где упал LoginTests, и что говорят ошибки.")),
                step(1, "Bash", "$ gh run list --workflow ci.yml -L 50 --json conclusion,databaseId", null, ToolState.DONE),
                step(2, "Bash", "$ gh run view 4418 --log-failed", null, ToolState.DONE, "LoginTests.testLogin: XCTAssertTrue failed"),
                msg(3, Role.ASSISTANT, t("Two of the last 50 runs failed, both in `testLogin` on the same assertion: **isLoggedIn** was false right after the 200 ms sleep.",
                    "Из последних 50 запусков упали два, оба в `testLogin` на одной проверке: **isLoggedIn** был false сразу после паузы в 200 мс.")),
            ),
        )
        // Oh My Pi, done: measured, changed three files, measured again, ran the tests.
        val index = "/Users/me/src/website/src/search/index.ts"
        val tokenize = "/Users/me/src/website/src/search/tokenize.ts"
        val tests = "/Users/me/src/website/src/search/search.test.ts"
        val pi = Seed(
            items = listOf(
                msg(0, Role.USER, t("Search on the docs site takes two seconds. Make it fast.", "Поиск по документации думает две секунды. Сделай его быстрым.")),
                msg(1, Role.ASSISTANT, t("I'll measure it first.", "Сначала замерю.")),
                step(2, "Bash", "$ npm run bench:search", "npm run bench:search", ToolState.DONE, "search  p50 1840 ms  p95 2310 ms"),
                step(3, "Read", "Read index.ts", null, ToolState.DONE,
                    "export function search(q: string) {\n  const index = buildIndex(pages)\n  return index.query(tokenize(q))\n}"),
                msg(4, Role.ASSISTANT, t("The index is built anew for **every query**. I'll build it once at startup and cache the tokens.",
                    "Индекс строится **на каждый запрос**. Построю его один раз и закеширую токены.")),
                step(5, "Edit", "Edit index.ts",
                    "-export function search(q: string) {\n-  const index = buildIndex(pages)\n-  return index.query(tokenize(q))\n-}\n+const index = buildIndex(pages)\n+\n+export function search(q: string) {\n+  return index.query(tokenize(q))\n+}",
                    ToolState.DONE, file = index),
                step(6, "Edit", "Edit tokenize.ts",
                    "+const cache = new Map<string, string[]>()\n+\n export function tokenize(s: string) {\n-  return s.toLowerCase().split(/\\W+/)\n+  let t = cache.get(s)\n+  if (!t) {\n+    t = s.toLowerCase().split(/\\W+/)\n+    cache.set(s, t)\n+  }\n+  return t\n }",
                    ToolState.DONE, file = tokenize),
                step(7, "Edit", "Edit search.test.ts",
                    " import { search, buildIndex } from \"./index\"\n+\n+test(\"builds the index once\", () => {\n+  search(\"relay\")\n+  search(\"pairing\")\n+  expect(buildIndex).toHaveBeenCalledTimes(1)\n+})",
                    ToolState.DONE, file = tests),
                step(8, "Bash", "$ npm run bench:search", "npm run bench:search", ToolState.DONE, "search  p50 38 ms  p95 61 ms"),
                msg(9, Role.ASSISTANT, t("p50 went from **1840 ms to 38 ms**. Now the search tests.", "p50 упал с **1840 мс до 38 мс**. Теперь тесты поиска.")),
                step(10, "Bash", "$ npm test -- search", "npm test -- search", ToolState.DONE,
                    "✓ builds the index once (4 ms)\n✓ finds words with accents (2 ms)\n✓ ranks titles first (3 ms)\n✓ caches tokens per text (1 ms)\n\nTests: 14 passed, 14 total"),
                msg(11, Role.ASSISTANT, t("Done: search answers in **38 ms** instead of 1.8 s, and all 14 search tests pass. The index is built once at startup; tokens are cached per text.",
                    "Готово: поиск отвечает за **38 мс** вместо 1,8 с, все 14 тестов проходят.")),
            ),
        )
        // What the computer says of their model, context, mode, plan and background tasks.
        val resets = now + 2 * 3_600_000
        val limits = listOf(Limit("5h", 34.0, resets), Limit("7d", 61.0, resets + 3 * 86_400_000))
        val seeds = mutableMapOf(
            "demo:1" to first.copy(meta = Meta("Opus 5.5", 42.0, limits, emptyList(), emptyList(), "plan")),
            "demo:2" to second.copy(meta = Meta(
                "gpt-6-astra", 18.0, listOf(Limit("7d", 10.0, resets)),
                listOf(
                    PlanStep(t("Audit the settings screens", "Разобрать экраны настроек"), StepState.DONE),
                    PlanStep(t("Move colors and type to tokens", "Цвета и шрифты — в токены"), StepState.ACTIVE),
                    PlanStep(t("Replace the old switches", "Заменить старые переключатели"), StepState.PENDING),
                    PlanStep(t("Check dark mode", "Проверить тёмную тему"), StepState.PENDING),
                ),
                listOf(
                    BgTask(t("Run the UI test suite", "Прогнать UI-тесты"), "command", now - 260_000, "t1", "/private/tmp/claude-demo/tasks/b1.output", "scripts/test-ios \"iPhone 18 Pro\""),
                    BgTask(t("Wait for the build to finish", "Дождаться конца сборки"), "monitor", now - 90_000, "t2", "/private/tmp/claude-demo/tasks/m1.output", "until [ -f build/done ]; do sleep 5; done"),
                ),
                "default",
            )),
            "demo:3" to third,
            UNREAD to pi.copy(meta = Meta("Sonnet 5", 27.0, emptyList(), emptyList(), emptyList(), null)),
            "demo:5" to Seed(meta = Meta("gpt-6-astra", 9.0, emptyList(), emptyList(), emptyList(), null)),
            "demo:1#toolu_demo" to sub,
        )
        // Debug launches (MAU_DEMO_*) for the UI tests: a long chat, a picture, a recap.
        if ("LONG" in flags) seeds["demo:4"] = long(now)
        if ("PICTURE" in flags || "RECAP" in flags) {
            val items = third.items.toMutableList()
            fun next() = items.size.toULong()
            if ("RECAP" in flags) items += ChatItem(next(), Role.RECAP, t("Where things stand: the release notes are written, the page is not online yet.",
                "Что сейчас: заметки написаны, страница ещё не выложена."), null, now, null, false)
            if ("PICTURE" in flags) items += msg(next().toInt(), Role.ASSISTANT, t("Here is how the page looks: $PICTURE", "Так выглядит страница: $PICTURE"))
            seeds["demo:3"] = third.copy(items = items)
        }
        if ("FORM" in flags) seeds["demo:1"] = seeds.getValue("demo:1").copy(form = form(ru))
        if ("AGY" in flags) {
            list = list.map { if (it.id == "demo:1") it.copy(agent = "agy") else it }
            val s = seeds.getValue("demo:1")
            seeds["demo:1"] = s.copy(choices = emptyList(), question = null, form = s.form?.copy(requestId = "test-request"))
        }
        if ("PEER" in flags) {
            val s = seeds.getValue("demo:1")
            val next = s.items.size.toULong()
            val peer = ChatItem(next, Role.USER, t("DONE [03-dynamic-packages]: Report ready.", "DONE [03-dynamic-packages]: Отчёт готов."), null, now, null, false, "t77")
            seeds["demo:1"] = s.copy(items = s.items + peer, choices = emptyList(), question = null, status = Status.IDLE)
        }
        return list to seeds
    }

    /** MAU_DEMO_FORM: the agent's question form (Claude's AskUserQuestion). */
    fun form(ru: Boolean) = QuestionForm(listOf(
        com.relsett.mau.core.FormQuestion(t(ru, "Which login flow should the test cover?", "Какой вход должен проверять тест?"), t(ru, "Flow", "Вход"), false, listOf(
            com.relsett.mau.core.FormOption(t(ru, "Password", "Пароль"), t(ru, "The classic email and password form", "Обычная форма с почтой и паролем")),
            com.relsett.mau.core.FormOption(t(ru, "Magic link", "Ссылка на почту"), t(ru, "A one-time link sent by email", "Одноразовая ссылка в письме")),
        )),
        com.relsett.mau.core.FormQuestion(t(ru, "Where should it run?", "Где его запускать?"), t(ru, "Targets", "Платформы"), true, listOf(
            com.relsett.mau.core.FormOption("iOS", ""),
            com.relsett.mau.core.FormOption("Android", ""),
            com.relsett.mau.core.FormOption("Web", ""),
        )),
    ))

    /** The picture of MAU_DEMO_PICTURE. */
    const val PICTURE = "/Users/me/notes/release-page.png"

    /** Draws the demo's picture into the cache, as if fetched from the computer. */
    fun picture(path: String): File? {
        val f = RemoteImages.cachedFile(path) ?: RemoteImages.dir?.let { dir ->
            dir.mkdirs()
            val bitmap = android.graphics.Bitmap.createBitmap(600, 400, android.graphics.Bitmap.Config.ARGB_8888)
            android.graphics.Canvas(bitmap).apply {
                drawColor(0xFF1F57E8.toInt())
                drawCircle(300f, 200f, 120f, android.graphics.Paint().apply { color = 0xFFFFFFFF.toInt() })
            }
            val out = File(dir, "demo-${path.hashCode()}.png")
            out.outputStream().use { bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
            out
        }
        return f
    }

    /** MAU_DEMO_LATER: what comes into the long chat (demo:4) while you read it, one item at a time. */
    fun later(session: String, flags: Set<String>, from: ULong): List<ChatItem>? {
        if (session != "demo:4" || "LATER" !in flags) return null
        val now = System.currentTimeMillis()
        return (0 until 6).map { i ->
            ChatItem(from + i.toULong(), if (i % 2 == 0) Role.TOOL else Role.ASSISTANT, if (i % 2 == 0) "$ cargo test relay" else "Later message ${i / 2 + 1}",
                null, now, if (i % 2 == 0) Tool("Bash", ToolState.DONE, "test result: ok", null, emptyList()) else null, false)
        }
    }

    /** MAU_DEMO_LONG: a long chat with every kind of row, of uneven heights (scrolling checks). */
    fun long(now: Long): Seed {
        val items = mutableListOf<ChatItem>()
        fun add(role: Role, text: String, tool: Tool? = null, detail: String? = null) {
            items += ChatItem(items.size.toULong(), role, text, detail, now - (400 - items.size) * 60_000L, tool, false)
        }
        for (turn in 0 until 60) {
            add(Role.USER, if (turn % 3 == 0) "Turn $turn: why does the relay reconnect so slowly after the Mac sleeps? Look at the backoff and tell me what to change." else "Turn $turn: go on")
            for (s in 0 until turn % 4 + 1) {
                add(Role.TOOL, "$ rg -n backoff relay/src/client$s.rs", Tool("Bash", if (s == 2) ToolState.FAILED else ToolState.DONE,
                    "relay/src/client.rs:41: let delay = backoff.next();", null, emptyList()), "rg -n backoff relay/src/client$s.rs")
            }
            when (turn % 4) {
                0 -> add(Role.ASSISTANT, "## Turn $turn\nThe backoff doubles up to **60 s** and never resets after a good connection, so after a long sleep the first retry waits a full minute.\n\n```\nlet delay = min(self.delay * 2, Duration::from_secs(60)); // a long line that goes on past the edge of a phone screen\n```\n\n- reset the delay after a connection that lasted\n- cap it at 10 s while the app is in front")
                1 -> add(Role.ASSISTANT, "Short answer $turn.")
                2 -> add(Role.ASSISTANT, "| Case | Before | After |\n|---|---|---|\n| Wake | 60 s | 1 s |\n| Flaky Wi-Fi | 30 s | 4 s |\n\nPath: /Users/me/src/mau/relay/src/reconnect/backoff_strategy_with_a_very_long_name_$turn.rs")
                else -> add(Role.ASSISTANT, "A longer paragraph that wraps over several lines on a phone, so its height is hard to guess before it is drawn. ".repeat(turn % 7 + 1))
            }
        }
        return Seed(items = items)
    }
}
