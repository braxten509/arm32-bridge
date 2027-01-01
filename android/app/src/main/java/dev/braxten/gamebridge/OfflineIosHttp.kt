// Asks web servers for iPhone games with internet access: over https, or plain http where a server has no https.
//
// Used by IosGameActivity.kt when ios/src/loader/android_http.rs performs an online request.
// Uses Android's standard HttpURLConnection / HttpsURLConnection and IosHttpNatives.
//
// Main parts: IosHttpNatives, Transfer state and pause-aware clock, perform() and ask(), streaming uploads,
// streaming/spooled response readers, resumable file downloads, and wire encoding.

package dev.braxten.gamebridge

import android.os.SystemClock
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.MalformedURLException
import java.net.SocketTimeoutException
import java.net.URL
import java.net.UnknownHostException
import java.nio.charset.StandardCharsets
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/** Native callbacks owned by `ios/src/loader/android_http.rs`; only invoked while Rust drives a request. */
internal object IosHttpNatives {
    external fun waitIfSuspended(transferId: Long): Boolean

    external fun isSuspended(transferId: Long): Boolean

    external fun isCancelled(transferId: Long): Boolean

    external fun readUpload(
        transferId: Long,
        buffer: ByteArray,
    ): Int

    external fun resetUpload(transferId: Long): Boolean

    external fun onHeaders(
        transferId: Long,
        status: Int,
        encodedHeaders: ByteArray,
        expectedLength: Long,
    ): Int

    external fun onChunk(
        transferId: Long,
        chunk: ByteArray?,
        length: Int,
    ): Int
}

/**
 * Executes one live HTTP/HTTPS request for an iPhone game with internet access, supporting streamed
 * uploads, streamed or disk-spooled large responses, suspend/resume, cancellation, and resumable downloads.
 */
object OfflineIosHttp {
    private const val CHUNK_BYTES = 64 * 1024
    private const val SPOOL_THRESHOLD_BYTES = 1024 * 1024
    private const val FLAG_STREAM_UPLOAD = 1 shl 0
    private const val FLAG_STREAM_RESPONSE = 1 shl 1
    private const val FLAG_RECORD_SPOOL = 1 shl 2
    private const val HEADER_DISCARD_CHUNKS = 1
    private const val RESULT_CANCELLED = -999
    private const val RESULT_TIMEOUT = -1001
    private const val RESULT_RESTART_FROM_ZERO = -2060

    /** How long a server may take to answer over https before it is asked as the game wrote it. */
    private const val SECURE_CONNECT_MILLISECONDS = 5_000

    private val nextSpool = AtomicLong(1L)
    private val activeConnections = ConcurrentHashMap<Long, HttpURLConnection>()

    class Transfer(
        val idleMillis: Int,
        val resourceMillis: Int,
        val destination: String?,
        val spoolFolder: String?,
        val task: Long,
        val transferId: Long,
        val uploadLength: Long,
        val resumeOffset: Long,
        flags: Int,
        val progress: (Long, Long, Long) -> Boolean,
    ) {
        val streamUpload: Boolean = (flags and FLAG_STREAM_UPLOAD) != 0
        val streamResponse: Boolean = (flags and FLAG_STREAM_RESPONSE) != 0
        val recordSpool: Boolean = (flags and FLAG_RECORD_SPOOL) != 0

        private var activeMillis = 0L
        private var lastTick = SystemClock.elapsedRealtime()

        fun waitIfSuspended(): Boolean {
            if (transferId == 0L) return true
            val now = SystemClock.elapsedRealtime()
            activeMillis += (now - lastTick).coerceAtLeast(0L)
            val keepGoing = IosHttpNatives.waitIfSuspended(transferId)
            lastTick = SystemClock.elapsedRealtime()
            return keepGoing
        }

        fun isSuspended(): Boolean = transferId != 0L && IosHttpNatives.isSuspended(transferId)

        fun isCancelled(): Boolean = transferId != 0L && IosHttpNatives.isCancelled(transferId)

        fun timeout(): Int {
            val now = SystemClock.elapsedRealtime()
            activeMillis += (now - lastTick).coerceAtLeast(0L)
            lastTick = now
            val remaining = resourceMillis.toLong() - activeMillis
            if (remaining <= 0L) throw SocketTimeoutException()
            return minOf(idleMillis.toLong(), remaining).toInt().coerceAtLeast(1)
        }
    }

    private class CannotWriteFile : IOException()

    private class TransferCancelled : IOException()

    private class UploadStreamFailed : IOException()

    /** The server can't be asked over https (`always`), or only refuses this one request there. */
    private class NoSecureServer(
        val always: Boolean,
    ) : IOException()

