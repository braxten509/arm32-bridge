// Finds the games on the phone and keeps a saved list of them, with each game's card details.
// Used by every game card and dialog, and by Backups.kt, Conversions.kt, and OpenIphoneGame.kt.
// Uses GameApks.kt, GameFolders.kt and GameIphone.kt to read files, and Android's package manager.
// Main parts: Game, Action and Found (what a card shows), then the Games object (scan, saved list, data file lookup).

package dev.braxten.gamebridge

import android.content.Context
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.Drawable
import android.os.Environment
import android.os.storage.StorageManager
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.zip.ZipFile

/** A game data file found on the phone: a loose .obb file, or one inside a .zip (`entry`). */
class DataSource(
    val file: File,
    val entry: String?,
    val name: String,
    val size: Long,
) {
    /** "Download" or "Download/Pirates.zip". */
    val where get() = (file.parentFile?.name ?: "") + (if (entry != null) "/${file.name}" else "")

    fun <T> read(use: (InputStream) -> T): T =
        if (entry == null) {
            file.inputStream().use(use)
        } else {
            ZipFile(file).use { zip -> zip.getInputStream(zip.getEntry(entry)).use(use) }
        }
}

/** What the card's button does. */
enum class Action {
    /** 32-bit code: convert it, then install. 64-bit game: add the frame helper, then install. */
    Convert,

    /** A bundle that already runs on this phone: install its pieces as they are. */
    Install,

    /** An unpacked iPhone game (a folder ending in .app with 64-bit or ARMv7 code): played in Game Bridge's iPhone game screen. */
    PlayIphone,

    /** An iPhone .ipa archive waiting to be unpacked into Game Bridge/iPhone (its .ipa moves to Originals). */
    UnpackIphone,
}

/** How unpacking an iPhone .ipa file ended. */
sealed class UnpackOutcome {
    /** Unpacked into Game Bridge/iPhone; `warning` is non-null if the .ipa couldn't be moved to Originals. */
    class Done(
        val warning: String? = null,
        val movedIpa: Boolean = true,
    ) : UnpackOutcome()

    class Failed(
        val reason: String,
    ) : UnpackOutcome()
}

/**
 * A game: an APK or bundle found on the phone with 32-bit ARM code (converted to run through the
 * bridge) or a 64-bit game (converted to get the frame helper, which lifts its frame caps), a bundle
 * that already runs here and isn't a game (Android's own installer can't install bundles), or an
 * already converted game that is installed (then `file` is null when no file of it was found).
 */
class Game(
    val file: File?,
    /** Where it was found. */
    val place: String,
    val label: String,
    val packageName: String,
    val versionCode: Long,
    val icon: Bitmap?,
    val action: Action = Action.Convert,
    /** The game data file the game needs in Android/obb (main.<version>.<package>.obb), or null when it needs none. */
    val dataFile: String? = null,
    /** Its data file (or an older version's, which it may use) found on the phone, to copy into place on install. */
    val looseData: DataSource? = null,
    /** Other files of the same game and version (only one shows as the card); they move to Game Bridge/Originals. */
    val copies: List<File> = emptyList(),
    /** Other data files on the phone that fit it (older versions, a second copy): they move to Game Bridge/Originals. */
    val otherData: List<File> = emptyList(),
    /** Known or detected reason this app will not work in Game Bridge, or null when no blocker was found. */
    val issue: AppIssue? = null,
) {
    fun copy(
        file: File? = this.file,
        place: String = this.place,
        looseData: DataSource? = this.looseData,
        copies: List<File> = this.copies,
        issue: AppIssue? = this.issue,
    ) = Game(file, place, label, packageName, versionCode, icon, action, dataFile, looseData, copies, otherData, issue)

    /** An unpacked iPhone game, which plays inside Game Bridge. */
    val isIphone get() = action == Action.PlayIphone

    /** One game split over several APKs in one file (.xapk, .apkm, .apks). */
    val isBundle get() = file != null && Games.isBundle(file)

    /**
     * What the card shows about its files, as [checkFiles] last found them.
     * Drawing reads these and never the storage: a busy phone can take seconds to answer, and the app would freeze.
     */
    var needsMove by mutableStateOf(false)
        private set
    var dataMissing by mutableStateOf(false)
        private set

    /** Looks at the game's files again. Slow, so never on the main thread. */
    fun checkFiles() {
        needsMove = Games.moves(this).isNotEmpty()
        dataMissing = !dataInPlace
    }

    /** The game data file is where the game looks for it, or the game needs none. Reads the storage. */
    val dataInPlace get() = dataFile == null || Games.dataInPlace(packageName, versionCode, looseData)

    /** Key in Conversions.states: each iPhone game or .ipa tracks state separately from Android packages. */
    val stateKey get() =
        when (action) {
            Action.UnpackIphone -> "ipa:${file?.path ?: packageName}"
            Action.PlayIphone -> "ios:${file?.path ?: packageName}"
            else -> packageName
        }
}

