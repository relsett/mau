package com.relsett.mau

import com.relsett.mau.core.Capabilities
import com.relsett.mau.core.CancelToken
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.Completion
import com.relsett.mau.core.Dir
import com.relsett.mau.core.FormAnswer
import com.relsett.mau.core.Heard
import com.relsett.mau.core.Mau
import com.relsett.mau.core.MauException
import com.relsett.mau.core.PastSession
import com.relsett.mau.core.Progress
import com.relsett.mau.core.RemoteFile
import com.relsett.mau.core.SessionListener
import com.relsett.mau.core.Places
import com.relsett.mau.core.TranscribeListener
import com.relsett.mau.core.WatcherInterface
import java.io.File
import kotlinx.coroutines.CancellationException

/**
 * What the app asks of the computers (ios/App/Backend.swift). `LiveBackend` goes through each
 * computer's `Connection`; `DemoBackend` (Demo.kt) plays one for the demo and the UI tests.
 * Session ids are qualified by `HostID`: the backend sends each request to its computer.
 */
interface Backend {
    /** Live updates of one session from `chatFrom` on; null when there is nothing to watch. */
    fun watch(session: String, chatFrom: ULong, chatKey: String?, listener: SessionListener): WatcherInterface?
    /** `sentMs`: when you pressed Send (the computer refuses messages that have become too old). */
    suspend fun send(text: String, session: String, sentMs: Long)
    /** Uploads the file at `path` to the computer `session` is on; returns where it keeps it. */
    suspend fun upload(name: String, path: String, session: String): String
    /** A key into the session: a choice's number, "Escape", "SendNow". */
    suspend fun key(key: String, session: String)
    /** Picks a choice only if the agent still asks `question` (from a notification). */
    suspend fun answer(key: String, question: String?, session: String)
    suspend fun answerForm(answers: List<FormAnswer>, requestId: String?, session: String)
    suspend fun setMode(mode: String, session: String)
    suspend fun complete(word: String, session: String): List<Completion>
    suspend fun taskOutput(path: String): String
    suspend fun item(idx: ULong, session: String): ChatItem
    /** A picture on the computer `host` (null: the primary), as a file here (null if it cannot be had). */
    suspend fun image(path: String, host: String?): File?
    /** A file the session's agent wrote or named (`path` as it wrote it), as the computer has it. */
    suspend fun fileInfo(path: String, session: String): RemoteFile
    /** Copies that file into `dest`, unless `have` is still its `modifiedMs`. */
    suspend fun fetchFile(path: String, session: String, have: Long?, dest: String, progress: Progress): RemoteFile
    suspend fun rename(session: String, title: String)
    suspend fun close(session: String)
    /** The session's replies up to `ms` were seen here (computers that keep it, `Catalog.keepsSeen`). */
    suspend fun seen(session: String, ms: Long, instance: String?) {}
    suspend fun folders(): List<String>
    /** What `host`'s agents and holders are, their models and their words (null: the primary). */
    suspend fun capabilities(host: String?): Capabilities
    suspend fun places(): Places
    suspend fun dir(path: String): Dir
    suspend fun recent(): List<PastSession>
    /** Starts an agent; returns its session's id, qualified by `host`. */
    suspend fun newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?): String
    /** The computer `session` is on reads the take at `path` (`languages`: the phone's, BCP 47). */
    suspend fun transcribe(path: String, session: String, languages: List<String>, listener: TranscribeListener): Heard
    /** Kept dictations go to the primary computer. */
    suspend fun keepDictation(id: String, at: Long, text: String, engine: String, path: String)
}

/** What a later pull request of the Android port brings: said plainly where it is asked for too soon. */
class NotYet(what: String) : UnsupportedOperationException("$what is not on Android yet")

/**
 * The real computers, through each one's `Connection`: the primary's, and one per other computer
 * paired. A session's id says which; what has no session (New Session's folders, a picture in the
 * chat) goes where `newSessionHost` or `contextHost` says.
 */
class LiveBackend(private val connection: Connection) : Backend {
    /** The other computers' links, by their 16 hex digits. */
    val extras = mutableMapOf<String, Connection>()
    /** The computer New Session browses (null: the primary). */
    var newSessionHost: String? = null
    /** The computer of the session on screen, for what a chat asks without naming its session. */
    var contextHost: () -> String? = { null }

