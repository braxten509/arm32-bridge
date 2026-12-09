// Which iPhone game folders Game Bridge opens without asking, each with a fingerprint of the game's program.
//
// Used by OpenIphoneGame.kt (every way into a game goes through it), IphoneGames.kt (a card's Play),
// IphoneApps.kt (a game's own app) and GameIphone.kt (unpacking an .ipa).
// Uses GameRecords.kt (where fingerprints are kept), SHA-256, Plist.kt, and Signing.kt with OfflineBridge.kt.
// Main parts: Look (what is known about a folder), look, trust, choose, and trustExistingApps.

package dev.braxten.gamebridge

import android.content.Context
import android.content.pm.PackageManager
import android.content.pm.ShortcutManager
import java.io.File
import java.security.MessageDigest

/**
 * The games Game Bridge set up itself, so it may open them without asking.
 *
 * Games live on shared storage, where other apps can put a folder or change a file. A game runs
 * with all of Game Bridge's access, so only a folder Game Bridge unpacked, made an app for, or the
 * user played from its card is opened straight away; anything else asks the user first.
 *
 * Each trusted folder keeps the SHA-256 of its program (CFBundleExecutable) from when it was
 * trusted. A different program asks again, so a trusted game can't be swapped behind the user.
 */
object TrustedGames {
    /** The GameRecords flag set once the games set up before this list existed are trusted. */
    internal const val EXISTING_ADDED = "existing-apps-trusted"

    /** Folders the user just pressed Play on, for OpenIphoneGame; only in memory, so other apps can't add any. */
    private val chosenFolders = HashSet<String>()

    /** A folder's program fingerprint now (null without a program) and the one saved when trusted (null if never). */
    class Look(
        val fingerprint: String?,
        val saved: String?,
    ) {
        val trusted get() = fingerprint != null && fingerprint == saved
        val changed get() = fingerprint != null && saved != null && fingerprint != saved
    }

    /** Reads `folder`'s whole program to compare with the saved fingerprint, so not on the main thread. */
    fun look(
        context: Context,
        folder: File,
    ): Look {
        val saved = GameRecords.get(context, key(folder)).fingerprint
        return Look(program(folder)?.let(::fingerprint), saved)
    }

    /** Trusts `folder` with its program as it is now, or with `knownFingerprint` already worked out. */
    @Synchronized
    fun trust(
        context: Context,
        folder: File,
        knownFingerprint: String? = null,
    ) {
        val known = knownFingerprint ?: program(folder)?.let(::fingerprint) ?: return
        GameRecords.update(context, key(folder)) { it.copy(fingerprint = known) }
    }

    /** Trusts `folder` unless it already is: a trusted game whose program changed still asks. */
    @Synchronized
    fun trustIfNew(
        context: Context,
        folder: File,
    ) {
        if (GameRecords.get(context, key(folder)).fingerprint == null) trust(context, folder)
    }

    /** The user pressed Play on `folder`'s card: OpenIphoneGame trusts it if it is new. */
    @Synchronized
    fun choose(folder: File) {
        chosenFolders += key(folder)
    }

    /** Whether the user just pressed Play on `folder` (asked once: the mark is used up). */
    @Synchronized
    fun takeChosen(folder: File) = chosenFolders.remove(key(folder))

    /**
     * Trusts the games Game Bridge had already set up before this list existed, once.
     *
     * Those are the folders named by the games' own apps (signed with Game Bridge's game key)
     * and by Game Bridge's own shortcuts. Each is trusted with its program as it is now. Reads
     * every such program, so it runs off the main thread.
     */
    @Synchronized
    fun trustExistingApps(context: Context) {
        if (GameRecords.flag(context, EXISTING_ADDED)) return
        val folders = appFolders(context) + shortcutFolders(context)
        for (path in folders) {
            val folder = Games.current(context, File(path))
            if (File(folder, "Info.plist").isFile) trustIfNew(context, folder)
        }
        GameRecords.setFlag(context, EXISTING_ADDED)
    }

    /** The game's name from its Info.plist (the folder's name if it has none), for the question. */
    fun label(folder: File): String {
        val info = runCatching { Plist.read(File(folder, "Info.plist")) as? Map<*, *> }.getOrNull()

        fun text(name: String) = (info?.get(name) as? String)?.takeIf { it.isNotBlank() }
        return text("CFBundleDisplayName") ?: text("CFBundleName") ?: folder.nameWithoutExtension
    }

    /** The SHA-256 of `file`, read in pieces so a large program doesn't fill memory. */
    fun fingerprint(file: File): String {
        val digest = MessageDigest.getInstance("SHA-256")
        val buffer = ByteArray(256 * 1024)
        file.inputStream().use { input ->
            while (true) {
                val read = input.read(buffer)
                if (read <= 0) break
                digest.update(buffer, 0, read)
            }
        }
        return OfflineVaultArchive.digestHex(digest)
    }

    /** The folder's record key, by its real path, so another way of writing the same path finds the same record. */
    private fun key(folder: File): String =
        GameRecords.folderKey(runCatching { folder.canonicalFile }.getOrDefault(folder))

    /** The game's program named in its Info.plist, or null when it is missing or points outside the folder. */
    private fun program(folder: File): File? {
        val info = runCatching { Plist.read(File(folder, "Info.plist")) as? Map<*, *> }.getOrNull() ?: return null
        val name = (info["CFBundleExecutable"] as? String)?.takeIf { it.isNotBlank() } ?: return null
        val program = File(folder, name).canonicalFile
        val inside = program.path.startsWith(folder.canonicalPath + File.separator)
        return program.takeIf { inside && it.isFile }
    }

    /** The folders written in the games' own apps that are signed with Game Bridge's game key. */
    private fun appFolders(context: Context): List<String> {
        val gameKey = Signing.existingCertificateDigests(context)
        if (gameKey.isEmpty()) return emptyList()
        val flags = PackageManager.ApplicationInfoFlags.of(PackageManager.GET_META_DATA.toLong())
        val apps = runCatching { context.packageManager.getInstalledApplications(flags) }.getOrDefault(emptyList())
        return apps
            .filter { it.packageName.startsWith(IphoneApps.PREFIX) }
            .filter { app -> OfflineBridge.packageCertificateDigests(context, app.packageName).any { it in gameKey } }
            .mapNotNull { it.metaData?.getString(IphoneApps.GAME_FOLDER) }
    }

    /** The folders in Game Bridge's own shortcuts (pinned on the home screen or in its icon menu). */
    private fun shortcutFolders(context: Context): List<String> {
        val shortcuts = context.getSystemService(ShortcutManager::class.java) ?: return emptyList()
        val kinds = ShortcutManager.FLAG_MATCH_PINNED or ShortcutManager.FLAG_MATCH_DYNAMIC
        return runCatching { shortcuts.getShortcuts(kinds) }
            .getOrDefault(emptyList())
            .mapNotNull { it.intent?.getStringExtra("app") }
    }
}
