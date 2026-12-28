// Reads the picture list the iPhone layer sends: pictures, moving frames, transitions, and live scenes.
// Used by IosPicturesView.kt and IosPictureDrawing.kt; android/tools/PictureListCheck.kt checks it on a computer.
// It has no Android parts, so android/tools/check-picture-list.sh compiles it alone.
// Main parts: IosPictureList (parse, frames, layout), LiveScenes (scenes the game draws live), PresentLead.

package dev.braxten.gamebridge

/**
 * The picture list the iPhone layer sends, read without Android classes so the desktop JVM can check it.
 *
 * It comes from ios/src/fw/pictures.rs (encode and encode_frames); android/tools/check-picture-list.sh
 * checks it.
 *
 * First line: the screen's width and height in points, and, when views are moving, the first
 * frame's time. Then one line per picture, back to front.
 *
 * While views move, more frames follow, each after a line "@" and its time: where everything is
 * at that moment. Times are CLOCK_MONOTONIC nanoseconds, as System.nanoTime.
 *
 * A line "!", "gl" and a number (0 to 1) or "off" says how much of the OpenGL picture under the
 * pictures shows: as an iPhone shows a GL layer's frame only while that layer is shown, the rest
 * is covered with the window's black. After a frame's "@" line it is that frame's own amount
 * (a GL view fading).
 *
 * Where a layer runs a CATransition, its pictures come as a line "!", "transition" and how it
 * runs (see [Transition]), the pictures it showed before, a line "!", "to", the pictures it
 * shows now, and a line "!", "end".
 *
 * Under a layer turned in 3D that clips to its bounds (IOS_PHONE_ANIM=1), a line "!", "cut" and
 * its bounds' four corners on screen (x, y each, in points), the pictures it holds, and a line
 * "!", "uncut": they are cut to those corners where they are drawn.
 */