    /** Servers found to have no https while the game runs, so each is tried only once. */
    private val plainServers = ConcurrentHashMap.newKeySet<String>()

    /** Interrupts an in-flight connection for `task` so blocked reads wake immediately on cancel. */
    fun cancel(task: Long) {
        activeConnections.remove(task)?.disconnect()
    }

    fun perform(
        method: String,
        urlString: String,
        headerLines: String,
        body: ByteArray?,
        transfer: Transfer,
    ): ByteArray? {
        val asked =
            try {
                URL(urlString)
            } catch (_: MalformedURLException) {
                return null
            }
        val secure = secureAddress(asked) ?: return ask(method, asked, headerLines, body, transfer)
        return try {
            ask(method, secure, headerLines, body, transfer, instead = asked)
        } catch (missing: NoSecureServer) {
            if (transfer.streamUpload && !IosHttpNatives.resetUpload(transfer.transferId)) {
                return encodeResponse(-1021, emptyList(), ByteArray(0), null)
            }
            val answer = ask(method, asked, headerLines, body, transfer)
            // A lost network fails both ways and says nothing about the server. Failures have a status below zero.
            if (missing.always && answer != null && answer[0] >= 0) plainServers += asked.host
            answer
        }
    }

    /** The https address to try in place of a plain one; null when it is to be asked as it is. */
    private fun secureAddress(asked: URL): URL? {
        if (!asked.protocol.equals("http", ignoreCase = true) || asked.port !in listOf(-1, 80)) return null
        // A server on this phone or given by number has no certificate to show.
        val byNumber = asked.host.contains(':') || asked.host.all { it.isDigit() || it == '.' }
        if (byNumber || asked.host.equals("localhost", ignoreCase = true) || asked.host in plainServers) return null
        return URL("https", asked.host, asked.file)
    }

    /** Connects over https in place of `asked`; nothing of the game's request was sent when this fails. */
    private fun connectSecurely(connection: HttpURLConnection) {
        connection.connectTimeout = minOf(connection.connectTimeout, SECURE_CONNECT_MILLISECONDS)
        try {
            connection.connect()
        } catch (_: IOException) {
            throw NoSecureServer(always = true)
        }
    }

    /** Gives up on https when it only sends back to the plain address, or refuses what that may still give. */
    private fun checkSecureAnswer(
        method: String,
        connection: HttpURLConnection,
        asked: URL,
    ) {
        val status = connection.responseCode
        val sentBack = status in 300..399 && connection.getHeaderField("Location") == asked.toString()
        val refused = status >= 400 && (method == "GET" || method == "HEAD")
        if (sentBack || refused) throw NoSecureServer(always = sentBack)
    }

