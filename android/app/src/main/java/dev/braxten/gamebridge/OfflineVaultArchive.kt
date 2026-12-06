// Streaming GBVAULT1 archive reader and writer for offline vault export, import, and backups.
// Used by OfflineBridge.kt to share and restore Android and iPhone offline vaults identically.
// Uses the exact little-endian header format implemented in offline_engine/src/vault.rs.
// Main parts: exportFolderToStream, importStreamToFolder, and path/integer validation helpers.

package dev.braxten.gamebridge

import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.EOFException
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest

/**
 * Streams `GBVAULT1` vault archives directly to or from storage without buffering whole archives
 * in memory, keeping exported packs 100% compatible with the Rust offline engine.
 */
object OfflineVaultArchive {
    private val MAGIC = "GBVAULT1".toByteArray(StandardCharsets.US_ASCII)
    private const val VERSION = 1
    private const val CHUNK_BYTES = 64 * 1024
    private const val MAX_NAME_BYTES = 4096

    /** Streams every file under `vaultRoot` into `output`, returning written bytes and SHA-256 hex. */
    fun exportFolderToStream(
        vaultRoot: File,
        output: OutputStream,
        onBytes: (Long) -> Unit = {},
    ): Pair<Long, String> {
        val collected = collectVaultFiles(vaultRoot)
        val digest = MessageDigest.getInstance("SHA-256")
        var totalWritten = 0L
        val buffered = BufferedOutputStream(output, CHUNK_BYTES)

        fun writeAll(
            bytes: ByteArray,
            count: Int = bytes.size,
        ) {
            buffered.write(bytes, 0, count)
            digest.update(bytes, 0, count)
            totalWritten += count.toLong()
            onBytes(count.toLong())
        }

        val header = ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN)
        header.put(MAGIC)
        header.putInt(VERSION)
        header.putInt(collected.size)
        writeAll(header.array())