class IosPictureList(
    val screenWidth: Float,
    val screenHeight: Float,
    val frames: List<Frame>,
    /** How much of the OpenGL picture shows (1 when the list doesn't say). */
    val glShown: Float = 1f,
    /** A line "!", "live" and a number (IOS_PHONE_ANIM=1): the game's scene that number, whose
     * frame at any moment the screen asks the game for (nativeLiveFrame) while it moves. */
    val live: Long? = null,
    /** The scene's files, one line "!", "file" and its path each, in the order its frames number them. */
    val files: List<String> = emptyList(),
    /** A line "!", "clock", "present": frames are drawn for when they will show on the display. */
    val presentClock: Boolean = false,
) {
    /**
     * A CATransition: its type, subtype, timing and where it draws.
     *
     * The type is "fade", "moveIn", "push", "reveal", "oglFlip", "pageCurl" or "pageUnCurl"; the
     * subtype is "fromLeft" ... (empty for none). Then come how long it runs, when it began, its
     * timing function's control points (x1, y1, x2, y2), and its start and end progress.
     *
     * Then the layer's place (a, b, c, d, tx, ty: its own points, (0, 0) to its size, to screen
     * points) and its size.
     *
     * Last is the screen area (x, y, width, height in points) that clips it and stays put while it
     * moves: the views around it that clip, and its own bounds when it masks to them.
     */
    class Transition(
        val type: String,
        val subtype: String,
        val millis: Long,
        val start: Long,
        val curve: FloatArray,
        val fromProgress: Float,
        val toProgress: Float,
        val place: FloatArray,
        val width: Float,
        val height: Float,
        val clip: FloatArray? = null,
    ) {
        /** How far it is at `time` (0 to 1, by its timing function, between its start and end progress). */
        fun progress(time: Long): Float {
            val fraction =
                if (millis > 0) ((time - start).toDouble() / (millis * 1_000_000.0)).coerceIn(0.0, 1.0) else 1.0
            return (fromProgress + (toProgress - fromProgress) * eased(fraction)).toFloat()
        }

        /** Whether it has run its time at `time`. */
        fun doneAt(time: Long): Boolean = time - start >= millis * 1_000_000L

        /** The timing function's height `fraction` across (a cubic from (0, 0) to (1, 1), as Core Animation's). */
        fun eased(fraction: Double): Double {
            // The search below only comes close to its ends; the curve meets them exactly.
            if (fraction <= 0.0 || fraction >= 1.0) return fraction.coerceIn(0.0, 1.0)
            val (x1, y1, x2, y2) = curve.map(Float::toDouble)

            fun bezier(
                along: Double,
                first: Double,
                second: Double,
            ) = 3 * (1 - along) * (1 - along) * along * first + 3 * (1 - along) * along * along * second +
                along * along * along
            var low = 0.0
            var high = 1.0
            repeat(40) {
                val middle = (low + high) / 2
                if (bezier(middle, x1, x2) < fraction) low = middle else high = middle
            }
            return bezier((low + high) / 2, y1, y2)
        }
    }

    /**
     * One picture line, or a transition's mark.
     *
     * A picture has 16 numbers (place a, b, c, d, tx, ty; area width, height; alpha; mode; picture
     * width, height; clip x, y, width, height), 6 more when it is also cut to a rounded rectangle
     * (x, y, width, height, corner width and height radii, in screen points), 3 more last when its
     * place has perspective (a layer turned in 3D: the place's third column), and its file.
     *
     * A mark is a transition's start ([transition] set), "to" or "end" (`mark`; no numbers or file).
     */
    class Line(
        val numbers: FloatArray,
        val path: String,
        val mark: String? = null,
        val transition: Transition? = null,
    )

    /** What shows from `time` on (0: the list's only frame, always), and how much of the
     * OpenGL picture shows then when the frame says (null: the list's `glShown`). `card`: with the
     * game's IOS_DRAW_LOG=1, a line "!", "card" gives where the layer whose turn began last is in
     * this frame (x0, x1, y0, y1; empty: "none"), which the phone logs as it draws it. */
    class Frame(
        val time: Long,
        val lines: List<Line>,
        val glShown: Float? = null,
        val card: FloatArray? = null,
    )

    /** Every file the frames draw (a web page, "web:" and its number, is none). */
    fun paths(): Set<String> =
        frames
            .flatMapTo(HashSet(files)) { frame ->
                frame.lines
                    .filter {
                        it.mark == null
                    }.map { it.path }
            }.apply { removeAll { it.startsWith("web:") } }

    /** The frame showing at `time`: the last one that has begun (the first before any has). */
    fun frameAt(time: Long): Frame = frames.lastOrNull { it.time <= time } ?: frames.first()

    /** Whether a later frame than the one at `time` is still to come. */
    fun movingAt(time: Long): Boolean = frames.size > 1 && frames.last().time > time

    /** The transitions in the first frame. */
    fun transitions(): List<Transition> =
        frames
            .firstOrNull()
            ?.lines
            ?.mapNotNull { it.transition }
            .orEmpty()

    companion object {
        /** Where the game's screen (width x height points) sits in a window of whole pixels:
         *  left, top, right, bottom, fitted in the middle on the same whole pixels as its GL
         *  picture (eagl::picture_area). That one's y counts up from the bottom (GL), so an odd
         *  spare pixel goes on top here too. */
        fun place(
            windowWidth: Int,
            windowHeight: Int,
            width: Float,
            height: Float,
        ): List<Float> {
            val scale = minOf(windowWidth / width.toDouble(), windowHeight / height.toDouble())
            val (wide, high) = Math.round(width * scale).toInt() to Math.round(height * scale).toInt()
            val (x, y) = (windowWidth - wide) / 2 to (windowHeight - high) / 2
            val top = windowHeight - (y + high)
            return listOf(x, top, x + wide, top + high).map { it.toFloat() }
        }

        /** The whole pixels of the layer a place's picture is drawn on before it is placed:
         *  Apple draws each frame on a framebuffer of whole pixels and shows it whole. */
        fun layerSize(place: List<Float>): Pair<Int, Int> =
            Math.round(place[2] - place[0]) to Math.round(place[3] - place[1])

        /** A live scene's frame (`moving`: something in it still moves then; `card`: the seam
         * gauge's box, or null). */
        class LiveFrame(
            val lines: List<Line>,
            val moving: Boolean,
            val card: FloatArray?,
        )

        /** A live scene's frame as the game wrote it into `bytes` (`length` of them; ios/src/fw/
         * pictures/live.rs frame_bytes): its pictures as list lines, drawn from `files`. */
        fun liveFrame(
            bytes: java.nio.ByteBuffer,
            length: Int,
            files: List<String>,
        ): LiveFrame? =
            runCatching {
                val buffer = bytes.duplicate().order(java.nio.ByteOrder.LITTLE_ENDIAN)
                buffer.position(0)
                buffer.limit(length)
                if (buffer.getInt() != 1) return null
                val count = buffer.getInt()
                val moving = buffer.getInt() != 0
                val box = FloatArray(4) { buffer.getFloat() }
                val lines = ArrayList<Line>(count)
                repeat(count) {
                    when (buffer.get().toInt()) {
                        0 -> {
                            val file = buffer.getInt()
                            val flags = buffer.get().toInt()
                            val extra = (if (flags and 1 != 0) 6 else 0) + (if (flags and 2 != 0) 3 else 0)
                            val numbers = FloatArray(16 + extra) { buffer.getFloat() }
                            lines.add(Line(numbers, files.getOrNull(file) ?: return null))
                        }

                        1 -> {
                            lines.add(Line(FloatArray(8) { buffer.getFloat() }, "", "cut"))
                        }

                        2 -> {
                            lines.add(Line(FloatArray(0), "", "uncut"))
                        }

                        else -> {
                            return null
                        }
                    }
                }
                LiveFrame(lines, moving, box.takeIf { !it[0].isNaN() })
            }.getOrNull()

        /** The live scene a list holds (its "!", "live" line), found on receipt without reading it. */
        fun liveScene(list: String): Long? {
            val mark = "\n!\tlive\t"
            val at = list.indexOf(mark).takeIf { it >= 0 } ?: return null
            val start = at + mark.length
            val end = list.indexOf('\n', start).let { if (it < 0) list.length else it }
            return list.substring(start, end).toLongOrNull()
        }

        fun parse(list: String): IosPictureList? {
            val lines = list.lines().filter { it.isNotEmpty() }
            val screen = lines.firstOrNull()?.split('\t') ?: return null
            val width = screen.getOrNull(0)?.toFloatOrNull() ?: return null
            val height = screen.getOrNull(1)?.toFloatOrNull() ?: return null
            val frames = ArrayList<Frame>()
            var time = screen.getOrNull(2)?.toLongOrNull() ?: 0L
            var current = ArrayList<Line>()
            var glShown = 1f
            // The frame being read has its own GL amount (only after an "@" line).
            var frameGl: Float? = null
            var card: FloatArray? = null
            var live: Long? = null
            val files = ArrayList<String>()
            var presentClock = false
            for (line in lines.drop(1)) {
                if (line.startsWith("!\tfile\t")) {
                    files.add(line.substring(7))
                    continue
                }
                if (line.startsWith("!\t")) {
                    val fields = line.split('\t')
                    when (fields.getOrNull(1)) {
                        "live" -> {
                            live = fields.getOrNull(2)?.toLongOrNull()
                        }

                        "clock" -> {
                            presentClock = fields.getOrNull(2) == "present"
                        }

                        "gl" -> {
                            val shown = fields.getOrNull(2)
                            val amount =
                                when (shown) {
                                    "off" -> 0f
                                    else -> (shown?.toFloatOrNull() ?: 1f).coerceIn(0f, 1f)
                                }
                            if (frames.isEmpty()) glShown = amount else frameGl = amount
                        }

                        "transition" -> {
                            transition(fields)?.let { current.add(Line(FloatArray(0), "", "transition", it)) }
                        }

                        "to", "end", "uncut" -> {
                            current.add(Line(FloatArray(0), "", fields[1]))
                        }

                        "cut" -> {
                            fields
                                .drop(2)
                                .map { it.toFloatOrNull() ?: Float.NaN }
                                .toFloatArray()
                                .takeIf {
                                    it.size == 8 &&
                                        it.none(Float::isNaN)
                                }?.let { current.add(Line(it, "", "cut")) }
                        }

                        "card" -> {
                            card =
                                fields
                                    .drop(2)
                                    .mapNotNull { it.toFloatOrNull() }
                                    .toFloatArray()
                                    .takeIf { it.size == 4 }
                                    ?: FloatArray(0)
                        }
                    }
                    continue
                }
                if (line.startsWith("@\t")) {
                    frames.add(Frame(time, current, frameGl, card))
                    frameGl = null
                    card = null
                    time = line.substring(2).toLongOrNull() ?: return null
                    current = ArrayList()
                    continue
                }
                // Read in place (no split): a room's list holds tens of thousands of numbers.
                val fields = line.count { it == '\t' } + 1
                if (fields != 17 && fields != 20 && fields != 23 && fields != 26) continue
                val numbers = FloatArray(fields - 1)
                var ok = true
                var from = 0
                for (i in numbers.indices) {
                    val to = line.indexOf('\t', from)
                    val value = number(line, from, to)
                    if (value == null) {
                        ok = false
                        break
                    }
                    numbers[i] = value
                    from = to + 1
                }
                if (ok) current.add(Line(numbers, line.substring(from)))
            }
            frames.add(Frame(time, current, frameGl, card))
            return IosPictureList(width, height, frames, glShown, live, files, presentClock)
        }

        /** The number in `text` from `from` to `to`. The iPhone layer writes [-]digits[.digits]
         * (pictures.rs push_number): read here directly, as Kotlin's toFloatOrNull checks each
         * one with a regular expression first (most of a list's reading time on the phone).
         * Anything else goes through toFloatOrNull. */
        fun number(
            text: String,
            from: Int,
            to: Int,
        ): Float? {
            var i = from
            val negative = i < to && text[i] == '-'
            if (negative) i++
            var whole = 0L
            var digits = 0
            var scale = 1L
            var point = false
            while (i < to) {
                val character = text[i]
                if (character == '.' && !point) {
                    point = true
                } else if (character in '0'..'9' && digits < 18) {
                    whole = whole * 10 + (character - '0')
                    digits++
                    if (point) scale *= 10
                } else {
                    return text.substring(from, to).toFloatOrNull()
                }
                i++
            }
            if (digits == 0) return text.substring(from, to).toFloatOrNull()
            val value = (whole.toDouble() / scale.toDouble()).toFloat()
            return if (negative) -value else value
        }

        /** "!", "transition", type, subtype, milliseconds, start, x1, y1, x2, y2, start and end
         * progress, a, b, c, d, tx, ty, width, height, and (newer lists) the clip's x, y, width, height. */
        private fun transition(fields: List<String>): Transition? {
            if (fields.size < 20) return null
            val numbers = fields.subList(6, 20).map { it.toFloatOrNull() ?: return null }
            val hasClip = fields.size >= 24
            val clip =
                if (hasClip) {
                    fields.subList(20, 24).map { it.toFloatOrNull() ?: return null }.toFloatArray()
                } else {
                    null
                }
            return Transition(
                fields[2],
                fields[3],
                fields[4].toLongOrNull() ?: return null,
                fields[5].toLongOrNull() ?: 0L,
                numbers.subList(0, 4).toFloatArray(),
                numbers[4],
                numbers[5],
                numbers.subList(6, 12).toFloatArray(),
                numbers[12],
                numbers[13],
                clip,
            )
        }
    }
}

