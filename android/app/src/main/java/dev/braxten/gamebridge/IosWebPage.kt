// One web page of an iPhone game in Android's web viewer.
// Used by IosWebPages.kt. Uses IosWebTouches.kt for the fingers and IosWebAnswers.kt for what the page loads and asks.
// Main parts: Viewer (it tells how large the page is), the settings, command, scripts, scrolling, pictures of the page.

package dev.braxten.gamebridge

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.WebSettings
import android.webkit.WebView
import androidx.webkit.CookieManagerCompat
import androidx.webkit.JavaScriptExecutionException
import androidx.webkit.JavaScriptExecutionWorld
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.ProfileStore
import androidx.webkit.ScriptHandler
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import androidx.webkit.WebViewOutcomeReceiver
import org.json.JSONArray
import java.io.File
import kotlin.concurrent.thread

/**
 * Page `token`, made with the words of its first "open" command (web_pages/mod.rs `set_up`).
 *
 * The world "0" is the page's own; the app's scripts may run in others, which see the same page and
 * none of its names. Androids too old for that run them in the page's own.
 */
internal class IosWebPage(
    context: Context,
    val token: Long,
    private val news: IosWebNews,
    screen: ViewGroup,
    words: List<String>,
    private val density: Float,
    ended: (IosWebPage) -> Unit,
) {
    private companion object {
        const val PRIVATE_PROFILE = "private"
        const val OWN_WORLD = "0"
        const val LOST = "{\"e\":\"The page is gone\"}"
        const val UNREADABLE = "{\"e\":\"The script can't run\"}"
        const val HOST = "gamebridgeHost"
        const val PICTURE_QUALITY = 100
    }

    /** The viewer; its inherited scroll ranges are the page's whole size. */
    class Viewer(
        context: Context,
    ) : WebView(context) {
        val pageWidth get() = computeHorizontalScrollRange()
        val pageHeight get() = computeVerticalScrollRange()
    }

    val viewer = Viewer(context)
    private val cookies: CookieManager
    private val touches = IosWebTouches(viewer, density)
    private val answers = IosWebAnswers(this, news, screen, ended)
    private val hasWorlds = WebViewFeature.isFeatureSupported(WebViewFeature.JS_INJECTION_IN_FRAME_AND_WORLD)
    private val hasStartScripts = WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
    private val hasMessages = WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)

    /** The scripts that run by themselves in each page, let go when the game sends new ones. */
    private val startScripts = ArrayList<ScriptHandler>()

    /** The same for a viewer that can't keep them: run as a page begins and has come in. */
    val lateScripts = ArrayList<Pair<Boolean, String>>()
    private val listening = HashSet<String>()

    /** The way into each other world of the page shown now. */
    private val worlds = HashMap<String, JavaScriptReplyProxy>()

    /** The page now in each world by the name start.js gives it, and all there have been. */
    private val documents = HashMap<String, String>()
    private val begunPages = HashSet<String>()

    /** A script that answers later by itself: where it runs, and the page it runs in once that is known. */
    private class Wait(
        val world: String,
        var page: String? = null,
    )

    private val waiting = HashMap<String, Wait>()
    private var told = emptyList<Int>()

    init {
        val isPrivate =
            words.getOrNull(5) == "1" && WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)
        cookies =
            if (isPrivate) {
                val profile = ProfileStore.getInstance().getOrCreateProfile(PRIVATE_PROFILE)
                WebViewCompat.setProfile(viewer, PRIVATE_PROFILE)
                profile.cookieManager.also {
                    it.removeAllCookies(null)
                    profile.webStorage.deleteAllData()
                }
            } else {
                CookieManager.getInstance()
            }
        viewer.webViewClient = answers.client
        viewer.webChromeClient = answers.chrome
        viewer.overScrollMode = WebView.OVER_SCROLL_NEVER
        viewer.setOnScrollChangeListener { _, _, _, _, _ -> tellPlace() }
    }

    fun tell(
        kind: String,
        vararg words: String,
    ) = news.tell(token, kind, words.joinToString(IosWebPages.BETWEEN.toString()))

    fun command(
        name: String,
        words: List<String>,
    ) {
        when (name) {
            "open" -> {
                set(words)
            }

            "start" -> {
                addScript(words[0], words[1] == "1", words[2])
            }

            "cookie" -> {
                cookies.setCookie(words[0], words[1])
            }

            "load" -> {
                answers.expect(words[0], words[1])
                viewer.loadUrl(words[1])
            }

            "show" -> {
                answers.expect(words[0], null)
                viewer.loadDataWithBaseURL(words[1], words[3], words[2].ifEmpty { "text/html" }, "utf-8", null)
            }

            "run" -> {
                run(words[0], words[1], words[2], waits = words[3] == "1")
            }

            "answer" -> {
                answers.answer(words[0], words[2].takeIf { words[1] == "1" })
            }

            "touch" -> {
                touches.finger(words[0], words[1], words[2].toFloat(), words[3].toFloat())
            }

            "scroll" -> {
                viewer.scrollTo((words[0].toFloat() * density).toInt(), (words[1].toFloat() * density).toInt())
            }

            "scrolls" -> {
                stayPut(words[0] != "1")
            }

            "picture" -> {
                takePicture(words[0], words[1])
            }

            "stop" -> {
                viewer.stopLoading()
            }
        }
    }

    // ----- Settings -----

    @SuppressLint("SetJavaScriptEnabled")
    private fun set(words: List<String>) {
        val on = words.map { it == "1" }
        viewer.setBackgroundColor(if (on[0]) Color.TRANSPARENT else Color.WHITE)
        answers.ownSchemes = words[8].split(',').filter { it.isNotEmpty() }.toSet()
        viewer.settings.apply {
            javaScriptEnabled = on[1]
            mediaPlaybackRequiresUserGesture = on[3]
            // A page that isn't to be made to fit is as wide as its view, whatever it says itself.
            useWideViewPort = on[4]
            loadWithOverviewMode = on[4]
            setSupportZoom(on[4])
            builtInZoomControls = on[4]
            displayZoomControls = false
            userAgentString = words[7]
            domStorageEnabled = true
            textZoom = 100
            setSupportMultipleWindows(true)
            mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
            // Each file a page asks for is given or refused by the game's side; none are read here.
            allowFileAccess = true
            allowContentAccess = false
            setGeolocationEnabled(false)
            if (WebViewFeature.isFeatureSupported(WebViewFeature.SAFE_BROWSING_ENABLE)) {
                WebSettingsCompat.setSafeBrowsingEnabled(this, false)
            }
            if (WebViewFeature.isFeatureSupported(WebViewFeature.COOKIE_INTERCEPT)) {
                WebSettingsCompat.setCookiesIncludedInShouldInterceptRequest(this, true)
            }
        }
        startScripts.forEach { it.remove() }
        startScripts.clear()
        lateScripts.clear()
    }

    // ----- Scripts -----

    private fun inWorld(world: String) =
        if (hasWorlds && world != OWN_WORLD) WebViewCompat.getExecutionWorld(viewer, "app-$world") else null

    private fun addScript(
        world: String,
        atEnd: Boolean,
        source: String,
    ) {
        listen(world)
        val everywhere = setOf("*")
        if (hasWorlds) {
            val place =
                inWorld(world) ?: WebViewCompat.getExecutionWorld(viewer, JavaScriptExecutionWorld.PAGE_WORLD_NAME)
            val time =
                if (atEnd) WebViewCompat.INJECTION_EVENT_DOCUMENT_END else WebViewCompat.INJECTION_EVENT_DOCUMENT_START
            startScripts.add(WebViewCompat.addJavaScriptOnEvent(viewer, source, time, everywhere, place))
        } else if (hasStartScripts && !atEnd) {
            startScripts.add(WebViewCompat.addDocumentStartJavaScript(viewer, source, everywhere))
        } else {
            lateScripts.add(atEnd to source)
        }
    }

    /** Hears the messages of a world's scripts, from before its first page on. */
    private fun listen(world: String) {
        if (!hasMessages || !listening.add(world)) return
        val listener =
            WebViewCompat.WebMessageListener { _, message, _, isMainFrame, reply ->
                heard(world, message, isMainFrame, reply)
            }
        val place = inWorld(world)
        if (place != null) {
            WebViewCompat.addWebMessageListener(viewer, HOST, setOf("*"), place, listener)
        } else if (world == OWN_WORLD) {
            WebViewCompat.addWebMessageListener(viewer, HOST, setOf("*"), listener)
        }
    }

    /** What start.js and the game's scripts post: "hello", "message" and its JSON, or "result" and its JSON. */
    private fun heard(
        world: String,
        message: WebMessageCompat,
        isMainFrame: Boolean,
        reply: JavaScriptReplyProxy,
    ) {
        val text = message.data ?: return
        when {
            text.startsWith("hello") -> {
                if (isMainFrame) begun(world, text.removePrefix("hello"), reply)
            }

            text.startsWith("message") -> {
                val own = text.removePrefix("message").substringBefore(':')
                val number = answers.owe { reply.postMessage("$own:${it.orEmpty()}") }
                tell("message", number, world, text.substringAfter(':'))
            }

            text.startsWith("result") -> {
                // Any script of the page can post this too, so only what is waited for counts.
                val parts = runCatching { JSONArray(text.removePrefix("result")) }.getOrNull() ?: return
                val number = parts.optLong(0).toString()
                val told = parts.optJSONObject(1) ?: return
                if (!isMainFrame || waiting[number]?.world != world) return
                waiting.remove(number)
                tell("result", number, told.toString())
            }
        }
    }

    /** A new page began in `world`, so that nothing the pages before it owed comes any more. */
    private fun begun(
        world: String,
        document: String,
        reply: JavaScriptReplyProxy,
    ) {
        worlds[world] = reply
        documents[world] = document
        begunPages.add(document)
        val lost = waiting.filterValues { it.world == world && it.page != null && it.page != document }
        lost.keys.forEach { lose(it) }
    }

    private fun lose(
        number: String,
        why: String = LOST,
    ) {
        if (waiting.remove(number) != null) tell("result", number, why)
    }

    /** What a script that `waits` came to at once: its page's own name, or nothing if it could not run. */
    private fun started(
        number: String,
        value: String?,
    ) {
        val wait = waiting[number] ?: return
        val document = value?.trim('"')
        wait.page = document
        val isOver = document in begunPages && documents[wait.world] != document
        if (document == null || document == "null") {
            lose(number, UNREADABLE)
        } else if (isOver) {
            lose(number)
        }
    }

    private fun run(
        number: String,
        world: String,
        script: String,
        waits: Boolean,
    ) {
        if (waits) {
            waiting[number] = Wait(if (hasWorlds) world else OWN_WORLD)
            if (!hasMessages) return lose(number, UNREADABLE)
        }
        val done = { value: String? ->
            when {
                waits -> started(number, value)
                number != "0" -> tell("result", number, value ?: "null")
            }
        }
        if (world == OWN_WORLD || !hasWorlds) {
            viewer.evaluateJavascript(script) { done(it) }
            return
        }
        val place = worlds[world] ?: return done(null)
        place.executeJavaScript(
            script,
            object : WebViewOutcomeReceiver<String, JavaScriptExecutionException> {
                override fun onResult(result: String?) = done(result)

                override fun onError(error: JavaScriptExecutionException) = done(null)
            },
        )
    }

    // ----- Where the page is, and pictures of it -----

    /** Tells the game where the page is scrolled to and how large it is, when that changed. */
    fun tellPlace() {
        val place = listOf(viewer.scrollX, viewer.scrollY, viewer.pageWidth, viewer.pageHeight)
        if (place == told) return
        told = place
        tell("scrolled", *place.map { (it / density).toString() }.toTypedArray())
    }

    /** Keeps the page from being scrolled by fingers, as a scroll view that is switched off. */
    fun stayPut(still: Boolean) {
        val overflow = if (still) "hidden" else ""
        viewer.evaluateJavascript(
            "document.documentElement&&(document.documentElement.style.overflow='$overflow')",
            null,
        )
        answers.staysPut = still
    }

    /** The cookies the page's address has now, as the lines that would set them. */
    fun tellCookies(address: String) {
        val lines =
            if (WebViewFeature.isFeatureSupported(WebViewFeature.GET_COOKIE_INFO)) {
                CookieManagerCompat.getCookieInfo(cookies, address)
            } else {
                cookies.getCookie(address)?.split("; ").orEmpty()
            }
        if (lines.isNotEmpty()) tell("cookies", address, *lines.toTypedArray())
        cookies.flush()
    }

    private fun takePicture(
        number: String,
        file: String,
    ) {
        if (viewer.width == 0 || viewer.height == 0) return tell("result", number, file)
        val picture = Bitmap.createBitmap(viewer.width, viewer.height, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(picture)
        canvas.translate(-viewer.scrollX.toFloat(), -viewer.scrollY.toFloat())
        viewer.draw(canvas)
        thread(name = "ios-web-picture") {
            runCatching {
                File(file).outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, PICTURE_QUALITY, it) }
            }
            tell("result", number, file)
        }
    }

    fun close() {
        answers.close()
        viewer.stopLoading()
        viewer.destroy()
    }
}
