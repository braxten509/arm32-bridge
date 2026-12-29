// Reading iPhone games: unpacked .app folders and .ipa files, with their name, id and icon.
// Used by Games.scan in Games.kt and the Unpack card button. Uses Plist.kt and ApplePng.kt.
// Main parts: readIphone (an unpacked game), readIpa, unpackIpa (unzips an .ipa), and the iPhone icon finders.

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
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.zip.ZipEntry
import java.util.zip.ZipFile

/** An unpacked iPhone game: its name, id and icon from its Info.plist; null without ARM code it can run. */
internal fun Games.readIphone(
    context: Context,
    folder: File,
    place: String,
): Game? {
    val info = Plist.read(File(folder, "Info.plist")) as? Map<*, *> ?: return null

    fun text(key: String) = (info[key] as? String)?.takeIf { it.isNotBlank() }
    val program = File(folder, text("CFBundleExecutable") ?: return null)
    if (!hasPlayableCode(program)) return null
    val id = text("CFBundleIdentifier") ?: folder.name
    val label = text("CFBundleDisplayName") ?: text("CFBundleName") ?: folder.nameWithoutExtension
    return Game(folder, place, label, id, 0, iphoneIcon(folder, info), Action.PlayIphone)
}

/** Finds the top-level `Payload/<App>.app/` prefix and `<App>.app` folder name inside an .ipa zip, or null. */
internal fun Games.ipaAppPrefix(zip: ZipFile): Pair<String, String>? {
    val entries = zip.entries()
    while (entries.hasMoreElements()) {
        val entry = entries.nextElement()
        if (entry.isDirectory) continue
        val parts = entry.name.split('/')
        if (parts.size == 3 &&
            parts[0].equals("Payload", ignoreCase = true) &&
            parts[1].endsWith(".app", ignoreCase = true) &&
            parts[1].length > 4 &&
            !parts[1].startsWith('.') &&
            ".." !in parts[1] &&
            '\\' !in parts[1] &&
            '\u0000' !in parts[1] &&
            parts[2] == "Info.plist"
        ) {
            return "${parts[0]}/${parts[1]}/" to parts[1]
        }
    }
    return null
}

/** Removes leftover hidden staging folders from a previously interrupted .ipa unpack. */
internal fun Games.cleanupStaleUnpacks(folder: File) {
    folder.listFiles()?.forEach { entry ->
        if (entry.isDirectory && entry.name.startsWith('.') && ".unpack-" in entry.name) {
            entry.deleteRecursively()
        }
    }
}

/** Free .app folder directly inside `appsFolder`, using `"Name 2.app"`, `"Name 3.app"`, … if taken so saves stay separate. */
internal fun Games.nextFreeAppFolder(
    appsFolder: File,
    appName: String,
): File {
    val stem = appName.dropLast(4)
    val ext = appName.takeLast(4)
    return generateSequence(1) { it + 1 }
        .map { File(appsFolder, if (it == 1) appName else "$stem $it$ext") }
        .first { !it.exists() }
}

/** An already-unpacked .app in Game Bridge/iPhone with the same CFBundleIdentifier, or null. */
internal fun Games.existingUnpackedApp(
    context: Context,
    bundleId: String,
): File? {
    fun search(
        folder: File,
        depth: Int,
    ): File? {
        val entries = folder.listFiles() ?: return null
        for (entry in entries) {
            if (!entry.isDirectory || entry.name.startsWith('.')) continue
            if (entry.name.endsWith(".app", ignoreCase = true)) {
                val plist = File(entry, "Info.plist")
                if (plist.isFile) {
                    val info = runCatching { Plist.read(plist) as? Map<*, *> }.getOrNull()
                    val id = (info?.get("CFBundleIdentifier") as? String)?.takeIf { it.isNotBlank() }
                    if (id == bundleId) return entry
                }
            } else if (depth < 1) {
                search(entry, depth + 1)?.let { return it }
            }
        }
        return null
    }
    for ((root, _) in storageRoots(context)) {
        search(File(File(root, FOLDER), IPHONE), 0)?.let { return it }
    }
    return null
}

