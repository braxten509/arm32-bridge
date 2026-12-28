// Whether a website says its links belong to an app: its "apple-app-site-association" file, as Apple documents it.
//
// Used by IosLinks.kt, only when a link to a site an installed app claims is opened. Uses IosApps.kt (the app's
// proven identifier), IosSharedStore.kt (answers kept for a day) and the network.
//
// The file is read from https://SITE/.well-known/apple-app-site-association without following any redirect,
// with limits on its size and time. When it can't be had, or does not name the app and the link, the link is the
// browser's.
//
// Main parts: allows, reading and keeping a site's file, the app's entries, and matching a link's parts.

package dev.braxten.gamebridge

import android.content.Context
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.Locale
import javax.net.ssl.HttpsURLConnection

internal object IosSiteLinks {
    private const val KEPT = "ios-site-links.json"
    private const val WHERE = "/.well-known/apple-app-site-association"
    private const val DAY = 24L * 60 * 60 * 1000
    private const val MOST_BYTES = 128 * 1024
    private const val STEP_WAIT = 3_000
    private const val WHOLE_WAIT = 5_000L
    private const val OK = 200
    private val SETTLED = 300..499

    /** Whether the site of `address` says this link is `app`'s. Asks the network: not for a thread anyone waits on. */
    fun allows(
        context: Context,
        app: IosAppFacts,
        address: Uri,
    ): Boolean {
        val host = address.host?.lowercase() ?: return false
        if (app.appId.isEmpty() || !app.claims(host) || !plain(host)) return false
        val file = fileOf(context, host) ?: return false
        return runCatching { decides(JSONObject(file), app.appId, address) }.getOrDefault(false)
    }

    /** A host name and nothing else, so that it can stand in the request's address. */
    private fun plain(host: String) = host.length <= 253 && host.all { it.isLetterOrDigit() || it == '.' || it == '-' }

    /** The site's file, "" when it has none; null when the site couldn't be asked. */
    private fun fileOf(
        context: Context,
        host: String,
    ): String? {
        val store = IosSharedStore(File(context.filesDir, KEPT))
        val now = System.currentTimeMillis()
        store.read().optJSONObject(host)?.let { kept ->
            if (now - kept.optLong("at") in 0 until DAY) return kept.optString("file")
        }
        val found = runCatching { fetch(host) }.getOrNull() ?: return null
        store.change { it.put(host, JSONObject().put("at", now).put("file", found)) }
        return found
    }

    private fun fetch(host: String): String? {
        val until = System.nanoTime() + WHOLE_WAIT * 1_000_000
        val connection = java.net.URL("https://$host$WHERE").openConnection() as HttpsURLConnection
        connection.instanceFollowRedirects = false
        connection.connectTimeout = STEP_WAIT
        connection.readTimeout = STEP_WAIT
        connection.useCaches = false
        try {
            val status = connection.responseCode
            if (status != OK) return if (status in SETTLED) "" else null
            val whole = ByteArrayOutputStream()
            val buffer = ByteArray(8 * 1024)
            connection.inputStream.use { input ->
                while (true) {
                    if (System.nanoTime() > until) return null
                    val read = input.read(buffer)
                    if (read < 0) break
                    whole.write(buffer, 0, read)
                    if (whole.size() > MOST_BYTES) return ""
                }
            }
            return whole.toString(Charsets.UTF_8.name())
        } finally {
            connection.disconnect()
        }
    }

    private fun JSONArray.objects(): List<JSONObject> = (0 until length()).mapNotNull { optJSONObject(it) }

    private fun JSONArray.words(): List<String> = (0 until length()).map { optString(it) }

    /** The entries that name the app, in the file's order: the newer list form, or the older one keyed by app. */
    private fun entries(
        links: JSONObject,
        appId: String,
    ): List<JSONObject> {
        val list = links.optJSONArray("details")
        if (list == null) return listOfNotNull(links.optJSONObject("details")?.optJSONObject(appId))
        return list.objects().filter { entry ->
            entry.optString("appID") == appId || entry.optJSONArray("appIDs")?.words()?.contains(appId) == true
        }
    }

    /** The first pattern that matches, in the app's entries in order, decides. */
    private fun decides(
        file: JSONObject,
        appId: String,
        address: Uri,
    ): Boolean {
        val links = file.optJSONObject("applinks") ?: return false
        for (entry in entries(links, appId)) {
            val settings = Settings(links, entry)
            val components = entry.optJSONArray("components")
            if (components != null) {
                for (component in components.objects()) {
                    val matched = component(component, settings, address) ?: return false
                    if (matched) return !component.optBoolean("exclude")
                }
                continue
            }
            for (pattern in entry.optJSONArray("paths")?.words().orEmpty()) {
                val excluded = pattern.startsWith("NOT ")
                val path = address.encodedPath.orEmpty().ifEmpty { "/" }
                val matched = settings.matches(pattern.removePrefix("NOT "), path, JSONObject()) ?: return false
                if (matched) return !excluded
            }
        }
        return false
    }

