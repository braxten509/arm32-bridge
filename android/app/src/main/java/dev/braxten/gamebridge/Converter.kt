// Turns a downloaded game into one that runs on this phone: converts, signs and installs it.
// Used by Conversions.kt, GameApks.kt and BackupRestore.kt. Uses the apk-convert program, Signing.kt and Installer.kt.
// Main parts: Progress and Outcome (how it went), then the Converter class (convert, install, as-is install).

package dev.braxten.gamebridge

import android.content.Context
import android.content.pm.PackageManager
import java.io.File
import java.util.zip.CRC32
import java.util.zip.ZipEntry
import java.util.zip.ZipFile
import java.util.zip.ZipOutputStream

/** Progress of one conversion: 0-100 and what is happening. */
class Progress(
    val percent: Int,
    val text: String,
)

/** How a conversion ended. */
sealed class Outcome {
    /** Installed. `missing` lists phone functions the bridge lacks (the game may fail if it uses them). */
    class Installed(
        val missing: List<String>,
    ) : Outcome()

    class Failed(
        val reason: String,
    ) : Outcome()

    /** Another copy of the game, signed by someone else, is installed; `replace` would remove it. */
    object OtherCopy : Outcome()
}

/**
 * Converts a game with apk-convert (the same program tools/convert.sh uses).
 *
 * A 32-bit game runs through the bridge, a 64-bit game gets the frame helper. Then it is signed
 * (Signing) and installed.
 *
 * A bundle's pieces are all signed and installed together, and its game data (OBB files) copied
 * where the game looks for it. A bundle that already runs here is installed as it is.
 */
