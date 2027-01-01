// The video an iPhone game shows over itself: one at a time, black around it, from a file.
//
// Used by IosGameActivity, whose methods the game calls on any thread; everything here runs on the
// screen's own thread. Uses Android's VideoView, IosVideoTiming (clock, seeks, loudness) and
// IosAudioSession. Main parts, in order: what the game hears, play, hold, seek, leaving and coming
// back, and closing.
package dev.braxten.gamebridge

import android.app.Activity
import android.graphics.Color
import android.view.Gravity
import android.view.SurfaceHolder
import android.widget.FrameLayout
import android.widget.VideoView

/** Each video has the game's own number (token); calls about another one than is on screen do nothing. */
internal class IosVideo(
    private val activity: Activity,
    private val audio: IosAudioSession,
    private val root: FrameLayout,
    private val shown: () -> Unit,
    private val news: News,
) {
    /** What the game hears of its video; each call starts with the video's number. */
    class News(
        val prepared: (Long) -> Unit,
        /** Its place in microseconds, the phone's time for it, and its speed. */
        val clock: (Long, Long, Long, Float) -> Unit,
        /** The seek's number, and whether it got there. */
        val seekFinished: (Long, Long, Boolean) -> Unit,
        /** Whether it failed. */
        val ended: (Long, Boolean) -> Unit,
    )

    private class Showing(
        val token: Long,
        val frame: FrameLayout,
        val player: VideoView,
        val timing: IosVideoTiming,
    )

    private var showing: Showing? = null
    private var newestToken = 0L

    /** The game asked to hold the video (it is paused until the game resumes it). */
    private var held = false

    /** Where the video was when the player left (ms), or -1. */
    private var leftAt = -1

    /** True only after Android actually destroyed the video surface while leaving. */
    private var surfaceWasLost = false

    private fun current(token: Long) = showing?.takeIf { it.token == token }

    fun play(
        path: String,
        token: Long,
        milliseconds: Long,
    ) {
        if (token <= newestToken) return
        newestToken = token
        close()
        // Touches pass through to the activity, so the game can skip it.
        val frame = FrameLayout(activity)
        frame.setBackgroundColor(Color.BLACK)
        val player = VideoView(activity)
        player.setZOrderMediaOverlay(true)
        val timing =
            IosVideoTiming(
                milliseconds,
                { news.prepared(token) },
                { micros, host, rate -> news.clock(token, micros, host, rate) },
                { number, finished -> news.seekFinished(token, number, finished) },
            )
        player.holder.addCallback(
            object : SurfaceHolder.Callback {
                override fun surfaceCreated(holder: SurfaceHolder) = Unit

                override fun surfaceChanged(
                    holder: SurfaceHolder,
                    format: Int,
                    width: Int,
                    height: Int,
                ) = Unit

                override fun surfaceDestroyed(holder: SurfaceHolder) {
                    if (current(token) != null) {
                        surfaceWasLost = true
                        if (leftAt < 0) {
                            leftAt = runCatching { player.currentPosition }.getOrDefault(-1)
                        }
                        timing.surfaceLost()
                    }
                }
            },
        )
        player.setOnPreparedListener { media ->
            if (current(token) != null) {
                timing.prepared(media, held)
                timing.mute(audio.interrupted)
            }
        }
        player.setOnCompletionListener {
            if (current(token) != null) {
                timing.snapshot(false)
                news.ended(token, false)
                close()
            }
        }
        player.setOnErrorListener { _, _, _ ->
            if (current(token) != null) {
                news.ended(token, true)
                close()
            }
            true
        }
        val whole = FrameLayout.LayoutParams.MATCH_PARENT
        frame.addView(player, FrameLayout.LayoutParams(whole, whole, Gravity.CENTER))
        root.addView(frame)
        shown()
        showing = Showing(token, frame, player, timing)
        audio.openMovie(player)
        player.setVideoPath(path)
        if (milliseconds == 0L) player.start()
    }

    fun hold(
        token: Long,
        hold: Boolean,
    ) {
        val video = current(token) ?: return
        held = hold
        if (hold) {
            video.player.pause()
        } else {
            audio.regainFocus()
            video.timing.mute(audio.interrupted)
            video.player.start()
        }
        video.timing.snapshot(!hold)
    }

    fun seek(
        token: Long,
        number: Long,
        milliseconds: Long,
    ) {
        val video = current(token) ?: return news.seekFinished(token, number, false)
        video.timing.seek(number, milliseconds)
    }

    fun loudness(
        token: Long,
        volume: Float,
    ) {
        current(token)?.timing?.loudness(volume)
    }

    /** A call has the sound, or gave it back. */
    fun mute(muted: Boolean) {
        showing?.timing?.mute(muted)
    }

    /**
     * Android's video player lets go of its video while the app is away and, back again, loads it
     * paused at the start; so its place is kept, and it goes on from there unless the game holds it.
     */
    fun leave() {
        val video = showing ?: return
        leftAt = runCatching { video.player.currentPosition }.getOrDefault(leftAt)
        video.timing.snapshot(false)
    }

    fun comeBack() {
        val video = showing ?: return
        audio.regainFocus()
        video.timing.mute(audio.interrupted)
        if (surfaceWasLost && leftAt > 0) video.timing.restorePosition(leftAt.toLong())
        surfaceWasLost = false
        leftAt = -1
        if (!held) {
            video.player.start()
            video.timing.snapshot(true)
        }
    }

    fun stop(token: Long) {
        if (current(token) != null) close()
    }

    fun close() {
        val video = showing ?: return
        showing = null
        video.timing.close()
        video.player.stopPlayback()
        audio.closeMovie()
        root.removeView(video.frame)
        held = false
        leftAt = -1
        surfaceWasLost = false
    }
}

/** The game's side of `IosVideo.News` (ios/src/loader/android_video.rs). */
internal object IosVideoNatives {
    external fun ended(
        token: Long,
        failed: Boolean,
    )

    external fun prepared(token: Long)

    external fun seekFinished(
        token: Long,
        number: Long,
        finished: Boolean,
    )

    external fun clock(
        token: Long,
        micros: Long,
        host: Long,
        rate: Float,
    )
}
