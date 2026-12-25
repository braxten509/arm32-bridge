// The one way into an iPhone game: a card's Play, a home-screen shortcut, and a game's own app all start here.
// It is the one part of Game Bridge other apps may open (declared in AndroidManifest.xml); the launcher apps
// made in IphoneApps.kt use it. Uses TrustedGames.kt to decide, and IphoneGames.kt to start the game screen.
// Main parts: onCreate (checks the folder), decide (open it or ask), and ask (the question to the user).

package dev.braxten.gamebridge

import android.app.Activity
import android.app.AlertDialog
import android.os.Bundle
import android.os.Environment
import android.widget.Toast
import java.io.File

/**
 * Opens an iPhone game once its folder is checked; the game screen itself stays private.
 *
 * A game runs with all of Game Bridge's access, and any app can start this screen with any folder.
 * So it only takes an iPhone game folder on the phone's shared storage, and opens it straight away
 * only when TrustedGames knows it with the same program. Anything else asks the user first.
 */
class OpenIphoneGame : Activity() {
    companion object {
        /** Whether this screen is up, perhaps with its question: an update of the app would end it. */
        @Volatile
        internal var shown = false
            private set
    }

    override fun onStart() {
        super.onStart()
        shown = true
    }

    override fun onStop() {
        shown = false
        super.onStop()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // An app made before its game moved into the Game Bridge folder still has the old folder.
        val folder = intent.getStringExtra("app")?.let { Games.current(this, File(it)) }?.canonicalFile
        val storage = Environment.getExternalStorageDirectory().canonicalFile
        when {
            folder == null || !folder.path.startsWith(storage.path + "/") || !folder.name.endsWith(".app") -> {
                finish()
            }

            !File(folder, "Info.plist").isFile -> {
                Toast.makeText(this, "This game's folder isn't on the phone any more.", Toast.LENGTH_LONG).show()
                finish()
            }

            else -> {
                val chosen = TrustedGames.takeChosen(folder)
                // Reading the program for its fingerprint takes a moment: not on the main thread.
                Thread {
                    TrustedGames.trustExistingApps(this)
                    val look = TrustedGames.look(this, folder)
                    runOnUiThread { decide(folder, look, chosen) }
                }.start()
            }
        }
    }

    /** Opens a trusted game, trusts a new one the user pressed Play on, and asks about everything else. */
    private fun decide(
        folder: File,
        look: TrustedGames.Look,
        chosen: Boolean,
    ) {
        if (isFinishing || isDestroyed) return
        when {
            look.fingerprint == null -> {
                Toast.makeText(this, "This game's program is missing from its folder.", Toast.LENGTH_LONG).show()
                finish()
            }

            look.trusted -> {
                open(folder)
            }

            chosen && look.saved == null -> {
                TrustedGames.trust(this, folder, look.fingerprint)
                open(folder)
            }

            else -> {
                ask(folder, look)
            }
        }
    }

    /** Asks whether to open a game Game Bridge didn't set up, or whose program changed; yes trusts it as it is now. */
    private fun ask(
        folder: File,
        look: TrustedGames.Look,
    ) {
        val label = TrustedGames.label(folder)
        val place = folder.relativeTo(Environment.getExternalStorageDirectory().canonicalFile).path
        val reason =
            if (look.changed) {
                "$label's program has changed since it was last opened. Only open it if you updated the game yourself."
            } else {
                "Another app asked Game Bridge to open $label, and Game Bridge didn't set this game up. " +
                    "A game can use everything Game Bridge can, so only open it if you put it on this phone yourself."
            }
        AlertDialog
            .Builder(this, android.R.style.Theme_Material_Dialog_Alert)
            .setTitle("Open $label?")
            .setMessage("$reason\n\nFolder: $place")
            .setPositiveButton("Open") { _, _ ->
                TrustedGames.trust(this, folder, look.fingerprint)
                open(folder)
            }.setNegativeButton("Cancel") { _, _ -> finish() }
            .setOnCancelListener { finish() }
            .show()
    }

    private fun open(folder: File) {
        startActivity(IphoneGames.intent(this, folder))
        finish()
    }
}
