package com.relsett.mau

import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.relsett.mau.core.ChatCache
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.Choice
import com.relsett.mau.core.Meta
import com.relsett.mau.core.QuestionForm
import com.relsett.mau.core.Role
import com.relsett.mau.core.SessionListener
import com.relsett.mau.core.Status
import com.relsett.mau.core.ToolState
import com.relsett.mau.core.WatcherInterface
import com.relsett.mau.core.decodeChat
import com.relsett.mau.core.encodeChat
import java.util.Calendar

/**
 * Everything the phone knows about one session (ios/App/SessionStore.swift). Each session has its
 * own store, so a screen only ever shows its own session's content: cached first, then live. Used
 * on the main thread; what the screens read is Compose state.
 */
class SessionStore(val id: String, val storage: MacStorage?) {
    // Chat

    var items by mutableStateOf<List<ChatItem>>(emptyList())
        private set
    /** `items` as the chat draws them, made once per change. */
    var blocks by mutableStateOf<List<Block>>(emptyList())
        private set
    /** The files the agent changed since your last message. */
    var changes by mutableStateOf<List<TurnChanges.File>>(emptyList())
        private set
    /** The transcript `items` came from (kept with the on-disk cache). */
    var chatKey: String? = null
        private set
    /** Photos you sent with a message, by its chat index (the transcript only says "[Image #1]"). */
    var attachments: Map<ULong, List<String>> = emptyMap()
        private set
    /** Where the next watch starts, as the core worked it out (see `SessionListener.chat`). */
    var resume: ULong = 0u
    /** While you read back past what is kept in memory: items from here on stay. Null: only the newest `KEEP` stay. */
    var floor: ULong? = null
    /** Your messages in the transcript that took the place of one sent from here: they appear in its place. */
    val tookOver = mutableSetOf<ULong>()
    private var chatDirty = false
    private val list = ArrayList<ChatItem>()
    private val itemIndex = HashMap<ULong, Int>()

    // State

    var status by mutableStateOf<Status?>(null)
    var choices by mutableStateOf<List<Choice>>(emptyList())
    /** What the agent is doing right now ("Billowing… 7m 26s"), while it works. */
    var activity by mutableStateOf<String?>(null)
    /** The agent's question while it waits for an answer. */
    var question by mutableStateOf<String?>(null)
    /** Model, context, limits and the agent's plan. */
    var meta by mutableStateOf<Meta?>(null)
    /** The agent's question form while it waits for answers. */
    var form by mutableStateOf<QuestionForm?>(null)
    /** The form's answers are on their way. */
    var formSending by mutableStateOf(false)
    /** Stop was tapped; cleared when the agent stops working. */
    var stopping by mutableStateOf(false)
    var gone by mutableStateOf(false)
    /** The watch has delivered since it (re)started: what is shown is current. */
    var fresh by mutableStateOf(false)
    var pendingChoice by mutableStateOf<String?>(null)
    /** The commands sent with a message's run button ("<idx> <command>"), while the app runs. */
    var ran by mutableStateOf<Set<String>>(emptySet())

    // Watching

    var watcher: WatcherInterface? = null
    var generation = 0
    /** When the current watch started; the first chat is timed against it. */
    var watchStarted: Long? = null

    init {
        loadChat()
    }

    /** Where a watch starts. */
    val chatFrom: ULong get() = resume
    /** The computer has older messages than the ones here. */
    val hasEarlier: Boolean get() = (items.firstOrNull()?.idx ?: 0u) > 0u
    /** The index a new item would get (the demo makes its own). */
    val nextIndex: ULong get() = items.lastOrNull()?.let { it.idx + 1u } ?: 0u

    fun apply(events: List<SessionEvent>) {
        if (events.isNotEmpty() && !fresh) fresh = true
        var chatChanged = false
        for (event in events) {
            when (event) {
                is SessionEvent.Chat -> {
                    event.key?.let { chatKey = it }
                    resume = event.resume
                    chatDirty = true
                    watchStarted = null
                    merge(event.items, event.reset)
                    chatChanged = true
                }
                is SessionEvent.State -> {
                    if (event.status != Status.WORKING) stopping = false
                    if (event.form != form) formSending = false
                    form = event.form
                    status = event.status
                    choices = event.choices
                    activity = event.activity
                    question = event.question
                    pendingChoice = null
                }
                is SessionEvent.Meta -> meta = event.meta
                SessionEvent.Gone -> gone = true
            }
        }
        if (chatChanged) {
            trim()
            rebuild()
        }
    }

