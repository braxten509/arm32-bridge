// Per-frame registry, origin-bound message authentication, async script waits, and body staging.
//
// Used by IosWebPage.kt to keep frame identity, secrets, and uploads bound to Chromium's reported
// sourceOrigin and JavaScriptReplyProxy so foreign iframes cannot spoof another frame.
//
// Main parts: FrameHandle and FrameMatch, message dispatch, body staging, async call waits, and lookups.

package dev.braxten.gamebridge

import android.net.Uri
import android.util.Base64
import androidx.webkit.JavaScriptExecutionException
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewOutcomeReceiver
import org.json.JSONArray
import java.io.ByteArrayOutputStream
import java.security.SecureRandom

/**
 * Manages all active `(world, frame)` handles, document secrets, async script waits, and staged
 * uploads for one `IosWebPage`.
 */
internal class IosWebFrames(
    private val page: IosWebPage,
    private val news: IosWebNews,
    private val answers: IosWebAnswers,
    private val hasWorlds: Boolean,
    private val hasMessages: Boolean,
) {
    companion object {
        const val OWN_WORLD = "0"
        const val MAIN_FRAME = "main"
        private const val LOST = "{\"e\":\"The page is gone\"}"
        private const val UNREADABLE = "{\"e\":\"The script can't run\"}"
        private const val CALL_SECRET_MARKER = "__GB_CALL_SECRET__"
        private const val LOCAL_ID_SHIFT = 1_048_576L
        private const val MAX_STAGED_BYTES = 32 * 1024 * 1024
        private val random = SecureRandom()
    }

    /** One live document inside one content world, bound to Chromium's reply proxy and origin. */
    class FrameHandle(
        val world: String,
        val frameKey: String,
        val documentId: Long,
        val secret: String,
        val document: String,
        val origin: String,
        val url: String,
        val isMainFrame: Boolean,
        val reply: JavaScriptReplyProxy,
    )

    /** Result of resolving a permission request's origin to a real frame only when unambiguous. */
    class FrameMatch(
        val isMainFrame: Boolean?,
        val frameKey: String,
        val url: String,
    )

    /** An in-flight async script call bound to its target world, reply proxy, origin, and secret. */
    private class Wait(
        val world: String,
        val frameKey: String,
        val reply: JavaScriptReplyProxy?,
        val origin: String,
        val callSecret: String,
        var page: String? = null,
    )

    /** In-progress chunked upload buffered only after passing the 32 MiB limit check. */
    private class StagedUpload(
        val serverId: Long,
        val documentId: Long,
        val origin: String,
        val method: String,
        val address: String,
        val contentType: String,
        val bytes: ByteArrayOutputStream = ByteArrayOutputStream(),
    )

    private val framesByKey = HashMap<Pair<String, String>, FrameHandle>()
    private val framesByReply = HashMap<Pair<String, JavaScriptReplyProxy>, FrameHandle>()
    private val documents = HashMap<Pair<String, String>, String>()
    private val begunPages = HashSet<String>()
    private val waiting = HashMap<String, Wait>()
    private val stagedUploads = HashMap<Long, StagedUpload>()
    private val refusedUploads = HashSet<Long>()
    private var stagedBytesInFlight = 0
    private var nextFrameNumber = 0L
    private var nextDocumentId = 0L

    /** Handles every message arriving on `gamebridgeHost` from any frame and content world. */
    fun heard(
        world: String,
        message: WebMessageCompat,
        sourceOrigin: Uri,
        isMainFrame: Boolean,
        reply: JavaScriptReplyProxy,
    ) {
        val text = message.data ?: return
        when {
            text.startsWith("hello") -> {
                handleHello(world, text.removePrefix("hello"), sourceOrigin, isMainFrame, reply)
            }

            text.startsWith("frameFocus:") -> {
                // Kept as a no-op unless authenticated; certain subframe lookup uses exact URLs.
                authenticatedHandle(world, reply, text.removePrefix("frameFocus:"))
            }

            text.startsWith("bodyStart:") -> {
                handleBodyStart(world, reply, text.removePrefix("bodyStart:"))
            }

            text.startsWith("bodyChunk:") -> {
                handleBodyChunk(world, reply, text.removePrefix("bodyChunk:"))
            }

            text.startsWith("bodyEnd:") -> {
                handleBodyEnd(world, reply, text.removePrefix("bodyEnd:"))
            }

            text.startsWith("bodyDrop:") -> {
                handleBodyDrop(world, reply, text.removePrefix("bodyDrop:"))
            }

            text.startsWith("cred:") -> {
                handleCredentials(world, reply, text.removePrefix("cred:"))
            }

            text.startsWith("mediaState:") -> {
                val (secret, rest) = splitSecret(text.removePrefix("mediaState:")) ?: return
                if (authenticatedHandle(world, reply, secret) == null) return
                val colon = rest.indexOf(':')
                if (colon <= 0) return
                val requestId = rest.substring(0, colon).toLongOrNull() ?: return
                val state = rest.substring(colon + 1).toIntOrNull() ?: 0
                page.onMediaState(requestId, state)
            }

            text.startsWith("message") -> {
                handleScriptMessage(world, text, sourceOrigin, isMainFrame, reply)
            }

            text.startsWith("result") -> {
                handleAsyncResult(world, text.removePrefix("result"), sourceOrigin, reply)
            }
        }
    }

    private fun handleHello(
        world: String,
        body: String,
        sourceOrigin: Uri,
        isMainFrame: Boolean,
        reply: JavaScriptReplyProxy,
    ) {
        // Never allow a page script to overwrite an already-registered document on the same reply proxy.
        if (framesByReply.containsKey(world to reply)) return
        val parts = body.split('\n', limit = 3)
        val secret = parts.getOrNull(0).orEmpty()
        val document = parts.getOrNull(1).orEmpty()
        val candidateHref = parts.getOrNull(2).orEmpty()
        if (secret.length < 16 || document.isEmpty()) return

        if (isMainFrame) {
            clearSubframesOfWorld(world)
            framesByKey[world to MAIN_FRAME]?.let { oldMain ->
                framesByReply.remove(world to oldMain.reply)
                if (world == OWN_WORLD) clearDocumentUploads(oldMain.documentId)
            }
        }
        val frameKey = if (isMainFrame) MAIN_FRAME else "f:${++nextFrameNumber}"
        val documentId = if (world == OWN_WORLD) ++nextDocumentId else 0L
        val originText = sourceOrigin.toString()
        val safeUrl = verifiedUrl(candidateHref, sourceOrigin, isMainFrame)
        val handle = FrameHandle(world, frameKey, documentId, secret, document, originText, safeUrl, isMainFrame, reply)
        framesByKey[world to frameKey] = handle
        framesByReply[world to reply] = handle
        documents[world to frameKey] = document
        begunPages.add(document)
        if (world == OWN_WORLD && documentId > 0L) {
            runCatching { reply.postMessage("doc:$documentId") }
        }
        val lost =
            waiting.filterValues {
                it.world == world &&
                    (isMainFrame || it.frameKey == frameKey) &&
                    it.page != null &&
                    it.page != document
            }
        lost.keys.forEach { lose(it) }
    }

    private fun clearSubframesOfWorld(world: String) {
        val removed = framesByKey.entries.filter { it.key.first == world && it.key.second != MAIN_FRAME }
        for ((key, handle) in removed) {
            framesByKey.remove(key)
            framesByReply.remove(world to handle.reply)
            documents.remove(key)
            if (world == OWN_WORLD) clearDocumentUploads(handle.documentId)
        }
    }

    private fun clearDocumentUploads(documentId: Long) {
        if (documentId <= 0L) return
        val iterator = stagedUploads.entries.iterator()
        while (iterator.hasNext()) {
            val (_, upload) = iterator.next()
            if (upload.documentId == documentId) {
                stagedBytesInFlight = (stagedBytesInFlight - upload.bytes.size()).coerceAtLeast(0)
                iterator.remove()
            }
        }
        news.clearDocumentBodies(page.token, documentId)
    }

    private fun authenticatedHandle(
        world: String,
        reply: JavaScriptReplyProxy,
        suppliedSecret: String,
    ): FrameHandle? {
        if (world != OWN_WORLD || suppliedSecret.isEmpty()) return null
        val handle = framesByReply[OWN_WORLD to reply] ?: return null
        return if (handle.secret == suppliedSecret) handle else null
    }

    private fun splitSecret(payload: String): Pair<String, String>? {
        val colon = payload.indexOf(':')
        if (colon <= 0) return null
        return payload.substring(0, colon) to payload.substring(colon + 1)
    }

    private fun serverBodyId(
        documentId: Long,
        localId: Long,
    ): Long? {
        if (documentId <= 0L || localId <= 0L || localId >= LOCAL_ID_SHIFT) return null
        return documentId * LOCAL_ID_SHIFT + localId
    }

    private fun handleBodyStart(
        world: String,
        reply: JavaScriptReplyProxy,
        payload: String,
    ) {
        val (secret, jsonText) = splitSecret(payload) ?: return
        val handle = authenticatedHandle(world, reply, secret) ?: return
        val parts = runCatching { JSONArray(jsonText) }.getOrNull() ?: return
        val localId = parts.optLong(0)
        val serverId = serverBodyId(handle.documentId, localId) ?: return
        val declaredSize = parts.optLong(4, -1L)
        if (declaredSize < 0L || declaredSize > MAX_STAGED_BYTES ||
            stagedBytesInFlight + declaredSize > MAX_STAGED_BYTES
        ) {
            refusedUploads.add(serverId)
            news.refuseBody(page.token, serverId)
            return
        }
        refusedUploads.remove(serverId)
        stagedUploads.remove(serverId)?.let { old ->
            stagedBytesInFlight = (stagedBytesInFlight - old.bytes.size()).coerceAtLeast(0)
        }
        stagedUploads[serverId] =
            StagedUpload(
                serverId = serverId,
                documentId = handle.documentId,
                origin = handle.origin,
                method = parts.optString(1, "POST"),
                address = parts.optString(2, ""),
                contentType = parts.optString(3, ""),
            )
    }

    private fun handleBodyChunk(
        world: String,
        reply: JavaScriptReplyProxy,
        payload: String,
    ) {
        val (secret, rest) = splitSecret(payload) ?: return
        val handle = authenticatedHandle(world, reply, secret) ?: return
        val colon = rest.indexOf(':')
        if (colon <= 0) return
        val localId = rest.substring(0, colon).toLongOrNull() ?: return
        val serverId = serverBodyId(handle.documentId, localId) ?: return
        if (serverId in refusedUploads) return
        val upload = stagedUploads[serverId] ?: return
        val chunk = runCatching { Base64.decode(rest.substring(colon + 1), Base64.DEFAULT) }.getOrNull() ?: return
        if (upload.bytes.size() + chunk.size > MAX_STAGED_BYTES ||
            stagedBytesInFlight + chunk.size > MAX_STAGED_BYTES
        ) {
            stagedUploads.remove(serverId)
            stagedBytesInFlight = (stagedBytesInFlight - upload.bytes.size()).coerceAtLeast(0)
            refusedUploads.add(serverId)
            news.refuseBody(page.token, serverId)
            return
        }
        upload.bytes.write(chunk)
        stagedBytesInFlight += chunk.size
    }

    private fun handleBodyEnd(
        world: String,
        reply: JavaScriptReplyProxy,
        payload: String,
    ) {
        val (secret, localText) = splitSecret(payload) ?: return
        val handle = authenticatedHandle(world, reply, secret) ?: return
        val localId = localText.toLongOrNull() ?: return
        val serverId = serverBodyId(handle.documentId, localId) ?: return
        if (refusedUploads.remove(serverId)) {
            runCatching { reply.postMessage("bodyAck:$localId:0:0") }
            return
        }
        val upload = stagedUploads.remove(serverId)
        if (upload == null) {
            runCatching { reply.postMessage("bodyAck:$localId:0:0") }
            return
        }
        stagedBytesInFlight = (stagedBytesInFlight - upload.bytes.size()).coerceAtLeast(0)
        val accepted =
            news.stageBody(
                page.token,
                upload.serverId,
                upload.documentId,
                upload.origin,
                upload.method,
                upload.address,
                upload.contentType,
                upload.bytes.toByteArray(),
            )
        val replyLine = if (accepted) "bodyAck:$localId:1:${upload.serverId}" else "bodyAck:$localId:0:0"
        runCatching { reply.postMessage(replyLine) }
    }

    private fun handleBodyDrop(
        world: String,
        reply: JavaScriptReplyProxy,
        payload: String,
    ) {
        val (secret, localText) = splitSecret(payload) ?: return
        val handle = authenticatedHandle(world, reply, secret) ?: return
        val localId = localText.toLongOrNull() ?: return
        val serverId = serverBodyId(handle.documentId, localId) ?: return
        refusedUploads.remove(serverId)
        stagedUploads.remove(serverId)?.let { removed ->
            stagedBytesInFlight = (stagedBytesInFlight - removed.bytes.size()).coerceAtLeast(0)
        }
        news.dropBody(page.token, serverId)
    }

    private fun handleCredentials(
        world: String,
        reply: JavaScriptReplyProxy,
        payload: String,
    ) {
        val (secret, jsonText) = splitSecret(payload) ?: return
        val handle = authenticatedHandle(world, reply, secret) ?: return
        val parts = runCatching { JSONArray(jsonText) }.getOrNull() ?: return
        news.recordCredentials(
            page.token,
            handle.documentId,
            handle.origin,
            parts.optString(0, "GET"),
            parts.optString(1, ""),
            parts.optString(2, "same-origin"),
        )
    }

    private fun handleScriptMessage(
        world: String,
        text: String,
        sourceOrigin: Uri,
        isMainFrame: Boolean,
        reply: JavaScriptReplyProxy,
    ) {
        val own = text.removePrefix("message").substringBefore(':')
        val jsonText = text.substringAfter(':')
        val handle = framesByReply[world to reply]
        val frameKey = if (isMainFrame) MAIN_FRAME else handle?.frameKey.orEmpty()
        val originText = sourceOrigin.toString()
        val verified = handle?.url ?: verifiedUrl("", sourceOrigin, isMainFrame)
        val number = answers.owe { runCatching { reply.postMessage("$own:${it.orEmpty()}") } }
        page.tell(
            "message",
            number,
            world,
            if (isMainFrame) "1" else "0",
            frameKey,
            originText,
            verified,
            jsonText,
        )
    }

    private fun handleAsyncResult(
        world: String,
        jsonText: String,
        sourceOrigin: Uri,
        reply: JavaScriptReplyProxy,
    ) {
        val parts = runCatching { JSONArray(jsonText) }.getOrNull() ?: return
        val number = parts.optLong(0).toString()
        val told = parts.optJSONObject(1) ?: return
        val suppliedSecret = parts.optString(2, "")
        val expected = waiting[number] ?: return
        if (expected.world != world || expected.callSecret != suppliedSecret) return
        if (expected.reply != null && expected.reply !== reply) return
        if (expected.origin.isNotEmpty() && expected.origin != sourceOrigin.toString()) return
        val handle = framesByReply[world to reply]
        if (expected.page != null && handle != null && handle.document != expected.page) return
        waiting.remove(number)
        page.tell("result", number, told.toString())
    }

    // ----- Running scripts in frames -----

    fun run(
        number: String,
        world: String,
        frameKey: String,
        rawScript: String,
        waits: Boolean,
    ) {
        val targetFrame = frameKey.ifEmpty { MAIN_FRAME }
        val effectiveWorld = if (hasWorlds) world else OWN_WORLD
        val handle = framesByKey[effectiveWorld to targetFrame]
        val script =
            if (waits) {
                if (!hasMessages) {
                    waiting[number] = Wait(effectiveWorld, targetFrame, null, "", "")
                    lose(number, UNREADABLE)
                    return
                }
                val callSecret = randomSecret()
                waiting[number] =
                    Wait(
                        world = effectiveWorld,
                        frameKey = targetFrame,
                        reply = handle?.reply,
                        origin = handle?.origin.orEmpty(),
                        callSecret = callSecret,
                    )
                rawScript.replace(CALL_SECRET_MARKER, callSecret)
            } else {
                rawScript
            }
        val done = { value: String? ->
            when {
                waits -> started(number, value)
                number != "0" -> page.tell("result", number, value ?: "null")
            }
        }
        if (hasWorlds && handle != null) {
            executeInHandle(handle, script, done)
            return
        }
        if (targetFrame == MAIN_FRAME && (effectiveWorld == OWN_WORLD || !hasWorlds)) {
            page.viewer.evaluateJavascript(script) { done(it) }
            return
        }
        done(null)
    }

    fun executeInHandle(
        handle: FrameHandle,
        script: String,
        done: (String?) -> Unit,
    ) {
        handle.reply.executeJavaScript(
            script,
            object : WebViewOutcomeReceiver<String, JavaScriptExecutionException> {
                override fun onResult(result: String?) = done(result)

                override fun onError(error: JavaScriptExecutionException) = done(null)
            },
        )
    }

    fun ownWorldHandles(): List<FrameHandle> = framesByKey.entries.filter { it.key.first == OWN_WORLD }.map { it.value }

    /** Identifies a subframe only when certain: either the sole subframe or a unique exact Referer match. */
    fun certainSubframeFor(referer: String?): String {
        val subframes = framesByKey.entries.filter { it.key.first == OWN_WORLD && !it.value.isMainFrame }
        if (subframes.isEmpty()) return ""
        if (subframes.size == 1) return subframes.first().key.second
        val cleanReferer = referer?.substringBefore('#').orEmpty()
        val mainUrl = framesByKey[OWN_WORLD to MAIN_FRAME]?.url?.substringBefore('#').orEmpty()
        if (cleanReferer.isEmpty() || cleanReferer == mainUrl) return ""
        val matches = subframes.filter { it.value.url.substringBefore('#') == cleanReferer }
        return if (matches.size == 1) matches.first().key.second else ""
    }

    /** Empties a known subframe after the navigation delegate returned Cancel. */
    fun emptySubframe(frameKey: String) {
        val handle = framesByKey[OWN_WORLD to frameKey] ?: return
        if (hasWorlds) {
            executeInHandle(handle, "try{window.stop();window.location.replace('about:blank');}catch(_){}") {}
        }
    }

    /** Matches a media-capture permission origin to its real frame only when unambiguous. */
    fun findFrameForOrigin(origin: String): FrameMatch {
        val handles = ownWorldHandles()
        val main = handles.firstOrNull { it.isMainFrame }
        val subframes = handles.filter { !it.isMainFrame }
        val normalizedOrigin = origin.trimEnd('/')
        val mainMatches = main != null && (main.origin.trimEnd('/') == normalizedOrigin || subframes.isEmpty())
        val matchingSubframes = subframes.filter { it.origin.trimEnd('/') == normalizedOrigin }
        return when {
            mainMatches && matchingSubframes.isEmpty() -> {
                FrameMatch(true, MAIN_FRAME, main?.url.orEmpty())
            }

            !mainMatches && matchingSubframes.size == 1 -> {
                val frame = matchingSubframes.first()
                FrameMatch(false, frame.frameKey, frame.url)
            }

            else -> {
                FrameMatch(null, "", origin)
            }
        }
    }

    fun close() {
        stagedUploads.clear()
        refusedUploads.clear()
        stagedBytesInFlight = 0
        waiting.keys.toList().forEach { lose(it) }
        framesByKey.clear()
        framesByReply.clear()
        documents.clear()
    }

    private fun lose(
        number: String,
        why: String = LOST,
    ) {
        if (waiting.remove(number) != null) page.tell("result", number, why)
    }

    private fun started(
        number: String,
        value: String?,
    ) {
        val wait = waiting[number] ?: return
        val document = value?.trim('"')
        wait.page = document
        val isOver = document in begunPages && documents[wait.world to wait.frameKey] != document
        if (document == null || document == "null") {
            lose(number, UNREADABLE)
        } else if (isOver) {
            lose(number)
        }
    }

    private fun verifiedUrl(
        candidate: String,
        sourceOrigin: Uri,
        isMainFrame: Boolean,
    ): String {
        val originText = sourceOrigin.toString()
        if (candidate.isNotEmpty() && originText.isNotEmpty() && originText != "null") {
            val parsed = runCatching { Uri.parse(candidate) }.getOrNull()
            if (parsed != null &&
                parsed.scheme.equals(sourceOrigin.scheme, ignoreCase = true) &&
                parsed.host.equals(sourceOrigin.host, ignoreCase = true) &&
                effectivePort(parsed) == effectivePort(sourceOrigin)
            ) {
                return candidate
            }
        }
        if (isMainFrame) {
            val current = page.viewer.url.orEmpty()
            if (current.isNotEmpty()) return current
        }
        return if (originText != "null") originText else ""
    }

    private fun effectivePort(uri: Uri): Int {
        if (uri.port > 0) return uri.port
        return when (uri.scheme?.lowercase()) {
            "https" -> 443
            "http" -> 80
            else -> -1
        }
    }

    private fun randomSecret(): String {
        val bytes = ByteArray(16)
        random.nextBytes(bytes)
        val out = StringBuilder(32)
        for (byte in bytes) out.append(String.format("%02x", byte.toInt() and 0xff))
        return out.toString()
    }
}