/** An iPhone .ipa archive: its name, id and icon from Payload/<App>.app/Info.plist; null without playable ARM code. */
internal fun Games.readIpa(
    file: File,
    place: String,
): Game? =
    ZipFile(file).use { zip ->
        val (prefix, appName) = ipaAppPrefix(zip) ?: return null
        val infoEntry = zip.getEntry("${prefix}Info.plist") ?: return null
        val infoBytes = zip.getInputStream(infoEntry).use { it.readNBytes(4 * 1024 * 1024 + 1) }
        if (infoBytes.size > 4 * 1024 * 1024) return null
        val info = Plist.read(infoBytes) as? Map<*, *> ?: return null

        fun text(key: String) = (info[key] as? String)?.takeIf { it.isNotBlank() }
        val exeName = text("CFBundleExecutable") ?: return null
        val exeEntry = zip.getEntry("$prefix$exeName")?.takeIf { !it.isDirectory } ?: return null
        val head = zip.getInputStream(exeEntry).use { it.readNBytes(4096) }
        if (!hasPlayableCode(head)) return null
        val id = text("CFBundleIdentifier") ?: appName
        val label = text("CFBundleDisplayName") ?: text("CFBundleName") ?: File(appName).nameWithoutExtension
        Game(file, place, label, id, 0, iphoneIcon(zip, prefix, info), Action.UnpackIphone)
    }

/**
 * The programs of the extensions inside an .ipa's app, each with its extension's folder in the app.
 *
 * Both are paths below `prefix`, as the extensions' own Info.plist files name them.
 */
private fun extensionPrograms(
    zip: ZipFile,
    entries: List<ZipEntry>,
    prefix: String,
): Map<String, String> =
    entries
        .mapNotNull { entry ->
            val inside = entry.name.removePrefix(prefix).split('/')
            val kept = inside.size == 3 && inside[0] in IosApps.EXTENSION_FOLDERS && inside[2] == "Info.plist"
            if (!kept || !inside[1].endsWith(".appex")) return@mapNotNull null
            val bytes = zip.getInputStream(entry).use { it.readNBytes(MOST_PLIST_BYTES) }
            val info = runCatching { Plist.read(bytes) as? Map<*, *> }.getOrNull()
            val program = info?.get("CFBundleExecutable") as? String ?: return@mapNotNull null
            val extension = "${inside[0]}/${inside[1]}"
            "$extension/$program" to extension
        }.toMap()

private const val MOST_PLIST_BYTES = 4 * 1024 * 1024

/**
 * Unpacks `ipa`'s `Payload/<App>.app/` into `Game Bridge/iPhone/<App>.app` on the same drive
 * (staged into a hidden folder first so a failure never leaves a half-unpacked game), then
 * moves `ipa` into `Game Bridge/Originals`.
 */
