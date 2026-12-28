// Opens the phone's file manager at the folder a game's file is in.
// Used by the "Show in folder" line of a game's panel (GamePanel.kt). Uses Android's storage list and document pages.
// Main parts: showInFolder, and folderPage (the folder's address for the file manager).

package dev.braxten.gamebridge

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.storage.StorageManager
import android.provider.DocumentsContract
import android.widget.Toast
import java.io.File

private const val STORAGE_PAGES = "com.android.externalstorage.documents"
private const val MAIN_STORAGE = "primary"

/** Shows the folder `file` lies in; an unpacked iPhone game is itself a folder, and is shown among the others. */
internal fun MainActivity.showInFolder(file: File) {
    val page = file.parentFile?.let { folderPage(this, it) }
    val open =
        Intent(Intent.ACTION_VIEW)
            .setDataAndType(page, DocumentsContract.Document.MIME_TYPE_DIR)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    try {
        if (page == null) throw ActivityNotFoundException()
        startActivity(open)
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(this, "No file manager can open ${file.parent}.", Toast.LENGTH_LONG).show()
    }
}

/** The folder's address in Android's file pages: its storage (the phone's own, or a card's id) and the path in it. */
private fun folderPage(
    context: Context,
    folder: File,
): Uri? {
    val volume = context.getSystemService(StorageManager::class.java)?.getStorageVolume(folder) ?: return null
    val root = volume.directory ?: return null
    val storage = if (volume.isPrimary) MAIN_STORAGE else volume.uuid ?: return null
    val inside = folder.relativeToOrNull(root)?.path ?: return null
    return DocumentsContract.buildDocumentUri(STORAGE_PAGES, "$storage:$inside")
}
