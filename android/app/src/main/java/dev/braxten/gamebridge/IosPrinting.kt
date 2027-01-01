// Prints what an iPhone game gives, through Android's own print screen.
//
// Used by IosGameActivity, whose methods the game calls on any thread; everything here runs on the screen's own
// thread. Uses Android's PrintManager. The game lays its pages out anew for each paper the person picks, into a
// PDF file that is handed on from here.
//
// Main parts, in order: the steps the game asks for, showing, pages coming in, the end, and the document for
// Android.

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Context
import android.os.Bundle
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.print.PageRange
import android.print.PrintAttributes
import android.print.PrintDocumentAdapter
import android.print.PrintDocumentInfo
import android.print.PrintJob
import android.print.PrintJobInfo
import android.print.PrintManager
import java.io.File
import java.io.IOException

private const val POINTS_PER_MIL = 72f / 1000f

/** The steps a game asks for: the print screen, its pages, and closing it. */
private const val SHOW = 0
private const val PAGES = 1

private const val PRINTED = 0
private const val CANCELLED = 1
private const val FAILED = 2

internal class IosPrinting(
    private val activity: Activity,
) {
    /** `text` and `value` are the job's name and whether it lies on its side, or its file and number of pages. */
    fun step(
        step: Int,
        number: Long,
        layout: Long,
        text: String,
        value: Int,
    ) = when (step) {
        SHOW -> show(number, text, value != 0)
        PAGES -> ready(number, layout, text, value)
        else -> close(number)
    }

    private fun show(
        number: Long,
        name: String,
        onItsSide: Boolean,
    ) {
        activeNumber = number
        val portrait = PrintAttributes.MediaSize.UNKNOWN_PORTRAIT
        val side = if (onItsSide) PrintAttributes.MediaSize.UNKNOWN_LANDSCAPE else portrait
        val wishes = PrintAttributes.Builder().setMediaSize(side).build()
        val manager = activity.getSystemService(Context.PRINT_SERVICE) as? PrintManager
        val document = Pages(name)
        activePages = document
        activeJob = runCatching { manager?.print(name, document, wishes) }.getOrNull()
        if (activeJob == null) end(FAILED)
    }

    /** The pages the game laid out for a specific layout request. */
    private fun ready(
        number: Long,
        layout: Long,
        path: String,
        count: Int,
    ) {
        val current = activePages
        if (number != activeNumber || current == null) {
            if (path.isNotEmpty()) File(path).delete()
            return
        }
        current.ready(layout, if (path.isNotEmpty()) File(path) else null, count)
    }

    private fun close(number: Long) {
        if (number == activeNumber) activeJob?.cancel()
    }

    private fun end(how: Int) {
        val ended = activeNumber
        if (ended == 0L) return
        activeNumber = 0
        activeJob = null
        activePages?.forget()
        activePages = null
        nativeEnded(ended, how)
    }

    /** The paper's width and height, then its margins from the left, top, right and bottom, in points. */
    private external fun nativeLayOut(
        number: Long,
        layout: Long,
        sizes: FloatArray,
    )

    /** 0 printed, 1 given up by the person, 2 failed. */
    private external fun nativeEnded(
        number: Long,
        how: Int,
    )

    /** The document Android asks for its pages. */
    private inner class Pages(
        private val name: String,
    ) : PrintDocumentAdapter() {
        private var file: File? = null
        private val created = mutableListOf<File>()
        private var nextLayout = 0L
        private var activeLayout = 0L
        private var waiting: LayoutResultCallback? = null

        override fun onLayout(
            before: PrintAttributes?,
            now: PrintAttributes,
            cancel: CancellationSignal,
            answer: LayoutResultCallback,
            extras: Bundle?,
        ) {
            val size = now.mediaSize
            if (size == null) {
                answer.onLayoutFailed(null)
                return
            }
            nextLayout += 1L
            val layoutId = nextLayout
            activeLayout = layoutId
            waiting = answer
            cancel.setOnCancelListener {
                if (activeLayout == layoutId) {
                    activeLayout = 0L
                    waiting = null
                }
                answer.onLayoutCancelled()
            }
            val edges = now.minMargins ?: PrintAttributes.Margins.NO_MARGINS
            val margins = intArrayOf(edges.leftMils, edges.topMils, edges.rightMils, edges.bottomMils)
            val mils = intArrayOf(size.widthMils, size.heightMils, *margins)
            nativeLayOut(activeNumber, layoutId, FloatArray(mils.size) { mils[it] * POINTS_PER_MIL })
        }

        fun ready(
            layout: Long,
            made: File?,
            count: Int,
        ) {
            val answer = waiting
            if (layout != activeLayout || answer == null) {
                made?.delete()
                return
            }
            activeLayout = 0L
            waiting = null
            if (count == 0 || made == null) {
                made?.delete()
                answer.onLayoutFailed(null)
                return
            }
            created.add(made)
            file = made
            val about =
                PrintDocumentInfo
                    .Builder(name)
                    .setContentType(PrintDocumentInfo.CONTENT_TYPE_DOCUMENT)
                    .setPageCount(count)
                    .build()
            answer.onLayoutFinished(about, true)
        }

        override fun onWrite(
            wanted: Array<out PageRange>,
            into: ParcelFileDescriptor,
            cancel: CancellationSignal,
            answer: WriteResultCallback,
        ) {
            val made = file
            try {
                if (made == null) throw IOException("no pages yet")
                ParcelFileDescriptor.AutoCloseOutputStream(into).use { out ->
                    made.inputStream().use { it.copyTo(out) }
                }
                answer.onWriteFinished(arrayOf(PageRange.ALL_PAGES))
            } catch (_: IOException) {
                answer.onWriteFailed(null)
            }
        }

        override fun onFinish() {
            val done = activeJob
            end(
                when {
                    done == null || done.isFailed -> FAILED
                    done.isCancelled || done.info.state == PrintJobInfo.STATE_CREATED -> CANCELLED
                    else -> PRINTED
                },
            )
        }

        fun forget() {
            file = null
            created.forEach { it.delete() }
            created.clear()
        }
    }

    private companion object {
        /** Active print job state shared across activity rebuilds in the game process. */
        var activeNumber = 0L
        var activeJob: PrintJob? = null
        var activePages: Pages? = null
    }
}