    /** The "defaults" of the whole file and of one entry, and the file's own substitution variables. */
    private class Settings(
        links: JSONObject,
        entry: JSONObject,
    ) {
        private val variables = links.optJSONObject("substitutionVariables") ?: JSONObject()
        private val defaults =
            listOfNotNull(entry.optJSONObject("defaults"), links.optJSONObject("defaults"))

        fun flag(
            name: String,
            own: JSONObject,
        ): Boolean = (listOf(own) + defaults).firstOrNull { it.has(name) }?.optBoolean(name, true) ?: true

        /** Whether `text`, a part as the link has it, fits `pattern`; null when the pattern can't be read. */
        fun matches(
            pattern: String,
            text: String,
            own: JSONObject,
        ): Boolean? {
            val encoded = flag("percentEncoded", own)
            val exact = flag("caseSensitive", own)
            val asked = if (encoded) text else Uri.decode(text)

            fun folded(value: String) = if (exact) value else value.lowercase()
            return IosLinkPattern.matches(folded(pattern), folded(asked)) { name ->
                variables.optJSONArray(name)?.words()?.map(::folded)
            }
        }
    }

    private fun component(
        component: JSONObject,
        settings: Settings,
        address: Uri,
    ): Boolean? {
        val path = address.encodedPath.orEmpty().ifEmpty { "/" }
        if (component.has("/")) {
            val fits = settings.matches(component.optString("/"), path, component)
            if (fits != true) return fits
        }
        if (component.has("#")) {
            val fragment = address.encodedFragment.orEmpty()
            val fits = settings.matches(component.optString("#"), fragment, component)
            if (fits != true) return fits
        }
        if (!component.has("?")) return true
        val query = address.encodedQuery.orEmpty()
        val items = component.optJSONObject("?") ?: return settings.matches(component.optString("?"), query, component)
        val given =
            query
                .split('&')
                .filter { it.isNotEmpty() }
                .groupBy({ it.substringBefore('=') }, { it.substringAfter('=', "") })
        for (name in items.keys()) {
            // A missing item counts as one with no value.
            for (value in given[name] ?: listOf("")) {
                val fits = settings.matches(items.optString(name), value, component)
                if (fits != true) return fits
            }
        }
        return true
    }
}

/** The patterns of a site's file: "*" any run, "?" any one character, "$(name)" one value of a variable. */
internal object IosLinkPattern {
    private val letters = ('a'..'z') + ('A'..'Z')
    private val digits = ('0'..'9').toList()

    private val known: Map<String, () -> List<String>> =
        mapOf(
            "alpha" to { letters.map(Char::toString) },
            "upper" to { ('A'..'Z').map(Char::toString) },
            "lower" to { ('a'..'z').map(Char::toString) },
            "alnum" to { (letters + digits).map(Char::toString) },
            "digit" to { digits.map(Char::toString) },
            "xdigit" to { (digits + ('a'..'f') + ('A'..'F')).map(Char::toString) },
            "lang" to { Locale.getISOLanguages().toList() },
            "region" to { Locale.getISOCountries().toList() },
        )

    /** Whether all of `text` fits `pattern`; null when it names a variable that isn't known. */
    fun matches(
        pattern: String,
        text: String,
        variables: (String) -> List<String>?,
    ): Boolean? {
        // The places in the text that the pattern so far can end at.
        var places = sortedSetOf(0)
        var at = 0
        while (at < pattern.length) {
            val next = sortedSetOf<Int>()
            val end = if (pattern.startsWith("$(", at)) pattern.indexOf(')', at) else -1
            when {
                end > 0 -> {
                    val name = pattern.substring(at + 2, end)
                    val values = variables(name) ?: known[name]?.invoke() ?: return null
                    for (place in places) {
                        values.filter { text.startsWith(it, place) }.forEach { next.add(place + it.length) }
                    }
                    at = end
                }

                pattern[at] == '*' -> {
                    places.firstOrNull()?.let { next.addAll(it..text.length) }
                }

                else -> {
                    val wanted = pattern[at]
                    places
                        .filter { it < text.length && (wanted == '?' || text[it] == wanted) }
                        .forEach { next.add(it + 1) }
                }
            }
            places = next
            at++
        }
        return text.length in places
    }
}
