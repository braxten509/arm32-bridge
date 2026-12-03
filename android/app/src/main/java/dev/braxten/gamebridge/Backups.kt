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
        val installed = runCatching {
            context.packageManager.getPackageInfo(packageName, PackageManager.PackageInfoFlags.of(0)).longVersionCode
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
    class Working(val detail: String, val percent: Int? = null) : RestoreItemState()
    object Done : RestoreItemState()
    class Failed(val reason: String) : RestoreItemState()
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
        get() = if (!running) 1f
        else ((index + currentPercent / 100f) / games.size.coerceAtLeast(1)).coerceIn(0f, 1f)
}

/** How an automatic background backup run ended. */
enum class AutoBackupOutcome { Succeeded, UserCancelled, SystemStopped, Failed }

/**
 * Backups in a folder picked with Android's folder picker, so it works with any storage app that
 * offers folders there (DAVx5's WebDAV mounts, Google Drive, a USB drive). Inside it:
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
        private set

    /** While a backup runs: what is being copied, how far the whole backup is, and where it is ("Game 2 of 9"). */
    class Progress(val label: String, val percent: Int, val detail: String)
    var progress by mutableStateOf<Progress?>(null)
        private set

    /** The last finished run's problem, or null when it went well. */
    var problem by mutableStateOf<String?>(null)
        private set

    /** The last run was stopped with Cancel: what it copied stays, and the next backup goes on from there. */
    var stopped by mutableStateOf(false)
        private set

    /** Cancel was pressed: the backup ends after the piece it is copying. */
    var stopping by mutableStateOf(false)
        private set

    @Volatile
    private var cancelled = false

    @Volatile
    private var automaticRun = false

    @Volatile
    private var userCancelled = false

    /** State of the active or just-finished restore run, or null when idle. */
    var restoreState by mutableStateOf<RestoreState?>(null)
        private set

    /** True while a restore run is in progress. */
    val restoring get() = restoreState?.running == true

    /** True if any game succeeded during the current restore dialog session. */
    var restoredAny by mutableStateOf(false)
        private set

    /** True while the Restore games dialog is on screen, so automatic backups wait. */
    @Volatile
    var restoreDialogOpen = false

    /** True while an iPhone game's progress is being reset/undone, so automatic backups wait. */
    @Volatile
    var resetting = false

    @Volatile
    private var restoreCancelled = false

    private class Stopped : Exception("stopped")

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private const val PREFERENCES = "backups"
    private const val FOLDER = "folder"
    private const val FOLDER_NAME = "folder_name"
    private const val LAST = "last"
    private const val LAST_GAMES = "last_games"
    private const val LAST_SIZE = "last_size"
    private const val AUTO_ENABLED = "auto_enabled"
    private const val AUTO_DAYS = "auto_days"
    private const val AUTO_JOB_ID = 4201
    private const val TOP = "Game Bridge"
    private const val INFO = "info.txt"
    private const val COPY = "Games"

    private fun preferences(context: Context) = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

    /** The picked folder (a document tree), if any and still allowed. */
    fun folder(context: Context): Uri? {
        val uri = preferences(context).getString(FOLDER, null)?.let(Uri::parse) ?: return null
        return uri.takeIf { context.contentResolver.persistedUriPermissions.any { it.uri == uri && it.isWritePermission } }
    }

    /** Keeps the folder the picker returned, with lasting access to it. */
    fun setFolder(context: Context, tree: Uri) {
        context.contentResolver.takePersistableUriPermission(tree, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        preferences(context).edit().putString(FOLDER, tree.toString()).remove(FOLDER_NAME).apply()
        syncAutoBackup(context)
    }

    /** Whether automatic background backups are enabled (on by default). */
    fun autoEnabled(context: Context): Boolean = preferences(context).getBoolean(AUTO_ENABLED, true)

    /** How many days between automatic backups: 1 (Daily), 3 (Every 3 days), or 7 (Weekly). */
    fun autoDays(context: Context): Int = preferences(context).getInt(AUTO_DAYS, 1).takeIf { it in AUTO_INTERVALS } ?: 1

    val AUTO_INTERVALS = listOf(1, 3, 7)

    fun setAutoEnabled(context: Context, enabled: Boolean) {
        preferences(context).edit().putBoolean(AUTO_ENABLED, enabled).apply()
        syncAutoBackup(context)
    }

    fun setAutoDays(context: Context, days: Int) {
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
        val job = JobInfo.Builder(AUTO_JOB_ID, ComponentName(appContext, AutoBackupJob::class.java))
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
        context.getSystemService(ActivityManager::class.java)?.runningAppProcesses.orEmpty()
            .any { it.processName == "${context.packageName}:ios" }

    /** The folder's name from the last [folderName] call, read without asking the folder's app. */
    fun savedFolderName(context: Context): String? = preferences(context).getString(FOLDER_NAME, null)

    /**
     * The folder's app and name, like "RSAF › backups", and saves it for [savedFolderName].
     * Asks the folder's app, which can take many seconds for a cloud folder, so never call it on the main thread.
     */
    fun folderName(context: Context, tree: Uri): String {
        val app = context.packageManager.resolveContentProvider(tree.authority ?: "", PackageManager.ComponentInfoFlags.of(0))
            ?.applicationInfo?.loadLabel(context.packageManager)?.toString()
        val name = runCatching { displayName(context, DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))) }.getOrNull()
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
    fun convertedGames(context: Context, games: List<Game>): List<Pair<String, File?>> =
        context.packageManager.getInstalledApplications(PackageManager.ApplicationInfoFlags.of(0))
            .map { it.packageName }
            .filter { it != context.packageName && Games.isConverted(context, it) }
            .map { packageName ->
                packageName to games.firstOrNull {
                    it.packageName == packageName && it.file != null &&
                        it.action != Action.PlayIphone && it.action != Action.UnpackIphone
                }?.file
            }
            .sortedBy { it.first }

    /** An unpacked iPhone game: its home folder name (files/ios/<name>, where its saves are), and its game folder when found. */
    class IphoneSave(val name: String, val label: String, val bundleId: String, val app: File?, val icon: Bitmap?)

    /** iPhone games with saves on this phone, or found among `games` (each once, by home folder name). */
    fun iphoneGames(context: Context, games: List<Game>): List<IphoneSave> {
        val found = games.filter { it.action == Action.PlayIphone && it.file != null }.associateBy { it.file!!.nameWithoutExtension }
        val saves = iosHomes(context).listFiles().orEmpty().filter { it.isDirectory }.map { it.name }
        return (saves + found.keys).distinct().sorted().map { name ->
            val game = found[name]
            IphoneSave(name, game?.label ?: name, game?.packageName ?: name, game?.file, game?.icon)
        }
    }

    /** Where iPhone games keep their home folders (IosGameActivity gives each files/ios/<name>). */
    private fun iosHomes(context: Context) = File(context.filesDir, "ios")

    /** A home folder's files worth keeping: Documents and Library without Library/Caches, as iOS backs up (tmp and our run log stay out). */
    private fun saveFiles(home: File): List<File> =
        home.walkTopDown().onFail { _, failure -> throw failure }.filter { it.isFile }.filter { file ->
            val path = file.relativeTo(home).invariantSeparatorsPath
            (path.startsWith("Documents/") || path.startsWith("Library/")) && !path.startsWith("Library/Caches/")
        }.toList()

    /** A drive's Game Bridge folder, and the name of its copy in the backup ("Games", "Games on 1A2B-3C4D"); its list of files is "<copy>.txt". */
    private class Drive(val folder: File, val copy: String) {
        val index get() = "$copy.txt"
    }

    /** The phone's own storage, then each SD card or USB drive that is in (one taken out keeps its copy as it was). */
    private fun drives(context: Context): List<Drive> {
        val phone = Environment.getExternalStorageDirectory()
        val others = context.getSystemService(StorageManager::class.java).storageVolumes.mapNotNull { volume ->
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
    fun backUp(context: Context, games: List<Pair<String, File?>>, iphone: List<IphoneSave>, onDone: () -> Unit = {}) {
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
            stopped = failure is Stopped
            problem = failure?.takeIf { it !is Stopped }?.let { "The backup stopped: ${it.message ?: it.javaClass.simpleName}" }
            result.getOrNull()?.let { (count, size) ->
                preferences(appContext).edit().putLong(LAST, System.currentTimeMillis()).putInt(LAST_GAMES, count).putLong(LAST_SIZE, size).apply()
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
    internal fun backUpAutomatic(context: Context, onFinished: (AutoBackupOutcome) -> Unit): Boolean {
        if (status != null || restoring || restoreDialogOpen || resetting || Conversions.moving || Conversions.busy) return false
        val appContext = context.applicationContext
        status = "Getting ready…"
        problem = null
        stopped = false
        cancelled = false
        userCancelled = false
        automaticRun = true
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    val found = Games.saved(appContext)?.games ?: Games.scan(appContext).games
                    backUpAll(appContext, convertedGames(appContext, found), iphoneGames(appContext, found))
                }
            }
            val failure = result.exceptionOrNull()
            val wasUserCancel = userCancelled
            stopped = failure is Stopped
            problem = failure?.takeIf { it !is Stopped }?.let { "The backup stopped: ${it.message ?: it.javaClass.simpleName}" }
            result.getOrNull()?.let { (count, size) ->
                preferences(appContext).edit().putLong(LAST, System.currentTimeMillis()).putInt(LAST_GAMES, count).putLong(LAST_SIZE, size).apply()
            }
            val outcome = when {
                failure == null -> AutoBackupOutcome.Succeeded
                failure is Stopped && wasUserCancel -> AutoBackupOutcome.UserCancelled
                failure is Stopped -> AutoBackupOutcome.SystemStopped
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

    /** One file to save: its name in the game's folder and the file. `fresh`: its fingerprint is always worked out again (saves can change keeping their size and time). */
    private class Item(val path: String, val file: File, val fresh: Boolean = false) {
        val size = file.length()
    }

    /** One game's backup: its folder below "Game Bridge", the lines that start its info.txt, its files, and where its game folder or original file is. */
    private class Plan(val folder: String, val label: String, val header: List<String>, val items: List<Item>, val place: File?, val icon: () -> Bitmap?)

    /** A game backed up in this run: its folder, header, and the files its info.txt lists (size and fingerprint; old copies have no fingerprint). */
    private class Saved(val folder: Uri, val plan: Plan, val files: Map<String, Long>, val hashes: Map<String, String>)

    /** Files of backups from before the Game Bridge folder was copied: Android games' original files and iPhone game folders. */
    private fun isOldCopy(path: String) = path.startsWith("original/") || path.startsWith("app/")

    private fun hex(digest: MessageDigest) = digest.digest().joinToString("") { "%02x".format(it) }

    /** Copies `input` to `output` (or only reads it, for null), feeding `digest`; stops between pieces when `stop` turns true. Returns the bytes read. */
    private fun pump(input: InputStream, output: OutputStream?, digest: MessageDigest, stop: () -> Boolean = { cancelled }, counted: (Long) -> Unit): Long {
        val buffer = ByteArray(1 shl 20)
        var total = 0L
        while (true) {
            if (stop()) throw Stopped()
            val count = input.read(buffer)
            if (count < 0) break
            output?.write(buffer, 0, count)
            digest.update(buffer, 0, count)
            total += count
            counted(count.toLong())
        }
        return total
    }

    /**
     * Each file's fingerprint from the last time it was read, with its size and modified time then:
     * while both stay the same, the file isn't read again. Kept in the app's own files.
     */
    private class Fingerprints(private val file: File) {
        private class Known(val size: Long, val modified: Long, val hash: String)

        private val known = HashMap<String, Known>()

        init {
            runCatching {
                file.readLines().forEach { line ->
                    val parts = line.split(' ', limit = 4)
                    val size = parts.getOrNull(0)?.toLongOrNull()
                    val modified = parts.getOrNull(1)?.toLongOrNull()
                    if (parts.size == 4 && size != null && modified != null) known[parts[3]] = Known(size, modified, parts[2])
                }
            }
        }

        fun cached(source: File): String? = known[source.path]?.takeIf { it.size == source.length() && it.modified == source.lastModified() }?.hash

        /** Remembers what was read from `source`, when it didn't change while being read. */
        fun learn(source: File, size: Long, modified: Long, read: Long, hash: String) {
            if (read == size && source.length() == size && source.lastModified() == modified) known[source.path] = Known(size, modified, hash)
        }

        /** Saved for the next backup, without files no longer there. */
        fun save() {
            val text = buildString {
                known.filterKeys { File(it).isFile }.forEach { (path, entry) -> appendLine("${entry.size} ${entry.modified} ${entry.hash} $path") }
            }
            val partial = File(file.parentFile, "${file.name}.part")
            partial.writeText(text)
            partial.renameTo(file)
        }
    }

    /** `source`'s fingerprint: the remembered one while its size and time are the same (not for `fresh` files), else read now. */
    private fun fingerprint(source: File, fresh: Boolean, fingerprints: Fingerprints): String {
        if (!fresh) fingerprints.cached(source)?.let { return it }
        val size = source.length()
        val modified = source.lastModified()
        val digest = MessageDigest.getInstance("SHA-256")
        val read = source.inputStream().use { pump(it, null, digest) {} }
        return hex(digest).also { if (!fresh) fingerprints.learn(source, size, modified, read, it) }
    }

    /** One entry in a drive's Game Bridge folder: either a single file or an iPhone .app folder stored as one .zip archive. */
    private sealed class LocalEntry {
        abstract val size: Long
        class Single(val file: File) : LocalEntry() {
            override val size = file.length()
        }
        class Bundle(val files: Map<String, File>) : LocalEntry() {
            override val size = files.values.sumOf { it.length() }
        }
    }

    /** Every file in `folder` (plain flat map, used inside an iPhone .app bundle). */
    private fun walkFiles(folder: File, prefix: String, into: MutableMap<String, File>) {
        val entries = folder.listFiles() ?: throw IllegalStateException("couldn't read ${folder.path}")
        for (entry in entries) {
            if (entry.isDirectory) walkFiles(entry, "$prefix${entry.name}/", into) else into["$prefix${entry.name}"] = entry
        }
    }

    /**
     * Every entry in a drive's Game Bridge folder. Real iPhone `.app` folders (containing Info.plist)
     * are grouped into a single `<name>.app.zip` archive so cloud backups and restores use one fast
     * transfer instead of hundreds of tiny requests.
     */
    private fun walk(folder: File, prefix: String, into: MutableMap<String, LocalEntry>) {
        val entries = folder.listFiles() ?: throw IllegalStateException("couldn't read ${folder.path}")
        for (entry in entries) {
            if (entry.isDirectory && entry.name.startsWith('.') && ".unpack-" in entry.name) continue
            if (entry.isDirectory) {
                val zipName = "${entry.name}.zip"
                if (entry.name.endsWith(".app") && File(entry, "Info.plist").isFile && !File(folder, zipName).exists()) {
                    val nested = HashMap<String, File>().also { walkFiles(entry, "", it) }
                    if (nested.isNotEmpty()) {
                        into["$prefix$zipName"] = LocalEntry.Bundle(nested)
                        continue
                    }
                }
                walk(entry, "$prefix${entry.name}/", into)
            } else {
                into["$prefix${entry.name}"] = LocalEntry.Single(entry)
            }
        }
    }

    /** Fingerprint of an iPhone .app folder's entire contents from its sorted files' cached SHA-256 hashes. */
    private fun bundleFingerprint(files: Map<String, File>, fingerprints: Fingerprints): String {
        val digest = MessageDigest.getInstance("SHA-256")
        for ((path, file) in files.toSortedMap()) {
            if (cancelled) throw Stopped()
            val hash = fingerprint(file, false, fingerprints)
            digest.update("$path\u0000${file.length()}\u0000$hash\n".toByteArray())
        }
        return hex(digest)
    }

    /** Counts and SHA-256 hashes every byte written to `output`. */
    private class TrackedOutputStream(private val output: OutputStream, private val digest: MessageDigest) : OutputStream() {
        var total = 0L
            private set

        override fun write(b: Int) {
            output.write(b)
            digest.update(b.toByte())
            total++
        }

        override fun write(b: ByteArray, off: Int, len: Int) {
            if (len <= 0) return
            output.write(b, off, len)
            digest.update(b, off, len)
            total += len
        }

        override fun flush() = output.flush()
        override fun close() = output.close()
    }

    /** Counts, hashes, reports progress, and checks cancellation on every byte read from `input`. */
    private class TrackedInputStream(
        private val input: InputStream,
        private val digest: MessageDigest,
        private val isCancelled: () -> Boolean,
        private val onBytes: (Long) -> Unit,
    ) : InputStream() {
        var total = 0L
            private set

        override fun read(): Int {
            if (isCancelled()) throw Stopped()
            val b = input.read()
            if (b >= 0) {
                digest.update(b.toByte())
                total++
                onBytes(1)
            }
            return b
        }

        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (isCancelled()) throw Stopped()
            val count = input.read(b, off, len)
            if (count > 0) {
                digest.update(b, off, count)
                total += count
                onBytes(count.toLong())
            }
            return count
        }

        override fun close() = input.close()
    }

    /** The folders `path` ("iPhone/Game.app/a.png") is in, top first ("iPhone", "iPhone/Game.app"). */
    private fun parents(path: String): List<String> =
        path.split('/').dropLast(1).runningReduce { above, name -> "$above/$name" }

    /** What the progress shows for a file in the Game Bridge folder: its game ("SwordGame" for iPhone/2/SwordGame.app.zip) or file name. */
    private fun entryName(path: String): String {
        val names = path.split('/')
        return names.drop(1).dropLast(1).firstOrNull { name -> name.any { !it.isDigit() } }?.removeSuffix(".app")
            ?: names.last().removeSuffix(".app.zip")
    }

    /** Returns how many games it backed up and the size of everything backed up, in bytes. */
    private fun backUpAll(context: Context, games: List<Pair<String, File?>>, iphone: List<IphoneSave>): Pair<Int, Long> {
        val tree = folder(context) ?: throw IllegalStateException("pick a backup folder first")
        val top = child(context, tree, root(tree), TOP, directory = true)
        val packages = context.packageManager
        val plans = games.map { (packageName, original) ->
            val application = packages.getApplicationInfo(packageName, PackageManager.ApplicationInfoFlags.of(0))
            val info = packages.getPackageInfo(packageName, PackageManager.PackageInfoFlags.of(0))
            val label = application.loadLabel(packages).toString()
            val items = mutableListOf<Item>()
            (listOf(File(application.sourceDir)) + application.splitSourceDirs.orEmpty().map(::File)).forEach { apk ->
                items += Item("apk/${apk.name}", apk)
            }
            // A data folder that can't be read stops the backup (its earlier backup's data files would go).
            val obb = Games.obbFolder(packageName)
            (if (obb.exists()) obb.listFiles() ?: throw IllegalStateException("couldn't read ${obb.path}") else emptyArray()).filter { it.isFile }.forEach { data ->
                items += Item("obb/${data.name}", data)
            }
            val header = listOfNotNull("package=$packageName", "label=$label", "versionCode=${info.longVersionCode}",
                "versionName=${info.versionName ?: ""}", "installed=${info.lastUpdateTime}", original?.let { "original=${it.path}" })
            Plan(packageName, label, header, items, original) { runCatching { Games.iconBitmap(application.loadIcon(packages)) }.getOrNull() }
        } + iphone.mapNotNull { game ->
            val home = File(iosHomes(context), game.name)
            val items = saveFiles(home).map { file -> Item("save/${file.relativeTo(home).invariantSeparatorsPath}", file, fresh = true) }
            // A game never played has no saves; its game folder is in the Game Bridge folder's copy.
            if (items.isEmpty()) return@mapNotNull null
            val header = listOfNotNull("kind=iphone", "package=${game.bundleId}", "label=${game.label}", "name=${game.name}",
                game.app?.let { "place=${it.path}" }, "saved=${System.currentTimeMillis()}")
            Plan("ios/${game.name}", game.label, header, items, game.app) { game.icon }
        }
        // Every drive's Game Bridge folder, read whole before anything in its copy changes.
        val folders = drives(context).filter { it.folder.isDirectory }.associateWith { drive -> HashMap<String, LocalEntry>().also { walk(drive.folder, "", it) } }
        val folderBytes = folders.values.sumOf { entries -> entries.values.sumOf { it.size } }
        val total = (plans.sumOf { plan -> plan.items.sumOf { it.size } } + folderBytes).coerceAtLeast(1)
        val fingerprints = Fingerprints(File(context.filesDir, "backup-fingerprints.txt"))

        var label = ""
        var detail = ""
        var done = 0L
        var shown = -1
        fun show(force: Boolean = false) {
            val percent = (done * 100 / total).toInt().coerceIn(0, 100)
            if (percent == shown && !force) return
            shown = percent
            val (text, where) = label to detail
            scope.launch {
                status = "Backing up $text · $percent%"
                progress = Progress(text, percent, where)
            }
        }
        fun add(bytes: Long) {
            done += bytes
            show()
        }
        /** Copies `source` into the document `target`; the size and fingerprint of what it wrote. */
        fun copy(source: File, target: Uri, fresh: Boolean): Pair<Long, String> {
            val size = source.length()
            val modified = source.lastModified()
            val digest = MessageDigest.getInstance("SHA-256")
            val written = context.contentResolver.openOutputStream(target, "wt")!!.use { output ->
                source.inputStream().use { input -> pump(input, output, digest, counted = ::add) }
            }
            // The fingerprint of the bytes written, so the backup's list always tells what the backup holds.
            return (written to hex(digest)).also { (_, hash) -> if (!fresh) fingerprints.learn(source, size, modified, written, hash) }
        }
        /** Streams an iPhone .app folder into one uncompressed .zip document; returns its zip size, zip SHA-256 and bundle content SHA-256. */
        fun copyBundle(files: Map<String, File>, target: Uri): Triple<Long, String, String> {
            val zipDigest = MessageDigest.getInstance("SHA-256")
            val bundleDigest = MessageDigest.getInstance("SHA-256")
            lateinit var tracked: TrackedOutputStream
            context.contentResolver.openOutputStream(target, "wt")!!.use { raw ->
                tracked = TrackedOutputStream(raw, zipDigest)
                ZipOutputStream(BufferedOutputStream(tracked, 1 shl 18)).use { zip ->
                    zip.setLevel(Deflater.NO_COMPRESSION)
                    for ((relPath, source) in files.toSortedMap()) {
                        if (cancelled) throw Stopped()
                        val size = source.length()
                        val modified = source.lastModified()
                        val fileDigest = MessageDigest.getInstance("SHA-256")
                        zip.putNextEntry(ZipEntry(relPath).apply { time = 0L })
                        val read = source.inputStream().use { input -> pump(input, zip, fileDigest, counted = ::add) }
                        zip.closeEntry()
                        val fileHash = hex(fileDigest)
                        fingerprints.learn(source, size, modified, read, fileHash)
                        bundleDigest.update("$relPath\u0000$read\u0000$fileHash\n".toByteArray())
                    }
                }
            }
            return Triple(tracked.total, hex(zipDigest), hex(bundleDigest))
        }

        try {
            val saved = mutableListOf<Saved>()
            for ((index, plan) in plans.withIndex()) {
                if (cancelled) throw Stopped()
                label = plan.label
                detail = "Game ${index + 1} of ${plans.size}"
                show(force = true)
                val items = plan.items
                val gameFolder = child(context, tree, top, plan.folder, directory = true)
                val savedInfo = readInfo(context, tree, gameFolder)
                val before = savedInfo?.files.orEmpty()
                val hashes = savedInfo?.hashes.orEmpty()
                val present = listing(context, tree, gameFolder, "")
                // Already in the earlier, finished backup (info.txt exists only for finished ones): the same size there
                // (or a size the storage app doesn't tell) and the same fingerprint. A backup from before fingerprints is copied again.
                val same = items.filter { item ->
                    val hash = hashes[item.path]
                    hash != null && before[item.path] == item.size && present[item.path].let { it == item.size || it == -1L } &&
                        fingerprint(item.file, item.fresh, fingerprints) == hash
                }.mapTo(HashSet()) { it.path }
                // Changing files would leave the old info.txt calling a half-changed backup finished.
                if (items.any { it.path !in same }) find(context, tree, gameFolder, INFO)?.let { DocumentsContract.deleteDocument(context.contentResolver, it) }
                // Folders already found or made, so a game folder with hundreds of files isn't listed again for each.
                val made = HashMap<String, Uri>()
                val files = LinkedHashMap<String, Long>()
                val written = HashMap<String, String>()
                for (item in items) {
                    if (cancelled) throw Stopped()
                    if (item.path in same) {
                        files[item.path] = item.size
                        written[item.path] = hashes.getValue(item.path)
                        add(item.size)
                        continue
                    }
                    val folderPath = item.path.substringBeforeLast('/')
                    val parent = made.getOrPut(folderPath) { child(context, tree, gameFolder, folderPath, directory = true) }
                    val name = item.path.substringAfterLast('/')
                    // A file the backup doesn't have yet is made without listing its folder first.
                    val target = if (item.path in present) child(context, tree, parent, name, directory = false) else make(context, parent, name, directory = false)
                    val (size, hash) = copy(item.file, target, item.fresh)
                    files[item.path] = size
                    written[item.path] = hash
                }
                // Files of an earlier backup this one doesn't have (an old version's data file, a deleted save) go.
                // Old copies of original files stay until the Game Bridge folder's copy holds them.
                present.keys.filter { it !in files && it != INFO && it != "icon.png" && !isOldCopy(it) }.forEach { path ->
                    find(context, tree, gameFolder, path)?.let { DocumentsContract.deleteDocument(context.contentResolver, it) }
                }
                plan.icon()?.let { picture ->
                    val target = child(context, tree, gameFolder, "icon.png", directory = false)
                    context.contentResolver.openOutputStream(target, "wt")!!.use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
                }
                // Old copies stay listed (at the size the storage app tells, else the one the earlier info.txt had), so they can still be restored.
                present.filterKeys { isOldCopy(it) }.forEach { (path, size) -> (size.takeIf { it >= 0 } ?: before[path])?.let { files[path] = it } }
                writeInfo(context, tree, gameFolder, plan.header, files, written)
                saved += Saved(gameFolder, plan, files, written)
            }

            // The Game Bridge folder of each drive.
            val copied = HashMap<Drive, MirrorResult>()
            for ((drive, local) in folders) {
                label = "game files"
                detail = "Game Bridge folder"
                show(force = true)
                copied[drive] = mirror(context, tree, top, drive, local, fingerprints, ::copy, ::copyBundle, ::add) { name ->
                    if (name != label) {
                        label = name
                        show(force = true)
                    }
                }
            }

            // Old copies of original files go once the folder's copy holds every file in them.
            label = "old copies"
            detail = "Checking them against the folder's copy"
            show(force = true)
            for (game in saved) removeOldCopies(context, tree, game, copied)

            return plans.size to plans.sumOf { plan -> plan.items.sumOf { it.size } } + folderBytes
        } finally {
            runCatching { fingerprints.save() }
        }
    }

    /** The backup copy of a drive's Game Bridge folder after [mirror]: files (size + SHA-256) and zipped bundle content hashes. */
    private class MirrorResult(val files: Map<String, Pair<Long, String>>, val bundles: Map<String, String>)

    /**
     * Makes the backup's copy of a drive's Game Bridge folder the same as `local` (its entries by path):
     * copies the files or zipped .app bundles that differ, removes what the phone no longer has. Returns the copy's list.
     */
    private fun mirror(
        context: Context, tree: Uri, top: Uri, drive: Drive, local: Map<String, LocalEntry>, fingerprints: Fingerprints,
        copy: (File, Uri, Boolean) -> Pair<Long, String>, copyBundle: (Map<String, File>, Uri) -> Triple<Long, String, String>,
        add: (Long) -> Unit, showing: (String) -> Unit,
    ): MirrorResult {
        val copyFolder = child(context, tree, top, drive.copy, directory = true)
        val files = HashMap<String, Entry>()
        val folders = hashMapOf("" to copyFolder)
        fun list(parent: Uri, prefix: String) {
            for (entry in children(context, tree, parent)) {
                val path = "$prefix${entry.name}"
                if (entry.directory) {
                    folders[path] = entry.uri
                    list(entry.uri, "$path/")
                } else {
                    files[path] = entry
                }
            }
        }
        list(copyFolder, "")
        val indexDocument = find(context, tree, top, drive.index)
        val parsedIndex = indexDocument?.let { readIndex(context, it) }
        val index = parsedIndex?.files.orEmpty()
        val indexBundles = parsedIndex?.bundles.orEmpty()

        // Unchanged: listed with the same size and fingerprint, and there at that size (or a size the storage app doesn't tell).
        val changed = local.filter { (path, entry) ->
            if (cancelled) throw Stopped()
            val listed = index[path]
            val there = files[path]
            val same = when (entry) {
                is LocalEntry.Single -> {
                    val size = entry.file.length()
                    listed != null && there != null && listed.first == size && (there.size == size || there.size == -1L) &&
                        fingerprint(entry.file, false, fingerprints) == listed.second
                }
                is LocalEntry.Bundle -> {
                    // Only hash the bundle when a matching zip + bundle hash already exist, avoiding double-reading on first upload.
                    val expectedBundle = indexBundles[path]
                    listed != null && expectedBundle != null && there != null && (there.size == listed.first || there.size == -1L) &&
                        bundleFingerprint(entry.files, fingerprints) == expectedBundle
                }
            }
            if (same) add(entry.size)
            !same
        }.toSortedMap()
        // The list keeps only entries that stay as they are, saved before anything changes: a backup cut off
        // partway never vouches for a file it was rewriting.
        val kept = HashMap(index.filterKeys { it in local && it !in changed && it in files })
        val keptBundles = HashMap(indexBundles.filterKeys { it in kept })
        var indexTarget = indexDocument
        // `finished`: the list holds every file of the folder (a last line "finished"); a game folder is restored from the copy only then.
        fun save(finished: Boolean) {
            val text = buildString {
                kept.toSortedMap().forEach { (path, entry) -> appendLine("${entry.first} ${entry.second} $path") }
                keptBundles.toSortedMap().forEach { (path, hash) -> appendLine("$BUNDLE $hash $path") }
                if (finished) appendLine(FINISHED)
            }
            val target = indexTarget ?: child(context, tree, top, drive.index, directory = false).also { indexTarget = it }
            context.contentResolver.openOutputStream(target, "wt")!!.use { it.write(text.toByteArray()) }
        }
        if (changed.isNotEmpty() || kept.size != index.size || keptBundles.size != indexBundles.size || indexDocument == null) save(finished = false)

        // Old unpacked .app folders being replaced by a new .app.zip are deleted after the new zip is recorded.
        val replacingBundles = changed.keys.filter { it.endsWith(".app.zip") }.mapTo(HashSet()) { it.removeSuffix(".zip") }
        fun isDeferred(path: String) = path in replacingBundles || parents(path).any { it in replacingBundles }

        // What the phone no longer has: whole folders in one step each (the topmost one), then single files.
        val localFolders = local.keys.flatMapTo(HashSet()) { parents(it) }
        val goneFolders = folders.keys.filter { it != "" && it !in localFolders }.toSet()
        val immediateGoneFolders = goneFolders.filterNot(::isDeferred).toSet()
        for (path in immediateGoneFolders.filter { folder -> parents("$folder/").dropLast(1).none { it in immediateGoneFolders } }) {
            if (cancelled) throw Stopped()
            DocumentsContract.deleteDocument(context.contentResolver, folders.getValue(path))
        }
        for (path in files.keys.filter { it !in local && !isDeferred(it) && parents(it).none { folder -> folder in immediateGoneFolders } }) {
            if (cancelled) throw Stopped()
            DocumentsContract.deleteDocument(context.contentResolver, files.getValue(path).uri)
        }
        folders.keys.removeAll(immediateGoneFolders)
        files.keys.retainAll(local.keys)

        fun folder(path: String): Uri = folders[path] ?: make(context, folder(path.substringBeforeLast('/', "")), path.substringAfterLast('/'), directory = true)
            .also { folders[path] = it }
        var lastSaved = System.currentTimeMillis()
        try {
            for ((path, entry) in changed) {
                if (cancelled) throw Stopped()
                showing(entryName(path))
                val target = files[path]?.uri ?: make(context, folder(path.substringBeforeLast('/', "")), path.substringAfterLast('/'), directory = false)
                when (entry) {
                    is LocalEntry.Single -> kept[path] = copy(entry.file, target, false)
                    is LocalEntry.Bundle -> {
                        val (zipSize, zipHash, bundleHash) = copyBundle(entry.files, target)
                        kept[path] = zipSize to zipHash
                        keptBundles[path] = bundleHash
                    }
                }
                // Saved now and then, so a long copy cut off partway doesn't start over.
                if (System.currentTimeMillis() - lastSaved > 30_000) {
                    save(finished = false)
                    lastSaved = System.currentTimeMillis()
                }
            }
        } catch (failure: Throwable) {
            runCatching { save(finished = false) }
            throw failure
        }
        // Save finished index BEFORE removing old unpacked .app folders so a cancel or delete error never loses uploaded zips.
        save(finished = true)
        val deferredGoneFolders = goneFolders.filter(::isDeferred).toSet()
        for (path in deferredGoneFolders.filter { folder -> parents("$folder/").dropLast(1).none { it in deferredGoneFolders } }) {
            folders[path]?.let { runCatching { DocumentsContract.deleteDocument(context.contentResolver, it) } }
        }
        return MirrorResult(kept, keptBundles)
    }

    /**
     * Removes a game's old copies of its original files (original/, app/) once the Game Bridge
     * folder's copy holds every file in them: info.txt is written without them first, so a backup
     * cut off between the two never lists a file that is gone.
     */
    private fun removeOldCopies(context: Context, tree: Uri, game: Saved, copied: Map<Drive, MirrorResult>) {
        val old = game.files.filterKeys { isOldCopy(it) }
        if (old.isEmpty()) return
        // The game's own file or folder (its original file, its iPhone game folder) in its drive's copy, wherever
        // Game Bridge moved it since: restore finds it there, so only it can stand in for an old copy.
        val placed = game.plan.place?.let { Games.current(context, it) }?.let { file ->
            copied.entries.firstOrNull { file.path.startsWith(it.key.folder.path + "/") }?.let { (drive, result) ->
                Triple(result, file.relativeTo(drive.folder).invariantSeparatorsPath, file.name)
            }
        }
        // The fingerprint the copy has for the same file (for unpacked copies).
        fun matches(path: String, size: Long): String? {
            val (result, folder, name) = placed ?: return null
            val listed = when {
                path.startsWith("original/") -> result.files[folder].takeIf { path.substringAfterLast('/') == name }
                else -> result.files["$folder/${path.removePrefix("app/")}"]
            }
            return listed?.takeIf { it.first == size }?.second
        }
        // Old copies have no fingerprints, so each file is read once from the backup to compare.
        val documents by lazy { documents(context, tree, game.folder, "") }
        fun hashDocument(path: String): Pair<Long, String>? {
            val document = documents[path] ?: return null
            val digest = MessageDigest.getInstance("SHA-256")
            val read = context.contentResolver.openInputStream(document)!!.use { pump(it, null, digest) {} }
            return read to hex(digest)
        }
        fun inCopy(path: String, size: Long): Boolean {
            val wanted = matches(path, size) ?: return false
            val (read, hash) = hashDocument(path) ?: return false
            return read == size && hash == wanted
        }
        fun groupInCopy(group: String, entries: List<Map.Entry<String, Long>>): Boolean {
            if (group == "app") {
                val bundleHash = placed?.let { (result, folder, _) -> result.bundles["$folder.zip"] }
                if (bundleHash != null) {
                    val digest = MessageDigest.getInstance("SHA-256")
                    for ((path, size) in entries.sortedBy { it.key.removePrefix("app/") }) {
                        val (read, hash) = hashDocument(path) ?: return false
                        if (read != size) return false
                        digest.update("${path.removePrefix("app/")}\u0000$read\u0000$hash\n".toByteArray())
                    }
                    return hex(digest) == bundleHash
                }
            }
            return entries.all { (path, size) -> inCopy(path, size) }
        }
        val gone = old.entries.groupBy { it.key.substringBefore('/') }.filter { (group, entries) -> groupInCopy(group, entries) }.keys
        if (gone.isEmpty()) return
        writeInfo(context, tree, game.folder, game.plan.header, game.files.filterKeys { it.substringBefore('/') !in gone }, game.hashes)
        gone.forEach { name -> find(context, tree, game.folder, name)?.let { DocumentsContract.deleteDocument(context.contentResolver, it) } }
    }

    /** Writes a game's info.txt: its header, then each file's size and fingerprint. */
    private fun writeInfo(context: Context, tree: Uri, gameFolder: Uri, header: List<String>, files: Map<String, Long>, hashes: Map<String, String>) {
        val text = buildString {
            header.forEach(::appendLine)
            files.forEach { (path, size) -> appendLine("file=$size $path") }
            files.keys.forEach { path -> hashes[path]?.let { appendLine("hash=$it $path") } }
        }
        val target = child(context, tree, gameFolder, INFO, directory = false)
        context.contentResolver.openOutputStream(target, "wt")!!.use { it.write(text.toByteArray()) }
    }

    /** A copy's list: each file's path to its size and fingerprint, zipped bundle content hashes, and whether it holds the whole folder. */
    private class Index(val files: Map<String, Pair<Long, String>>, val bundles: Map<String, String>, val finished: Boolean)

    private const val FINISHED = "finished"
    private const val BUNDLE = "bundle"

    /** Lines a cut-off write left broken are left out. */
    private fun readIndex(context: Context, document: Uri): Index {
        val lines = context.contentResolver.openInputStream(document)!!.use { it.readBytes().decodeToString() }.lines()
        val files = HashMap<String, Pair<Long, String>>()
        val bundles = HashMap<String, String>()
        for (line in lines) {
            val parts = line.split(' ', limit = 3)
            if (parts.size != 3 || parts[1].length != 64 || parts[2].isEmpty()) continue
            if (parts[0] == BUNDLE) {
                bundles[parts[2]] = parts[1]
            } else {
                parts[0].toLongOrNull()?.let { size -> files[parts[2]] = size to parts[1] }
            }
        }
        return Index(files, bundles, lines.any { it == FINISHED })
    }

    /** The games in the backup folder whose backups are complete. */
    fun list(context: Context): List<SavedGame> {
        val tree = folder(context) ?: return emptyList()
        val top = find(context, tree, root(tree), TOP) ?: return emptyList()
        // The Game Bridge folder's copies hold game files, not games' backups.
        val folders = children(context, tree, top).filter { it.directory && it.name != COPY && !it.name.startsWith("$COPY on ") }
        val iphone = folders.firstOrNull { it.name == "ios" }?.let { children(context, tree, it.uri).filter { entry -> entry.directory } }.orEmpty()
        return (folders + iphone).mapNotNull { folder ->
            val info = readInfo(context, tree, folder.uri) ?: return@mapNotNull null
            val present = listing(context, tree, folder.uri, "")
            // Some storage apps don't tell sizes (-1): then the file being there has to do.
            if (info.files.isEmpty() || info.files.any { (path, size) -> present[path].let { it == null || (it >= 0 && it != size) } }) return@mapNotNull null
            val icon = find(context, tree, folder.uri, "icon.png")?.let { uri ->
                runCatching { context.contentResolver.openInputStream(uri)!!.use(BitmapFactory::decodeStream) }.getOrNull()
            }
            val data = info.files.filterKeys { it.startsWith("obb/") }.mapKeys { it.key.removePrefix("obb/") }
            val saves = if (info.kind == "iphone") info.saved ?: 0 else null
            SavedGame(info.packageName, info.label, info.versionCode, info.versionName, icon, info.files.values.sum(), folder.uri, data,
                saves, info.name, info.place)
        }.sortedBy { it.label.lowercase() }
    }

    /** A path from a backup's list that stays inside the folder it is copied into. */
    private fun safe(path: String) = !path.startsWith("/") && path.split('/').none { it == ".." }

    /** True when the iPhone game's .app folder is already on this phone. */
    internal fun iphoneAppPresent(context: Context, game: SavedGame): Boolean {
        val name = game.homeName?.takeIf { it.isNotEmpty() && '/' !in it && it != "." && it != ".." } ?: return false
        val placed = game.place?.let { Games.current(context, File(it)) }
        val download = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "ios")
        val folderName = placed?.name?.takeIf { it != "." && it != ".." } ?: "$name.app"
        return (placed != null && File(placed, "Info.plist").isFile) ||
            listOf(Games.iphoneFolder(), download).any { File(File(it, folderName), "Info.plist").isFile }
    }

    /** True when the iPhone game already has non-empty saved progress on this phone. */
    internal fun iphoneSavesPresent(context: Context, game: SavedGame): Boolean {
        val name = game.homeName?.takeIf { it.isNotEmpty() && '/' !in it && it != "." && it != ".." } ?: return false
        val home = File(iosHomes(context), name)
        return home.isDirectory && runCatching { saveFiles(home).isNotEmpty() }.getOrDefault(false)
    }

    /** One document-to-file download job for [Fetch.copyAll]. */
    private class CopyJob(val source: Uri, val target: File, val size: Long, val hash: String?)

    /** Copies backup documents to files on the phone (sequentially or in parallel), checking each one's size and fingerprint and showing how far it is. */
    private class Fetch(
        val context: Context,
        total: Long,
        private val totalFiles: Int = 0,
        val isCancelled: () -> Boolean,
        val onProgress: (String, Int?) -> Unit,
    ) {
        private val total = total.coerceAtLeast(1)
        private val lock = Any()
        private var done = 0L
        private var doneFiles = 0
        private var shownPercent = -1
        private var lastUpdateAt = 0L

        private fun report(force: Boolean = false) {
            val percent = (done * 100 / total).toInt().coerceIn(0, 100)
            val now = System.currentTimeMillis()
            val showCount = totalFiles > 10
            if (!force && percent == shownPercent && (!showCount || now - lastUpdateAt < 150)) return
            shownPercent = percent
            lastUpdateAt = now
            val text = if (showCount) "Copying back · $percent% ($doneFiles/$totalFiles)" else "Copying back · $percent%"
            onProgress(text, percent)
        }

        fun add(bytes: Long) = synchronized(lock) {
            done += bytes
            report()
        }

        fun fileDone() = synchronized(lock) {
            doneFiles++
            report(force = doneFiles == totalFiles)
        }

        fun copy(source: Uri, target: File, size: Long, hash: String?, stop: () -> Boolean = isCancelled) {
            if (stop()) throw Stopped()
            target.parentFile!!.mkdirs()
            val digest = MessageDigest.getInstance("SHA-256")
            val buffer = ByteArray(1 shl 18)
            context.contentResolver.openInputStream(source)!!.use { input ->
                target.outputStream().use { output ->
                    while (true) {
                        if (stop()) throw Stopped()
                        val count = input.read(buffer)
                        if (count < 0) break
                        output.write(buffer, 0, count)
                        digest.update(buffer, 0, count)
                        add(count.toLong())
                    }
                }
            }
            if (target.length() != size) throw IllegalStateException("${target.name} didn't copy completely")
            if (hash != null && hex(digest) != hash) throw IllegalStateException("${target.name} in the backup is damaged")
            fileDone()
        }

        /** Downloads `jobs` using up to `workers` parallel threads so many small cloud files transfer much faster. */
        fun copyAll(jobs: List<CopyJob>, workers: Int = PARALLEL_DOWNLOADS) {
            if (jobs.isEmpty()) return
            if (jobs.size == 1 || workers <= 1) {
                for (job in jobs) copy(job.source, job.target, job.size, job.hash)
                return
            }
            // Pre-create parent folders sequentially so parallel workers never race on mkdirs().
            jobs.mapTo(HashSet()) { it.target.parentFile!! }.forEach { it.mkdirs() }
            val next = AtomicInteger(0)
            val error = AtomicReference<Throwable?>(null)
            val stop: () -> Boolean = { isCancelled() || error.get() != null }
            val pool = Executors.newFixedThreadPool(workers.coerceAtMost(jobs.size))
            try {
                repeat(workers.coerceAtMost(jobs.size)) {
                    pool.execute {
                        while (!stop()) {
                            val i = next.getAndIncrement()
                            if (i >= jobs.size) break
                            val job = jobs[i]
                            try {
                                copy(job.source, job.target, job.size, job.hash, stop)
                            } catch (failure: Throwable) {
                                error.compareAndSet(null, failure)
                                break
                            }
                        }
                    }
                }
            } finally {
                pool.shutdown()
                // Wait for every worker to stop before caller cleans up or renames the staging folder.
                var interrupted = false
                while (true) {
                    try {
                        if (pool.awaitTermination(Long.MAX_VALUE, TimeUnit.MILLISECONDS)) break
                    } catch (_: InterruptedException) {
                        interrupted = true
                    }
                }
                if (interrupted) Thread.currentThread().interrupt()
            }
            if (isCancelled() || error.get() is Stopped) throw Stopped()
            error.get()?.let { throw it }
        }

        /** Streams a single backed-up .zip archive straight into `targetDir`, checking size and SHA-256 over the full archive. */
        fun extractZip(source: Uri, targetDir: File, expectedSize: Long, expectedHash: String?) {
            if (isCancelled()) throw Stopped()
            targetDir.mkdirs()
            val rootCanonical = targetDir.canonicalPath + File.separator
            val digest = MessageDigest.getInstance("SHA-256")
            val buffer = ByteArray(1 shl 18)
            lateinit var tracked: TrackedInputStream
            context.contentResolver.openInputStream(source)!!.use { raw ->
                tracked = TrackedInputStream(raw, digest, isCancelled, ::add)
                val buffered = BufferedInputStream(tracked, 1 shl 18)
                val zip = ZipInputStream(buffered)
                try {
                    while (true) {
                        if (isCancelled()) throw Stopped()
                        val entry = zip.nextEntry ?: break
                        if (entry.isDirectory) {
                            zip.closeEntry()
                            continue
                        }
                        if (!safe(entry.name)) throw IllegalStateException("Archive entry ${entry.name} is invalid")
                        val out = File(targetDir, entry.name)
                        if (!out.canonicalPath.startsWith(rootCanonical)) throw IllegalStateException("Archive entry ${entry.name} escapes folder")
                        out.parentFile!!.mkdirs()
                        out.outputStream().use { output ->
                            while (true) {
                                if (isCancelled()) throw Stopped()
                                val count = zip.read(buffer)
                                if (count < 0) break
                                output.write(buffer, 0, count)
                            }
                        }
                        zip.closeEntry()
                    }
                    // Drain central directory bytes at the end of the zip so size and SHA-256 cover the whole file.
                    while (buffered.read(buffer) >= 0) {
                        if (isCancelled()) throw Stopped()
                    }
                } finally {
                    runCatching { zip.close() }
                }
            }
            if (tracked.total != expectedSize) throw IllegalStateException("Game archive didn't copy completely")
            if (expectedHash != null && hex(digest) != expectedHash) throw IllegalStateException("Game archive in the backup is damaged")
            fileDone()
        }

        /** Copied under a .part name first, so a stopped copy never looks like the finished file or folder. */
        fun place(target: File, fill: (File) -> Unit) {
            val partial = File(target.parentFile, "${target.name}.part").apply { deleteRecursively() }
            try {
                fill(partial)
                if (!partial.renameTo(target)) throw IllegalStateException("${target.name} couldn't be put in place")
            } finally {
                partial.deleteRecursively()
            }
        }
    }

    private const val PARALLEL_DOWNLOADS = 8

    /** Stops a running restore after the current piece or Android install prompt finishes. */
    fun stopRestore() {
        val current = restoreState ?: return
        if (!current.running || current.stopping) return
        restoreCancelled = true
        restoreState = RestoreState(
            current.allGames, current.games, current.index, current.currentLabel, current.currentDetail,
            current.currentPercent, current.items, running = true, stopping = true, stopped = false,
        )
    }

    /** Clears finished restore status when the Restore window closes. */
    fun clearRestore() {
        if (restoring) return
        restoreState = null
        restoredAny = false
    }

    /**
     * Restores `games` one after another in order, keeping going if one fails (or its Android
     * install prompt is cancelled) and stopping cleanly when [stopRestore] is called.
     */
    fun restoreAll(context: Context, allGames: List<SavedGame>, games: List<SavedGame>) {
        if (games.isEmpty() || status != null || restoring || resetting || Conversions.busy) return
        val appContext = context.applicationContext
        restoreCancelled = false
        val items = LinkedHashMap<String, RestoreItemState>().apply {
            for (game in games) put(game.key, RestoreItemState.Waiting)
        }
        restoreState = RestoreState(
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
                            restoreState = RestoreState(
                                allGames, games, index, game.label, "Starting…", 0, startSnapshot,
                                running = true, stopping = restoreCancelled, stopped = false,
                            )
                        }
                        val outcome = try {
                            restore(appContext, game, isCancelled = { restoreCancelled }) { text, percent ->
                                if (percent != null && percent > lastPercent) lastPercent = percent
                                val shownPercent = lastPercent
                                items[game.key] = RestoreItemState.Working(text, shownPercent)
                                val snap = HashMap(items)
                                scope.launch {
                                    restoreState = RestoreState(
                                        allGames, games, index, game.label, text, shownPercent, snap,
                                        running = true, stopping = restoreCancelled, stopped = false,
                                    )
                                }
                            }
                        } catch (_: Stopped) {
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
                        restoreState = RestoreState(
                            allGames, games, games.size, "", "", 100, finalItems,
                            running = false, stopping = false, stopped = wasStopped,
                        )
                    }
                }
            }
        }
    }

    /**
     * A file or folder's copy in the backup's copy of its drive's Game Bridge folder: where it goes
     * on the phone, each file's path below it ("" for a file or a single zipped bundle), its document,
     * and whether `document` is a single .zip archive holding the folder's files.
     */
    private class InCopy(
        val target: File,
        val files: Map<String, Pair<Long, String>>,
        val document: Uri,
        val archive: Boolean = false,
    )

    /**
     * Where `target` (a file or folder in a Game Bridge folder) is in the backup's copy, when the copy
     * has it whole: only a copy whose last backup finished holds every file of a game folder.
     */
    private fun inCopy(context: Context, tree: Uri, top: Uri, target: File): InCopy? {
        val real = target.canonicalFile
        val drive = drives(context).firstOrNull { real.path.startsWith(it.folder.canonicalPath + "/") } ?: return null
        val path = real.relativeTo(drive.folder.canonicalFile).invariantSeparatorsPath
        val index = find(context, tree, top, drive.index)?.let { readIndex(context, it) }?.takeIf { it.finished } ?: return null
        // New backups pack each iPhone .app folder as one .app.zip archive (marked with a `bundle` line in Games.txt).
        if (real.name.endsWith(".app")) {
            val archivePath = "$path.zip"
            val entry = index.files[archivePath]
            if (entry != null && archivePath in index.bundles) {
                val document = find(context, tree, top, "${drive.copy}/$archivePath")
                if (document != null) return InCopy(real, mapOf("" to entry), document, archive = true)
            }
        }
        val files = index.files.filter { (listed, _) -> listed == path || listed.startsWith("$path/") }
            .mapKeys { (listed, _) -> listed.removePrefix(path).removePrefix("/") }
        if (files.isEmpty() || !files.keys.all(::safe)) return null
        val document = find(context, tree, top, "${drive.copy}/$path") ?: return null
        return InCopy(real, files, document)
    }

    /** Installs a saved game, puts its data files back and its original file in the Game Bridge folder (if not there). Null on success, else a plain reason. */
    fun restore(context: Context, game: SavedGame, isCancelled: () -> Boolean = { false }, onProgress: (String, Int?) -> Unit): String? {
        val tree = folder(context) ?: return "Pick the backup folder again."
        if (game.isIphone) return restoreIphone(context, tree, game, isCancelled, onProgress)
        val work = File(context.cacheDir, "restore").apply { deleteRecursively(); mkdirs() }
        try {
            if (isCancelled()) throw Stopped()
            val info = readInfo(context, tree, game.folder) ?: return "The backup of ${game.label} is incomplete."
            val files = info.files
            if (!files.keys.all(::safe)) return "The backup of ${game.label} is damaged."
            val top = find(context, tree, root(tree), TOP) ?: return "The backup of ${game.label} is incomplete."
            // Its original file from the Game Bridge folder's copy, when it is no longer on the phone.
            val original = info.original?.let(::File)?.takeIf { !it.isFile }?.let { file -> inCopy(context, tree, top, file)?.let { file to it } }
            val fetch = Fetch(context, files.values.sum() + (original?.second?.files?.values?.sumOf { it.first } ?: 0), isCancelled = isCancelled, onProgress = onProgress)
            fun copy(path: String, target: File) {
                val source = find(context, tree, game.folder, path) ?: throw IllegalStateException("$path is missing from the backup")
                fetch.copy(source, target, files.getValue(path), info.hashes[path])
            }
            val installed = runCatching {
                context.packageManager.getPackageInfo(game.packageName, PackageManager.PackageInfoFlags.of(0)).longVersionCode
            }.getOrNull()
            // This version already installed (only its data was missing): no need to install it again.
            if (installed != game.versionCode || !Games.isConverted(context, game.packageName)) {
                val apks = files.keys.filter { it.startsWith("apk/") }.sortedBy { if (it == "apk/base.apk") "" else it }
                val apkDocs = if (apks.size > 1) documents(context, tree, game.folder, "", isCancelled) else null
                val pieces = apks.map { path -> File(work, path) }
                if (apkDocs != null) {
                    val jobs = apks.mapIndexed { i, path ->
                        val source = apkDocs[path] ?: throw IllegalStateException("$path is missing from the backup")
                        CopyJob(source, pieces[i], files.getValue(path), info.hashes[path])
                    }
                    fetch.copyAll(jobs)
                } else {
                    apks.forEachIndexed { i, path -> copy(path, pieces[i]) }
                }
                if (isCancelled()) throw Stopped()
                // Raise targetSdkVersion up front when this phone's minimum is already known and the backup is older.
                var toInstall = pieces
                var raisedTo: Int? = null
                val known = Converter.knownMinimumTarget(context)
                if (known != null) {
                    val backupTarget = pieces.firstNotNullOfOrNull { piece ->
                        runCatching {
                            context.packageManager.getPackageArchiveInfo(piece.path, PackageManager.PackageInfoFlags.of(0))
                                ?.applicationInfo?.targetSdkVersion
                        }.getOrNull()?.takeIf { it > 0 }
                    }
                    if (backupTarget != null && backupTarget < known) {
                        onProgress("Updating for this Android…", null)
                        val (updated, _) = Converter.raiseTarget(context, pieces, known, work, isCancelled)
                        if (isCancelled()) throw Stopped()
                        if (updated != null) {
                            toInstall = updated
                            raisedTo = known
                        }
                    }
                }
                if (isCancelled()) throw Stopped()
                onProgress("Installing…", null)
                var result = Installer(context).install(toInstall)
                if (result is InstallResult.NeedsTarget && (raisedTo == null || result.sdk > raisedTo)) {
                    Converter.rememberMinimumTarget(context, result.sdk)
                    if (toInstall !== pieces) {
                        toInstall.forEach(File::delete)
                        toInstall = pieces
                    }
                    if (isCancelled()) throw Stopped()
                    onProgress("Updating for this Android…", null)
                    val (updated, why) = Converter.raiseTarget(context, pieces, result.sdk, work, isCancelled)
                    if (isCancelled()) throw Stopped()
                    if (updated == null) return "Android refused this backup of ${game.label}: ${why ?: "it is made for an older Android."}"
                    onProgress("Installing…", null)
                    toInstall = updated
                    result = Installer(context).install(toInstall)
                }
                when (result) {
                    is InstallResult.Done -> {}
                    is InstallResult.OtherCopy, is InstallResult.Conflict ->
                        return "Another copy of ${game.label} is installed. Remove it first (press and hold its card), then restore."
                    is InstallResult.NeedsTarget -> return "Android refused this backup of ${game.label}: it is made for an older Android."
                    is InstallResult.Failed -> return result.reason
                }
                pieces.forEach(File::delete)
                if (toInstall !== pieces) toInstall.forEach(File::delete)
            } else {
                fetch.add(files.filterKeys { it.startsWith("apk/") }.values.sum())
            }
            for (path in files.keys.filter { it.startsWith("obb/") }) {
                if (isCancelled()) throw Stopped()
                val target = File(Games.obbFolder(game.packageName), path.removePrefix("obb/"))
                val size = files.getValue(path)
                // One there at the same size is checked by its fingerprint when the backup has one.
                val same = target.isFile && target.length() == size && info.hashes[path].let { hash ->
                    hash == null || hex(MessageDigest.getInstance("SHA-256").also { digest -> target.inputStream().use { pump(it, null, digest, stop = isCancelled) {} } }) == hash
                }
                if (same) fetch.add(size) else fetch.place(target) { copy(path, it) }
            }
            original?.let { (_, copy) ->
                if (isCancelled()) throw Stopped()
                val target = copy.target
                val (size, hash) = copy.files.getValue("")
                target.parentFile!!.mkdirs()
                fetch.place(target) { fetch.copy(copy.document, it, size, hash) }
            }
            // A backup from before the Game Bridge folder was copied keeps the original file with the game.
            // Not when the game's original file is on the phone again (put back above, or never gone).
            val placed = info.original?.let(::File)?.takeIf { it.isFile }
            for (path in files.keys.filter { it.startsWith("original/") }) {
                if (isCancelled()) throw Stopped()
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
        } catch (stopped: Stopped) {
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
    private fun restoreIphone(context: Context, tree: Uri, game: SavedGame, isCancelled: () -> Boolean, onProgress: (String, Int?) -> Unit): String? {
        val name = game.homeName ?: return "The backup of ${game.label} is incomplete."
        if (name.isEmpty() || '/' in name || name == "." || name == "..") return "The backup of ${game.label} is damaged."
        val homes = iosHomes(context)
        val staging = File(homes, "$name.restoring").apply { deleteRecursively() }
        try {
            if (isCancelled()) throw Stopped()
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
            val appTarget = when {
                there -> null
                fromCopy != null -> fromCopy.target
                files.keys.any { it.startsWith("app/") } -> File(Games.iphoneFolder(), folderName)
                else -> null
            }
            val wanted = files.filterKeys { it.startsWith("save/") || (appTarget != null && fromCopy == null && it.startsWith("app/")) }
            val totalFiles = wanted.size + (fromCopy?.files?.size ?: 0)
            val fetch = Fetch(context, wanted.values.sum() + (fromCopy?.files?.values?.sumOf { it.first } ?: 0), totalFiles, isCancelled, onProgress)
            // Every file's document, found in one pass (a game folder has hundreds).
            val documents = documents(context, tree, game.folder, "", isCancelled)
            fun job(path: String, target: File): CopyJob {
                val source = documents[path] ?: throw IllegalStateException("$path is missing from the backup")
                return CopyJob(source, target, files.getValue(path), info.hashes[path])
            }
            // Copied beside the game's home folder first, so a stopped copy leaves the current saves alone.
            fetch.copyAll(wanted.keys.filter { it.startsWith("save/") }.map { path -> job(path, File(staging, path.removePrefix("save/"))) })
            staging.mkdirs()
            if (appTarget != null) {
                appTarget.parentFile!!.mkdirs()
                fetch.place(appTarget) { partial ->
                    if (fromCopy != null && fromCopy.archive) {
                        val (size, hash) = fromCopy.files.getValue("")
                        fetch.extractZip(fromCopy.document, partial, size, hash)
                    } else if (fromCopy != null) {
                        val copyDocuments = documents(context, tree, fromCopy.document, "", isCancelled)
                        val jobs = fromCopy.files.map { (path, entry) ->
                            val source = copyDocuments[path] ?: throw IllegalStateException("$path is missing from the backup")
                            CopyJob(source, File(partial, path), entry.first, entry.second)
                        }
                        fetch.copyAll(jobs)
                    } else {
                        fetch.copyAll(wanted.keys.filter { it.startsWith("app/") }.map { path -> job(path, File(partial, path.removePrefix("app/"))) })
                    }
                }
            }
            // A backup made before the game was ever played has no saves: the current ones stay.
            if (wanted.keys.none { it.startsWith("save/") }) return null
            if (isCancelled()) throw Stopped()
            onProgress("Closing the game…", null)
            closeIphoneGame(context)
            val home = File(homes, name)
            val replaced = File(File(context.filesDir, "ios-replaced"), name).apply { deleteRecursively(); parentFile!!.mkdirs() }
            if (home.exists() && !home.renameTo(replaced)) return "Couldn't restore ${game.label}: its current saves couldn't be moved aside."
            if (!staging.renameTo(home)) {
                replaced.renameTo(home)
                return "Couldn't restore ${game.label}: its saves couldn't be put in place."
            }
            return null
        } catch (stopped: Stopped) {
            throw stopped
        } catch (failure: Exception) {
            return "Couldn't restore ${game.label}: ${failure.message}"
        } finally {
            staging.deleteRecursively()
        }
    }

    /** Stops the iPhone game screen's process (it runs apart from Game Bridge), so no game writes its saves during a restore. */
    fun closeIphoneGame(context: Context) {
        val processes = context.getSystemService(android.app.ActivityManager::class.java)?.runningAppProcesses.orEmpty()
        val game = processes.firstOrNull { it.processName == "${context.packageName}:ios" } ?: return
        android.os.Process.killProcess(game.pid)
        // Gone before its home folder is swapped.
        val until = System.currentTimeMillis() + 3000
        while (File("/proc/${game.pid}").exists() && System.currentTimeMillis() < until) Thread.sleep(50)
    }

    // Documents in the picked folder's tree.

    private class Entry(val uri: Uri, val name: String, val directory: Boolean, val size: Long)

    private class Info(val packageName: String, val label: String, val versionCode: Long, val versionName: String, val installed: Long?, val files: Map<String, Long>,
        val hashes: Map<String, String>, val kind: String?, val name: String?, val place: String?, val saved: Long?, val original: String?)

    private fun root(tree: Uri) = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))

    private fun displayName(context: Context, document: Uri): String? =
        context.contentResolver.query(document, arrayOf(Document.COLUMN_DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }

    /** What is in `parent`. A folder that can't be listed is a problem, never an empty folder (the backup would take its files for gone). */
    private fun children(context: Context, tree: Uri, parent: Uri): List<Entry> {
        val list = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getDocumentId(parent))
        val columns = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE)
        return context.contentResolver.query(list, columns, null, null, null)?.use { cursor ->
            buildList {
                while (cursor.moveToNext()) {
                    add(Entry(DocumentsContract.buildDocumentUriUsingTree(tree, cursor.getString(0)), cursor.getString(1),
                        cursor.getString(2) == Document.MIME_TYPE_DIR, if (cursor.isNull(3)) -1 else cursor.getLong(3)))
                }
            }
        } ?: throw IllegalStateException("the backup folder didn't list ${displayName(context, parent) ?: "a folder"}")
    }

    /** Every file under `parent`, by its path below it, with its size. */
    private fun listing(context: Context, tree: Uri, parent: Uri, prefix: String): Map<String, Long> =
        children(context, tree, parent).flatMap { entry ->
            if (entry.directory) listing(context, tree, entry.uri, "$prefix${entry.name}/").toList() else listOf("$prefix${entry.name}" to entry.size)
        }.toMap()

    /** Every file under `parent`, by its path below it, with its document. */
    private fun documents(context: Context, tree: Uri, parent: Uri, prefix: String, isCancelled: () -> Boolean = { false }): Map<String, Uri> {
        if (isCancelled()) throw Stopped()
        return children(context, tree, parent).flatMap { entry ->
            if (isCancelled()) throw Stopped()
            if (entry.directory) documents(context, tree, entry.uri, "$prefix${entry.name}/", isCancelled).toList() else listOf("$prefix${entry.name}" to entry.uri)
        }.toMap()
    }

    /** The document at `path` ("obb/main.1.x.obb") below `parent`, if there. */
    private fun find(context: Context, tree: Uri, parent: Uri, path: String): Uri? =
        path.split('/').fold(parent as Uri?) { folder, name -> folder?.let { children(context, tree, it).firstOrNull { entry -> entry.name == name }?.uri } }

    /** The folder or file at `path` below `parent`, made when missing. */
    private fun child(context: Context, tree: Uri, parent: Uri, path: String, directory: Boolean): Uri =
        path.split('/').let { names ->
            names.foldIndexed(parent) { index, folder, name ->
                val isDirectory = directory || index < names.size - 1
                children(context, tree, folder).firstOrNull { it.name == name }?.uri ?: make(context, folder, name, isDirectory)
            }
        }

    /** A new folder or file `name` in `parent`. */
    private fun make(context: Context, parent: Uri, name: String, directory: Boolean): Uri =
        (DocumentsContract.createDocument(context.contentResolver, parent,
            if (directory) Document.MIME_TYPE_DIR else "application/octet-stream", name)
            ?: throw IllegalStateException("the backup folder refused to make $name")).also { made ->
            // Some storage apps rename new files (adding an ending or " (1)"); the backup must find it by name later.
            if (displayName(context, made) != name) {
                runCatching { DocumentsContract.deleteDocument(context.contentResolver, made) }
                throw IllegalStateException("the backup folder renamed $name, so it can't be used for backups")
            }
        }

    private fun readInfo(context: Context, tree: Uri, gameFolder: Uri): Info? {
        val uri = find(context, tree, gameFolder, INFO) ?: return null
        val lines = runCatching { context.contentResolver.openInputStream(uri)!!.use { it.readBytes().decodeToString().lines() } }.getOrNull() ?: return null
        val values = lines.mapNotNull { line -> line.split('=', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] } }
        fun value(key: String) = values.firstOrNull { it.first == key }?.second
        fun pairs(key: String) = values.filter { it.first == key }.mapNotNull { (_, text) -> text.split(' ', limit = 2).takeIf { it.size == 2 }?.let { it[1] to it[0] } }
        val files = pairs("file").mapNotNull { (path, size) -> size.toLongOrNull()?.let { path to it } }.toMap()
        val hashes = pairs("hash").filter { it.second.length == 64 }.toMap()
        return Info(value("package") ?: return null, value("label") ?: "", value("versionCode")?.toLongOrNull() ?: 0, value("versionName") ?: "",
            value("installed")?.toLongOrNull(), files, hashes, value("kind"), value("name"), value("place"), value("saved")?.toLongOrNull(), value("original"))
    }
}