/**
 * The live scenes the screen may still draw (IOS_PHONE_ANIM=1): the one shown and those of lists
 * read and not yet up. The game keeps each scene's frames and files until told it is let go
 * (`release`): when its list is dropped unshown, or once a newer list (live or not) is up. On the
 * UI thread.
 */
class LiveScenes(
    private val release: (Long) -> Unit,
) {
    private var shown: Long? = null

    /** Scenes of lists on their way (received, being read or their files decoded): how many lists. */
    private val pending = HashMap<Long, Int>()
    private var closed = false

    /** A list holding `scene` was received: it holds the scene until it is up or dropped. */
    @Synchronized fun read(scene: Long?) {
        scene ?: return
        if (closed) release(scene) else pending[scene] = (pending[scene] ?: 0) + 1
    }

    /** A list holding `scene` was dropped without going up. */
    @Synchronized fun dropped(scene: Long?) {
        scene ?: return
        if (letGo(scene) && scene != shown && scene !in pending) release(scene)
    }

    /** A list went up, holding `scene` (null: not a live one); after `close`, it is dropped. */
    @Synchronized fun up(scene: Long?) {
        if (closed) return dropped(scene)
        scene?.let { letGo(it) }
        val before = shown
        shown = scene
        if (before != null && before != scene && before !in pending) release(before)
    }

    /** The screen went: the shown scene is let go now, each on its way once its list is done
     * with (its files may still be being decoded), and any received later at once. */
    @Synchronized fun close() {
        closed = true
        shown?.let { if (it !in pending) release(it) }
        shown = null
    }

    private fun letGo(scene: Long): Boolean {
        val count = pending[scene] ?: return false
        if (count > 1) pending[scene] = count - 1 else pending.remove(scene)
        return true
    }
}

/** How far ahead of its drawing a frame shows on the screen (its Choreographer presentation
 * time less when it is drawn), for the game's Core Animation clock (IOS_ANIM_LEAD=1): the median
 * of each window of frames, told when it moves by more than 1 ms (UI thread). */
class PresentLead(
    private val tell: (Long) -> Unit,
) {
    private val leads = LongArray(WINDOW)
    private var count = 0
    private var told: Long? = null

    /** A frame drawn `lead` nanoseconds before it shows. */
    fun drawn(lead: Long) {
        if (lead <= 0 || lead > 100_000_000L) return
        leads[count++] = lead
        if (count < WINDOW) return
        count = 0
        val median = leads.sorted()[WINDOW / 2]
        if (told.let { it == null || kotlin.math.abs(median - it) > 1_000_000L }) {
            told = median
            tell(median)
        }
    }

    companion object {
        const val WINDOW = 60
    }
}
