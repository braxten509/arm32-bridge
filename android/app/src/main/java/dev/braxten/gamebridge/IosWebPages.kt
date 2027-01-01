// The web pages an iPhone game shows: Android's own web viewer behind each WKWebView and UIWebView.
// Used by IosGameActivity.kt (the game's commands, keyboard, results and leaving) and IosPictureDrawing.kt
// (it draws a page at its place among the game's pictures). Uses IosWebPage.kt for one page.
// Main parts: IosWebNews, command and profile cleanup, drawing, permissions/dialogs/files, and leaving/coming back.

package dev.braxten.gamebridge

import android.app.Activity
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Matrix
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.ProfileStore
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature
import kotlin.math.abs
import kotlin.math.roundToInt

/** What the game is told of page `token`, and asked for each request, stream chunk, body, or credential hint. */
internal class IosWebNews(
    val tell: (token: Long, kind: String, words: String) -> Unit,
    /** Null lets Android load it; otherwise a tagged packet (ios/src/loader/android_web.rs). */
    val request: (token: Long, address: String, method: String, isPage: Boolean, headers: String) -> ByteArray?,
    val requestRead: (streamId: Long, buffer: ByteArray, offset: Int, length: Int) -> Int,
    val requestClose: (streamId: Long) -> Unit,
    val stageBody: (
        token: Long,
        bodyId: Long,
        documentId: Long,
        origin: String,
        method: String,
        address: String,
        contentType: String,
        bytes: ByteArray,
    ) -> Boolean,
    val refuseBody: (token: Long, bodyId: Long) -> Unit,
    val dropBody: (token: Long, bodyId: Long) -> Unit,
    val clearDocumentBodies: (token: Long, documentId: Long) -> Unit,
    val recordCredentials: (
        token: Long,
        documentId: Long,
        origin: String,
        method: String,
        address: String,
        mode: String,
    ) -> Unit,
)

/**
 * The open pages by the game's number for them.
 *
 * Each viewer is a child of the view that draws the game's pictures (`parent`), which draws it where
 * the picture list has "web:" and its number. Touches come from the game, as it says which of its
 * views a finger is on. Everything here runs on the screen's own thread.
 */
