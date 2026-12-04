// Working out what changed in a game folder, so a backup only copies what is new.
// Used by Backups.kt and BackupWriter.kt. Uses the file system and checksums.
// Main parts: Item, Plan and Saved (what to save), the fingerprint walkers, and the byte-counting streams.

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

/** One file to save: its name in the game's folder and the file. `fresh`: its fingerprint is always worked out again (saves can change keeping their size and time). */
internal class Item(
    val path: String,
    val file: File,
    val fresh: Boolean = false,
) {
    val size = file.length()
}

/** One game's backup: its folder below "Game Bridge", the lines that start its info.txt, its files, and where its game folder or original file is. */
internal class Plan(
    val folder: String,
    val label: String,
    val header: List<String>,
    val items: List<Item>,
    val place: File?,
    val icon: () -> Bitmap?,
)

/** A game backed up in this run: its folder, header, and the files its info.txt lists (size and fingerprint; old copies have no fingerprint). */
internal class Saved(
    val folder: Uri,
    val plan: Plan,
    val files: Map<String, Long>,
    val hashes: Map<String, String>,
)

/** Files of backups from before the Game Bridge folder was copied: Android games' original files and iPhone game folders. */
internal fun Backups.isOldCopy(path: String) = path.startsWith("original/") || path.startsWith("app/")

internal fun hex(digest: MessageDigest) = digest.digest().joinToString("") { "%02x".format(it) }

