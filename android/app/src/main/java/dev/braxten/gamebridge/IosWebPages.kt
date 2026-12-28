// The web pages an iPhone game shows: Android's own web viewer behind each WKWebView and UIWebView.
// Used by IosGameActivity.kt (the game's commands, keyboard and leaving) and IosPictureDrawing.kt (it draws a page
// at its place among the game's pictures). Uses IosWebPage.kt for one page.
// Main parts: IosWebNews (what the game hears), command, drawing, the keyboard, leaving and coming back.

package dev.braxten.gamebridge

import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Matrix
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature
import kotlin.math.abs
import kotlin.math.roundToInt

/** What the game is told of page `token`, and asked for each thing the page wants to load. */
internal class IosWebNews(
    val tell: (token: Long, kind: String, words: String) -> Unit,
    /** Null lets Android load it, an empty answer refuses it (ios/src/loader/android_web.rs). */
    val request: (token: Long, address: String, method: String, isPage: Boolean, headers: String) -> ByteArray?,
)

/**
 * The open pages by the game's number for them.
 *
 * Each viewer is a child of the view that draws the game's pictures (`parent`), which draws it where
 * the picture list has "web:" and its number. Touches come from the game, as it says which of its
 * views a finger is on. Everything here runs on the screen's own thread.
 */
