// What the installed iPhone apps say about themselves: identifier, team, link names, web domains and extensions.
//
// Used by IosLinks.kt and OpenLinkedIphoneGame.kt (apps opening each other), IosExtensions.kt (the share sheet),
// and the widgets (IosWidgetSetup.kt, IosWidgetWorker.kt). Uses Games.kt (the saved list), IosSignature.kt and
// Plist.kt.
//
// Main parts: IosExtensionFacts, IosAppFacts, and reading them, each kept until the app's Info.plist changes.

package dev.braxten.gamebridge

import android.content.Context
import java.io.File

/** One app extension of an app. */
internal class IosExtensionFacts(
    val folder: File,
    /** What it plugs into, such as "com.apple.share-services". */
    val point: String,
    val name: String,
    val attributes: Map<*, *>,
)

/** One installed iPhone app. */
internal class IosAppFacts(
    val folder: File,
    val id: String,
    val name: String,
    /** The maker's team, empty unless Apple's signature proves it. */
    val team: String,
    /** "PREFIX.bundle.id" as a website names the app, empty unless Apple's signature proves it. */
    val appId: String,
    /** The hosts whose web links are the app's own; "*.example.com" covers the hosts under it. */
    val domains: List<String>,
    val schemes: Set<String>,
    val extensions: List<IosExtensionFacts>,
) {
    fun claims(host: String): Boolean =
        domains.any { it == host || (it.startsWith("*.") && host.endsWith(it.substring(1))) }

    /** Whether Apple would let this app and `other` share things meant for one maker. */
    fun sameMaker(other: IosAppFacts): Boolean = team.isNotEmpty() && team == other.team
}

internal object IosApps {
    const val SHARE = "com.apple.share-services"
    const val ACTION = "com.apple.ui-services"
    const val WIDGET = "com.apple.widgetkit-extension"
    const val NOTIFICATION_CONTENT = "com.apple.usernotifications.content-extension"

    /** The folders of an app that hold its extensions. */
    val EXTENSION_FOLDERS = listOf("PlugIns", "Extensions")

    private const val LINKS = "applinks:"

    private val known = mutableMapOf<String, Pair<List<Long>, IosAppFacts>>()

    /** The apps on the phone whose program is there. Reads storage: not for the main thread when many. */
    fun installed(context: Context): List<IosAppFacts> =
        Games
            .saved(context)
            ?.games
            .orEmpty()
            .filter { it.action == Action.PlayIphone }
            .mapNotNull { game -> game.file?.let { of(context, it) } }

    /** What the app in `folder` says, or null when it has no program. */
    @Synchronized
    fun of(
        context: Context,
        folder: File,
    ): IosAppFacts? {
        val program = info(folder)?.let { program(folder, it) } ?: return null
        val changed = listOf(File(folder, "Info.plist").lastModified(), program.lastModified(), program.length())
        known[folder.path]?.let { (at, facts) -> if (at == changed) return facts }
        val facts = read(context, folder) ?: return null
        known[folder.path] = changed to facts
        return facts
    }

    fun info(folder: File): Map<*, *>? =
        runCatching { Plist.read(File(folder, "Info.plist")) as? Map<*, *> }.getOrNull()

    /** The program named by the folder's Info.plist, only when it lies inside the folder. */
    private fun program(
        folder: File,
        info: Map<*, *>,
    ): File? {
        val name = info["CFBundleExecutable"] as? String ?: return null
        val program = File(folder, name).canonicalFile
        return program.takeIf { it.isFile && it.path.startsWith(folder.canonicalPath + File.separator) }
    }

    private fun read(
        context: Context,
        folder: File,
    ): IosAppFacts? {
        val info = info(folder) ?: return null
        val program = program(folder, info) ?: return null
        val signed = IosSignature.entitlements(folder, program)
        val proof = IosSignature.proven(program)
        val listed = signed?.get("com.apple.developer.associated-domains") as? List<*> ?: emptyList<Any>()
        val domains =
            listed
                .filterIsInstance<String>()
                .filter { it.startsWith(LINKS) }
                .map { it.removePrefix(LINKS).substringBefore('?').lowercase() }
        return IosAppFacts(
            folder,
            (info["CFBundleIdentifier"] as? String)?.takeIf { it.isNotBlank() } ?: folder.name,
            iosGameName(context, folder),
            proof?.team.orEmpty(),
            proof?.appId.orEmpty(),
            domains,
            iosLinkSchemes(folder),
            extensions(folder),
        )
    }

    private fun provenTeam(folder: File): String? {
        val program = info(folder)?.let { program(folder, it) } ?: return null
        return IosSignature.proven(program)?.team
    }

    /**
     * The start setting that tells the engine the maker's team of the program in `folder`.
     *
     * Empty when Apple's signature proves none. An extension's team counts only when its app's is
     * proven too, and is the same.
     */
    fun proofSetting(folder: File): String {
        val team = provenTeam(folder) ?: return ""
        val app = if (folder.name.endsWith(".appex")) folder.parentFile?.parentFile else folder
        return if (app != null && (app == folder || provenTeam(app) == team)) ";IOS_PROVEN_TEAM=$team" else ""
    }

    /** The ".appex" folders of the app in `folder`. */
    fun extensionFolders(folder: File): List<File> =
        EXTENSION_FOLDERS
            .flatMap { File(folder, it).listFiles()?.toList().orEmpty() }
            .filter { it.isDirectory && it.name.endsWith(".appex") }
            .sortedBy { it.name }

    private fun extensions(folder: File): List<IosExtensionFacts> =
        extensionFolders(folder)
            .mapNotNull { appex ->
                val info = info(appex) ?: return@mapNotNull null
                if (program(appex, info) == null) return@mapNotNull null
                val older = info["NSExtension"] as? Map<*, *>
                val newer = info["EXAppExtensionAttributes"] as? Map<*, *>
                val point =
                    older?.get("NSExtensionPointIdentifier") as? String
                        ?: newer?.get("EXExtensionPointIdentifier") as? String
                        ?: return@mapNotNull null
                val name =
                    (info["CFBundleDisplayName"] as? String)?.takeIf { it.isNotBlank() }
                        ?: info["CFBundleName"] as? String
                        ?: appex.nameWithoutExtension
                val attributes = older?.get("NSExtensionAttributes") as? Map<*, *> ?: emptyMap<Any, Any>()
                IosExtensionFacts(appex, point, name, attributes)
            }
}
