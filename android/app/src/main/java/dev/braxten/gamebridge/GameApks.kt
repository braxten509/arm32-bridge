// Reading a game's APK or bundle file: its package details, icon, game data file and engine.
// Used by Games.scan in Games.kt. Uses GameFolders.kt for where files live and Android's package manager.
// Main parts: data file matching (dataFile, dataInPlace), installed games, bundle and APK readers, and engine checks.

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
import dev.braxten.gamebridge.Games.KnownData
import dev.braxten.gamebridge.Games.Seen
import dev.braxten.gamebridge.Games.Unsure
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.InputStream
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.zip.ZipFile

internal fun Games.dataFile(
    context: Context,
    apk: File,
    packageName: String,
    versionCode: Long,
    startsDownload: Boolean?,
): String? {
    val hasKit =
        ZipFile(apk).use { zip ->
            val entries = zip.entries().toList()
            // Measured without native libraries, so a converted copy (which adds the bridge) measures the same.
            if (entries.filter { !it.name.startsWith("lib/") }.sumOf { it.compressedSize.coerceAtLeast(0) } >
                PLAY_EXPANSION_APK_LIMIT
            ) {
                return null
            }
            entries.filter { Regex("classes\\d*\\.dex").matches(it.name) }.any { entry ->
                zip
                    .getInputStream(
                        entry,
                    ).use { String(it.readBytes(), Charsets.ISO_8859_1).contains(EXPANSION_DOWNLOADER) }
            }
        }
    if (!hasKit) return null
    val starts =
        startsDownload ?: run {
            val work =
                File(context.cacheDir, "inspect-data").apply {
                    deleteRecursively()
                    mkdirs()
                }
            try {
                inspect(context, apk, File(work, "unused.apk"), work)["download"] == "yes"
            } finally {
                work.deleteRecursively()
            }
        }
    // Play's name for a game's main data file.
    return if (starts) "main.$versionCode.$packageName.obb" else null
}

/** `game` with the data file it needs, read from `apk` (its APK or a bundle's base). */
internal fun Games.needingData(
    context: Context,
    game: Game,
    apk: File,
    startsDownload: Boolean? = null,
): Game {
    val data =
        runCatching { dataFile(context, apk, game.packageName, game.versionCode, startsDownload) }
            .getOrElse { throw Unsure(game) } ?: return game
    return Game(
        game.file,
        game.place,
        game.label,
        game.packageName,
        game.versionCode,
        game.icon,
        game.action,
        data,
        issue = game.issue,
    )
}

/** `game` with a copy of its data file found on the phone, if any: a loose .obb file first, else one inside a .zip. */
internal fun Games.withLooseData(
    game: Game,
    found: List<File>,
): Game {
    val data = game.dataFile ?: return game
    val (zips, loose) = found.partition(::isZip)

    // A known file of the wrong size is damaged or another one: as good as missing.
    fun usable(source: DataSource) =
        fits(source.name, game) && knownData[source.name]?.let { it.size == source.size } ?: true
    val looseSources = loose.map { DataSource(it, null, it.name, it.length()) }.filter(::usable)
    val zipSources = zips.flatMap { zipped(it, game) }.filter(::usable)
    // Of the newest, one already in the Game Bridge folder, so moving settles on it.
    val best =
        looseSources
            .ifEmpty { zipSources }
            .maxWithOrNull(compareBy({ dataVersion(it.name, game.packageName)!! }, { inside(it.file, ANDROID) }))
    val others = (looseSources + zipSources).map { it.file }.distinct().filter { it != best?.file }
    return Game(
        game.file,
        game.place,
        game.label,
        game.packageName,
        game.versionCode,
        game.icon,
        game.action,
        data,
        best,
        otherData = others,
        issue = game.issue,
    )
}

/** The game's data files inside `zip` (only its file list is read). */
internal fun Games.zipped(
    zip: File,
    game: Game,
): List<DataSource> =
    runCatching {
        ZipFile(zip).use { archive ->
            archive.entries().toList().filter { !it.isDirectory }.mapNotNull { entry ->
                val name = entry.name.substringAfterLast('/')
                DataSource(zip, entry.name, name, entry.size).takeIf { fits(name, game) }
            }
        }
    }.getOrDefault(emptyList())

internal fun Games.fits(
    name: String,
    game: Game,
) = fits(name, game.packageName, game.versionCode)

/** The version in a main data file's name (main.<version>.<package>.obb), when it is this game's. */
internal fun Games.dataVersion(
    name: String,
    packageName: String,
): Long? =
    name
        .takeIf { it.startsWith("main.") && it.endsWith(".$packageName.obb") }
        ?.removePrefix("main.")
        ?.removeSuffix(".$packageName.obb")
        ?.toLongOrNull()

