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
    private var number = 0L
    private var job: PrintJob? = null
    private var pages: Pages? = null

    /** `text` and `value` are the job's name and whether it lies on its side, or its file and number of pages. */
    fun step(
        step: Int,
        number: Long,
        text: String,
        value: Int,
    ) = when (step) {
        SHOW -> show(number, text, value != 0)
        PAGES -> ready(number, text, value)
        else -> close(number)
    }

    private fun show(
        number: Long,
        name: String,
        onItsSide: Boolean,
    ) {
        this.number = number
        val portrait = PrintAttributes.MediaSize.UNKNOWN_PORTRAIT
        val side = if (onItsSide) PrintAttributes.MediaSize.UNKNOWN_LANDSCAPE else portrait
        val wishes = PrintAttributes.Builder().setMediaSize(side).build()
        val manager = activity.getSystemService(Context.PRINT_SERVICE) as? PrintManager
        val document = Pages(name)
        pages = document
        job = runCatching { manager?.print(name, document, wishes) }.getOrNull()
        if (job == null) end(FAILED)
    }

    /** The pages the game laid out for the paper it was last told of. */
    private fun ready(
        number: Long,
        path: String,
        count: Int,
    ) {
        if (number == this.number) pages?.ready(File(path), count)
    }

    private fun close(number: Long) {
        if (number == this.number) job?.cancel()
    }

    private fun end(how: Int) {
        val ended = number
        if (ended == 0L) return
        number = 0
        job = null
        pages?.forget()
        pages = null
        nativeEnded(ended, how)
    }

    /** The paper's width and height, then its margins from the left, top, right and bottom, in points. */
    private external fun nativeLayOut(
        number: Long,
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
            waiting = answer
            cancel.setOnCancelListener {
                if (waiting === answer) waiting = null
                answer.onLayoutCancelled()
            }
            val edges = now.minMargins ?: PrintAttributes.Margins.NO_MARGINS
            val margins = intArrayOf(edges.leftMils, edges.topMils, edges.rightMils, edges.bottomMils)
            val mils = intArrayOf(size.widthMils, size.heightMils, *margins)
            nativeLayOut(number, FloatArray(mils.size) { mils[it] * POINTS_PER_MIL })
        }

        fun ready(
            made: File,
            count: Int,
        ) {
            val answer = waiting ?: return
            waiting = null
            if (count == 0) {
                answer.onLayoutFailed(null)
                return
            }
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
            val done = job
            end(
                when {
                    done == null || done.isFailed -> FAILED
                    done.isCancelled || done.info.state == PrintJobInfo.STATE_CREATED -> CANCELLED
                    else -> PRINTED
                },
            )
        }

        fun forget() {
            file?.delete()
        }
    }
}
