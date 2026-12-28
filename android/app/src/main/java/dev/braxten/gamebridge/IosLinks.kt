// Links of an iPhone game, as the phone service "links": opening them on the phone, and links that open the game.
//
// Used by IosPhoneServices.kt. The game's side is ios/src/apple/services/links.rs, which decides what may leave
// the game at all. Uses Android's intents, IosApps.kt (the link names and web domains of other games),
// IosSiteLinks.kt (whether a website hands its links to an app) and OpenLinkedIphoneGame.kt.
//
// Main parts: a game's link names, the questions of the game, the intent for a link, and other games.

package dev.braxten.gamebridge

import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import java.io.File
import kotlin.concurrent.thread

/** What a link puts on the request that opens its game. */
internal const val OPENED_URL = "url"

/** Whether that link is a web address the app's domains cover. */
internal const val OPENED_UNIVERSAL = "universal"

/** The sending app's identifier, told only between apps of one maker. */
internal const val OPENED_SOURCE = "source"

/** Inside Game Bridge: the sending app's folder. */
internal const val OPENED_FROM = "from"

/** Inside Game Bridge: the link comes from the app's own widget or live activity. */
internal const val OWN_LINK = "own"

private fun iosInfo(app: File): Map<*, *>? =
    runCatching { Plist.read(File(app, "Info.plist")) as? Map<*, *> }.getOrNull()

/** The link names a game claims as its own in its Info.plist, in small letters. */
internal fun iosLinkSchemes(app: File): Set<String> =
    (iosInfo(app)?.get("CFBundleURLTypes") as? List<*> ?: emptyList<Any>())
        .flatMap { (it as? Map<*, *>)?.get("CFBundleURLSchemes") as? List<*> ?: emptyList<Any>() }
        .filterIsInstance<String>()
        .map { it.lowercase() }
        .toSet()