        val chunk = ByteArray(CHUNK_BYTES)
        for ((relativePath, file) in collected) {
            val nameBytes = relativePath.toByteArray(StandardCharsets.UTF_8)
            val meta =
                ByteBuffer
                    .allocate(4 + nameBytes.size + 8)
                    .order(ByteOrder.LITTLE_ENDIAN)
                    .putInt(nameBytes.size)
                    .put(nameBytes)
                    .putLong(file.length())
                    .array()
            writeAll(meta)
            file.inputStream().use { input ->
                var remaining = file.length()
                while (remaining > 0L) {
                    val want = minOf(remaining, chunk.size.toLong()).toInt()
                    val count = input.read(chunk, 0, want)
                    if (count <= 0) throw EOFException("unexpected end of file while reading $relativePath")
                    writeAll(chunk, count)
                    remaining -= count.toLong()
                }
            }
        }
        buffered.flush()
        return totalWritten to digestHex(digest)
    }

    /** Extracts a `GBVAULT1` archive into a staging folder and atomically replaces `targetRoot`. */
    fun importStreamToFolder(
        input: InputStream,
        targetRoot: File,
    ): Long {
        val stream = BufferedInputStream(input, CHUNK_BYTES)
        val header = readExact(stream, 16)
        for (index in MAGIC.indices) {
            if (header[index] != MAGIC[index]) {
                throw IllegalArgumentException("Not a Game Bridge offline pack.")
            }
        }
        val wrapped = ByteBuffer.wrap(header).order(ByteOrder.LITTLE_ENDIAN)
        wrapped.position(8)
        val version = wrapped.int
        if (version != VERSION) {
            throw IllegalArgumentException("Unsupported offline pack version $version.")
        }
        val fileCount = wrapped.int
        if (fileCount < 0 || fileCount > 500_000) {
            throw IllegalArgumentException("Offline pack entry count is invalid.")
        }
        val parent = targetRoot.parentFile ?: throw IllegalArgumentException("Invalid target folder.")
        parent.mkdirs()
        val stamp = System.currentTimeMillis()
        val staging = File(parent, ".gamebridge-offline-import-$stamp").apply { deleteRecursively() }
        staging.mkdirs()

        var totalBytes = 0L
        try {
            val chunk = ByteArray(CHUNK_BYTES)
            for (index in 0 until fileCount) {
                val nameLength = ByteBuffer.wrap(readExact(stream, 4)).order(ByteOrder.LITTLE_ENDIAN).int
                if (nameLength <= 0 || nameLength > MAX_NAME_BYTES) {
                    throw IllegalArgumentException("Invalid entry name length in offline pack.")
                }
                val relativePath = String(readExact(stream, nameLength), StandardCharsets.UTF_8)
                if (!isSafeRelativePath(relativePath)) {
                    throw IllegalArgumentException("Unsafe path in offline pack: $relativePath")
                }
                val fileSize = ByteBuffer.wrap(readExact(stream, 8)).order(ByteOrder.LITTLE_ENDIAN).long
                if (fileSize < 0L) {
                    throw IllegalArgumentException("Negative file size in offline pack.")
                }
                val destination = File(staging, relativePath)
                destination.parentFile?.mkdirs()
                destination.outputStream().use { fileOutput ->
                    var remaining = fileSize
                    while (remaining > 0L) {
                        val want = minOf(remaining, chunk.size.toLong()).toInt()
                        val read = stream.read(chunk, 0, want)
                        if (read <= 0) throw EOFException("Offline pack ended early while reading $relativePath")
                        fileOutput.write(chunk, 0, read)
                        remaining -= read.toLong()
                        totalBytes += read.toLong()
                    }
                    fileOutput.fd.sync()
                }
            }
            if (!File(staging, "index.bin").isFile && !File(staging, "config.json").isFile) {
                throw IllegalArgumentException("Offline pack is missing its vault index.")
            }
        } catch (failure: Throwable) {
            staging.deleteRecursively()
            throw failure
        }

        val previous = File(parent, ".gamebridge-offline-previous-$stamp").apply { deleteRecursively() }
        val hadExisting = targetRoot.exists()
        if (hadExisting && !targetRoot.renameTo(previous)) {
            staging.deleteRecursively()
            throw IllegalStateException("Could not replace the existing offline vault.")
        }
        if (!staging.renameTo(targetRoot)) {
            if (hadExisting) previous.renameTo(targetRoot)
            staging.deleteRecursively()
            throw IllegalStateException("Could not activate the imported offline vault.")
        }
        if (hadExisting) previous.deleteRecursively()
        return totalBytes
    }

    /** Formats a `MessageDigest` as lowercase hexadecimal text. */
    fun digestHex(digest: MessageDigest): String = digest.digest().joinToString("") { "%02x".format(it) }

    private fun collectVaultFiles(vaultRoot: File): List<Pair<String, File>> {
        if (!vaultRoot.isDirectory) return emptyList()
        val entries = ArrayList<Pair<String, File>>()
        vaultRoot.walkTopDown().forEach { file ->
            if (!file.isFile) return@forEach
            val relative = file.relativeTo(vaultRoot).invariantSeparatorsPath
            if (relative.endsWith(".tmp") || relative.startsWith(".")) return@forEach
            entries += relative to file
        }
        entries.sortBy { it.first }
        return entries
    }

    private fun isSafeRelativePath(path: String): Boolean {
        if (path.isEmpty() || path.startsWith("/") || '\\' in path) return false
        return path.split('/').none { part -> part.isEmpty() || part == "." || part == ".." }
    }

    private fun readExact(
        input: InputStream,
        length: Int,
    ): ByteArray {
        val output = ByteArray(length)
        var offset = 0
        while (offset < length) {
            val count = input.read(output, offset, length - offset)
            if (count <= 0) throw EOFException("Unexpected end of offline pack stream.")
            offset += count
        }
        return output
    }
}
