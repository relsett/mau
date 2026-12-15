package com.relsett.mau.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.relsett.mau.AppModel
import com.relsett.mau.Composing
import com.relsett.mau.DiffLines
import com.relsett.mau.R
import com.relsett.mau.SessionStore
import com.relsett.mau.core.ChatItem
import com.relsett.mau.core.FormAnswer
import com.relsett.mau.core.FormQuestion
import com.relsett.mau.core.QuestionForm
import com.relsett.mau.core.ToolState
import com.relsett.mau.sayFor
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * The agent waits for an answer (QuestionCard in ios/App/SessionView.swift): its question, what
 * exactly it wants to do, the options. A long question scrolls inside the card past `cap`.
 */
@Composable
fun QuestionCard(model: AppModel, store: SessionStore, cap: Dp) {
    val p = LocalPalette.current
    var showAll by remember { mutableStateOf(false) }
    // The tool call the question is about: the newest one still running.
    val pending: ChatItem? = store.items.takeLast(20).lastOrNull { it.tool?.state == ToolState.RUNNING }
    val scroll = rememberScrollState()
    Box(Modifier.card().heightIn(max = cap).testTag("question-card")) {
        Column(
            Modifier.verticalScroll(scroll).padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            store.question?.let { q ->
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Image(painterResource(R.drawable.cat_waiting), null, Modifier.size(40.dp))
                    Text(q, Modifier.weight(1f).testTag("question"), style = ChatFont.text, fontWeight = FontWeight.SemiBold, color = p.text)
                }
            }
            if (pending != null) {
                // The change itself, whole up to ten lines: − and + in their colours.
                val lines = remember(pending) { Composing.compact(pending.detail ?: pending.text).split("\n") }
                val limit = minOf(lines.size, if (showAll) 2_000 else 10)
                Column(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(Radius.inner)).background(p.sunken).padding(vertical = 6.dp).testTag("pending-change"),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    PendingLines(lines.take(limit))
                    if (lines.size > limit) {
                        Text(
                            pluralStringResource(R.plurals.n_more_lines, lines.size - limit, lines.size - limit),
                            Modifier.padding(horizontal = 12.dp).then(if (showAll) Modifier else Modifier.clickable { showAll = true }.testTag("more-lines")),
                            style = ChatFont.note,
                            fontWeight = if (showAll) null else FontWeight.SemiBold,
                            color = if (showAll) p.secondary else p.accent,
                        )
                    }
                }
            }
            Choices(model, store)
        }
    }
}

/**
 * The change a question is about, a line of code to a line: a wrapped line reads as two. Wider
 * ones scroll sideways; in a diff, removed and added lines sit on red and green.
 */
@Composable
private fun PendingLines(lines: List<String>) {
    val p = LocalPalette.current
    val diff = DiffLines.isDiff(lines.joinToString("\n"))
    // The card's width: a short line's shade still reaches its edge.
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth()) {
        val card = maxWidth
        Column(Modifier.horizontalScroll(rememberScrollState()).width(androidx.compose.foundation.layout.IntrinsicSize.Max).widthIn(min = card)) {
            for (line in lines) {
                val shade = when {
                    !diff -> Color.Transparent
                    line.startsWith("+") -> p.added.copy(alpha = 0.14f)
                    line.startsWith("-") -> p.danger.copy(alpha = 0.12f)
                    else -> Color.Transparent
                }
                Text(
                    line,
                    Modifier.fillMaxWidth().background(shade).padding(horizontal = 12.dp, vertical = 2.dp),
                    style = ChatFont.caption,
                    color = lineColor(line, diff, p),
                    softWrap = false,
                )
            }
        }
    }
}