internal class IosLinks(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "links"

    private val context = screen.activity

    /** The other iPhone games, read once asked. */
    private val others: List<IosAppFacts> by lazy {
        IosApps.installed(context).filter { it.folder.path != screen.app.path }
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        val address = words.firstOrNull() ?: return "0"
        val works =
            when (command) {
                "can" -> intentFor(address) != null
                "open" -> open(address)
                else -> return null
            }
        return if (works) "1" else "0"
    }

    /** "openApp": only an installed app may take the link, which its website has to say first. */
    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        if (command != "openApp") return
        val address = words.firstOrNull().orEmpty()
        openAsSiteSays(address, orBrowser = false) { opened ->
            screen.news(name, request, if (opened) "done" else "refused")
        }
    }

    override fun opened(intent: Intent) {
        val address = intent.getStringExtra(OPENED_URL) ?: return
        intent.removeExtra(OPENED_URL)
        val source = intent.getStringExtra(OPENED_SOURCE).orEmpty()
        val kind = if (intent.getBooleanExtra(OPENED_UNIVERSAL, false)) OPENED_UNIVERSAL else ""
        screen.news(name, 0, "opened", listOf(address, source, kind))
    }

    private fun open(address: String): Boolean {
        if (claimants(address).isEmpty()) return start(intentFor(address))
        // Something opens it either way; the website is asked first, and the game does not wait for that.
        openAsSiteSays(address, orBrowser = true) {}
        return true
    }

    private fun start(intent: Intent?): Boolean {
        if (intent == null) return false
        return try {
            context.startActivity(intent)
            true
        } catch (_: ActivityNotFoundException) {
            false
        } catch (_: SecurityException) {
            false
        }
    }

    private fun resolves(intent: Intent): Boolean =
        context.packageManager.resolveActivity(intent, PackageManager.ResolveInfoFlags.of(0)) != null

    private fun view(uri: Uri): Intent? =
        Intent(Intent.ACTION_VIEW, uri)
            .addCategory(Intent.CATEGORY_BROWSABLE)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .takeIf(::resolves)

    private fun to(
        action: String,
        uri: Uri,
    ): Intent? = Intent(action, uri).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).takeIf(::resolves)

    /** What Android is to do for a link, or null when nothing here can. */
    private fun intentFor(address: String): Intent? {
        val scheme = address.substringBefore(':', "").lowercase()
        val rest = address.substringAfter(':')
        val number = rest.removePrefix("//").substringBefore('?').substringBefore('&')
        return when (scheme) {
            "", "javascript", "file", "content", "data", "intent", "android-app", "about" -> {
                null
            }

            "http", "https" -> {
                view(Uri.parse(address))
            }

            // The App Store's own links: its page in the browser.
            "itms", "itms-apps", "itms-appss", "itms-beta", "macappstore" -> {
                val page = rest.removePrefix("//")
                view(Uri.parse("https://" + page.ifEmpty { "apps.apple.com/" }))
            }

            "mailto" -> {
                to(Intent.ACTION_SENDTO, Uri.parse(address))
            }

            "tel", "telprompt" -> {
                to(Intent.ACTION_DIAL, Uri.fromParts("tel", Uri.decode(number), null))
            }

            "sms" -> {
                val body = Uri.parse("sms:x?" + address.substringAfter('&', address.substringAfter('?', "")))
                to(Intent.ACTION_SENDTO, Uri.fromParts("smsto", Uri.decode(number), null))?.apply {
                    body.getQueryParameter("body")?.let { putExtra("sms_body", it) }
                }
            }

            // FaceTime has no counterpart, and iOS keeps its own settings links to itself.
            "facetime", "facetime-audio", "prefs", "app-prefs" -> {
                null
            }

            "app-settings" -> {
                settings(rest.startsWith("notifications"))
            }

            "maps" -> {
                val query = Uri.parse("maps://x?" + address.substringAfter('?', ""))
                val wanted = query.getQueryParameter("q") ?: query.getQueryParameter("daddr").orEmpty()
                val place = query.getQueryParameter("ll") ?: "0,0"
                to(Intent.ACTION_VIEW, Uri.parse("geo:$place?q=" + Uri.encode(wanted)))
            }

            // Another iPhone app's own link name goes to that app before any Android app.
            else -> {
                val app = others.firstOrNull { scheme in it.schemes }
                app?.let { game(it, address, false) } ?: view(Uri.parse(address))
            }
        }
    }

    /** Android's page for Game Bridge, where its permissions are. */
    private fun settings(notifications: Boolean): Intent? {
        val intent =
            if (notifications) {
                Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
            } else {
                Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
                    .setData(Uri.fromParts("package", context.packageName, null))
            }
        return intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).takeIf(::resolves)
    }

    /** The other apps of a proven maker whose associated domains cover this web address. */
    private fun claimants(address: String): List<IosAppFacts> {
        val web = Uri.parse(address)
        if (web.scheme?.lowercase() !in listOf("http", "https")) return emptyList()
        val host = web.host?.lowercase() ?: return emptyList()
        return others.filter { it.appId.isNotEmpty() && it.claims(host) }
    }

    /** A universal link: the claiming app whose website says so, else, if wanted, the browser. */
    private fun openAsSiteSays(
        address: String,
        orBrowser: Boolean,
        done: (Boolean) -> Unit,
    ) {
        thread(name = "ios-site-links") {
            val web = Uri.parse(address)
            val app = claimants(address).firstOrNull { IosSiteLinks.allows(context, it, web) }
            context.runOnUiThread {
                val other = if (orBrowser) view(web) else null
                done(start(app?.let { game(it, address, true) } ?: other))
            }
        }
    }

    /** Opening another app with the link; it runs beside this one. */
    private fun game(
        app: IosAppFacts,
        address: String,
        isUniversal: Boolean,
    ): Intent =
        Intent(context, OpenLinkedIphoneGame::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .putExtra("app", app.folder.path)
            .putExtra(OPENED_URL, address)
            .putExtra(OPENED_UNIVERSAL, isUniversal)
            .putExtra(OPENED_FROM, screen.app.path)
}
