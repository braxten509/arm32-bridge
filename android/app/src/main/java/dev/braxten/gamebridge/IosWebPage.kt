// One web page of an iPhone game in Android's web viewer.
// Used by IosWebPages.kt. Uses IosWebTouches.kt for touches, IosWebFrames.kt for per-frame worlds
// and authenticated body staging, and IosWebAnswers.kt for loading, streaming, and chrome callbacks.
// Main parts: Viewer, settings, scripts and worlds, media controls, scrolling, cookies, and snapshots.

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
import androidx.webkit.JavaScriptExecutionWorld
import androidx.webkit.ProfileStore
import androidx.webkit.ScriptHandler
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.File
import kotlin.concurrent.thread

/**
 * Page `token`, made with the words of its first "open" command (`web_pages/setup.rs`).
 *
 * The world "0" is the page's own; the app's scripts may run in others, which see the same page and
 * none of its names. Frame tracking, origin verification, and staged uploads live in `IosWebFrames`.
 */
internal class IosWebPage(
    context: Context,
    val token: Long,
    private val news: IosWebNews,
    screen: ViewGroup,
    words: List<String>,
    private val density: Float,
    internal val hostPages: IosWebPages,
    ended: (IosWebPage) -> Unit,
) {
    private companion object {
        const val OWN_WORLD = IosWebFrames.OWN_WORLD
        const val HOST = "gamebridgeHost"
        const val PICTURE_QUALITY = 100
        const val MEDIA_AUDIO_AND_VIDEO = 3
    }

    /** The viewer; its inherited scroll ranges are the page's whole size. */
    class Viewer(
        context: Context,
    ) : WebView(context) {
        val pageWidth get() = computeHorizontalScrollRange()
        val pageHeight get() = computeVerticalScrollRange()
    }

    val viewer = Viewer(context)
    val profileName: String
    private val cookies: CookieManager
    private val touches = IosWebTouches(viewer, density)
    private val answers = IosWebAnswers(this, news, screen, hostPages, ended)
    private val hasWorlds = WebViewFeature.isFeatureSupported(WebViewFeature.JS_INJECTION_IN_FRAME_AND_WORLD)
    private val hasStartScripts = WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
    private val hasMessages = WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)
    private val frames = IosWebFrames(this, news, answers, hasWorlds, hasMessages)

    /** The scripts that run by themselves in each page, let go when the game sends new ones. */
    private val startScripts = ArrayList<ScriptHandler>()

    /** The same for a viewer that can't keep them: run as a page begins and has come in. */
    val lateScripts = ArrayList<Pair<Boolean, String>>()
    private val listening = HashSet<String>()
    private var told = emptyList<Int>()
    private var nextMediaQuery = 0L
    private val pendingMedia = HashMap<Long, PendingMedia>()

    private class PendingMedia(
        val number: String,
        var remaining: Int,
        var bestState: Int = 0,
    )

    init {
        val requestedProfile = words.getOrNull(5).orEmpty()
        val useProfile =
            requestedProfile.isNotEmpty() && WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)
        profileName = if (useProfile) requestedProfile else ""
        cookies =
            if (useProfile) {
                hostPages.markProfileLoaded(requestedProfile)
                val profile = ProfileStore.getInstance().getOrCreateProfile(requestedProfile)
                WebViewCompat.setProfile(viewer, requestedProfile)
                profile.cookieManager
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

            "world" -> {
                addScript(words[0], atEnd = false, source = words[1])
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
                frames.run(words[0], words[1], words[2], words[3], waits = words[4] == "1")
            }

            "media" -> {
                runMediaControl(words[0], words[1])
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
    @Suppress("DEPRECATION")
    private fun set(words: List<String>) {
        val flagAt = { index: Int -> words.getOrNull(index) == "1" }
        val mediaMask = words.getOrNull(3)?.toIntOrNull() ?: 0
        viewer.setBackgroundColor(if (flagAt(0)) Color.TRANSPARENT else Color.WHITE)
        answers.ownSchemes =
            words
                .getOrNull(8)
                .orEmpty()
                .split(',')
                .filter { it.isNotEmpty() }
                .toSet()
        viewer.settings.apply {
            javaScriptEnabled = flagAt(1)
            // Enforce Android gesture gating only when both audio and video require a tap;
            // single-kind masks (audio-only or video-only) are enforced in page_media.js.
            mediaPlaybackRequiresUserGesture = (mediaMask and MEDIA_AUDIO_AND_VIDEO) == MEDIA_AUDIO_AND_VIDEO
            // A page that isn't to be made to fit is as wide as its view, whatever it says itself.
            useWideViewPort = flagAt(4)
            loadWithOverviewMode = flagAt(4)
            setSupportZoom(flagAt(4))
            builtInZoomControls = flagAt(4)
            displayZoomControls = false
            userAgentString = words.getOrNull(7).orEmpty()
            domStorageEnabled = true
            textZoom = 100
            setSupportMultipleWindows(true)
            mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
            // Each file a page asks for is given or refused by the game's side; none are read here.
            allowFileAccess = true
            allowFileAccessFromFileURLs = flagAt(9)
            allowUniversalAccessFromFileURLs = flagAt(10)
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

    // ----- Scripts and worlds -----

    private fun worldObject(world: String): JavaScriptExecutionWorld? {
        if (!hasWorlds) return null
        val name = if (world == OWN_WORLD) JavaScriptExecutionWorld.PAGE_WORLD_NAME else "app-$world"
        return WebViewCompat.getExecutionWorld(viewer, name)
    }

    private fun addScript(
        world: String,
        atEnd: Boolean,
        source: String,
    ) {
        listen(world)
        val everywhere = setOf("*")
        val place = worldObject(world)
        if (place != null) {
            val time =
                if (atEnd) WebViewCompat.INJECTION_EVENT_DOCUMENT_END else WebViewCompat.INJECTION_EVENT_DOCUMENT_START
            startScripts.add(WebViewCompat.addJavaScriptOnEvent(viewer, source, time, everywhere, place))
        } else if (hasStartScripts && !atEnd) {
            startScripts.add(WebViewCompat.addDocumentStartJavaScript(viewer, source, everywhere))
        } else {
            lateScripts.add(atEnd to source)
        }
    }

    /** Hears the messages of a world's scripts across all frames, from before its first page on. */
    private fun listen(world: String) {
        if (!hasMessages || !listening.add(world)) return
        val listener =
            WebViewCompat.WebMessageListener { _, message, sourceOrigin, isMainFrame, reply ->
                frames.heard(world, message, sourceOrigin, isMainFrame, reply)
            }
        val place = worldObject(world)
        if (place != null) {
            WebViewCompat.addWebMessageListener(viewer, HOST, setOf("*"), place, listener)
        } else if (world == OWN_WORLD) {
            WebViewCompat.addWebMessageListener(viewer, HOST, setOf("*"), listener)
        }
    }

    // ----- Frame queries for IosWebAnswers -----

    fun certainSubframeFor(referer: String?): String = frames.certainSubframeFor(referer)

    fun emptySubframe(frameKey: String) = frames.emptySubframe(frameKey)

    fun findFrameForOrigin(origin: String): IosWebFrames.FrameMatch = frames.findFrameForOrigin(origin)

    // ----- Media controls and app pause/resume -----

    private fun runMediaControl(
        action: String,
        number: String,
    ) {
        if (action == "close") answers.closeFilm()
        val targets = frames.ownWorldHandles()
        if (targets.isEmpty()) {
            if (number != "0") tell("result", number, "0")
            return
        }
        if (number == "0") {
            for (handle in targets) handle.reply.postMessage("media:0:$action")
            return
        }
        val requestId = ++nextMediaQuery
        pendingMedia[requestId] = PendingMedia(number, targets.size)
        for (handle in targets) handle.reply.postMessage("media:$requestId:$action")
    }

    /** Combines one frame's authenticated media playback state answer into an in-flight query. */
    fun onMediaState(
        requestId: Long,
        state: Int,
    ) {
        val entry = pendingMedia[requestId] ?: return
        entry.bestState = mergeMediaState(entry.bestState, state)
        entry.remaining -= 1
        if (entry.remaining <= 0) {
            pendingMedia.remove(requestId)
            tell("result", entry.number, entry.bestState.toString())
        }
    }

    /** Priority: Playing (1) > Suspended (3) > Paused (2) > None (0). */
    private fun mergeMediaState(
        current: Int,
        next: Int,
    ): Int {
        fun rank(state: Int) =
            when (state) {
                1 -> 3
                3 -> 2
                2 -> 1
                else -> 0
            }
        return if (rank(next) > rank(current)) next else current
    }

    fun onAppPause() = runMediaControl("appPause", "0")

    fun onAppResume() = runMediaControl("appResume", "0")

    // ----- Where the page is, cookies, and pictures -----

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
        for (entry in pendingMedia.values) tell("result", entry.number, entry.bestState.toString())
        pendingMedia.clear()
        frames.close()
        answers.close()
        viewer.stopLoading()
        viewer.destroy()
    }
}