    /** One request to `address`; `instead` is the plain address it stands in for, if any. */
    private fun ask(
        method: String,
        address: URL,
        headerLines: String,
        body: ByteArray?,
        transfer: Transfer,
        instead: URL? = null,
    ): ByteArray? {
        var connection: HttpURLConnection? = null
        return try {
            val scheme = address.protocol.lowercase()
            if (scheme != "http" && scheme != "https") return null
            if (!transfer.waitIfSuspended()) throw TransferCancelled()
            connection =
                (address.openConnection() as HttpURLConnection).apply {
                    requestMethod = method.ifBlank { "GET" }
                    // The game's side follows them itself, with the cookies on the way.
                    instanceFollowRedirects = false
                    connectTimeout = transfer.timeout()
                    readTimeout = transfer.timeout()
                    useCaches = false
                    doInput = true
                }
            if (transfer.task != 0L) activeConnections[transfer.task] = connection
            applyRequestHeaders(connection, headerLines)
            val sendsBody =
                method != "GET" && method != "HEAD" && (transfer.streamUpload || (body != null && body.isNotEmpty()))
            if (sendsBody) {
                connection.doOutput = true
                if (transfer.streamUpload) {
                    if (transfer.uploadLength >= 0L) {
                        connection.setFixedLengthStreamingMode(transfer.uploadLength)
                    } else {
                        connection.setChunkedStreamingMode(CHUNK_BYTES)
                    }
                } else if (body != null) {
                    connection.setFixedLengthStreamingMode(body.size)
                }
            }
            if (instead != null) connectSecurely(connection)
            if (connection.doOutput) {
                connection.outputStream.use { output ->
                    if (transfer.streamUpload) {
                        writeStreamedUpload(output, transfer)
                    } else if (body != null) {
                        output.write(body)
                    }
                }
            }
            val status = connection.responseCode
            if (instead != null) checkSecureAnswer(method, connection, instead)
            val responseHeaders = collectResponseHeaders(connection)
            val contentLength = connection.contentLengthLong
            val isRedirect =
                status in listOf(301, 302, 303, 307, 308) &&
                    responseHeaders.any { (name, value) ->
                        name.equals("Location", ignoreCase = true) &&
                            value.isNotEmpty()
                    }
            val destination = transfer.destination
            var appendDownload = false
            var downloadExpectedTotal = contentLength
            if (destination != null && !isRedirect) {
                if (transfer.resumeOffset > 0L && status == 416) {
                    return encodeResponse(RESULT_RESTART_FROM_ZERO, responseHeaders, ByteArray(0), null)
                }
                val targetFile = File(destination)
                val actualLength = if (targetFile.isFile) targetFile.length() else -1L
                val range = if (status == 206) parseContentRange(responseHeaders) else null
                appendDownload =
                    transfer.resumeOffset > 0L &&
                    status == 206 &&
                    actualLength == transfer.resumeOffset &&
                    range?.first == transfer.resumeOffset
                if (transfer.resumeOffset > 0L && status == 206 && !appendDownload && range?.first != 0L) {
                    return encodeResponse(RESULT_RESTART_FROM_ZERO, responseHeaders, ByteArray(0), null)
                }
                downloadExpectedTotal =
                    when {
                        range?.second != null -> range.second!!
                        contentLength < 0L -> -1L
                        appendDownload -> transfer.resumeOffset + contentLength
                        else -> contentLength
                    }
            }
            var headerOutcome = 0
            if (transfer.transferId != 0L && !isRedirect) {
                headerOutcome =
                    IosHttpNatives.onHeaders(
                        transfer.transferId,
                        status,
                        encodeHeaders(responseHeaders),
                        if (destination != null) downloadExpectedTotal else contentLength,
                    )
                if (headerOutcome == RESULT_CANCELLED) throw TransferCancelled()
                if (headerOutcome == RESULT_TIMEOUT) throw SocketTimeoutException()
                if (headerOutcome < 0) throw TransferCancelled()
            }
            var spooledPath: String? = null
            val responseBody =
                if (method == "HEAD") {
                    ByteArray(0)
                } else {
                    val stream = if (status >= 400) connection.errorStream else connection.inputStream
                    if (destination != null && !isRedirect) {
                        if (!download(stream, destination, downloadExpectedTotal, appendDownload, transfer)) {
                            if (transfer.isCancelled()) throw TransferCancelled()
                            return null
                        }
                        ByteArray(0)
                    } else if (transfer.streamResponse && !isRedirect && transfer.transferId != 0L) {
                        val deliverData = headerOutcome != HEADER_DISCARD_CHUNKS
                        spooledPath = readStreaming(stream, contentLength, transfer, deliverData)
                        ByteArray(0)
                    } else {
                        val read = readUnlimited(stream, transfer)
                        spooledPath = read.second
                        read.first
                    }
                }
            try {
                transfer.timeout()
            } catch (late: SocketTimeoutException) {
                // Nobody will hear of a copy made for an answer that came too late.
                spooledPath?.let { File(it).delete() }
                throw late
            }
            encodeResponse(status, responseHeaders, responseBody, spooledPath)
        } catch (missing: NoSecureServer) {
            throw missing
        } catch (_: TransferCancelled) {
            encodeResponse(-999, emptyList(), ByteArray(0), null)
        } catch (_: UploadStreamFailed) {
            encodeResponse(-1021, emptyList(), ByteArray(0), null)
        } catch (_: SocketTimeoutException) {
            encodeResponse(-1001, emptyList(), ByteArray(0), null)
        } catch (_: UnknownHostException) {
            encodeResponse(-1003, emptyList(), ByteArray(0), null)
        } catch (_: CannotWriteFile) {
            encodeResponse(-3003, emptyList(), ByteArray(0), null)
        } catch (_: IOException) {
            if (transfer.isCancelled()) {
                encodeResponse(-999, emptyList(), ByteArray(0), null)
            } else {
                null
            }
        } catch (_: IllegalArgumentException) {
            null
        } finally {
            if (transfer.task != 0L && connection != null) {
                activeConnections.remove(transfer.task, connection)
            }
            connection?.disconnect()
        }
    }

    private fun writeStreamedUpload(
        output: OutputStream,
        transfer: Transfer,
    ) {
        val chunk = ByteArray(CHUNK_BYTES)
        while (true) {
            if (!transfer.waitIfSuspended()) throw TransferCancelled()
            transfer.timeout()
            val count = IosHttpNatives.readUpload(transfer.transferId, chunk)
            if (count == 0) break
            if (count < 0) {
                if (transfer.isCancelled()) throw TransferCancelled()
                throw UploadStreamFailed()
            }
            output.write(chunk, 0, count)
        }
    }

