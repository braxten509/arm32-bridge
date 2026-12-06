// Backs up the phone's games and iPhone saves to a folder the user picks, and keeps the backup's settings.
// Used by the backup panel (BackupSheet.kt), the restore dialog, AutoBackupJob.kt, Conversions.kt and MainActivity.kt.
// Uses BackupWriter.kt, BackupRestore.kt, BackupFolder.kt, BackupFingerprints.kt and BackupDownload.kt for the work.
// Main parts: SavedGame and RestoreState (what the screens show), then the Backups object (settings, state, backUp).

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

/** A game found in the backup folder. */
class SavedGame(
    val packageName: String,
    val label: String,
    val versionCode: Long,
    val versionName: String,
    val icon: Bitmap?,
    /** Bytes of everything saved for it (its APKs, data files and original files). */
    val size: Long,
    /** Its folder in the backup (a document in the picked folder's tree). */
    val folder: Uri,
    /** Its game data files (name to size). */
    val dataFiles: Map<String, Long>,
    /** For an iPhone game, when its saves were backed up (milliseconds); null for an Android game. */
    val savesFrom: Long? = null,
    /** For an iPhone game, its home folder name (files/ios/<name>). */
    val homeName: String? = null,
    /** For an iPhone game, where its game folder was when backed up. */
    val place: String? = null,
) {
    val isIphone get() = savesFrom != null

    /** Unique key for this backup in lists and maps (two iPhone games can share a bundle id, like IB1 and IB1 HD). */
    val key get() = if (isIphone) "ios:${homeName ?: folder}" else packageName

    /** This version is installed, converted, with all its game data files in place: nothing to restore. */
    fun inPlace(context: Context): Boolean {
        // Saves change as the game is played, so an iPhone game can always go back to its backup.
        if (isIphone) return false
        val installed =
            runCatching {
                context.packageManager
                    .getPackageInfo(
                        packageName,
                        PackageManager.PackageInfoFlags.of(0),
                    ).longVersionCode
            }.getOrNull()
        return installed == versionCode && Games.isConverted(context, packageName) &&
            dataFiles.all { (name, size) -> File(Games.obbFolder(packageName), name).length() == size }
    }

    /** True for an iPhone game whose game folder and saves are already on this phone. */
    fun iphoneOnPhone(context: Context): Boolean =
        isIphone && Backups.iphoneAppPresent(context, this) && Backups.iphoneSavesPresent(context, this)
}

/** How one game in a restore run stands. */
sealed class RestoreItemState {
    object Waiting : RestoreItemState()

    class Working(
        val detail: String,
        val percent: Int? = null,
    ) : RestoreItemState()

    object Done : RestoreItemState()

    class Failed(
        val reason: String,
    ) : RestoreItemState()

    object Stopped : RestoreItemState()
}

/** Process-wide state of a restore run (kept when the screen rebuilds or rotates). */
class RestoreState(
    /** Full backup list shown in the dialog, kept across rotation while a run is active. */
    val allGames: List<SavedGame>,
    /** Games chosen for this run, in order. */
    val games: List<SavedGame>,
    /** Index (0-based) of the game currently restoring, or games.size when finished. */
    val index: Int,
    /** Current game's label, progress line and last 0..100 copy percent. */
    val currentLabel: String,
    val currentDetail: String,
    val currentPercent: Int,
    /** Per-game status by SavedGame.key. */
    val items: Map<String, RestoreItemState>,
    /** True while the run is active. */
    val running: Boolean,
    /** Stop was tapped: ends after the current piece or install finishes. */
    val stopping: Boolean,
    /** Ended because the user tapped Stop. */
    val stopped: Boolean,
) {
    val overallFraction: Float
        get() =
            if (!running) {
                1f
            } else {
                ((index + currentPercent / 100f) / games.size.coerceAtLeast(1)).coerceIn(0f, 1f)
            }
}

/** How an automatic background backup run ended. */
enum class AutoBackupOutcome { Succeeded, UserCancelled, SystemStopped, Failed }

