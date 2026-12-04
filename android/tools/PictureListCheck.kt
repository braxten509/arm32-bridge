// Desktop check for IosPictureList, run by android/tools/check-picture-list.sh.
// Verifies picture-list frame parsing, transitions, live scenes, presentation lead,
// layout geometry, number parsing, and parse speed on the PC JVM.
// Main parts: line builder, assertion helper, and scenario checks in main().

import dev.braxten.gamebridge.IosPictureList
import dev.braxten.gamebridge.LiveScenes
import dev.braxten.gamebridge.PresentLead
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.abs

fun pictureLine(
    offsetX: Int,
    path: String,
): String = "1\t0\t0\t1\t$offsetX\t0\t10\t10\t1\t0\t10\t10\t0\t0\t480\t320\t$path"

fun requireCheck(
    condition: Boolean,
    message: String,
) {
    if (!condition) throw AssertionError(message)
}

fun main() {
    val still = IosPictureList.parse("480\t320\n" + pictureLine(5, "/a.png") + "\n")!!
    requireCheck(
        still.frames.size == 1 && still
            .frameAt(123L)
            .lines
            .single()
            .path == "/a.png",
        "a list without times is one frame",
    )
    requireCheck(!still.movingAt(0L), "nothing moves in it")

    val moving =
        IosPictureList.parse(
            "480\t320\t1000\n" +
                pictureLine(0, "/a.png") + "\n@\t2000\n" +
                pictureLine(25, "/a.png") + "\n" +
                pictureLine(0, "/b.png") + "\n@\t3000\n" +
                pictureLine(50, "/a.png") + "\n",
        )!!
    requireCheck(moving.frames.map { it.time } == listOf(1000L, 2000L, 3000L), "frame times")
    requireCheck(moving.frameAt(500L).time == 1000L, "before the first frame, the first")
    requireCheck(
        moving
            .frameAt(2500L)
            .lines
            .first()
            .numbers[4] == 25f,
        "between frames, the one that began",
    )
    requireCheck(moving.frameAt(9000L).time == 3000L, "after the last, the last")
    requireCheck(moving.paths() == setOf("/a.png", "/b.png"), "every frame's files: ${moving.paths()}")
    requireCheck(moving.movingAt(2500L) && !moving.movingAt(3000L), "moving until the last frame")
    requireCheck(IosPictureList.parse("480\t320\n@\tx\n") == null, "a bad time is refused")

    // A GL view fading: the first line's amount for the list, each later frame's own.
    val fading = IosPictureList.parse("480\t320\t1000\n!\tgl\t1\n@\t2000\n!\tgl\t0.5\n@\t3000\n!\tgl\toff\n@\t4000\n")!!
    requireCheck(
        fading.glShown == 1f && fading.frames.map { it.glShown } == listOf(null, 0.5f, 0f, null),
        "frame GL amounts: ${fading.frames.map { it.glShown }}",
    )
    val ended = IosPictureList.parse("480\t320\t1000\n!\tgl\t1\n@\t2000\n!\tgl\t0.5\n@\t3000\n!\tgl\toff\n")!!
    requireCheck(ended.frames.map { it.glShown } == listOf(null, 0.5f, 0f), "last frame's GL amount")

    // A layer's CATransition: its line, old pictures, "to", new pictures, "end".
    val start =
        "!\ttransition\tpush\tfromRight\t500\t1000000000\t0.42\t0\t0.58\t1\t0\t1\t1\t0\t0\t1\t100\t0\t100\t100\t" +
            "50\t0\t200\t200\n"
    val switched =
        IosPictureList.parse(
            "480\t320\n" +
                pictureLine(0, "/beside.png") + "\n" +
                start + pictureLine(100, "/old.png") + "\n!\tto\n" +
                pictureLine(100, "/new.png") + "\n!\tend\n",
        )!!
    val lines = switched.frames.single().lines
    requireCheck(
        lines.map { it.mark ?: it.path } == listOf("/beside.png", "transition", "/old.png", "to", "/new.png", "end"),
        "in order: ${lines.map { it.mark ?: it.path }}",
    )
    requireCheck(switched.paths() == setOf("/beside.png", "/old.png", "/new.png"), "marks aren't files")
    val transition = switched.transitions().single()
    requireCheck(
        transition.type == "push" &&
            transition.subtype == "fromRight" &&
            transition.millis == 500L &&
            transition.start == 1_000_000_000L,
        "how it runs",
    )
    requireCheck(
        transition.place[4] == 100f && transition.width == 100f && transition.height == 100f,
        "the layer's place and size",
    )
    requireCheck(transition.clip?.toList() == listOf(50f, 0f, 200f, 200f), "the clip that stays put")
    requireCheck(
        transition.progress(900_000_000L) == 0f && transition.progress(2_000_000_000L) == 1f,
        "from 0 before it begins to 1 at its end",
    )
    requireCheck(abs(transition.progress(1_250_000_000L) - 0.5f) < 1e-4f, "halfway along ease-in-ease-out")
    requireCheck(transition.progress(1_100_000_000L) < 0.2f * 0.6f, "ease-in-ease-out starts slowly")
    requireCheck(!transition.doneAt(1_400_000_000L) && transition.doneAt(1_500_000_000L), "done after its time")
    requireCheck(still.transitions().isEmpty(), "no transition unless one runs")

    val block = start + pictureLine(100, "/old.png") + "\n!\tto\n" + pictureLine(100, "/new.png") + "\n!\tend\n"
    val both = IosPictureList.parse("480\t320\t1000\n!\tgl\t1\n" + block + "@\t2000\n!\tgl\t0.5\n" + block)!!
    requireCheck(both.glShown == 1f && both.frames.map { it.glShown } == listOf(null, 0.5f), "GL amounts")
    requireCheck(
        both.frames.all { frame ->
            frame.lines.map { it.mark ?: it.path } == listOf("transition", "/old.png", "to", "/new.png", "end")
        },
        "every frame keeps its transition",
    )
    requireCheck(both.transitions().single().type == "push", "the transition read beside GL lines")

    val boxed =
        IosPictureList.parse(
            "480\t320\t1000\n!\tcard\t1\t2\t3\t4\n" + pictureLine(0, "/a.png") + "\n@\t2000\n!\tcard\tnone\n@\t3000\n",
        )!!
    requireCheck(
        boxed.frames.map { it.card?.toList() } == listOf(listOf(1f, 2f, 3f, 4f), emptyList(), null),
        "card boxes",
    )

    val cut =
        IosPictureList.parse(
            "480\t320\n!\tcut\t68\t36\t121\t59\t121\t141\t68\t164\n" + pictureLine(0, "/a.png") + "\n!\tuncut\n",
        )!!
    val cutLines = cut.frames.single().lines
    requireCheck(cutLines.map { it.mark ?: it.path } == listOf("cut", "/a.png", "uncut"), "cut in order")
    requireCheck(
        cutLines[0].numbers.toList() == listOf(68f, 36f, 121f, 59f, 121f, 141f, 68f, 164f),
        "the cut's corners",
    )
    requireCheck(cut.paths() == setOf("/a.png"), "a cut isn't a file")

    val live =
        IosPictureList.parse(
            "480\t320\n" + pictureLine(0, "/a.png") + "\n!\tlive\t7\n!\tfile\t/a.png\n!\tfile\t/face.png\n" +
                "!\tclock\tpresent\n",
        )!!
    requireCheck(live.live == 7L && live.files == listOf("/a.png", "/face.png") && live.presentClock, "live scene")
    requireCheck(live.paths() == setOf("/a.png", "/face.png"), "a scene's files are decoded first")
    requireCheck(still.live == null && !still.presentClock, "a plain list isn't live")

    val bytes = ByteBuffer.allocateDirect(512).order(ByteOrder.LITTLE_ENDIAN)
    bytes.putInt(1).putInt(3).putInt(1)
    floatArrayOf(1f, 2f, 3f, 4f).forEach { bytes.putFloat(it) }
    bytes.put(1)
    floatArrayOf(68f, 36f, 121f, 59f, 121f, 141f, 68f, 164f).forEach { bytes.putFloat(it) }
    bytes.put(0).putInt(1).put(2)
    (1..19).forEach { bytes.putFloat(it.toFloat()) }
    bytes.put(2)
    val drawn = IosPictureList.liveFrame(bytes, bytes.position(), live.files)!!
    requireCheck(drawn.lines.map { it.mark ?: it.path } == listOf("cut", "/face.png", "uncut"), "live frame")
    requireCheck(
        drawn.lines[1].numbers.size == 19 &&
            drawn.lines[1].numbers[18] == 19f &&
            drawn.lines[0].numbers[7] == 164f,
        "its numbers",
    )
    requireCheck(drawn.moving && drawn.card?.toList() == listOf(1f, 2f, 3f, 4f), "moving, with the card box")
    requireCheck(IosPictureList.liveFrame(bytes, 20, live.files) == null, "a short frame is refused")

    val released = ArrayList<Long>()
    val scenes = LiveScenes { released.add(it) }
    scenes.read(5)
    scenes.up(5)
    scenes.read(6)
    scenes.read(7)
    requireCheck(released.isEmpty(), "shown and pending scenes are kept: $released")
    scenes.dropped(6)
    requireCheck(released == listOf(6L), "a dropped one goes: $released")
    scenes.up(7)
    requireCheck(released == listOf(6L, 5L), "the one shown before goes once a newer is up: $released")
    scenes.up(null)
    requireCheck(released == listOf(6L, 5L, 7L), "a baked list up lets the last scene go: $released")

    released.clear()
    scenes.read(9)
    scenes.up(9)
    scenes.read(10)
    scenes.read(11)
    scenes.close()
    requireCheck(released == listOf(9L), "the shown one goes, those on their way stay: $released")
    scenes.dropped(10)
    scenes.up(11)
    requireCheck(released == listOf(9L, 10L, 11L), "each once its list is done with: $released")
    scenes.read(12)
    requireCheck(released == listOf(9L, 10L, 11L, 12L), "one arriving after goes at once: $released")

    val told = ArrayList<Long>()
    val lead = PresentLead { told.add(it) }
    repeat(PresentLead.WINDOW - 1) { lead.drawn(26_000_000L) }
    requireCheck(told.isEmpty(), "not before a window of frames: $told")
    lead.drawn(90_000_000L)
    requireCheck(told == listOf(26_000_000L), "the median, past a slow frame: $told")
    repeat(PresentLead.WINDOW) { lead.drawn(26_600_000L) }
    requireCheck(told == listOf(26_000_000L), "under 1 ms isn't told: $told")
    repeat(PresentLead.WINDOW) { lead.drawn(28_000_000L) }
    requireCheck(told == listOf(26_000_000L, 28_000_000L), "a change is: $told")

    val liveText = "480\t320\t1000\n" + pictureLine(0, "/a.png") + "\n!\tlive\t42\n!\tfile\t/a.png\n"
    requireCheck(IosPictureList.liveScene(liveText) == 42L && IosPictureList.parse(liveText)!!.live == 42L, "scene id")
    requireCheck(IosPictureList.liveScene("480\t320\n" + pictureLine(0, "/a.png") + "\n") == null, "baked has none")

    val narrow = IosPictureList.place(2424, 1080, 557f, 320f)
    requireCheck(narrow == listOf(272f, 0f, 2152f, 1080f), "place: $narrow")
    requireCheck(IosPictureList.layerSize(narrow) == (1880 to 1080), "layer: ${IosPictureList.layerSize(narrow)}")
    requireCheck(IosPictureList.place(2424, 1080, 568f, 320f) == listOf(253f, 0f, 2170f, 1080f), "568 wide")
    val tall = IosPictureList.place(1080, 2424, 320f, 568f)
    requireCheck(tall == listOf(0f, 254f, 1080f, 2171f), "the tall way: $tall")
    println("picture list checks passed")

    val forms = listOf("0", "-0.5", "12", "1234.000001", "-7.25", "0.333333", "480", "-2048.5", "99999999.999999")
    for (text in forms) {
        val sample = pictureLine(0, "/a.png").replaceFirst("1\t0\t0\t1\t0", "1\t0\t0\t1\t$text")
        val read = IosPictureList.parse("480\t320\n$sample\n")!!
        val value =
            read.frames
                .single()
                .lines
                .single()
                .numbers[4]
        requireCheck(Math.abs(value - text.toFloat()) <= Math.ulp(text.toFloat()), "$text read as $value")
    }
    requireCheck(
        IosPictureList
            .parse(
                "480\t320\n" + pictureLine(0, "/a.png").replaceFirst("\t0\t10", "\tinf\t10") + "\n",
            )!!
            .frames
            .single()
            .lines
            .isEmpty(),
        "a line with inf is left out",
    )
    requireCheck(
        IosPictureList
            .parse(
                "480\t320\n" + pictureLine(0, "/a.png").replaceFirst("\t0\t10", "\t1.2.3\t10") + "\n",
            )!!
            .frames
            .single()
            .lines
            .isEmpty(),
        "a line with a bad number is left out",
    )

    val big = StringBuilder("2424\t1080\t1000\n")
    for (frameIndex in 0 until 37) {
        if (frameIndex > 0) big.append("@\t${1000 + frameIndex * 8_333_333L}\n")
        for (j in 0 until 40) {
            val offsetX = 100 + j * 13.123457 + frameIndex * 0.5
            val offsetY = 200.25 + j
            big.append("0.999847\t0.017452\t-0.017452\t0.999847\t$offsetX\t$offsetY\t")
            big.append("160.5\t213.333333\t1\t0\t320\t427\t0\t0\t568\t320\t/data/pictures/p$j.png\n")
        }
    }
    val text = big.toString()
    repeat(30) { IosPictureList.parse(text) }
    val runs =
        (0 until 20)
            .map {
                val started = System.nanoTime()
                IosPictureList.parse(text)
                (System.nanoTime() - started) / 1e6
            }.sorted()
    println("room list read: median ${"%.2f".format(runs[10])} ms, best ${"%.2f".format(runs[0])} ms")
    requireCheck(runs[10] < 4.0, "a room's list read in ${"%.1f".format(runs[10])} ms (median of 20)")
}
