package com.relsett.mau

import android.content.Intent

/**
 * How the app was launched: as you open it, or as a test asks (debug builds only, by intent
 * extras named like the iOS app's launch environment).
 */
data class Launch(
    /** MAU_DEMO=1: the demo, with no computer (UI tests, screenshots). */
    val demo: Boolean = false,
    /** MAU_DEMO_EMPTY=1: the demo paired, with nothing running yet. */
    val demoEmpty: Boolean = false,
    /** MAU_DEMO_LOST=1: the demo's computer stops answering. */
    val demoLost: Boolean = false,
    /** MAU_DEMO_HOSTS=1: the demo with a second computer, for the row of computers above the list. */
    val demoHosts: Boolean = false,
    /** MAU_UNPAIRED=1: the pairing screen, whatever this phone has paired (nothing of it changes). */
    val unpaired: Boolean = false,
    /** MAU_TICKET: a test host's code, paired under a test identity and not kept. */
    val ticket: String? = null,
    /** MAU_TICKET2 and its name: a second test host. */
    val ticket2: String? = null,
    val ticket2Name: String? = null,
    /** MAU_ADMISSION_MS: how long a new computer has to let the phone in (tests of "no answer"). */
    val admissionMs: Long? = null,
    /** MAU_SHOW_GUIDE=1 or 0: the guide whether or not it was seen. */
    val showGuide: Boolean? = null,
    /** MAU_TRACE=1: timed events into files/trace.txt (`Trace`). */
    val trace: Boolean = false,
    /** MAU_DEMO_SLOW_RECENT=1: the demo's past conversations take 20 s (New Session must not wait on them). */
    val demoSlowRecent: Boolean = false,
    /** MAU_OPEN_ROUTE: a screen over the sessions at once (`Routes`: "new?folder=…", "relays"), for checks against a real computer. */
    val openRoute: String? = null,
    /** MAU_FAKE_DICTATION="<text>|<seconds>[|<ready>]": no microphone, every take is that text after a while (`Dictation.Fake`). */
    val fakeDictation: String? = null,
    /** MAU_TRANSCRIBE_FILE=<wav>: the primary computer transcribes it, into transcribe.txt (`Voice.debugTranscribe`). */
    val transcribeFile: String? = null,
    // The session screen's tests
    /** MAU_DEMO_LONG, _LATER, _PICTURE, _RECAP, _FORM = 1: what the demo's chats hold besides; _TMUX = 1: two tmux sessions besides Herdr's, for the holders' tabs (`Demo.make`). */
    val demoFlags: Set<String> = emptySet(),
    /** MAU_DEMO_OPEN=<id>[/<id>…]: the session screens open at once ("demo:1/demo:1#toolu_demo"). */
    val open: List<String> = emptyList(),
    /** MAU_TEST_PHOTO=1: the composer has a picture attached (the photo picker is another app's). */
    val testPhoto: Boolean = false,
    /** MAU_DEMO_LICENSE=trial|lastday|over|licensed: where the phone stands with our relays (`RelayStanding.pretend`). */
    val demoLicense: String? = null,
    /** MAU_DEMO_PRICE="1 000 ₽": the relay license is on sale at that price (`DemoStore`); without it a test has no store. */
    val demoPrice: String? = null,
    /** MAU_RUSTORE=1: a debug build asks RuStore all the same (it refuses a debug signature: to see how). */
    val rustore: Boolean = false,
) {
    /** A test's launch: a model of its own, never the one kept. */
    val isTest: Boolean get() = this != Launch()

    /** Pairs and forgets only under a test identity, and keeps nothing. */
    val testMode: Boolean get() = unpaired || ticket != null || ticket2 != null

    companion object {
        private val DEMO_FLAGS = listOf("LONG", "LATER", "PICTURE", "RECAP", "FORM", "TMUX", "MANY", "AGY", "HOLDERS", "PEER")

        fun from(intent: Intent?): Launch {
            if (!BuildConfig.DEBUG || intent == null) return Launch()
            fun on(name: String) = intent.getStringExtra(name) == "1"
            return Launch(
                demo = on("MAU_DEMO"),
                demoEmpty = on("MAU_DEMO_EMPTY"),
                demoLost = on("MAU_DEMO_LOST"),
                demoHosts = on("MAU_DEMO_HOSTS"),
                unpaired = on("MAU_UNPAIRED"),
                ticket = intent.getStringExtra("MAU_TICKET")?.takeIf { Tickets.parse(it) != null },
                ticket2 = intent.getStringExtra("MAU_TICKET2")?.takeIf { Tickets.parse(it) != null },
                ticket2Name = intent.getStringExtra("MAU_TICKET2_NAME"),
                admissionMs = intent.getStringExtra("MAU_ADMISSION_MS")?.toLongOrNull(),
                showGuide = intent.getStringExtra("MAU_SHOW_GUIDE")?.let { it == "1" },
                trace = on("MAU_TRACE"),
                demoSlowRecent = on("MAU_DEMO_SLOW_RECENT"),
                openRoute = intent.getStringExtra("MAU_OPEN_ROUTE"),
                fakeDictation = intent.getStringExtra("MAU_FAKE_DICTATION"),
                transcribeFile = intent.getStringExtra("MAU_TRANSCRIBE_FILE"),
                demoFlags = DEMO_FLAGS.filter { on("MAU_DEMO_$it") }.toSet(),
                open = intent.getStringExtra("MAU_DEMO_OPEN")?.split('/')?.filter { it.isNotEmpty() } ?: emptyList(),
                testPhoto = on("MAU_TEST_PHOTO"),
                demoLicense = intent.getStringExtra("MAU_DEMO_LICENSE"),
                demoPrice = intent.getStringExtra("MAU_DEMO_PRICE"),
                rustore = on("MAU_RUSTORE"),
            )
        }
    }
}
