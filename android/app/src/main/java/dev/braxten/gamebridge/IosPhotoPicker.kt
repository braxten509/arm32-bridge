// Choosing pictures and videos, or taking them, for an iPhone game with Android's own screens.
//
// Used by IosGameActivity.kt, which the iPhone layer asks (ios/src/loader/android_photos.rs). The game gets
// copies in the cache, never the library itself.
//
// Main parts: IosPhotoPicker (open, take, taken, chosen).

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.MediaStore
import android.provider.OpenableColumns
import androidx.core.content.FileProvider
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

/** The pickers of the game's screen; pending requests survive activity rebuilds in the companion table. */
internal class IosPhotoPicker(
    private val activity: Activity,
    private val gameId: () -> String,
    private val answer: (Long, String) -> Unit,
) {
    fun open(
        token: Long,
        kinds: String,
        limit: Int,
    ) {
        val (request, evicted) = waiting.allocate(token)
        evicted?.let { answer(it, "") }
        if (kinds.startsWith(CAMERA)) return take(request, token, isFront = kinds.endsWith(FRONT))
        if (kinds.startsWith(FILM)) return film(request, token, kinds, seconds = limit)
        val intent = Intent(MediaStore.ACTION_PICK_IMAGES)
        if (kinds.isNotEmpty()) intent.type = kinds
        val most = MediaStore.getPickImagesMaxLimit()
        val wanted = if (limit <= 0) most else minOf(limit, most)
        if (wanted > 1) intent.putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, wanted)
        if (!startIosActivityForResult(activity, intent, request)) {
            waiting.remove(request)
            answer(token, "")
        }
    }

    /** Opens the phone's camera app, whose photo goes to a file only it is lent. */
    private fun take(
        request: Int,
        token: Long,
        isFront: Boolean,
    ) {
        val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE)
        lend(request, token, intent, "photo", ".jpg", isFront)
    }

    /** The same for a film of at most [seconds], in full quality unless [kinds] asks for a small one. */
    private fun film(
        request: Int,
        token: Long,
        kinds: String,
        seconds: Int,
    ) {
        val intent = Intent(MediaStore.ACTION_VIDEO_CAPTURE)
        if (seconds > 0) intent.putExtra(MediaStore.EXTRA_DURATION_LIMIT, seconds)
        intent.putExtra(MediaStore.EXTRA_VIDEO_QUALITY, if (SMALL in kinds) 0 else 1)
        lend(request, token, intent, "film", ".mp4", kinds.endsWith(FRONT))
    }

    private fun lend(
        request: Int,
        token: Long,
        intent: Intent,
        name: String,
        ending: String,
        isFront: Boolean,
    ) {
        val folder = File(activity.cacheDir, "camera").apply { mkdirs() }
        val file = File.createTempFile(name, ending, folder)
        val place = FileProvider.getUriForFile(activity, activity.packageName + ".photos", file)
        intent.putExtra(MediaStore.EXTRA_OUTPUT, place)
        intent.addFlags(LENT)
        // Asked for by most camera apps' own names; the player can always turn it round.
        if (isFront) intent.putExtra("android.intent.extras.CAMERA_FACING", 1)
        photos[request] = file to place
        if (!startIosActivityForResult(activity, intent, request)) {
            waiting.remove(request)
            taken(request, token, false)
        }
    }

    /** Cancels all pending picker/camera requests when the game truly finishes. */
    fun cancelAll() {
        for ((request, token) in waiting.drainAll()) {
            if (request in photos) {
                taken(request, token, false)
            } else {
                answer(token, "")
            }
        }
    }

    /** Ends the camera app's request; the game's side deletes the photo once it has read it. */
    private fun taken(
        request: Int,
        token: Long,
        isDone: Boolean,
    ) {
        val (file, place) = photos.remove(request) ?: return
        activity.revokeUriPermission(place, LENT)
        val isThere = isDone && file.length() > 0
        if (!isThere) file.delete()
        answer(token, if (isThere) file.path else "")
    }

    /** Takes the activity result if it is a picker's. */
    fun chosen(
        request: Int,
        result: Int,
        data: Intent?,
    ): Boolean {
        val token = waiting.take(request) ?: return false
        if (request in photos) {
            taken(request, token, result == Activity.RESULT_OK)
            return true
        }
        val many = data?.clipData
        val chosen =
            when {
                result != Activity.RESULT_OK -> emptyList()
                many != null -> List(many.itemCount) { many.getItemAt(it).uri }
                else -> listOfNotNull(data?.data)
            }
        // Videos can be large, so copying stays off the main thread.
        thread(name = "ios-photo-copy") {
            val files = chosen.mapIndexedNotNull { place, uri -> copy(token, place, uri) }
            answer(token, files.joinToString("\n"))
        }
        return true
    }

    private fun copy(
        token: Long,
        place: Int,
        uri: Uri,
    ): String? {
        val folder = File(iosCache(activity, "picked", gameId()), "$token/$place")
        return try {
            folder.mkdirs()
            val file = File(folder, name(uri))
            val source = activity.contentResolver.openInputStream(uri) ?: return null
            source.use { input -> file.outputStream().use { input.copyTo(it) } }
            file.path
        } catch (_: IOException) {
            null
        } catch (_: SecurityException) {
            null
        }
    }

    /** The file's shown name, which carries the ending that says what kind it is. */
    private fun name(uri: Uri): String {
        val columns = arrayOf(OpenableColumns.DISPLAY_NAME)
        val shown =
            activity.contentResolver.query(uri, columns, null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            }
        return shown?.replace('/', '_')?.replace('\n', '_') ?: "picked"
    }

    private companion object {
        const val FIRST_REQUEST = 0x5000
        const val MOST_REQUESTS = 0x100
        const val CAMERA = "camera"
        const val FILM = "film"
        const val FRONT = " front"
        const val SMALL = " small"
        const val LENT = Intent.FLAG_GRANT_WRITE_URI_PERMISSION or Intent.FLAG_GRANT_READ_URI_PERMISSION

        /** Pending requests and lent camera files shared across activity rebuilds in this process. */
        val waiting = IphoneScreen.PendingRequests<Long>(FIRST_REQUEST, MOST_REQUESTS)
        val photos = mutableMapOf<Int, Pair<File, Uri>>()
    }
}