/** Thrown inside a backup or restore to unwind when the user (or Android) stops it. */
class BackupStopped : Exception("stopped")

/**
 * Backups in a folder picked with Android's folder picker.
 *
 * It works with any storage app that offers folders there (DAVx5's WebDAV mounts, Google Drive,
 * a USB drive). Inside it:
 *
 * - "Game Bridge/Games/" is a copy of the phone's Game Bridge folder (every game file: Android,
 *   iPhone, Originals), kept exactly the same: a file gone from the phone goes from the copy too.
 *   "Game Bridge/Games.txt" lists each file in it with its size and fingerprint (SHA-256). An SD
 *   card's or USB drive's Game Bridge folder goes to "Games on <drive id>" the same way.
 * - "Game Bridge/<package>/" holds an installed converted game's APKs (apk/), its game data files
 *   (obb/), its icon and info.txt, which is written last and lists every file with its size and
 *   fingerprint: a game whose files don't all match it is an unfinished backup.
 * - "Game Bridge/ios/<name>/" holds an iPhone game's saves (save/, its home folder without caches),
 *   its icon and info.txt the same way.
 *
 * A file is copied only when its fingerprint differs from the one the backup has; a file's
 * fingerprint is worked out again only when its size or modified time changed (saves: every time).
 * Backups from before the Game Bridge folder was copied also kept original files with each game
 * (original/, app/); those go once the folder's copy holds every file in them.
 *
 * Process-wide like Conversions, so a backup keeps going when the screen is rebuilt.
 */
object Backups {
    /** What is happening now ("Backing up Pirates · 45%"), or null when nothing runs. */
    var status by mutableStateOf<String?>(null)
        internal set

    /** While a backup runs: what is being copied, how far the whole backup is, and where it is ("Game 2 of 9"). */
    class Progress(
        val label: String,
        val percent: Int,
        val detail: String,
    )

    var progress by mutableStateOf<Progress?>(null)
        internal set

    /** The last finished run's problem, or null when it went well. */
    var problem by mutableStateOf<String?>(null)
        internal set

    /** The last run was stopped with Cancel: what it copied stays, and the next backup goes on from there. */
    var stopped by mutableStateOf(false)
        internal set

    /** Cancel was pressed: the backup ends after the piece it is copying. */
    var stopping by mutableStateOf(false)
        internal set

    @Volatile
    internal var cancelled = false

    @Volatile
    internal var automaticRun = false

    @Volatile
    internal var userCancelled = false

    /** State of the active or just-finished restore run, or null when idle. */
    var restoreState by mutableStateOf<RestoreState?>(null)
        internal set

    /** True while a restore run is in progress. */
    val restoring get() = restoreState?.running == true

    /** True if any game succeeded during the current restore dialog session. */
    var restoredAny by mutableStateOf(false)
        internal set

    /** True while the Restore games dialog is on screen, so automatic backups wait. */
    @Volatile
    var restoreDialogOpen = false

    /** True while an iPhone game's progress is being reset/undone, so automatic backups wait. */
    @Volatile
    var resetting = false

    @Volatile
    internal var restoreCancelled = false

    internal val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    internal const val PREFERENCES = "backups"
    internal const val FOLDER = "folder"
    internal const val FOLDER_NAME = "folder_name"
    internal const val LAST = "last"
    internal const val LAST_GAMES = "last_games"
    internal const val LAST_SIZE = "last_size"
    internal const val AUTO_ENABLED = "auto_enabled"
    internal const val AUTO_DAYS = "auto_days"
    internal const val AUTO_JOB_ID = 4201
    internal const val TOP = "Game Bridge"
    internal const val INFO = "info.txt"
    internal const val COPY = "Games"

    internal fun preferences(context: Context) = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

    /** The picked folder (a document tree), if any and still allowed. */
    fun folder(context: Context): Uri? {
        val uri = preferences(context).getString(FOLDER, null)?.let(Uri::parse) ?: return null
        return uri.takeIf {
            context.contentResolver.persistedUriPermissions.any { it.uri == uri && it.isWritePermission }
        }
    }

