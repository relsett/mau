package com.relsett.mau

import android.content.Context
import com.relsett.mau.core.MauException

/**
 * What to tell you when something did not happen (`userMessage` in ios/App/Backend.swift): the
 * core's errors in words for the screen, others as they say themselves.
 */
fun Throwable.sayFor(context: Context): String = when (this) {
    is MauException.Unreachable -> context.getString(R.string.error_unreachable)
    is MauException.Unpaired -> context.getString(R.string.error_unpaired)
    is MauException.TimedOut -> context.getString(R.string.error_timed_out)
    is MauException.Outdated -> context.getString(R.string.error_outdated)
    is MauException.Rejected -> when (text) {
        "Check on your computer." -> context.getString(R.string.check_computer)
        "The question has changed" -> context.getString(R.string.question_changed)
        "An answer is already being sent." -> context.getString(R.string.answer_in_progress)
        "Check the unsent answer in Codex." -> context.getString(R.string.codex_unsent_answer)
        else -> MacRefusal.keptOut(text)?.let { context.getString(R.string.error_folder_blocked, it) } ?: text
    }
    is MauException.Failed -> text
    else -> localizedMessage ?: toString()
}

/** The Mac's refusal when macOS, not Mau, keeps a file back (host/src/files.rs, `NO_ACCESS`; keep the two the same). */
object MacRefusal {
    const val NO_ACCESS = "macOS keeps Mau out of this folder (Full Disk Access for "

    /** The Mac's binary to give Full Disk Access, when `message` is that refusal. */
    fun keptOut(message: String): String? {
        val at = message.indexOf(": $NO_ACCESS")
        if (at < 0) return null
        val start = at + 2 + NO_ACCESS.length
        val end = message.indexOf(')', start)
        return if (end < 0) null else message.substring(start, end)
    }
}
