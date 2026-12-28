// The drawing steps of IosPicturesView: pictures, transitions, page flips and page curls.
// Used by IosPicturesView.onDraw in IosPicturesView.kt.
// Uses the view's pictures and paints, IosPictureList.kt and ContentMode.kt.
// Main parts: draw (a picture, or a transition), drawMoving, flipped, curled, shade, and the clip helpers.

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
import android.view.View
import dev.braxten.gamebridge.IosPicturesView.Cut
import dev.braxten.gamebridge.IosPicturesView.Frame
import dev.braxten.gamebridge.IosPicturesView.Item
import dev.braxten.gamebridge.IosPicturesView.Picture
import dev.braxten.gamebridge.IosPicturesView.Transition
import java.io.File
import java.util.concurrent.Executors
import kotlin.math.PI
import kotlin.math.hypot
import kotlin.math.sin

/** The game's screen on `wide` x `high` whole pixels from its top left corner. */
internal fun IosPicturesView.drawScreen(
    canvas: Canvas,
    wide: Int,
    high: Int,
    gl: Float,
    frame: Frame,
    time: Long,
) {
    canvas.clipRect(0, 0, wide, high)
    if (gl < 1f) {
        cover.alpha = ((1f - gl) * 255).toInt()
        canvas.drawRect(0f, 0f, wide.toFloat(), high.toFloat(), cover)
    }
    // From here on, screen points.
    canvas.scale(wide / screenWidth, high / screenHeight)
    draw(canvas, frame.items, 1f, time)
}

internal fun IosPicturesView.draw(
    canvas: Canvas,
    items: List<Item>,
    alpha: Float,
    time: Long,
) {
    for (item in items) {
        when (item) {
            is Picture -> {
                draw(canvas, item, alpha)
            }

            is Transition -> {
                draw(canvas, item, alpha, time)
            }

            is Cut -> {
                canvas.save()
                canvas.clipPath(item.shape)
                draw(canvas, item.items, alpha, time)
                canvas.restore()
            }
        }
    }
}

internal fun IosPicturesView.draw(
    canvas: Canvas,
    picture: Picture,
    alpha: Float,
) {
    if (IosPhoneViews.draws(picture.path)) return drawPhoneView(canvas, picture, alpha)
    val bitmap = bitmaps[picture.path] ?: return
    val area = picture.area
    paint.alpha = (picture.alpha.coerceIn(0f, 1f) * alpha * 255).toInt()
    val source = Rect(0, 0, bitmap.width, bitmap.height)
    canvas.save()
    canvas.clipRect(picture.clip)
    picture.corner?.let { canvas.clipPath(it) }
    picture.place(placing, placingValues)
    canvas.concat(placing)
    // Fit inside, or fill and crop, keep the picture's shape (by its pixels); the rest place it by its points.
    val (w, h) =
        if (picture.mode == 1 ||
            picture.mode == 2
        ) {
            bitmap.width.toFloat() to bitmap.height.toFloat()
        } else {
            picture.width to picture.height
        }
    val (left, top, right, bottom) = ContentMode.place(picture.mode, area.width(), area.height(), w, h).toList()
    if (picture.mode == 2) canvas.clipRect(area)
    canvas.drawBitmap(
        bitmap,
        source,
        RectF(area.left + left, area.top + top, area.left + right, area.top + bottom),
        paint,
    )
    canvas.restore()
}