    private fun readChunkPauseAware(
        stream: InputStream,
        chunk: ByteArray,
        offset: Int,
        length: Int,
        transfer: Transfer,
    ): Int {
        while (true) {
            if (!transfer.waitIfSuspended()) throw TransferCancelled()
            transfer.timeout()
            try {
                return stream.read(chunk, offset, length)
            } catch (timeout: SocketTimeoutException) {
                if (transfer.isCancelled()) throw TransferCancelled()
                if (transfer.isSuspended()) continue
                throw timeout
            }
        }
    }

    private fun download(
        input: InputStream?,
        destination: String,
        expectedTotal: Long,
        append: Boolean,
        transfer: Transfer,
    ): Boolean {
        if (input == null) return true
        return input.use { stream ->
            val output = fileOperation { FileOutputStream(File(destination), append) }
            try {
                val chunk = ByteArray(CHUNK_BYTES)
                var total = if (append) transfer.resumeOffset else 0L
                while (true) {
                    val count = readChunkPauseAware(stream, chunk, 0, chunk.size, transfer)
                    if (count < 0) break
                    fileOperation { output.write(chunk, 0, count) }
                    total += count
                    if (!transfer.progress(count.toLong(), total, expectedTotal)) return false
                }
                true
            } finally {
                fileOperation { output.close() }
            }
        }
    }

    private fun parseContentRange(headers: List<Pair<String, String>>): Pair<Long, Long?>? {
        val raw =
            headers.firstOrNull { (name, _) -> name.equals("Content-Range", ignoreCase = true) }?.second
                ?: return null
        val trimmed = raw.trim()
        if (!trimmed.startsWith("bytes ", ignoreCase = true)) return null
        val spec = trimmed.substring(6).trim()
        val slash = spec.indexOf('/')
        val rangePart = if (slash >= 0) spec.substring(0, slash).trim() else spec
        val totalPart = if (slash >= 0) spec.substring(slash + 1).trim() else "*"
        val dash = rangePart.indexOf('-')
        if (dash <= 0) return null
        val start = rangePart.substring(0, dash).trim().toLongOrNull() ?: return null
        if (start < 0L) return null
        val total = if (totalPart == "*") null else totalPart.toLongOrNull()?.takeIf { it >= 0L }
        return start to total
    }

    private fun checkChunkStatus(status: Int) {
        if (status == RESULT_TIMEOUT) throw SocketTimeoutException()
        if (status < 0) throw TransferCancelled()
    }

    private fun readStreaming(
        input: InputStream?,
        expectedLength: Long,
        transfer: Transfer,
        deliverData: Boolean,
    ): String? {
        if (input == null) return null
        val spoolFile =
            if (transfer.recordSpool && transfer.spoolFolder != null) {
                createSpoolFile(transfer.spoolFolder)
            } else {
                null
            }
        val spoolOut = spoolFile?.let { fileOperation { FileOutputStream(it) } }
        var finished = false
        try {
            input.use { stream ->
                val chunk = ByteArray(CHUNK_BYTES)
                val coalesceSmall = deliverData && expectedLength in 1L..CHUNK_BYTES.toLong()
                var buffered = 0
                while (true) {
                    val count = readChunkPauseAware(stream, chunk, buffered, chunk.size - buffered, transfer)
                    if (count < 0) {
                        if (buffered > 0) {
                            spoolOut?.let { out -> fileOperation { out.write(chunk, 0, buffered) } }
                            val payload = if (deliverData) chunk else null
                            checkChunkStatus(IosHttpNatives.onChunk(transfer.transferId, payload, buffered))
                        }
                        break
                    }
                    buffered += count
                    val ready = !coalesceSmall || buffered >= expectedLength.toInt() || buffered == chunk.size
                    if (ready) {
                        spoolOut?.let { out -> fileOperation { out.write(chunk, 0, buffered) } }
                        val payload = if (deliverData) chunk else null
                        checkChunkStatus(IosHttpNatives.onChunk(transfer.transferId, payload, buffered))
                        buffered = 0
                    }
                }
            }
            finished = true
            return spoolFile?.path
        } finally {
            spoolOut?.let { out ->
                try {
                    out.close()
                } catch (_: IOException) {
                }
            }
            if (!finished) {
                spoolFile?.delete()
            }
        }
    }

