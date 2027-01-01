// What a web page of an iPhone game loads, where it goes and what it asks, put to the game.
// Used by IosWebPage.kt. Uses the game's answers (IosWebNews.request / requestRead / requestClose;
// ios/src/apple/screens/web_pages/requests.rs and streams.rs).
// Main parts: streaming and failing InputStreams, loads and links (`client`), chrome callbacks, and owed answers.

package dev.braxten.gamebridge

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Message
import android.view.View
import android.view.ViewGroup
import android.webkit.GeolocationPermissions
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import org.json.JSONArray
import org.json.JSONTokener
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.util.Collections
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The two listeners of one page's viewer.
 *
 * Main-frame links ask the game's delegate before loading; subframe http(s)/file/own-scheme loads
 * proceed immediately while asking the delegate beside them (only emptying a known subframe on
 * Cancel). Own-scheme and file-range responses stream under the page's lifetime.
 */
internal class IosWebAnswers(
    private val page: IosWebPage,
    private val news: IosWebNews,
    private val screen: ViewGroup,
    private val hostPages: IosWebPages,
    private val ended: (IosWebPage) -> Unit,
) {
    private companion object {
        const val VIRTUAL_SUFFIX = ".gamebridge.invalid"
        const val TAG_FAILED: Byte = 0
        const val TAG_STREAM: Byte = 2
        const val STREAM_EOF = -1
        const val STREAM_FAILED = -2
        const val PERMISSION_PROMPT = "0"
        const val PERMISSION_GRANT = "1"
        const val BIT_VIDEO = 1
        const val BIT_AUDIO = 2
        val SERVED = setOf("http", "https", "file")
        val SUBFRAME_LOADABLE = setOf("http", "https", "file", "about", "data", "blob")
    }

    /** InputStream that immediately fails with IOException so Chromium reports `net::ERR_FAILED`. */
    private class FailingInputStream : InputStream() {
        override fun read(): Int = throw IOException("Scheme task failed")

        override fun read(
            buffer: ByteArray,
            offset: Int,
            length: Int,
        ): Int = throw IOException("Scheme task failed")
    }

    /** Pulls streaming chunks from Rust and tells Rust when Chromium cancels or closes the stream. */
    private inner class BridgeInputStream(
        private val streamId: Long,
    ) : InputStream() {
        private val streamClosed = AtomicBoolean(false)
        private val single = ByteArray(1)

        init {
            openStreams.add(this)
            // Guard against racing with IosWebAnswers.close() on the UI thread.
            if (isClosed.get()) close()
        }

        override fun read(): Int {
            val count = read(single, 0, 1)
            return if (count == -1) -1 else single[0].toInt() and 0xff
        }

        override fun read(
            buffer: ByteArray,
            offset: Int,
            length: Int,
        ): Int {
            if (streamClosed.get() || isClosed.get()) return -1
            if (length == 0) return 0
            val count = news.requestRead(streamId, buffer, offset, length)
            if (count == STREAM_FAILED) {
                close()
                throw IOException("Scheme task failed mid-stream")
            }
            if (count == STREAM_EOF) {
                close()
                return -1
            }
            return count
        }

        override fun close() {
            if (streamClosed.compareAndSet(false, true)) {
                openStreams.remove(this)
                news.requestClose(streamId)
            }
        }
    }

    /** The schemes the game answers for itself. */
    @Volatile var ownSchemes = emptySet<String>()
    var staysPut = false

    /** Unified page-lifetime flag so streams cannot remain registered after cleanup. */
    private val isClosed = AtomicBoolean(false)

    /** Live streaming responses, closed when this page goes away. */
    private val openStreams = Collections.newSetFromMap(ConcurrentHashMap<BridgeInputStream, Boolean>())

    /** Remembered Prompt decisions for this page view, keyed by normalized origin or `"bundle"`. */
    private val rememberedAllowedBits = HashMap<String, Int>()
    private val rememberedDeniedBits = HashMap<String, Int>()

    /** The number of the game's newest load, and whether its page has yet to begin. */
    private var newest = "0"
    private var expected = false

    /** Whether the viewer asks for that load's page, and the address it last asked for a page under. */
    private var isAsked = false

    @Volatile private var asked: String? = null
    private var loading = false

    /** The address of a page that could not be shown; Android may tell so before the page begins. */
    private var failed: String? = null
    private var address: String? = null

    /** What to do with the game's answer to each question, by its number. */
    private val owed = HashMap<String, (String?) -> Unit>()
    private var questions = 0L

    /** Active `<input type="file">` callback waiting for Android's file picker. */
    private var pendingFiles: ValueCallback<Array<Uri>>? = null

    /** The viewer that finds out where a new window goes; it shows nothing and runs no scripts. */
    private var asker: WebView? = null
    private var film: Pair<View, WebChromeClient.CustomViewCallback>? = null

    fun expect(
        load: String,
        address: String?,
    ) {
        newest = load
        expected = true
        isAsked = address != null && address.substringBefore(':').lowercase().let { it in SERVED || it in ownSchemes }
        asked = null
        failed = null
    }

    /**
     * Whether news of a page at `url` is of the newest load, or of where its page went since.
     *
     * Android tells of an older page even after the game has asked for a new one.
     */
    private fun isNewest(url: String) = !expected || !isAsked || asked == url.substringBefore('#')

    /** The number a question goes to the game with; `give` gets the answer, or null for none. */
    fun owe(give: (String?) -> Unit): String {
        val number = (++questions).toString()
        owed[number] = give
        return number
    }

    fun answer(
        number: String,
        text: String?,
    ) {
        owed.remove(number)?.invoke(text)
    }

    fun close() {
        isClosed.set(true)
        openStreams.toList().forEach { it.close() }
        openStreams.clear()
        rememberedAllowedBits.clear()
        rememberedDeniedBits.clear()
        pendingFiles?.onReceiveValue(null)
        pendingFiles = null
        // A page that waits in a box would keep its process waiting.
        owed.values.toList().forEach { it(null) }
        owed.clear()
        closeFilm()
        asker?.destroy()
        asker = null
    }

    // ----- Loads and links -----

    val client =
        object : WebViewClient() {
            override fun shouldOverrideUrlLoading(
                view: WebView,
                request: WebResourceRequest,
            ): Boolean {
                val url = request.url.toString()
                if (request.isForMainFrame) {
                    page.tell("link", url, flag(request.hasGesture()), "1", "", "main")
                    return true
                }
                val scheme =
                    request.url.scheme
                        .orEmpty()
                        .lowercase()
                val loadable = scheme in SUBFRAME_LOADABLE || scheme in ownSchemes
                val certainFrame = page.certainSubframeFor(request.requestHeaders["Referer"])
                val number =
                    owe { decision ->
                        if (decision == "0" && certainFrame.isNotEmpty()) {
                            page.emptySubframe(certainFrame)
                        }
                    }
                page.tell("link", url, flag(request.hasGesture()), "0", number, certainFrame)
                // Let loadable subframe navigations proceed immediately; stop only non-loadable schemes.
                return !loadable
            }

            override fun shouldInterceptRequest(
                view: WebView,
                request: WebResourceRequest,
            ): WebResourceResponse? {
                if (isClosed.get()) return failedResponse()
                val urlString = request.url.toString()
                if (request.isForMainFrame) asked = urlString.substringBefore('#')
                val headers = request.requestHeaders.entries.joinToString("\n") { "${it.key}: ${it.value}" }
                val packet =
                    news.request(
                        page.token,
                        urlString,
                        request.method,
                        request.isForMainFrame,
                        headers,
                    )
                if (packet == null) {
                    // Never allow private virtual hosts to reach the network.
                    val host =
                        request.url.host
                            .orEmpty()
                            .lowercase()
                    if (host.endsWith(VIRTUAL_SUFFIX)) return failedResponse()
                    return null
                }
                return response(packet)
            }

            override fun onPageStarted(
                view: WebView,
                url: String,
                favicon: Bitmap?,
            ) {
                loading = isNewest(url)
                if (!loading) return
                if (failed != url) failed = null
                address = url
                if (!expected && failed == null) page.tell("went", url, "0", newest)
                expected = false
                late(atEnd = false)
            }

            override fun doUpdateVisitedHistory(
                view: WebView,
                url: String,
                isReload: Boolean,
            ) {
                if (!loading) moved(url)
            }

            override fun onPageFinished(
                view: WebView,
                url: String,
            ) {
                if (!loading || expected) return
                loading = false
                late(atEnd = true)
                if (staysPut) page.stayPut(true)
                if (failed != null) return
                view.url?.let(::moved)
                page.tellPlace()
                if (url.startsWith("http")) page.tellCookies(url)
                page.tell("finished", newest)
            }

            override fun onReceivedError(
                view: WebView,
                request: WebResourceRequest,
                error: WebResourceError,
            ) {
                val url = request.url.toString()
                if (!request.isForMainFrame || !isNewest(url)) return
                failed = url
                page.tell("failed", error.errorCode.toString(), error.description.toString(), newest)
            }

            override fun onRenderProcessGone(
                view: WebView,
                detail: RenderProcessGoneDetail,
            ): Boolean {
                ended(page)
                return true
            }
        }

    /** The page went to a place within itself (a mark, or an address its script set). */
    private fun moved(url: String) {
        if (url == address) return
        address = url
        page.tell("went", url, "1", newest)
    }

    private fun late(atEnd: Boolean) {
        page.lateScripts.filter { it.first == atEnd }.forEach { page.viewer.evaluateJavascript(it.second, null) }
    }

    private fun flag(on: Boolean) = if (on) "1" else "0"

    private fun failedResponse(): WebResourceResponse =
        WebResourceResponse("application/octet-stream", null, 200, "OK", emptyMap(), FailingInputStream())

    private fun reasonFor(status: Int): String =
        when (status) {
            200 -> "OK"
            201 -> "Created"
            204 -> "No Content"
            206 -> "Partial Content"
            304 -> "Not Modified"
            400 -> "Bad Request"
            401 -> "Unauthorized"
            403 -> "Forbidden"
            404 -> "Not Found"
            416 -> "Range Not Satisfiable"
            in 200..299 -> "OK"
            else -> "Error"
        }

    /** Reads a tagged packet from `requests.rs`: 0 network error, 1 buffered response, 2 stream head. */
    private fun response(packet: ByteArray): WebResourceResponse {
        if (packet.isEmpty() || packet[0] == TAG_FAILED) return failedResponse()
        val tag = packet[0]
        val fixedLines = if (tag == TAG_STREAM) 4 else 3
        var end = 1
        val lines = ArrayList<String>()
        while (end < packet.size) {
            val next = (end until packet.size).firstOrNull { packet[it] == '\n'.code.toByte() } ?: break
            val line = String(packet, end, next - end)
            end = next + 1
            if (lines.size >= fixedLines && line.isEmpty()) break
            lines.add(line)
        }
        if (lines.size < fixedLines) return failedResponse()
        if (tag == TAG_STREAM) {
            val streamId = lines[0].toLongOrNull() ?: return failedResponse()
            val status = lines[1].toIntOrNull() ?: 200
            val kind = lines[2]
            val encoding = lines[3].ifEmpty { null }
            val headers = lines.drop(4).associate { it.substringBefore(": ") to it.substringAfter(": ") }
            return WebResourceResponse(kind, encoding, status, reasonFor(status), headers, BridgeInputStream(streamId))
        }
        val status = lines[0].toIntOrNull() ?: 200
        val kind = lines[1]
        val encoding = lines[2].ifEmpty { null }
        val headers = lines.drop(3).associate { it.substringBefore(": ") to it.substringAfter(": ") }
        return WebResourceResponse(
            kind,
            encoding,
            status,
            reasonFor(status),
            headers,
            ByteArrayInputStream(packet, end, packet.size - end),
        )
    }

    // ----- Titles, windows, boxes, permissions, files and films -----

    val chrome =
        object : WebChromeClient() {
            override fun onProgressChanged(
                view: WebView,
                percent: Int,
            ) {
                if (loading) page.tell("progress", (percent / 100.0).toString())
            }

            override fun onReceivedTitle(
                view: WebView,
                title: String?,
            ) {
                // A page without a title goes by its address here, and by nothing on an iPhone.
                val known = title.orEmpty()
                val isAddress = known.isNotEmpty() && address.orEmpty().endsWith(known)
                page.tell("title", if (isAddress) "" else known)
            }

            override fun onJsAlert(
                view: WebView,
                url: String,
                message: String?,
                result: JsResult,
            ) = box("alert", listOf(message), result) { result.confirm() }

            override fun onJsConfirm(
                view: WebView,
                url: String,
                message: String?,
                result: JsResult,
            ) = box("confirm", listOf(message), result) { if (it == "true") result.confirm() else result.cancel() }

            override fun onJsPrompt(
                view: WebView,
                url: String,
                message: String?,
                usual: String?,
                result: JsPromptResult,
            ) = box("prompt", listOf(message, usual), result) {
                val text = JSONTokener(it).nextValue()
                if (text is String) result.confirm(text) else result.cancel()
            }

            override fun onJsBeforeUnload(
                view: WebView,
                url: String,
                message: String?,
                result: JsResult,
            ): Boolean {
                result.confirm()
                return true
            }

            /** The address of a new window is only told to a viewer, so one is made for that alone. */
            override fun onCreateWindow(
                view: WebView,
                isDialog: Boolean,
                isUserGesture: Boolean,
                result: Message,
            ): Boolean {
                asker?.destroy()
                val listener = WebView(view.context)
                asker = listener
                listener.webViewClient =
                    object : WebViewClient() {
                        override fun shouldOverrideUrlLoading(
                            view: WebView,
                            request: WebResourceRequest,
                        ): Boolean {
                            page.tell("window", request.url.toString())
                            view.post {
                                if (asker === view) asker = null
                                view.destroy()
                            }
                            return true
                        }
                    }
                (result.obj as WebView.WebViewTransport).webView = listener
                result.sendToTarget()
                return true
            }

            override fun onCloseWindow(window: WebView) = page.tell("closed")

            override fun onPermissionRequest(request: PermissionRequest) {
                handleMediaPermission(request)
            }

            override fun onGeolocationPermissionsShowPrompt(
                origin: String,
                callback: GeolocationPermissions.Callback,
            ) = callback.invoke(origin, false, false)

            override fun onShowFileChooser(
                view: WebView,
                files: ValueCallback<Array<Uri>>,
                parameters: FileChooserParams,
            ): Boolean {
                pendingFiles?.onReceiveValue(null)
                pendingFiles = files
                val intent =
                    runCatching { parameters.createIntent() }.getOrElse {
                        Intent(Intent.ACTION_OPEN_DOCUMENT)
                            .addCategory(Intent.CATEGORY_OPENABLE)
                            .setType("*/*")
                    }
                if (parameters.mode == FileChooserParams.MODE_OPEN_MULTIPLE) {
                    intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
                }
                val accept = parameters.acceptTypes.filter { it.isNotBlank() && it != "*/*" }
                if (accept.size > 1) {
                    intent.type = "*/*"
                    intent.putExtra(Intent.EXTRA_MIME_TYPES, accept.toTypedArray())
                }
                val launched =
                    hostPages.openFileChooser(intent) { resultCode, data ->
                        val callback = pendingFiles
                        pendingFiles = null
                        val chosen = parseChosenFiles(resultCode, data)
                        callback?.onReceiveValue(chosen)
                    }
                if (!launched) {
                    pendingFiles = null
                    files.onReceiveValue(null)
                }
                return true
            }

            override fun onShowCustomView(
                view: View,
                callback: CustomViewCallback,
            ) {
                closeFilm()
                film = view to callback
                screen.addView(view, ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
            }

            override fun onHideCustomView() = closeFilm()
        }

    private fun handleMediaPermission(request: PermissionRequest) {
        val resources = request.resources.toSet()
        val wantsVideo = PermissionRequest.RESOURCE_VIDEO_CAPTURE in resources
        val wantsAudio = PermissionRequest.RESOURCE_AUDIO_CAPTURE in resources
        if (!wantsVideo && !wantsAudio) {
            runCatching { request.deny() }
            return
        }
        val captureType =
            when {
                wantsVideo && wantsAudio -> 2
                wantsAudio -> 1
                else -> 0
            }
        val wantedBits = (if (wantsVideo) BIT_VIDEO else 0) or (if (wantsAudio) BIT_AUDIO else 0)
        val androidPermissions =
            buildList {
                if (wantsVideo) add(Manifest.permission.CAMERA)
                if (wantsAudio) add(Manifest.permission.RECORD_AUDIO)
            }
        val grantable =
            buildList {
                if (wantsVideo) add(PermissionRequest.RESOURCE_VIDEO_CAPTURE)
                if (wantsAudio) add(PermissionRequest.RESOURCE_AUDIO_CAPTURE)
            }.toTypedArray()

        val originUri = request.origin
        val originString = originUri?.toString().orEmpty()
        val frameMatch = page.findFrameForOrigin(originString)
        val mainFlag =
            when (frameMatch.isMainFrame) {
                true -> "1"
                false -> "0"
                null -> ""
            }
        val (originKey, siteLabel) = mediaOriginKeyAndLabel(originUri, originString)

        fun requestAndroidAndFinish() {
            hostPages.requestPermissions(androidPermissions) {
                runCatching {
                    if (hostPages.hasPermissions(androidPermissions)) {
                        request.grant(grantable)
                    } else {
                        request.deny()
                    }
                }
            }
        }

        val number =
            owe { decision ->
                when (decision) {
                    PERMISSION_GRANT -> {
                        requestAndroidAndFinish()
                    }

                    PERMISSION_PROMPT -> {
                        val allowedBits = rememberedAllowedBits[originKey] ?: 0
                        val deniedBits = rememberedDeniedBits[originKey] ?: 0
                        when {
                            (allowedBits and wantedBits) == wantedBits -> {
                                requestAndroidAndFinish()
                            }

                            (deniedBits and wantedBits) != 0 -> {
                                runCatching { request.deny() }
                            }

                            else -> {
                                hostPages.askMediaPermission(siteLabel, captureType) { allowed ->
                                    if (allowed) {
                                        rememberedAllowedBits[originKey] =
                                            (rememberedAllowedBits[originKey] ?: 0) or wantedBits
                                        requestAndroidAndFinish()
                                    } else {
                                        rememberedDeniedBits[originKey] =
                                            (rememberedDeniedBits[originKey] ?: 0) or wantedBits
                                        runCatching { request.deny() }
                                    }
                                }
                            }
                        }
                    }

                    else -> {
                        runCatching { request.deny() }
                    }
                }
            }
        page.tell(
            "permission",
            number,
            originString,
            captureType.toString(),
            mainFlag,
            frameMatch.frameKey,
            frameMatch.url,
        )
    }

    private fun mediaOriginKeyAndLabel(
        originUri: Uri?,
        originString: String,
    ): Pair<String, String> {
        val host = originUri?.host.orEmpty().lowercase()
        val scheme = originUri?.scheme.orEmpty().lowercase()
        val isBundled =
            host.endsWith(VIRTUAL_SUFFIX) ||
                scheme == "file" ||
                (originString == "null" && address.orEmpty().startsWith("file:"))
        if (isBundled) return "bundle" to "this game"
        val label = host.ifEmpty { originString.ifEmpty { "this site" } }
        return originString.trimEnd('/') to label
    }

    private fun parseChosenFiles(
        resultCode: Int,
        data: Intent?,
    ): Array<Uri>? {
        if (resultCode != Activity.RESULT_OK || data == null) return null
        val clip = data.clipData
        if (clip != null && clip.itemCount > 0) {
            return Array(clip.itemCount) { clip.getItemAt(it).uri }
        }
        return WebChromeClient.FileChooserParams.parseResult(resultCode, data)
    }

    fun closeFilm() {
        val (view, callback) = film ?: return
        film = null
        screen.removeView(view)
        callback.onCustomViewHidden()
    }

    /** Has the game put up a box for the page's script, which waits; without an answer it is closed. */
    private fun box(
        kind: String,
        texts: List<String?>,
        result: JsResult,
        give: (String) -> Unit,
    ): Boolean {
        val number = owe { if (it == null) result.cancel() else give(it) }
        page.tell("dialog", number, kind, JSONArray(texts.map { it.orEmpty() }).toString())
        return true
    }
}
