// The way into an iPhone game from one of its notifications: a tap, or a button or typed reply that opens it.
//
// Used by IosNotificationBoard.kt's notifications. Not exported (AndroidManifest.xml), so only Game Bridge's own
// notifications come in here and no other app can make one up. Built on OpenIphoneGame.kt, which checks the folder.
//
// Main part: carry, which hands the game what was tapped and typed.

package dev.braxten.gamebridge

import android.app.RemoteInput
import android.content.Intent
import java.io.File

/** Opens the game of a notification with what the player did to it. */
class OpenNotifiedIphoneGame : OpenIphoneGame() {
    override fun carry(
        folder: File,
        game: Intent,
    ) {
        intent.getStringExtra(TAPPED)?.let { game.putExtra(TAPPED, it) }
        val typed = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(TYPED)
        if (typed != null) game.putExtra(TYPED, typed.toString())
    }
}