fun Games.unpackIpa(
    context: Context,
    ipa: File,
    onProgress: (Progress) -> Unit,
): UnpackOutcome {
    if (!ipa.isFile) return UnpackOutcome.Failed("${ipa.name} is no longer on this phone.")
    var staging: File? = null
    return try {
        onProgress(Progress(0, "Reading ${ipa.name}"))
        ZipFile(ipa).use { zip ->
            val (prefix, appName) =
                ipaAppPrefix(zip)
                    ?: return UnpackOutcome.Failed("${ipa.name} doesn't contain an iPhone app folder.")
            val infoEntry =
                zip.getEntry("${prefix}Info.plist")
                    ?: return UnpackOutcome.Failed("${ipa.name} is missing Info.plist.")
            val infoBytes = zip.getInputStream(infoEntry).use { it.readNBytes(4 * 1024 * 1024 + 1) }
            if (infoBytes.size > 4 * 1024 * 1024) {
                return UnpackOutcome.Failed("${ipa.name} has an invalid Info.plist.")
            }
            val info = Plist.read(infoBytes) as? Map<*, *>

            fun text(key: String) = (info?.get(key) as? String)?.takeIf { it.isNotBlank() }
            val bundleId = text("CFBundleIdentifier")
            val label = text("CFBundleDisplayName") ?: text("CFBundleName") ?: File(appName).nameWithoutExtension
            if (bundleId != null && existingUnpackedApp(context, bundleId) != null) {
                return UnpackOutcome.Failed(
                    "$label is already unpacked in $FOLDER/$IPHONE. Move the existing copy to $ORIGINALS first if you want to unpack this one.",
                )
            }
            val appEntries =
                zip.entries().toList().filter {
                    it.name.startsWith(prefix) &&
                        it.name.length > prefix.length
                }
            val fileEntries = appEntries.filter { !it.isDirectory }
            if (fileEntries.isEmpty()) return UnpackOutcome.Failed("${ipa.name} has no game files inside.")
            val totalBytes = fileEntries.sumOf { it.size.coerceAtLeast(0L) }
            val appsFolder = folderFor(ipa, IPHONE) ?: iphoneFolder()
            appsFolder.mkdirs()
            cleanupStaleUnpacks(appsFolder)
            val spaceProbe =
                if (appsFolder.exists()) {
                    appsFolder
                } else {
                    driveOf(ipa)
                        ?: Environment.getExternalStorageDirectory()
                }
            if (totalBytes > 0L && spaceProbe.usableSpace < totalBytes + 16L * 1024 * 1024) {
                val needMb = (totalBytes + 999_999L) / 1_000_000L
                return UnpackOutcome.Failed("Not enough free space to unpack ${ipa.name} (needs about $needMb MB).")
            }
            val target = nextFreeAppFolder(appsFolder, appName)
            val stage = File(appsFolder, ".${target.name}.unpack-${System.nanoTime()}")
            staging = stage
            if (!stage.mkdirs()) return UnpackOutcome.Failed("Couldn't create folder in $FOLDER/$IPHONE.")
            val canonicalRoot = stage.canonicalPath + File.separator
            val buffer = ByteArray(64 * 1024)
            var doneBytes = 0L
            var doneFiles = 0
            var lastPercent = -1

            fun report(percent: Int) {
                val clamped = percent.coerceIn(0, 95)
                if (clamped != lastPercent) {
                    lastPercent = clamped
                    onProgress(Progress(clamped, "Unpacking"))
                }
            }
            report(0)
            // The program's fingerprint is taken from the .ipa itself, so nothing can swap it in between.
            val programName = text("CFBundleExecutable")
            var programFingerprint: String? = null
            val extensionPrograms = extensionPrograms(zip, appEntries, prefix)
            val extensionFingerprints = mutableMapOf<String, String>()
            for (entry in appEntries) {
                val rel = entry.name.removePrefix(prefix).trimEnd('/')
                if (rel.isEmpty()) continue
                if ('\\' in rel || '\u0000' in rel ||
                    rel.split('/').any { it.isEmpty() || it == "." || it == ".." }
                ) {
                    throw java.io.IOException("Unsafe path in archive: ${entry.name}")
                }
                val out = File(stage, rel)
                if (!out.canonicalPath.startsWith(canonicalRoot)) {
                    throw java.io.IOException("Unsafe path in archive: ${entry.name}")
                }
                if (entry.isDirectory) {
                    out.mkdirs()
                    continue
                }
                out.parentFile?.mkdirs()
                val extension = extensionPrograms[rel]
                val wanted = rel == programName || extension != null
                val programDigest = if (wanted) MessageDigest.getInstance("SHA-256") else null
                zip.getInputStream(entry).use { input ->
                    out.outputStream().use { output ->
                        while (true) {
                            val read = input.read(buffer)
                            if (read <= 0) break
                            output.write(buffer, 0, read)
                            programDigest?.update(buffer, 0, read)
                            doneBytes += read
                            if (totalBytes > 0L) report(((doneBytes * 95L) / totalBytes).toInt())
                        }
                    }
                }
                if (programDigest != null) {
                    val print = OfflineVaultArchive.digestHex(programDigest)
                    if (extension == null) {
                        programFingerprint = print
                    } else {
                        extensionFingerprints[extension] = print
                    }
                }
                doneFiles++
                if (totalBytes <= 0L) report((doneFiles * 95) / fileEntries.size)
            }
            if (!File(stage, "Info.plist").isFile) {
                throw java.io.IOException("Unpacked folder is missing Info.plist.")
            }
            onProgress(Progress(97, "Finishing"))
            if (!stage.renameTo(target)) {
                throw java.io.IOException("Couldn't place ${target.name} in $FOLDER/$IPHONE.")
            }
            staging = null
            // Game Bridge unpacked this game itself: it may open it without asking.
            programFingerprint?.let { TrustedGames.trust(context, target, it, extensionFingerprints) }
            var warning: String? = null
            var movedIpa = false
            if (!inside(ipa, ORIGINALS)) {
                val originalsFolder =
                    folderFor(ipa, ORIGINALS)
                        ?: File(File(Environment.getExternalStorageDirectory(), FOLDER), ORIGINALS)
                val spare = nextFreeSlot(originalsFolder, ipa.name)
                spare.parentFile!!.mkdirs()
                if (ipa.renameTo(spare)) {
                    movedIpa = true
                    moveSeen(context, ipa, spare)
                } else {
                    warning = "Unpacked $label, but couldn't move ${ipa.name} to $ORIGINALS."
                }
            }
            onProgress(Progress(100, "Done"))
            UnpackOutcome.Done(warning, movedIpa)
        }
    } catch (failure: Exception) {
        val stagePath = staging?.path
        staging?.deleteRecursively()
        val message = failure.message.orEmpty()
        val reason =
            when {
                "ENOSPC" in message || "No space left" in message -> {
                    "Not enough free space on this phone to unpack ${ipa.name}."
                }

                stagePath != null && stagePath in message -> {
                    "Couldn't unpack ${ipa.name} into $FOLDER/$IPHONE."
                }

                else -> {
                    "Couldn't unpack ${ipa.name}: ${message.ifBlank { failure.javaClass.simpleName }}"
                }
            }
        UnpackOutcome.Failed(reason)
    }
}