    /** New items into the chat: an index we hold is replaced (a tool call that finished), others are added in order. */
    private fun merge(new: List<ChatItem>, reset: Boolean) {
        // A new transcript (/clear, /resume): start over.
        if (reset) {
            list.clear()
            itemIndex.clear()
            attachments = emptyMap()
            tookOver.clear()
        }
        var needsSort = false
        for (item in new) {
            val i = itemIndex[item.idx]
            if (i != null) {
                list[i] = item
            } else {
                list.lastOrNull()?.let { if (it.idx > item.idx) needsSort = true }
                itemIndex[item.idx] = list.size
                list += item
            }
        }
        if (needsSort) {
            list.sortBy { it.idx }
            reindex()
        }
    }

    private fun reindex() {
        itemIndex.clear()
        list.forEachIndexed { i, item -> itemIndex[item.idx] = i }
    }

    /** Keeps the newest `KEEP` items in memory (a little over, so not every item trims). */
    private fun trim() {
        if (floor != null || list.size <= KEEP + KEEP / 4) return
        list.subList(0, list.size - KEEP).clear()
        reindex()
        val first = list[0].idx
        attachments = attachments.filterKeys { it >= first }
    }

    private fun rebuild() {
        items = list.toList()
        blocks = Block.make(items, attachments)
        changes = TurnChanges.of(items)
    }

    /** Done reading back: memory goes back to the newest items. */
    fun releaseEarlier() {
        if (floor == null) return
        floor = null
        trim()
        rebuild()
    }

    /** Puts a full item (fetched on demand) in place of its clipped copy. */
    fun replace(item: ChatItem) {
        val i = itemIndex[item.idx] ?: return
        list[i] = item
        chatDirty = true
        rebuild()
    }

    // On-disk chat cache

    fun saveChat() {
        val storage = storage ?: return
        if (!chatDirty || list.isEmpty()) return
        chatDirty = false
        val kept = list.takeLast(CACHED)
        val first = kept.firstOrNull()?.idx ?: 0u
        val cache = ChatCache(chatKey, kept, resume, attachments.filterKeys { it >= first }.map { com.relsett.mau.core.Attachment(it.key, it.value) })
        runCatching { storage.writeChat(encodeChat(cache), id) }
    }

    private fun loadChat() {
        val data = storage?.readChat(id) ?: return
        val cache = runCatching { decodeChat(data) }.getOrNull() ?: return
        chatKey = cache.key
        resume = cache.resume
        merge(cache.items, reset = true)
        attachments = cache.attachments.associate { it.idx to it.images }
        rebuild()
    }

    /** Demo and tests: a chat as it stands. */
    fun seed(items: List<ChatItem>, status: Status, choices: List<Choice>, activity: String?, question: String?) {
        merge(items, reset = true)
        rebuild()
        this.status = status
        this.choices = choices
        this.activity = activity
        this.question = question
    }

    companion object {
        const val KEEP = 600
        /** On disk: a session opens instantly with these, then only what is new arrives. */
        const val CACHED = 300
    }
}

sealed interface SessionEvent {
    /** Items, whether they start a new transcript, its key, and where the next watch starts. */
    data class Chat(val items: List<ChatItem>, val reset: Boolean, val key: String?, val resume: ULong) : SessionEvent
    data class State(val status: Status, val choices: List<Choice>, val activity: String?, val question: String?, val form: QuestionForm?) : SessionEvent
    data class Meta(val meta: com.relsett.mau.core.Meta) : SessionEvent
    data object Gone : SessionEvent
}

