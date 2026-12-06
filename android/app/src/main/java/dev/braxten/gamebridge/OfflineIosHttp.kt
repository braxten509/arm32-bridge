// Live Android HTTP/HTTPS transport used only during iPhone Record mode.
// Used by IosGameActivity.kt when ios/src/loader/android.rs performs an online request to record.
// Uses Android's standard HttpURLConnection / HttpsURLConnection (preserving system TLS/CAs).
// Main parts: perform() request runner, header decoding, and binary response envelope encoder.

package dev.braxten.gamebridge

import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets
import java.util.concurrent.atomic.AtomicInteger

/**
 * Executes one live HTTP/HTTPS request for an iPhone game in Record mode and encodes the status,
 * headers, and body into a compact big-endian byte array for `ios/src/loader/android.rs`.
 */
object OfflineIosHttp {
    private const val CONNECT_TIMEOUT_MILLIS = 15_000
    private const val READ_TIMEOUT_MILLIS = 20_000
    private const val MAX_BODY_BYTES = 64 * 1024 * 1024
    private val activeRequests = AtomicInteger(0)

    /** True while any live iPhone Record HTTP request is currently in flight. */
    fun hasActiveRequests(): Boolean = activeRequests.get() > 0

    fun perform(
        method: String,
        urlString: String,
        headerLines: String,
        body: ByteArray?,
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
                    instanceFollowRedirects = true
                    connectTimeout = CONNECT_TIMEOUT_MILLIS
                    readTimeout = READ_TIMEOUT_MILLIS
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
            val stream =
                if (status >= 400) {
                    connection.errorStream ?: connection.inputStream
                } else {
                    connection.inputStream
                }
            val responseBody = if (method == "HEAD") ByteArray(0) else readBounded(stream) ?: return null
            val responseHeaders = collectResponseHeaders(connection)
            encodeResponse(status, responseHeaders, responseBody)
        } catch (_: Throwable) {
            null
        } finally {
            connection?.disconnect()
            activeRequests.decrementAndGet()
        }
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

    private fun readBounded(input: InputStream?): ByteArray? {
        if (input == null) return ByteArray(0)
        return input.use { stream ->
            val output = ByteArrayOutputStream()
            val chunk = ByteArray(16 * 1024)
            var total = 0
            while (true) {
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
