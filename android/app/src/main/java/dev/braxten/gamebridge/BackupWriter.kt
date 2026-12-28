// Writing a backup into the picked folder: copies the games, saves and mirrors the copy.
// Used by Backups.backUp and Backups.backUpAutomatic in Backups.kt. Uses BackupFingerprints.kt and BackupFolder.kt.
// Main parts: backUpAll (the whole backup), mirror (keeps the copy in step), removeOldCopies, writeInfo.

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

/** An iPhone app's shared folders, stored as if they lay in its home; restored, the app puts them back. */
private fun sharedItems(
    context: Context,
    home: File,
): List<Item> =
    GameResets.shared(home).flatMap { line ->
        val inHome = "Library/gamebridge-shared/$line"
        val shared = File(context.filesDir, "ios-shared/$line")
        // A restored copy the app hasn't taken yet is among its own files already.
        if (File(home, inHome).exists()) {
            emptyList()
        } else {
            shared
                .walkTopDown()
                .filter { it.isFile && !it.name.endsWith(".lock") && !it.name.endsWith(".part") }
                .filter { "Library/Caches/" !in it.relativeTo(shared).invariantSeparatorsPath }
                .map { file ->
                    val below = file.relativeTo(shared).invariantSeparatorsPath
                    Item(if (below.isEmpty()) "save/$inHome" else "save/$inHome/$below", file, fresh = true)
                }.toList()
        }
    }

