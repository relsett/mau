package com.relsett.mau

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.Role

/**
 * How the chat holds its end (ios/App/ChatScroll.swift): it opens there, follows news while you are
 * at the end, and leaves you be while you read further up, counting what came meanwhile. Only the
 * decisions are here; ui/ChatView.kt moves the list.
 */
class ChatFollow {
    /** The chat holds its end: news moves it there. Your finger taking it elsewhere lets go. */
    var pinned by mutableStateOf(true)
        private set
    /** Messages that arrived while you were reading further up. */
    var unseen by mutableIntStateOf(0)
        private set

    /** Where the list stands, whenever it moves. `byFinger`: a drag or a fling of yours moved it. */
    fun moved(atEnd: Boolean, byFinger: Boolean) {
        if (atEnd) {
            pinned = true
            unseen = 0
        } else if (byFinger) {
            pinned = false
        }
    }

    /** New items came after `before` (the last index shown till now): followed while pinned, else counted. */
    fun news(items: List<ChatItem>, before: ULong?) {
        if (pinned || before == null) return
        unseen += counted(items, before)
    }

    /** You sent something, or tapped the button: that is where you want to be. */
    fun jump() {
        pinned = true
        unseen = 0
    }

    companion object {
        /** The messages among the items after `before`: the agent's, yours and recaps (steps don't count). */
        fun counted(items: List<ChatItem>, before: ULong): Int =
            items.count { it.idx > before && (it.role == Role.ASSISTANT || it.role == Role.USER || it.role == Role.RECAP) }
    }
}
