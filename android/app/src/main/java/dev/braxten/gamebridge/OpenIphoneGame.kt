// The one part of Game Bridge that other apps may open: an iPhone game's own app uses it to start the game.
// Used by the launcher apps made in IphoneApps.kt (declared in AndroidManifest.xml).
// Uses IphoneGames.kt to start the game screen.
// Main part: onCreate, which checks the folder is an iPhone game on shared storage and opens it.

package dev.braxten.gamebridge

import android.app.Activity
import android.os.Bundle
import android.os.Environment
import android.widget.Toast
import java.io.File

/**
 * Opens an iPhone game for its own app (IphoneApps): the app hands over the game's folder. It is
 * the one part of Game Bridge other apps may open, so it only opens a folder on the phone's
 * shared storage that holds an iPhone game; the game screen itself stays private.
 */
class OpenIphoneGame : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // An app made before its game moved into the Game Bridge folder still has the old folder.
        val folder = intent.getStringExtra("app")?.let { Games.current(this, File(it)) }?.canonicalFile
        val storage = Environment.getExternalStorageDirectory().canonicalFile
        when {
            folder == null || !folder.path.startsWith(storage.path + "/") || !folder.name.endsWith(".app") -> {}

            !File(folder, "Info.plist").isFile -> {
                Toast.makeText(this, "This game's folder isn't on the phone any more.", Toast.LENGTH_LONG).show()
            }

            else -> {
                startActivity(IphoneGames.intent(this, folder))
            }
        }
        finish()
    }
}
