package com.relsett.mau

import android.content.SharedPreferences

/**
 * What the app remembers that is no secret (iOS keeps it in the defaults): whether the guide was
 * seen, the verbose log, New Session's agent and models. Without preferences (the demo, a test's
 * launch) it is remembered only while the app runs.
 */
class Prefs(private val prefs: SharedPreferences?) {
    private val memory = mutableMapOf<String, Any>()

    private fun bool(key: String) = prefs?.getBoolean(key, false) ?: (memory[key] as? Boolean ?: false)
    private fun long(key: String) = prefs?.getLong(key, 0L) ?: (memory[key] as? Long ?: 0L)
    private fun string(key: String, default: String) = prefs?.getString(key, default) ?: (memory[key] as? String ?: default)

    private fun put(key: String, value: Any) {
        if (prefs == null) {
            memory[key] = value
            return
        }
        val e = prefs.edit()
        when (value) {
            is Boolean -> e.putBoolean(key, value)
            is Long -> e.putLong(key, value)
            is String -> e.putString(key, value)
        }
        e.apply()
    }

    /** The guide was closed once (or there was a computer when it came): it does not come back by itself. */
    var guideSeen: Boolean
        get() = bool("guideSeen")
        set(value) = put("guideSeen", value)

    /** The phone asked once whether Mau may notify: it does not ask again (Settings can still allow it). */
    var notificationsAsked: Boolean
        get() = bool("notificationsAsked")
        set(value) = put("notificationsAsked", value)

    /**
     * The relay license bought or restored in RuStore (`KeptPurchase`; "": none). Kept for good:
     * it goes to our server with each ask while the server does not say the phone is licensed.
     */
    var rustorePurchase: String
        get() = string("rustorePurchase", "")
        set(value) = put("rustorePurchase", value)

    /** The server has not had `rustorePurchase` yet: the screens show it bought meanwhile. */
    var rustorePurchaseUnsent: Boolean
        get() = bool("rustorePurchaseUnsent")
        set(value) = put("rustorePurchaseUnsent", value)

    /** Verbose connection logging into the core's log. */
    var verboseLog: Boolean
        get() = bool("debugLog")
        set(value) = put("debugLog", value)

    /** The agent New Session started last ("": none yet, the computer's first). */
    var newSessionAgent: String
        get() = string("newSessionAgent", "")
        set(value) = put("newSessionAgent", value)

    /** The holder New Session started in last ("": none yet). */
    var newSessionHolder: String
        get() = string("newSessionHolder", "")
        set(value) = put("newSessionHolder", value)

    /** The holder New Session started each agent in last ("": none yet). */
    fun newSessionHolderOf(agent: String): String = decodeModels(string("newSessionHolders", ""))[agent] ?: ""

    fun setNewSessionHolder(agent: String, holder: String) {
        val all = decodeModels(string("newSessionHolders", "")).toMutableMap()
        all[agent] = holder
        put("newSessionHolders", encodeModels(all))
    }

    /**
     * The session New Session started last in a holder of a computer (`place`: "computer|holder"):
     * its id, then its space when that was known. The next one goes to its space.
     */
    fun newSessionLast(place: String): List<String> = decodeModels(string("newSessionLast", ""))[place]?.split('\t').orEmpty()

    fun setNewSessionLast(place: String, session: String, space: String?) {
        val all = decodeModels(string("newSessionLast", "")).toMutableMap()
        all[place] = listOfNotNull(session, space).joinToString("\t")
        put("newSessionLast", encodeModels(all))
    }

    /** The model each agent starts with ("" or none: its own default). */
    fun newSessionModel(agent: String): String = decodeModels(string("newSessionModels", ""))[agent] ?: ""

    fun setNewSessionModel(agent: String, model: String) {
        val all = decodeModels(string("newSessionModels", "")).toMutableMap()
        all[agent] = model
        put("newSessionModels", encodeModels(all))
    }

    // Voice (VoiceSettings in Voice.kt); the OpenRouter key is in the SecretStore.

    private fun boolOr(key: String, default: Boolean): Boolean =
        if (prefs == null) memory[key] as? Boolean ?: default else prefs.getBoolean(key, default)

    /** The engine chosen ("computer", "openRouter"; "local" from before is the computer), or "" before one was. */
    var voiceEngine: String
        get() = string("voice.engine", "")
        set(value) = put("voice.engine", value)

    /** OpenRouter's model, or "" for the default. */
    var voiceModel: String
        get() = string("voice.model", "")
        set(value) = put("voice.model", value)

    var voiceSendAtOnce: Boolean
        get() = boolOr("voice.sendAtOnce", true)
        set(value) = put("voice.sendAtOnce", value)

    var voiceKeepRecordings: Boolean
        get() = bool("voice.keepRecordings")
        set(value) = put("voice.keepRecordings", value)

    var voiceOpenRouterAgreed: Boolean
        get() = bool("voice.openRouterAgreed")
        set(value) = put("voice.openRouterAgreed", value)

    // Anonymous telemetry (Telemetry.kt)

    var shareStatistics: Boolean
        get() = boolOr(Telemetry.ENABLED_KEY, true)
        set(value) = put(Telemetry.ENABLED_KEY, value)

    var telemetryInstallDate: Long
        get() = long("telemetryInstallDate")
        set(value) = put("telemetryInstallDate", value)

    var telemetryLastActiveDay: String
        get() = string("telemetryLastActiveDay", "")
        set(value) = put("telemetryLastActiveDay", value)

    companion object {
        /** Lines of "agent\tmodel". */
        fun encodeModels(models: Map<String, String>) = models.entries.joinToString("\n") { "${it.key}\t${it.value}" }

        fun decodeModels(text: String): Map<String, String> = text.split('\n').mapNotNull { line ->
            val tab = line.indexOf('\t')
            if (tab <= 0) null else line.substring(0, tab) to line.substring(tab + 1)
        }.toMap()
    }
}