/** Returns how many games it backed up and the size of everything backed up, in bytes. */
internal fun Backups.backUpAll(
    context: Context,
    games: List<Pair<String, File?>>,
    iphone: List<IphoneSave>,
): Pair<Int, Long> {
    val tree = folder(context) ?: throw IllegalStateException("pick a backup folder first")
    val top = child(context, tree, root(tree), TOP, directory = true)
    val packages = context.packageManager
    val plans =
        games.map { (packageName, original) ->
            val application = packages.getApplicationInfo(packageName, PackageManager.ApplicationInfoFlags.of(0))
            val info = packages.getPackageInfo(packageName, PackageManager.PackageInfoFlags.of(0))
            val label = application.loadLabel(packages).toString()
            val items = mutableListOf<Item>()
            (listOf(File(application.sourceDir)) + application.splitSourceDirs.orEmpty().map(::File)).forEach { apk ->
                items += Item("apk/${apk.name}", apk)
            }
            // A data folder that can't be read stops the backup (its earlier backup's data files would go).
            val obb = Games.obbFolder(packageName)
            (
                if (obb.exists()) {
                    obb.listFiles() ?: throw IllegalStateException(
                        "couldn't read ${obb.path}",
                    )
                } else {
                    emptyArray()
                }
            ).filter {
                it.isFile
            }.forEach { data ->
                items += Item("obb/${data.name}", data)
            }
            val header =
                listOfNotNull(
                    "package=$packageName",
                    "label=$label",
                    "versionCode=${info.longVersionCode}",
                    "versionName=${info.versionName ?: ""}",
                    "installed=${info.lastUpdateTime}",
                    original?.let { "original=${it.path}" },
                )
            Plan(packageName, label, header, items, original) {
                runCatching { Games.iconBitmap(application.loadIcon(packages)) }.getOrNull()
            }
        } +
            iphone.mapNotNull { game ->
                val home = File(iosHomes(context), game.name)
                val own =
                    saveFiles(home).map { file ->
                        Item("save/${file.relativeTo(home).invariantSeparatorsPath}", file, fresh = true)
                    }
                val items = own + sharedItems(context, home)
                // A game never played has no saves; its game folder is in the Game Bridge folder's copy.
                if (items.isEmpty()) return@mapNotNull null
                val header =
                    listOfNotNull(
                        "kind=iphone",
                        "package=${game.bundleId}",
                        "label=${game.label}",
                        "name=${game.name}",
                        game.app?.let { "place=${it.path}" },
                        "saved=${System.currentTimeMillis()}",
                    )
                Plan("ios/${game.name}", game.label, header, items, game.app) { game.icon }
            }
    // Every drive's Game Bridge folder, read whole before anything in its copy changes.
    val folders =
        drives(context).filter { it.folder.isDirectory }.associateWith { drive ->
            HashMap<String, LocalEntry>().also { walk(drive.folder, "", it) }
        }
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
    fun copy(
        source: File,
        target: Uri,
        fresh: Boolean,
    ): Pair<Long, String> {
        val size = source.length()
        val modified = source.lastModified()
        val digest = MessageDigest.getInstance("SHA-256")
        val written =
            context.contentResolver.openOutputStream(target, "wt")!!.use { output ->
                source.inputStream().use { input -> pump(input, output, digest, counted = ::add) }
            }
        // The fingerprint of the bytes written, so the backup's list always tells what the backup holds.
        return (written to hex(digest)).also { (_, hash) ->
            if (!fresh) fingerprints.learn(source, size, modified, written, hash)
        }
    }

    /** Streams an iPhone .app folder into one uncompressed .zip document; returns its zip size, zip SHA-256 and bundle content SHA-256. */
    fun copyBundle(
        files: Map<String, File>,
        target: Uri,
    ): Triple<Long, String, String> {
        val zipDigest = MessageDigest.getInstance("SHA-256")
        val bundleDigest = MessageDigest.getInstance("SHA-256")
        lateinit var tracked: TrackedOutputStream
        context.contentResolver.openOutputStream(target, "wt")!!.use { raw ->
            tracked = TrackedOutputStream(raw, zipDigest)
            ZipOutputStream(BufferedOutputStream(tracked, 1 shl 18)).use { zip ->
                zip.setLevel(Deflater.NO_COMPRESSION)
                for ((relPath, source) in files.toSortedMap()) {
                    if (cancelled) throw BackupStopped()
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
            if (cancelled) throw BackupStopped()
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
            val same =
                items
                    .filter { item ->
                        val hash = hashes[item.path]
                        hash != null && before[item.path] == item.size &&
                            present[item.path].let { it == item.size || it == -1L } &&
                            fingerprint(item.file, item.fresh, fingerprints) == hash
                    }.mapTo(HashSet()) { it.path }
            val backingUpVault =
                !plan.folder.startsWith("ios/") && OfflineBridge.hasAndroidVaultToBackUp(context, plan.folder)
            // Changing files would leave the old info.txt calling a half-changed backup finished.
            if (backingUpVault || items.any { it.path !in same }) {
                find(
                    context,
                    tree,
                    gameFolder,
                    INFO,
                )?.let { infoUri ->
                    if (!DocumentsContract.deleteDocument(context.contentResolver, infoUri)) {
                        throw IllegalStateException("could not clear ${plan.folder}/$INFO before updating backup")
                    }
                }
            }
            // Folders already found or made, so a game folder with hundreds of files isn't listed again for each.
            val made = HashMap<String, Uri>()
            val files = LinkedHashMap<String, Long>()
            val written = HashMap<String, String>()
            for (item in items) {
                if (cancelled) throw BackupStopped()
                if (item.path in same) {
                    files[item.path] = item.size
                    written[item.path] = hashes.getValue(item.path)
                    add(item.size)
                    continue
                }
                val folderPath = item.path.substringBeforeLast('/')
                val parent =
                    made.getOrPut(
                        folderPath,
                    ) { child(context, tree, gameFolder, folderPath, directory = true) }
                val name = item.path.substringAfterLast('/')
                // A file the backup doesn't have yet is made without listing its folder first.
                val target =
                    if (item.path in
                        present
                    ) {
                        child(context, tree, parent, name, directory = false)
                    } else {
                        make(context, parent, name, directory = false)
                    }
                val (size, hash) = copy(item.file, target, item.fresh)
                files[item.path] = size
                written[item.path] = hash
            }
            // Stream any private Android offline vault through the game's locked ContentProvider.
            if (backingUpVault) {
                val vaultPath = "offline/vault.bin"
                val parent = made.getOrPut("offline") { child(context, tree, gameFolder, "offline", directory = true) }
                val target =
                    if (vaultPath in present) {
                        child(context, tree, parent, "vault.bin", directory = false)
                    } else {
                        make(context, parent, "vault.bin", directory = false)
                    }
                val (size, hash) = OfflineBridge.exportAndroidVaultToDocument(context, plan.folder, target)
                files[vaultPath] = size
                written[vaultPath] = hash
            }
            // Files of an earlier backup this one doesn't have (an old version's data file, a deleted save) go.
            // Old copies of original files stay until the Game Bridge folder's copy holds them.
            present.keys.filter { it !in files && it != INFO && it != "icon.png" && !isOldCopy(it) }.forEach { path ->
                find(
                    context,
                    tree,
                    gameFolder,
                    path,
                )?.let { DocumentsContract.deleteDocument(context.contentResolver, it) }
            }
            plan.icon()?.let { picture ->
                val target = child(context, tree, gameFolder, "icon.png", directory = false)
                context.contentResolver
                    .openOutputStream(
                        target,
                        "wt",
                    )!!
                    .use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
            }
            // Old copies stay listed (at the size the storage app tells, else the one the earlier info.txt had), so they can still be restored.
            present.filterKeys { isOldCopy(it) }.forEach { (path, size) ->
                (size.takeIf { it >= 0 } ?: before[path])?.let {
                    files[path] =
                        it
                }
            }
            writeInfo(context, tree, gameFolder, plan.header, files, written)
            saved += Saved(gameFolder, plan, files, written)
        }

        // The Game Bridge folder of each drive.
        val copied = HashMap<Drive, MirrorResult>()
        for ((drive, local) in folders) {
            label = "game files"
            detail = "Game Bridge folder"
            show(force = true)
            copied[drive] =
                mirror(context, tree, top, drive, local, fingerprints, ::copy, ::copyBundle, ::add) { name ->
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
internal class MirrorResult(
    val files: Map<String, Pair<Long, String>>,
    val bundles: Map<String, String>,
)

/**
 * Makes the backup's copy of a drive's Game Bridge folder the same as `local` (its entries by path):
 * copies the files or zipped .app bundles that differ, removes what the phone no longer has. Returns the copy's list.
 */
internal fun Backups.mirror(
    context: Context,
    tree: Uri,
    top: Uri,
    drive: Drive,
    local: Map<String, LocalEntry>,
    fingerprints: Fingerprints,
    copy: (File, Uri, Boolean) -> Pair<Long, String>,
    copyBundle: (Map<String, File>, Uri) -> Triple<Long, String, String>,
    add: (Long) -> Unit,
    showing: (String) -> Unit,
): MirrorResult {
    val copyFolder = child(context, tree, top, drive.copy, directory = true)
    val files = HashMap<String, Entry>()
    val folders = hashMapOf("" to copyFolder)

    fun list(
        parent: Uri,
        prefix: String,
    ) {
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
    val changed =
        local
            .filter { (path, entry) ->
                if (cancelled) throw BackupStopped()
                val listed = index[path]
                val there = files[path]
                val same =
                    when (entry) {
                        is LocalEntry.Single -> {
                            val size = entry.file.length()
                            listed != null && there != null && listed.first == size &&
                                (there.size == size || there.size == -1L) &&
                                fingerprint(entry.file, false, fingerprints) == listed.second
                        }

                        is LocalEntry.Bundle -> {
                            // Only hash the bundle when a matching zip + bundle hash already exist, avoiding double-reading on first upload.
                            val expectedBundle = indexBundles[path]
                            listed != null && expectedBundle != null && there != null &&
                                (there.size == listed.first || there.size == -1L) &&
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
        val text =
            buildString {
                kept.toSortedMap().forEach { (path, entry) -> appendLine("${entry.first} ${entry.second} $path") }
                keptBundles.toSortedMap().forEach { (path, hash) -> appendLine("$BUNDLE $hash $path") }
                if (finished) appendLine(FINISHED)
            }
        val target =
            indexTarget ?: child(context, tree, top, drive.index, directory = false).also { indexTarget = it }
        context.contentResolver.openOutputStream(target, "wt")!!.use { it.write(text.toByteArray()) }
    }
    if (changed.isNotEmpty() || kept.size != index.size || keptBundles.size != indexBundles.size ||
        indexDocument == null
    ) {
        save(finished = false)
    }

    // Old unpacked .app folders being replaced by a new .app.zip are deleted after the new zip is recorded.
    val replacingBundles =
        changed.keys
            .filter {
                it.endsWith(
                    ".app.zip",
                )
            }.mapTo(HashSet()) { it.removeSuffix(".zip") }

    fun isDeferred(path: String) = path in replacingBundles || parents(path).any { it in replacingBundles }

    // What the phone no longer has: whole folders in one step each (the topmost one), then single files.
    val localFolders = local.keys.flatMapTo(HashSet()) { parents(it) }
    val goneFolders = folders.keys.filter { it != "" && it !in localFolders }.toSet()
    val immediateGoneFolders = goneFolders.filterNot(::isDeferred).toSet()
    for (path in immediateGoneFolders.filter { folder ->
        parents("$folder/").dropLast(1).none {
            it in
                immediateGoneFolders
        }
    }) {
        if (cancelled) throw BackupStopped()
        DocumentsContract.deleteDocument(context.contentResolver, folders.getValue(path))
    }
    for (path in files.keys.filter {
        it !in local && !isDeferred(it) &&
            parents(it).none { folder -> folder in immediateGoneFolders }
    }) {
        if (cancelled) throw BackupStopped()
        DocumentsContract.deleteDocument(context.contentResolver, files.getValue(path).uri)
    }
    folders.keys.removeAll(immediateGoneFolders)
    files.keys.retainAll(local.keys)

    fun folder(path: String): Uri =
        folders[path]
            ?: make(
                context,
                folder(path.substringBeforeLast('/', "")),
                path.substringAfterLast('/'),
                directory = true,
            ).also { folders[path] = it }
    var lastSaved = System.currentTimeMillis()
    try {
        for ((path, entry) in changed) {
            if (cancelled) throw BackupStopped()
            showing(entryName(path))
            val target =
                files[path]?.uri
                    ?: make(
                        context,
                        folder(path.substringBeforeLast('/', "")),
                        path.substringAfterLast('/'),
                        directory = false,
                    )
            when (entry) {
                is LocalEntry.Single -> {
                    kept[path] = copy(entry.file, target, false)
                }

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
    for (path in deferredGoneFolders.filter { folder ->
        parents("$folder/").dropLast(1).none {
            it in
                deferredGoneFolders
        }
    }) {
        folders[path]?.let { runCatching { DocumentsContract.deleteDocument(context.contentResolver, it) } }
    }
    return MirrorResult(kept, keptBundles)
}

/**
 * Removes a game's old copies of its original files (original/, app/) once the Game Bridge
 * folder's copy holds every file in them: info.txt is written without them first, so a backup
 * cut off between the two never lists a file that is gone.
 */
internal fun Backups.removeOldCopies(
    context: Context,
    tree: Uri,
    game: Saved,
    copied: Map<Drive, MirrorResult>,
) {
    val old = game.files.filterKeys { isOldCopy(it) }
    if (old.isEmpty()) return
    // The game's own file or folder (its original file, its iPhone game folder) in its drive's copy, wherever
    // Game Bridge moved it since: restore finds it there, so only it can stand in for an old copy.
    val placed =
        game.plan.place?.let { Games.current(context, it) }?.let { file ->
            copied.entries.firstOrNull { file.path.startsWith(it.key.folder.path + "/") }?.let { (drive, result) ->
                Triple(result, file.relativeTo(drive.folder).invariantSeparatorsPath, file.name)
            }
        }

    // The fingerprint the copy has for the same file (for unpacked copies).
    fun matches(
        path: String,
        size: Long,
    ): String? {
        val (result, folder, name) = placed ?: return null
        val listed =
            when {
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

    fun inCopy(
        path: String,
        size: Long,
    ): Boolean {
        val wanted = matches(path, size) ?: return false
        val (read, hash) = hashDocument(path) ?: return false
        return read == size && hash == wanted
    }

    fun groupInCopy(
        group: String,
        entries: List<Map.Entry<String, Long>>,
    ): Boolean {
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
    val gone =
        old.entries
            .groupBy { it.key.substringBefore('/') }
            .filter { (group, entries) ->
                groupInCopy(group, entries)
            }.keys
    if (gone.isEmpty()) return
    writeInfo(
        context,
        tree,
        game.folder,
        game.plan.header,
        game.files.filterKeys {
            it.substringBefore('/') !in gone
        },
        game.hashes,
    )
    gone.forEach { name ->
        find(
            context,
            tree,
            game.folder,
            name,
        )?.let { DocumentsContract.deleteDocument(context.contentResolver, it) }
    }
}

/** Writes a game's info.txt: its header, then each file's size and fingerprint. */
internal fun Backups.writeInfo(
    context: Context,
    tree: Uri,
    gameFolder: Uri,
    header: List<String>,
    files: Map<String, Long>,
    hashes: Map<String, String>,
) {
    val text =
        buildString {
            header.forEach(::appendLine)
            files.forEach { (path, size) -> appendLine("file=$size $path") }
            files.keys.forEach { path -> hashes[path]?.let { appendLine("hash=$it $path") } }
        }
    val target = child(context, tree, gameFolder, INFO, directory = false)
    context.contentResolver.openOutputStream(target, "wt")!!.use { it.write(text.toByteArray()) }
}