    /** Reads a non-streamed response without an artificial size cap, spooling bodies above 1 MB to disk. */
    private fun readUnlimited(
        input: InputStream?,
        transfer: Transfer,
    ): Pair<ByteArray, String?> {
        if (input == null) return ByteArray(0) to null
        var memory: ByteArrayOutputStream? = ByteArrayOutputStream()
        var spoolFile: File? = null
        var spoolOut: FileOutputStream? = null
        var total = 0L
        var finished = false
        try {
            input.use { stream ->
                val chunk = ByteArray(CHUNK_BYTES)
                while (true) {
                    val count = readChunkPauseAware(stream, chunk, 0, chunk.size, transfer)
                    if (count < 0) break
                    total += count
                    val currentOut = spoolOut
                    if (currentOut != null) {
                        fileOperation { currentOut.write(chunk, 0, count) }
                    } else if (total > SPOOL_THRESHOLD_BYTES && transfer.spoolFolder != null) {
                        val file = createSpoolFile(transfer.spoolFolder)
                        val out = fileOperation { FileOutputStream(file) }
                        spoolFile = file
                        spoolOut = out
                        val existing = memory?.toByteArray() ?: ByteArray(0)
                        memory = null
                        fileOperation {
                            if (existing.isNotEmpty()) out.write(existing)
                            out.write(chunk, 0, count)
                        }
                    } else {
                        memory?.write(chunk, 0, count)
                    }
                }
            }
            finished = true
            return if (spoolFile != null) {
                ByteArray(0) to spoolFile.path
            } else {
                (memory?.toByteArray() ?: ByteArray(0)) to null
            }
        } finally {
            spoolOut?.let { out ->
                try {
                    out.close()
                } catch (_: IOException) {
                }
            }
            if (!finished) {
                spoolFile?.delete()
            }
        }
    }

    private fun createSpoolFile(folder: String): File {
        val directory = File(folder)
        directory.mkdirs()
        val id = nextSpool.getAndIncrement()
        return File(directory, "gb-spool-${android.os.Process.myPid()}-$id")
    }

    private inline fun <T> fileOperation(action: () -> T): T =
        try {
            action()
        } catch (_: IOException) {
            throw CannotWriteFile()
        }

    private fun applyRequestHeaders(
        connection: HttpURLConnection,
        headerLines: String,
    ) {
        if (headerLines.isEmpty()) return
        for (line in headerLines.split('\n')) {
            val separator = line.indexOf(':')
            if (separator <= 0) continue
            val name = line.substring(0, separator).trim()
            val value = line.substring(separator + 1).trim()
            if (name.isEmpty() || name.equals("Host", ignoreCase = true) ||
                name.equals("Content-Length", ignoreCase = true)
            ) {
                continue
            }
            connection.addRequestProperty(name, value)
        }
    }

    private fun collectResponseHeaders(connection: HttpURLConnection): List<Pair<String, String>> {
        val result = ArrayList<Pair<String, String>>()
        for ((name, values) in connection.headerFields) {
            if (name == null || values == null) continue
            for (value in values) {
                result += name to value
            }
        }
        return result
    }

    private fun encodeHeaders(headers: List<Pair<String, String>>): ByteArray {
        val raw = ByteArrayOutputStream(64)
        val out = DataOutputStream(raw)
        out.writeInt(headers.size)
        for ((name, value) in headers) {
            val nameBytes = name.toByteArray(StandardCharsets.UTF_8)
            val valueBytes = value.toByteArray(StandardCharsets.UTF_8)
            out.writeInt(nameBytes.size)
            out.write(nameBytes)
            out.writeInt(valueBytes.size)
            out.write(valueBytes)
        }
        out.flush()
        return raw.toByteArray()
    }

    private fun encodeResponse(
        status: Int,
        headers: List<Pair<String, String>>,
        body: ByteArray,
        spooledPath: String?,
    ): ByteArray {
        val raw = ByteArrayOutputStream(64 + body.size)
        val out = DataOutputStream(raw)
        out.writeInt(status)
        out.writeInt(headers.size)
        for ((name, value) in headers) {
            val nameBytes = name.toByteArray(StandardCharsets.UTF_8)
            val valueBytes = value.toByteArray(StandardCharsets.UTF_8)
            out.writeInt(nameBytes.size)
            out.write(nameBytes)
            out.writeInt(valueBytes.size)
            out.write(valueBytes)
        }
        if (spooledPath != null) {
            val pathBytes = spooledPath.toByteArray(StandardCharsets.UTF_8)
            out.writeInt(-1)
            out.writeInt(pathBytes.size)
            out.write(pathBytes)
        } else {
            out.writeInt(body.size)
            out.write(body)
        }
        out.flush()
        return raw.toByteArray()
    }
}