/** A new version of a game may keep using an older version's data file, so any version up to its own fits. */
internal fun Games.fits(
    name: String,
    packageName: String,
    versionCode: Long,
) = dataVersion(name, packageName)?.let { it <= versionCode } == true

/**
 * A data file that fits is where the game looks for it. When a loose copy was found, the one in
 * place must be that file at its full size (an earlier copy may have stopped partway).
 */
fun Games.dataInPlace(
    packageName: String,
    versionCode: Long,
    loose: DataSource?,
): Boolean {
    val placed =
        obbFolder(packageName)
            .listFiles()
            .orEmpty()
            .filter { it.isFile && it.length() > 0 && fits(it.name, packageName, versionCode) }
    return if (loose !=
        null
    ) {
        placed.any { it.name == loose.name && it.length() == loose.size }
    } else {
        placed.isNotEmpty()
    }
}

/** Converted games that are installed, shown with their installed name and icon, each with its APK's path. */
internal fun Games.installed(
    context: Context,
    loose: List<File>,
): List<Pair<Game, String>> {
    val packages = context.packageManager
    return packages
        .getInstalledApplications(PackageManager.ApplicationInfoFlags.of(0))
        // Game Bridge carries the frame helper itself, so it would look converted.
        .filter { it.packageName != context.packageName }
        .filter {
            (isConverted(it) || hasPacer(context, it.packageName)) &&
                packages.getLaunchIntentForPackage(it.packageName) != null
        }.mapNotNull { application ->
            val apk = File(application.sourceDir)
            val game =
                remembered(apk) {
                    val info =
                        packages.getPackageInfo(
                            application.packageName,
                            PackageManager.PackageInfoFlags.of(0),
                        )
                    val game =
                        Game(
                            null,
                            "Installed",
                            application.loadLabel(packages).toString(),
                            application.packageName,
                            info.longVersionCode,
                            iconBitmap(runCatching { application.loadIcon(packages) }.getOrNull()),
                            issue = AppCompatibility.issueForInstalled(context, application.packageName),
                        )
                    needingData(context, game, apk)
                } ?: return@mapNotNull null
            withLooseData(game, loose) to apk.path
        }
}

/** The card for a game file, with the data file it needs (not yet looked for on the phone). */
internal fun Games.read(
    context: Context,
    file: File,
    place: String,
): Game? {
    if (file.isDirectory) return readIphone(context, file, place)
    if (isIpa(file)) return readIpa(file, place)
    if (isBundle(file)) return readBundle(context, file, place)
    val bits = nativeBits(file) ?: return null
    // Plenty of ordinary apps are 64-bit too; only games are listed.
    if (bits == 64 && !isGame(context, file) && !builtWithEngine(context, file)) return null
    val game = fromApk(context, file, file, place, Action.Convert) ?: return null
    val withIssue = game.copy(issue = AppCompatibility.issueForApk(game.packageName, file))
    return needingData(context, withIssue, file)
}

/**
 * The game with the name the user gave it (Rename), if any. Applied after `remembered`, which
 * keeps the name the game itself has, so a rename shows at once and an undone one goes back
 * at the next search.
 */
internal fun Games.named(
    context: Context,
    game: Game,
): Game {
    if (game.action != Action.PlayIphone) return game
    val label = IphoneGames.customName(context, game.packageName) ?: return game
    if (label == game.label) return game
    return Game(
        game.file,
        game.place,
        label,
        game.packageName,
        game.versionCode,
        game.icon,
        game.action,
        game.dataFile,
        game.looseData,
        issue = game.issue,
    )
}

/** The converter looks inside (the pieces' file lists) and copies the base APK out for its name and icon. */
internal fun Games.readBundle(
    context: Context,
    file: File,
    place: String,
): Game? {
    val work =
        File(context.cacheDir, "inspect").apply {
            deleteRecursively()
            mkdirs()
        }
    try {
        val base = File(work, "base.apk")
        val facts = inspect(context, file, base, work)
        val action =
            when (facts["bits"]) {
                "32" -> Action.Convert

                // A 64-bit game gets the frame helper; other 64-bit bundles, and those without
                // native code, run here as they are.
                "64" -> if (isGame(context, base) || facts["engine"] == "yes") Action.Convert else Action.Install

                "none" -> Action.Install

                else -> return null
            }
        val game = fromApk(context, base, file, place, action) ?: return null
        val issue = AppCompatibility.knownIssue(game.packageName) ?: AppCompatibility.parseBlocker(facts["blocker"])
        val withIssue = game.copy(issue = issue)
        // A bundle usually carries its data file; one that doesn't needs it like a lone APK.
        return if (facts["data"] == "yes") {
            withIssue
        } else {
            needingData(context, withIssue, base, facts["download"] == "yes")
        }
    } finally {
        work.deleteRecursively()
    }
}