/** What the chat draws: messages, and runs of tool calls folded into one card. */
data class Block(
    val kind: Kind,
    /** When a day starts above it: that day (a time in it), for "Today", "Yesterday", "12 Nov". Each message shows its own time. */
    val day: Long? = null,
) {
    sealed interface Kind {
        data class User(val item: ChatItem, val text: UserText) : Kind
        /** An answer and the pictures on the computer it names. */
        data class Assistant(val item: ChatItem, val pictures: List<String>) : Kind
        data class Note(val item: ChatItem) : Kind
        data class Steps(val steps: List<ChatItem>) : Kind
        /** A subagent: its own row, which opens its chat. */
        data class Agent(val item: ChatItem) : Kind
        data class Recap(val item: ChatItem) : Kind
    }

    val id: ULong
        get() = when (kind) {
            is Kind.User -> kind.item.idx
            is Kind.Assistant -> kind.item.idx
            is Kind.Note -> kind.item.idx
            is Kind.Agent -> kind.item.idx
            is Kind.Recap -> kind.item.idx
            is Kind.Steps -> kind.steps[0].idx
        }

    /** When it was written (the last step for a run of steps). */
    val time: Long?
        get() = when (kind) {
            is Kind.User -> kind.item.atMs
            is Kind.Assistant -> kind.item.atMs
            is Kind.Note -> kind.item.atMs
            is Kind.Agent -> kind.item.atMs
            is Kind.Recap -> kind.item.atMs
            is Kind.Steps -> kind.steps.lastOrNull()?.atMs
        }

    companion object {
        fun make(items: List<ChatItem>, attachments: Map<ULong, List<String>>, now: Long = System.currentTimeMillis()): List<Block> {
            val out = mutableListOf<Block>()
            val run = mutableListOf<ChatItem>()
            fun add(kind: Kind) {
                val b = Block(kind)
                out += b.copy(day = day(b.time, out.lastOrNull()?.time, now))
            }
            fun flush() {
                if (run.isNotEmpty()) add(Kind.Steps(run.toList()))
                run.clear()
            }
            for (item in items) {
                when (item.role) {
                    Role.TOOL -> if (item.tool?.agent != null) { flush(); add(Kind.Agent(item)) } else run += item
                    Role.USER -> { flush(); add(Kind.User(item, UserText.of(item.text, attachments[item.idx]))) }
                    Role.ASSISTANT -> { flush(); add(Kind.Assistant(item, RemoteImages.paths(item.text))) }
                    Role.NOTE -> { flush(); add(Kind.Note(item)) }
                    Role.RECAP -> { flush(); add(Kind.Recap(item)) }
                }
            }
            flush()
            return out
        }

        /** The day of `ms` when it is not the one before's (the first one: unless it is today). */
        private fun day(ms: Long?, before: Long?, now: Long): Long? {
            if (ms == null || ms <= 0) return null
            if (before == null || before <= 0) return if (sameDay(ms, now)) null else ms
            return if (sameDay(before, ms)) null else ms
        }

        fun sameDay(a: Long, b: Long): Boolean {
            val ca = Calendar.getInstance().apply { timeInMillis = a }
            val cb = Calendar.getInstance().apply { timeInMillis = b }
            return ca.get(Calendar.YEAR) == cb.get(Calendar.YEAR) && ca.get(Calendar.DAY_OF_YEAR) == cb.get(Calendar.DAY_OF_YEAR)
        }
    }
}

/** Your message as the bubble shows it. */
data class UserText(val text: String, val photos: List<String>, val missing: Int) {
    companion object {
        // TODO(android-composer): photo paths and "[Image #1]" marks stand for the photos (Uploads.strip).
        fun of(raw: String, attached: List<String>?): UserText = UserText(raw, attached ?: emptyList(), 0)
    }
}

/** The files the agent changed since your last message. */
object TurnChanges {
    data class File(val path: String, val edits: List<ChatItem>) {
        val name: String get() = path.substringAfterLast('/')
    }

    fun of(items: List<ChatItem>): List<File> {
        val start = items.indexOfLast { it.role == Role.USER } + 1
        val order = mutableListOf<String>()
        val edits = HashMap<String, MutableList<ChatItem>>()
        for (item in items.subList(start, items.size)) {
            val t = item.tool ?: continue
            if (t.state != ToolState.DONE) continue
            for (f in t.files) {
                if (f !in edits) order += f
                edits.getOrPut(f) { mutableListOf() } += item
            }
        }
        return order.map { File(it, edits[it] ?: emptyList()) }
    }
}

/**
 * Receives a watcher's callbacks on the core's threads and hands them to the store on the main
 * thread, in order and batched (one hop per burst of events).
 */
class SessionBridge(store: SessionStore) : SessionListener {
    private val queue = ArrayList<SessionEvent>()
    private var scheduled = false
    private val store = java.lang.ref.WeakReference(store)
    private val generation = store.generation
    private val main = Handler(Looper.getMainLooper())

