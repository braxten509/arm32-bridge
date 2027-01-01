// The player's own music for an iPhone game, as the phone service "music".
//
// Used by IosPhoneServices.kt (the game's commands). The game's side is ios/src/apple/media/media/own_music,
// which makes Apple's media library of what is told here and plays the files itself. Android's MediaStore is
// read, and only for a game whose player said yes.
//
// Main parts: the commands, the songs and playlists as lines, a song's file and picture, and the list the
// player chooses songs from.

package dev.braxten.gamebridge

import android.Manifest
import android.app.AlertDialog
import android.content.ContentUris
import android.database.ContentObserver
import android.database.Cursor
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.util.Size
import java.io.File
import java.io.IOException

/** `MPMediaType` bits: music, podcasts and audio books. */
private const val MUSIC_TYPE = 1L
private const val PODCAST_TYPE = 2L
private const val AUDIO_BOOK_TYPE = 4L

/** The largest side a song's picture is made with. */
private const val MOST_SIDE = 1024

private val SONG_COLUMNS =
    arrayOf(
        MediaStore.Audio.Media._ID,
        MediaStore.Audio.Media.TITLE,
        MediaStore.Audio.Media.ALBUM,
        MediaStore.Audio.Media.ALBUM_ID,
        MediaStore.Audio.Media.ARTIST,
        MediaStore.Audio.Media.ARTIST_ID,
        MediaStore.Audio.Media.ALBUM_ARTIST,
        MediaStore.Audio.Media.COMPOSER,
        MediaStore.Audio.Media.GENRE,
        MediaStore.Audio.Media.GENRE_ID,
        MediaStore.Audio.Media.DURATION,
        MediaStore.Audio.Media.CD_TRACK_NUMBER,
        MediaStore.Audio.Media.NUM_TRACKS,
        MediaStore.Audio.Media.DISC_NUMBER,
        MediaStore.Audio.Media.YEAR,
        MediaStore.Audio.Media.DATE_ADDED,
        MediaStore.Audio.Media.IS_PODCAST,
        MediaStore.Audio.Media.IS_AUDIOBOOK,
        MediaStore.Audio.Media.DISPLAY_NAME,
        MediaStore.Audio.Media.COMPILATION,
    )

/** What counts as the player's library: not ringtones, alarms or recordings. */
private const val SONGS_ONLY =
    "${MediaStore.Audio.Media.IS_MUSIC} != 0 OR ${MediaStore.Audio.Media.IS_PODCAST} != 0 OR " +
        "${MediaStore.Audio.Media.IS_AUDIOBOOK} != 0"

