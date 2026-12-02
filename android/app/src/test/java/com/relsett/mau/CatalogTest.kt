package com.relsett.mau

import com.relsett.mau.core.AgentSpec
import com.relsett.mau.core.Capabilities
import com.relsett.mau.core.Named
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Test

/** What the computers say about their agents and holders, and in which words it is shown (CatalogTests on iOS). */
class CatalogTest {
    /** Kept in memory, as the preferences keep them. */
    private class Memory : Catalog.Store {
        var kept: Map<String, Capabilities> = emptyMap()
        override fun load() = kept
        override fun save(all: Map<String, Capabilities>) {
            kept = all
        }
    }

    private fun caps(agents: List<String>, holders: List<String>, words: Map<String, Map<String, String>> = emptyMap()) = Capabilities(
        agents = agents.map { AgentSpec(id = it, name = "agent.$it", starts = true, chat = true, models = emptyList(), switchModel = null,
            idleOnly = false, efforts = emptyList(), effortCommand = null, modes = emptyList(), compact = null,
            sendNow = it == "claude", shell = false, commands = emptyList()) },
        holders = holders.map { Named(it, "holder.$it") },
        words = words,
    )

    @Test fun wordsInTheFirstLanguageTheComputerHas() {
        val words = mapOf("en" to mapOf("agent.claude" to "Claude", "x" to "Ask"), "ru" to mapOf("x" to "Спрашивать"))
        val ru = Catalog(languages = { listOf("ru") }).apply { set(caps(listOf("claude"), emptyList(), words), null) }
        assertEquals("Спрашивать", ru.word("x"))
        assertEquals("Claude", ru.word("agent.claude"))
        assertEquals("nowhere", ru.word("nowhere"))
        val de = Catalog(languages = { listOf("de") }).apply { set(caps(listOf("claude"), emptyList(), words), null) }
        assertEquals("Ask", de.word("x"))
        assertEquals("Claude", de.agentName("claude"))
        assertEquals("gemini", de.agentName("gemini"))
    }

    @Test fun eachComputerItsOwnAgentsAndAllTheirHolders() {
        val c = Catalog(languages = { listOf("en") })
        c.set(caps(listOf("claude"), listOf("herdr", "tmux")), null)
        c.set(caps(listOf("codex"), listOf("zellij", "tmux")), "0123456789abcdef")
        assertEquals(listOf("claude"), c.starting(null).map { it.id })
        assertEquals(listOf("codex"), c.starting("0123456789abcdef").map { it.id })
        assertEquals(true, c.agent("claude", null)?.sendNow)
        assertNotNull("known on another computer", c.agent("claude", "0123456789abcdef"))
        assertEquals(listOf("herdr", "tmux", "zellij"), c.holderOrder)
        c.forget("0123456789abcdef")
        assertEquals(listOf("herdr", "tmux"), c.holderOrder)
    }

    @Test fun keptForTheNextLaunch() {
        val store = Memory()
        Catalog(store) { listOf("en") }.set(caps(listOf("omp"), listOf("tmux"), mapOf("en" to mapOf("agent.omp" to "Oh My Pi"))), null)
        val next = Catalog(store) { listOf("en") }
        assertEquals("Oh My Pi", next.agentName("omp"))
        assertEquals(listOf("tmux"), next.holderOrder)
    }

    /** The demo's computer stands in for every one while it runs, and never replaces what was kept. */
    @Test fun theDemoStandsInAndIsNotKept() {
        val store = Memory()
        val c = Catalog(store) { listOf("en") }
        c.set(caps(listOf("claude"), listOf("tmux")), null)
        c.demo = caps(listOf("omp"), listOf("herdr"))
        assertEquals(listOf("omp"), c.starting(null).map { it.id })
        assertEquals(listOf("herdr"), c.holderOrder)
        assertEquals(null, c.agent("claude", null))
        assertEquals(listOf("claude"), store.kept[""]?.agents?.map { it.id })
        c.demo = null
        assertEquals(listOf("claude"), c.starting(null).map { it.id })
    }
}