    /** Keeps the folder the picker returned, with lasting access to it. */
    fun setFolder(
        context: Context,
        tree: Uri,
    ) {
        context.contentResolver.takePersistableUriPermission(
            tree,
            Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
        )
        preferences(context)
            .edit()
            .putString(FOLDER, tree.toString())
            .remove(FOLDER_NAME)
            .apply()
        syncAutoBackup(context)
    }

    /** Whether automatic background backups are enabled (on by default). */
    fun autoEnabled(context: Context): Boolean = preferences(context).getBoolean(AUTO_ENABLED, true)

    /** How many days between automatic backups: 1 (Daily), 3 (Every 3 days), or 7 (Weekly). */
    fun autoDays(context: Context): Int = preferences(context).getInt(AUTO_DAYS, 1).takeIf { it in AUTO_INTERVALS } ?: 1

    val AUTO_INTERVALS = listOf(1, 3, 7)

    fun setAutoEnabled(
        context: Context,
        enabled: Boolean,
    ) {
        preferences(context).edit().putBoolean(AUTO_ENABLED, enabled).apply()
        syncAutoBackup(context)
    }

    fun setAutoDays(
        context: Context,
        days: Int,
    ) {
        val valid = days.takeIf { it in AUTO_INTERVALS } ?: 1
        preferences(context).edit().putInt(AUTO_DAYS, valid).apply()
        syncAutoBackup(context)
    }