    override fun chat(items: List<ChatItem>, reset: Boolean, key: String?, resume: ULong) = push(SessionEvent.Chat(items, reset, key, resume))
    override fun state(status: Status, choices: List<Choice>, activity: String?, question: String?, form: QuestionForm?) =
        push(SessionEvent.State(status, choices, activity, question, form))
    override fun meta(meta: Meta) = push(SessionEvent.Meta(meta))
    override fun gone() = push(SessionEvent.Gone)

    private fun push(event: SessionEvent) {
        val schedule = synchronized(queue) {
            queue += event
            if (scheduled) false else { scheduled = true; true }
        }
        if (schedule) main.post(::drain)
    }

    private fun drain() {
        val events = synchronized(queue) {
            scheduled = false
            queue.toList().also { queue.clear() }
        }
        // A stopped watcher's late callbacks must not touch the next watch.
        val s = store.get() ?: return
        if (s.generation != generation) return
        s.apply(events)
    }
}

/**
 * Every session's store (the stores part of ios/App/SessionList.swift): made from its cache when
 * first asked for, a few kept in memory besides the ones on screen.
 */
class SessionStores {
    /** Where the primary's data lives; null in the demo (nothing is kept). */
    var storage: MacStorage? = null
        private set
    /** The other computers' storages: what is kept of their sessions lives with them. */
    var extraStorages: () -> List<MacStorage> = { emptyList() }
    private val stores = HashMap<String, SessionStore>()
    /** Store ids, least recently used first. */
    private val recency = ArrayList<String>()

    /** Where a session's data lives: the primary's, or its own computer's. */
    private fun storage(id: String): MacStorage? {
        val host = HostID.host(id) ?: return storage
        return extraStorages().firstOrNull { it.mac == host }
    }

    /**
     * Switches the primary to another computer's data (null: none): its stores start over (their
     * chats saved first); the other computers' stay, watched as they were.
     */
    fun use(storage: MacStorage?) {
        for (id in stores.keys.filter { HostID.host(it) == null }) {
            val s = stores.remove(id) ?: continue
            s.saveChat()
            s.watcher?.stop()
            s.watcher = null
            s.generation += 1
            recency.remove(id)
        }
        this.storage = storage
    }

    /** The session's store, made (from its cache) if it is not in memory. */
    fun store(id: String): SessionStore {
        stores[id]?.let { s ->
            if (recency.lastOrNull() != id) {
                recency.remove(id)
                recency += id
            }
            return s
        }
        val s = SessionStore(id, storage(id))
        stores[id] = s
        recency += id
        return s
    }

    /** The store in memory, if there is one. */
    fun peek(id: String): SessionStore? = stores[id]

    /**
     * The store that holds `s`'s session now: `s` may have been let go meanwhile and the
     * session's store made anew from disk. One of a computer no longer in use stays `s`.
     */
    fun current(s: SessionStore): SessionStore {
        if (stores[s.id] === s) return s
        val storage = storage(s.id) ?: return s
        if (storage.wiped || storage.mac != s.storage?.mac) return s
        return store(s.id)
    }

    /** Stores in memory (watched or not). */
    val loaded: List<SessionStore> get() = stores.values.toList()

    /** Lets go of stores not on screen beyond the newest `spare`, saving their chats first. */
    fun evict(keeping: Set<String>, spare: Int = KEEP_STORES) {
        // Without a disk (the demo) a store let go would be gone.
        if (storage == null && extraStorages().isEmpty()) return
        val idle = recency.filter { it !in keeping && stores[it]?.watcher == null }.toMutableList()
        while (idle.size > spare) {
            val id = idle.removeAt(0)
            stores[id]?.saveChat()
            stores.remove(id)
            recency.remove(id)
        }
    }

    fun saveAll() {
        for (s in stores.values) s.saveChat()
    }

    /** Sessions gone a while (their data pruned, `MacStorage.prune`): their stores go too, unless on screen. */
    fun gone(ids: Set<String>) {
        for (id in ids) if (stores[id]?.watcher == null) {
            stores.remove(id)
            recency.remove(id)
        }
    }

    companion object {
        /** Stores kept in memory besides the ones on screen. */
        const val KEEP_STORES = 8
    }
}
