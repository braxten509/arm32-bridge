// Restoring games and iPhone saves from a backup folder onto the phone.
// Used by Backups.kt's callers (the restore dialog) and Conversions.kt. Uses BackupFolder.kt and BackupDownload.kt.
// Main parts: restoreAll (every chosen game), restore (one Android game), restoreIphone, stopRestore.

package dev.braxten.gamebridge

import android.app.ActivityManager
import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Environment
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.braxten.gamebridge.Backups.Drive
import dev.braxten.gamebridge.Backups.IphoneSave
import dev.braxten.gamebridge.Backups.Progress
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.security.MessageDigest
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import java.util.zip.Deflater
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream

/** Stops a running restore after the current piece or Android install prompt finishes. */
fun Backups.stopRestore() {
    val current = restoreState ?: return
    if (!current.running || current.stopping) return
    restoreCancelled = true
    restoreState =
        RestoreState(
            current.allGames,
            current.games,
            current.index,
            current.currentLabel,
            current.currentDetail,
            current.currentPercent,
            current.items,
            running = true,
            stopping = true,
            stopped = false,
        )
}

/** Clears finished restore status when the Restore window closes. */
fun Backups.clearRestore() {
    if (restoring) return
    restoreState = null
    restoredAny = false
}

/**
 * Restores `games` one after another in order, keeping going if one fails (or its Android
 * install prompt is cancelled) and stopping cleanly when [stopRestore] is called.
 */
fun Backups.restoreAll(
    context: Context,
    allGames: List<SavedGame>,
    games: List<SavedGame>,
) {
    if (games.isEmpty() || status != null || restoring || resetting || Conversions.busy) return
    val appContext = context.applicationContext
    restoreCancelled = false
    val items =
        LinkedHashMap<String, RestoreItemState>().apply {
            for (game in games) put(game.key, RestoreItemState.Waiting)
        }
    restoreState =
        RestoreState(
            allGames = allGames,
            games = games,
            index = 0,
            currentLabel = games.first().label,
            currentDetail = "Starting…",
            currentPercent = 0,
            items = HashMap(items),
            running = true,
            stopping = false,
            stopped = false,
        )
    scope.launch {
        withContext(Dispatchers.IO) {
            var stopped = false
            try {
                for ((index, game) in games.withIndex()) {
                    if (restoreCancelled) {
                        stopped = true
                        items[game.key] = RestoreItemState.Stopped
                        continue
                    }
                    var lastPercent = 0
                    items[game.key] = RestoreItemState.Working("Starting…", 0)
                    val startSnapshot = HashMap(items)
                    scope.launch {
                        restoreState =
                            RestoreState(
                                allGames,
                                games,
                                index,
                                game.label,
                                "Starting…",
                                0,
                                startSnapshot,
                                running = true,
                                stopping = restoreCancelled,
                                stopped = false,
                            )
                    }
                    val outcome =
                        try {
                            restore(appContext, game, isCancelled = { restoreCancelled }) { text, percent ->
                                if (percent != null && percent > lastPercent) lastPercent = percent
                                val shownPercent = lastPercent
                                items[game.key] = RestoreItemState.Working(text, shownPercent)
                                val snap = HashMap(items)
                                scope.launch {
                                    restoreState =
                                        RestoreState(
                                            allGames,
                                            games,
                                            index,
                                            game.label,
                                            text,
                                            shownPercent,
                                            snap,
                                            running = true,
                                            stopping = restoreCancelled,
                                            stopped = false,
                                        )
                                }
                            }
                        } catch (_: BackupStopped) {
                            stopped = true
                            items[game.key] = RestoreItemState.Stopped
                            continue
                        } catch (failure: Exception) {
                            "Couldn't restore ${game.label}: ${failure.message ?: failure.javaClass.simpleName}"
                        }
                    if (outcome == null) {
                        items[game.key] = RestoreItemState.Done
                        scope.launch { restoredAny = true }
                    } else if (restoreCancelled && outcome == "The install was cancelled.") {
                        stopped = true
                        items[game.key] = RestoreItemState.Stopped
                    } else {
                        items[game.key] = RestoreItemState.Failed(outcome)
                    }
                }
            } finally {
                val finalItems = HashMap(items)
                val wasStopped = stopped || restoreCancelled
                scope.launch {
                    restoreCancelled = false
                    restoreState =
                        RestoreState(
                            allGames,
                            games,
                            games.size,
                            "",
                            "",
                            100,
                            finalItems,
                            running = false,
                            stopping = false,
                            stopped = wasStopped,
                        )
                }
            }
        }
    }
}