@Composable
private fun Choices(model: AppModel, store: SessionStore) {
    val p = LocalPalette.current
    val haptic = LocalHapticFeedback.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (choice in store.choices) {
            val prominent = choice.selected
            val refusal = Composing.refuses(choice.label)
            val label = Composing.plain(choice.label)
            Row(
                Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(Radius.inner))
                    .background(if (prominent) p.fill else if (refusal) Color.Transparent else p.sunken)
                    .clickable(enabled = store.pendingChoice == null) {
                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        model.answer(choice, store)
                        // "No, and tell Claude what to do differently": it waits for your words.
                        if (Composing.asksForWords(choice.label)) store.wantsText = true
                    }
                    .padding(horizontal = 14.dp, vertical = 4.dp)
                    .semantics(mergeDescendants = true) { contentDescription = label }
                    .testTag("choice-${choice.key}"),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    label, Modifier.weight(1f), style = ChatFont.text,
                    fontWeight = if (prominent) FontWeight.SemiBold else FontWeight.Medium,
                    color = if (prominent) Color.White else if (refusal) p.danger else p.text,
                )
                if (store.pendingChoice == choice.key) Loader(16.dp, if (prominent) Color.White else p.secondary)
            }
        }
    }
}

/**
 * The agent's question form (ios/App/FormCard.swift: Claude's AskUserQuestion, Codex's and Oh My
 * Pi's questions), one question at a time like on the computer: a tap picks an option and moves
 * on; several picks where allowed; your own words instead.
 */
