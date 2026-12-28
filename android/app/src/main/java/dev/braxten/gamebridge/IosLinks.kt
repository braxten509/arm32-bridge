// Links of an iPhone game, as the phone service "links": opening them on the phone, and links that open the game.
//
// Used by IosPhoneServices.kt. The game's side is ios/src/apple/services/links.rs, which decides what may leave
// the game at all. Uses Android's intents, and Games.kt and Plist.kt for the link names of other games.
//
// Main parts: a game's link names, the two questions of the game, the intent for a link, and other games.

package dev.braxten.gamebridge

import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import java.io.File

/** What a link puts on the request that opens its game. */
internal const val OPENED_URL = "url"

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

    /** The other iPhone games by the link names they claim, read once asked. */
    private val gamesByScheme: Map<String, File> by lazy { otherGames() }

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

    override fun opened(intent: Intent) {
        val address = intent.getStringExtra(OPENED_URL) ?: return
        intent.removeExtra(OPENED_URL)
        screen.news(name, 0, "opened", listOf(address))
    }

    private fun open(address: String): Boolean {
        val intent = intentFor(address) ?: return false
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

            else -> {
                view(Uri.parse(address)) ?: gamesByScheme[scheme]?.let { game(it, address) }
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

    /** Opening another game with the link: the game running now makes way for it. */
    private fun game(
        app: File,
        address: String,
    ): Intent =
        Intent(context, OpenIphoneGame::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .putExtra("app", app.path)
            .putExtra(OPENED_URL, address)

    /** Only games whose program is there, so that opening one works. */
    private fun otherGames(): Map<String, File> {
        val found = mutableMapOf<String, File>()
        val folders =
            Games
                .saved(context)
                ?.games
                .orEmpty()
                .filter { it.action == Action.PlayIphone }
                .mapNotNull { it.file }
        for (folder in folders) {
            if (folder.path == screen.app.path) continue
            val program = iosInfo(folder)?.get("CFBundleExecutable") as? String ?: continue
            if (!File(folder, program).isFile) continue
            for (scheme in iosLinkSchemes(folder)) found.putIfAbsent(scheme, folder)
        }
        return found
    }
}