/**
 * Code the iPhone layer runs in an Apple program (a thin one, or one part of a universal file):
 * CPU_TYPE_ARM64, or CPU_TYPE_ARM as ARMv6 / ARMv7 / ARMv7s (32-bit, run on the translator).
 * ARMv6 is the first iPhones' chip, used by 2008-2009 games.
 */
internal fun Games.hasPlayableCode(program: File): Boolean =
    runCatching {
        hasPlayableCode(program.inputStream().use { it.readNBytes(PROGRAM_HEAD_BYTES) })
    }.getOrDefault(false)

internal fun Games.hasPlayableCode(head: ByteArray): Boolean = playableChips(head).isNotEmpty()

/**
 * The engine that runs an iPhone game: a library of this app.
 *
 * There are two, because Unicorn (for 32-bit code) and Swift's libraries (for newer 64-bit games) have
 * licenses that don't allow both in one program. A game with both kinds of code runs as 64-bit.
 */
internal fun Games.iphoneEngine(app: File): String {
    val info = runCatching { Plist.read(File(app, "Info.plist")) as? Map<*, *> }.getOrNull()
    val name = (info?.get("CFBundleExecutable") as? String)?.takeIf { it.isNotBlank() } ?: app.nameWithoutExtension
    val head = runCatching { File(app, name).inputStream().use { it.readNBytes(PROGRAM_HEAD_BYTES) } }.getOrNull()
    val chips = head?.let { playableChips(it) }.orEmpty()
    return if (CPU_TYPE_ARM in chips && CPU_TYPE_ARM64 !in chips) ENGINE_32_BIT else ENGINE_64_BIT
}

/** The kinds of chip, of those we run, that a program's first bytes list code for. */
private fun playableChips(head: ByteArray): Set<Int> =
    runCatching {
        val buffer = java.nio.ByteBuffer.wrap(head)

        fun playable(
            cpu: Int,
            subtype: Int,
        ) = cpu.takeIf {
            cpu == CPU_TYPE_ARM64 ||
                (cpu == CPU_TYPE_ARM && (subtype and CPU_SUBTYPE_MASK) in PLAYABLE_ARM_SUBTYPES)
        }
        when (buffer.getInt(0)) {
            0xCAFEBABE.toInt() -> {
                (0 until minOf(buffer.getInt(4), (head.size - 8) / 20)).mapNotNull {
                    playable(
                        buffer.getInt(8 + 20 * it),
                        buffer.getInt(12 + 20 * it),
                    )
                }
            }

            0xCFFAEDFE.toInt(), 0xCEFAEDFE.toInt() -> {
                // A program with one kind of code runs whatever version of the ARM chip it names.
                val cpu = buffer.order(java.nio.ByteOrder.LITTLE_ENDIAN).getInt(4)
                listOfNotNull(cpu.takeIf { it == CPU_TYPE_ARM64 || it == CPU_TYPE_ARM })
            }

            else -> {
                emptyList()
            }
        }.toSet()
    }.getOrDefault(emptySet())

