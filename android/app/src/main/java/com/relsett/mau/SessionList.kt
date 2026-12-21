package com.relsett.mau

import com.relsett.mau.core.AgentUsage
import com.relsett.mau.core.SessionInfo
import com.relsett.mau.core.Status
import com.relsett.mau.core.decodeSessions
import com.relsett.mau.core.encodeSessions
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * The computers' sessions (ios/App/SessionList.swift): the list as the screens show it, newest
 * first, what you have read, and one store per session (`stores`).
 */
class SessionList(
    /** How the list is kept for the next launch (the core's encoding; JVM tests have no core). */
    private val encode: (List<SessionInfo>) -> ByteArray = ::encodeSessions,
) {
    private val _sessions = MutableStateFlow<List<SessionInfo>>(emptyList())
    val sessions: StateFlow<List<SessionInfo>> = _sessions
    /** A list is there (from the computer, or the cache from last time). */
    private val _loaded = MutableStateFlow(false)
    val loaded: StateFlow<Boolean> = _loaded
    /** The list came from the computer since the last return to the app (not just the cache). */
    var fresh = false
    /** Subscription limits per agent account. */
    val usage = MutableStateFlow<List<AgentUsage>>(emptyList())

    /** Where the primary's data lives; null in the demo (nothing is kept). */
    var storage: MacStorage? = null
        private set

    /**
     * The other computers' storages (`ExtraHost`): what is kept of their sessions lives with
     * them, so forgetting the primary leaves it alone, and forgetting one of them takes it along.
     */
    var extraStorages: () -> List<MacStorage> = { emptyList() }

    /** One store per session (SessionStore.kt): they start over with the computer's data. */
    val stores = SessionStores().also {
        it.extraStorages = { extraStorages() }
        it.instanceOf = { id -> info(id)?.instance }
    }

    /** Switches to another computer's data (null: none): the list and what you have read start over. */
    fun use(storage: MacStorage?) {
        _sessions.value = emptyList()
        usage.value = emptyList()
        _loaded.value = false
        fresh = false
        busyAt.clear()
        pending = null
        this.storage = storage
        _lastSeen.value = loadSeen()
        stores.use(storage)
        storage?.sessions?.let { data -> runCatching { decodeSessions(data) }.getOrNull()?.let { set(it) } }
    }

    fun info(id: String): SessionInfo? = _sessions.value.firstOrNull { it.id == id }

    /**
     * The merged list of every computer. The primary's part is kept for the next launch (the
     * others keep their own, `ExtraHost.didList`).
     */
    fun didList(list: List<SessionInfo>, now: Long = System.currentTimeMillis()) {
        fresh = true
        prune(list, now)
        val primary = list.filter { HostID.host(it.id) == null }
        storage?.sessions = if (primary.isEmpty()) null else encode(primary)
        // While you scroll the list, nothing in it moves: the news waits for you to stop.
        if (frozen) {
            pending = list
            return
        }
        set(list, now = now)
    }

    fun remove(id: String) {
        _sessions.value = _sessions.value.filterNot { it.id == id }
    }

    /** The session on screen: it stays read while news comes. */
    var visible: String? = null

    /** Newest message first. Bookkeeping (compaction, redraws) does not move a session. */
    fun set(list: List<SessionInfo>, visible: String? = this.visible, now: Long = System.currentTimeMillis()) {
        // A chat left open while the phone is locked is not being read.
        val visible = visible.takeIf { inFront }
        for (s in list) if (s.status == Status.WORKING || s.status == Status.BLOCKED) busyAt[s.id] = now
        _sessions.value = list.sortedByDescending { it.sortMs }
        _loaded.value = true
        // A session listed under an id is the one its unsent messages belong to (`SessionStore.belongs`).
        for (info in list) info.instance?.let { stores.peek(info.id)?.belongs(it) }
        // Sessions seen for the first time start read, unless their computer keeps what was
        // seen; the open one stays read.
        val seen = _lastSeen.value.toMutableMap()
        var changed = false
        for (s in list) {
            if ((seen[s.id] != null || keepsSeen(s.id)) && s.id != visible) continue
            val at = maxOf(seen[s.id] ?: 0, s.lastReplyMs)
            if (seen[s.id] != at) {
                seen[s.id] = at
                changed = true
            }
        }
        if (changed) {
            _lastSeen.value = seen
            saveSeen()
        }
        for (s in list) {
            if (s.id == visible) look(s)
            if (s.id in looked) tell(s)
        }
    }

    // Held still while scrolled

    private var frozen = false
    private var pending: List<SessionInfo>? = null

    /** The list is being scrolled: news waits until it stops. */
    fun freeze(on: Boolean) {
        frozen = on
        if (!on) pending?.let { list ->
            pending = null
            set(list)
        }
    }

    // Working, then quiet

    /** When each session was last seen working or asking. */
    private val busyAt = mutableMapOf<String, Long>()

    /**
     * The status that decides a session's section: one that just stopped working stays with the
     * working ones for a few seconds, so a pause between two steps does not bounce it down and back.
     */
    fun steadyStatus(s: SessionInfo, now: Long = System.currentTimeMillis()): Status {
        if (s.status == Status.WORKING || s.status == Status.BLOCKED) return s.status
        val t = busyAt[s.id]
        if (t != null && now - t < SETTLE_MS) return Status.WORKING
        return s.status
    }

    /** When the next session that just went quiet settles (null: none is settling). */
    fun settlesAt(now: Long = System.currentTimeMillis()): Long? = _sessions.value
        .filter { it.status != Status.WORKING && it.status != Status.BLOCKED }
        .mapNotNull { busyAt[it.id]?.plus(SETTLE_MS) }
        .filter { it > now }
        .minOrNull()

    // Unread

    private val _lastSeen = MutableStateFlow<Map<String, Long>>(emptyMap())
    /** When you last saw each session's newest agent message (unix ms). */
    val lastSeen: StateFlow<Map<String, Long>> = _lastSeen

    /**
     * The agent's latest message is newer than anything you wrote since, and you have not seen it
     * here or at the computer.
     */
    fun isUnread(s: SessionInfo, seen: Map<String, Long> = _lastSeen.value): Boolean {
        val mine = seen[s.id] ?: if (keepsSeen(s.id)) 0 else Long.MAX_VALUE
        return s.lastReplyMs > 0 && s.lastReplyMs >= s.lastMessageMs && s.lastReplyMs > maxOf(mine, s.seenMs)
    }

    /**
     * Whether the session's computer keeps what the phones have seen: then its `seenMs` is what
     * is read, and `lastSeen` only covers the moment before the computer has heard.
     */
    var keepsSeen: (String) -> Boolean = { false }
    /** Tells the session's computer its replies up to a time were seen here, with its `instance` (`untold` if it did not hear). */
    var tellSeen: (String, Long, String?) -> Unit = { _, _, _ -> }
    /** Seen here, until the computer's list says it has heard. */
    private val looked = mutableMapOf<String, Long>()
    /** What was told (or is being told), so the same is not told again with every list. */
    private val told = mutableMapOf<String, Long>()
    /** The app is in front: the open session counts as seen only then. */
    var inFront = true

    /** Its replies so far were seen here: its computer is to hear it, if it keeps that. */
    private fun look(s: SessionInfo) {
        if (!keepsSeen(s.id) || s.lastReplyMs <= s.seenMs) return
        looked[s.id] = maxOf(looked[s.id] ?: 0, s.lastReplyMs)
    }

    /** Tells the computer what was seen here until its list says it heard: once each, again after a failure with the next list. */
    private fun tell(s: SessionInfo) {
        val at = looked[s.id] ?: return
        if (s.seenMs >= at || !keepsSeen(s.id)) {
            looked.remove(s.id)
            return
        }
        if (told[s.id] == at) return
        told[s.id] = at
        tellSeen(s.id, at, s.instance)
    }

    /** The computer did not hear it: told again with the next list. */
    fun untold(id: String, at: Long) {
        if (told[id] == at) told.remove(id)
    }

    /** You have seen the session's newest reply (it opened, or closed again). */
    fun markSeen(id: String) {
        val s = info(id) ?: return
        look(s)
        tell(s)
        val at = maxOf(_lastSeen.value[id] ?: 0, s.lastReplyMs)
        if (_lastSeen.value[id] == at) return
        _lastSeen.value = _lastSeen.value + (id to at)
        saveSeen()
    }

    /** A computer was added: what you had seen of its sessions counts again. */
    fun adoptSeen(seen: Map<String, Long>) {
        val all = _lastSeen.value.toMutableMap()
        for ((id, at) in seen) all[id] = maxOf(all[id] ?: 0, at)
        _lastSeen.value = all
    }

    /** Every storage with what it keeps of the sessions you have seen. */
    private val allStorages: List<MacStorage> get() = listOfNotNull(storage) + extraStorages()

    /** Writes `lastSeen` back, each computer's part to its own storage. */
    private fun saveSeen() {
        val primary = storage
        for (st in allStorages) {
            val mine = if (st === primary) null else st.mac
            st.seen = _lastSeen.value.filterKeys { HostID.host(it) == mine }
        }
    }

    private fun loadSeen(): Map<String, Long> {
        val all = mutableMapOf<String, Long>()
        for (st in allStorages) for ((id, at) in st.seen) all.putIfAbsent(id, at)
        return all
    }

    private var prunedAt: Long? = null

    /**
     * Keeps track of sessions the computers stopped listing, and deletes what is kept for those
     * gone for a while (that pass at most once a minute). An empty list says nothing: a computer
     * still starting up, not every session ended.
     */
    private fun prune(list: List<SessionInfo>, now: Long) {
        val primary = storage
        // Each computer by its own part of the list: one with none says nothing (it may be
        // starting up) while the others still list theirs.
        val parts = allStorages.mapNotNull { st ->
            val mine = if (st === primary) null else st.mac
            val alive = list.filter { HostID.host(it.id) == mine }.mapTo(HashSet()) { it.id }
            if (alive.isEmpty()) null else st to alive
        }
        if (parts.isEmpty()) return
        for ((st, alive) in parts) st.present(alive)
        if (prunedAt?.let { now - it <= 60_000 } == true) return
        prunedAt = now
        val gone = parts.flatMap { (st, alive) -> st.prune(alive, now) }
        if (gone.isNotEmpty()) _lastSeen.value = _lastSeen.value - gone.toSet()
        stores.gone(gone.toSet())
    }

    /**
     * Sessions of one of a holder's own groups (a Herdr space, a tmux session) or, from an older
     * host, of one folder, under its name. `byFolder`: a folder's group, whose cards need not
     * name the folder.
     */
    data class Group(val key: String, val name: String, val space: String?, val order: UInt, val byFolder: Boolean, val sessions: List<SessionInfo>)

    companion object {
        /** How long a session that stopped working still counts as working. */
        const val SETTLE_MS = 5_000L

        /**
         * A holder's sessions by its own groups (`holderGroup`: Herdr's spaces, tmux's sessions)
         * in its own order, the primary's first; from an older host, by Herdr space, else by
         * folder, in the order of their latest news.
         */
        fun groups(list: List<SessionInfo>): List<Group> {
            val out = LinkedHashMap<String, Group>()
            // The list comes newest first, so first seen is the order where the holder has none.
            for (s in list) {
                // Groups are each computer's own: "w1" or ~ on two of them are two groups.
                val host = HostID.host(s.id)?.let { "$it/" } ?: ""
                val cwd = if (s.cwd.length > 1 && s.cwd.endsWith("/")) s.cwd.dropLast(1) else s.cwd
                // A Herdr space by its id: two spaces may share a name, and a workspace's screen keeps it.
                val spacePrefix = if (s.backend == "herdr") "space:" else "${s.backend}:space:"
                val own = s.space?.let { spacePrefix + it } ?: s.holderGroup?.let { "${s.backend}:$it" }
                val key = host + (own ?: "folder:$cwd")
                val g = out[key]
                out[key] = g?.copy(sessions = g.sessions + s)
                    ?: Group(
                        key, s.holderGroup ?: s.group.ifEmpty { Format.folder(s.cwd) }, s.space,
                        if (own == null) 0u else s.spaceOrder, byFolder = own == null, listOf(s),
                    )
            }
            val all = out.values.toList()
            // The primary's groups in the holder's order, then each other computer's; then the
            // folders. A holder's group without a place in its sidebar (a Herdr that gives no
            // number) stays with its holder's, not among the folders.
            val onPrimary = { g: Group -> if (HostID.host(g.sessions[0].id) == null) 0 else 1 }
            val ordered = all.filterNot { it.byFolder }.sortedWith(compareBy(onPrimary, Group::order))
            return ordered + all.filter { it.byFolder }
        }

        /** Every word of `query` is in the title, the folder path or the agent's name (case and accents aside). */
        fun matches(s: SessionInfo, query: String): Boolean {
            val words = query.split(Regex("\\s+")).filter { it.isNotEmpty() }
            if (words.isEmpty()) return true
            val hay = fold(listOf(Format.title(s.title), s.cwd, Format.agent(s.agent)).joinToString(" "))
            return words.all { hay.contains(fold(it)) }
        }

        /** Lower case, without accents: "Écran" finds "ecran". */
        private fun fold(s: String): String =
            java.text.Normalizer.normalize(s.lowercase(), java.text.Normalizer.Form.NFD).replace(Regex("\\p{Mn}+"), "")

        /**
         * A message in the last 24 hours (the time on its card), or a question or a turn still
         * open. Not the pane's output: a status line redrawn keeps that fresh in a quiet session.
         */
        fun isRecent(s: SessionInfo, status: Status, now: Long): Boolean =
            status == Status.BLOCKED || status == Status.WORKING || now - s.sortMs < 86_400_000L

        /** Recent or a holder's tab, top to bottom. */
        data class Sections(
            /** A question for you. */
            val waiting: List<SessionInfo>,
            /** Quiet, with a reply you have not read. */
            val unread: List<SessionInfo>,
            val working: List<SessionInfo>,
            /** The rest: in Recent and in a search; a holder's tab has its workspaces instead. */
            val others: List<SessionInfo>,
        )

        /**
         * Keep the list's newest-first order within each section. Read the status once
         * per row so a turn settling during the pass cannot put its session in two sections.
         * A search includes every age.
         */
        fun sections(
            shown: List<SessionInfo>, searching: Boolean, status: (SessionInfo) -> Status,
            unread: (SessionInfo) -> Boolean, now: Long, recent: Boolean = false,
        ): Sections {
            val waiting = mutableListOf<SessionInfo>()
            val replies = mutableListOf<SessionInfo>()
            val working = mutableListOf<SessionInfo>()
            val read = mutableListOf<SessionInfo>()
            for (s in shown) {
                val state = status(s)
                if (recent && !searching && !isRecent(s, state, now)) continue
                when {
                    state == Status.BLOCKED -> waiting.add(s)
                    state == Status.WORKING -> working.add(s)
                    unread(s) -> replies.add(s)
                    else -> read.add(s)
                }
            }
            return Sections(waiting, replies, working, read)
        }
    }
}
