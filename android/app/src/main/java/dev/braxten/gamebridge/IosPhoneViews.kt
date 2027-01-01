// What Android itself draws among an iPhone game's pictures: its web pages and the camera's live picture.
// Used by IosGameActivity.kt, which passes on the game's commands and the screen's life. Uses IosWebPages.kt and
// IosCamera.kt; IosPictureDrawing.kt draws them.
// Main parts: IosWebNatives and IosCameraNatives (the game's side), start, webPage, camera, leaving and coming back.

package dev.braxten.gamebridge

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.Image
import android.view.ViewGroup
import java.nio.ByteBuffer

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

    external fun requestRead(
        streamId: Long,
        buffer: ByteArray,
        offset: Int,
        length: Int,
    ): Int

    external fun requestClose(streamId: Long)

    external fun stageBody(
        token: Long,
        bodyId: Long,
        documentId: Long,
        origin: String,
        method: String,
        address: String,
        contentType: String,
        bytes: ByteArray,
    ): Boolean

    external fun refuseBody(
        token: Long,
        bodyId: Long,
    )

    external fun dropBody(
        token: Long,
        bodyId: Long,
    )

    external fun clearDocumentBodies(
        token: Long,
        documentId: Long,
    )

    external fun recordCredentials(
        token: Long,
        documentId: Long,
        origin: String,
        method: String,
        address: String,
        mode: String,
    )
}

/** The game's side of the camera (ios/src/loader/android_camera.rs). */
internal object IosCameraNatives {
    /** Tells before the game starts which cameras the phone has (IosCameraList.all). */
    external fun available(
        cameras: String,
        allowed: Boolean,
    )

    external fun answer(allowed: Boolean)

    external fun frame(
        session: Long,
        time: Long,
        width: Int,
        height: Int,
        luma: ByteBuffer,
        lumaRow: Int,
        blue: ByteBuffer,
        red: ByteBuffer,
        colorRow: Int,
        colorStep: Int,
    )

    external fun photo(
        number: Long,
        jpeg: ByteArray?,
    )

    external fun failed(
        session: Long,
        problem: String,
    )

    external fun away(
        session: Long,
        away: Boolean,
    )

    external fun exposure(
        session: Long,
        seconds: Double,
        sensitivity: Int,
        aperture: Float,
    )

    fun picture(
        session: Long,
        time: Long,
        picture: Image,
    ) {
        val (luma, blue, red) = picture.planes
        val (wide, high) = picture.width to picture.height
        frame(
            session,
            time,
            wide,
            high,
            luma.buffer,
            luma.rowStride,
            blue.buffer,
            red.buffer,
            blue.rowStride,
            blue.pixelStride,
        )
    }
}

/** Each is made once the game asks for it, as most games never do. Runs on the screen's own thread. */
internal class IosPhoneViews(
    private val activity: Activity,
    private val pictures: IosPicturesView,
    private val screen: ViewGroup,
) {
    companion object {
        /** Whether a path in the picture list is something Android draws itself. */
        fun draws(path: String) = path.startsWith(IosWebPages.PATH) || path.startsWith(IosCamera.PATH)
    }

    private var gameId = ""
    private var isAway = false
    private var isClosed = false
    val pages get() = pictures.pages

    /** Tells the game, just before it starts, what this phone has. */
    fun start(
        context: Context,
        gameId: String,
    ) {
        this.gameId = gameId
        if (IosWebPages.available(context)) IosWebNatives.available()
        IosCameraNatives.available(IosCameraList.all(context), IosCameraList.allowed(context))
    }

    fun webPage(
        token: Long,
        command: String,
        words: String,
    ) {
        if (isClosed) return
        val news =
            IosWebNews(
                IosWebNatives::news,
                IosWebNatives::request,
                IosWebNatives::requestRead,
                IosWebNatives::requestClose,
                IosWebNatives::stageBody,
                IosWebNatives::refuseBody,
                IosWebNatives::dropBody,
                IosWebNatives::clearDocumentBodies,
                IosWebNatives::recordCredentials,
            )
        val pages =
            pictures.pages ?: IosWebPages(activity, pictures, screen, gameId, news).also { pictures.pages = it }
        pages.command(token, command, words.split(IosWebPages.BETWEEN))
    }

    fun camera(
        command: String,
        words: String,
    ) {
        if (isClosed) return
        val news =
            IosCameraNatives.run { IosCameraNews(::answer, ::picture, ::photo, ::failed, ::away, ::exposure) }
        val camera =
            pictures.phoneCamera ?: IosCamera(activity, pictures, news, isAway).also { pictures.phoneCamera = it }
        camera.command(command, words.split(IosWebPages.BETWEEN))
    }

    /** Takes Android's answer to a permission question if it belongs to web pages or the camera. */
    fun answered(request: Int) =
        pictures.pages?.answered(request) == true || pictures.phoneCamera?.answered(request) == true

    /** Takes Android's activity result if it belongs to a web page's file chooser. */
    fun activityResult(
        request: Int,
        result: Int,
        data: Intent?,
    ) = pictures.pages?.activityResult(request, result, data) == true

    fun leave() {
        isAway = true
        pages?.leave()
        pictures.phoneCamera?.leave()
    }

    fun comeBack() {
        isAway = false
        pages?.comeBack()
        pictures.phoneCamera?.comeBack()
    }

    fun close() {
        isClosed = true
        pages?.close()
        pictures.phoneCamera?.close()
    }
}