/** What a search found: the games, and the spare copies the owner keeps in Game Bridge/Originals (each its own card). */
class Found(
    val games: List<Game>,
    val originals: List<Game>,
)

object Games {
    /** At the top of a drive, "Android" holds other apps' private files, never games to convert. */
    internal val skipped = setOf("Android")

    /** Bundle file types: APKPure's .xapk, APKMirror's .apkm, SAI's and bundletool's .apks. */
    internal val bundleEndings = listOf(".xapk", ".apkm", ".apks")

    fun isBundle(file: File) = bundleEndings.any { file.name.endsWith(it, ignoreCase = true) }

    /**
     * Every game APK or bundle with ARM code in the phone's storage and on SD cards (32-bit and 64-bit).
     *
     * It also finds other bundles that run here as they are, plus converted games that are
     * installed without a file on the phone, by name.
     *
     * Only each APK's file list and manifest are read (for a bundle, its base APK is copied out
     * to read them). Game Bridge/Originals is searched on its own (it is small), for the spare
     * copies' cards.
     */
    fun scan(context: Context): Found {
        val started = System.currentTimeMillis()
        val readBefore = reads
        val roots = storageRoots(context)
        if (!Conversions.unpacking) {
            roots.forEach { (root, _) -> cleanupStaleUnpacks(File(File(root, FOLDER), IPHONE)) }
        }
        val found =
            roots.flatMap { (root, name) ->
                files(root).sortedBy { it.path.lowercase() }.map { it to place(root, name, it) }
            }
        // Its spare data files get no cards.
        val spareFiles =
            roots.flatMap { (root, name) ->
                files(File(File(root, FOLDER), ORIGINALS))
                    .filter {
                        !it.name.endsWith(".obb", ignoreCase = true) &&
                            !isZip(it)
                    }.sortedBy { it.path.lowercase() }
                    .map { it to place(root, name, it) }
            }
        val originals =
            spareFiles
                .mapNotNull { (file, place) ->
                    remembered(file) { read(context, file, place) }?.let { named(context, it) }
                }.sortedBy { it.label.lowercase() }
        val (dataFiles, gameFiles) =
            found.partition { (file, _) ->
                file.name.endsWith(".obb", ignoreCase = true) ||
                    isZip(file)
            }
        val loose = dataFiles.map { (file, _) -> file }
        // The same game and version found twice shows once: the file already in Game Bridge/Android or
        // /iPhone, else the first one. The others are its copies (Game Bridge/Originals isn't searched).
        val games =
            gameFiles
                .mapNotNull { (file, place) ->
                    remembered(file) { read(context, file, place) }?.let { withLooseData(named(context, it), loose) }
                }.sortedBy { game ->
                    game.file?.let {
                        if (inPlace(it)) {
                            0
                        } else if (inside(it, ORIGINALS)) {
                            2
                        } else {
                            1
                        }
                    } ?: 1
                }.groupBy {
                    if (it.action ==
                        Action.UnpackIphone
                    ) {
                        "ipa:${it.file?.path ?: it.packageName}"
                    } else {
                        it.packageName to it.versionCode
                    }
                }.values
                .map { same -> same.first().copy(copies = same.drop(1).mapNotNull { it.file }) }
        val withFiles =
            games
                .filter {
                    it.action != Action.PlayIphone && it.action != Action.UnpackIphone
                }.map { it.packageName }
                .toSet()
        val installed = installed(context, loose)
        // Files that are gone (deleted, or a game's old APK after an update) are forgotten.
        seen.keys.retainAll(
            (
                (gameFiles + spareFiles).map { (file, _) ->
                    file.path
                } + installed.map { it.second }
            ).toSet(),
        )
        val list =
            (
                games +
                    installed
                        .map {
                            it.first
                        }.filter { it.packageName !in withFiles }
            ).sortedBy { it.label.lowercase() }
        list.forEach(Game::checkFiles)
        val result = Found(list, originals)
        runCatching { save(context, result) }
        android.util.Log.i(
            "GameBridge",
            "Search: ${list.size} games, ${originals.size} originals, ${found.size + spareFiles.size} files (${reads - readBefore} read) in ${System.currentTimeMillis() - started} ms",
        )
        return result
    }

