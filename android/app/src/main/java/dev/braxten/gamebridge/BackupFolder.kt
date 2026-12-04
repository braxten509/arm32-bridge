// Reading the backup folder: the list of saved games, the index file, and Android's document tree calls.
// Used by Backups.kt, BackupWriter.kt, BackupRestore.kt and BackupDownload.kt. Uses Android's document provider.
// Main parts: Index and list (what a backup holds), then the tree helpers (children, find, make, readInfo).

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

/** A copy's list: each file's path to its size and fingerprint, zipped bundle content hashes, and whether it holds the whole folder. */
internal class Index(
    val files: Map<String, Pair<Long, String>>,
    val bundles: Map<String, String>,
    val finished: Boolean,
)

internal const val FINISHED = "finished"
internal const val BUNDLE = "bundle"

/** Lines a cut-off write left broken are left out. */
internal fun Backups.readIndex(
    context: Context,
    document: Uri,
): Index {
    val lines =
        context.contentResolver
            .openInputStream(document)!!
            .use { it.readBytes().decodeToString() }
            .lines()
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
fun Backups.list(context: Context): List<SavedGame> {
    val tree = folder(context) ?: return emptyList()
    val top = find(context, tree, root(tree), TOP) ?: return emptyList()
    // The Game Bridge folder's copies hold game files, not games' backups.
    val folders =
        children(context, tree, top).filter {
            it.directory && it.name != COPY &&
                !it.name.startsWith("$COPY on ")
        }
    val iphone =
        folders
            .firstOrNull { it.name == "ios" }
            ?.let {
                children(context, tree, it.uri).filter { entry ->
                    entry.directory
                }
            }.orEmpty()
    return (folders + iphone)
        .mapNotNull { folder ->
            val info = readInfo(context, tree, folder.uri) ?: return@mapNotNull null
            val present = listing(context, tree, folder.uri, "")
            // Some storage apps don't tell sizes (-1): then the file being there has to do.
            if (info.files.isEmpty() ||
                info.files.any { (path, size) -> present[path].let { it == null || (it >= 0 && it != size) } }
            ) {
                return@mapNotNull null
            }
            val icon =
                find(context, tree, folder.uri, "icon.png")?.let { uri ->
                    runCatching {
                        context.contentResolver
                            .openInputStream(
                                uri,
                            )!!
                            .use(BitmapFactory::decodeStream)
                    }.getOrNull()
                }
            val data = info.files.filterKeys { it.startsWith("obb/") }.mapKeys { it.key.removePrefix("obb/") }
            val saves = if (info.kind == "iphone") info.saved ?: 0 else null
            SavedGame(
                info.packageName,
                info.label,
                info.versionCode,
                info.versionName,
                icon,
                info.files.values.sum(),
                folder.uri,
                data,
                saves,
                info.name,
                info.place,
            )
        }.sortedBy { it.label.lowercase() }
}

/** A path from a backup's list that stays inside the folder it is copied into. */
internal fun safe(path: String) = !path.startsWith("/") && path.split('/').none { it == ".." }

/** True when the iPhone game's .app folder is already on this phone. */
internal fun Backups.iphoneAppPresent(
    context: Context,
    game: SavedGame,
): Boolean {
    val name = game.homeName?.takeIf { it.isNotEmpty() && '/' !in it && it != "." && it != ".." } ?: return false
    val placed = game.place?.let { Games.current(context, File(it)) }
    val download = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "ios")
    val folderName = placed?.name?.takeIf { it != "." && it != ".." } ?: "$name.app"
    return (placed != null && File(placed, "Info.plist").isFile) ||
        listOf(Games.iphoneFolder(), download).any { File(File(it, folderName), "Info.plist").isFile }
}

/** True when the iPhone game already has non-empty saved progress on this phone. */
internal fun Backups.iphoneSavesPresent(
    context: Context,
    game: SavedGame,
): Boolean {
    val name = game.homeName?.takeIf { it.isNotEmpty() && '/' !in it && it != "." && it != ".." } ?: return false
    val home = File(iosHomes(context), name)
    return home.isDirectory && runCatching { saveFiles(home).isNotEmpty() }.getOrDefault(false)
}

/** One document-to-file download job for [Fetch.copyAll]. */
internal class CopyJob(
    val source: Uri,
    val target: File,
    val size: Long,
    val hash: String?,
)

internal class Entry(
    val uri: Uri,
    val name: String,
    val directory: Boolean,
    val size: Long,
)

internal class Info(
    val packageName: String,
    val label: String,
    val versionCode: Long,
    val versionName: String,
    val installed: Long?,
    val files: Map<String, Long>,
    val hashes: Map<String, String>,
    val kind: String?,
    val name: String?,
    val place: String?,
    val saved: Long?,
    val original: String?,
)

internal fun Backups.root(tree: Uri) =
    DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))

internal fun Backups.displayName(
    context: Context,
    document: Uri,
): String? =
    context.contentResolver.query(document, arrayOf(Document.COLUMN_DISPLAY_NAME), null, null, null)?.use {
        if (it.moveToFirst()) it.getString(0) else null
    }