/** A web page or the camera's live picture among the pictures: its view draws itself. */
private fun IosPicturesView.drawPhoneView(
    canvas: Canvas,
    picture: Picture,
    alpha: Float,
) {
    val shown = picture.alpha.coerceIn(0f, 1f) * alpha
    if (shown <= 0f) return
    canvas.save()
    canvas.clipRect(picture.clip)
    picture.corner?.let { canvas.clipPath(it) }
    picture.place(placing, placingValues)
    canvas.concat(placing)
    if (shown < 1f) canvas.saveLayerAlpha(picture.area, (shown * 255).toInt())
    canvas.translate(picture.area.left, picture.area.top)
    val (wide, high) = picture.area.width() to picture.area.height()
    phoneCamera
        ?.takeIf {
            picture.path.startsWith(
                IosCamera.PATH,
            )
        }?.draw(canvas, picture.path, wide, high, ::drawViewer)
    pages?.takeIf { picture.path.startsWith(IosWebPages.PATH) }?.let {
        val area = IosPictureList.place(width, height, screenWidth, screenHeight)
        val toScreen = it.toScreen(area, screenWidth, screenHeight, placing)
        it.draw(canvas, picture.path, wide, high, toScreen, ::drawViewer)
    }
    if (shown < 1f) canvas.restore()
    canvas.restore()
}

/**
 * A transition at `time`, as Core Animation draws its types in the layer's own plane.
 *
 * Fade blends old and new (old·(1-progress) + new·progress); moveIn slides the new over the old
 * from the subtype's side, push slides both, reveal slides the old away off the new.
 *
 * UIKit's oglFlip turns the layer half a turn in 3D about its middle (old on the front, new on
 * the back); pageCurl peels the old page up from its bottom corner off the new, pageUnCurl lays
 * the new one down.
 */
internal fun IosPicturesView.draw(
    canvas: Canvas,
    transition: Transition,
    alpha: Float,
    time: Long,
) {
    val look = transition.look
    if (look.doneAt(time)) {
        draw(canvas, transition.new, alpha, time)
        return
    }
    val progress = look.progress(time).coerceIn(0f, 1f)
    val (w, h) = look.width to look.height
    // What clips the layer from around it (and its own bounds when it masks to them) stays where it
    // is: what slides or turns is cut by it, not carried along with it.
    canvas.save()
    look.clip?.let { canvas.clipRect(it[0], it[1], it[0] + it[2], it[1] + it[3]) }
    drawMoving(canvas, transition, progress, w, h, alpha, time)
    canvas.restore()
}

internal fun IosPicturesView.drawMoving(
    canvas: Canvas,
    transition: Transition,
    progress: Float,
    w: Float,
    h: Float,
    alpha: Float,
    time: Long,
) {
    val look = transition.look
    // Where the new pictures come from, in the layer's points (no subtype: from the left).
    val (dx, dy) =
        when (look.subtype) {
            "fromRight" -> w to 0f
            "fromTop" -> 0f to -h
            "fromBottom" -> 0f to h
            else -> -w to 0f
        }
    when (look.type) {
        "moveIn" -> {
            draw(canvas, transition.old, alpha, time)
            moved(
                canvas,
                transition,
                dx * (1 - progress),
                dy * (1 - progress),
            ) { draw(canvas, transition.new, alpha, time) }
        }

        "push" -> {
            moved(canvas, transition, -dx * progress, -dy * progress) { draw(canvas, transition.old, alpha, time) }
            moved(
                canvas,
                transition,
                dx * (1 - progress),
                dy * (1 - progress),
            ) { draw(canvas, transition.new, alpha, time) }
        }

        "reveal" -> {
            draw(canvas, transition.new, alpha, time)
            moved(canvas, transition, -dx * progress, -dy * progress) { draw(canvas, transition.old, alpha, time) }
        }

        "oglFlip" -> {
            flipped(canvas, transition, progress, alpha, time)
        }

        "pageCurl" -> {
            draw(canvas, transition.new, alpha, time)
            curled(canvas, transition, transition.old, progress, alpha, time)
        }

        "pageUnCurl" -> {
            draw(canvas, transition.old, alpha, time)
            curled(canvas, transition, transition.new, 1 - progress, alpha, time)
        }

        else -> {
            // The dissolve (and types not drawn here): old·(1-progress) + new·progress, as one layer.
            canvas.saveLayer(null, Paint().apply { this.alpha = (alpha * 255).toInt() })
            canvas.saveLayer(null, Paint().apply { this.alpha = ((1 - progress) * 255).toInt() })
            draw(canvas, transition.old, 1f, time)
            canvas.restore()
            canvas.saveLayer(
                null,
                Paint().apply {
                    this.alpha = (progress * 255).toInt()
                    blendMode = BlendMode.PLUS
                },
            )
            draw(canvas, transition.new, 1f, time)
            canvas.restore()
            canvas.restore()
        }
    }
}

