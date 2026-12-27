// Live Android HTTP/HTTPS transport used only during iPhone Record mode.
// Used by IosGameActivity.kt when ios/src/loader/android.rs performs an online request to record.
// Uses Android's standard HttpURLConnection / HttpsURLConnection (preserving system TLS/CAs).
// Main parts: perform() request runner, header decoding, and binary response envelope encoder.

package dev.braxten.gamebridge

import android.os.SystemClock
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import java.net.UnknownHostException
import java.nio.charset.StandardCharsets
import java.util.concurrent.atomic.AtomicInteger

/**
 * Executes one live HTTP/HTTPS request for an iPhone game in Record mode and encodes the status,
 * headers, and body into a compact big-endian byte array for `ios/src/loader/android.rs`.
 */
object OfflineIosHttp {
    private const val MAX_BODY_BYTES = 64 * 1024 * 1024
    private val activeRequests = AtomicInteger(0)

    /** True while any live iPhone Record HTTP request is currently in flight. */
    fun hasActiveRequests(): Boolean = activeRequests.get() > 0

    class Transfer(
        val idleMillis: Int,
        val resourceMillis: Int,
        val destination: String?,
        val progress: (Long, Long, Long) -> Boolean,
    ) {
        private val deadline = SystemClock.elapsedRealtime() + resourceMillis

        fun timeout(): Int {
            val remaining = deadline - SystemClock.elapsedRealtime()
            if (remaining <= 0) throw SocketTimeoutException()
            return minOf(idleMillis.toLong(), remaining).toInt()
        }
    }

    private class CannotWriteFile : IOException()

    fun perform(
        method: String,
        urlString: String,
        headerLines: String,
        body: ByteArray?,
        transfer: Transfer,
    ): ByteArray? {
        activeRequests.incrementAndGet()
        var connection: HttpURLConnection? = null
        return try {
            val parsed = URL(urlString)
            val scheme = parsed.protocol.lowercase()
            if (scheme != "http" && scheme != "https") return null
            connection =
                (parsed.openConnection() as HttpURLConnection).apply {
                    requestMethod = method.ifBlank { "GET" }
                    // The game's side follows them itself, with the cookies on the way.
                    instanceFollowRedirects = false
                    connectTimeout = transfer.timeout()
                    readTimeout = transfer.timeout()
                    useCaches = false
                    doInput = true
                }
            applyRequestHeaders(connection, headerLines)
            if (body != null && body.isNotEmpty() && method != "GET" && method != "HEAD") {
                connection.doOutput = true
                connection.setFixedLengthStreamingMode(body.size)
                connection.outputStream.use { output -> output.write(body) }
            }
            val status = connection.responseCode
            val responseHeaders = collectResponseHeaders(connection)
            val responseBody =
                if (method == "HEAD") {
                    ByteArray(0)
                } else {
                    val stream = if (status >= 400) connection.errorStream else connection.inputStream
                    val destination = transfer.destination
                    if (destination == null) {
                        readBounded(stream, transfer) ?: return null
                    } else {
                        if (!download(stream, destination, connection.contentLengthLong, transfer)) return null
                        ByteArray(0)
                    }
                }
            transfer.timeout()
            encodeResponse(status, responseHeaders, responseBody)
        } catch (_: SocketTimeoutException) {
            encodeResponse(-1001, emptyList(), ByteArray(0))
        } catch (_: UnknownHostException) {
            encodeResponse(-1003, emptyList(), ByteArray(0))
        } catch (_: CannotWriteFile) {
            encodeResponse(-3003, emptyList(), ByteArray(0))
        } catch (_: IOException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        } finally {
            connection?.disconnect()
            activeRequests.decrementAndGet()
        }
    }

    private fun download(
        input: InputStream?,
        destination: String,
        expected: Long,
        transfer: Transfer,
    ): Boolean {
        if (input == null) return true
        return input.use { stream ->
            val output = fileOperation { File(destination).outputStream() }
            try {
                val chunk = ByteArray(64 * 1024)
                var total = 0L
                while (true) {
                    transfer.timeout()
                    val count = stream.read(chunk)
                    if (count < 0) break
                    fileOperation { output.write(chunk, 0, count) }
                    total += count
                    if (!transfer.progress(count.toLong(), total, expected)) return false
                }
                true
            } finally {
                fileOperation { output.close() }
            }
        }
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

    private fun readBounded(
        input: InputStream?,
        transfer: Transfer,
    ): ByteArray? {
        if (input == null) return ByteArray(0)
        return input.use { stream ->
            val output = ByteArrayOutputStream()
            val chunk = ByteArray(16 * 1024)
            var total = 0
            while (true) {
                transfer.timeout()
                val count = stream.read(chunk)
                if (count < 0) break
                total += count
                if (total > MAX_BODY_BYTES) return null
                output.write(chunk, 0, count)
            }
            output.toByteArray()
        }
    }

    private fun encodeResponse(
        status: Int,
        headers: List<Pair<String, String>>,
        body: ByteArray,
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
        out.writeInt(body.size)
        out.write(body)
        out.flush()
        return raw.toByteArray()
    }
}