/** A card for `file`, with the name, package and icon read from `apk` (the file itself, or a bundle's base). */
internal fun Games.fromApk(
    context: Context,
    apk: File,
    file: File,
    place: String,
    action: Action,
): Game? {
    val packages = context.packageManager
    val info = packages.getPackageArchiveInfo(apk.path, 0) ?: return null
    val application = info.applicationInfo ?: return null
    application.sourceDir = apk.path
    application.publicSourceDir = apk.path
    val icon = iconBitmap(runCatching { application.loadIcon(packages) }.getOrNull())
    return Game(
        file,
        place,
        application.loadLabel(packages).toString(),
        info.packageName,
        info.longVersionCode,
        icon,
        action,
    )
}

/**
 * The icon as a square picture. An adaptive icon (converted games get one, see the converter's
 * icon.rs) is drawn without the phone's shape mask: its layers are 1.5 times the icon, so the
 * middle two thirds show, which for a converted game is exactly its original picture.
 */
fun Games.iconBitmap(drawable: Drawable?): Bitmap? =
    drawable?.let {
        val size = 192
        Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888).also { bitmap ->
            val canvas = Canvas(bitmap)
            if (it is AdaptiveIconDrawable) {
                val margin = size / 4
                listOfNotNull(it.background, it.foreground).forEach { layer ->
                    layer.setBounds(-margin, -margin, size + margin, size + margin)
                    layer.draw(canvas)
                }
            } else {
                it.setBounds(0, 0, size, size)
                it.draw(canvas)
            }
        }
    }

/** 64 for any 64-bit ARM library, 32 for 32-bit ARM ones only, null for no ARM code. */
internal fun Games.nativeBits(file: File): Int? =
    ZipFile(file).use { zip ->
        var thirtyTwo = false
        for (entry in zip.entries()) {
            val name = entry.name
            if (!name.startsWith("lib/") || !name.endsWith(".so")) continue
            if (name.startsWith("lib/arm64-v8a/")) return 64
            if (name.startsWith("lib/armeabi-v7a/") || name.startsWith("lib/armeabi/")) thirtyTwo = true
        }
        if (thirtyTwo) 32 else null
    }

/** Whether an app tells Android it is a game (its category, or the older isGame flag in `apk`'s manifest). */
internal fun Games.isGame(
    context: Context,
    apk: File,
): Boolean {
    val application = context.packageManager.getPackageArchiveInfo(apk.path, 0)?.applicationInfo ?: return false
    @Suppress("DEPRECATION")
    return application.category == ApplicationInfo.CATEGORY_GAME ||
        application.flags and ApplicationInfo.FLAG_IS_GAME != 0
}

/** The converter's facts about a file; an empty answer means it failed to read it. */
internal fun Games.inspect(
    context: Context,
    input: File,
    base: File,
    work: File,
): Map<String, String> =
    Converter.inspect(context, input, base, work).ifEmpty {
        throw java.io.IOException("the converter couldn't read ${input.name}")
    }

/** Whether an APK is built with a game engine, a known one or its own (the converter's `engine` answer). */
internal fun Games.builtWithEngine(
    context: Context,
    apk: File,
): Boolean {
    val work =
        File(context.cacheDir, "inspect-engine").apply {
            deleteRecursively()
            mkdirs()
        }
    try {
        return inspect(context, apk, File(work, "unused.apk"), work)["engine"] == "yes"
    } finally {
        work.deleteRecursively()
    }
}

fun Games.isInstalled(
    context: Context,
    packageName: String,
): Boolean =
    runCatching {
        context.packageManager.getPackageInfo(packageName, PackageManager.PackageInfoFlags.of(0))
    }.isSuccess

/**
 * True when a converted copy of this game is installed: its library folder holds a kept 32-bit
 * original, or the 64-bit frame helper.
 */
fun Games.isConverted(
    context: Context,
    packageName: String,
): Boolean =
    runCatching {
        isConverted(
            context.packageManager.getApplicationInfo(packageName, PackageManager.ApplicationInfoFlags.of(0)),
        ) ||
            hasPacer(context, packageName)
    }.getOrDefault(false)

/** The frame helper's loader is listed in the installed game (also when its libraries stay inside the APK). */
internal fun Games.hasPacer(
    context: Context,
    packageName: String,
): Boolean =
    runCatching {
        context.packageManager
            .getPackageInfo(
                packageName,
                PackageManager.PackageInfoFlags.of(PackageManager.GET_PROVIDERS.toLong()),
            ).providers
            .orEmpty()
            .any { it.name == PACER_CLASS }
    }.getOrDefault(false)

internal fun Games.isConverted(application: ApplicationInfo): Boolean =
    File(
        application.nativeLibraryDir ?: return false,
    ).list()?.any { it.endsWith("-arm32.so") || it == PACER_FILE } ==
        true

internal const val PACER_CLASS = "dev.braxten.gamebridge.Pacer"
