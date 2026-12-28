// The phone's text to speech for an iPhone game, as the phone service "voice".
//
// Used by IosPhoneServices.kt (the game's commands). The game's side is ios/src/apple/audio/speaking, which
// plays the sound itself: nothing is spoken by Android, its synthesizer only makes the sound, which goes to
// the game with the frame each word starts at. Android's TextToSpeech is started at the first use, and only
// voices that need no network are used, so that no text leaves the phone.
//
// Main parts: a text to make, the commands and the list of voices, one text made after another, what the
// synthesizer tells, and pronunciation given in IPA.

package dev.braxten.gamebridge

import android.media.AudioFormat
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.speech.tts.Voice
import java.io.File
import java.io.IOException
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** How long the game waits for the synthesizer to start before it is told there are no voices. */
private const val START_WAIT_SECONDS = 4L

/** The one engine known to read SSML, which pronunciation in IPA needs. */
private const val SSML_ENGINE = "com.google.android.tts"

/** Stands between the parts of text whose pronunciation is given. */
private const val BETWEEN_SOUNDS = "\u001e"

/** Room left in a piece of text for the marks around it. */
private const val MARKS_ROOM = 500

/** A part of a piece that stands for the same number of places in the game's text. */
private class Run(
    val spoken: Int,
    val plain: Int,
    val length: Int,
)

/** One piece of a text as the synthesizer gets it. */
private class Piece(
    val spoken: String,
    val runs: List<Run>,
) {
    /** Where a place in what is spoken stands in the game's text. */
    fun plain(place: Int): Int {
        val run = runs.lastOrNull { it.spoken <= place } ?: runs.firstOrNull() ?: return place
        return run.plain + (place - run.spoken).coerceIn(0, run.length)
    }
}

/** A text the game wants the sound of. */
private class Speech(
    val job: Long,
    val language: String,
    val voice: String,
    val rate: Float,
    val pitch: Float,
    val sounds: String,
    val text: String,
) {
    var pieces = emptyList<Piece>()

    /** The piece being made, and the frames made before it. */
    @Volatile
    var piece = 0

    @Volatile
    var framesBefore = 0L

    @Volatile
    var frames = 0L

    var rateMade = 0
    var encoding = AudioFormat.ENCODING_PCM_16BIT
    var channels = 1

    val id: String get() = "$job:$piece"
}

