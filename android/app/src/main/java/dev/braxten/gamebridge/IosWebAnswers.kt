// What a web page of an iPhone game loads, where it goes and what it asks, put to the game.
// Used by IosWebPage.kt. Uses the game's answers (IosWebNews.request; ios/src/apple/screens/web_pages/requests.rs).
// Main parts: loads and links (`client`), titles, windows, boxes and full-screen films (`chrome`), and owed answers.

package dev.braxten.gamebridge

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

/**
 * The two listeners of one page's viewer.
 *
 * Links and scripts that lead away are not followed here: the game is asked, and loads the page
 * itself if it likes. Only the viewer's own history and a page's frames go on by themselves.
 */
internal class IosWebAnswers(
    private val page: IosWebPage,
    private val news: IosWebNews,
    private val screen: ViewGroup,
    private val ended: (IosWebPage) -> Unit,
) {
    private companion object {
        const val REFUSED = 404
        val SERVED = setOf("http", "https", "file")
        val OWN_FRAMES = setOf("http", "https", "file", "about", "data", "blob", "javascript")
    }

    /** The schemes the game answers for itself. */
    @Volatile var ownSchemes = emptySet<String>()
    var staysPut = false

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
                val scheme =
                    request.url.scheme
                        .orEmpty()
                        .lowercase()
                if (!request.isForMainFrame && (scheme in OWN_FRAMES || scheme in ownSchemes)) return false
                page.tell("link", request.url.toString(), flag(request.hasGesture()), flag(request.isForMainFrame))
                return true
            }

            override fun shouldInterceptRequest(
                view: WebView,
                request: WebResourceRequest,
            ): WebResourceResponse? {
                if (request.isForMainFrame) asked = request.url.toString().substringBefore('#')
                val headers = request.requestHeaders.entries.joinToString("\n") { "${it.key}: ${it.value}" }
                val answer =
                    news.request(
                        page.token,
                        request.url.toString(),
                        request.method,
                        request.isForMainFrame,
                        headers,
                    )
                return if (answer == null) null else response(answer)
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

    /** Reads an answer (requests.rs `written`): status, kind, encoding, headers, an empty line and the bytes. */
    private fun response(answer: ByteArray): WebResourceResponse {
        if (answer.isEmpty()) {
            val nothing = ByteArrayInputStream(answer)
            return WebResourceResponse("text/plain", "utf-8", REFUSED, "Refused", emptyMap(), nothing)
        }
        // An empty encoding is an empty line too, so only one after the first three ends the headers.
        var end = 0
        val lines = ArrayList<String>()
        while (true) {
            val next = (end until answer.size).first { answer[it] == '\n'.code.toByte() }
            val line = String(answer, end, next - end)
            end = next + 1
            if (lines.size >= 3 && line.isEmpty()) break
            lines.add(line)
        }
        val headers = lines.drop(3).associate { it.substringBefore(": ") to it.substringAfter(": ") }
        val status = lines[0].toInt()
        return WebResourceResponse(
            lines[1],
            lines[2].ifEmpty { null },
            status,
            if (status < 400) "OK" else "Error",
            headers,
            ByteArrayInputStream(answer, end, answer.size - end),
        )
    }

    // ----- Titles, windows, boxes and films -----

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

            override fun onPermissionRequest(request: PermissionRequest) = request.deny()

            override fun onGeolocationPermissionsShowPrompt(
                origin: String,
                callback: GeolocationPermissions.Callback,
            ) = callback.invoke(origin, false, false)

            override fun onShowFileChooser(
                view: WebView,
                files: ValueCallback<Array<Uri>>,
                parameters: FileChooserParams,
            ): Boolean {
                files.onReceiveValue(null)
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

    private fun closeFilm() {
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
