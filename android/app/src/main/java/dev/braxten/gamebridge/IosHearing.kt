// The phone's speech recognition for an iPhone game, as the phone service "hearing".
//
// Used by IosPhoneServices.kt (the game's commands). The game's side is ios/src/apple/audio/speech, which
// sends the sound to be recognized: nothing is recorded here. Only Android's on-device recognizer is ever
// made, so that nothing that is said leaves the phone; a phone without one doesn't offer the service.
//
// Main parts: whether the phone can, the commands and the installed languages, one recognition with its pipe
// of sound, and what the recognizer tells.

package dev.braxten.gamebridge

import android.Manifest
import android.content.Context
import android.content.Intent
import android.media.AudioFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.speech.RecognitionListener
import android.speech.RecognitionPart
import android.speech.RecognitionSupport
import android.speech.RecognitionSupportCallback
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import java.io.IOException
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** How long the game waits for the recognizer to name its languages. */
private const val LANGUAGES_WAIT_SECONDS = 4L

/** The sound the game's side sends: one channel of 16 bits. */
private const val SOUND_RATE = 16_000

/** Stands between alternatives and between words; and between what is known of a word. */
private const val BETWEEN_PARTS = "\u001e"
private const val BETWEEN_FIELDS = "\u001d"

/** Bytes of sound that may wait for the recognizer to read them: about two minutes. */
private const val MOST_WAITING_BYTES = 4_000_000

/** One recognition: its recognizer and the pipe the sound goes through. */
private class Recognition(
    val job: Long,
    val recognizer: SpeechRecognizer,
    val heard: ParcelFileDescriptor,
    fed: ParcelFileDescriptor,
) {
    /** Writes wait for the recognizer to read, so they have a thread of their own. */
    private val writer = Executors.newSingleThreadExecutor()
    private val waiting = AtomicInteger()
    private val sound = ParcelFileDescriptor.AutoCloseOutputStream(fed)

    /** What earlier stretches of speech were heard as. */
    val said = StringBuilder()
    val words = mutableListOf<String>()

    /**
     * Passes sound on. `taken` runs once the recognizer's pipe has it; `broken` when the pipe takes no more
     * or too much waits for it.
     */
    fun feed(
        bytes: ByteArray,
        taken: () -> Unit,
        broken: () -> Unit,
    ) {
        if (writer.isShutdown) return
        if (waiting.addAndGet(bytes.size) > MOST_WAITING_BYTES) {
            broken()
            return
        }
        writer.execute {
            val written = runCatching { sound.write(bytes) }.isSuccess
            waiting.addAndGet(-bytes.size)
            if (written) taken() else broken()
        }
    }

    /** No more sound comes; `done` runs once all of it is on its way. */
    fun end(done: () -> Unit) {
        if (writer.isShutdown) return
        writer.execute {
            runCatching { sound.close() }
            done()
        }
        writer.shutdown()
    }

    fun close() {
        // A write that waits for a reader ends when the pipe does.
        runCatching { heard.close() }
        writer.shutdownNow()
        runCatching { sound.close() }
        recognizer.destroy()
    }
}