internal class IosVoice(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "voice"

    private val main = Handler(Looper.getMainLooper())
    private var engine: TextToSpeech? = null
    private val started = CountDownLatch(1)

    @Volatile
    private var works = false

    private val waiting = ArrayDeque<Speech>()

    @Volatile
    private var current: Speech? = null

    /** Words of "say": number, language, voice, rate, pitch, sounds and text. Of "drop": number. */
    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        val job = words.firstOrNull()?.toLongOrNull() ?: return
        if (command == "drop") {
            drop(job)
        } else if (command == "say" && words.size >= SAY_WORDS) {
            waiting.addLast(
                Speech(
                    job,
                    language = words[1],
                    voice = words[2],
                    rate = words[3].toFloatOrNull() ?: 1f,
                    pitch = words[4].toFloatOrNull() ?: 1f,
                    sounds = words[5],
                    text = words[6],
                ),
            )
            engine()
            next()
        }
    }

    /** "voices": a line for each, with name, language, quality, gender and whether it is the usual one. */
    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        if (command != "voices") return null
        val engine = engine()
        runCatching { started.await(START_WAIT_SECONDS, TimeUnit.SECONDS) }
        if (!works) return ""
        val usual = runCatching { engine.defaultVoice?.name }.getOrNull()
        return usable(engine).joinToString("\n") { voice ->
            val quality = if (voice.quality >= Voice.QUALITY_VERY_HIGH) ENHANCED else PLAIN
            val gender =
                when {
                    voice.name.contains("female", ignoreCase = true) -> FEMALE
                    voice.name.contains("male", ignoreCase = true) -> MALE
                    else -> 0
                }
            val isUsual = if (voice.name == usual) 1 else 0
            "${voice.name}\t${voice.locale.toLanguageTag()}\t$quality\t$gender\t$isUsual"
        }
    }

    override fun stop() {
        waiting.clear()
        current = null
        engine?.shutdown()
        engine = null
    }

    @Synchronized
    private fun engine(): TextToSpeech =
        engine ?: TextToSpeech(screen.activity.applicationContext) { status ->
            works = status == TextToSpeech.SUCCESS
            started.countDown()
            main.post(::next)
        }.also {
            it.setOnUtteranceProgressListener(listener)
            engine = it
        }

    /** The voices that are on the phone and speak without a network. */
    private fun usable(engine: TextToSpeech): List<Voice> =
        runCatching { engine.voices.orEmpty() }.getOrDefault(emptySet()).filter { voice ->
            !voice.isNetworkConnectionRequired &&
                voice.features?.contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED) != true
        }

    private fun drop(job: Long) {
        waiting.removeAll { it.job == job }
        if (current?.job == job) {
            current = null
            engine?.stop()
            next()
        }
    }

    /** Starts on the next text once the synthesizer is free; on the screen's thread. */
    private fun next() {
        val engine = engine
        if (engine == null || current != null || started.count > 0) return
        val speech = waiting.removeFirstOrNull() ?: return
        current = speech
        if (!works || !choose(engine, speech)) {
            finish(speech, "failed")
            return
        }
        engine.setSpeechRate(speech.rate)
        engine.setPitch(speech.pitch)
        speech.pieces = pieces(speech, engine.defaultEngine == SSML_ENGINE)
        make(engine, speech)
    }

    /** Sets the voice asked for, or one of the language; false when the phone has none that works here. */
    private fun choose(
        engine: TextToSpeech,
        speech: Speech,
    ): Boolean {
        val voices = usable(engine)
        val locale = Locale.forLanguageTag(speech.language)
        val named = voices.firstOrNull { it.name == speech.voice }
        val usual = runCatching { engine.defaultVoice }.getOrNull()
        val voice =
            named
                ?: usual?.takeIf { it in voices && it.locale.toLanguageTag() == speech.language }
                ?: voices.filter { it.locale.language == locale.language }.maxByOrNull {
                    (if (it.locale.country == locale.country) COUNTRY_WEIGHT else 0) + it.quality
                }
        return voice != null && engine.setVoice(voice) == TextToSpeech.SUCCESS
    }

    private fun make(
        engine: TextToSpeech,
        speech: Speech,
    ) {
        val file = File(screen.activity.cacheDir, "ios-voice-${speech.job}-${speech.piece}.wav")
        val made =
            try {
                val mode = ParcelFileDescriptor.MODE_WRITE_ONLY or ParcelFileDescriptor.MODE_CREATE
                ParcelFileDescriptor.open(file, mode or ParcelFileDescriptor.MODE_TRUNCATE).use { out ->
                    // The sound is heard through the callbacks, so the file goes at once.
                    file.delete()
                    engine.synthesizeToFile(speech.pieces[speech.piece].spoken, Bundle(), out, speech.id)
                }
            } catch (_: IOException) {
                TextToSpeech.ERROR
            }
        if (made != TextToSpeech.SUCCESS) finish(speech, "failed")
    }

    private fun finish(
        speech: Speech,
        how: String,
    ) {
        screen.news(name, 0, how, listOf(speech.job.toString()))
        current = null
        main.post(::next)
    }

    private fun pieceDone(id: String) {
        val speech = current?.takeIf { it.id == id } ?: return
        speech.framesBefore += speech.frames
        speech.frames = 0
        speech.piece += 1
        val engine = engine
        if (engine != null && speech.piece < speech.pieces.size) {
            make(engine, speech)
        } else {
            finish(speech, "done")
        }
    }

    private val listener =
        object : UtteranceProgressListener() {
            private fun of(id: String) = current?.takeIf { it.id == id }

            override fun onStart(utteranceId: String) {}

            override fun onBeginSynthesis(
                utteranceId: String,
                sampleRateInHz: Int,
                audioFormat: Int,
                channelCount: Int,
            ) {
                val speech = of(utteranceId) ?: return
                speech.rateMade = sampleRateInHz
                speech.encoding = audioFormat
                speech.channels = channelCount.coerceAtLeast(1)
            }

            override fun onAudioAvailable(
                utteranceId: String,
                audio: ByteArray,
            ) {
                val speech = of(utteranceId) ?: return
                val words = listOf(speech.job, speech.rateMade, speech.encoding, speech.channels).map { it.toString() }
                screen.news(name, 0, "sound", words, audio)
                val width =
                    when (speech.encoding) {
                        AudioFormat.ENCODING_PCM_8BIT -> 1
                        AudioFormat.ENCODING_PCM_FLOAT -> Float.SIZE_BYTES
                        else -> Short.SIZE_BYTES
                    }
                speech.frames += audio.size / (width * speech.channels)
            }

            override fun onRangeStart(
                utteranceId: String,
                start: Int,
                end: Int,
                frame: Int,
            ) {
                val speech = of(utteranceId) ?: return
                val piece = speech.pieces.getOrNull(speech.piece) ?: return
                val words =
                    listOf(speech.job, speech.framesBefore + frame, piece.plain(start), piece.plain(end))
                screen.news(name, 0, "word", words.map { it.toString() })
            }

            override fun onDone(utteranceId: String) {
                main.post { pieceDone(utteranceId) }
            }

            @Deprecated("Android calls the one with a code")
            override fun onError(utteranceId: String) {
                main.post { of(utteranceId)?.let { finish(it, "failed") } }
            }

            override fun onError(
                utteranceId: String,
                errorCode: Int,
            ) {
                main.post { of(utteranceId)?.let { finish(it, "failed") } }
            }
        }

    /** The text cut where the synthesizer's limit asks, with pronunciations marked if it can read them. */
    private fun pieces(
        speech: Speech,
        readsMarks: Boolean,
    ): List<Piece> {
        val most = TextToSpeech.getMaxSpeechInputLength() - MARKS_ROOM
        val sounds =
            speech.sounds.split(BETWEEN_SOUNDS).mapNotNull { entry ->
                val fields = entry.split(':', limit = 3)
                val start = fields.getOrNull(0)?.toIntOrNull()
                val length = fields.getOrNull(1)?.toIntOrNull()
                if (start == null || length == null || fields.size < 3) null else Triple(start, length, fields[2])
            }
        val pieces = mutableListOf<Piece>()
        var from = 0
        val text = speech.text
        while (from < text.length) {
            var to = minOf(text.length, from + most)
            if (to < text.length) {
                // After a sentence, else after a word.
                val sentence = text.lastIndexOfAny(charArrayOf('.', '!', '?', '\n'), to - 1)
                val cut = if (sentence > from) sentence else text.lastIndexOf(' ', to - 1)
                if (cut > from) to = cut + 1
            }
            val inside = sounds.filter { it.first >= from && it.first + it.second <= to }.sortedBy { it.first }
            pieces.add(
                if (readsMarks && inside.isNotEmpty()) {
                    marked(text, from, to, inside)
                } else {
                    Piece(text.substring(from, to), listOf(Run(0, from, to - from)))
                },
            )
            from = to
        }
        return pieces
    }

    private fun marked(
        text: String,
        from: Int,
        to: Int,
        sounds: List<Triple<Int, Int, String>>,
    ): Piece {
        val spoken = StringBuilder("<speak>")
        val runs = mutableListOf<Run>()

        fun add(
            start: Int,
            end: Int,
        ) {
            for (place in start until end) {
                runs.add(Run(spoken.length, place, 1))
                spoken.append(escaped(text[place].toString()))
            }
        }
        var at = from
        for ((start, length, sound) in sounds) {
            if (start < at) continue
            add(at, start)
            spoken.append("<phoneme alphabet=\"ipa\" ph=\"").append(escaped(sound)).append("\">")
            add(start, start + length)
            spoken.append("</phoneme>")
            at = start + length
        }
        add(at, to)
        spoken.append("</speak>")
        return Piece(spoken.toString(), runs)
    }

    private fun escaped(text: String) =
        text
            .replace("&", "&amp;")
            .replace("<", "&lt;")
            .replace(">", "&gt;")
            .replace("\"", "&quot;")

    private companion object {
        const val SAY_WORDS = 7
        const val PLAIN = 1
        const val ENHANCED = 2
        const val MALE = 1
        const val FEMALE = 2
        const val COUNTRY_WEIGHT = 1000
    }
}