/** Copies `input` to `output` (or only reads it, for null), feeding `digest`; stops between pieces when `stop` turns true. Returns the bytes read. */
internal fun Backups.pump(
    input: InputStream,
    output: OutputStream?,
    digest: MessageDigest,
    stop: () -> Boolean = { cancelled },
    counted: (Long) -> Unit,
): Long {
    val buffer = ByteArray(1 shl 20)
    var total = 0L
    while (true) {
        if (stop()) throw BackupStopped()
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
internal class Fingerprints(
    private val file: File,
) {
    private class Known(
        val size: Long,
        val modified: Long,
        val hash: String,
    )

    private val known = HashMap<String, Known>()

    init {
        runCatching {
            file.readLines().forEach { line ->
                val parts = line.split(' ', limit = 4)
                val size = parts.getOrNull(0)?.toLongOrNull()
                val modified = parts.getOrNull(1)?.toLongOrNull()
                if (parts.size == 4 && size != null &&
                    modified != null
                ) {
                    known[parts[3]] = Known(size, modified, parts[2])
                }
            }
        }
    }

    fun cached(source: File): String? =
        known[source.path]
            ?.takeIf {
                it.size == source.length() &&
                    it.modified == source.lastModified()
            }?.hash

    /** Remembers what was read from `source`, when it didn't change while being read. */
    fun learn(
        source: File,
        size: Long,
        modified: Long,
        read: Long,
        hash: String,
    ) {
        if (read == size && source.length() == size &&
            source.lastModified() == modified
        ) {
            known[source.path] = Known(size, modified, hash)
        }
    }

    /** Saved for the next backup, without files no longer there. */
    fun save() {
        val text =
            buildString {
                known.filterKeys { File(it).isFile }.forEach { (path, entry) ->
                    appendLine("${entry.size} ${entry.modified} ${entry.hash} $path")
                }
            }
        val partial = File(file.parentFile, "${file.name}.part")
        partial.writeText(text)
        partial.renameTo(file)
    }
}

/** `source`'s fingerprint: the remembered one while its size and time are the same (not for `fresh` files), else read now. */
internal fun Backups.fingerprint(
    source: File,
    fresh: Boolean,
    fingerprints: Fingerprints,
): String {
    if (!fresh) fingerprints.cached(source)?.let { return it }
    val size = source.length()
    val modified = source.lastModified()
    val digest = MessageDigest.getInstance("SHA-256")
    val read = source.inputStream().use { pump(it, null, digest) {} }
    return hex(digest).also { if (!fresh) fingerprints.learn(source, size, modified, read, it) }
}

/** One entry in a drive's Game Bridge folder: either a single file or an iPhone .app folder stored as one .zip archive. */
internal sealed class LocalEntry {
    abstract val size: Long

    class Single(
        val file: File,
    ) : LocalEntry() {
        override val size = file.length()
    }

    class Bundle(
        val files: Map<String, File>,
    ) : LocalEntry() {
        override val size = files.values.sumOf { it.length() }
    }
}

/** Every file in `folder` (plain flat map, used inside an iPhone .app bundle). */
internal fun Backups.walkFiles(
    folder: File,
    prefix: String,
    into: MutableMap<String, File>,
) {
    val entries = folder.listFiles() ?: throw IllegalStateException("couldn't read ${folder.path}")
    for (entry in entries) {
        if (entry.isDirectory) {
            walkFiles(entry, "$prefix${entry.name}/", into)
        } else {
            into["$prefix${entry.name}"] =
                entry
        }
    }
}

/**
 * Every entry in a drive's Game Bridge folder. Real iPhone `.app` folders (containing Info.plist)
 * are grouped into a single `<name>.app.zip` archive so cloud backups and restores use one fast
 * transfer instead of hundreds of tiny requests.
 */
internal fun Backups.walk(
    folder: File,
    prefix: String,
    into: MutableMap<String, LocalEntry>,
) {
    val entries = folder.listFiles() ?: throw IllegalStateException("couldn't read ${folder.path}")
    for (entry in entries) {
        if (entry.isDirectory && entry.name.startsWith('.') && ".unpack-" in entry.name) continue
        if (entry.isDirectory) {
            val zipName = "${entry.name}.zip"
            if (entry.name.endsWith(".app") && File(entry, "Info.plist").isFile &&
                !File(folder, zipName).exists()
            ) {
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
internal fun Backups.bundleFingerprint(
    files: Map<String, File>,
    fingerprints: Fingerprints,
): String {
    val digest = MessageDigest.getInstance("SHA-256")
    for ((path, file) in files.toSortedMap()) {
        if (cancelled) throw BackupStopped()
        val hash = fingerprint(file, false, fingerprints)
        digest.update("$path\u0000${file.length()}\u0000$hash\n".toByteArray())
    }
    return hex(digest)
}

/** Counts and SHA-256 hashes every byte written to `output`. */
internal class TrackedOutputStream(
    private val output: OutputStream,
    private val digest: MessageDigest,
) : OutputStream() {
    var total = 0L
        internal set

    override fun write(value: Int) {
        output.write(value)
        digest.update(value.toByte())
        total++
    }

    override fun write(
        bytes: ByteArray,
        offset: Int,
        length: Int,
    ) {
        if (length <= 0) return
        output.write(bytes, offset, length)
        digest.update(bytes, offset, length)
        total += length
    }

    override fun flush() = output.flush()

    override fun close() = output.close()
}

/** Counts, hashes, reports progress, and checks cancellation on every byte read from `input`. */
internal class TrackedInputStream(
    private val input: InputStream,
    private val digest: MessageDigest,
    private val isCancelled: () -> Boolean,
    private val onBytes: (Long) -> Unit,
) : InputStream() {
    var total = 0L
        internal set

    override fun read(): Int {
        if (isCancelled()) throw BackupStopped()
        val value = input.read()
        if (value >= 0) {
            digest.update(value.toByte())
            total++
            onBytes(1)
        }
        return value
    }

    override fun read(
        bytes: ByteArray,
        offset: Int,
        length: Int,
    ): Int {
        if (isCancelled()) throw BackupStopped()
        val count = input.read(bytes, offset, length)
        if (count > 0) {
            digest.update(bytes, offset, count)
            total += count
            onBytes(count.toLong())
        }
        return count
    }

    override fun close() = input.close()
}

/** The folders `path` ("iPhone/Game.app/a.png") is in, top first ("iPhone", "iPhone/Game.app"). */
internal fun Backups.parents(path: String): List<String> =
    path.split('/').dropLast(1).runningReduce { above, name -> "$above/$name" }

/** What the progress shows for a file in the Game Bridge folder: its game ("SwordGame" for iPhone/2/SwordGame.app.zip) or file name. */
internal fun Backups.entryName(path: String): String {
    val names = path.split('/')
    return names
        .drop(1)
        .dropLast(1)
        .firstOrNull { name -> name.any { !it.isDigit() } }
        ?.removeSuffix(".app")
        ?: names.last().removeSuffix(".app.zip")
}
