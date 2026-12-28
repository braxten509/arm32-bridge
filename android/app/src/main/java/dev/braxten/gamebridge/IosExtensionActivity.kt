// The screen of one app extension (a share or action extension, or a notification's view), in its own process.
//
// Used by IosExtensions.kt (the share sheet) and IosNotificationBoard.kt (a notification's "View"). Declared in
// AndroidManifest.xml with the process ":iosext". Uses IosGameActivity.kt, which does all the running.
//
// Main parts: how it differs from a game's screen (whose it is, its home, its request), and the intent for it.

package dev.braxten.gamebridge

import android.content.Context
import android.content.Intent
import java.io.File

/** Runs the program of an ".appex" folder; it belongs to the app that holds the folder. */
class IosExtensionActivity : IosGameActivity() {
    override fun mayRun(app: File): Boolean = TrustedGames.extensionUnchanged(this, app)

    override fun ownerFolder(app: File): File = app.parentFile?.parentFile ?: app

    /** An extension's own home lies inside its app's, so that backups and resets take it along. */
    override fun homeFolder(app: File): File {
        if (!app.name.endsWith(".appex")) return super.homeFolder(app)
        val own = "Library/gamebridge-extensions/" + app.nameWithoutExtension
        return File(super.homeFolder(ownerFolder(app)), own)
    }

    override fun moreSettings(): String {
        val folder = intent.getStringExtra(REQUEST) ?: notificationRequest() ?: return ""
        return ";IOS_EXTENSION_REQUEST=$folder"
    }

    /** For a notification's view the request is what the notification says. */
    private fun notificationRequest(): String? {
        val words = intent.getStringExtra(NOTIFICATION) ?: return null
        val folder = File(filesDir, "ios-shared/handoff/notification")
        folder.mkdirs()
        File(folder, "notification").writeText(words)
        return folder.path
    }

    /** It is part of another app's card, or has none of its own. */
    override fun nameCard(
        app: File,
        name: String,
    ) = Unit

    internal companion object {
        /** The folder of what is shared with the extension. */
        const val REQUEST = "request"

        /** A notification's identifier, title, subtitle, body and category, joined with [BETWEEN_WORDS]. */
        const val NOTIFICATION = "notification"

        fun intent(
            context: Context,
            appex: File,
        ): Intent = Intent(context, IosExtensionActivity::class.java).putExtra("app", appex.path)
    }
}
