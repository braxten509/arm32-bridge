// The phone's photo library for an iPhone game, as the phone services "photos" and "photosadd".
//
// Used by IosPhoneServices.kt (the game's commands). The game's side is ios/src/apple/media/photo_library.
// Reading goes through MediaStore with Android's own permission, which may cover only the pictures the player
// chose; adding needs no permission; deleting and marking favourites go through Android's own question. The
// game gets paths of copies in the cache, never the library's files.
//
// Main parts: the two services and their commands, listing, copies and smaller pictures, places, saving,
// changing, and watching.

package dev.braxten.gamebridge

import android.Manifest
import android.app.Activity
import android.content.ContentUris
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.media.ExifInterface
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import java.io.File
import java.io.IOException
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** The right to add to the library, which Android gives every app; only the player is asked. */
internal class IosPhotosAdd : PhoneService {
    override val name = "photosadd"
}

internal class IosPhotos(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "photos"
    override val open = setOf("access")

    override val permissions =
        buildList {
            add(Manifest.permission.READ_MEDIA_IMAGES)
            add(Manifest.permission.READ_MEDIA_VIDEO)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                add(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)
            }
            add(Manifest.permission.ACCESS_MEDIA_LOCATION)
        }

    private val activity: Activity get() = screen.activity
    private val cache get() = iosCache(activity, "photos", screen.gameId)
    private var observer: ContentObserver? = null

    /** The game's requests waiting while Android asks which pictures it may see; 0 wants no answer. */
    private val choosing = mutableListOf<Long>()

    private fun granted(permission: String) =
        activity.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    private fun access() =
        when {
            granted(Manifest.permission.READ_MEDIA_IMAGES) || granted(Manifest.permission.READ_MEDIA_VIDEO) -> "full"

            Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
                granted(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) -> "limited"

            else -> "none"
        }

    override fun allowed(screen: PhoneScreen) = access() != "none"

    override fun start() {
        // Copies of an earlier run.
        cache.deleteRecursively()
    }

    override fun stop() {
        observer?.let { activity.contentResolver.unregisterContentObserver(it) }
        observer = null
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? =
        try {
            when (command) {
                "access" -> access()
                "list" -> list(words[0])
                "file" -> copy(words[0])
                "picture" -> picture(words)
                "place" -> place(words[0])
                "save" -> save(words)
                else -> null
            }
        } catch (_: IOException) {
            ""
        } catch (_: SecurityException) {
            ""
        } catch (_: IllegalArgumentException) {
            ""
        }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        when (command) {
            "watch" -> {
                watch()
            }

            "more" -> {
                chooseMore(request)
            }

            "delete" -> {
                ask(request, words) { MediaStore.createDeleteRequest(activity.contentResolver, it) }
            }

            "favorite" -> {
                ask(request, words.drop(1)) {
                    MediaStore.createFavoriteRequest(activity.contentResolver, it, words[0] == "1")
                }
            }
        }
    }

    override fun resume() {
        // The player may have changed what the game sees, here or in Android's settings.
        if (access() != "full") dropHidden()
        if (choosing.isEmpty()) return
        val waiting = choosing.toList()
        choosing.clear()
        // The library itself does not report another choice.
        screen.news(name, 0, "changed")
        waiting.filter { it != 0L }.forEach { screen.news(name, it, "done") }
    }

    private fun chooseMore(request: Long) {
        // With the whole library there is nothing more to choose.
        if (access() == "full") {
            if (request != 0L) screen.news(name, request, "done")
            return
        }
        val asked = choosing.isNotEmpty()
        choosing.add(request)
        if (!asked) activity.requestPermissions(permissions.toTypedArray(), CHOOSE_MORE)
    }

    /** Drops the copies of everything the game may no longer see, asking the library only once. */
    private fun dropHidden() {
        val copies = cache.list()?.takeIf { it.isNotEmpty() } ?: return
        val lines = runCatching { list("0") }.getOrDefault("").lineSequence()
        val shown = lines.mapTo(HashSet()) { it.substringBefore('\t') }
        copies.filterNot(shown::contains).forEach { File(cache, it).deleteRecursively() }
    }

    /** Whether the game may still see this one; the copies of one it may not are dropped. */
    private fun stillShown(key: String): Boolean {
        val uri = uriOf(key) ?: return false
        val shown = runCatching { column(uri, MediaStore.MediaColumns._ID) }.getOrNull() != null
        if (!shown) File(cache, key).deleteRecursively()
        return shown
    }

    override fun activityResult(
        request: Long,
        result: Int,
        data: Intent?,
    ) {
        screen.news(name, request, "done", listOf(if (result == Activity.RESULT_OK) "1" else "0"))
    }

    /** Puts up Android's question about changing these; "i12" is picture 12, "v7" film 7. */
    private fun ask(
        request: Long,
        keys: List<String>,
        make: (List<Uri>) -> android.app.PendingIntent,
    ) {
        val uris = keys.mapNotNull(::uriOf)
        val opened =
            uris.isNotEmpty() &&
                runCatching { screen.startSenderForResult(name, request, make(uris).intentSender) }.getOrDefault(false)
        if (!opened) screen.news(name, request, "done", listOf("0"))
    }

    private fun collection(isFilm: Boolean): Uri =
        if (isFilm) {
            MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)
        } else {
            MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL)
        }

    private fun uriOf(key: String): Uri? {
        val id = key.drop(1).toLongOrNull() ?: return null
        return ContentUris.withAppendedId(collection(key.startsWith("v")), id)
    }

    /** One line for each picture (kind "1") and film ("2"), or both ("0"), the newest last. */
    private fun list(kind: String): String {
        val lines = StringBuilder()
        if (kind != "2") list(false, lines)
        if (kind != "1") list(true, lines)
        return lines.toString()
    }

    private fun list(
        isFilm: Boolean,
        lines: StringBuilder,
    ) {
        val columns =
            arrayOf(
                MediaStore.MediaColumns._ID,
                MediaStore.MediaColumns.WIDTH,
                MediaStore.MediaColumns.HEIGHT,
                MediaStore.MediaColumns.DATE_TAKEN,
                MediaStore.MediaColumns.DATE_MODIFIED,
                MediaStore.MediaColumns.DATE_ADDED,
                MediaStore.MediaColumns.DURATION,
                MediaStore.MediaColumns.IS_FAVORITE,
                MediaStore.MediaColumns.ORIENTATION,
                MediaStore.MediaColumns.SIZE,
                MediaStore.MediaColumns.RELATIVE_PATH,
                MediaStore.MediaColumns.BUCKET_ID,
                MediaStore.MediaColumns.BUCKET_DISPLAY_NAME,
                MediaStore.MediaColumns.DISPLAY_NAME,
            )
        activity.contentResolver.query(collection(isFilm), columns, null, null, null)?.use { found ->
            while (found.moveToNext()) {
                lines.append(if (isFilm) 'v' else 'i').append(found.getLong(0))
                for (column in 1 until columns.size) {
                    val value = found.getString(column) ?: ""
                    lines.append('\t').append(value.replace('\t', ' ').replace('\n', ' '))
                }
                lines.append('\n')
            }
        }
    }

    private fun column(
        uri: Uri,
        column: String,
    ): String? =
        activity.contentResolver.query(uri, arrayOf(column), null, null, null)?.use {
            if (it.moveToFirst()) it.getString(0) else null
        }

    /** A copy of the file as it is; "" when it can't be read. */
    private fun copy(key: String): String {
        val uri = uriOf(key) ?: return ""
        if (!stillShown(key)) return ""
        val shown = column(uri, MediaStore.MediaColumns.DISPLAY_NAME)?.replace('/', '_') ?: return ""
        val size = column(uri, MediaStore.MediaColumns.SIZE)?.toLongOrNull()
        val folder = File(cache, key).apply { mkdirs() }
        val file = File(folder, shown)
        if (file.length() == size) return file.path
        val part = File(folder, "$shown.part")
        val source = activity.contentResolver.openInputStream(uri) ?: return ""
        source.use { input -> part.outputStream().use { input.copyTo(it) } }
        return if (part.renameTo(file)) file.path else ""
    }

    /**
     * An upright picture of at most the size asked for: words are the key, width, height, whether it covers
     * that size rather than fits in it, and the part to cut out as fractions (x, y, width, height).
     */
    private fun picture(words: List<String>): String {
        val key = words[0]
        val uri = uriOf(key) ?: return ""
        val wide = words[1].toInt()
        val high = words[2].toInt()
        val covers = words[3] == "1"
        val part = words.subList(4, 8).map { it.toFloat().coerceIn(0f, 1f) }
        // A copy made earlier is only given while the game may see the picture.
        if (!stillShown(key)) return ""
        val folder = File(cache, key).apply { mkdirs() }
        val file = File(folder, "${words.drop(1).joinToString("_")}.png")
        if (file.length() > 0) return file.path
        val whole = if (key.startsWith("v")) frame(uri, max(wide, high)) else decode(uri, wide, high, covers, part)
        whole ?: return ""
        file.outputStream().use { whole.compress(Bitmap.CompressFormat.PNG, 100, it) }
        whole.recycle()
        return file.path
    }

    private fun decode(
        uri: Uri,
        wide: Int,
        high: Int,
        covers: Boolean,
        part: List<Float>,
    ): Bitmap? {
        val source = ImageDecoder.createSource(activity.contentResolver, uri)
        val whole = part[0] == 0f && part[1] == 0f && part[2] == 1f && part[3] == 1f
        return ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val across = info.size.width * part[2]
            val down = info.size.height * part[3]
            var scale = 1f
            if (wide > 0 && high > 0) {
                val x = wide / across
                val y = high / down
                scale = min(1f, if (covers) max(x, y) else min(x, y))
            }
            // A picture too large to hold is never decoded whole.
            scale = min(scale, LARGEST / max(across, down))
            val scaledWide = max(1, (info.size.width * scale).roundToInt())
            val scaledHigh = max(1, (info.size.height * scale).roundToInt())
            decoder.setTargetSize(scaledWide, scaledHigh)
            if (!whole) {
                val left = (part[0] * scaledWide).toInt().coerceIn(0, scaledWide - 1)
                val top = (part[1] * scaledHigh).toInt().coerceIn(0, scaledHigh - 1)
                decoder.crop =
                    android.graphics.Rect(
                        left,
                        top,
                        min(scaledWide, left + max(1, (part[2] * scaledWide).roundToInt())),
                        min(scaledHigh, top + max(1, (part[3] * scaledHigh).roundToInt())),
                    )
            }
        }
    }

    private fun frame(
        uri: Uri,
        side: Int,
    ): Bitmap? {
        val reader = MediaMetadataRetriever()
        return try {
            reader.setDataSource(activity, uri)
            val most = if (side <= 0) LARGEST.toInt() else side
            reader.getScaledFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, most, most)
        } catch (_: RuntimeException) {
            null
        } finally {
            reader.release()
        }
    }

    /** "latitude longitude" of where it was taken, or "" when unknown or not allowed. */
    private fun place(key: String): String {
        if (!granted(Manifest.permission.ACCESS_MEDIA_LOCATION)) return ""
        val uri = uriOf(key) ?: return ""
        val original = MediaStore.setRequireOriginal(uri)
        if (key.startsWith("v")) {
            val reader = MediaMetadataRetriever()
            return try {
                reader.setDataSource(activity, original)
                val written = reader.extractMetadata(MediaMetadataRetriever.METADATA_KEY_LOCATION) ?: ""
                PLACE.find(written)?.let { "${it.groupValues[1]} ${it.groupValues[2]}" } ?: ""
            } catch (_: RuntimeException) {
                ""
            } finally {
                reader.release()
            }
        }
        val values = FloatArray(2)
        val found =
            activity.contentResolver.openInputStream(original)?.use { ExifInterface(it).getLatLong(values) } ?: false
        return if (found) "${values[0]} ${values[1]}" else ""
    }

    /** Words: "1" picture or "2" film, the file, the album's title or "", its name, when taken, favourite. */
    private fun save(words: List<String>): String {
        val isFilm = words[0] == "2"
        val source = File(words[1])
        if (!source.isFile) return ""
        val album = words[2].replace('/', '_').trim().ifEmpty { screen.gameId.replace('/', '_') }
        val name = words[3].replace('/', '_')
        val type =
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.').lowercase())
                ?: if (isFilm) "video/mp4" else "image/jpeg"
        val values = ContentValues()
        values.put(MediaStore.MediaColumns.DISPLAY_NAME, name)
        values.put(MediaStore.MediaColumns.MIME_TYPE, type)
        val folder = if (isFilm) "Movies" else "Pictures"
        values.put(MediaStore.MediaColumns.RELATIVE_PATH, "$folder/$album")
        words[4].toLongOrNull()?.takeIf { it > 0 }?.let { values.put(MediaStore.MediaColumns.DATE_TAKEN, it) }
        values.put(MediaStore.MediaColumns.IS_PENDING, 1)
        if (words[5] == "1") values.put(MediaStore.MediaColumns.IS_FAVORITE, 1)
        val resolver = activity.contentResolver
        val uri =
            resolver.insert(
                if (isFilm) {
                    MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
                } else {
                    MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
                },
                values,
            ) ?: return ""
        val written =
            try {
                resolver.openOutputStream(uri)?.use { out -> source.inputStream().use { it.copyTo(out) } } != null
            } catch (_: IOException) {
                false
            }
        if (!written) {
            resolver.delete(uri, null, null)
            return ""
        }
        val done = ContentValues()
        done.put(MediaStore.MediaColumns.IS_PENDING, 0)
        resolver.update(uri, done, null, null)
        return (if (isFilm) "v" else "i") + ContentUris.parseId(uri)
    }

    private fun watch() {
        if (observer != null) return
        val handler = Handler(Looper.getMainLooper())
        val tell = Runnable { screen.news(name, 0, "changed") }
        val watching =
            object : ContentObserver(handler) {
                override fun onChange(selfChange: Boolean) {
                    // One notice for a burst of changes.
                    handler.removeCallbacks(tell)
                    handler.postDelayed(tell, SETTLE_MILLIS)
                }
            }
        for (isFilm in listOf(false, true)) {
            activity.contentResolver.registerContentObserver(collection(isFilm), true, watching)
        }
        observer = watching
    }

    private companion object {
        const val CHOOSE_MORE = 0x5600
        const val LARGEST = 4096f
        const val SETTLE_MILLIS = 300L
        val PLACE = Regex("([+-][0-9.]+)([+-][0-9.]+)")
    }
}
