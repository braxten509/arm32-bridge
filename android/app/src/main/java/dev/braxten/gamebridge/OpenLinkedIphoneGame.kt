// The way into an iPhone app from a link of another one, or from one of its widgets or live activities.
//
// Used by IosLinks.kt, IosWidgetDrawing.kt and IosLiveActivities.kt. Not exported (AndroidManifest.xml), so only
// Game Bridge itself can say who sent a link. Built on OpenIphoneGame.kt, which checks the folder. Uses IosApps.kt.
//
// Main part: carry, which passes on the link only when the app claims it, and the sender only to the same maker.

package dev.braxten.gamebridge

import android.content.Intent
import android.net.Uri
import java.io.File

/** Opens an app with a link from inside Game Bridge. */
class OpenLinkedIphoneGame : OpenIphoneGame() {
    override fun carry(
        folder: File,
        game: Intent,
    ) {
        val address = intent.getStringExtra(OPENED_URL) ?: return
        val target = IosApps.of(this, folder) ?: return
        val universal = intent.getBooleanExtra(OPENED_UNIVERSAL, false)
        val host = Uri.parse(address).host?.lowercase()
        // A widget of the app may name any link of its own making; a universal one must be the app's by domain.
        val claimed =
            if (universal) {
                host != null && target.claims(host)
            } else {
                intent.getBooleanExtra(OWN_LINK, false) ||
                    address.substringBefore(':', "").lowercase() in target.schemes
            }
        if (!claimed) return
        game.putExtra(OPENED_URL, address)
        game.putExtra(OPENED_UNIVERSAL, universal)
        val sender = intent.getStringExtra(OPENED_FROM)?.let { IosApps.of(this, File(it)) }
        if (sender != null && sender.sameMaker(target)) game.putExtra(OPENED_SOURCE, sender.id)
    }
}
