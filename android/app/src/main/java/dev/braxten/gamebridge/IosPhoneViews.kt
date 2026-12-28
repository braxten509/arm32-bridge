// What Android itself draws among an iPhone game's pictures: its web pages.
// Used by IosGameActivity.kt, which passes on the game's commands and the screen's life. Uses IosWebPages.kt;
// IosPictureDrawing.kt draws them.
// Main parts: IosWebNatives (the game's side), start, webPage, leaving and coming back.

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Context
import android.view.ViewGroup

/** The game's side of web pages (ios/src/loader/android_web.rs). */
internal object IosWebNatives {
    /** Tells before the game starts that this phone has a web viewer. */
    external fun available()

    external fun news(
        token: Long,
        kind: String,
        words: String,
    )

    external fun request(
        token: Long,
        address: String,
        method: String,
        isPage: Boolean,
        headers: String,
    ): ByteArray?
}

/** Made once the game asks for them, as most games never do. Runs on the screen's own thread. */
internal class IosPhoneViews(
    private val activity: Activity,
    private val pictures: IosPicturesView,
    private val screen: ViewGroup,
) {
    private var gameId = ""
    val pages get() = pictures.pages

    /** Tells the game, just before it starts, what this phone has. */
    fun start(
        context: Context,
        gameId: String,
    ) {
        this.gameId = gameId
        if (IosWebPages.available(context)) IosWebNatives.available()
    }

    fun webPage(
        token: Long,
        command: String,
        words: String,
    ) {
        val news = IosWebNews(IosWebNatives::news, IosWebNatives::request)
        val pages =
            pictures.pages ?: IosWebPages(activity, pictures, screen, gameId, news).also { pictures.pages = it }
        pages.command(token, command, words.split(IosWebPages.BETWEEN))
    }

    fun leave() {
        pages?.leave()
    }

    fun comeBack() {
        pages?.comeBack()
    }

    fun close() {
        pages?.close()
    }
}
