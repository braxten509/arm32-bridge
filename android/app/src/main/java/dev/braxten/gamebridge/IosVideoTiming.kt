// Tells an iPhone game where its video is, and seeks in it one place after another.
//
// Used by IosGameActivity for the video over the game. Uses Android's MediaPlayer. Main parts, in
// order: a prepared player, `snapshot` (the clock), `seek`, how loud it is, and closing.
package dev.braxten.gamebridge

import android.media.MediaPlayer

internal class IosVideoTiming(
    start: Long,
    private val ready: () -> Unit,
    private val clock: (Long, Long, Float) -> Unit,
    private val finished: (Long, Boolean) -> Unit,
) {
    private data class Seek(
        val number: Long,
        val milliseconds: Long,
    )

    private var player: MediaPlayer? = null
    private var pending = start.takeIf { it > 0 }?.let { Seek(0, it) }
    private var seeking: Seek? = null
    private var silenced = false
    private var volume = 1f

    fun prepared(
        media: MediaPlayer,
        held: Boolean,
    ) {
        val abandoned = seeking
        seeking = null
        if (abandoned != null && abandoned.number != 0L) finished(abandoned.number, false)
        player = media
        applyVolume()
        media.setOnMediaTimeDiscontinuityListener { current, stamp ->
            if (player === current && seeking == null && stamp.anchorMediaTimeUs >= 0) {
                clock(stamp.anchorMediaTimeUs, stamp.anchorSystemNanoTime, stamp.mediaClockRate)
            }
        }
        media.setOnSeekCompleteListener { current ->
            if (player !== current) return@setOnSeekCompleteListener
            val done = seeking
            seeking = null
            if (done != null && done.number != 0L) finished(done.number, pending == null)
            snapshot(current.isPlaying)
            sendSeek()
        }
        if (!held && pending != null) media.start()
        snapshot(media.isPlaying)
        sendSeek()
        ready()
    }

    fun snapshot(playing: Boolean) {
        val media = player ?: return
        val position = runCatching { media.currentPosition }.getOrNull() ?: return
        clock(position.toLong() * 1000, System.nanoTime(), if (playing && seeking == null) 1f else 0f)
    }

    fun seek(
        number: Long,
        milliseconds: Long,
    ) {
        pending?.takeIf { it.number != 0L }?.let { finished(it.number, false) }
        pending = Seek(number, milliseconds)
        sendSeek()
    }

    /** Restores the position saved before leaving, unless the game already queued a newer seek. */
    fun restorePosition(milliseconds: Long) {
        if (milliseconds <= 0L || pending != null) return
        pending = Seek(0L, milliseconds)
        sendSeek()
    }

    /**
     * Detaches the released MediaPlayer when its surface goes away and settles any interrupted seek
     * with `finished = false` so the game's completion block is called once instead of hanging.
     */
    fun surfaceLost() {
        player = null
        val interruptedSeek = seeking
        val interruptedPending = pending
        seeking = null
        pending = null
        if (interruptedSeek != null && interruptedSeek.number != 0L) finished(interruptedSeek.number, false)
        if (interruptedPending != null && interruptedPending.number != 0L) finished(interruptedPending.number, false)
    }

    private fun sendSeek() {
        val media = player ?: return
        if (seeking != null) return
        val next = pending ?: return
        pending = null
        seeking = next
        snapshot(false)
        try {
            media.seekTo(next.milliseconds, MediaPlayer.SEEK_CLOSEST)
        } catch (_: IllegalStateException) {
            seeking = null
            if (next.number != 0L) finished(next.number, false)
        }
    }

    /** A call or another app has the sound. */
    fun mute(muted: Boolean) {
        silenced = muted
        applyVolume()
    }

    /** How loud the game wants its video, 0 to 1. */
    fun loudness(wanted: Float) {
        volume = wanted
        applyVolume()
    }

    private fun applyVolume() {
        val now = if (silenced) 0f else volume
        player?.setVolume(now, now)
    }

    fun close() {
        val cutSeeking = seeking
        val cutPending = pending
        player = null
        pending = null
        seeking = null
        if (cutSeeking != null && cutSeeking.number != 0L) finished(cutSeeking.number, false)
        if (cutPending != null && cutPending.number != 0L) finished(cutPending.number, false)
    }
}