    /** Schedules or cancels Android's periodic Wi-Fi backup job to match the saved settings and folder. */
    fun syncAutoBackup(context: Context) {
        val appContext = context.applicationContext
        val scheduler = appContext.getSystemService(JobScheduler::class.java) ?: return
        if (!autoEnabled(appContext) || folder(appContext) == null) {
            scheduler.cancel(AUTO_JOB_ID)
            return
        }
        val periodMs = autoDays(appContext) * 24L * 60L * 60L * 1000L
        val flexMs = (periodMs / 4).coerceAtMost(6L * 60L * 60L * 1000L)
        val existing = scheduler.getPendingJob(AUTO_JOB_ID)
        // Leave an already-matching job alone so opening the app doesn't push back its next run.
        if (existing != null &&
            existing.intervalMillis == periodMs &&
            existing.flexMillis == flexMs &&
            existing.isPersisted &&
            existing.isRequireBatteryNotLow &&
            !existing.isRequireCharging &&
            existing.requiredNetwork?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) == true
        ) {
            return
        }
        val job =
            JobInfo
                .Builder(AUTO_JOB_ID, ComponentName(appContext, AutoBackupJob::class.java))
                .setPeriodic(periodMs, flexMs)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_UNMETERED)
                .setRequiresBatteryNotLow(true)
                .setBackoffCriteria(30L * 60L * 1000L, JobInfo.BACKOFF_POLICY_EXPONENTIAL)
                .setPersisted(true)
                .build()
        scheduler.schedule(job)
    }

    /** Game Bridge's iPhone game screen runs in its own process (":ios"), alive while a game plays. */
    fun iphoneGameRunning(context: Context): Boolean =
        context
            .getSystemService(ActivityManager::class.java)
            ?.runningAppProcesses
            .orEmpty()
            .any { it.processName == "${context.packageName}:ios" }

    /** The folder's name from the last [folderName] call, read without asking the folder's app. */
    fun savedFolderName(context: Context): String? = preferences(context).getString(FOLDER_NAME, null)

    /**
     * The folder's app and name, like "RSAF › backups", and saves it for [savedFolderName].
     * Asks the folder's app, which can take many seconds for a cloud folder, so never call it on the main thread.
     */
    fun folderName(
        context: Context,
        tree: Uri,
    ): String {
        val app =
            context.packageManager
                .resolveContentProvider(tree.authority ?: "", PackageManager.ComponentInfoFlags.of(0))
                ?.applicationInfo
                ?.loadLabel(context.packageManager)
                ?.toString()
        val name =
            runCatching {
                displayName(
                    context,
                    DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree)),
                )
            }.getOrNull()
        val full = listOfNotNull(app, name).joinToString(" › ").ifEmpty { "the picked folder" }
        // Only a name the folder's app gave is kept, so a cloud folder that is offline doesn't replace a good one.
        if (name != null) preferences(context).edit().putString(FOLDER_NAME, full).apply()
        return full
    }

    /** When the last backup finished (milliseconds), or 0. */
    fun lastBackup(context: Context) = preferences(context).getLong(LAST, 0)

    /** How many games the last finished backup held, and its size in bytes (0 before the first). */
    fun lastGames(context: Context) = preferences(context).getInt(LAST_GAMES, 0)

    fun lastSize(context: Context) = preferences(context).getLong(LAST_SIZE, 0)

    /** Installed games Game Bridge converted, each with the original file it came from when it is on the phone. */
    fun convertedGames(
        context: Context,
        games: List<Game>,
    ): List<Pair<String, File?>> =
        context.packageManager
            .getInstalledApplications(PackageManager.ApplicationInfoFlags.of(0))
            .map { it.packageName }
            .filter { it != context.packageName && Games.isConverted(context, it) }
            .map { packageName ->
                packageName to
                    games
                        .firstOrNull {
                            it.packageName == packageName && it.file != null &&
                                it.action != Action.PlayIphone && it.action != Action.UnpackIphone
                        }?.file
            }.sortedBy { it.first }

    /** An unpacked iPhone game: its home folder name (files/ios/<name>, where its saves are), and its game folder when found. */
    class IphoneSave(
        val name: String,
        val label: String,
        val bundleId: String,
        val app: File?,
        val icon: Bitmap?,
    )

    /** iPhone games with saves on this phone, or found among `games` (each once, by home folder name). */
    fun iphoneGames(
        context: Context,
        games: List<Game>,
    ): List<IphoneSave> {
        val found =
            games
                .filter {
                    it.action == Action.PlayIphone && it.file != null
                }.associateBy { it.file!!.nameWithoutExtension }
        val saves =
            iosHomes(context)
                .listFiles()
                .orEmpty()
                .filter { it.isDirectory }
                .map { it.name }
        return (saves + found.keys).distinct().sorted().map { name ->
            val game = found[name]
            IphoneSave(name, game?.label ?: name, game?.packageName ?: name, game?.file, game?.icon)
        }
    }

    /** Where iPhone games keep their home folders (IosGameActivity gives each files/ios/<name>). */
    internal fun iosHomes(context: Context) = File(context.filesDir, "ios")

    /** A home folder's files worth keeping: Documents, Library without Library/Caches, and gamebridge-offline vaults. */
    internal fun saveFiles(home: File): List<File> =
        home
            .walkTopDown()
            .onFail { _, failure -> throw failure }
            .filter { it.isFile }
            .filter { file ->
                val path = file.relativeTo(home).invariantSeparatorsPath
                val isIosData =
                    (path.startsWith("Documents/") || path.startsWith("Library/")) &&
                        !path.startsWith("Library/Caches/")
                val isOfflineVault =
                    path.startsWith("gamebridge-offline/") && !path.endsWith(".tmp")
                isIosData || isOfflineVault
            }.toList()

    /** A drive's Game Bridge folder, and the name of its copy in the backup ("Games", "Games on 1A2B-3C4D"); its list of files is "<copy>.txt". */
    internal class Drive(
        val folder: File,
        val copy: String,
    ) {
        val index get() = "$copy.txt"
    }

    /** The phone's own storage, then each SD card or USB drive that is in (one taken out keeps its copy as it was). */
    internal fun drives(context: Context): List<Drive> {
        val phone = Environment.getExternalStorageDirectory()
        val others =
            context.getSystemService(StorageManager::class.java).storageVolumes.mapNotNull { volume ->
                val root = volume.directory?.takeIf { it != phone } ?: return@mapNotNull null
                volume.uuid?.let { Drive(File(root, Games.FOLDER), "$COPY on $it") }
            }
        return listOf(Drive(File(phone, Games.FOLDER), COPY)) + others
    }

    /** Ends a running backup after the piece it is copying (user pressed Cancel). */
    fun cancel() {
        if (status == null) return
        userCancelled = true
        cancelled = true
        stopping = true
    }

    /** Stops an automatic background backup when Android pauses the job (never cancels a manual backup). */
    internal fun stopAutomatic() {
        if (status == null || !automaticRun) return
        cancelled = true
        stopping = true
    }

    /** Backs up the Game Bridge folder, every converted game and every iPhone game's saves. Runs in the background; `status` follows it. */
    fun backUp(
        context: Context,
        games: List<Pair<String, File?>>,
        iphone: List<IphoneSave>,
        onDone: () -> Unit = {},
    ) {
        if (status != null || restoring || resetting || Conversions.moving || Conversions.unpacking) return
        val appContext = context.applicationContext
        status = "Getting ready…"
        problem = null
        stopped = false
        cancelled = false
        userCancelled = false
        automaticRun = false
        scope.launch {
            val result = withContext(Dispatchers.IO) { runCatching { backUpAll(appContext, games, iphone) } }
            val failure = result.exceptionOrNull()
            stopped = failure is BackupStopped
            problem =
                failure
                    ?.takeIf {
                        it !is BackupStopped
                    }?.let { "The backup stopped: ${it.message ?: it.javaClass.simpleName}" }
            result.getOrNull()?.let { (count, size) ->
                preferences(
                    appContext,
                ).edit()
                    .putLong(
                        LAST,
                        System.currentTimeMillis(),
                    ).putInt(LAST_GAMES, count)
                    .putLong(LAST_SIZE, size)
                    .apply()
            }
            progress = null
            stopping = false
            cancelled = false
            userCancelled = false
            status = null
            onDone()
        }
    }

    /** Starts an automatic background backup for [AutoBackupJob]. Returns true if started. */
    internal fun backUpAutomatic(
        context: Context,
        onFinished: (AutoBackupOutcome) -> Unit,
    ): Boolean {
        if (status != null || restoring || restoreDialogOpen || resetting || Conversions.moving ||
            Conversions.busy
        ) {
            return false
        }
        val appContext = context.applicationContext
        status = "Getting ready…"
        problem = null
        stopped = false
        cancelled = false
        userCancelled = false
        automaticRun = true
        scope.launch {
            val result =
                withContext(Dispatchers.IO) {
                    runCatching {
                        val found = Games.saved(appContext)?.games ?: Games.scan(appContext).games
                        backUpAll(appContext, convertedGames(appContext, found), iphoneGames(appContext, found))
                    }
                }
            val failure = result.exceptionOrNull()
            val wasUserCancel = userCancelled
            stopped = failure is BackupStopped
            problem =
                failure
                    ?.takeIf {
                        it !is BackupStopped
                    }?.let { "The backup stopped: ${it.message ?: it.javaClass.simpleName}" }
            result.getOrNull()?.let { (count, size) ->
                preferences(
                    appContext,
                ).edit()
                    .putLong(
                        LAST,
                        System.currentTimeMillis(),
                    ).putInt(LAST_GAMES, count)
                    .putLong(LAST_SIZE, size)
                    .apply()
            }
            val outcome =
                when {
                    failure == null -> AutoBackupOutcome.Succeeded
                    failure is BackupStopped && wasUserCancel -> AutoBackupOutcome.UserCancelled
                    failure is BackupStopped -> AutoBackupOutcome.SystemStopped
                    else -> AutoBackupOutcome.Failed
                }
            progress = null
            stopping = false
            cancelled = false
            userCancelled = false
            automaticRun = false
            status = null
            onFinished(outcome)
        }
        return true
    }
}
