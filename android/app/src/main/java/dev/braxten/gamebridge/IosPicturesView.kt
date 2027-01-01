// The view that draws an iPhone game's UIKit pictures over its OpenGL picture.
// Used by IosGameActivity.kt (it puts the view on the game screen). Uses IosPictureList.kt for the list,
// IosPictureDrawing.kt for the moving and turning pictures, ApplePng.kt for pictures, and ContentMode.kt.
// Main parts: Picture, Transition, Cut and Frame (what to draw), show (takes a new list), onDraw, and live scenes.

package dev.braxten.gamebridge

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.BlendMode
import android.graphics.Camera
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.RenderNode
import android.graphics.Shader
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.PI
import kotlin.math.hypot
import kotlin.math.sin

/**
 * The iPhone game's UIKit pictures (start buttons, splash pictures) drawn over its OpenGL picture.
 *
 * They are placed (moved, turned, scaled) as the game placed them, in screen points, in the same
 * letterboxed area the game draws in. The iPhone layer sends the list when it changes
 * (ios/src/fw/pictures.rs, read by IosPictureList). It takes no touches: they go to the game.
 * Its children are the game's web pages and its camera's live picture (IosPhoneViews), drawn among the pictures.
 *
 * While views move, a list holds their coming frames too: each screen refresh draws the frame for
 * its moment, as Core Animation's render server does, so moving pictures keep the screen's rate
 * even while the game thread is busy.
 *
 * A layer running a CATransition comes with its old and new pictures, and each refresh draws the
 * transition at its moment (dissolve, slides, flips, page curls). New picture files are decoded
 * on a thread of their own; the last list stays on screen until they are ready.
 */
