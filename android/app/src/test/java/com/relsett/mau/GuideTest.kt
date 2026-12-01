package com.relsett.mau

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** When the guide shows (GuideTests on iOS), and what else the app remembers. */
class GuideTest {
    private fun model(prefs: Prefs): AppModel {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        val list = SessionList()
        return AppModel(Connection(null, scope), list, DemoBackend(list, ru = false), null, scope, prefs = prefs)
    }

    @Test fun onceOnAFirstLaunch() {
        val prefs = Prefs(null)
        val m = model(prefs)
        assertTrue(m.guideAtLaunch(paired = false))
        m.closeGuide()
        assertFalse(m.showingGuide.value)
        assertFalse(m.guideAtLaunch(paired = false))
    }

    /** An update on a phone already paired: it counts as seen, and Forget later does not bring it. */
    @Test fun neverOverAComputerPairedBefore() {
        val prefs = Prefs(null)
        assertFalse(model(prefs).guideAtLaunch(paired = true))
        assertFalse(model(prefs).guideAtLaunch(paired = false))
    }

    @Test fun scanFromTheGuideOpensTheScannerOnce() {
        val m = model(Prefs(null))
        m.closeGuide(scan = true)
        assertTrue(m.scanOnPairing)
    }

    @Test fun newSessionRemembersEachAgentsModel() {
        val prefs = Prefs(null)
        assertEquals("claude", prefs.newSessionAgent)
        prefs.newSessionAgent = "codex"
        prefs.setNewSessionModel("claude", "sonnet")
        prefs.setNewSessionModel("codex", "gpt-6-sol")
        prefs.setNewSessionModel("claude", "opus")
        assertEquals("codex", prefs.newSessionAgent)
        assertEquals("opus", prefs.newSessionModel("claude"))
        assertEquals("gpt-6-sol", prefs.newSessionModel("codex"))
        assertEquals("", prefs.newSessionModel("omp"))
        assertEquals(mapOf("a" to "x", "b" to ""), Prefs.decodeModels(Prefs.encodeModels(mapOf("a" to "x", "b" to ""))))
    }

    @Test fun noticesInPiecesWithDividers() {
        val text = "Title\n" + "=".repeat(30) + "\n\nA\n\n" + (1..90).joinToString("\n") { "line $it" } + "\n" + "-".repeat(25) + "\nEnd\n"
        val blocks = com.relsett.mau.ui.Notices.blocks(text)
        assertEquals("Title", blocks[0].text)
        assertEquals(null, blocks[1].text)
        assertTrue(blocks.count { it.text == null } == 2)
        assertEquals("End", blocks.last().text)
        assertTrue(blocks.filter { it.text != null }.all { it.text!!.lines().size <= 120 })
    }

    /** The notices read as sentences on a phone: a wrapped paragraph is one line; lists, links and rules keep theirs. */
    @Test fun noticesRunOnAsSentences() {
        val text = """
            Permission is hereby granted, free of charge, to any person obtaining a copy
            of this software and associated documentation files (the "Software"), to deal
            in the Software without restriction.

            Copyright (c) 2007-2025 Timothy Wall, Matthias Bläsing and contributors here
            JNA is dual-licensed.
            ${"=".repeat(78)}
            1. Swift packages (iPhone app)
            2. Speech model
            WhisperKit 1.1.1 (Argmax OSS), MIT License, a package that is wrapped right
            https://github.com/argmaxinc/argmax-oss-swift.git
        """.trimIndent()
        assertEquals(listOf(
            "Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the \"Software\"), to deal in the Software without restriction.",
            "",
            "Copyright (c) 2007-2025 Timothy Wall, Matthias Bläsing and contributors here",
            "JNA is dual-licensed.",
            "=".repeat(78),
            "1. Swift packages (iPhone app)",
            "2. Speech model",
            "WhisperKit 1.1.1 (Argmax OSS), MIT License, a package that is wrapped right",
            "https://github.com/argmaxinc/argmax-oss-swift.git",
        ), com.relsett.mau.ui.Notices.reflow(text).lines())
    }
}