/** Candidate icon file names from an iPhone game's Info.plist, including Apple's @2x/@3x/~ipad variants. */
internal fun Games.iphoneIconNames(info: Map<*, *>): List<String> {
    val names = mutableListOf<String>()

    fun add(value: Any?) {
        when (value) {
            is String -> {
                names.add(value)
            }

            is List<*> -> {
                value.forEach(::add)
            }

            is Map<*, *> -> {
                add(value["CFBundleIconFiles"])
                add(value["CFBundlePrimaryIcon"])
            }
        }
    }
    add(info["CFBundleIconFiles"])
    add(info["CFBundleIconFile"])
    add(info["CFBundleIcons"])
    add(info["CFBundleIcons~ipad"])
    return names
        .flatMap { name ->
            val base = name.removeSuffix(".png")
            listOf("$base.png", "$base@2x.png", "$base@3x.png", "$base@2x~ipad.png", "$base~ipad.png")
        }.distinct()
}

/** Width from a PNG header; a crushed Apple PNG has its 16-byte CgBI chunk before the header. */
internal fun Games.pngWidth(head: ByteArray): Int =
    runCatching {
        val buffer = java.nio.ByteBuffer.wrap(head)
        if (buffer.getInt(12) == 0x43674249) buffer.getInt(32) else buffer.getInt(16)
    }.getOrDefault(-1)

/** The largest icon the game lists (iPhone and iPad lists, with Apple's @2x/@3x names), or any Icon*.png. */
internal fun Games.iphoneIcon(
    folder: File,
    info: Map<*, *>,
): Bitmap? {
    val listed = iphoneIconNames(info).map { File(folder, it) }.filter { it.isFile }
    val files =
        listed.ifEmpty {
            folder.listFiles().orEmpty().filter {
                it.name.startsWith("Icon", true) &&
                    it.name.endsWith(".png", true)
            }
        }

    // Most games ship Apple's "crushed" PNGs, which Android can't read: ApplePng turns them back into normal ones.
    fun width(file: File) = runCatching { pngWidth(file.inputStream().use { it.readNBytes(36) }) }.getOrDefault(-1)
    return files.sortedByDescending(::width).firstNotNullOfOrNull { file ->
        ApplePng.readable(file).let { BitmapFactory.decodeByteArray(it, 0, it.size) }
    }
}

/** Same icon lookup as [iphoneIcon], reading directly from an .ipa zip without unpacking it. */
internal fun Games.iphoneIcon(
    zip: ZipFile,
    prefix: String,
    info: Map<*, *>,
): Bitmap? {
    val listed = iphoneIconNames(info).mapNotNull { zip.getEntry("$prefix$it")?.takeIf { entry -> !entry.isDirectory } }
    val entries =
        listed.ifEmpty {
            zip.entries().toList().filter { entry ->
                !entry.isDirectory && entry.name.startsWith(prefix) &&
                    entry.name.removePrefix(prefix).let {
                        '/' !in it && it.startsWith("Icon", true) &&
                            it.endsWith(".png", true)
                    }
            }
        }

    fun width(entry: java.util.zip.ZipEntry) =
        runCatching {
            pngWidth(zip.getInputStream(entry).use { it.readNBytes(36) })
        }.getOrDefault(-1)
    return entries.sortedByDescending(::width).firstNotNullOfOrNull { entry ->
        runCatching {
            val raw = zip.getInputStream(entry).use { it.readNBytes(16 * 1024 * 1024 + 1) }
            if (raw.size > 16 * 1024 * 1024) return@runCatching null
            val bytes = ApplePng.readable(raw)
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
        }.getOrNull()
    }
}

/** How much of a program is read to see which chips it has code for. */
private const val PROGRAM_HEAD_BYTES = 4096

/** The two iPhone engines (tools/build-app.sh), by library name. */
private const val ENGINE_64_BIT = "gamebridge_ios"
private const val ENGINE_32_BIT = "gamebridge_ios_32bit"

/** Apple CPU type numbers: 64-bit ARM, and 32-bit ARM. */
internal const val CPU_TYPE_ARM64 = 0x0100000C
internal const val CPU_TYPE_ARM = 0x0000000C

/** The low bits of a CPU subtype that name the chip (the high bits are feature flags). */
private const val CPU_SUBTYPE_MASK = 0x00FFFFFF

/** 32-bit ARM chips the translator runs: ARMv6 (6), ARMv7 (9) and ARMv7s (11). */
private val PLAYABLE_ARM_SUBTYPES = setOf(6, 9, 11)