class IosPicturesView(
    context: Context,
) : ViewGroup(context) {
    internal sealed interface Item

    internal class Picture(
        /** The list line's numbers (see `picture`). */
        val numbers: FloatArray,
        val area: RectF,
        val alpha: Float,
        val mode: Int,
        val width: Float,
        val height: Float,
        /** The screen area (points) it may draw in: its clipping views' bounds. */
        val clip: RectF,
        val path: String,
    ) : Item {
        /**
         * Sets `matrix` to the view's own points to screen points.
         *
         * The numbers are a, b, c, d, tx, ty as Apple writes them (x' = a x + c y + tx,
         * y' = b x + d y + ty); with perspective (a layer turned in 3D) both are divided by
         * p0 x + p1 y + w.
         *
         * Its Matrix is set when drawn and its Path made then, not when the list is read: a list
         * holds a picture for each of its coming frames, and making a native Matrix (and Path) for
         * each was much of a list's reading time on the phone.
         */
        fun place(
            matrix: Matrix,
            values: FloatArray,
        ) {
            val hasPerspective = numbers.size == 19 || numbers.size == 25
            val perspective = if (hasPerspective) numbers.size - 3 else -1
            values[0] = numbers[0]
            values[1] = numbers[2]
            values[2] = numbers[4]
            values[3] = numbers[1]
            values[4] = numbers[3]
            values[5] = numbers[5]
            values[6] = if (perspective < 0) 0f else numbers[perspective]
            values[7] = if (perspective < 0) 0f else numbers[perspective + 1]
            values[8] = if (perspective < 0) 1f else numbers[perspective + 2]
            matrix.setValues(values)
        }

        /** A rounded rectangle (points) it is also cut to: a layer's round corners (masksToBounds). */
        val corner: Path? by lazy(LazyThreadSafetyMode.NONE) {
            if (numbers.size >= 22) {
                Path().apply {
                    addRoundRect(
                        RectF(numbers[16], numbers[17], numbers[16] + numbers[18], numbers[17] + numbers[19]),
                        numbers[20],
                        numbers[21],
                        Path.Direction.CW,
                    )
                }
            } else {
                null
            }
        }
    }

    /** A layer's CATransition: what it showed before and what it shows now. */
    internal class Transition(
        val look: IosPictureList.Transition,
        val old: List<Item>,
        val new: List<Item>,
    ) : Item {
        /** The layer's own points to screen points. */
        val place =
            Matrix().apply {
                val place = look.place
                setValues(floatArrayOf(place[0], place[2], place[4], place[1], place[3], place[5], 0f, 0f, 1f))
            }
    }

    /** Pictures cut to a turned layer's bounds: its four corners on screen (points). */
    internal class Cut(
        corners: FloatArray,
        val items: List<Item>,
    ) : Item {
        val shape =
            Path().apply {
                moveTo(corners[0], corners[1])
                for (i in 2 until corners.size step 2) lineTo(corners[i], corners[i + 1])
                close()
            }
    }

    /** A frame's pictures and how much of the OpenGL picture shows with them; `card`: the seam
     * gauge's box (IosPictureList.Frame), logged as the frame is drawn. */
    internal class Frame(
        val time: Long,
        val items: List<Item>,
        val gl: Float,
        val card: FloatArray? = null,
    )

    /** The game's web pages, whose viewers are this view's children (drawn at their places in the list). */
    internal var pages: IosWebPages? = null

    /** The camera a game uses, whose live picture is a child too. */
    internal var phoneCamera: IosCamera? = null

    init {
        setWillNotDraw(false)
    }

    /** Each viewer is laid out where it is drawn (IosWebPages.place), and none is drawn but there. */
    override fun onLayout(
        changed: Boolean,
        left: Int,
        top: Int,
        right: Int,
        bottom: Int,
    ) = Unit

    override fun dispatchDraw(canvas: Canvas) = Unit

    /** Touches go to the game, which hands a page its own. */
    override fun dispatchTouchEvent(event: MotionEvent) = false

    override fun onDescendantInvalidated(
        child: View,
        target: View,
    ) {
        super.onDescendantInvalidated(child, target)
        invalidate()
    }

    /** Draws a web page's viewer, here and now. */
    internal fun drawViewer(
        canvas: Canvas,
        viewer: View,
    ) {
        drawChild(canvas, viewer, drawingTime)
    }

    internal var screenWidth = 0f
    internal var screenHeight = 0f
    internal var frames = emptyList<Frame>()

    /** Decoded pictures by file, least recently used first; null when a file can't be read here. */
    internal val bitmaps = LinkedHashMap<String, Bitmap?>(64, 0.75f, true)
    internal val paint = Paint(Paint.FILTER_BITMAP_FLAG)

    /** Set to each picture's place as it is drawn (UI thread; the canvas copies it). */
    internal val placing = Matrix()
    internal val placingValues = FloatArray(9)
    internal val decoder = Executors.newSingleThreadExecutor { Thread(it, "ios-pictures") }

    /** Where a list's new pictures are decoded side by side (a new card's face and its parts
     * took ~30 ms one after another, holding the list and the ones behind it). */
    internal val decoders = Executors.newFixedThreadPool(3) { Thread(it, "ios-picture-decode") }

    /** Unique identifier for this view instance so list acknowledgements stay tied to the view. */
    val viewId: Long = nextViewId.incrementAndGet()

    /** True once this view detached from its window so stale callbacks never acknowledge lists. */
    private var detached = false

    /** The newest list's number, and the number of the list shown. */
    internal var newest = 0L
    internal var shown = 0L

    /** The iPhone layer's numbers of the lists not yet up, by their number here. */
    internal val ids = HashMap<Long, Long>()

    /** The iPhone layer's number of the newest list up, until a drawn frame says so. */
    internal var up: Long? = null

    /** While a transition runs, how much of the OpenGL picture showed when it began (the rest is
     * covered black), and when and how long it runs; each frame says how much shows with it. */
    internal var glFrom = 1f
    internal var glStart = 0L
    internal var glNanos = 0L
    internal val cover = Paint().apply { color = android.graphics.Color.BLACK }
    internal val camera = Camera()

    /** The layer of whole pixels the game's screen is drawn on (see onDraw). */
    internal val screen = RenderNode("iPhone screen")

    /** Told (on the UI thread) this view's id and the number of each list it puts up, or of one it
     * can't read: the game shows a new OpenGL view's frames from then, under the list that put it up. */
    var onUp: (Long, Long) -> Unit = { _, _ -> }

    /** Writes live scene `scene`'s frame at `time` into the buffer (the game's nativeLiveFrame):
     * its length, -1 when it can't, -2 when the buffer is too small. */
    var liveFrame: (scene: Long, time: Long, into: java.nio.ByteBuffer) -> Int = { _, _, _ -> -1 }

    /** Tells the game a live scene is let go (the game's nativeLiveRelease). */
    var liveRelease: (scene: Long) -> Unit = {}

    /** Tells the game how far ahead of its drawing a frame shows (the game's nativeAnimationLead). */
    var animationLead: (nanos: Long) -> Unit = {}

    /** The presentation leads measured (`PresentLead`), told to the game when they change. */
    internal val presentLead = PresentLead { animationLead(it) }

    /** The live scenes shown or on their way: let go only when neither (UI thread). */
    internal val scenes = LiveScenes { liveRelease(it) }
    internal val main = android.os.Handler(android.os.Looper.getMainLooper())

    /** The live scene of the list up (IOS_PHONE_ANIM=1) and its files; null: the list's own frames. */
    internal var liveScene: Long? = null
    internal var liveFiles = emptyList<String>()
    internal var liveBytes = java.nio.ByteBuffer.allocateDirect(1 shl 16)

    /** Live frames' times to work out and read (nanoseconds), logged now and then while measuring. */
    internal val liveNanos = ArrayList<Long>()

    /** The list up draws each frame for when it will show (its "clock present" line). */
    internal var presentClock = false

    /** The coming frame's vsync time and when the display will show it (Choreographer's frame data). */
    internal var vsyncFrame = 0L
    internal var vsyncShows = 0L
    internal var vsyncAsked = false

    /** A list read, with its frames' pictures placed and the files it shows. */
    internal class Read(
        val list: IosPictureList,
        val frames: List<Frame>,
        val paths: Set<String>,
    )

    /** List `id` from the iPhone layer (on the UI thread). It is read on the decoder's thread (a
     * long list took a few screen refreshes to read, holding up the frames drawn meanwhile); the
     * lists still go up in order, as that thread takes them one at a time. */
    fun show(
        list: String,
        id: Long,
        sent: Long = System.nanoTime(),
    ) {
        // Its scene is held from now until the list is up or dropped (after `close`, let go at once).
        val scene = IosPictureList.liveScene(list)
        scenes.read(scene)
        // After the view left its window the decoder is shut down; lists still on their way are dropped.
        if (detached || decoder.isShutdown) {
            scenes.dropped(scene)
            return
        }
        val number = ++newest
        ids[number] = id
        val times = Times(sent, System.nanoTime())
        if (measuring) timing[number] = times
        decoder.execute {
            times.parseStart = System.nanoTime()
            val parsed = IosPictureList.parse(list)
            val read =
                parsed?.let { picked ->
                    Read(
                        picked,
                        picked.frames.map { frame ->
                            Frame(
                                frame.time,
                                items(frame.lines.iterator(), top = true),
                                frame.glShown ?: picked.glShown,
                                frame.card,
                            )
                        },
                        picked.paths(),
                    )
                }
            times.parsed = System.nanoTime()
            // (The main thread's own queue: a view's post waits for it to be attached again.)
            main.post { up(number, id, read, scene) }
        }
    }

    /** When a list was sent, reached the UI thread, began and ended being read, had its new
     * pictures decoded (how many), went up, was drawn: logged when it took long, to measure. */
    internal class Times(
        val sent: Long,
        val ui: Long,
    ) {
        var parseStart = 0L
        var parsed = 0L
        var decoded = 0L
        var pictures = 0
        var used = 0L
        var drawn = 0L
    }

    internal val timing = java.util.concurrent.ConcurrentHashMap<Long, Times>()

    /** The game's test switch IOS_DRAW_LOG=1 (setprop debug.gamebridge.ios.env) also turns on
     * these timings and the "ran out" lines (logcat GameBridge). */
    internal val measuring: Boolean by lazy {
        runCatching {
            Class
                .forName(
                    "android.os.SystemProperties",
                ).getMethod("get", String::class.java)
                .invoke(null, "debug.gamebridge.ios.env") as String
        }.getOrNull()?.split(';')?.any { it.trim() == "IOS_DRAW_LOG=1" } == true
    }

    /** The number here of the list `up` stands for. */
    internal var drawing = 0L

    /** The iPhone layer's number of the list being drawn (the seam gauge's log). */
    internal var drawingId = 0L

    internal fun logTimes(number: Long) {
        val entry = timing.remove(number) ?: return
        timing.keys.removeAll { it < number }
        val now = System.nanoTime()

        fun ms(
            from: Long,
            to: Long,
        ) = if (from == 0L || to == 0L) -1.0 else (to - from) / 1e6
        if (now - entry.sent > 20_000_000L) {
            android.util.Log.i(
                "GameBridge",
                "pictures: list $number up %.1f ms after sent: to UI %.1f, queued %.1f, read %.1f, %d new pictures %.1f, to use %.1f, to draw %.1f, to commit %.1f"
                    .format(
                        (now - entry.sent) / 1e6,
                        ms(entry.sent, entry.ui),
                        ms(entry.ui, entry.parseStart),
                        ms(entry.parseStart, entry.parsed),
                        entry.pictures,
                        if (entry.pictures >
                            0
                        ) {
                            ms(entry.parsed, entry.decoded)
                        } else {
                            0.0
                        },
                        ms(
                            if (entry.decoded !=
                                0L
                            ) {
                                entry.decoded
                            } else {
                                entry.parsed
                            },
                            entry.used,
                        ),
                        ms(entry.used, entry.drawn),
                        ms(entry.drawn, now),
                    ),
            )
        }
    }

    /** List `number` read (on the UI thread): up now, or once its new picture files are decoded. */
    internal fun up(
        number: Long,
        id: Long,
        read: Read?,
        scene: Long?,
    ) {
        if (detached) {
            scenes.dropped(scene)
            ids.remove(number)
            return
        }
        if (read == null) {
            scenes.dropped(scene)
            ids.remove(number)
            onUp(viewId, id)
            return
        }
        val missing = read.paths.filter { it !in bitmaps }
        if (missing.isEmpty() || decoder.isShutdown) {
            use(number, read)
            return
        }
        timing[number]?.pictures = missing.size
        decoder.execute {
            val decoded =
                if (missing.size == 1) {
                    mapOf(missing[0] to decode(missing[0]))
                } else {
                    missing.map { path -> decoders.submit<Bitmap?> { decode(path) } }.let { jobs ->
                        missing
                            .zip(jobs) { path, job ->
                                path to
                                    job.get()
                            }.toMap()
                    }
                }
            timing[number]?.decoded = System.nanoTime()
            main.post {
                bitmaps.putAll(decoded)
                // A newer list may have gone up meanwhile: only its pictures are kept.
                use(number, read)
            }
        }
    }

    internal fun decode(path: String): Bitmap? =
        runCatching {
            // Most of a game's PNGs are Apple's crushed kind, which Android can't read as they are.
            val bytes = ApplePng.readable(File(path))
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.also { it.prepareToDraw() }
        }.getOrNull()

    internal fun use(
        number: Long,
        read: Read,
    ) {
        val list = read.list
        val id = ids.remove(number)
        if (detached || number <= shown) {
            scenes.dropped(list.live)
            return
        }
        shown = number
        timing[number]?.used = System.nanoTime()
        drawing = number
        // Older lists still decoding won't go up; the newest up says for them.
        ids.keys.removeAll { it < number }
        // A transition that began since: the GL picture's cover goes with it from what showed
        // (worked out from the frames shown until now, before they are replaced).
        val now = System.nanoTime()
        list.transitions().maxByOrNull { it.start }?.let { transition ->
            if (transition.start != glStart) {
                glFrom = glAt(now)
                glStart = if (transition.start in 1..now) transition.start else now
                glNanos = transition.millis * 1_000_000L
            }
        }
        screenWidth = list.screenWidth
        screenHeight = list.screenHeight
        // Moving pictures whose coming frames ran out before this list came stood still meanwhile
        // (a card held edge-on between the two halves of its turn): logged, to measure.
        if (measuring && frames.size > 1) {
            val ranOut = (now + refreshNanos() - frames.last().time) / 1e6
            if (ranOut > 0 &&
                ranOut < 500
            ) {
                android.util.Log.i(
                    "GameBridge",
                    "pictures: coming frames ran out %.1f ms before list $number".format(ranOut),
                )
            }
        }
        frames = read.frames
        liveScene = list.live
        scenes.up(list.live)
        liveFiles = list.files
        presentClock = list.presentClock
        drawingId = id ?: 0L
        // The seam gauge: when this list went, was read, had its pictures decoded and went up.
        if (measuring && frames.any { it.card != null }) {
            timing[number]?.let { entry ->
                android.util.Log.i(
                    "GameBridge",
                    "pictures: seam list $drawingId sent ${entry.sent} ui ${entry.ui} read ${entry.parsed} " +
                        "decoded ${entry.decoded} pictures ${entry.pictures} used ${entry.used}",
                )
            }
        }
        trim(read.paths)
        invalidate()
        // Said once the frame drawing it is handed on to the screen (onDraw), not before:
        // the game's next OpenGL frame would else reach the screen a refresh ahead of it.
        id?.let { up = it }
    }

    /** The items up to a transition's "to" or "end" (or the list's end; at the `top`, one is skipped). */
    internal fun items(
        lines: Iterator<IosPictureList.Line>,
        top: Boolean = false,
    ): List<Item> {
        val out = ArrayList<Item>()
        while (lines.hasNext()) {
            val line = lines.next()
            when (line.mark) {
                null -> {
                    out.add(picture(line))
                }

                "transition" -> {
                    val old = items(lines)
                    val new = items(lines)
                    out.add(Transition(line.transition!!, old, new))
                }

                "cut" -> {
                    out.add(Cut(line.numbers, items(lines)))
                }

                else -> {
                    if (!top) return out
                }
            }
        }
        return out
    }

    /** How much of the OpenGL picture shows at `time`: the frame's own amount (a GL view fading
     * frame by frame), reached from `glFrom` over a transition's time while one runs. */
    internal fun glAt(time: Long): Float {
        val target = if (frames.isEmpty()) 1f else frameAt(time).gl
        val fraction = if (glNanos > 0) ((time - glStart).toFloat() / glNanos).coerceIn(0f, 1f) else 1f
        return glFrom + (target - glFrom) * fraction
    }

    internal fun frameAt(time: Long): Frame = frames.lastOrNull { it.time <= time } ?: frames.first()

    internal fun picture(line: IosPictureList.Line): Picture {
        val numbers = line.numbers
        val clip = RectF(numbers[12], numbers[13], numbers[12] + numbers[14], numbers[13] + numbers[15])
        return Picture(
            numbers,
            RectF(0f, 0f, numbers[6], numbers[7]),
            numbers[8],
            numbers[9].toInt(),
            numbers[10],
            numbers[11],
            clip,
            line.path,
        )
    }

    /** Lets go of the least recently used pictures not in use beyond KEPT_BYTES. */
    internal fun trim(inUse: Set<String>) {
        var bytes = bitmaps.values.sumOf { it?.allocationByteCount?.toLong() ?: 0L }
        val iterator = bitmaps.entries.iterator()
        while (bytes > KEPT_BYTES && iterator.hasNext()) {
            val (path, bitmap) = iterator.next()
            if (path in inUse) continue
            bytes -= bitmap?.allocationByteCount?.toLong() ?: 0L
            iterator.remove()
        }
    }

    /** Whether a transition in `items` still runs at `time`. */
    internal fun running(
        items: List<Item>,
        time: Long,
    ): Boolean =
        items.any {
            (it is Transition && (!it.look.doneAt(time) || running(it.new, time))) ||
                (it is Cut && running(it.items, time))
        }

    override fun onDraw(canvas: Canvas) {
        up?.let { id ->
            up = null
            val number = drawing
            timing[number]?.drawn = System.nanoTime()
            viewTreeObserver.registerFrameCommitCallback {
                if (detached) return@registerFrameCommitCallback
                logTimes(number)
                onUp(viewId, id)
            }
        }
        if (frames.isEmpty() || screenWidth <= 0f || screenHeight <= 0f) return
        // The frame for when this one reaches the screen: about a refresh from now, or (the "clock
        // present" lists) when the display will show it, as Choreographer says for this vsync.
        val now = System.nanoTime()
        if (presentClock) askVsync()
        val time =
            if (presentClock && vsyncShows > 0 &&
                now - vsyncFrame < 2 * refreshNanos()
            ) {
                vsyncShows
            } else {
                now + refreshNanos()
            }
        if (presentClock && time == vsyncShows) presentLead.drawn(time - now)
        val listed = frameAt(time)
        val live = liveScene?.let { scene -> liveFrameAt(scene, time, listed.gl) }
        val frame = live?.first ?: listed
        if (live?.second == true) postInvalidateOnAnimation()
        frame.card?.let { card ->
            if (measuring) {
                android.util.Log.i(
                    "GameBridge",
                    "pictures: seam drawn $time at $now list $drawingId card " +
                        if (card.size ==
                            4
                        ) {
                            String.format(
                                java.util.Locale.ROOT,
                                "%.3f %.3f %.3f %.3f",
                                card[0],
                                card[1],
                                card[2],
                                card[3],
                            )
                        } else {
                            "none"
                        },
                )
            }
        }
        if ((frames.size > 1 && frames.last().time > time) || running(frame.items, time) ||
            (glNanos > 0 && time - glStart < glNanos)
        ) {
            postInvalidateOnAnimation()
        }
        // What of the OpenGL picture doesn't show (its layer left, faded or not drawn yet): black.
        val gl = glAt(time)
        if (frame.items.isEmpty() && gl >= 1f) return
        // The game's picture is fitted in the middle of the window, on its GL picture's whole
        // pixels. As Apple draws each frame on a framebuffer of whole pixels and shows it whole,
        // it is drawn first on a layer of whole pixels, then placed: a fade's own layers then
        // agree with the plain drawing on every edge pixel.
        val place = IosPictureList.place(width, height, screenWidth, screenHeight)
        val (wide, high) = IosPictureList.layerSize(place)
        canvas.save()
        canvas.translate(place[0], place[1])
        if (canvas.isHardwareAccelerated) {
            screen.setPosition(0, 0, wide, high)
            screen.setUseCompositingLayer(true, null)
            val inner = screen.beginRecording(wide, high)
            try {
                drawScreen(inner, wide, high, gl, frame, time)
            } finally {
                screen.endRecording()
            }
            canvas.drawRenderNode(screen)
        } else {
            drawScreen(canvas, wide, high, gl, frame, time)
        }
        canvas.restore()
    }

    /** The live scene's frame at `time` (and whether something in it still moves), worked out by
     * the game from the scene alone; null when it can't (the list's own frame shows). */
    internal fun liveFrameAt(
        scene: Long,
        time: Long,
        gl: Float,
    ): Pair<Frame, Boolean>? {
        val start = System.nanoTime()
        var length = liveFrame(scene, time, liveBytes)
        if (length == -2) {
            liveBytes = java.nio.ByteBuffer.allocateDirect(liveBytes.capacity() * 4)
            length = liveFrame(scene, time, liveBytes)
        }
        if (length <= 0) return null
        val read = IosPictureList.liveFrame(liveBytes, length, liveFiles) ?: return null
        val frame =
            Frame(
                time,
                items(read.lines.iterator(), top = true),
                gl,
                if (measuring) read.card ?: FloatArray(0) else null,
            )
        if (measuring) {
            liveNanos.add(System.nanoTime() - start)
            if (liveNanos.size >= 240) {
                val sorted = liveNanos.sorted()
                android.util.Log.i(
                    "GameBridge",
                    "pictures: live frames worked out and read in %.2f ms median, %.2f p90, %.2f most (%d frames)"
                        .format(
                            sorted[sorted.size / 2] / 1e6,
                            sorted[sorted.size * 9 / 10] / 1e6,
                            sorted.last() / 1e6,
                            sorted.size,
                        ),
                )
                liveNanos.clear()
            }
        }
        return frame to read.moving
    }

    /** Asks Choreographer for the coming frame's data (Android 13 and later): when its vsync is
     * and when the display will show what is drawn for it. */
    internal fun askVsync() {
        if (vsyncAsked || android.os.Build.VERSION.SDK_INT < 33) return
        vsyncAsked = true
        android.view.Choreographer.getInstance().postVsyncCallback { data ->
            vsyncAsked = false
            vsyncFrame = data.frameTimeNanos
            vsyncShows = data.preferredFrameTimeline.expectedPresentationTimeNanos
        }
    }

    internal fun refreshNanos(): Long {
        val hz = display?.refreshRate ?: 60f
        return (1_000_000_000f / hz.coerceAtLeast(1f)).toLong()
    }

    override fun onDetachedFromWindow() {
        detached = true
        up = null
        ids.clear()
        super.onDetachedFromWindow()
        // The decoding pool goes once the lists already given to the decoder are done with it.
        if (!decoder.isShutdown) decoder.execute { decoders.shutdown() }
        decoder.shutdown()
        timing.clear()
        // Scenes of lists still being read or decoded go once each is done with.
        scenes.close()
    }

    internal companion object {
        /** Pictures kept for later that no list uses now, at most. */
        const val KEPT_BYTES = 96L shl 20

        /** Monotonic identifier assigned to each `IosPicturesView` instance in this process. */
        private val nextViewId = AtomicLong(0)
    }
}