internal class IosHearing(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "hearing"
    override val permissions = listOf(Manifest.permission.RECORD_AUDIO)
    override val open = setOf("locales", "cancel", "end")

    private val main = Handler(Looper.getMainLooper())
    private var current: Recognition? = null

    /** "listen": number, language, partial, punctuation, hints. "audio", "end" and "cancel": number. */
    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        val job = words.firstOrNull()?.toLongOrNull() ?: return
        val now = current?.takeIf { it.job == job }
        when (command) {
            "listen" -> if (words.size >= LISTEN_WORDS) listen(job, words)
            "audio" -> if (now != null && bytes != null) feed(now, bytes)
            "end" -> now?.end { main.post { if (current === now) screen.news(name, 0, "read", numbered(now)) } }
            "cancel" -> if (now != null) close()
        }
    }

    /** "locales": the languages installed for recognition on the phone, one a line. */
    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        if (command != "locales") return null
        val answered = CountDownLatch(1)
        var found = emptyList<String>()
        main.post {
            val recognizer = SpeechRecognizer.createOnDeviceSpeechRecognizer(screen.activity)

            fun done(languages: List<String>) {
                found = languages
                recognizer.destroy()
                answered.countDown()
            }
            recognizer.checkRecognitionSupport(
                Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH),
                screen.activity.mainExecutor,
                object : RecognitionSupportCallback {
                    override fun onSupportResult(recognitionSupport: RecognitionSupport) {
                        done(recognitionSupport.installedOnDeviceLanguages)
                    }

                    // A recognizer that cannot say still hears the phone's own language.
                    override fun onError(error: Int) {
                        done(listOf(Locale.getDefault().toLanguageTag()))
                    }
                },
            )
        }
        runCatching { answered.await(LANGUAGES_WAIT_SECONDS, TimeUnit.SECONDS) }
        return found.joinToString("\n")
    }

    override fun stop() = close()

    private fun close() {
        current?.close()
        current = null
    }

    private fun numbered(recognition: Recognition) = listOf(recognition.job.toString())

    private fun feed(
        recognition: Recognition,
        bytes: ByteArray,
    ) = recognition.feed(
        bytes,
        taken = { screen.news(name, 0, "taken", numbered(recognition)) },
        broken = {
            main.post {
                if (current === recognition) {
                    failed(recognition.job, "stopped")
                    close()
                }
            }
        },
    )

    private fun failed(
        job: Long,
        why: String,
    ) = screen.news(name, 0, "error", listOf(job.toString(), why))

    private fun listen(
        job: Long,
        words: List<String>,
    ) {
        // As on an iPhone, one recognition at a time: the one before ends.
        current?.let {
            failed(it.job, "stopped")
            close()
        }
        val (heard, fed) =
            try {
                ParcelFileDescriptor.createPipe()
            } catch (_: IOException) {
                failed(job, "stopped")
                return
            }
        val recognizer = SpeechRecognizer.createOnDeviceSpeechRecognizer(screen.activity)
        val recognition = Recognition(job, recognizer, heard, fed)
        current = recognition
        recognizer.setRecognitionListener(listener(recognition))
        val intent =
            Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE, words[1])
                .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, words[2] == "1")
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE, heard)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_CHANNEL_COUNT, 1)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_SAMPLING_RATE, SOUND_RATE)
                // Goes on through silences until the sound ends.
                .putExtra(RecognizerIntent.EXTRA_SEGMENTED_SESSION, RecognizerIntent.EXTRA_AUDIO_SOURCE)
        if (words[3] == "1") {
            intent.putExtra(RecognizerIntent.EXTRA_ENABLE_FORMATTING, RecognizerIntent.FORMATTING_OPTIMIZE_QUALITY)
        }
        val hints = words[4].split(BETWEEN_PARTS).filter { it.isNotEmpty() }
        if (hints.isNotEmpty()) {
            intent.putStringArrayListExtra(RecognizerIntent.EXTRA_BIASING_STRINGS, ArrayList(hints))
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            intent.putExtra(RecognizerIntent.EXTRA_REQUEST_WORD_TIMING, true)
        }
        recognizer.startListening(intent)
    }

    /** The words of a result with when they were said, as far as the recognizer tells. */
    private fun timed(results: Bundle): List<String> {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return emptyList()
        val parts = results.getParcelableArrayList(SpeechRecognizer.RECOGNITION_PARTS, RecognitionPart::class.java)
        return parts.orEmpty().map { part ->
            val word = part.formattedText ?: part.rawText
            val sureness = part.confidenceLevel.toDouble() / RecognitionPart.CONFIDENCE_LEVEL_HIGH
            listOf(word, part.timestampMillis, sureness).joinToString(BETWEEN_FIELDS)
        }
    }

    private fun texts(results: Bundle): List<String> =
        results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION).orEmpty()

    private fun joined(
        before: CharSequence,
        text: String,
    ) = if (before.isEmpty() || text.isEmpty()) "$before$text" else "$before $text"

    private fun listener(recognition: Recognition) =
        object : RecognitionListener {
            private val isCurrent get() = current === recognition

            private fun finish(results: Bundle?) {
                if (!isCurrent) return
                val alternatives = results?.let(::texts).orEmpty()
                val best = joined(recognition.said, alternatives.firstOrNull().orEmpty())
                if (results != null) recognition.words.addAll(timed(results))
                if (best.isEmpty()) {
                    failed(recognition.job, "silence")
                } else {
                    // Other readings are only of use when they are of the whole.
                    val others = if (recognition.said.isEmpty()) alternatives.drop(1) else emptyList()
                    val words = numbered(recognition) + best + others.joinToString(BETWEEN_PARTS)
                    screen.news(name, 0, "final", words + recognition.words.joinToString(BETWEEN_PARTS))
                }
                close()
            }

            override fun onReadyForSpeech(params: Bundle?) {}

            override fun onBeginningOfSpeech() {
                if (isCurrent) screen.news(name, 0, "detected", numbered(recognition))
            }

            override fun onRmsChanged(loudness: Float) {}

            override fun onBufferReceived(buffer: ByteArray?) {}

            override fun onEndOfSpeech() {}

            override fun onPartialResults(partialResults: Bundle) {
                val text = texts(partialResults).firstOrNull().orEmpty()
                if (isCurrent && text.isNotEmpty()) {
                    screen.news(name, 0, "partial", numbered(recognition) + joined(recognition.said, text))
                }
            }

            override fun onSegmentResults(segmentResults: Bundle) {
                if (!isCurrent) return
                val text = texts(segmentResults).firstOrNull().orEmpty()
                recognition.said.append(if (recognition.said.isEmpty() || text.isEmpty()) text else " $text")
                recognition.words.addAll(timed(segmentResults))
                screen.news(name, 0, "partial", numbered(recognition) + recognition.said.toString())
            }

            override fun onEndOfSegmentedSession() = finish(null)

            override fun onResults(results: Bundle) = finish(results)

            override fun onError(error: Int) {
                if (!isCurrent) return
                // What was heard before the trouble still is the result.
                if (recognition.said.isNotEmpty()) {
                    finish(null)
                    return
                }
                val why =
                    when (error) {
                        SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "silence"

                        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "denied"

                        SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED,
                        SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE,
                        -> "unavailable"

                        else -> "stopped"
                    }
                failed(recognition.job, why)
                close()
            }

            override fun onEvent(
                eventType: Int,
                params: Bundle?,
            ) {}
        }

    companion object {
        private const val LISTEN_WORDS = 5

        /** Whether the phone recognizes speech by itself, without sending it anywhere. */
        fun isThere(context: Context) = SpeechRecognizer.isOnDeviceRecognitionAvailable(context)
    }
}
