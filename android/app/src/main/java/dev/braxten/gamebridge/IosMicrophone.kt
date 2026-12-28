// The phone's microphone for an iPhone game, as the phone service "microphone".
//
// Used by IosPhoneServices.kt (the game's commands). The game's side is ios/src/apple/audio/microphone, which
// hears the sound through ios/src/loader/android_microphone.rs. Android's AudioRecord reads on a thread of its
// own straight into native memory.
//
// Main parts: the natives, the service's commands and the screen's life, and the recording thread.

package dev.braxten.gamebridge

import android.Manifest
import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.AudioTimestamp
import android.media.MediaRecorder
import android.os.Process
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.concurrent.thread

/** The game's side of the microphone (ios/src/loader/android_microphone.rs). */
internal object IosMicrophoneNatives {
    /** [frames] frames of 16 bits, one channel, 48 kHz at the start of [buffer]. */
    external fun heard(
        buffer: ByteBuffer,
        frames: Int,
    )

    /** How long ago the microphone heard what was just read. */
    external fun delay(nanos: Long)

    external fun running(running: Boolean)

    external fun away(away: Boolean)
}

internal class IosMicrophone : PhoneService {
    override val name = "microphone"
    override val permissions = listOf(Manifest.permission.RECORD_AUDIO)
    override val open = setOf("stop")

    /** What the game wants: the source to record from, or null while nothing is to be recorded. */
    private var source: Int? = null

    /** The game may go on listening while the player is elsewhere. */
    private var inBackground = false
    private var recording: Recording? = null

    /** The number of the newest wish heard. */
    private var newest = 0L

    /** The player is elsewhere; true until the screen first comes to the front. */
    private var paused = true

    /** The game was told that the player left. */
    private var away = false

    /** Words: the wish's number, and for "start" whether to clean for talking and to go on in the background. */
    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        // An older wish that arrives late changes nothing.
        val number = words.firstOrNull()?.toLongOrNull() ?: return
        if (number <= newest) return
        newest = number
        stopRecording()
        source = null
        if (command != "start") return
        inBackground = words.getOrNull(2) == "1"
        source =
            if (words.getOrNull(1) == "1") {
                MediaRecorder.AudioSource.VOICE_COMMUNICATION
            } else {
                MediaRecorder.AudioSource.MIC
            }
        // While the screen is paused the wish is kept for when it comes back.
        if (paused && !inBackground) leave() else startRecording()
    }

    override fun pause() {
        paused = true
        if (source == null || inBackground) return
        stopRecording()
        leave()
    }

    override fun resume() {
        paused = false
        if (away) {
            away = false
            IosMicrophoneNatives.away(false)
        }
        if (source != null && recording == null) startRecording()
    }

    override fun stop() {
        stopRecording()
        source = null
    }

    private fun leave() {
        away = true
        IosMicrophoneNatives.away(true)
    }

    private fun startRecording() {
        val from = source ?: return
        recording = Recording.open(from)
        if (recording == null) IosMicrophoneNatives.running(false)
    }

    private fun stopRecording() {
        recording?.end()
        recording = null
    }

    /** One run of Android's recorder and the thread that reads it. */
    private class Recording(
        private val recorder: AudioRecord,
    ) {
        @Volatile
        private var ended = false

        private val reader =
            thread(name = "ios-microphone-read") {
                Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
                read()
            }

        private fun read() {
            val buffer = ByteBuffer.allocateDirect(CHUNK_FRAMES * FRAME_BYTES).order(ByteOrder.nativeOrder())
            IosMicrophoneNatives.running(true)
            val stamp = AudioTimestamp()
            var frames = 0L
            var reads = 0
            while (!ended) {
                buffer.clear()
                val got = recorder.read(buffer, buffer.capacity(), AudioRecord.READ_BLOCKING)
                if (got <= 0) break
                frames += got / FRAME_BYTES
                if (reads++ % READS_PER_DELAY == 0) tellDelay(stamp, frames)
                IosMicrophoneNatives.heard(buffer, got / FRAME_BYTES)
            }
            if (!ended) IosMicrophoneNatives.running(false)
        }

        /** Tells the game's side how old the newest of the [frames] read so far is. */
        private fun tellDelay(
            stamp: AudioTimestamp,
            frames: Long,
        ) {
            if (recorder.getTimestamp(stamp, AudioTimestamp.TIMEBASE_MONOTONIC) != AudioRecord.SUCCESS) return
            val heardAt = stamp.nanoTime + (frames - stamp.framePosition) * NANOS_PER_SECOND / RATE
            IosMicrophoneNatives.delay(System.nanoTime() - heardAt)
        }

        fun end() {
            ended = true
            // Lets a read that is under way come back.
            runCatching { recorder.stop() }
            reader.join(MOST_WAIT_MILLIS)
            recorder.release()
        }

        companion object {
            private const val RATE = 48_000
            private const val CHUNK_FRAMES = 480
            private const val FRAME_BYTES = 2
            private const val MOST_WAIT_MILLIS = 500L
            private const val READS_PER_DELAY = 10
            private const val NANOS_PER_SECOND = 1_000_000_000L

            /** Null when Android won't record: no permission, or the microphone is taken. */
            @SuppressLint("MissingPermission")
            fun open(source: Int): Recording? {
                val smallest =
                    AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
                if (smallest <= 0) return null
                val recorder =
                    try {
                        AudioRecord(
                            source,
                            RATE,
                            AudioFormat.CHANNEL_IN_MONO,
                            AudioFormat.ENCODING_PCM_16BIT,
                            maxOf(smallest, CHUNK_FRAMES * FRAME_BYTES * 4),
                        )
                    } catch (_: SecurityException) {
                        return null
                    } catch (_: IllegalArgumentException) {
                        return null
                    }
                if (recorder.state == AudioRecord.STATE_INITIALIZED) {
                    runCatching { recorder.startRecording() }
                }
                if (recorder.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                    recorder.release()
                    return null
                }
                return Recording(recorder)
            }
        }
    }
}