    /**
     * The list the last search found, saved on disk, so the app shows it at once while it searches
     * again. Also fills in what was read about each file, so that search reads only new and
     * changed files. Null before the first search finishes.
     */
    fun saved(context: Context): Found? =
        runCatching {
            val saved = JSONObject(savedFile(context).readText())
            val icons = iconFolder(context)
            // What an older app read is read again: a newer one may read more (icons, names, kinds).
            val files = if (saved.optLong("app") == appInstalled(context)) saved.getJSONArray("seen") else JSONArray()
            for (index in 0 until files.length()) {
                val entry = files.getJSONObject(index)
                val path = entry.getString("path")
                seen.putIfAbsent(
                    path,
                    Seen(
                        entry.getLong(
                            "length",
                        ),
                        entry.getLong("modified"),
                        entry.optJSONObject("game")?.let {
                            gameFrom(it, icons)
                        },
                    ),
                )
            }

            // A file deleted while the app was closed shows no card, not even until the search ends.
            fun list(name: String) =
                saved
                    .optJSONArray(name)
                    ?.let { games ->
                        (0 until games.length())
                            .map {
                                named(
                                    context,
                                    gameFrom(games.getJSONObject(it), icons),
                                )
                            }.filter {
                                it.file?.exists() !=
                                    false
                            }
                    }.orEmpty()
            Found(list("games").onEach(Game::checkFiles), list("originals"))
        }.getOrNull()

    internal fun savedFile(context: Context) = File(context.filesDir, "games.json")

    /** When this copy of the app was installed or updated. */
    internal fun appInstalled(context: Context) =
        context.packageManager.getPackageInfo(context.packageName, 0).lastUpdateTime

    internal fun iconFolder(context: Context) = File(context.filesDir, "icons")

    /** Keeps `found` and `seen` for [saved]. Each icon is a picture file of its own, written once. */
    internal fun save(
        context: Context,
        found: Found,
    ) {
        val icons = iconFolder(context).apply { mkdirs() }
        val kept = mutableSetOf<String>()

        fun json(game: Game) = jsonOf(game, icons)?.also { (_, icon) -> icon?.let(kept::add) }?.first
        val seenJson = JSONArray()
        for ((path, entry) in seen) {
            seenJson.put(
                JSONObject()
                    .put("path", path)
                    .put("length", entry.length)
                    .put("modified", entry.modified)
                    .put("game", entry.game?.let(::json) ?: JSONObject.NULL),
            )
        }
        val saved =
            JSONObject()
                .put(
                    "games",
                    JSONArray(found.games.mapNotNull(::json)),
                ).put("originals", JSONArray(found.originals.mapNotNull(::json)))
                .put("seen", seenJson)
                .put("app", appInstalled(context))
        val file = savedFile(context)
        val part = File(file.path + ".part")
        part.writeText(saved.toString())
        part.renameTo(file)
        icons.listFiles()?.filter { it.name !in kept }?.forEach(File::delete)
    }

    /** `game` for the saved file, with its icon's file name (the icon written if it isn't yet). */
    internal fun jsonOf(
        game: Game,
        icons: File,
    ): Pair<JSONObject, String?>? {
        val icon =
            game.icon?.let { bitmap ->
                // Named after the picture too: a better reading (a newer app) gets a new file, not the old one.
                val pixels =
                    java.nio.ByteBuffer
                        .allocate(bitmap.byteCount)
                        .also(bitmap::copyPixelsToBuffer)
                        .array()
                val name =
                    UUID
                        .nameUUIDFromBytes(
                            "${game.file?.path ?: game.packageName}:${game.versionCode}:".toByteArray() + pixels,
                        ).toString() +
                        ".png"
                val file = File(icons, name)
                if (!file.exists()) {
                    val part = File(icons, "$name.part")
                    part.outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
                    part.renameTo(file)
                }
                name
            }
        val json =
            JSONObject()
                .put("file", game.file?.path ?: JSONObject.NULL)
                .put("place", game.place)
                .put("label", game.label)
                .put("package", game.packageName)
                .put("version", game.versionCode)
                .put("icon", icon ?: JSONObject.NULL)
                .put("action", game.action.name)
                .put("data", game.dataFile ?: JSONObject.NULL)
                .put(
                    "loose",
                    game.looseData?.let {
                        JSONObject()
                            .put(
                                "file",
                                it.file.path,
                            ).put("entry", it.entry ?: JSONObject.NULL)
                            .put("name", it.name)
                            .put("size", it.size)
                    } ?: JSONObject.NULL,
                ).put("copies", JSONArray(game.copies.map { it.path }))
                .put("otherData", JSONArray(game.otherData.map { it.path }))
                .put("issueSummary", game.issue?.summary ?: JSONObject.NULL)
                .put("issueDetail", game.issue?.detail ?: JSONObject.NULL)
        return json to icon
    }

