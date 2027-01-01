// The app extensions of iPhone games, as the phone service "extensions": which there are, and running one.
//
// Used by IosPhoneServices.kt. The game's side is ios/src/apple/services/app_extensions. Uses IosApps.kt,
// IosExtensionActivity.kt (the extension's own screen and process) and IosPlaces.kt.
//
// Main part: IosExtensions.

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Intent
import android.os.Handler
import android.os.Looper
import java.io.File

/** How long an extension's screen may take: long enough to write a message in, and not for ever. */
private const val ANSWER_LIMIT = 10L * 60 * 1000

internal class IosExtensions(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "extensions"

    private val context get() = screen.activity
    private val waits = Handler(Looper.getMainLooper())

    private fun offered(): List<IosExtensionFacts> =
        IosApps
            .installed(context)
            .flatMap { it.extensions }
            .filter { it.point == IosApps.SHARE || it.point == IosApps.ACTION }

    override fun now(
        command: String,
        words: List<String>,
    ): String? = if (command == "list") offered().joinToString(BETWEEN_WORDS) { it.folder.path } else null

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        when (command) {
            // From the app: run this extension on what is in this folder.
            "open" -> {
                if (!open(request, words)) screen.news(name, request, "cancelled")
            }

            // From the extension itself: its request is over.
            "done" -> {
                context.setResult(if (words.firstOrNull() == "1") Activity.RESULT_OK else Activity.RESULT_CANCELED)
                context.finish()
            }
        }
    }

    /** Only an installed app's extension, and only a folder the two sides share. */
    private fun open(
        request: Long,
        words: List<String>,
    ): Boolean {
        if (words.size < 2) return false
        val (appex, through) = words
        val extension = offered().firstOrNull { it.folder.path == appex } ?: return false
        val handoff = File(context.filesDir, "ios-shared/handoff").canonicalPath + File.separator
        if (!File(through).canonicalPath.startsWith(handoff)) return false
        // One left over from before would not take a new request.
        IosPlaces.kill(context, IosPlaces.EXTENSION)
        val intent =
            IosExtensionActivity
                .intent(context, extension.folder)
                .putExtra(IosExtensionActivity.REQUEST, through)
        if (!screen.startForResult(name, request, intent)) return false
        // An extension that never says it is done would leave the app waiting for ever.
        waits.postDelayed({ giveUp(request) }, ANSWER_LIMIT)
        return true
    }

    /** Closes the extension's screen and cancels its request, unless that is over. */
    private fun giveUp(request: Long) {
        if (!screen.owes(name, request)) return
        screen.closeForResult(name, request)
        IosPlaces.kill(context, IosPlaces.EXTENSION)
        screen.news(name, request, "done", listOf("0"))
    }

    override fun activityResult(
        request: Long,
        result: Int,
        data: Intent?,
    ) = screen.news(name, request, "done", listOf(if (result == Activity.RESULT_OK) "1" else "0"))
}
