// The full-screen Android screen that runs an iPhone game, in its own process.
// Used by IphoneGames.kt (it starts the screen); its native methods are called from the Rust iPhone layer (ios/src/android.rs).
// Uses IosPicturesView.kt, IosSensors.kt, IosControllers.kt, IosVibration.kt, KeyboardInput.kt, IphoneScreen.kt, GameSettings.kt and Plist.kt.
// Main parts: lifecycle (create, pause, resume), the game surface, touches, controllers, video, sound interruptions, and the native calls.

package dev.braxten.gamebridge

import android.app.Activity
import android.app.AlertDialog
import android.content.pm.ActivityInfo
import android.graphics.Color
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Environment
import android.os.Looper
import android.os.MessageQueue
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.Gravity
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.VideoView
import java.io.File

/**
 * Runs an iPhone game full screen (an unpacked .app folder; 64-bit, or 32-bit on the translator).
 *
 * It is started with the folder in the "app" extra; the game's own writable files go to this
 * app's files/ios/<folder name>. It runs in its own process, so a game that stops can't take
 * Game Bridge down with it.
 */
class IosGameActivity :
    Activity(),
    SurfaceHolder.Callback {
    companion object {
        /** The game running in this process (one per process), or null. */
        private var startedApp: String? = null

        /** The player left and the game let go of its window; it waits for a new one. */
        private var away = false

        /** Game screens open in this process (a new one may open as an old one closes). */
        private var screens = 0
        private var visibleScreen: IosGameActivity? = null

        /** The game was told a call interrupted its sound and not yet that it ended (kept with
         * the game, not the screen: a new screen squares it with the phone's mode on resume). */
        private var callInterrupted = false
    }

    private val started get() = startedApp != null
    private lateinit var root: FrameLayout

    /** The game's video on screen (over the game, black around it), or null. */
    private var video: FrameLayout? = null
    private var videoPlayer: VideoView? = null

    /** The game's number for the video on screen (0: none). */
    private var videoToken = 0L

    /** The game asked to hold the video (it is paused until the game resumes it). */
    private var videoHeld = false

    /** Where the video was when the player left (ms), or -1. */
    private var videoLeftAt = -1

    /** The game's UIKit pictures, drawn over the game and its video. */
    private lateinit var pictures: IosPicturesView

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
    private var switching = false
    private val checkMemory =
        object : Runnable {
            override fun run() {
                if (visibleScreen !== this@IosGameActivity) return
                val info = android.app.ActivityManager.MemoryInfo()
                getSystemService(android.app.ActivityManager::class.java)?.getMemoryInfo(info)
                if (info.lowMemory) warnMemory()
                mainHandler.postDelayed(this, 30_000)
            }
        }

    /** True once the crash-report pipe has fired so closing after a crash never triggers auto-offline. */
    private var crashed = false

    /** The pipe the "game stopped" byte comes down, kept so it stays open. */
    private var stopPipe: ParcelFileDescriptor? = null
    private lateinit var screenRules: IphoneScreen.Rules

    override fun onCreate(savedInstanceState: Bundle?) {
        screens++
        super.onCreate(savedInstanceState)
        if (switchingGames(intent)) return
        val info =
            appFolder(
                intent,
            )?.let { runCatching { Plist.read(File(it, "Info.plist")) as? Map<*, *> }.getOrNull() }
        @Suppress("UNCHECKED_CAST")
        screenRules = IphoneScreen.rules(info as? Map<String, Any?> ?: emptyMap())
        requestedOrientation =
            when (screenRules.request) {
                IphoneScreen.Request.FIXED_PORTRAIT -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                IphoneScreen.Request.FIXED_PORTRAIT_UPSIDE_DOWN -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT
                IphoneScreen.Request.SENSOR_PORTRAIT -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
                IphoneScreen.Request.FIXED_LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
                IphoneScreen.Request.FIXED_REVERSE_LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
                IphoneScreen.Request.SENSOR_LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            }
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val view = SurfaceView(this)
        view.holder.addCallback(this)
        root = FrameLayout(this)
        root.addView(view)
        pictures =
            IosPicturesView(this).apply {
                onUp = { nativePicturesUp(it) }
                liveFrame = { scene, time, into -> nativeLiveFrame(scene, time, into) }
                liveRelease = { nativeLiveRelease(it) }
                animationLead = { nativeAnimationLead(it) }
            }
        root.addView(pictures)
        keyboard = KeyboardInput(this) { if (started) nativeType(it) }
        root.addView(keyboard, FrameLayout.LayoutParams(1, 1))
        keyboard.follow(root) { top -> if (started) nativeKeyboardTop(top, root.width, root.height) }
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
        useTopRefreshRate()
        window.insetsController?.let {
            it.hide(WindowInsets.Type.systemBars())
            it.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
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
        switchingGames(intent)
    }

    /** The game's folder; a shortcut made before the game moved into the Game Bridge folder still has the old one. */
    private fun appFolder(intent: android.content.Intent) =
        intent.getStringExtra("app")?.let { Games.current(this, File(it)).path }

    /** Another game asked for while one runs here: start this process over for it. */
    private fun switchingGames(intent: android.content.Intent): Boolean {
        val app = appFolder(intent) ?: return false
        if (startedApp == null || startedApp == app) return false
        if (!switching) {
            switching = true
            nativePrepareShutdown()
            endWhenSettled(SystemClock.elapsedRealtime() + 10_000) {
                startActivity(intent)
                android.os.Process.killProcess(android.os.Process.myPid())
            }
        }
        return true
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
            syncSensors()
            return
        }
        if (!screenRules.surfaceReady(width, height)) return
        val app =
            appFolder(intent) ?: run {
                finish()
                return
            }
        val home = File(filesDir, "ios/" + File(app).nameWithoutExtension).path
        val name = gameName(File(app))
        // Where a report goes when the game stops by mistake, readable without root.
        val reports =
            File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Game Bridge/logs")
        System.loadLibrary(Games.iphoneEngine(File(app)))
        nativeSetReport(name, reports.path)
        // The settings on in its card's Settings… (saved, so they hold after a restart).
        nativeSetSettings(GameSettings.env(filesDir, gameId(File(app))))
        nativeSetScreenRate(Math.round(topRefreshRate()))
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
        if (!nativeStart(holder.surface, app, home, width, height, visibleScreen === this && hasWindowFocus())) {
            // The next game may need the other engine, and must not find anything of this one.
            finishAndRemoveTask()
            android.os.Process.killProcess(android.os.Process.myPid())
            return
        }
        startedApp = app
        if (visibleScreen !== this) nativeLifecycle(false, false)
        syncSensors()
        watchForStop(name)
    }

    /** The screen's fastest mode at its current resolution. */
    private fun topMode(): android.view.Display.Mode? {
        val display = display ?: return null
        val now = display.mode
        return display.supportedModes
            .filter { it.physicalWidth == now.physicalWidth && it.physicalHeight == now.physicalHeight }
            .maxByOrNull { it.refreshRate }
    }

    private fun topRefreshRate(): Float = topMode()?.refreshRate ?: 60f

    /**
     * Asks for the screen's fastest mode while a game plays: frame rates are
     * unlocked, so the display link runs at that rate (ios/src/fw/runloop.rs)
     * and Unreal Engine 3 games get it as their frame limit (fw/paths.rs).
     */
    private fun useTopRefreshRate() {
        val mode = topMode() ?: return
        window.attributes = window.attributes.apply { preferredDisplayModeId = mode.modeId }
    }

    private fun info(folder: File) = runCatching { Plist.read(File(folder, "Info.plist")) as? Map<*, *> }.getOrNull()

    /** The game's CFBundleIdentifier, else its folder's name (as its card's). */
    private fun gameId(folder: File): String =
        (info(folder)?.get("CFBundleIdentifier") as? String)?.takeIf { it.isNotBlank() } ?: folder.name

    /** The name the user gave the game, else the one in its Info.plist, else its folder's. */
    private fun gameName(folder: File): String {
        val info = info(folder)

        fun text(key: String) = (info?.get(key) as? String)?.takeIf { it.isNotBlank() }
        return IphoneGames.customName(this, gameId(folder))
            ?: text("CFBundleDisplayName") ?: text("CFBundleName") ?: folder.nameWithoutExtension
    }

    /**
     * When the game stops by mistake, the iPhone layer saves a report and
     * sends a byte down a pipe; this shows a message over the game, and the
     * process ends when the player closes it.
     */
    private fun watchForStop(name: String) {
        val fd = nativeNoticeFd()
        if (fd < 0) return
        val pipe = ParcelFileDescriptor.adoptFd(fd).also { stopPipe = it }
        Looper.getMainLooper().queue.addOnFileDescriptorEventListener(
            pipe.fileDescriptor,
            MessageQueue.OnFileDescriptorEventListener.EVENT_INPUT,
        ) { descriptor, _ ->
            // 1: the report was saved, 2: it couldn't be.
            crashed = true
            val saved = runCatching { java.io.FileInputStream(descriptor).read() }.getOrDefault(-1) == 1
            closeVideo()
            AlertDialog
                .Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle("$name stopped")
                .setMessage(
                    "Something went wrong in the game. Your progress up to its last save is kept." +
                        if (saved) " A report was saved in Download/Game Bridge/logs." else "",
                ).setCancelable(false)
                .setPositiveButton("OK") { _, _ ->
                    finishAndRemoveTask()
                    android.os.Process.killProcess(android.os.Process.myPid())
                }.show()
            0
        }
    }

    /** Swiping the game away gives it a chance to finish saving before the process exits. */
    override fun onDestroy() {
        screens--
        sensors?.stop()
        if (screens > 0) controllers?.stop() else controllers?.close()
        if (::vibration.isInitialized) vibration.close()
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
            nativeSettled() -> finish()
            SystemClock.elapsedRealtime() < deadline -> mainHandler.postDelayed({ endWhenSettled(deadline, finish) }, 250)
            else -> {
                // A hung game still owns its save callback. Let Android manage the process.
                switching = false
            }
        }
    }

    private fun finishGameProcess() {
        if (!OfflineIosHttp.hasActiveRequests()) {
            startedApp?.let { folder ->
                val homeFolder = File(filesDir, "ios/" + File(folder).nameWithoutExtension)
                OfflineBridge.tryAutoSwitchLocalVault(File(homeFolder, "gamebridge-offline"))
            }
        }
        android.os.Process.killProcess(android.os.Process.myPid())
    }

    override fun onStart() {
        super.onStart()
        visibleScreen = this
        sendLifecycle()
        if (Build.VERSION.SDK_INT >= 34) mainHandler.postDelayed(checkMemory, 30_000)
    }

    override fun onStop() {
        mainHandler.removeCallbacks(confirmFocus)
        mainHandler.removeCallbacks(checkMemory)
        if (visibleScreen === this) {
            visibleScreen = null
            if (started && !switching && !crashed) nativeLifecycle(false, false)
        }
        super.onStop()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        // Recheck after queued window events so a brief focus flicker stays invisible to the game.
        mainHandler.removeCallbacks(confirmFocus)
        mainHandler.post(confirmFocus)
    }

    private fun sendLifecycle() {
        if (started && visibleScreen === this && !switching && !crashed) nativeLifecycle(true, hasWindowFocus())
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= android.content.ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW &&
            level < android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN
        ) {
            warnMemory()
        }
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onLowMemory() {
        super.onLowMemory()
        warnMemory()
    }

    private fun warnMemory() {
        if (started && visibleScreen === this && !crashed && !switching) nativeMemoryWarning()
    }

    // Android's video player lets go of its video while the app is away and,
    // back again, loads it paused at the start; so its place is kept here,
    // and it goes on from there unless the game is holding it.
    override fun onPause() {
        resumed = false
        syncSensors()
        super.onPause()
        videoPlayer?.let { videoLeftAt = it.currentPosition }
        stopWatchingCalls()
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        syncSensors()
        watchCalls()
        val player = videoPlayer ?: return
        if (videoLeftAt > 0) player.seekTo(videoLeftAt)
        videoLeftAt = -1
        if (!videoHeld) player.start()
    }

    // A phone call (ringing, or in a call or voice chat) interrupts the game's
    // sound as it does on an iPhone: the game hears the interruption begin
    // and, once the call is over, end with "may resume". Watched only while
    // the game is on screen (leaving the game is not an interruption on iOS);
    // a call that ended while away is told on return.
    private val modeListener = AudioManager.OnModeChangedListener { mode -> callModeChanged(mode) }

    private fun watchCalls() {
        val audio = getSystemService(AudioManager::class.java) ?: return
        audio.addOnModeChangedListener(mainExecutor, modeListener)
        callModeChanged(audio.mode)
    }

    private fun stopWatchingCalls() {
        getSystemService(AudioManager::class.java)?.removeOnModeChangedListener(modeListener)
    }

    private fun callModeChanged(mode: Int) {
        if (!started) return
        val inCall =
            mode == AudioManager.MODE_RINGTONE || mode == AudioManager.MODE_IN_CALL ||
                mode == AudioManager.MODE_IN_COMMUNICATION || mode == AudioManager.MODE_CALL_SCREENING
        if (inCall == callInterrupted) return
        callInterrupted = inCall
        nativeAudioInterruption(inCall, !inCall)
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
            ) = nativeControllerJoined(device.id, device.name, device.vendorId, device.productId, vibrates)

            override fun left(device: Int) = nativeControllerLeft(device)

            override fun moved(
                device: Int,
                axes: FloatArray,
                buttons: Int,
            ) = nativeControllerMoved(device, axes, buttons)
        }

    // Before anything on screen sees them, so a controller never moves Android's own focus or goes back.
    override fun dispatchKeyEvent(event: KeyEvent): Boolean =
        (started && controllers?.key(event) == true) || super.dispatchKeyEvent(event)

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean =
        (started && controllers?.motion(event) == true) || super.dispatchGenericMotionEvent(event)

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        // Android needs the drawing surface back even if the game is still visible.
        if (started && !away) {
            away = true
            syncSensors()
            nativePause()
        }
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (!started) return true
        val phase =
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> 0
                MotionEvent.ACTION_MOVE -> 1
                MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> 3
                else -> 4
            }
        if (phase == 1) {
            for (i in 0 until event.pointerCount) {
                nativeTouch(event.getPointerId(i), 1, event.getX(i), event.getY(i))
            }
        } else if (phase == 4) {
            for (i in 0 until event.pointerCount) {
                nativeTouch(event.getPointerId(i), 4, event.getX(i), event.getY(i))
            }
        } else {
            val i = event.actionIndex
            nativeTouch(event.getPointerId(i), phase, event.getX(i), event.getY(i))
        }
        return true
    }

    /** Called by the game (any thread): show a video file over the game. */
    @Suppress("unused")
    fun playVideo(
        path: String,
        token: Long,
    ) {
        runOnUiThread {
            closeVideo()
            // Touches pass through to onTouchEvent, so the game can skip it.
            val frame = FrameLayout(this)
            frame.setBackgroundColor(Color.BLACK)
            val player = VideoView(this)
            player.setZOrderMediaOverlay(true)
            val ended = {
                if (videoToken == token) closeVideo()
                nativeVideoEnded(token)
            }
            player.setOnCompletionListener { ended() }
            player.setOnErrorListener { _, _, _ ->
                ended()
                true
            }
            frame.addView(
                player,
                FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.MATCH_PARENT,
                    FrameLayout.LayoutParams.MATCH_PARENT,
                    Gravity.CENTER,
                ),
            )
            root.addView(frame)
            // The game's pictures in front of its video stay in front.
            pictures.bringToFront()
            video = frame
            videoPlayer = player
            videoToken = token
            player.setVideoPath(path)
            player.start()
        }
    }

    /** Called by the game (any thread): the UIKit pictures to draw (IosPicturesView.show). */
    @Suppress("unused")
    fun showPictures(
        list: String,
        number: Long,
    ) {
        val sent = System.nanoTime()
        runOnUiThread { pictures.show(list, number, sent) }
    }

    /** Called by the game (any thread): it started (true) or stopped (false) editing text. */
    @Suppress("unused")
    fun showKeyboard(up: Boolean) {
        runOnUiThread { keyboard.show(up) }
    }

    /** Called by the game (any thread): what a device does from now on (IosVibration.feel). */
    @Suppress("unused")
    fun feel(
        device: Int,
        tap: Float,
        tapSharpness: Float,
        buzz: Float,
        milliseconds: Int,
    ) = vibration.feel(device, tap, tapSharpness, buzz, milliseconds)

    /** Called by the game (any thread): hold the video where it is. */
    @Suppress("unused")
    fun pauseVideo(token: Long) {
        runOnUiThread {
            if (videoToken == token) {
                videoHeld = true
                videoPlayer?.pause()
            }
        }
    }

    /** Called by the game (any thread): go on from where it was held. */
    @Suppress("unused")
    fun resumeVideo(token: Long) {
        runOnUiThread {
            if (videoToken == token) {
                videoHeld = false
                videoPlayer?.start()
            }
        }
    }

    /** Called by the game (any thread): take the video off the screen. */
    @Suppress("unused")
    fun stopVideo(token: Long) {
        runOnUiThread { if (videoToken == token) closeVideo() }
    }

    private fun closeVideo() {
        videoPlayer?.stopPlayback()
        video?.let { root.removeView(it) }
        video = null
        videoPlayer = null
        videoToken = 0
        videoHeld = false
        videoLeftAt = -1
    }

    /** Called by the iOS offline layer only in Record mode to fetch a live HTTP/HTTPS request. */
    @Suppress("unused")
    fun performLiveHttp(
        method: String,
        urlString: String,
        headerLines: String,
        body: ByteArray?,
    ): ByteArray? = OfflineIosHttp.perform(method, urlString, headerLines, body)

    private external fun nativeVideoEnded(token: Long)

    private external fun nativeSettled(): Boolean

    private external fun nativeLifecycle(
        visible: Boolean,
        focused: Boolean,
    )

    private external fun nativePrepareShutdown()

    private external fun nativeMemoryWarning()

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
    ): Boolean

    private external fun nativeTouch(
        finger: Int,
        phase: Int,
        x: Float,
        y: Float,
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

    private external fun nativeKeyboardTop(
        top: Int,
        width: Int,
        height: Int,
    )

    private external fun nativeResize(
        width: Int,
        height: Int,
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

    private external fun nativePicturesUp(number: Long)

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
}