    internal fun files(paths: JSONArray?) =
        paths
            ?.let {
                (0 until it.length()).map { index -> File(it.getString(index)) }
            }.orEmpty()

    internal fun gameFrom(
        json: JSONObject,
        icons: File,
    ): Game {
        fun text(name: String) = if (json.isNull(name)) null else json.getString(name)
        val loose =
            json.optJSONObject("loose")?.let {
                DataSource(
                    File(it.getString("file")),
                    if (it.isNull("entry")) null else it.getString("entry"),
                    it.getString("name"),
                    it.getLong("size"),
                )
            }
        val issueSummary = text("issueSummary")
        val issueDetail = text("issueDetail")
        val issue =
            if (issueSummary != null && issueDetail != null) {
                AppIssue(issueSummary, issueDetail)
            } else {
                null
            }
        return Game(
            text("file")?.let(::File),
            json.getString("place"),
            json.getString("label"),
            json.getString("package"),
            json.getLong("version"),
            text("icon")?.let {
                BitmapFactory.decodeFile(File(icons, it).path)
            },
            Action.valueOf(json.getString("action")),
            text("data"),
            loose,
            files(json.optJSONArray("copies")),
            files(json.optJSONArray("otherData")),
            issue,
        )
    }

    /** What reading a file found, kept while the app runs. */
    internal class Seen(
        val length: Long,
        val modified: Long,
        val game: Game?,
    )

    /** By path. Reading every file takes a while, so searching again only reads new and changed ones. */
    internal val seen = ConcurrentHashMap<String, Seen>()

    /** Files read so far (not answered from `seen`), for the search's line in the log. */
    @Volatile private var reads = 0

    /** `read`'s answer for `file`, read again only when the file changed. A failed read is tried again next time. */
    internal fun remembered(
        file: File,
        read: () -> Game?,
    ): Game? {
        val (length, modified) = file.length() to file.lastModified()
        seen[file.path]?.takeIf { it.length == length && it.modified == modified }?.let { return it.game }
        reads++
        val game =
            try {
                read()
            } catch (unsure: Unsure) {
                return unsure.game
            } catch (_: Exception) {
                return null
            }
        seen[file.path] = Seen(length, modified, game)
        return game
    }

    /** A card read only in part (whether it needs a data file couldn't be checked): shown, not remembered. */
    internal class Unsure(
        val game: Game,
    ) : Exception()

    internal fun isZip(file: File) = file.name.endsWith(".zip", ignoreCase = true)

    /** Data files whose right copy is known: a damaged or different file is turned down when copying. */
    class KnownData(
        val size: Long,
        val sha256: String,
    )

    val knownData =
        mapOf(
            // Assassin's Creed Pirates 2.9.1.
            "main.253.com.ubisoft.assassin.pirates.obb" to
                KnownData(817_249_909, "0bd4bb085dd8b6fbd37d31c9adb55a4ad891f9a91ee49454759497127f6cd704"),
        )

    /** Where Android keeps a game's data files; Android deletes the folder when the game is uninstalled. */
    fun obbFolder(packageName: String) = File(Environment.getExternalStorageDirectory(), "Android/obb/$packageName")

    /**
     * Marks a game made with Google Play's expansion downloader.
     *
     * Such games keep most of their data in a separate file the Play Store used to download next
     * to them. It no longer does for these old games, so the file has to come with the game.
     *
     * An APK over Play's 100 MB limit carries its data itself (the converter skips its download
     * screen), and a game whose own code never starts the download only carries the kit unused
     * (the converter's `download` answer).
     */
    internal const val EXPANSION_DOWNLOADER = "Lcom/google/android/vending/expansion/downloader/"
    internal const val PLAY_EXPANSION_APK_LIMIT = 100L * 1024 * 1024

    /**
     * Every game lives in one folder at the top of its drive, so backing up that folder backs up
     * every game: APKs, bundles and their data files in Game Bridge/Android, iPhone games in
     * Game Bridge/iPhone, other copies of a game in Game Bridge/Originals. A file stays on its
     * drive: moving it there is instant, and moving between drives would mean copying.
     */
    const val FOLDER = "Game Bridge"

    /** The frame helper's file name in a converted 64-bit game, and the class that loads it. */
    const val PACER_FILE = "libgamebridge_pacer.so"
}
