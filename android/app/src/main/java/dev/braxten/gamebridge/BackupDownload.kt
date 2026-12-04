// Copying files back from the backup folder to the phone during a restore.
// Used by BackupRestore.kt. Uses BackupFolder.kt for the folder's files.
// Main parts: Fetch (parallel downloads of one game's files) and inCopy (checks a file is already in place).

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

/** Copies backup documents to files on the phone (sequentially or in parallel), checking each one's size and fingerprint and showing how far it is. */
internal class Fetch(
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

    fun add(bytes: Long) =
        synchronized(lock) {
            done += bytes
            report()
        }

    fun fileDone() =
        synchronized(lock) {
            doneFiles++
            report(force = doneFiles == totalFiles)
        }

    fun copy(
        source: Uri,
        target: File,
        size: Long,
        hash: String?,
        stop: () -> Boolean = isCancelled,
    ) {
        if (stop()) throw BackupStopped()
        target.parentFile!!.mkdirs()
        val digest = MessageDigest.getInstance("SHA-256")
        val buffer = ByteArray(1 shl 18)
        context.contentResolver.openInputStream(source)!!.use { input ->
            target.outputStream().use { output ->
                while (true) {
                    if (stop()) throw BackupStopped()
                    val count = input.read(buffer)
                    if (count < 0) break
                    output.write(buffer, 0, count)
                    digest.update(buffer, 0, count)
                    add(count.toLong())
                }
            }
        }
        if (target.length() != size) throw IllegalStateException("${target.name} didn't copy completely")
        if (hash != null &&
            hex(digest) != hash
        ) {
            throw IllegalStateException("${target.name} in the backup is damaged")
        }
        fileDone()
    }

    /** Downloads `jobs` using up to `workers` parallel threads so many small cloud files transfer much faster. */
    fun copyAll(
        jobs: List<CopyJob>,
        workers: Int = PARALLEL_DOWNLOADS,
    ) {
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
        if (isCancelled() || error.get() is BackupStopped) throw BackupStopped()
        error.get()?.let { throw it }
    }

    /** Streams a single backed-up .zip archive straight into `targetFolder`, checking size and SHA-256 over the full archive. */
    fun extractZip(
        source: Uri,
        targetFolder: File,
        expectedSize: Long,
        expectedHash: String?,
    ) {
        if (isCancelled()) throw BackupStopped()
        targetFolder.mkdirs()
        val rootCanonical = targetFolder.canonicalPath + File.separator
        val digest = MessageDigest.getInstance("SHA-256")
        val buffer = ByteArray(1 shl 18)
        lateinit var tracked: TrackedInputStream
        context.contentResolver.openInputStream(source)!!.use { raw ->
            tracked = TrackedInputStream(raw, digest, isCancelled, ::add)
            val buffered = BufferedInputStream(tracked, 1 shl 18)
            val zip = ZipInputStream(buffered)
            try {
                while (true) {
                    if (isCancelled()) throw BackupStopped()
                    val entry = zip.nextEntry ?: break
                    if (entry.isDirectory) {
                        zip.closeEntry()
                        continue
                    }
                    if (!safe(entry.name)) throw IllegalStateException("Archive entry ${entry.name} is invalid")
                    val out = File(targetFolder, entry.name)
                    if (!out.canonicalPath.startsWith(
                            rootCanonical,
                        )
                    ) {
                        throw IllegalStateException("Archive entry ${entry.name} escapes folder")
                    }
                    out.parentFile!!.mkdirs()
                    out.outputStream().use { output ->
                        while (true) {
                            if (isCancelled()) throw BackupStopped()
                            val count = zip.read(buffer)
                            if (count < 0) break
                            output.write(buffer, 0, count)
                        }
                    }
                    zip.closeEntry()
                }
                // Drain central directory bytes at the end of the zip so size and SHA-256 cover the whole file.
                while (buffered.read(buffer) >= 0) {
                    if (isCancelled()) throw BackupStopped()
                }
            } finally {
                runCatching { zip.close() }
            }
        }
        if (tracked.total != expectedSize) throw IllegalStateException("Game archive didn't copy completely")
        if (expectedHash != null &&
            hex(digest) != expectedHash
        ) {
            throw IllegalStateException("Game archive in the backup is damaged")
        }
        fileDone()
    }

    /** Copied under a .part name first, so a stopped copy never looks like the finished file or folder. */
    fun place(
        target: File,
        fill: (File) -> Unit,
    ) {
        val partial = File(target.parentFile, "${target.name}.part").apply { deleteRecursively() }
        try {
            fill(partial)
            if (!partial.renameTo(target)) throw IllegalStateException("${target.name} couldn't be put in place")
        } finally {
            partial.deleteRecursively()
        }
    }
}

internal const val PARALLEL_DOWNLOADS = 8

/**
 * A file or folder's copy in the backup's copy of its drive's Game Bridge folder: where it goes
 * on the phone, each file's path below it ("" for a file or a single zipped bundle), its document,
 * and whether `document` is a single .zip archive holding the folder's files.
 */
internal class InCopy(
    val target: File,
    val files: Map<String, Pair<Long, String>>,
    val document: Uri,
    val archive: Boolean = false,
)

/**
 * Where `target` (a file or folder in a Game Bridge folder) is in the backup's copy, when the copy
 * has it whole: only a copy whose last backup finished holds every file of a game folder.
 */
internal fun Backups.inCopy(
    context: Context,
    tree: Uri,
    top: Uri,
    target: File,
): InCopy? {
    val real = target.canonicalFile
    val drive = drives(context).firstOrNull { real.path.startsWith(it.folder.canonicalPath + "/") } ?: return null
    val path = real.relativeTo(drive.folder.canonicalFile).invariantSeparatorsPath
    val index =
        find(context, tree, top, drive.index)?.let { readIndex(context, it) }?.takeIf { it.finished } ?: return null
    // New backups pack each iPhone .app folder as one .app.zip archive (marked with a `bundle` line in Games.txt).
    if (real.name.endsWith(".app")) {
        val archivePath = "$path.zip"
        val entry = index.files[archivePath]
        if (entry != null && archivePath in index.bundles) {
            val document = find(context, tree, top, "${drive.copy}/$archivePath")
            if (document != null) return InCopy(real, mapOf("" to entry), document, archive = true)
        }
    }
    val files =
        index.files
            .filter { (listed, _) -> listed == path || listed.startsWith("$path/") }
            .mapKeys { (listed, _) -> listed.removePrefix(path).removePrefix("/") }
    if (files.isEmpty() || !files.keys.all(::safe)) return null
    val document = find(context, tree, top, "${drive.copy}/$path") ?: return null
    return InCopy(real, files, document)
}