/** Installs a saved game, puts its data files back and its original file in the Game Bridge folder (if not there). Null on success, else a plain reason. */
fun Backups.restore(
    context: Context,
    game: SavedGame,
    isCancelled: () -> Boolean = { false },
    onProgress: (String, Int?) -> Unit,
): String? {
    val tree = folder(context) ?: return "Pick the backup folder again."
    if (game.isIphone) return restoreIphone(context, tree, game, isCancelled, onProgress)
    val work =
        File(context.cacheDir, "restore").apply {
            deleteRecursively()
            mkdirs()
        }
    try {
        if (isCancelled()) throw BackupStopped()
        val info = readInfo(context, tree, game.folder) ?: return "The backup of ${game.label} is incomplete."
        val files = info.files
        if (!files.keys.all(::safe)) return "The backup of ${game.label} is damaged."
        val top = find(context, tree, root(tree), TOP) ?: return "The backup of ${game.label} is incomplete."
        // Its original file from the Game Bridge folder's copy, when it is no longer on the phone.
        val original =
            info.original?.let(::File)?.takeIf { !it.isFile }?.let { file ->
                inCopy(context, tree, top, file)?.let {
                    file to
                        it
                }
            }
        val fetch =
            Fetch(
                context,
                files.values.sum() + (
                    original?.second?.files?.values?.sumOf {
                        it.first
                    } ?: 0
                ),
                isCancelled = isCancelled,
                onProgress = onProgress,
            )

        fun copy(
            path: String,
            target: File,
        ) {
            val source =
                find(context, tree, game.folder, path)
                    ?: throw IllegalStateException("$path is missing from the backup")
            fetch.copy(source, target, files.getValue(path), info.hashes[path])
        }
        val installed =
            runCatching {
                context.packageManager
                    .getPackageInfo(
                        game.packageName,
                        PackageManager.PackageInfoFlags.of(0),
                    ).longVersionCode
            }.getOrNull()
        // This version already installed (only its data was missing): no need to install it again.
        if (installed != game.versionCode || !Games.isConverted(context, game.packageName)) {
            val apks = files.keys.filter { it.startsWith("apk/") }.sortedBy { if (it == "apk/base.apk") "" else it }
            val apkDocs = if (apks.size > 1) documents(context, tree, game.folder, "", isCancelled) else null
            val pieces = apks.map { path -> File(work, path) }
            if (apkDocs != null) {
                val jobs =
                    apks.mapIndexed { i, path ->
                        val source =
                            apkDocs[path] ?: throw IllegalStateException("$path is missing from the backup")
                        CopyJob(source, pieces[i], files.getValue(path), info.hashes[path])
                    }
                fetch.copyAll(jobs)
            } else {
                apks.forEachIndexed { i, path -> copy(path, pieces[i]) }
            }
            if (isCancelled()) throw BackupStopped()
            // Raise targetSdkVersion up front when this phone's minimum is already known and the backup is older.
            var toInstall = pieces
            var raisedTo: Int? = null
            val known = Converter.knownMinimumTarget(context)
            if (known != null) {
                val backupTarget =
                    pieces.firstNotNullOfOrNull { piece ->
                        runCatching {
                            context.packageManager
                                .getPackageArchiveInfo(
                                    piece.path,
                                    PackageManager.PackageInfoFlags.of(0),
                                )?.applicationInfo
                                ?.targetSdkVersion
                        }.getOrNull()?.takeIf { it > 0 }
                    }
                if (backupTarget != null && backupTarget < known) {
                    onProgress("Updating for this Android…", null)
                    val (updated, _) = Converter.raiseTarget(context, pieces, known, work, isCancelled)
                    if (isCancelled()) throw BackupStopped()
                    if (updated != null) {
                        toInstall = updated
                        raisedTo = known
                    }
                }
            }
            if (isCancelled()) throw BackupStopped()
            onProgress("Installing…", null)
            var result = Installer(context).install(toInstall)
            if (result is InstallResult.NeedsTarget && (raisedTo == null || result.sdk > raisedTo)) {
                Converter.rememberMinimumTarget(context, result.sdk)
                if (toInstall !== pieces) {
                    toInstall.forEach(File::delete)
                    toInstall = pieces
                }
                if (isCancelled()) throw BackupStopped()
                onProgress("Updating for this Android…", null)
                val (updated, why) = Converter.raiseTarget(context, pieces, result.sdk, work, isCancelled)
                if (isCancelled()) throw BackupStopped()
                if (updated ==
                    null
                ) {
                    return "Android refused this backup of ${game.label}: ${why ?: "it is made for an older Android."}"
                }
                onProgress("Installing…", null)
                toInstall = updated
                result = Installer(context).install(toInstall)
            }
            when (result) {
                is InstallResult.Done -> {}

                is InstallResult.OtherCopy, is InstallResult.Conflict -> {
                    return "Another copy of ${game.label} is installed. " +
                        "Remove it first (press and hold its card), then restore."
                }

                is InstallResult.NeedsTarget -> {
                    return "Android refused this backup of ${game.label}: it is made for an older Android."
                }

                is InstallResult.Failed -> {
                    return result.reason
                }
            }
            pieces.forEach(File::delete)
            if (toInstall !== pieces) toInstall.forEach(File::delete)
        } else {
            fetch.add(files.filterKeys { it.startsWith("apk/") }.values.sum())
        }
        for (path in files.keys.filter { it.startsWith("obb/") }) {
            if (isCancelled()) throw BackupStopped()
            val target = File(Games.obbFolder(game.packageName), path.removePrefix("obb/"))
            val size = files.getValue(path)
            // One there at the same size is checked by its fingerprint when the backup has one.
            val same =
                target.isFile && target.length() == size &&
                    info.hashes[path].let { hash ->
                        hash == null ||
                            hex(
                                MessageDigest.getInstance("SHA-256").also { digest ->
                                    target.inputStream().use { pump(it, null, digest, stop = isCancelled) {} }
                                },
                            ) ==
                            hash
                    }
            if (same) fetch.add(size) else fetch.place(target) { copy(path, it) }
        }
        val offlineVaultPath = "offline/vault.bin"
        if (files.containsKey(offlineVaultPath)) {
            if (isCancelled()) throw BackupStopped()
            onProgress("Restoring offline data…", null)
            val source =
                find(context, tree, game.folder, offlineVaultPath)
                    ?: throw IllegalStateException("$offlineVaultPath is missing from the backup")
            OfflineBridge.importAndroidVaultFromDocument(
                context,
                game.packageName,
                source,
                info.hashes[offlineVaultPath],
            ) { bytes -> fetch.add(bytes) }
        }
        original?.let { (_, copy) ->
            if (isCancelled()) throw BackupStopped()
            val target = copy.target
            val (size, hash) = copy.files.getValue("")
            target.parentFile!!.mkdirs()
            fetch.place(target) { fetch.copy(copy.document, it, size, hash) }
        }
        // A backup from before the Game Bridge folder was copied keeps the original file with the game.
        // Not when the game's original file is on the phone again (put back above, or never gone).
        val placed = info.original?.let(::File)?.takeIf { it.isFile }
        for (path in files.keys.filter { it.startsWith("original/") }) {
            if (isCancelled()) throw BackupStopped()
            val target = File(Games.androidFolder(), path.removePrefix("original/"))
            val size = files.getValue(path)
            if ((target.isFile && target.length() == size) || placed?.name == target.name) {
                fetch.add(size)
                continue
            }
            target.parentFile!!.mkdirs()
            fetch.place(target) { copy(path, it) }
        }
        return null
    } catch (stopped: BackupStopped) {
        throw stopped
    } catch (failure: Exception) {
        return "Couldn't restore ${game.label}: ${failure.message}"
    } finally {
        work.deleteRecursively()
    }
}

