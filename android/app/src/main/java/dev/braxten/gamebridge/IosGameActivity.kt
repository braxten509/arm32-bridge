// The full-screen Android screen that runs an iPhone game, in its own process.
//
// Used by IphoneGames.kt (it starts the screen); its native methods are called from the Rust iPhone layer (ios/src/android.rs).
// Each game has a process of its own (IosPlaces.kt); IosGamePlaces.kt declares the screens of the further places.
// Uses IosPicturesView.kt, IosPhoneViews.kt, IosSensors.kt, IosControllers.kt, IosVibration.kt, KeyboardInput.kt, IosPhotoPicker.kt, IosServicesActivity.kt, IosActivityHelpers.kt, IphoneScreen.kt, IosScreenTurns.kt, GameSettings.kt, NewestVersion.kt and Plist.kt.
//
// Main parts: lifecycle (create, pause, resume), the game surface, touches, controllers, video, sound interruptions, and the native calls.

package dev.braxten.gamebridge

import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.FrameLayout
import java.io.File

/**
 * Runs an iPhone game full screen (an unpacked .app folder; 64-bit, or 32-bit on the translator).
 *
 * It is started with the folder in the "app" extra; the game's own writable files go to this
 * app's files/ios/<folder name>. It runs in its own process, so a game that stops can't take
 * Game Bridge down with it, and several games can stay open side by side.
 */
