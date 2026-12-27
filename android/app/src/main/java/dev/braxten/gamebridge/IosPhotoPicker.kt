// Lets the player choose pictures and videos for an iPhone game with Android's own photo picker.
// Used by IosGameActivity.kt, which the iPhone layer asks (ios/src/loader/android_photos.rs).
// The game gets copies in the cache, never the library itself.
// Main parts: IosPhotoPicker (open, chosen).

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.MediaStore
import android.provider.OpenableColumns
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

/** The pickers of the game's screen; each has a request number of its own, so a late answer finds its asker. */
internal class IosPhotoPicker(
    private val activity: Activity,
    private val answer: (Long, String) -> Unit,
) {
    private val waiting = mutableMapOf<Int, Long>()
    private var opened = 0

    fun open(
        token: Long,
        kinds: String,
        limit: Int,
    ) {
        val request = FIRST_REQUEST + opened++ % MOST_REQUESTS
        waiting.put(request, token)?.let { answer(it, "") }
        val intent = Intent(MediaStore.ACTION_PICK_IMAGES)
        if (kinds.isNotEmpty()) intent.type = kinds
        val most = MediaStore.getPickImagesMaxLimit()
        val wanted = if (limit <= 0) most else minOf(limit, most)
        if (wanted > 1) intent.putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, wanted)
        activity.startActivityForResult(intent, request)
    }

    /** Takes the activity result if it is a picker's. */
    fun chosen(
        request: Int,
        result: Int,
        data: Intent?,
    ): Boolean {
        val token = waiting.remove(request) ?: return false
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
        val folder = File(activity.cacheDir, "picked/$token/$place")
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
    }
}