class Converter(
    private val context: Context,
    private val installer: Installer,
) {
    private val libraries = File(context.applicationInfo.nativeLibraryDir)
    private val settings = context.getSharedPreferences("converter", Context.MODE_PRIVATE)

    // The converter's own step lines, in order, and how far along each one is.
    private val stepPercent =
        mapOf(
            "Reading the game" to 5,
            "Checking which phone functions the game needs" to 15,
            "Applying known fixes for this game" to 25,
            "Swapping in the bridge" to 30,
            "Adding the frame helper" to 30,
            "Fixing known Java problems" to 55,
            "Copying game data" to 70,
        )

    /**
     * `replace`: when another copy of the game is installed (signed by someone else, so Android won't
     * put this one over it), remove it, after this copy is ready, and install this one.
     */
    fun convert(
        game: Game,
        replace: Boolean,
        report: (Progress) -> Unit,
    ): Outcome {
        val work =
            File(context.cacheDir, "convert").apply {
                deleteRecursively()
                mkdirs()
            }
        try {
            return if (game.action ==
                Action.Install
            ) {
                installAsIs(game, work, replace, report)
            } else {
                convert(game, work, replace, report)
            }
        } catch (failure: Exception) {
            return Outcome.Failed(failure.message ?: failure.toString())
        } finally {
            work.deleteRecursively()
        }
    }

    /**
     * Android refuses games made for versions older than it supports. The oldest
     * version it takes is learned from its own refusal and remembered: later games are raised to
     * it up front, and a refused one is converted again with it, once.
     */
    private fun convert(
        game: Game,
        work: File,
        replace: Boolean,
        report: (Progress) -> Unit,
    ): Outcome {
        val known = settings.getInt(OLDEST_TARGET, 0).takeIf { it > 0 }
        val first = convert(game, work, replace, report, known)
        if (first !is Attempt.Refused || (known != null && first.sdk <= known)) return first.outcome
        settings.edit().putInt(OLDEST_TARGET, first.sdk).apply()
        work.listFiles()?.forEach { it.deleteRecursively() }
        return convert(game, work, replace, report, first.sdk).outcome
    }

    /**
     * Installs `apks`; with `replace`, a copy signed by someone else is removed first (Android asks).
     * The signatures are compared up front: Android would otherwise first offer an "update" that
     * can only fail. Only a copy known to be signed by others is ever removed.
     */
    private fun install(
        apks: List<File>,
        game: Game,
        replace: Boolean,
        report: (Progress) -> Unit,
    ): InstallResult {
        if (!replace || !signedByOthers(game.packageName, apks)) {
            val result = installer.install(apks)
            if (result !is InstallResult.Conflict) return result
            // Android's conflict also covers clashes with other apps; only another signer can be replaced.
            return if (signedByOthers(game.packageName, apks)) {
                InstallResult.OtherCopy
            } else {
                InstallResult.Failed(
                    "Android didn't install it: ${result.message ?: "it clashes with an installed app"}",
                )
            }
        }
        report(Progress(90, "Removing the installed copy"))
        installer
            .uninstall(
                game.packageName,
            )?.let { return InstallResult.Failed("The installed copy wasn't replaced. $it") }
        report(Progress(92, "Installing"))
        return when (val result = installer.install(apks)) {
            is InstallResult.Failed -> {
                InstallResult.Failed(
                    "The installed copy was removed, but the converted game wasn't installed: ${result.reason} Tap Convert to try again.",
                )
            }

            is InstallResult.Conflict -> {
                InstallResult.Failed(
                    "The installed copy was removed, but the converted game wasn't installed: ${result.message ?: "it clashes with an installed app"}",
                )
            }

            else -> {
                result
            }
        }
    }

    /**
     * True only when `packageName` is installed and surely signed by others: no key of the installed
     * copy (its signers and their past keys) is a key of `apks` (all signed alike; the first one
     * Android can read on its own counts: an asset pack, say, can't be). Unknown counts as false.
     */
    private fun signedByOthers(
        packageName: String,
        apks: List<File>,
    ): Boolean {
        val packages = context.packageManager
        val flags = PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong())
        val installed = runCatching { packages.getPackageInfo(packageName, flags) }.getOrNull() ?: return false
        val ours =
            apks.firstNotNullOfOrNull { apk ->
                runCatching {
                    packages.getPackageArchiveInfo(
                        apk.path,
                        flags,
                    )
                }.getOrNull()?.takeIf { it.signingInfo != null }
            } ?: return false

        fun keys(info: android.content.pm.PackageInfo): Set<String> {
            val signing = info.signingInfo ?: return emptySet()
            val past =
                if (signing.hasMultipleSigners()) {
                    emptyList()
                } else {
                    signing.signingCertificateHistory
                        .orEmpty()
                        .toList()
                }
            return (signing.apkContentsSigners.orEmpty().toList() + past).map { it.toCharsString() }.toSet()
        }
        val theirs = keys(installed)
        return (theirs.isNotEmpty() && theirs.intersect(keys(ours)).isEmpty())
            .also { android.util.Log.i("gamebridge", "$packageName installed copy signed by others: $it") }
    }

    /** Returns Game Bridge's own signing certificate SHA-256 hex for pinning offline providers. */
    private fun ownCertificateSha256(): String? {
        val flags = PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong())
        val info = runCatching { context.packageManager.getPackageInfo(context.packageName, flags) }.getOrNull()
        val first = info?.signingInfo?.apkContentsSigners?.firstOrNull() ?: return null
        val digest = java.security.MessageDigest.getInstance("SHA-256")
        digest.update(first.toByteArray())
        return OfflineVaultArchive.digestHex(digest)
    }

    private sealed class Attempt(
        val outcome: Outcome,
    ) {
        class Ended(
            outcome: Outcome,
        ) : Attempt(outcome)

        class Refused(
            val sdk: Int,
        ) : Attempt(Outcome.Failed("Android refuses this game: it is made for an Android version older than $sdk."))
    }

    private fun convert(
        game: Game,
        work: File,
        replace: Boolean,
        report: (Progress) -> Unit,
        minimumTarget: Int?,
    ): Attempt {
        val (inputFile, isBundle) =
            resolveInput(game, work)
                ?: return Attempt.Ended(Outcome.Failed("Could not read the installed game's APK."))
        // A bundle converts into a folder of pieces (plus obb/ with its game data).
        val unsigned = File(work, if (isBundle) "unsigned" else "unsigned.apk")
        val missing = mutableListOf<String>()
        var error: String? = null
        report(Progress(0, "Starting"))
        val gameBridgeCertificate = ownCertificateSha256()
        val process =
            ProcessBuilder(
                File(libraries, "libapkconvert.so").path,
                inputFile.path,
                unsigned.path,
                "--bridge",
                File(libraries, "libarm32_bridge.so").path,
                "--standin",
                File(libraries, "libstandin.so").path,
                "--pacer",
                File(libraries, Games.PACER_FILE).path,
                "--work",
                work.path,
                *(gameBridgeCertificate?.let { arrayOf("--gamebridge-cert", it) } ?: emptyArray()),
                *(minimumTarget?.let { arrayOf("--min-target-sdk", it.toString()) } ?: emptyArray()),
            ).redirectErrorStream(true).start()
        process.inputStream.bufferedReader().forEachLine { line ->
            val (kind, text) = line.split(' ', limit = 2).let { it[0] to it.getOrElse(1) { "" } }
            when (kind) {
                "step" -> report(Progress(stepPercent[text] ?: 60, text))
                "missing" -> missing += text
                "error" -> error = text
            }
        }
        val code = process.waitFor()
        if (code != 0) return Attempt.Ended(Outcome.Failed(error ?: "The converter stopped (code $code)."))

        report(Progress(75, "Signing"))
        val pieces =
            if (isBundle) {
                unsigned
                    .listFiles { file ->
                        file.name.endsWith(".apk")
                    }!!
                    .sorted()
            } else {
                listOf(unsigned)
            }
        // Numbered names: piece names come from the bundle and shouldn't reach a shell.
        val signed =
            pieces.mapIndexed { index, piece ->
                File(work, "signed-$index.apk").also {
                    Signing.sign(context, piece, it)
                    piece.delete()
                }
            }

        report(Progress(88, "Installing"))
        when (val result = install(signed, game, replace, report)) {
            is InstallResult.Done -> {}

            is InstallResult.NeedsTarget -> {
                return Attempt.Refused(result.sdk)
            }

            is InstallResult.OtherCopy -> {
                return Attempt.Ended(Outcome.OtherCopy)
            }

            is InstallResult.Conflict -> {
                return Attempt.Ended(Outcome.Failed("Android didn't install it: ${result.message}"))
            }

            is InstallResult.Failed -> {
                return Attempt.Ended(Outcome.Failed(result.reason))
            }
        }
        val gameData = File(unsigned, "obb")
        if (gameData.isDirectory) {
            report(Progress(95, "Copying game data"))
            installer.copyGameData(gameData)?.let { return Attempt.Ended(Outcome.Failed(it)) }
        }
        // A separate data file found on the phone (Downloads and the like) goes where the game looks for it.
        val loose = game.looseData
        if (game.dataFile != null && loose != null && !game.dataInPlace) {
            report(Progress(95, "Copying game data"))
            installer.copyDataFile(loose, game.packageName)?.let { return Attempt.Ended(Outcome.Failed(it)) }
        }
        report(Progress(100, "Installed"))
        return Attempt.Ended(Outcome.Installed(missing))
    }

    /** Resolves `game`'s APK or bundle input, falling back to Android's installed APKs when no file is on storage. */
    private fun resolveInput(
        game: Game,
        work: File,
    ): Pair<File, Boolean>? {
        game.file?.let { return it to game.isBundle }
        val info =
            runCatching { context.packageManager.getApplicationInfo(game.packageName, 0) }.getOrNull()
                ?: return null
        val baseApk = File(info.sourceDir).takeIf { it.isFile } ?: return null
        val splits =
            info.splitSourceDirs
                .orEmpty()
                .map(::File)
                .filter { it.isFile }
        if (splits.isEmpty()) return baseApk to false
        val bundleFile = File(work, "installed.apks")
        val allPieces = listOf(baseApk) + splits
        ZipOutputStream(bundleFile.outputStream().buffered()).use { zip ->
            for (piece in allPieces) {
                val entry =
                    ZipEntry(piece.name).apply {
                        method = ZipEntry.STORED
                        size = piece.length()
                        compressedSize = piece.length()
                        crc = crc32Of(piece)
                    }
                zip.putNextEntry(entry)
                piece.inputStream().use { input -> input.copyTo(zip) }
                zip.closeEntry()
            }
        }
        return bundleFile to true
    }

    private fun crc32Of(file: File): Long {
        val checksum = CRC32()
        val buffer = ByteArray(64 * 1024)
        file.inputStream().use { input ->
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                checksum.update(buffer, 0, count)
            }
        }
        return checksum.value
    }

    /**
     * A bundle that already runs on this phone: its pieces (keeping their own signature) installed
     * together and its game data copied, the way the site's own installer app would.
     */
    private fun installAsIs(
        game: Game,
        work: File,
        replace: Boolean,
        report: (Progress) -> Unit,
    ): Outcome {
        report(Progress(0, "Unpacking"))
        val pieces = mutableListOf<File>()
        val gameData = File(work, "obb")
        ZipFile(game.file!!).use { zip ->
            val entries = zip.entries().toList().filter { !it.isDirectory }
            val apks = entries.filter { it.name.endsWith(".apk", ignoreCase = true) }
            // bundletool's .apks also holds whole-app copies for old phones next to the pieces.
            val hasSplits = apks.any { !it.name.startsWith("standalones/") }
            val chosen = apks.filter { !hasSplits || !it.name.startsWith("standalones/") }
            val data = entries.filter { it.name.startsWith("Android/obb/") }
            val total = (chosen + data).sumOf { it.size }.coerceAtLeast(1)
            var done = 0L

            fun copy(
                entry: java.util.zip.ZipEntry,
                to: File,
            ) {
                to.parentFile!!.mkdirs()
                zip.getInputStream(entry).use { input -> to.outputStream().use { input.copyTo(it) } }
                done += entry.size
                report(Progress((done * 80 / total).toInt(), "Unpacking"))
            }
            for ((index, entry) in chosen.withIndex()) {
                pieces += File(work, "piece-$index.apk").also { copy(entry, it) }
            }
            for (entry in data) {
                val relative = entry.name.removePrefix("Android/obb/")
                if (relative.split('/').any {
                        it.isEmpty() || it == ".."
                    }
                ) {
                    return Outcome.Failed("The bundle has a game data file with an unsafe path.")
                }
                copy(entry, File(gameData, relative))
            }
        }
        if (pieces.isEmpty()) return Outcome.Failed("The bundle has no APKs in it.")

        report(Progress(85, "Installing"))
        when (val result = install(pieces, game, replace, report)) {
            is InstallResult.Done -> {}

            // Its own signature can't survive a change, so it can't be raised the way a conversion is.
            is InstallResult.NeedsTarget -> {
                return Outcome.Failed(
                    "Android refuses this game: it is made for an Android version older than ${result.sdk}.",
                )
            }

            is InstallResult.OtherCopy -> {
                return Outcome.OtherCopy
            }

            is InstallResult.Conflict -> {
                return Outcome.Failed("Android didn't install it: ${result.message}")
            }

            is InstallResult.Failed -> {
                return Outcome.Failed(result.reason)
            }
        }
        if (gameData.isDirectory) {
            report(Progress(95, "Copying game data"))
            installer.copyGameData(gameData)?.let { return Outcome.Failed(it) }
        }
        val loose = game.looseData
        if (game.dataFile != null && loose != null && !game.dataInPlace) {
            report(Progress(95, "Copying game data"))
            installer.copyDataFile(loose, game.packageName)?.let { return Outcome.Failed(it) }
        }
        report(Progress(100, "Installed"))
        return Outcome.Installed(emptyList())
    }

    companion object {
        private const val PREFS = "converter"
        private const val OLDEST_TARGET = "oldest_target_sdk"
        private const val INSPECT_LIMIT_SECONDS = 120L

        /** Minimum targetSdkVersion this phone accepts, learned from earlier refusals (or null if unknown). */
        fun knownMinimumTarget(context: Context): Int? =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getInt(OLDEST_TARGET, 0).takeIf { it > 0 }

        /** Remembers the minimum targetSdkVersion Android demanded. */
        fun rememberMinimumTarget(
            context: Context,
            sdk: Int,
        ) {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            if (sdk > prefs.getInt(OLDEST_TARGET, 0)) prefs.edit().putInt(OLDEST_TARGET, sdk).apply()
        }

        /**
         * Raises the target Android version on backed-up converted APK piece(s) to at least `minimum`
         * and re-signs every piece with Game Bridge's key. Returns signed pieces on success, or an
         * error message if no piece's target could be raised.
         */
        fun raiseTarget(
            context: Context,
            pieces: List<File>,
            minimum: Int,
            work: File,
            isCancelled: () -> Boolean = { false },
        ): Pair<List<File>?, String?> {
            val converter = File(context.applicationInfo.nativeLibraryDir, "libapkconvert.so")
            val outputFolder =
                File(work, "raised-$minimum").apply {
                    deleteRecursively()
                    mkdirs()
                }
            var anyRaised = false
            var lastWarn: String? = null
            val signed = mutableListOf<File>()
            for ((index, piece) in pieces.withIndex()) {
                if (isCancelled()) {
                    outputFolder.deleteRecursively()
                    return null to null
                }
                val unsigned = File(outputFolder, "unsigned-$index.apk")
                val process =
                    ProcessBuilder(converter.path, "--raise-target", minimum.toString(), piece.path, unsigned.path)
                        .redirectErrorStream(true)
                        .start()
                var error: String? = null
                val code =
                    try {
                        process.inputStream.bufferedReader().forEachLine { line ->
                            val (kind, text) = line.split(' ', limit = 2).let { it[0] to it.getOrElse(1) { "" } }
                            when (kind) {
                                "raised" -> anyRaised = true
                                "warn" -> lastWarn = text
                                "error" -> error = text
                            }
                        }
                        process.waitFor()
                    } finally {
                        if (process.isAlive) process.destroyForcibly()
                    }
                if (code != 0) {
                    outputFolder.deleteRecursively()
                    return null to (error ?: "couldn't update the APK (code $code)")
                }
                if (isCancelled()) {
                    outputFolder.deleteRecursively()
                    return null to null
                }
                val target = File(outputFolder, "signed-$index.apk")
                Signing.sign(context, unsigned, target)
                unsigned.delete()
                signed += target
            }
            if (!anyRaised) {
                outputFolder.deleteRecursively()
                return null to (lastWarn ?: "this backup already targets Android $minimum or higher")
            }
            return signed to null
        }

        /**
         * apk-convert --inspect: its `kind` and `bits` lines (bits is 32, 64 or none; a bundle also
         * has `data yes|no`, whether it carries game data), and for a bundle its base APK copied to `base`. Empty when the file can't be read.
         */
        fun inspect(
            context: Context,
            file: File,
            base: File,
            work: File,
        ): Map<String, String> {
            val converter = File(context.applicationInfo.nativeLibraryDir, "libapkconvert.so")
            val output = File(work, "inspect.txt")
            val process =
                ProcessBuilder(converter.path, "--inspect", file.path, "--base", base.path, "--work", work.path)
                    .redirectErrorStream(true)
                    .redirectOutput(output)
                    .start()
            // It takes a second or two; one stuck on a strange file must not hold up the search forever.
            if (!process.waitFor(INSPECT_LIMIT_SECONDS, java.util.concurrent.TimeUnit.SECONDS)) {
                process.destroyForcibly()
                return emptyMap()
            }
            if (process.exitValue() != 0) return emptyMap()
            val lines = output.readLines().also { output.delete() }
            return lines
                .mapNotNull { line ->
                    line.split(' ', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] }
                }.toMap()
        }
    }
}