open class IosGameActivity :
    IosServicesActivity(),
    SurfaceHolder.Callback {
    companion object {
        /** The game running in this process (one per process), or null. */
        private var startedApp: String? = null

        /** The player left and the game let go of its window; it waits for a new one. */
        private var away = false

        /** Game screens open in this process (a new one may open as an old one closes). */
        private var screens = 0
        private var visibleScreen: IosGameActivity? = null
        private var network: IosNetwork? = null

        /** The newest game screen of this process. */
        private var latest: IosGameActivity? = null

        /** The pipe the "game stopped" byte comes down, kept process-wide across rebuilds. */
        private var stopPipe: ParcelFileDescriptor? = null

        /** Launch orientation request kept across activity rebuilds so Rust can restore it. */
        private var savedLaunchOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED

        /** Another game needs the room (IosPlaceNews.kt): the game saves and its process ends. */
        fun endForRoom() {
            latest?.endWhileUnseen()
        }
    }

    private val started get() = startedApp != null
    private val audioSession: IosAudioSession by lazy {
        IosAudioSession(
            this,
            { began, resume ->
                if (started) nativeAudioInterruption(began, resume)
                if (videoCreated) video.mute(began)
            },
            { kind, device, reason -> if (started) nativeAudioRoute(kind, device, reason) },
        )
    }
    private lateinit var root: FrameLayout

    /** The game's video, over the game and under its pictures. */
    private var videoCreated = false
    private val video: IosVideo by lazy {
        videoCreated = true
        IosVideo(this, audioSession, root, { pictures.bringToFront() }, videoNews)
    }
    private val printing by lazy { IosPrinting(this) }
    private val videoNews =
        IosVideoNatives.run { IosVideo.News(::prepared, ::clock, ::seekFinished, ::ended) }

    /** The game's UIKit pictures, drawn over the game and its video. */
    private lateinit var pictures: IosPicturesView

    /** What Android draws among them itself; none on a screen that closes at once to switch games. */
    private var phoneViews: IosPhoneViews? = null

    /** Takes the phone keyboard's letters while the game edits text. */
    private lateinit var keyboard: KeyboardInput

    /** Hardware motion sensors forwarded to UIAccelerometer, CoreMotion, and UIDevice. */
    private var sensors: IosSensors? = null

    /** The phone's game controllers. */
    private var controllers: IosControllers? = null

    /** Makes the phone or a controller vibrate when the game asks. */
    private lateinit var vibration: IosVibration

    /** True while this activity is between onResume and onPause. */
    private var resumed = false

    private val mainHandler = Handler(Looper.getMainLooper())
    private val confirmFocus = Runnable { sendLifecycle() }
    private var pendingSurface: SurfaceHolder? = null
    private var pendingWidth = 0
    private var pendingHeight = 0
    private var switching = false
    private val memoryWatch = IosMemoryWatch(this, mainHandler) { warnMemory() }

    /** True once the crash-report pipe has fired so closing after a crash never triggers auto-offline. */
    private var crashed = false

    private lateinit var screenRules: IphoneScreen.Rules

    /** How the screen was asked to face when the game started. */
    private var launchOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED

    /** The one path that tells the game its screen turned. */
    private val turns =
        IosScreenTurns(this) { width, height, orientation -> nativeDisplayTurned(width, height, orientation) }

    /** Asked just before a program is loaded; a game was asked about on its way here (OpenIphoneGame.kt). */
    protected open fun mayRun(app: File): Boolean = true

    /** The app a screen's program belongs to: a game's own folder (IosExtensionActivity.kt differs). */
    protected open fun ownerFolder(app: File): File = app

    /** Where the program's own files go. */
    protected open fun homeFolder(app: File): File = File(filesDir, "ios/" + app.nameWithoutExtension)

    /** Settings beside the ones of the game's card, each with ";" before it. */
    protected open fun moreSettings(): String = ""

    /** Gives the card in the recent apps the game's name and picture. */
    protected open fun nameCard(
        app: File,
        name: String,
    ) = nameIosTask(this, app, name)

    override fun onCreate(savedInstanceState: Bundle?) {
        screens++
        super.onCreate(savedInstanceState)
        if (switchingGames(intent) || runsElsewhere(intent)) return
        latest = this
        screenRules = iosScreenRules(appFolder(intent))
        if (started && screenRules.crossShape) {
            launchOrientation = savedLaunchOrientation
        } else {
            requestedOrientation = iosActivityOrientation(screenRules.request)
            launchOrientation = requestedOrientation
        }
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val view = SurfaceView(this)
        view.holder.addCallback(this)
        root = FrameLayout(this)
        root.addView(view)
        pictures =
            IosPicturesView(this).apply {
                onUp = { viewId, number -> if (started) nativePicturesUp(viewId, number) }
                liveFrame = { scene, time, into -> if (started) nativeLiveFrame(scene, time, into) else -1 }
                liveRelease = { if (started) nativeLiveRelease(it) }
                animationLead = { if (started) nativeAnimationLead(it) }
            }
        root.addView(pictures)
        phoneViews = IosPhoneViews(this, pictures, root)
        keyboard =
            KeyboardInput(
                context = this,
                typed = { if (started) nativeType(it) },
                deleted = { before, after, byCodePoint ->
                    if (started) nativeDeleteText(before, after, byCodePoint)
                },
                isStarted = { started },
            )
        root.addView(keyboard, FrameLayout.LayoutParams(1, 1))
        keyboard.follow(root) { top ->
            if (started) nativeKeyboardTop(top, root.width, root.height)
            phoneViews?.pages?.keyboard(top)
        }
        sensors =
            IosSensors(
                context = this,
                onAccelerometer = { x, y, z, timestamp ->
                    if (started && !away) nativeAccelerometer(x, y, z, timestamp)
                },
                onGyroscope = { x, y, z, timestamp ->
                    if (started && !away) nativeGyroscope(x, y, z, timestamp)
                },
                onMagnetometer = { x, y, z, accuracy, timestamp ->
                    if (started && !away) nativeMagnetometer(x, y, z, accuracy, timestamp)
                },
                onAttitude = { x, y, z, w, magnetic, timestamp ->
                    if (started && !away) nativeAttitude(x, y, z, w, magnetic, timestamp)
                },
            )
        controllers = IosControllers(this, controllerListener)
        vibration = IosVibration(this)
        setContentView(root)
        // The keyboard covers the game's lower part; the game's window keeps its size.
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING)
        useTopScreenRate()
        window.insetsController?.let {
            it.hide(WindowInsets.Type.systemBars())
            it.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
        if (started) {
            appFolder(intent)?.let { app ->
                val owner = ownerFolder(File(app))
                phoneViews?.rebind(iosGameId(owner))
                nameCard(File(app), iosGameName(this, File(app)))
            }
            rebindPhoneServices(resumed)
            nativeSetScreenRate(topScreenRate())
            sendConfiguration(notify = true)
            nativeAccessibility(iosAccessibilitySwitches(this))
            nativeRebindActivity(pictures.viewId)
        }
    }

    private val photos =
        IosPhotoPicker(this, { iosGameId(File(appFolder(intent).orEmpty())) }) { token, files ->
            if (started) nativeMediaPicked(token, files)
        }

    /** Runs [work] on the UI thread against whichever game activity is current when it executes. */
    private fun onCurrentUi(
        onGone: (() -> Unit)? = null,
        work: IosGameActivity.() -> Unit,
    ) {
        mainHandler.post {
            val current = latest?.takeIf { !it.isFinishing && !it.isDestroyed }
            if (current != null) current.work() else onGone?.invoke()
        }
    }

    /** Called by the game (any thread): the player is to choose pictures or videos. */
    @Suppress("unused")
    fun pickMedia(
        token: Long,
        kinds: String,
        limit: Int,
    ) {
        onCurrentUi(onGone = { if (started) nativeMediaPicked(token, "") }) {
            photos.open(token, kinds, limit)
        }
    }

    override fun onActivityResult(
        request: Int,
        result: Int,
        data: android.content.Intent?,
    ) {
        if (started && phoneViews?.activityResult(request, result, data) == true) return
        if (!started || !photos.chosen(request, result, data)) super.onActivityResult(request, result, data)
    }

    override fun onRequestPermissionsResult(
        request: Int,
        permissions: Array<out String>,
        results: IntArray,
    ) {
        if (!started || phoneViews?.answered(request) != true) {
            super.onRequestPermissionsResult(request, permissions, results)
        }
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        // Android brings a closed game screen back with the request it first opened with; the newest one says which game.
        if (!started && appFolder(intent) != appFolder(this.intent)) {
            setIntent(intent)
            recreate()
            return
        }
        if (!switchingGames(intent)) tellPhoneServices(intent)
    }

    /** The game's folder; a shortcut made before the game moved into the Game Bridge folder still has the old one. */
    private fun appFolder(intent: android.content.Intent) =
        intent.getStringExtra("app")?.let { Games.current(this, File(it)).path }

    /** A card of the recent apps may name a game that runs in another place now: that one comes forward. */
    private fun runsElsewhere(intent: android.content.Intent): Boolean {
        if (started || intent.flags and android.content.Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) return false
        val app = appFolder(intent) ?: return false
        val place = IosPlaces.elsewhere(this, app) ?: return false
        startIosActivity(this, IphoneGames.intent(this, File(app), IosPlaces.activityClass(place)))
        finishAndRemoveTask()
        return true
    }

    private fun endWhileUnseen() {
        if (!started || switching || visibleScreen != null) return
        switching = true
        nativePrepareShutdown()
        endWhenSettled(SystemClock.elapsedRealtime() + 10_000) {
            finishAndRemoveTask()
            finishGameProcess()
        }
    }

    /** Another game asked for while one runs here: start this process over for it. */
    private fun switchingGames(intent: android.content.Intent): Boolean {
        val app = appFolder(intent) ?: return false
        if (startedApp == null || startedApp == app) return false
        if (!switching) {
            switching = true
            nativePrepareShutdown()
            endWhenSettled(SystemClock.elapsedRealtime() + 10_000) {
                startIosActivity(this, intent)
                android.os.Process.killProcess(android.os.Process.myPid())
            }
        }
        return true
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        useTopScreenRate()
        if (started) {
            nativeSetScreenRate(topScreenRate())
            sendConfiguration(notify = true, config = newConfig)
            nativeAccessibility(iosAccessibilitySwitches(this))
        } else {
            tryStartPending(newConfig)
        }
    }

    override fun onMultiWindowModeChanged(
        isInMultiWindowMode: Boolean,
        newConfig: Configuration,
    ) {
        super.onMultiWindowModeChanged(isInMultiWindowMode, newConfig)
        if (!started) tryStartPending(newConfig)
    }

    private fun screenCannotTurn(config: Configuration = resources.configuration): Boolean {
        val desktop =
            (config.uiMode and Configuration.UI_MODE_TYPE_MASK) == Configuration.UI_MODE_TYPE_DESK ||
                packageManager.hasSystemFeature(PackageManager.FEATURE_PC)
        return IphoneScreen.cannotTurn(
            isInMultiWindowMode,
            desktop,
            config.smallestScreenWidthDp,
            Build.VERSION.SDK_INT,
        )
    }

    private fun tryStartPending(config: Configuration = resources.configuration) {
        val holder = pendingSurface ?: return
        val cannotTurn = screenCannotTurn(config)
        if (started || !holder.surface.isValid || !screenRules.surfaceReady(pendingWidth, pendingHeight, cannotTurn)) {
            return
        }
        if (screenRules.crossShape) {
            val held = IphoneScreen.orientationOf(iosDisplayOrientation(this, pendingWidth, pendingHeight))
            val decided = iosScreenRules(appFolder(intent), held)
            if (held != null && !screenRules.allows(held) && !cannotTurn) {
                screenRules = decided
                requestedOrientation = iosActivityOrientation(decided.request)
                return
            }
            startGame(holder, pendingWidth, pendingHeight, decided.orientation.number)
            return
        }
        startGame(holder, pendingWidth, pendingHeight, null)
    }

    /** Sends dark mode, Dynamic Type size, RTL direction, and system languages to the iOS runtime. */
    private fun sendConfiguration(
        notify: Boolean,
        config: Configuration = resources.configuration,
    ) {
        val dark = (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
        val category = IphoneScreen.contentSizeCategory(config.fontScale)
        val rightToLeft = config.layoutDirection == View.LAYOUT_DIRECTION_RTL
        val locales = config.locales
        val languages =
            (0 until locales.size()).joinToString(",") { index -> locales[index].toLanguageTag() }
        val localeId = if (locales.isEmpty) "" else locales[0].toLanguageTag()
        nativeConfiguration(dark, category, rightToLeft, languages, localeId, notify)
    }

    private fun reportConnectivity(transport: Int) {
        if (started) nativeConnectivity(transport)
    }

    private fun reportNetworkModeChanged() {
        if (started) nativeNetworkModeChanged()
    }

    override fun surfaceCreated(holder: SurfaceHolder) {}

    override fun surfaceChanged(
        holder: SurfaceHolder,
        format: Int,
        width: Int,
        height: Int,
    ) {
        if (started) {
            if (away) {
                away = false
                nativeResume(holder.surface, width, height)
            } else {
                nativeResize(width, height)
            }
            turns.surface(width, height)
            syncSensors()
            return
        }
        pendingSurface = holder
        pendingWidth = width
        pendingHeight = height
        tryStartPending()
    }

    private fun startGame(
        holder: SurfaceHolder,
        width: Int,
        height: Int,
        decidedOrientation: Int?,
    ) {
        if (started || !holder.surface.isValid) return
        val app = appFolder(intent) ?: return finish()
        val home = homeFolder(File(app)).path
        val owner = ownerFolder(File(app))
        val ownerHome = homeFolder(owner)
        val name = iosGameName(this, File(app))
        if (!mayRun(File(app))) return finish()
        // Now, not when the program is up: the place's reservation is this game's from here on.
        IosPlaces.claim(this, app, iosGameId(File(app)))
        System.loadLibrary(Games.iphoneEngine(File(app)))
        nativeSetReport(name, iosReportFolder().path)
        // The settings on in its card's Settings (saved, so they hold after a restart).
        nativeSetSettings(
            GameSettings.env(filesDir, iosGameId(owner)) + NewestVersion.env(filesDir, iosGameId(owner)) +
                moreSettings() + IosApps.proofSetting(File(app)),
        )
        NewestVersion.refresh(filesDir, iosGameId(owner))
        nativeSetScreenRate(topScreenRate())
        sendConfiguration(notify = false)
        nativeAccessibility(iosAccessibilitySwitches(this))
        sensors?.let {
            nativeSetSensors(
                it.hasAccelerometer,
                it.hasGyroscope,
                it.hasMagnetometer,
                it.hasDeviceMotion,
                it.hasMagneticAttitude,
            )
        }
        nativeSetVibrates(vibration.phoneVibrates)
        phoneViews?.start(this, iosGameId(owner))
        startPhoneServices(iosGameId(owner), owner, ownerHome, resumed)
        val gameNetwork =
            IosNetwork(
                applicationContext,
                File(ownerHome, "gamebridge-offline"),
                { transport -> latest?.reportConnectivity(transport) },
                { latest?.reportNetworkModeChanged() },
            )
        nativeConnectivity(gameNetwork.current())
        // Not before now: the sound's news goes to the engine, which was only just loaded.
        if (resumed) audioSession.startWatching()
        savedLaunchOrientation = launchOrientation
        // Before the game's first code can ask which way the phone is held.
        if (decidedOrientation != null) {
            turns.start(width, height, decidedOrientation)
        } else {
            turns.surface(width, height)
        }
        if (!nativeStart(
                holder.surface,
                app,
                home,
                width,
                height,
                visibleScreen === this && hasWindowFocus(),
                pictures.viewId,
            )
        ) {
            // The next game may need the other engine, and must not find anything of this one.
            finishAndRemoveTask()
            finishGameProcess()
            return
        }
        startedApp = app
        pendingSurface = null
        nameCard(File(app), name)
        network = gameNetwork.also { it.start() }
        if (visibleScreen !== this) nativeLifecycle(false, false)
        syncSensors()
        stopPipe =
            watchIosStopPipe({ latest }, name, nativeNoticeFd()) {
                latest?.crashed = true
                latest?.let { if (it.videoCreated) it.video.close() }
            }
    }

    /** Swiping the game away gives it a chance to finish saving before the process exits. */
    override fun onDestroy() {
        screens--
        mainHandler.removeCallbacks(confirmFocus)
        pendingSurface = null
        sensors?.stop()
        phoneViews?.close(rebuilding = !isFinishing)
        if (videoCreated) video.close()
        if (started && isFinishing) photos.cancelAll()
        if (started) {
            if (isFinishing && screens == 0) controllers?.close() else controllers?.stop()
        }
        if (::vibration.isInitialized) vibration.close()
        if (latest === this) latest = null
        super.onDestroy()
        if (isFinishing && started && screens == 0 && !switching && !crashed) {
            nativePrepareShutdown()
            endWhenSettled(SystemClock.elapsedRealtime() + 10_000) {
                if (screens == 0) finishGameProcess()
            }
        }
    }

    private fun endWhenSettled(
        deadline: Long,
        finish: () -> Unit,
    ) {
        when {
            nativeSettled() -> {
                finish()
            }

            SystemClock.elapsedRealtime() < deadline -> {
                mainHandler.postDelayed({ endWhenSettled(deadline, finish) }, 250)
            }

            else -> {
                // A hung game still owns its save callback. Let Android manage the process.
                switching = false
            }
        }
    }

    private fun finishGameProcess() {
        IosPlaces.release(this)
        android.os.Process.killProcess(android.os.Process.myPid())
    }

    override fun onStart() {
        super.onStart()
        visibleScreen = this
        sendLifecycle()
        memoryWatch.start()
        turns.start()
    }

    override fun onStop() {
        mainHandler.removeCallbacks(confirmFocus)
        if (started) controllers?.releaseHeld()
        memoryWatch.stop()
        turns.stop()
        if (visibleScreen === this) {
            visibleScreen = null
            if (started && !switching && !crashed) nativeLifecycle(false, false)
        }
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus && started) audioSession.regainFocus()
        // Recheck after queued window events so a brief focus flicker stays invisible to the game.
        mainHandler.removeCallbacks(confirmFocus)
        mainHandler.post(confirmFocus)
    }

    private fun sendLifecycle() {
        if (started && visibleScreen === this && !switching && !crashed) {
            val focused = hasWindowFocus()
            if (!focused) controllers?.releaseHeld()
            nativeLifecycle(true, focused)
        }
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        memoryWatch.told(level)
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onLowMemory() {
        super.onLowMemory()
        warnMemory()
    }

    private fun warnMemory() {
        if (!started || visibleScreen !== this || crashed || switching) return
        nativeMemoryWarning()
        IosPlaces.endLongestUnused(this)
    }

    override fun onPause() {
        resumed = false
        syncSensors()
        super.onPause()
        if (started && videoCreated) video.leave()
        phoneViews?.leave()
        if (started) audioSession.stopWatching()
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        if (started) IosPlaces.used(this)
        if (started) nativeAccessibility(iosAccessibilitySwitches(this))
        syncSensors()
        if (started) audioSession.startWatching()
        if (started && videoCreated) video.comeBack()
        phoneViews?.comeBack()
    }

    /** The game feels the phone's motion and controllers, and can vibrate, only while it is on screen. */
    private fun syncSensors() {
        val onScreen = started && resumed && !away
        if (onScreen) {
            sensors?.start()
            controllers?.start()
        } else {
            sensors?.stop()
            controllers?.stop()
        }
        if (::vibration.isInitialized) vibration.allow(onScreen)
    }

    private val controllerListener =
        object : ControllerListener {
            override fun joined(
                device: InputDevice,
                vibrates: Boolean,
            ) {
                if (started) nativeControllerJoined(device.id, device.name, device.vendorId, device.productId, vibrates)
            }

            override fun left(device: Int) {
                if (started) nativeControllerLeft(device)
            }

            override fun moved(
                device: Int,
                axes: FloatArray,
                buttons: Int,
            ) {
                if (started) nativeControllerMoved(device, axes, buttons)
            }
        }

    // Before anything on screen sees them, so a controller never moves Android's own focus or goes back.
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        // A web page's keyboard sends some of its keys this way; only going back is not the page's.
        if (phoneViews?.pages?.hasKeys == true && event.keyCode != KeyEvent.KEYCODE_BACK) {
            return super.dispatchKeyEvent(event)
        }
        // The program's focus system hears the keys too; they still go where they always did.
        if (started && event.action == KeyEvent.ACTION_DOWN) forwardIosFocusKey(event, ::nativeFocusKey)
        return (started && (controllers?.key(event) == true || forwardIosKey(event))) ||
            super.dispatchKeyEvent(event)
    }

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean =
        (started && controllers?.motion(event) == true) ||
            (started && forwardIosHover(event, ::nativeMouse)) ||
            super.dispatchGenericMotionEvent(event)

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        if (pendingSurface === holder) pendingSurface = null
        // Android needs the drawing surface back even if the game is still visible.
        if (started && !away) {
            away = true
            syncSensors()
            nativePause()
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (started) {
            forwardIosMouseButton(event, ::nativeMouse)
            forwardIosTouches(event, ::nativeTouch)
        }
        return true
    }

    /** A program asked for the screen to face this way: 1 to 4 as iOS counts, 0 to stay put, -1 as launched. */
    @Suppress("unused")
    fun turnScreen(orientation: Int) {
        onCurrentUi { requestedOrientation = iosOrientationFor(orientation, launchOrientation) }
    }

    /** Called by the game (any thread): have Android's screen reader announce words. */
    @Suppress("unused")
    fun announce(words: String) = onCurrentUi { announceIosWords(root, words) }

    /** Called by the game (any thread): the icon of a mouse pointer (IosMouse.showIosPointer). */
    @Suppress("unused")
    fun pointerLooks(icon: Int) = onCurrentUi { showIosPointer(root, icon) }

    /** Called by the game (any thread): show a video file over the game. */
    @Suppress("unused")
    fun playVideo(
        path: String,
        token: Long,
        milliseconds: Long,
    ) {
        onCurrentUi { video.play(path, token, milliseconds) }
    }

    /** Called by the game (any thread): the UIKit pictures to draw (IosPicturesView.show). */
    @Suppress("unused")
    fun showPictures(
        list: String,
        viewId: Long,
        number: Long,
    ) {
        val sent = System.nanoTime()
        onCurrentUi(
            onGone = { IosPictureList.liveScene(list)?.let { if (started) nativeLiveRelease(it) } },
        ) {
            if (pictures.viewId == viewId) {
                pictures.show(list, number, sent)
            } else {
                IosPictureList.liveScene(list)?.let { if (started) nativeLiveRelease(it) }
            }
        }
    }

    /** Called by the game (any thread): something to do for one of its web pages (IosWebPages.command). */
    @Suppress("unused")
    fun webPage(
        token: Long,
        command: String,
        words: String,
    ) = onCurrentUi { phoneViews?.webPage(token, command, words) }

    /** Called by the game (any thread): something to do for its camera (IosCamera.command). */
    @Suppress("unused")
    fun camera(
        command: String,
        words: String,
    ) = onCurrentUi { phoneViews?.camera(command, words) }

    /** Called by the game (any thread): it started (true) or stopped (false) editing text. */
    @Suppress("unused")
    fun showKeyboard(up: Boolean) = onCurrentUi { keyboard.show(up) }

    /** Called by the game (any thread): what a device does from now on (IosVibration.feel). */
    @Suppress("unused")
    fun feel(
        device: Int,
        tap: Float,
        tapSharpness: Float,
        buzz: Float,
        milliseconds: Int,
    ) {
        val target = latest?.takeIf { !it.isDestroyed } ?: this
        if (target::vibration.isInitialized) target.vibration.feel(device, tap, tapSharpness, buzz, milliseconds)
    }

    /** Called by the game (any thread): a step of a print job (IosPrinting.step). */
    @Suppress("unused")
    fun print(
        step: Int,
        number: Long,
        layout: Long,
        text: String,
        value: Int,
    ) = onCurrentUi { printing.step(step, number, layout, text, value) }

    /** Called by the game (any thread): hold the video where it is. */
    @Suppress("unused")
    fun pauseVideo(token: Long) = onCurrentUi { video.hold(token, true) }

    /** Called by the game (any thread): go on from where it was held. */
    @Suppress("unused")
    fun resumeVideo(token: Long) = onCurrentUi { video.hold(token, false) }

    /** Called by the game (any thread): take the video off the screen. */
    @Suppress("unused")
    fun stopVideo(token: Long) = onCurrentUi { video.stop(token) }

    @Suppress("unused")
    fun seekVideo(
        token: Long,
        number: Long,
        milliseconds: Long,
    ) {
        onCurrentUi(onGone = { if (started) videoNews.seekFinished(token, number, false) }) {
            video.seek(token, number, milliseconds)
        }
    }

    /** Called by the game (any thread): how loud its video is, 0 to 1. */
    @Suppress("unused")
    fun videoVolume(
        token: Long,
        volume: Float,
    ) {
        onCurrentUi { video.loudness(token, volume) }
    }

    /** Called by the iOS offline layer only while internet access is on to fetch a live HTTP/HTTPS request. */
    @Suppress("unused")
    fun performLiveHttp(
        method: String,
        urlString: String,
        headerLines: String,
        body: ByteArray?,
        idleMillis: Int,
        resourceMillis: Int,
        destination: String?,
        spoolFolder: String?,
        task: Long,
        transferId: Long,
        uploadLength: Long,
        resumeOffset: Long,
        flags: Int,
    ): ByteArray? {
        val transfer =
            OfflineIosHttp.Transfer(
                idleMillis,
                resourceMillis,
                destination,
                spoolFolder,
                task,
                transferId,
                uploadLength,
                resumeOffset,
                flags,
            ) { count, total, expected ->
                nativeDownloadProgress(task, count, total, expected)
            }
        return OfflineIosHttp.perform(method, urlString, headerLines, body, transfer)
    }

    /** Called by the iOS network layer to interrupt an active HTTP connection when a task cancels. */
    @Suppress("unused")
    fun cancelLiveHttp(task: Long) = OfflineIosHttp.cancel(task)

    /** Called over JNI by the iOS TLS layer to drive one Android SSLEngine request. */
    @Suppress("unused")
    fun tlsChannelCall(request: ByteArray): ByteArray = IosTlsChannel.call(request)

    fun keyCall(request: ByteArray): ByteArray = IosSecKeys.call(request)

    private external fun nativeDownloadProgress(
        task: Long,
        count: Long,
        total: Long,
        expected: Long,
    ): Boolean

    private external fun nativeSettled(): Boolean

    private external fun nativeLifecycle(
        visible: Boolean,
        focused: Boolean,
    )

    private external fun nativePrepareShutdown()

    private external fun nativeMemoryWarning()

    private external fun nativeMediaPicked(
        token: Long,
        files: String,
    )

    private external fun nativeConnectivity(transport: Int)

    private external fun nativeNetworkModeChanged()

    private external fun nativeAudioRoute(
        kind: Int,
        device: Int,
        reason: Int,
    )

    private external fun nativeAudioInterruption(
        began: Boolean,
        shouldResume: Boolean,
    )

    private external fun nativeStart(
        surface: android.view.Surface,
        app: String,
        home: String,
        width: Int,
        height: Int,
        focused: Boolean,
        picturesViewId: Long,
    ): Boolean

    private external fun nativeTouch(
        finger: Int,
        phase: Int,
        x: Float,
        y: Float,
        time: Long,
        history: DoubleArray?,
        isLast: Boolean,
    )

    private external fun nativeAccessibility(switches: Int)

    private external fun nativeFocusKey(key: Int)

    private external fun nativeMouse(
        phase: Int,
        x: Float,
        y: Float,
        modifiers: Int,
    )

    private external fun nativeControllerJoined(
        device: Int,
        name: String,
        vendor: Int,
        product: Int,
        vibrates: Boolean,
    )

    private external fun nativeControllerLeft(device: Int)

    private external fun nativeControllerMoved(
        device: Int,
        axes: FloatArray,
        buttons: Int,
    )

    private external fun nativeSetVibrates(vibrates: Boolean)

    private external fun nativeType(text: String)

    private external fun nativeDeleteText(
        before: Int,
        after: Int,
        byCodePoint: Boolean,
    )

    private external fun nativeKeyboardTop(
        top: Int,
        width: Int,
        height: Int,
    )

    private external fun nativeResize(
        width: Int,
        height: Int,
    )

    private external fun nativeDisplayTurned(
        width: Int,
        height: Int,
        orientation: Int,
    )

    private external fun nativePause()

    private external fun nativeNoticeFd(): Int

    private external fun nativeSetReport(
        name: String,
        folder: String,
    )

    private external fun nativeSetSettings(settings: String)

    private external fun nativeSetScreenRate(hz: Int)

    private external fun nativeSetSensors(
        accelerometer: Boolean,
        gyroscope: Boolean,
        magnetometer: Boolean,
        deviceMotion: Boolean,
        magneticAttitude: Boolean,
    )

    private external fun nativeAccelerometer(
        x: Double,
        y: Double,
        z: Double,
        timestamp: Double,
    )

    private external fun nativeGyroscope(
        x: Double,
        y: Double,
        z: Double,
        timestamp: Double,
    )

    private external fun nativeMagnetometer(
        x: Double,
        y: Double,
        z: Double,
        accuracy: Int,
        timestamp: Double,
    )

    private external fun nativeAttitude(
        x: Double,
        y: Double,
        z: Double,
        w: Double,
        magnetic: Boolean,
        timestamp: Double,
    )

    private external fun nativePicturesUp(
        viewId: Long,
        number: Long,
    )

    private external fun nativeLiveFrame(
        scene: Long,
        time: Long,
        into: java.nio.ByteBuffer,
    ): Int

    private external fun nativeLiveRelease(scene: Long)

    private external fun nativeAnimationLead(nanos: Long)

    private external fun nativeResume(
        surface: android.view.Surface,
        width: Int,
        height: Int,
    )

    private external fun nativeRebindActivity(picturesViewId: Long)

    private external fun nativeConfiguration(
        dark: Boolean,
        contentSizeCategory: Int,
        rightToLeft: Boolean,
        languages: String,
        localeId: String,
        notify: Boolean,
    )
}