internal class IosOwnMusic(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "music"
    override val permissions = listOf(Manifest.permission.READ_MEDIA_AUDIO)

    private val resolver get() = screen.appContext.contentResolver
    private val library: Uri = MediaStore.Audio.Media.EXTERNAL_CONTENT_URI

    private var watcher: ContentObserver? = null
    private var list: AlertDialog? = null

    /** "pick": whether many may be chosen, the game's prompt and the media types. "watch": no words. */
    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        when (command) {
            "pick" -> {
                choose(request, words)
            }

            "watch" -> {
                watch()
            }
        }
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? =
        try {
            when (command) {
                "songs" -> songs()
                "playlists" -> playlists()
                "path" -> words.firstOrNull()?.toLongOrNull()?.let(::path)
                "art" -> words.getOrNull(1)?.toIntOrNull()?.let { side -> picture(words[0].toLong(), side) }
                else -> null
            }
        } catch (_: SecurityException) {
            null
        }

    override fun detachForRebuild() {
        list?.dismiss()
        list = null
    }

    override fun stop() {
        watcher?.let(resolver::unregisterContentObserver)
        watcher = null
        list?.dismiss()
        list = null
    }

    private fun watch() {
        if (watcher != null) return
        val observer =
            object : ContentObserver(Handler(Looper.getMainLooper())) {
                override fun onChange(selfChange: Boolean) = screen.news(name, 0, "changed")
            }
        resolver.registerContentObserver(library, true, observer)
        watcher = observer
    }

    private fun Cursor.text(column: String) =
        getString(getColumnIndexOrThrow(column))
            .orEmpty()
            .replace('\t', ' ')
            .replace('\n', ' ')
            .takeIf { it != MediaStore.UNKNOWN_STRING }
            .orEmpty()

    private fun Cursor.number(column: String) = getLong(getColumnIndexOrThrow(column))

    /** A line for each song, its fields between tabs in the order ios/src/apple/media/media/own_music reads. */
    private fun songs(): String {
        val lines = StringBuilder()
        resolver.query(library, SONG_COLUMNS, SONGS_ONLY, null, null)?.use { row ->
            while (row.moveToNext()) {
                val kind =
                    when {
                        row.number(MediaStore.Audio.Media.IS_PODCAST) != 0L -> "podcast"
                        row.number(MediaStore.Audio.Media.IS_AUDIOBOOK) != 0L -> "book"
                        else -> "music"
                    }
                val file = row.text(MediaStore.Audio.Media.DISPLAY_NAME)
                // "3/12" is track 3; the disc is written the same way.
                val track = row.text(MediaStore.Audio.Media.CD_TRACK_NUMBER).substringBefore('/')
                val disc = row.text(MediaStore.Audio.Media.DISC_NUMBER).substringBefore('/')
                val compilation = row.text(MediaStore.Audio.Media.COMPILATION)
                listOf(
                    row.number(MediaStore.Audio.Media._ID),
                    row.text(MediaStore.Audio.Media.TITLE),
                    row.text(MediaStore.Audio.Media.ALBUM),
                    row.number(MediaStore.Audio.Media.ALBUM_ID),
                    row.text(MediaStore.Audio.Media.ARTIST),
                    row.number(MediaStore.Audio.Media.ARTIST_ID),
                    row.text(MediaStore.Audio.Media.ALBUM_ARTIST),
                    row.text(MediaStore.Audio.Media.COMPOSER),
                    row.text(MediaStore.Audio.Media.GENRE),
                    row.number(MediaStore.Audio.Media.GENRE_ID),
                    row.number(MediaStore.Audio.Media.DURATION),
                    track,
                    row.number(MediaStore.Audio.Media.NUM_TRACKS),
                    disc,
                    row.number(MediaStore.Audio.Media.YEAR),
                    row.number(MediaStore.Audio.Media.DATE_ADDED),
                    kind,
                    file.substringAfterLast('.', "mp3"),
                    if (compilation.isNotEmpty() && compilation != "0") "1" else "0",
                ).joinTo(lines, "\t")
                lines.append('\n')
            }
        }
        return lines.toString()
    }

    /** A line for each playlist: number, name and its songs' numbers between commas. */
    @Suppress("DEPRECATION") // Playlist files of other apps are still only listed here.
    private fun playlists(): String {
        val lines = StringBuilder()
        val columns = arrayOf(MediaStore.Audio.Playlists._ID, MediaStore.Audio.Playlists.NAME)
        resolver.query(MediaStore.Audio.Playlists.EXTERNAL_CONTENT_URI, columns, null, null, null)?.use { row ->
            while (row.moveToNext()) {
                val number = row.number(MediaStore.Audio.Playlists._ID)
                val members =
                    MediaStore.Audio.Playlists.Members
                        .getContentUri(MediaStore.VOLUME_EXTERNAL, number)
                val songs = mutableListOf<Long>()
                val wanted = arrayOf(MediaStore.Audio.Playlists.Members.AUDIO_ID)
                val order = MediaStore.Audio.Playlists.Members.PLAY_ORDER
                resolver.query(members, wanted, null, null, order)?.use {
                    while (it.moveToNext()) songs.add(it.getLong(0))
                }
                lines.append(number).append('\t').append(row.text(MediaStore.Audio.Playlists.NAME))
                lines.append('\t').append(songs.joinToString(",")).append('\n')
            }
        }
        return lines.toString()
    }

    /**
     * The file of a song on the list, which the permission lets the game's process read by its path. Any
     * other sound, such as a ringtone or a recording, has none for a game.
     */
    @Suppress("DEPRECATION") // The path is what the game's side opens; Android allows it for media files.
    private fun path(number: Long): String? {
        val columns = arrayOf(MediaStore.Audio.Media.DATA)
        val wanted = "($SONGS_ONLY) AND ${MediaStore.Audio.Media._ID} = ?"
        return resolver.query(library, columns, wanted, arrayOf(number.toString()), null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }
    }

    /** A file with the song's picture at about `side` pixels, or "". */
    private fun picture(
        number: Long,
        side: Int,
    ): String {
        val wanted = side.coerceIn(1, MOST_SIDE)
        val folder = File(screen.activity.cacheDir, "ios-music-art").apply { mkdirs() }
        val file = File(folder, "$number-$wanted.png")
        if (file.exists()) return file.path
        return try {
            val song = ContentUris.withAppendedId(library, number)
            val picture = resolver.loadThumbnail(song, Size(wanted, wanted), null)
            file.outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 0, it) }
            file.path
        } catch (_: IOException) {
            ""
        }
    }

    /** The songs as a plain list, to choose one or several. */
    private fun choose(
        request: Long,
        words: List<String>,
    ) {
        list?.dismiss()
        val many = words.getOrNull(0) == "1"
        val types = words.getOrNull(2)?.toULongOrNull()?.toLong() ?: -1L
        val numbers = mutableListOf<Long>()
        val titles = mutableListOf<String>()
        val columns =
            arrayOf(
                MediaStore.Audio.Media._ID,
                MediaStore.Audio.Media.TITLE,
                MediaStore.Audio.Media.ARTIST,
                MediaStore.Audio.Media.IS_PODCAST,
                MediaStore.Audio.Media.IS_AUDIOBOOK,
            )
        val order = "${MediaStore.Audio.Media.TITLE} COLLATE LOCALIZED"
        try {
            resolver.query(library, columns, SONGS_ONLY, null, order)?.use { row ->
                while (row.moveToNext()) {
                    val type =
                        when {
                            row.getInt(3) != 0 -> PODCAST_TYPE
                            row.getInt(4) != 0 -> AUDIO_BOOK_TYPE
                            else -> MUSIC_TYPE
                        }
                    if (types and type == 0L) continue
                    val artist =
                        row
                            .getString(2)
                            .orEmpty()
                            .takeIf { it != MediaStore.UNKNOWN_STRING }
                            .orEmpty()
                    numbers.add(row.getLong(0))
                    titles.add(if (artist.isEmpty()) row.getString(1).orEmpty() else "${row.getString(1)}\n$artist")
                }
            }
        } catch (_: SecurityException) {
            screen.news(name, request, "cancelled")
            return
        }
        show(request, words.getOrNull(1).orEmpty(), many, numbers, titles)
    }

    private fun show(
        request: Long,
        prompt: String,
        many: Boolean,
        numbers: List<Long>,
        titles: List<String>,
    ) {
        val chosen = linkedSetOf<Long>()
        var answered = false

        fun answer(picked: Collection<Long>) {
            if (answered) return
            answered = true
            screen.news(name, request, "picked", listOf(picked.joinToString(",")))
        }
        val builder =
            AlertDialog
                .Builder(screen.activity, android.R.style.Theme_Material_NoActionBar_Fullscreen)
                .setTitle(prompt.ifEmpty { "Songs" })
                .setNegativeButton("Cancel") { _, _ -> answer(emptyList()) }
        if (titles.isEmpty()) {
            builder.setMessage("No songs")
        } else if (many) {
            builder.setMultiChoiceItems(titles.toTypedArray<CharSequence>(), null) { _, place, checked ->
                if (checked) chosen.add(numbers[place]) else chosen.remove(numbers[place])
            }
            builder.setPositiveButton("Done") { _, _ -> answer(chosen) }
        } else {
            builder.setItems(titles.toTypedArray<CharSequence>()) { _, place -> answer(listOf(numbers[place])) }
        }
        val dialog = builder.create()
        dialog.setOnDismissListener { answer(emptyList()) }
        list = dialog
        dialog.show()
    }
}
