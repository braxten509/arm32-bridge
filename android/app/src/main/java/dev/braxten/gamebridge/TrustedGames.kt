// Which iPhone game folders Game Bridge opens without asking, each with a fingerprint of the game's program.
//
// Used by OpenIphoneGame.kt (every way into a game goes through it), IphoneGames.kt (a card's Play),
// IphoneApps.kt (a game's own app), GameIphone.kt (unpacking an .ipa) and GameFolders.kt (moving a game).
//
// Uses Android's private preferences, SHA-256, Plist.kt, IosProgramLock.kt, and Signing.kt with OfflineBridge.kt to
// check app signers.
// Main parts: Look (what is known about a folder), look, trust, choose, move, and trustExistingApps.

package dev.braxten.gamebridge

import android.content.Context
import android.content.SharedPreferences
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
 * The programs of the game's extensions are recorded at the same moment; one that differs from
 * its record, or has none, never runs.
 */
object TrustedGames {
    private const val PREFERENCES = "trusted-games"

    /** Set once the games set up before this list existed are added (paths start with "/", so it can't clash). */
    private const val EXISTING_ADDED = ":existing-added"

    /** Before an extension's folder in its record's key. */
    private const val EXTENSION = ":appex:"

    /** Folders the user just pressed Play on, for OpenIphoneGame; only in memory, so other apps can't add any. */
    private val chosenFolders = HashSet<String>()

    /**
     * A folder's program fingerprint now (null without a program), the one saved when trusted (null if
     * never), and whether the program still has the App Store's lock.
     */
    class Look(
        val fingerprint: String?,
        val saved: String?,
        val locked: Boolean,
    ) {
        val trusted get() = fingerprint != null && fingerprint == saved
        val changed get() = fingerprint != null && saved != null && fingerprint != saved
    }

    /** Reads `folder`'s whole program to compare with the saved fingerprint, so not on the main thread. */
    fun look(
        context: Context,
        folder: File,
    ): Look {
        val saved = preferences(context).getString(key(folder), null)
        val program = program(folder)
        return Look(program?.let(::fingerprint), saved, program?.let(IosProgramLock::isLocked) ?: false)
    }

    /**
     * Trusts `folder` with its program as it is now, or with `knownFingerprint` already worked out.
     *
     * Its extensions' programs are recorded with it: from `knownExtensions` (by the extension's
     * folder inside the game), or as they are now.
     */
    @Synchronized
    fun trust(
        context: Context,
        folder: File,
        knownFingerprint: String? = null,
        knownExtensions: Map<String, String>? = null,
    ) {
        val known = knownFingerprint ?: program(folder)?.let(::fingerprint) ?: return
        val preferences = preferences(context)
        val edit = preferences.edit()
        extensionRecords(preferences, folder).forEach { edit.remove(it) }
        (knownExtensions ?: extensions(folder)).forEach { (inside, print) ->
            edit.putString(EXTENSION + key(File(folder, inside)), print)
        }
        edit.putString(key(folder), known).commit()
    }

    /**
     * Whether the extension in `appex` may run.
     *
     * Its game is trusted as it is now, and its own program is the one recorded with the game. Reads
     * both programs whole.
     */
    fun extensionUnchanged(
        context: Context,
        appex: File,
    ): Boolean {
        val real = runCatching { appex.canonicalFile }.getOrNull() ?: return false
        val holder = real.parentFile ?: return false
        val game = holder.parentFile ?: return false
        if (holder.name !in IosApps.EXTENSION_FOLDERS || !real.name.endsWith(".appex")) return false
        val saved = preferences(context).getString(EXTENSION + real.path, null) ?: return false
        return look(context, game).trusted && program(real)?.let(::fingerprint) == saved
    }

    /** Trusts `folder` unless it already is: a trusted game whose program changed still asks. */
    @Synchronized
    fun trustIfNew(
        context: Context,
        folder: File,
    ) {
        if (!preferences(context).contains(key(folder))) trust(context, folder)
    }

    /** The user pressed Play on `folder`'s card: OpenIphoneGame trusts it if it is new. */
    @Synchronized
    fun choose(folder: File) {
        chosenFolders += key(folder)
    }

    /** Whether the user just pressed Play on `folder` (asked once: the mark is used up). */
    @Synchronized
    fun takeChosen(folder: File) = chosenFolders.remove(key(folder))

    /** A trusted game moved from `from` to `to`: it stays trusted with the same fingerprint. */
    @Synchronized
    fun move(
        context: Context,
        from: File,
        to: File,
    ) {
        val preferences = preferences(context)
        val known = preferences.getString(key(from), null) ?: preferences.getString(from.path, null) ?: return
        val edit = preferences.edit()
        val old = EXTENSION + key(from)
        extensionRecords(preferences, from).forEach { record ->
            edit.putString(EXTENSION + key(to) + record.removePrefix(old), preferences.getString(record, null))
            edit.remove(record)
        }
        edit.remove(key(from)).putString(key(to), known).commit()
    }

    /**
     * Trusts the games Game Bridge had already set up before this list existed, once.
     *
     * Those are the folders named by the games' own apps (signed with Game Bridge's game key)
     * and by Game Bridge's own shortcuts. Each is trusted with its program as it is now. Reads
     * every such program, so it runs off the main thread.
     */
    @Synchronized
    fun trustExistingApps(context: Context) {
        val preferences = preferences(context)
        if (preferences.getBoolean(EXISTING_ADDED, false)) return
        val folders = appFolders(context) + shortcutFolders(context)
        for (path in folders) {
            val folder = Games.current(context, File(path))
            if (File(folder, "Info.plist").isFile) trustIfNew(context, folder)
        }
        preferences.edit().putBoolean(EXISTING_ADDED, true).commit()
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

    private fun extensionRecords(
        preferences: SharedPreferences,
        folder: File,
    ) = preferences.all.keys.filter { it.startsWith(EXTENSION + key(folder) + File.separator) }

    /** The programs of the extensions in `folder` as they are now, by the extension's folder inside it. */
    private fun extensions(folder: File): Map<String, String> =
        IosApps
            .extensionFolders(folder)
            .mapNotNull { appex ->
                program(appex)?.let { "${appex.parentFile?.name}/${appex.name}" to fingerprint(it) }
            }.toMap()

    private fun preferences(context: Context) = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

    private fun key(folder: File): String = runCatching { folder.canonicalPath }.getOrDefault(folder.path)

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
