package com.relsett.mau

import android.util.Log
import java.io.Closeable
import java.io.File
import java.util.Locale
import kotlin.math.ceil

/** The bridge to whisper.cpp (src/main/cpp/whisper_jni.c), in the library `WhisperTier` picks. */
internal object WhisperNative {
    external fun load(path: String): Long
    external fun transcribe(handle: Long, samples: FloatArray, language: String, threads: Int, audioCtx: Int): ByteArray?
    external fun language(handle: Long): String?
    external fun abort(handle: Long)
    external fun free(handle: Long)
    external fun systemInfo(): String
}

/**
 * The builds of whisper.cpp in the app (scripts/build-android-whisper), fastest first: each needs
 * what its CPU features say. An instruction the CPU lacks would kill the app, so the features are
 * read before a library is loaded.
 */
enum class WhisperTier(val library: String, private val needs: Set<String>) {
    I8MM("mauwhisper_i8mm", setOf("asimddp", "i8mm", "asimdhp")),
    DOTPROD("mauwhisper_dotprod", setOf("asimddp", "asimdhp")),
    BASE("mauwhisper_base", emptySet());

    companion object {
        /** The fastest tier every core can run, `features` being what all of them have. */
        fun of(features: Set<String>): WhisperTier = entries.first { features.containsAll(it.needs) }

        /** The features every core has, from /proc/cpuinfo (one "Features" line per core). */
        fun features(cpuinfo: String): Set<String> = cpuinfo.lineSequence()
            .filter { it.substringBefore(':').trim() == "Features" }
            .map { it.substringAfter(':').trim().split(Regex("\\s+")).filter(String::isNotEmpty).toSet() }
            .reduceOrNull { a, b -> a intersect b } ?: emptySet()
    }
}

/**
 * How Whisper runs on the phone, measured on a Xiaomi 17 Pro Max (SM8850) with large-v3 turbo:
 * the CPU (Vulkan was slower), greedy decoding, flash attention, the language set.
 */
object Speech {
    const val RATE = 16_000

    /**
     * The encoder's window, in frames of 20 ms: the take and a margin, never under 512 (shorter
     * makes the model repeat itself) nor over Whisper's 1500 (30 s). The whole window took 9 s
     * for a 10 s take where 512 took 2.4.
     */
    fun audioCtx(samples: Int): Int {
        val seconds = samples.toDouble() / RATE
        return (ceil(seconds * 50).toInt() + 64).coerceIn(512, 1500)
    }

    /** 6 of an 8-core phone's cores were fastest (8 were slower: the small cores hold the rest back). */
    fun threads(cores: Int): Int = (cores - 2).coerceIn(1, 6)

    /** whisper.cpp skips a take under a second: silence after it makes room. */
    fun padded(samples: FloatArray, minimumSeconds: Double = 2.0): FloatArray {
        val minimum = (RATE * minimumSeconds).toInt()
        return if (samples.size >= minimum) samples else samples.copyOf(minimum)
    }

    /** Whisper's languages (whisper.cpp's `g_lang`). */
    val whisperLanguages = setOf(
        "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it", "id", "hi", "fi", "vi",
        "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk",
        "te", "fa", "lv", "bn", "sr", "az", "sl", "kn", "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw",
        "gl", "mr", "pa", "si", "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
        "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln", "ha", "ba", "jw", "su", "yue",
    )

    /**
     * The phone's languages as Whisper codes, most preferred first (as on iOS): with one, the take
     * is read in it; with more, Whisper tells which, and one outside them is read in the first.
     */
    fun languages(preferred: List<Locale>): List<String> {
        val seen = mutableListOf<String>()
        for (locale in preferred) {
            val code = when (val c = locale.language) {
                // Java's old codes.
                "iw" -> "he"
                "in" -> "id"
                "ji" -> "yi"
                "nb" -> "no"
                else -> c
            }
            if (code in whisperLanguages && code !in seen) seen += code
        }
        return seen.ifEmpty { listOf("en") }
    }

    /** Whisper invents these on silence or noise; they are never what was said. */
    val hallucinations = setOf(
        "продолжение следует", "субтитры сделал dimatorzok", "субтитры создавал dimatorzok",
        "спасибо за просмотр", "редактор субтитров а синецкая корректор а егорова",
        "thank you for watching", "thanks for watching", "you", "sigh", "music", "музыка",
    )

    fun clean(text: String): String {
        val trimmed = text.trim()
        val key = trimmed.lowercase()
            .replace(Regex("[^\\p{L}\\p{N}\\s]"), "")
            .replace(Regex("\\s+"), " ")
            .trim()
        return if (key in hallucinations) "" else trimmed
    }
}

/**
 * A ggml model loaded by whisper.cpp. One transcription at a time (`LocalWhisper` runs them on one
 * thread); `abort` may come from any thread and stops the one under way.
 */
class Whisper private constructor(private var handle: Long) : Closeable {
    /** The text and the language it was read in; null when stopped by `abort`. */
    fun transcribe(samples: FloatArray, language: String, threads: Int): Pair<String, String>? {
        check(handle != 0L) { "model let go" }
        val bytes = WhisperNative.transcribe(handle, samples, language, threads, Speech.audioCtx(samples.size))
            ?: return if (aborted) null else throw IllegalStateException("whisper.cpp failed")
        return String(bytes, Charsets.UTF_8) to (WhisperNative.language(handle) ?: language)
    }

    @Volatile private var aborted = false

    fun abort() {
        aborted = true
        if (handle != 0L) WhisperNative.abort(handle)
    }

    /** Ready for the next take after an `abort`. */
    fun reset() {
        aborted = false
    }

    override fun close() {
        if (handle != 0L) WhisperNative.free(handle)
        handle = 0
    }

    companion object {
        private var loaded: WhisperTier? = null

        /** Loads whisper.cpp's library for this CPU (once), then the model at `file`. */
        @Synchronized
        fun load(file: File): Whisper {
            if (loaded == null) {
                val features = runCatching { WhisperTier.features(File("/proc/cpuinfo").readText()) }.getOrDefault(emptySet())
                val best = WhisperTier.of(features)
                // A tier missing from the build gives way to the next one down.
                for (tier in WhisperTier.entries.drop(best.ordinal)) {
                    if (runCatching { System.loadLibrary(tier.library) }.isSuccess) {
                        loaded = tier
                        Log.i("mau", "whisper: ${tier.name.lowercase()} build, ${WhisperNative.systemInfo().trim()}")
                        break
                    }
                }
                if (loaded == null) throw IllegalStateException("whisper.cpp is not in this build")
            }
            val handle = WhisperNative.load(file.path)
            if (handle == 0L) throw IllegalStateException("whisper.cpp could not load ${file.name}")
            return Whisper(handle)
        }
    }
}