@Composable
fun FormCard(model: AppModel, store: SessionStore, form: QuestionForm) {
    val p = LocalPalette.current
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val focus = LocalFocusManager.current
    val scope = rememberCoroutineScope()
    val count = form.questions.size
    var page by remember(form) { mutableIntStateOf(0) }
    val picks = remember(form) { mutableStateListOf<List<UInt>>().apply { repeat(count) { add(emptyList()) } } }
    val texts = remember(form) { mutableStateListOf<String>().apply { repeat(count) { add("") } } }
    /** The answers did not reach the computer: why, above the button that sends them again. */
    var failed by remember(form) { mutableStateOf<String?>(null) }
    // Hide the controls during a push refresh, keeping this request's draft.
    if (store.checkQuestion) return
    fun answered(i: Int) = picks.getOrNull(i)?.isNotEmpty() == true || texts.getOrNull(i)?.isNotBlank() == true
    fun next() {
        if (store.formSending || !answered(page)) return
        focus.clearFocus()
        if (page < count - 1) {
            page += 1
            return
        }
        val missing = (0 until count).firstOrNull { !answered(it) }
        if (missing != null) {
            page = missing
            return
        }
        val answers = (0 until count).map { i ->
            val t = texts[i].trim()
            FormAnswer(if (t.isEmpty()) picks[i].sorted() else emptyList(), t.ifEmpty { null })
        }
        failed = null
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        scope.launch {
            try {
                if (!model.answerForm(form, answers, store)) failed = context.getString(R.string.answer_unconfirmed)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failed = e.sayFor(context)
            }
        }
    }
    val q = form.questions[minOf(page, count - 1)]
    Column(Modifier.card().animateContentSize().padding(14.dp).testTag("form"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (q.header.isNotEmpty()) Text(q.header.uppercase(), style = ChatFont.note, fontWeight = FontWeight.SemiBold, color = p.secondary)
            Spacer(Modifier.weight(1f))
            if (count > 1) Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                for (i in 0 until count) {
                    Box(Modifier.size(if (i == page) 16.dp else 6.dp, 6.dp).background(p.text.copy(alpha = if (i == page) 0.6f else if (answered(i)) 0.3f else 0.12f), CircleShape))
                }
            }
        }
        Text(q.question, Modifier.testTag("form-question"), style = ChatFont.text, fontWeight = FontWeight.SemiBold, color = p.text)
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            q.options.forEachIndexed { i, o ->
                val index = (i + 1).toUInt()
                val on = index in picks[page]
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(Radius.inner))
                        .background(if (on) p.accent.copy(alpha = 0.14f) else p.sunken)
                        .clickable(enabled = !store.formSending) { pick(q, index, picks, texts, page, count, focus) { page = it } }
                        .padding(horizontal = 14.dp, vertical = 10.dp)
                        .semantics(mergeDescendants = true) { selected = on }
                        .testTag("form-option-$index"),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Mark(q.multi, on)
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(o.label, style = ChatFont.text, fontWeight = FontWeight.Medium, color = p.text)
                        if (o.description.isNotEmpty() && o.description != o.label) Text(o.description, style = ChatFont.note, color = p.secondary)
                    }
                }
            }
            if (!q.multi || form.requestId != null) {
                Box(Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(Radius.inner)).background(p.sunken).padding(horizontal = 14.dp, vertical = 11.dp)) {
                    if (texts[page].isEmpty()) Text(stringResource(R.string.your_answer), style = ChatFont.text, color = p.secondary)
                    BasicTextField(
                        texts[page],
                        { v ->
                            texts[page] = v
                            if (v.isNotEmpty()) picks[page] = emptyList()
                        },
                        Modifier.fillMaxWidth().testTag("form-text"),
                        enabled = !store.formSending,
                        textStyle = ChatFont.text.copy(color = p.text),
                        cursorBrush = SolidColor(p.accent),
                        maxLines = 3,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next),
                        keyboardActions = KeyboardActions(onNext = { next() }),
                    )
                }
            }
        }
        failed?.let { why ->
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.testTag("form-error")) {
                Icon(Icons.Filled.Warning, null, Modifier.size(16.dp), tint = p.danger)
                Text(why, style = ChatFont.note, color = p.danger)
            }
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (page > 0) {
                val back = stringResource(R.string.back)
                Box(Modifier.size(44.dp).clip(CircleShape).clickable(enabled = !store.formSending) { page -= 1 }.semantics { contentDescription = back }, contentAlignment = Alignment.Center) {
                    Icon(Icons.AutoMirrored.Filled.KeyboardArrowLeft, null, tint = p.text)
                }
            }
            Spacer(Modifier.weight(1f))
            // Multiple choice and own words need a button to go on; a single pick goes on by itself, except on the last question.
            val showsNext = q.multi || texts[page].isNotBlank() || page == count - 1 || store.formSending
            if (showsNext) {
                val ready = answered(page) && !store.formSending
                Box(
                    Modifier.height(44.dp).clip(CircleShape).background(if (answered(page)) p.fill else p.secondary.copy(alpha = 0.35f))
                        .clickable(enabled = ready) { next() }.padding(horizontal = 22.dp).testTag("form-next"),
                    contentAlignment = Alignment.Center,
                ) {
                    if (store.formSending) Loader(18.dp, Color.White)
                    else Text(stringResource(if (page == count - 1) R.string.answer else R.string.next), style = ChatFont.text, fontWeight = FontWeight.SemiBold, color = Color.White)
                }
            }
        }
    }
}

private fun pick(
    q: FormQuestion, index: UInt, picks: MutableList<List<UInt>>, texts: MutableList<String>, page: Int, count: Int,
    focus: androidx.compose.ui.focus.FocusManager, go: (Int) -> Unit,
) {
    if (q.multi) {
        texts[page] = ""
        picks[page] = if (index in picks[page]) picks[page] - index else picks[page] + index
    } else {
        picks[page] = listOf(index)
        texts[page] = ""
        focus.clearFocus()
        if (page < count - 1) go(page + 1)
    }
}

/** A round mark for one of a kind, a square for several. */
@Composable
private fun Mark(multi: Boolean, on: Boolean) {
    val p = LocalPalette.current
    val shape = if (multi) RoundedCornerShape(4.dp) else CircleShape
    Box(
        Modifier.padding(top = 2.dp).size(18.dp).clip(shape).background(if (on) p.accent else Color.Transparent)
            .border(1.5.dp, if (on) p.accent else p.secondary, shape),
        contentAlignment = Alignment.Center,
    ) {
        if (on) {
            if (multi) Icon(Icons.Filled.Check, null, Modifier.size(14.dp), tint = Color.White)
            else Box(Modifier.size(7.dp).background(Color.White, CircleShape))
        }
    }
}
