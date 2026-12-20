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
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull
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
    /** A notification tap waits for the current watch, even if the chat was already open. */
    var checkQuestion by mutableStateOf(false)
    var questionClosed by mutableStateOf(false)
    var question by mutableStateOf<String?>(null)
    /** Model, context, limits and the agent's plan. */
    var meta by mutableStateOf<Meta?>(null)
    /** The agent's question form while it waits for answers. */
    var form by mutableStateOf<QuestionForm?>(null)
    private var pendingForm by mutableStateOf<CompletableDeferred<Unit>?>(null)
    val formSending: Boolean get() = pendingForm != null
    /** Stop was tapped; cleared when the agent stops working. */
    var stopping by mutableStateOf(false)
    var gone by mutableStateOf(false)
    /** The watch has delivered since it (re)started: what is shown is current. */
    var fresh by mutableStateOf(false)
    var pendingChoice by mutableStateOf<String?>(null)
    /** The commands sent with a message's run button ("<idx> <command>"), while the app runs. */
    var ran by mutableStateOf<Set<String>>(emptySet())
    /** Your messages not yet in the transcript: on their way, sent, or failed with a Retry. Kept on disk. */
    var outbox by mutableStateOf<List<Outgoing>>(emptyList())
        private set
    /** Text handed back to the composer (Edit on an unsent message). */
    var injected by mutableStateOf<String?>(null)
    /** Its attachments, handed back with it. */
    var injectedImages by mutableStateOf<List<String>>(emptyList())
    /** The agent waits for your words (you answered "No, and tell it…"): focus the field. */
    var wantsText by mutableStateOf(false)

    // Watching

    var watcher: WatcherInterface? = null
    var generation = 0
    /** When the current watch started; the first chat is timed against it. */
    var watchStarted: Long? = null

    init {
        loadChat()
        storage?.outbox(id)?.let(Outgoing::decode)?.let { saved ->
            // Whatever was in flight when the app died did not get a confirmation. One still on
            // its way in this run (this store was let go and made again meanwhile) is not failed:
            // its delivery reports to this store when it ends.
            outbox = saved.map { o -> if (o.deliveredAt == null && o.id !in inFlight) o.copy(failed = true) else o }
        }
    }

    /** Changes the outbox, and keeps it on disk. */
    fun updateOutbox(box: List<Outgoing>) {
        if (box == outbox) return
        outbox = box
        storage?.setOutbox(if (box.isEmpty()) null else Outgoing.encode(box), id)
    }

    /** What you were typing here. */
    var draft: String
        get() = storage?.draft(id) ?: ""
        set(value) {
            storage?.setDraft(value, id, instance)
        }

    /** The session behind this id as the computer lists it (`SessionInfo.instance`): what is sent here is marked with it. */
    var instance: String? = null
        private set
    /** The session that had this id before the phone started a new one under it: a list that still shows it is older than the start. */
    private var replaced: String? = null

    /**
     * The computer lists `instance` under this id. What was written to an earlier session with the
     * same id goes (Herdr hands a closed pane's id out again); what was written before anyone
     * knew (null) is this session's from now on.
     */
    fun belongs(instance: String) {
        if (instance == replaced) return
        replaced = null
        this.instance = instance
        // A draft is its session's too: one left by an earlier session under this id goes, one from before anyone knew is this one's.
        storage?.let { st ->
            val text = st.draft(id) ?: ""
            when (st.draftInstance(id)) {
                instance -> {}
                null -> if (text.isNotEmpty()) st.setDraft(text, id, instance)
                else -> st.setDraft("", id)
            }
        }
        updateOutbox(outbox.mapNotNull { o ->
            when {
                o.id in inFlight || o.instance == instance -> o
                o.instance == null -> o.copy(instance = instance)
                else -> null
            }
        })
    }

    /** The phone started a new session under this id: what was kept under it is an earlier session's. */
    fun startedAnew() {
        replaced = instance
        instance = null
        storage?.setDraft("", id)
        updateOutbox(outbox.filter { it.id in inFlight })
    }

    /** A message of this session is on its way: the store is not let go meanwhile. */
    val sending: Boolean get() = outbox.any { it.id in inFlight }

    /** Where a watch starts. */
    val chatFrom: ULong get() = resume
    /** The computer has older messages than the ones here. */
    val hasEarlier: Boolean get() = (items.firstOrNull()?.idx ?: 0u) > 0u
    /** The index a new item would get (the demo makes its own). */
    val nextIndex: ULong get() = items.lastOrNull()?.let { it.idx + 1u } ?: 0u

    /** The computer can acknowledge keystrokes while the agent still shows the question.
     * Wait for a different form or none, even if that news arrives before the acknowledgement. */
    suspend fun submitForm(expected: QuestionForm, waitMs: Long = 10_000, send: suspend () -> Unit): Boolean {
        if (form != expected || formSending) return true
        val changed = CompletableDeferred<Unit>()
        pendingForm = changed
        try {
            send()
            return withTimeoutOrNull(waitMs) { changed.await() } != null
        } finally {
            if (pendingForm === changed) pendingForm = null
        }
    }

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
                    if (checkQuestion || event.status == Status.BLOCKED) {
                        questionClosed = checkQuestion && (event.status == Status.IDLE || event.status == Status.WORKING)
                        checkQuestion = false
                    }
                    if (event.form != form) {
                        pendingForm?.complete(Unit)
                        pendingForm = null
                    }
                    form = event.form
                    status = event.status
                    choices = event.choices
                    activity = event.activity
                    question = event.question
                    pendingChoice = null
                }
                is SessionEvent.Meta -> meta = event.meta
                SessionEvent.Gone -> {
                    gone = true
                    checkQuestion = false
                    questionClosed = false
                    pendingForm?.cancel()
                    pendingForm = null
                    pendingChoice = null
                    choices = emptyList()
                    question = null
                    form = null
                }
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
        // Your message reached the transcript: its copy there replaces the local one.
        if (outbox.any { it.deliveredAt != null }) {
            var box = outbox.toMutableList()
            for (item in new) {
                if (item.role != Role.USER || item.from != null) continue
                val said = normalized(item.text)
                // Also one already said not to be in the chat: its copy came late after all.
                val i = box.indexOfFirst { o -> o.deliveredAt != null && item.atMs >= since(o) && same(normalized(o.text), said) }
                if (i >= 0) {
                    val taken = box.removeAt(i)
                    taken.images?.takeIf { it.isNotEmpty() }?.let { attachments = attachments + (item.idx to it) }
                    tookOver += item.idx
                    // The computer took these before this one, and the agent takes messages in order: it passed these by.
                    box = box.map { o -> if ((o.deliveredAt ?: Long.MAX_VALUE) < (taken.deliveredAt ?: 0) && item.atMs > since(o) + 8_000) unseen(o) else o }.toMutableList()
                    continue
                }
                // Went in one with others (queued ones taken together, or one joined to a prompt
                // Claude put back after Stop, by an older host): this copy is theirs.
                val theirs = box.filter { o -> o.deliveredAt != null && item.atMs >= since(o) && within(normalized(o.text), said) }.map { it.id }.toSet()
                if (theirs.isNotEmpty()) {
                    box.removeAll { it.id in theirs }
                    tookOver += item.idx
                    continue
                }
                // Not one of these: written well after a message was sent, it says the agent passed that one by.
                box = box.map { o -> if (item.atMs > since(o) + 8_000) unseen(o) else o }.toMutableList()
            }
            // A turn may hold a queued message back for long.
            updateOutbox(if (status == Status.WORKING) box else unseenLong(box))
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
        blocks = Block.make(items, attachments, storage?.uploads ?: emptyMap())
        changes = TurnChanges.of(items)
    }

    /** Done reading back: memory goes back to the newest items. */
    fun releaseEarlier() {
        if (floor == null) return
        floor = null
        trim()
        rebuild()
    }

    /**
     * The computer has it. It stays in view until the transcript shows it (it may already: the
     * agent can be faster than the confirmation), also while the chat is still empty: a new
     * session's transcript comes a moment later. Only a session that will never have a chat
     * (`chatless`) lets it go at once.
     */
    fun delivered(id: java.util.UUID, chatless: Boolean = false) {
        val i = outbox.indexOfFirst { it.id == id }
        if (i < 0) return
        val o = outbox[i]
        val said = normalized(o.text)
        // Only a copy written after it was sent counts (the same "ok" may be in the history).
        val match = list.takeLast(30).lastOrNull { it.role == Role.USER && it.from == null && it.atMs >= since(o) && same(said, normalized(it.text)) }
        if (match != null) {
            o.images?.takeIf { it.isNotEmpty() }?.let {
                attachments = attachments + (match.idx to it)
                chatDirty = true
                rebuild()
            }
            tookOver += match.idx
        }
        if (match != null || (chatless && chatKey == null && list.isEmpty())) {
            updateOutbox(outbox.filterNot { it.id == id })
        } else {
            updateOutbox(outbox.map { if (it.id == id) it.copy(deliveredAt = System.currentTimeMillis()) else it })
        }
    }

    /** It did not go: kept with a Retry and the reason. */
    fun failed(id: java.util.UUID, why: String) {
        updateOutbox(outbox.map { if (it.id == id) it.copy(failed = true, error = why) else it })
    }

    /**
     * Retry: a new attempt, with a new time for the computer's age check. On its way again: only a
     * copy from now on is this one (one the chat passed by had one). False if it is no longer here.
     */
    fun retrying(id: java.util.UUID, now: Long = System.currentTimeMillis()): Boolean {
        if (outbox.none { it.id == id }) return false
        updateOutbox(outbox.map { if (it.id == id) it.copy(failed = false, error = null, deliveredAt = null, sentAt = now, sentMs = now) else it })
        return true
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
        /** Messages being delivered in this run, in any store. */
        val inFlight: MutableSet<java.util.UUID> = java.util.Collections.synchronizedSet(HashSet())

        private fun since(o: Outgoing): Long = (o.sentAt ?: 0L) - 5_000

        /** "It didn't reach the chat." in the app's language (set at launch). */
        var notInChat = "It didn't reach the chat."

        /**
         * A message the computer has that the chat passed by (a dialog took the keys, or it was
         * rewritten), or that it has not shown for a quarter of an hour while the agent was not
         * working, will not show any more: it says so and offers Retry, Edit and Delete,
         * rather than sitting as "Sent" under everything newer. A copy that still comes takes its place.
         */
        private fun unseen(o: Outgoing): Outgoing = if (o.deliveredAt == null || o.failed) o else o.copy(failed = true, error = notInChat)

        private fun unseenLong(box: List<Outgoing>, now: Long = System.currentTimeMillis()): List<Outgoing> =
            box.map { o -> if (o.deliveredAt != null && o.deliveredAt < now - 900_000) unseen(o) else o }

        /** Photo paths and "[Image #1]" marks do not count: the transcript has one where we had the other. */
        private fun normalized(s: String): String = Uploads.strip(s).first.split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")

        /**
         * `a` is one of the messages that went in `b`: a whole run of its words, or its end (a message
         * typed after another text without a break; long enough not to be any word's end).
         */
        private fun within(a: String, b: String): Boolean =
            a.isNotEmpty() && a != b && (" $b ".contains(" $a ") || (a.length > 10 && b.endsWith(a)))

        private fun same(a: String, b: String): Boolean =
            a == b || (a.length > 40 && b.startsWith(a.take(60))) || (b.length > 40 && a.startsWith(b.take(60)))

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
        fun make(items: List<ChatItem>, attachments: Map<ULong, List<String>>, uploads: Map<String, String> = emptyMap(), now: Long = System.currentTimeMillis()): List<Block> {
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
                    Role.USER -> { flush(); add(Kind.User(item, UserText.of(item.text, attachments[item.idx], uploads))) }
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

/**
 * Your message as the bubble shows it: photo paths and "[Image #1]" marks stand for photos, so
 * the photos show instead (the ones we know) and the rest is counted.
 */
data class UserText(val text: String, val photos: List<String>, val missing: Int) {
    companion object {
        private val mark = Regex("\\[Image #\\d+\\]")

        fun of(raw: String, attached: List<String>?, uploads: Map<String, String> = emptyMap()): UserText {
            val (shown, files) = Uploads.strip(raw)
            val photos = attached ?: files.mapNotNull { uploads[it] }
            val missing = if (attached == null) files.size - photos.size + mark.findAll(raw).count() else 0
            return UserText(shown, photos, missing)
        }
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
    /** The session the list knows under an id (`SessionInfo.instance`). */
    var instanceOf: (String) -> String? = { null }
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
        instanceOf(id)?.let(s::belongs)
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
        // One with a message on its way stays: made again from disk meanwhile, it would have that message twice.
        val idle = recency.filter { it !in keeping && stores[it]?.watcher == null && stores[it]?.sending != true }.toMutableList()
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
        for (id in ids) if (stores[id]?.watcher == null && stores[id]?.sending != true) {
            stores.remove(id)
            recency.remove(id)
        }
    }

    companion object {
        /** Stores kept in memory besides the ones on screen. */
        const val KEEP_STORES = 8
    }
}