/** Draws with `local` (a map in the layer's own points) applied in screen points. */
internal inline fun IosPicturesView.inLayer(
    canvas: Canvas,
    transition: Transition,
    local: Matrix,
    drawing: () -> Unit,
) {
    val back = Matrix()
    transition.place.invert(back)
    val screen =
        Matrix(back).apply {
            postConcat(local)
            postConcat(transition.place)
        }
    canvas.save()
    canvas.concat(screen)
    drawing()
    canvas.restore()
}

internal inline fun IosPicturesView.moved(
    canvas: Canvas,
    transition: Transition,
    x: Float,
    y: Float,
    drawing: () -> Unit,
) = inLayer(canvas, transition, Matrix().apply { setTranslate(x, y) }, drawing)

/** Half a turn about the layer's middle (sideways for fromLeft and fromRight, else up or down), with
 * perspective; the old pictures on the front half of the way, then the new ones on the back. */
internal fun IosPicturesView.flipped(
    canvas: Canvas,
    transition: Transition,
    progress: Float,
    alpha: Float,
    time: Long,
) {
    val look = transition.look
    val degrees = if (progress < 0.5f) 180f * progress else 180f * (progress - 1f)
    val sign = if (look.subtype == "fromRight" || look.subtype == "fromBottom") -1f else 1f
    val turn = Matrix()
    camera.save()
    // Apple's flip backs away a little as it turns.
    camera.translate(0f, 0f, 0.25f * maxOf(look.width, look.height) * sin(PI * progress).toFloat())
    if (look.subtype == "fromTop" ||
        look.subtype == "fromBottom"
    ) {
        camera.rotateX(-sign * degrees)
    } else {
        camera.rotateY(sign * degrees)
    }
    camera.getMatrix(turn)
    camera.restore()
    turn.preTranslate(-look.width / 2, -look.height / 2)
    turn.postTranslate(look.width / 2, look.height / 2)
    inLayer(canvas, transition, turn) {
        draw(
            canvas,
            if (progress <
                0.5f
            ) {
                transition.old
            } else {
                transition.new
            },
            alpha,
            time,
        )
    }
}

/**
 * `page` peeled `amount` (0 flat, 1 gone) from the layer's bottom right corner: the flat part
 * up to a fold line, then the page's back rolled over it (a light, faintly see-through copy
 * mirrored at the fold) with shading, and a soft shadow on what shows under the peeled part.
 */