internal class IosWebPages(
    private val context: Context,
    private val parent: ViewGroup,
    private val screen: ViewGroup,
    gameId: String,
    private val news: IosWebNews,
) {
    companion object {
        const val PATH = "web:"

        /** Stands between the words of a command (android_web.rs). */
        const val BETWEEN = '\u001f'

        fun available(context: Context) =
            context.packageManager.hasSystemFeature(PackageManager.FEATURE_WEBVIEW) &&
                WebView.getCurrentWebViewPackage() != null

        /** Nothing answers here. */
        private const val NOWHERE = "127.0.0.1:9"
        private var isNamed = false
    }

    private val pages = HashMap<Long, IosWebPage>()
    private val density = context.resources.displayMetrics.density
    private val corner = FloatArray(4)
    private val onScreen = Matrix()

    /** Where the phone's keyboard begins, in the screen's pixels from the top. */
    private var keyboardTop = Int.MAX_VALUE
    private var away = false
    private var isCutOff = false

    init {
        // Each game keeps its cookies and pages to itself; once, before the first viewer in this process.
        if (!isNamed) WebView.setDataDirectorySuffix(gameId.filter { it.isLetterOrDigit() || it == '.' || it == '-' })
        isNamed = true
    }

    /** Whether a page has the phone's keys. */
    val hasKeys get() = pages.values.any { it.viewer.hasFocus() }

    fun command(
        token: Long,
        name: String,
        words: List<String>,
    ) {
        if (name == "close") {
            pages.remove(token)?.let(::remove)
            return
        }
        if (name == "open") cutOff(words[6] != "1")
        val page = pages[token] ?: if (name == "open") open(token, words) ?: return else return
        page.command(name, words)
    }

    /**
     * Keeps every viewer of this process from the internet, whatever a page's scripts, workers and windows
     * try. What the game's side answers for a page (`IosWebNews.request`) comes before this.
     */
    private fun cutOff(off: Boolean) {
        if (off == isCutOff || !WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return
        isCutOff = off
        val proxies = ProxyController.getInstance()
        if (off) {
            val nowhere =
                ProxyConfig
                    .Builder()
                    .addProxyRule(NOWHERE)
                    .removeImplicitRules()
                    .build()
            proxies.setProxyOverride(nowhere, { it.run() }, {})
        } else {
            proxies.clearProxyOverride({ it.run() }, {})
        }
    }

    private fun open(
        token: Long,
        words: List<String>,
    ): IosWebPage? {
        val page =
            runCatching { IosWebPage(context, token, news, screen, words, density) { ended(it) } }
                .onFailure { android.util.Log.w("GameBridge", "no web viewer: $it") }
                .getOrNull()
        if (page == null) {
            news.tell(token, "failed", "${WebViewClient.ERROR_UNKNOWN}${BETWEEN}No web viewer${BETWEEN}0")
            return null
        }
        pages[token] = page
        parent.addView(page.viewer)
        if (away) page.viewer.onPause()
        return page
    }

    private fun remove(page: IosWebPage) {
        parent.removeView(page.viewer)
        page.close()
    }

    /** Android ended a page's process; its viewer can't be used again. */
    private fun ended(page: IosWebPage) {
        pages.remove(page.token)
        remove(page)
        news.tell(page.token, "ended", "")
    }

    /** The screen that shows the pages goes; the game hears so as if Android had ended them. */
    fun close() = pages.values.toList().forEach(::ended)

    // ----- Drawing -----

    /**
     * Draws a page over `wide` x `high` points at the canvas's place, by `child` (the parent's drawChild).
     *
     * A viewer is laid out as many of its own pixels wide as the page has points times the phone's
     * density, so that the page finds the width an iPhone would tell it.
     */
    fun draw(
        canvas: Canvas,
        path: String,
        wide: Float,
        high: Float,
        toScreen: Matrix,
        child: (Canvas, View) -> Unit,
    ) {
        val page = path.removePrefix(PATH).toLongOrNull()?.let { pages[it] } ?: return
        val viewer = page.viewer
        val (width, height) = (wide * density).roundToInt() to (high * density).roundToInt()
        place(page, width, height, toScreen)
        if (viewer.width == 0 || viewer.height == 0) return
        canvas.save()
        canvas.scale(wide / width, high / height)
        canvas.clipRect(0, 0, width, height)
        canvas.translate(-viewer.x, -viewer.y)
        child(canvas, viewer)
        canvas.restore()
        page.tellPlace()
    }

    /** Lays the viewer out where it is drawn, for the menus and marks Android puts beside its text. */
    private fun place(
        page: IosWebPage,
        width: Int,
        height: Int,
        toScreen: Matrix,
    ) {
        corner[0] = 0f
        corner[1] = 0f
        corner[2] = width / density
        corner[3] = height / density
        toScreen.mapPoints(corner)
        val left = corner[0].roundToInt()
        val top = corner[1].roundToInt()
        // What the keyboard covers is not part of the page meanwhile, so that it scrolls its field into view.
        val scale = (corner[3] - corner[1]) / height
        val covered = if (scale > 0f && page.viewer.hasFocus()) corner[3] - keyboardTop else 0f
        val shown = if (covered > 0f) (height - covered / scale).roundToInt().coerceAtLeast(1) else height
        val viewer = page.viewer
        val moved = abs(viewer.left - left) > 1 || abs(viewer.top - top) > 1
        if (viewer.width == width && viewer.height == shown && !moved) return
        // Not while the parent draws.
        parent.post {
            viewer.measure(
                View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(shown, View.MeasureSpec.EXACTLY),
            )
            viewer.layout(left, top, left + width, top + shown)
            parent.invalidate()
        }
    }

    /** The matrix from the game's points to the screen's pixels, for `draw`. */
    fun toScreen(
        area: List<Float>,
        screenWidth: Float,
        screenHeight: Float,
        placed: Matrix,
    ): Matrix {
        onScreen.set(placed)
        onScreen.postScale((area[2] - area[0]) / screenWidth, (area[3] - area[1]) / screenHeight)
        onScreen.postTranslate(area[0], area[1])
        return onScreen
    }

    // ----- The keyboard, leaving and coming back -----

    fun keyboard(top: Int) {
        keyboardTop = top
        if (pages.isNotEmpty()) parent.invalidate()
    }

    fun leave() {
        away = true
        pages.values.forEach { it.viewer.onPause() }
    }

    fun comeBack() {
        away = false
        pages.values.forEach { it.viewer.onResume() }
    }
}