internal class IosWebPages(
    private val activity: Activity,
    private val parent: ViewGroup,
    private val screen: ViewGroup,
    gameId: String,
    private val news: IosWebNews,
) {
    companion object {
        const val PATH = "web:"

        /** Stands between the words of a command (android_web.rs). */
        const val BETWEEN = '\u001f'

        /** Prefix for temporary profiles created by `WKWebsiteDataStore.nonPersistentDataStore`. */
        const val EPHEMERAL_PREFIX = "ephemeral-"

        fun available(context: Context) =
            context.packageManager.hasSystemFeature(PackageManager.FEATURE_WEBVIEW) &&
                WebView.getCurrentWebViewPackage() != null

        /** Nothing answers here. */
        private const val NOWHERE = "127.0.0.1:9"
        private const val PROFILE_PREFERENCES = "gamebridge_web_profiles"
        private const val DEFERRED_DELETE_KEY = "deferred_deletes"
        private const val FIRST_FILE_REQUEST = 0x5200
        private const val FIRST_PERMISSION_REQUEST = 0x5300
        private const val MOST_REQUESTS = 0x100
        private var isNamed = false
        private var cleanedProfiles = false
        private val loadedProfiles = HashSet<String>()
    }

    private val pages = HashMap<Long, IosWebPage>()
    private val density = activity.resources.displayMetrics.density
    private val corner = FloatArray(4)
    private val onScreen = Matrix()
    private val profileStorePrefs = activity.getSharedPreferences(PROFILE_PREFERENCES, Context.MODE_PRIVATE)

    /** Profiles already loaded in this process whose cookies/storage should be wiped once their views close. */
    private val pendingProfileClears = HashSet<String>()

    /** Active media-capture confirmation dialogs dismissed on teardown. */
    private val openMediaDialogs = ArrayList<Pair<AlertDialog, () -> Unit>>()

    /** Open file-chooser requests awaiting `onActivityResult`. */
    private val fileChoosers = HashMap<Int, (Int, Intent?) -> Unit>()
    private var fileChooserCount = 0

    /** Open media-capture permission requests awaiting `onRequestPermissionsResult`. */
    private val permissionAsks = HashMap<Int, () -> Unit>()
    private var permissionAskCount = 0

    /** Where the phone's keyboard begins, in the screen's pixels from the top. */
    private var keyboardTop = Int.MAX_VALUE
    private var away = false
    private var isCutOff = false

    init {
        // Each game keeps its cookies and pages to itself; once, before the first viewer in this process.
        if (!isNamed) {
            WebView.setDataDirectorySuffix(gameId.filter { it.isLetterOrDigit() || it == '.' || it == '-' })
            isNamed = true
        }
        // Delete leftover ephemeral and previously deferred profiles BEFORE any profile is loaded.
        if (!cleanedProfiles && WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            cleanedProfiles = true
            cleanUnloadedProfilesAtStartup()
        }
    }

    private fun cleanUnloadedProfilesAtStartup() {
        val deferred = readDeferredDeletes()
        runCatching {
            val store = ProfileStore.getInstance()
            val names = store.allProfileNames.toSet()
            val remaining = HashSet(deferred)
            for (name in names) {
                if (name.startsWith(EPHEMERAL_PREFIX) || name in deferred) {
                    val deleted = runCatching { store.deleteProfile(name) }.getOrDefault(false)
                    if (deleted) remaining.remove(name)
                }
            }
            remaining.retainAll(store.allProfileNames.toSet())
            writeDeferredDeletes(remaining)
        }
    }

    private fun readDeferredDeletes(): MutableSet<String> =
        HashSet(profileStorePrefs.getStringSet(DEFERRED_DELETE_KEY, emptySet()).orEmpty())

    private fun writeDeferredDeletes(names: Set<String>) {
        profileStorePrefs.edit().putStringSet(DEFERRED_DELETE_KEY, HashSet(names)).apply()
    }

    /** Records that `profileName` has been loaded into Chromium in this process. */
    fun markProfileLoaded(profileName: String) {
        if (profileName.isNotEmpty()) loadedProfiles.add(profileName)
    }

    /** Whether a page has the phone's keys. */
    val hasKeys get() = pages.values.any { it.viewer.hasFocus() }

    fun command(
        token: Long,
        name: String,
        words: List<String>,
    ) {
        if (name == "deleteProfile") {
            val profileName = words.firstOrNull().orEmpty()
            val callbackId = words.getOrNull(1).orEmpty()
            deleteProfile(profileName, callbackId)
            return
        }
        if (name == "close") {
            pages.remove(token)?.let(::remove)
            return
        }
        if (name == "open") cutOff(words.getOrNull(6) != "1")
        val page = pages[token] ?: if (name == "open") open(token, words) ?: return else return
        page.command(name, words)
    }

    /**
     * Deletes an unloaded profile directly without calling `getProfile` (which would load it).
     *
     * Profiles already loaded in this process cannot be deleted by Chromium until restart, so they are
     * cleared when unused, queued for next-launch deletion, and reported accurately as deferred.
     */
    private fun deleteProfile(
        profileName: String,
        callbackId: String,
    ) {
        fun report(
            succeeded: Boolean,
            reason: String,
        ) {
            if (callbackId.isNotEmpty() && callbackId != "0") {
                val ok = if (succeeded) "1" else "0"
                news.tell(0L, "profileDeleted", "$callbackId$BETWEEN$ok$BETWEEN$reason")
            }
        }
        if (profileName.isEmpty() || !WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            report(true, "")
            return
        }
        val inUse = pages.values.any { it.profileName == profileName }
        if (inUse || profileName in loadedProfiles) {
            val deferred = readDeferredDeletes()
            deferred.add(profileName)
            writeDeferredDeletes(deferred)
            if (inUse) {
                pendingProfileClears.add(profileName)
            } else {
                clearLoadedProfileData(profileName)
            }
            report(false, "Profile is loaded in this process and scheduled for deletion on next launch.")
            return
        }
        val outcome =
            runCatching {
                val store = ProfileStore.getInstance()
                if (profileName !in store.allProfileNames) {
                    true
                } else {
                    store.deleteProfile(profileName)
                }
            }.getOrDefault(false)
        val deferred = readDeferredDeletes()
        if (outcome) {
            deferred.remove(profileName)
            writeDeferredDeletes(deferred)
            report(true, "")
        } else {
            deferred.add(profileName)
            writeDeferredDeletes(deferred)
            report(false, "Profile could not be deleted now and was scheduled for next launch.")
        }
    }

    /** Clears cookies and storage of an already-loaded profile once its last view closes. */
    private fun clearLoadedProfileData(profileName: String) {
        pendingProfileClears.remove(profileName)
        if (profileName !in loadedProfiles) return
        runCatching {
            ProfileStore.getInstance().getProfile(profileName)?.let { profile ->
                profile.cookieManager.removeAllCookies(null)
                profile.webStorage.deleteAllData()
            }
        }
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
            runCatching { IosWebPage(activity, token, news, screen, words, density, this) { ended(it) } }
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
        val profile = page.profileName
        parent.removeView(page.viewer)
        page.close()
        if (profile.isNotEmpty() && profile in pendingProfileClears &&
            pages.values.none { it.profileName == profile }
        ) {
            clearLoadedProfileData(profile)
        }
    }

    /** Android ended a page's process; its viewer can't be used again. */
    private fun ended(page: IosWebPage) {
        pages.remove(page.token)
        remove(page)
        news.tell(page.token, "ended", "")
    }

    /** The screen that shows the pages goes; the game hears so as if Android had ended them. */
    fun close() {
        openMediaDialogs.toList().forEach { (dialog, deny) ->
            runCatching { dialog.dismiss() }
            deny()
        }
        openMediaDialogs.clear()
        fileChoosers.values.toList().forEach { it(Activity.RESULT_CANCELED, null) }
        fileChoosers.clear()
        permissionAsks.clear()
        pages.values.toList().forEach(::ended)
    }

    // ----- Permissions, media confirmation dialog, and file chooser -----

    fun hasPermissions(permissions: List<String>): Boolean =
        permissions.all { activity.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }

    fun requestPermissions(
        permissions: List<String>,
        done: () -> Unit,
    ) {
        val missing = permissions.filter { activity.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isEmpty()) {
            done()
            return
        }
        val code = FIRST_PERMISSION_REQUEST + permissionAskCount++ % MOST_REQUESTS
        permissionAsks.put(code, done)?.invoke()
        activity.requestPermissions(missing.toTypedArray(), code)
    }

    fun answered(request: Int): Boolean {
        val done = permissionAsks.remove(request) ?: return false
        done()
        return true
    }

    /** Shows one plain WebKit-style Allow / Don't Allow prompt for `WKPermissionDecisionPrompt`. */
    fun askMediaPermission(
        siteLabel: String,
        captureType: Int,
        done: (Boolean) -> Unit,
    ) {
        val resourceText =
            when (captureType) {
                0 -> "the camera"
                1 -> "the microphone"
                else -> "the camera and microphone"
            }
        var settled = false
        val settle = { allowed: Boolean ->
            if (!settled) {
                settled = true
                done(allowed)
            }
        }
        var entry: Pair<AlertDialog, () -> Unit>? = null
        val dialog =
            AlertDialog
                .Builder(activity, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setMessage("Allow $siteLabel to use $resourceText?")
                .setPositiveButton("Allow") { _, _ ->
                    entry?.let(openMediaDialogs::remove)
                    settle(true)
                }.setNegativeButton("Don't Allow") { _, _ ->
                    entry?.let(openMediaDialogs::remove)
                    settle(false)
                }.setOnCancelListener {
                    entry?.let(openMediaDialogs::remove)
                    settle(false)
                }.create()
        entry = dialog to { settle(false) }
        openMediaDialogs.add(entry)
        runCatching { dialog.show() }.onFailure {
            openMediaDialogs.remove(entry)
            settle(false)
        }
    }

    fun openFileChooser(
        intent: Intent,
        done: (Int, Intent?) -> Unit,
    ): Boolean {
        val code = FIRST_FILE_REQUEST + fileChooserCount++ % MOST_REQUESTS
        fileChoosers.put(code, done)?.invoke(Activity.RESULT_CANCELED, null)
        return try {
            activity.startActivityForResult(intent, code)
            true
        } catch (_: ActivityNotFoundException) {
            fileChoosers.remove(code)
            false
        } catch (_: SecurityException) {
            fileChoosers.remove(code)
            false
        }
    }

    fun activityResult(
        request: Int,
        result: Int,
        data: Intent?,
    ): Boolean {
        val done = fileChoosers.remove(request) ?: return false
        done(result, data)
        return true
    }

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

    /** Lays the viewer out where it is drawn, for menus, safe-area insets and marks beside text. */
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
            viewer.requestApplyInsets()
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
        pages.values.forEach {
            it.onAppPause()
            it.viewer.onPause()
        }
    }

    fun comeBack() {
        away = false
        pages.values.forEach {
            it.viewer.onResume()
            it.onAppResume()
        }
    }
}
