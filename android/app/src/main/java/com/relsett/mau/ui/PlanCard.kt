package com.relsett.mau.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.relsett.mau.core.PlanStep
import com.relsett.mau.core.StepState

/** A card above the composer (the glass cards of the iPhone app): the surface, a hairline, a soft shadow. */
@Composable
fun Modifier.card(): Modifier {
    val p = LocalPalette.current
    val shape = RoundedCornerShape(Radius.card)
    return this.fillMaxWidth().shadow(2.dp, shape, clip = false).clip(shape).background(p.surface).border(0.5.dp, p.secondary.copy(alpha = 0.15f), shape)
}

/** The agent's plan, above the composer while steps remain: one line with the current step; a tap shows them all. */
@Composable
fun PlanCard(plan: List<PlanStep>) {
    val p = LocalPalette.current
    var open by rememberSaveable { mutableStateOf(false) }
    val done = plan.count { it.state == StepState.DONE }
    val current = plan.firstOrNull { it.state == StepState.ACTIVE } ?: plan.firstOrNull { it.state == StepState.PENDING }
    Column(Modifier.card().animateContentSize().padding(horizontal = 16.dp)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable { open = !open }.semantics(mergeDescendants = true) {}.testTag("plan"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text("$done/${plan.size}", style = ChatFont.note.copy(fontFamily = FontFamily.Monospace), fontWeight = FontWeight.SemiBold, color = p.secondary)
            Text(current?.text ?: "", Modifier.weight(1f), style = ChatFont.text, color = p.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Icon(Icons.Filled.KeyboardArrowUp, null, Modifier.size(18.dp).rotate(if (open) 180f else 0f), tint = p.secondary)
        }
        if (open) PlanSteps(plan, Modifier.padding(bottom = 10.dp))
    }
}

/** Every step of the plan, ticked off as they are done. */
@Composable
fun PlanSteps(plan: List<PlanStep>, modifier: Modifier = Modifier) {
    val p = LocalPalette.current
    Column(modifier.testTag("plan-steps"), verticalArrangement = Arrangement.spacedBy(7.dp)) {
        for (step in plan) {
            Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(Modifier.padding(top = 2.dp).size(14.dp), contentAlignment = Alignment.Center) {
                    when (step.state) {
                        StepState.DONE -> Icon(Icons.Filled.CheckCircle, null, Modifier.size(14.dp), tint = p.secondary)
                        StepState.ACTIVE -> Box(Modifier.size(12.dp).border(2.dp, p.text, CircleShape))
                        StepState.PENDING -> Box(Modifier.size(12.dp).border(1.dp, p.secondary, CircleShape))
                    }
                }
                Text(
                    step.text,
                    style = ChatFont.note,
                    color = if (step.state == StepState.DONE) p.secondary else p.text,
                    textDecoration = if (step.state == StepState.DONE) TextDecoration.LineThrough else null,
                )
            }
        }
    }
}

object Plan {
    /** A plan with steps left to do shows. */
    fun shows(plan: List<PlanStep>?): Boolean = !plan.isNullOrEmpty() && plan.any { it.state != StepState.DONE }

    /** "1/4 · Move colours to tokens": how far it is, and the step now. */
    fun current(plan: List<PlanStep>): String {
        val done = plan.count { it.state == StepState.DONE }
        val now = plan.firstOrNull { it.state == StepState.ACTIVE } ?: plan.firstOrNull { it.state == StepState.PENDING }
        return "$done/${plan.size} · ${now?.text ?: ""}"
    }
}