/** What is in `parent`. A folder that can't be listed is a problem, never an empty folder (the backup would take its files for gone). */
internal fun Backups.children(
    context: Context,
    tree: Uri,
    parent: Uri,
): List<Entry> {
    val list = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getDocumentId(parent))
    val columns =
        arrayOf(
            Document.COLUMN_DOCUMENT_ID,
            Document.COLUMN_DISPLAY_NAME,
            Document.COLUMN_MIME_TYPE,
            Document.COLUMN_SIZE,
        )
    return context.contentResolver.query(list, columns, null, null, null)?.use { cursor ->
        buildList {
            while (cursor.moveToNext()) {
                add(
                    Entry(
                        DocumentsContract.buildDocumentUriUsingTree(tree, cursor.getString(0)),
                        cursor.getString(1),
                        cursor.getString(2) == Document.MIME_TYPE_DIR,
                        if (cursor.isNull(3)) -1 else cursor.getLong(3),
                    ),
                )
            }
        }
    } ?: throw IllegalStateException("the backup folder didn't list ${displayName(context, parent) ?: "a folder"}")
}

/** Every file under `parent`, by its path below it, with its size. */
internal fun Backups.listing(
    context: Context,
    tree: Uri,
    parent: Uri,
    prefix: String,
): Map<String, Long> =
    children(context, tree, parent)
        .flatMap { entry ->
            if (entry.directory) {
                listing(context, tree, entry.uri, "$prefix${entry.name}/").toList()
            } else {
                listOf("$prefix${entry.name}" to entry.size)
            }
        }.toMap()

/** Every file under `parent`, by its path below it, with its document. */
internal fun Backups.documents(
    context: Context,
    tree: Uri,
    parent: Uri,
    prefix: String,
    isCancelled: () -> Boolean = { false },
): Map<String, Uri> {
    if (isCancelled()) throw BackupStopped()
    return children(context, tree, parent)
        .flatMap { entry ->
            if (isCancelled()) throw BackupStopped()
            if (entry.directory) {
                documents(context, tree, entry.uri, "$prefix${entry.name}/", isCancelled).toList()
            } else {
                listOf("$prefix${entry.name}" to entry.uri)
            }
        }.toMap()
}

/** The document at `path` ("obb/main.1.x.obb") below `parent`, if there. */
internal fun Backups.find(
    context: Context,
    tree: Uri,
    parent: Uri,
    path: String,
): Uri? =
    path.split('/').fold(parent as Uri?) { folder, name ->
        folder?.let {
            children(context, tree, it)
                .firstOrNull { entry ->
                    entry.name ==
                        name
                }?.uri
        }
    }

/** The folder or file at `path` below `parent`, made when missing. */
internal fun Backups.child(
    context: Context,
    tree: Uri,
    parent: Uri,
    path: String,
    directory: Boolean,
): Uri =
    path.split('/').let { names ->
        names.foldIndexed(parent) { index, folder, name ->
            val isDirectory = directory || index < names.size - 1
            children(context, tree, folder).firstOrNull { it.name == name }?.uri
                ?: make(context, folder, name, isDirectory)
        }
    }

/** A new folder or file `name` in `parent`. */
internal fun Backups.make(
    context: Context,
    parent: Uri,
    name: String,
    directory: Boolean,
): Uri =
    (
        DocumentsContract.createDocument(
            context.contentResolver,
            parent,
            if (directory) Document.MIME_TYPE_DIR else "application/octet-stream",
            name,
        )
            ?: throw IllegalStateException("the backup folder refused to make $name")
    ).also { made ->
        // Some storage apps rename new files (adding an ending or " (1)"); the backup must find it by name later.
        if (displayName(context, made) != name) {
            runCatching { DocumentsContract.deleteDocument(context.contentResolver, made) }
            throw IllegalStateException("the backup folder renamed $name, so it can't be used for backups")
        }
    }

internal fun Backups.readInfo(
    context: Context,
    tree: Uri,
    gameFolder: Uri,
): Info? {
    val uri = find(context, tree, gameFolder, INFO) ?: return null
    val lines =
        runCatching {
            context.contentResolver.openInputStream(uri)!!.use { it.readBytes().decodeToString().lines() }
        }.getOrNull()
            ?: return null
    val values =
        lines.mapNotNull { line ->
            line.split('=', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] }
        }

    fun value(key: String) = values.firstOrNull { it.first == key }?.second

    fun pairs(key: String) =
        values.filter { it.first == key }.mapNotNull { (_, text) ->
            text
                .split(' ', limit = 2)
                .takeIf {
                    it.size ==
                        2
                }?.let { it[1] to it[0] }
        }
    val files = pairs("file").mapNotNull { (path, size) -> size.toLongOrNull()?.let { path to it } }.toMap()
    val hashes = pairs("hash").filter { it.second.length == 64 }.toMap()
    return Info(
        value("package") ?: return null,
        value("label") ?: "",
        value("versionCode")?.toLongOrNull() ?: 0,
        value("versionName") ?: "",
        value("installed")?.toLongOrNull(),
        files,
        hashes,
        value("kind"),
        value("name"),
        value("place"),
        value("saved")?.toLongOrNull(),
        value("original"),
    )
}