    private fun link(host: String?): Connection? = if (host == null) connection else extras[host]

    private fun mau(host: String?): Mau = link(host)?.mau ?: throw MauException.Unpaired()

    /** The core object of the computer `session` is on, and the id it knows the session by. */
    private fun route(session: String): Pair<Mau, String> {
        val (host, id) = HostID.split(session)
        return mau(host) to id
    }

    override fun watch(session: String, chatFrom: ULong, chatKey: String?, listener: SessionListener): WatcherInterface? {
        val (mau, id) = runCatching { route(session) }.getOrNull() ?: return null
        return mau.watch(id, chatFrom, chatKey, listener)
    }

    override suspend fun send(text: String, session: String, sentMs: Long) {
        val (mau, id) = route(session)
        mau.send(id, text, true, sentMs)
    }

    override suspend fun upload(name: String, path: String, session: String): String = route(session).first.upload(name, path)

    override suspend fun key(key: String, session: String) {
        val (mau, id) = route(session)
        mau.key(id, key)
    }

    override suspend fun answer(key: String, question: String?, session: String) {
        val (mau, id) = route(session)
        mau.answer(id, key, question)
    }

    override suspend fun answerForm(answers: List<FormAnswer>, requestId: String?, session: String) {
        val (mau, id) = route(session)
        mau.answerForm(id, answers, requestId)
    }

    override suspend fun setMode(mode: String, session: String) {
        val (mau, id) = route(session)
        mau.setMode(id, mode)
    }

    override suspend fun complete(word: String, session: String): List<Completion> {
        val (mau, id) = route(session)
        return mau.complete(id, word)
    }

    override suspend fun taskOutput(path: String): String = mau(contextHost()).taskOutput(path)

    override suspend fun item(idx: ULong, session: String): ChatItem {
        val (mau, id) = route(session)
        return mau.item(id, idx)
    }

    override suspend fun image(path: String, host: String?): File? = RemoteImages.load(path, host, link(host)?.mau)

    override suspend fun fileInfo(path: String, session: String): RemoteFile {
        val (mau, id) = route(session)
        return mau.fileInfo(id, path)
    }

    override suspend fun fetchFile(path: String, session: String, have: Long?, dest: String, progress: Progress): RemoteFile {
        val (mau, id) = route(session)
        return mau.fetchAgentFile(id, path, have, dest, progress)
    }

    override suspend fun rename(session: String, title: String) {
        val (mau, id) = route(session)
        mau.rename(id, title)
    }

    override suspend fun close(session: String) {
        val (mau, id) = route(session)
        mau.close(id)
    }

    override suspend fun seen(session: String, ms: Long, instance: String?) {
        val (mau, id) = route(session)
        mau.seen(id, ms, instance)
    }

    override suspend fun folders(): List<String> = mau(newSessionHost).folders()
    override suspend fun capabilities(host: String?): Capabilities = mau(host).capabilities()
    override suspend fun places(): Places = mau(newSessionHost).places()
    override suspend fun dir(path: String): Dir = mau(newSessionHost).dir(path)
    override suspend fun recent(): List<PastSession> = mau(newSessionHost).recent()

    override suspend fun newSession(agent: String, cwd: String, prompt: String?, resume: String?, space: String?, model: String?, holder: String?, spaceName: String?, host: String?): String {
        val id = mau(host).newSession(agent, cwd, prompt, resume, space, model, holder, spaceName)
        return HostID.qualify(id, host)
    }

    /** Cancelling the coroutine drops the core's call, and the computer stops; the token says so too, as on iOS. */
    override suspend fun transcribe(path: String, session: String, languages: List<String>, listener: TranscribeListener): Heard =
        CancelToken().use { cancel ->
            try {
                route(session).first.transcribe(path, languages, listener, cancel)
            } catch (e: CancellationException) {
                cancel.cancel()
                throw e
            }
        }

    // Kept dictations: the primary computer's, as on iOS.
    override suspend fun keepDictation(id: String, at: Long, text: String, engine: String, path: String) =
        mau(null).keepDictation(id, at, text, engine, path)
}