internal fun IosPicturesView.curled(
    canvas: Canvas,
    transition: Transition,
    page: List<Item>,
    amount: Float,
    alpha: Float,
    time: Long,
) {
    if (amount >= 1f) return
    val (w, h) = transition.look.width to transition.look.height
    if (amount <= 0f || w <= 0f || h <= 0f) {
        draw(canvas, page, alpha, time)
        return
    }
    // The fold line moves across the page against `n` (pointing down and a little right).
    val length = hypot(0.3f, 1f)
    val (nx, ny) = 0.3f / length to 1f / length
    val roll = 0.12f * minOf(w, h)
    val reach = w * nx + h * ny + roll
    // A point on the fold: from the bottom right corner up and left.
    val (fx, fy) = w - nx * reach * amount to h - ny * reach * amount
    val side = { x: Float, y: Float -> (x - fx) * nx + (y - fy) * ny }
    val corners = listOf(0f to 0f, w to 0f, w to h, 0f to h)
    // The flat part: the page where it is before the fold.
    val flat = cut(corners, { x, y -> -side(x, y) })
    clipped(canvas, transition, flat) { draw(canvas, page, alpha, time) }
    // The shadow the peeled part throws on what shows under it.
    val under = cut(corners, { x, y -> side(x, y) })
    clipped(canvas, transition, under) {
        shade(canvas, transition, fx, fy, fx + nx * roll, fy + ny * roll, 0x55000000, 0)
    }
    // The page's back: the part past the fold mirrored over it, as far as it rolls.
    val mirror =
        Matrix().apply {
            setValues(
                floatArrayOf(1 - 2 * nx * nx, -2 * nx * ny, 0f, -2 * nx * ny, 1 - 2 * ny * ny, 0f, 0f, 0f, 1f),
            )
            preTranslate(-fx, -fy)
            postTranslate(fx, fy)
        }
    // Within the roll of the fold, and inside the page's mirrored outline.
    val mirrored = { x: Float, y: Float -> floatArrayOf(x, y).also { mirror.mapPoints(it) } }
    var back = cut(flat, { x, y -> side(x, y) + roll })
    back = cut(back, { x, y -> mirrored(x, y)[0] })
    back = cut(back, { x, y -> w - mirrored(x, y)[0] })
    back = cut(back, { x, y -> mirrored(x, y)[1] })
    back = cut(back, { x, y -> h - mirrored(x, y)[1] })
    if (back.size < 3) return
    clipped(canvas, transition, back) {
        inOwnPoints(canvas, transition) {
            canvas.drawRect(
                0f,
                0f,
                w,
                h,
                Paint().apply {
                    color = 0xFFEDEDED.toInt()
                    this.alpha =
                        (alpha * 255).toInt()
                },
            )
        }
        inLayer(canvas, transition, mirror) { draw(canvas, page, alpha * 0.25f, time) }
        shade(canvas, transition, fx, fy, fx - nx * roll, fy - ny * roll, 0x40000000, 0x10FFFFFF)
    }
}

/** A gradient across the layer from (x0, y0) to (x1, y1), in its own points. */
internal fun IosPicturesView.shade(
    canvas: Canvas,
    transition: Transition,
    x0: Float,
    y0: Float,
    x1: Float,
    y1: Float,
    from: Int,
    to: Int,
) {
    val shader = LinearGradient(x0, y0, x1, y1, from, to, Shader.TileMode.CLAMP)
    inOwnPoints(canvas, transition) {
        canvas.drawRect(
            0f,
            0f,
            transition.look.width,
            transition.look.height,
            Paint().apply { this.shader = shader },
        )
    }
}

/** Draws in the layer's own points ((0, 0) to its size). */
internal inline fun IosPicturesView.inOwnPoints(
    canvas: Canvas,
    transition: Transition,
    drawing: () -> Unit,
) {
    canvas.save()
    canvas.concat(transition.place)
    drawing()
    canvas.restore()
}

/** Draws cut to `shape` (the layer's own points). */
internal inline fun IosPicturesView.clipped(
    canvas: Canvas,
    transition: Transition,
    shape: List<Pair<Float, Float>>,
    drawing: () -> Unit,
) {
    if (shape.size < 3) return
    canvas.save()
    canvas.concat(transition.place)
    canvas.clipPath(path(shape))
    val back = Matrix()
    transition.place.invert(back)
    canvas.concat(back)
    drawing()
    canvas.restore()
}

internal fun IosPicturesView.path(shape: List<Pair<Float, Float>>) =
    Path().apply {
        shape.forEachIndexed { i, (x, y) -> if (i == 0) moveTo(x, y) else lineTo(x, y) }
        close()
    }

/** The part of a convex polygon where `inside` is 0 or more (one Sutherland-Hodgman step). */
internal fun IosPicturesView.cut(
    shape: List<Pair<Float, Float>>,
    inside: (Float, Float) -> Float,
): List<Pair<Float, Float>> {
    val out = ArrayList<Pair<Float, Float>>()
    for (i in shape.indices) {
        val (ax, ay) = shape[i]
        val (bx, by) = shape[(i + 1) % shape.size]
        val (da, db) = inside(ax, ay) to inside(bx, by)
        if (da >= 0) out.add(ax to ay)
        if (da >= 0 != db >= 0) {
            val along = da / (da - db)
            out.add(ax + (bx - ax) * along to ay + (by - ay) * along)
        }
    }
    return out
}