/**
 * Puts an iPhone game's saves back as they were backed up (the game is closed first), and its
 * game folder in the Game Bridge folder when it's no longer on the phone. The saves it replaces
 * are kept in files/ios-replaced/<name> until the next restore of that game.
 */
internal fun Backups.restoreIphone(
    context: Context,
    tree: Uri,
    game: SavedGame,
    isCancelled: () -> Boolean,
    onProgress: (String, Int?) -> Unit,
): String? {
    val name = game.homeName ?: return "The backup of ${game.label} is incomplete."
    if (name.isEmpty() || '/' in name || name == "." ||
        name == ".."
    ) {
        return "The backup of ${game.label} is damaged."
    }
    val homes = iosHomes(context)
    val staging = File(homes, "$name.restoring").apply { deleteRecursively() }
    try {
        if (isCancelled()) throw BackupStopped()
        val info = readInfo(context, tree, game.folder) ?: return "The backup of ${game.label} is incomplete."
        val files = info.files
        if (!files.keys.all(::safe)) return "The backup of ${game.label} is damaged."
        val top = find(context, tree, root(tree), TOP) ?: return "The backup of ${game.label} is incomplete."
        // Where Game Bridge moved it since, when it did.
        val placed = game.place?.let { Games.current(context, File(it)) }
        val folderName = placed?.name?.takeIf { it != "." && it != ".." } ?: "$name.app"
        val there = iphoneAppPresent(context, game)
        // The game folder comes back only when it isn't on the phone any more: from the Game Bridge
        // folder's copy, or for a backup from before that, the copy kept with the game (app/).
        val fromCopy = if (there || placed == null) null else inCopy(context, tree, top, placed)
        val appTarget =
            when {
                there -> null
                fromCopy != null -> fromCopy.target
                files.keys.any { it.startsWith("app/") } -> File(Games.iphoneFolder(), folderName)
                else -> null
            }
        val wanted =
            files.filterKeys {
                it.startsWith("save/") ||
                    (appTarget != null && fromCopy == null && it.startsWith("app/"))
            }
        val totalFiles = wanted.size + (fromCopy?.files?.size ?: 0)
        val fetch =
            Fetch(
                context,
                wanted.values.sum() + (
                    fromCopy?.files?.values?.sumOf {
                        it.first
                    } ?: 0
                ),
                totalFiles,
                isCancelled,
                onProgress,
            )
        // Every file's document, found in one pass (a game folder has hundreds).
        val documents = documents(context, tree, game.folder, "", isCancelled)

        fun job(
            path: String,
            target: File,
        ): CopyJob {
            val source = documents[path] ?: throw IllegalStateException("$path is missing from the backup")
            return CopyJob(source, target, files.getValue(path), info.hashes[path])
        }
        // Copied beside the game's home folder first, so a stopped copy leaves the current saves alone.
        fetch.copyAll(
            wanted.keys.filter { it.startsWith("save/") }.map { path ->
                job(path, File(staging, path.removePrefix("save/")))
            },
        )
        staging.mkdirs()
        if (appTarget != null) {
            appTarget.parentFile!!.mkdirs()
            fetch.place(appTarget) { partial ->
                if (fromCopy != null && fromCopy.archive) {
                    val (size, hash) = fromCopy.files.getValue("")
                    fetch.extractZip(fromCopy.document, partial, size, hash)
                } else if (fromCopy != null) {
                    val copyDocuments = documents(context, tree, fromCopy.document, "", isCancelled)
                    val jobs =
                        fromCopy.files.map { (path, entry) ->
                            val source =
                                copyDocuments[path]
                                    ?: throw IllegalStateException("$path is missing from the backup")
                            CopyJob(source, File(partial, path), entry.first, entry.second)
                        }
                    fetch.copyAll(jobs)
                } else {
                    fetch.copyAll(
                        wanted.keys.filter { it.startsWith("app/") }.map { path ->
                            job(path, File(partial, path.removePrefix("app/")))
                        },
                    )
                }
            }
        }
        // A backup made before the game was ever played has no saves: the current ones stay.
        if (wanted.keys.none { it.startsWith("save/") }) return null
        if (isCancelled()) throw BackupStopped()
        onProgress("Closing the game…", null)
        closeIphoneGame(context)
        val home = File(homes, name)
        val replaced =
            File(File(context.filesDir, "ios-replaced"), name).apply {
                deleteRecursively()
                parentFile!!.mkdirs()
            }
        if (home.exists() &&
            !home.renameTo(replaced)
        ) {
            return "Couldn't restore ${game.label}: its current saves couldn't be moved aside."
        }
        if (!staging.renameTo(home)) {
            replaced.renameTo(home)
            return "Couldn't restore ${game.label}: its saves couldn't be put in place."
        }
        return null
    } catch (stopped: BackupStopped) {
        throw stopped
    } catch (failure: Exception) {
        return "Couldn't restore ${game.label}: ${failure.message}"
    } finally {
        staging.deleteRecursively()
    }
}

/** Stops the iPhone game screen's process (it runs apart from Game Bridge), so no game writes its saves during a restore. */
fun Backups.closeIphoneGame(context: Context) {
    val processes = context.getSystemService(android.app.ActivityManager::class.java)?.runningAppProcesses.orEmpty()
    val game = processes.firstOrNull { it.processName == "${context.packageName}:ios" } ?: return
    android.os.Process.killProcess(game.pid)
    // Gone before its home folder is swapped.
    val until = System.currentTimeMillis() + 3000
    while (File("/proc/${game.pid}").exists() && System.currentTimeMillis() < until) Thread.sleep(50)
}

// Documents in the picked folder's tree.
