// Sharing for an iPhone game, as the phone service "share", through Android's own apps and screens.
//
// These are the share sheet, the mail and message apps, "open with" and the file screens.
// Used by IosPhoneServices.kt. The game's side is ios/src/apple/screens/controls/phone_share.rs and its users.
// Uses the app's FileProvider: other apps only ever read copies in the cache's "shared" folder.
//
// Main parts: the commands, choosers, mail and messages, the file screens, and copying files.

package dev.braxten.gamebridge

import android.app.Activity
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ComponentName
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.provider.Telephony
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread

internal class IosSharing(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "share"

    private val context get() = screen.appContext
    private val main = Handler(Looper.getMainLooper())

    /** What each request that is out waits for. */
    private val waiting = mutableMapOf<Long, String>()

    /** The app chosen in the chooser of each request. */
    private val chosen = mutableMapOf<Long, ComponentName>()

    /** The files each export request writes. */
    private val exports = mutableMapOf<Long, List<File>>()
    private var listener: BroadcastReceiver? = null

    override fun start() {
        // Copies an app may still have been reading last time.
        thread(name = "ios-share-clean") { shared().deleteRecursively() }
    }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        waiting[request] = command
        // Whatever goes wrong, such as more text than Android passes on, the game hears that it failed.
        val opened =
            runCatching {
                when (command) {
                    "share" -> share(request, words)
                    "view" -> view(request, words)
                    "mail" -> mail(request, words)
                    "message" -> message(request, words)
                    "pick" -> pick(request, words)
                    "export" -> export(request, words.filter { it.isNotEmpty() })
                    else -> false
                }
            }.getOrDefault(false)
        if (!opened) answer(request, "failed")
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        val can =
            when (command) {
                "can_mail" -> resolves(Intent(Intent.ACTION_SENDTO, Uri.parse("mailto:")))
                "can_text" -> resolves(Intent(Intent.ACTION_SENDTO, Uri.parse("smsto:")))
                "can_view" -> words.size >= 2 && resolves(viewing(Uri.parse("content://x/y"), words[1]))
                else -> return null
            }
        return if (can) "1" else "0"
    }

    private fun answer(
        request: Long,
        event: String,
        words: List<String> = emptyList(),
    ) {
        waiting.remove(request)
        chosen.remove(request)
        exports.remove(request)
        screen.news(name, request, event, words)
    }

    override fun stop() {
        listener?.let { context.unregisterReceiver(it) }
        listener = null
    }

    private fun resolves(intent: Intent): Boolean =
        context.packageManager.resolveActivity(intent, PackageManager.ResolveInfoFlags.of(0)) != null

    // Choosers.

    /** Shows Android's chooser for `intent`, and hears which app the player took. */
    private fun choose(
        request: Long,
        intent: Intent,
    ): Boolean {
        if (listener == null) {
            val receiver =
                object : BroadcastReceiver() {
                    override fun onReceive(
                        context: Context,
                        intent: Intent,
                    ) {
                        val app = intent.getParcelableExtra(Intent.EXTRA_CHOSEN_COMPONENT, ComponentName::class.java)
                        app?.let { chosen[intent.getLongExtra(REQUEST, 0)] = it }
                    }
                }
            context.registerReceiver(receiver, IntentFilter(chosenNews()), Context.RECEIVER_NOT_EXPORTED)
            listener = receiver
        }
        val told = Intent(chosenNews()).setPackage(context.packageName).putExtra(REQUEST, request)
        val flags = PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val back = PendingIntent.getBroadcast(context, request.toInt(), told, flags)
        return screen.startForResult(name, request, Intent.createChooser(intent, null, back.intentSender))
    }

    /** Each game hears only of its own chooser, also with another game's one open. */
    private fun chosenNews() = "$CHOSEN.${screen.gameId}"

    /** Apple's name for the kind of app, or else the app's own. */
    private fun activityType(app: ComponentName): String =
        when {
            handles(app, Uri.parse("mailto:")) -> "com.apple.UIKit.activity.Mail"
            handles(app, Uri.parse("smsto:")) -> "com.apple.UIKit.activity.Message"
            else -> app.packageName
        }

    private fun handles(
        app: ComponentName,
        uri: Uri,
    ): Boolean = resolves(Intent(Intent.ACTION_SENDTO, uri).setPackage(app.packageName))

    /** Puts the copies on a send intent, readable by the app that gets it. */
    private fun attach(
        intent: Intent,
        files: List<Uri>,
    ) {
        if (files.isEmpty()) return
        intent.type = mimeOf(files)
        if (files.size == 1) {
            intent.putExtra(Intent.EXTRA_STREAM, files.first())
        } else {
            intent.action = Intent.ACTION_SEND_MULTIPLE
            intent.putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(files))
        }
        val clip = ClipData.newRawUri("", files.first())
        files.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
        intent.clipData = clip
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }

    private fun share(
        request: Long,
        words: List<String>,
    ): Boolean {
        val count = words.firstOrNull()?.toIntOrNull() ?: return false
        val texts = words.drop(1).take(count)
        val intent = Intent(Intent.ACTION_SEND).setType("text/plain")
        if (texts.isNotEmpty()) intent.putExtra(Intent.EXTRA_TEXT, texts.joinToString("\n"))
        attach(intent, lend(request, words.drop(1 + count)))
        return choose(request, intent)
    }

    private fun viewing(
        uri: Uri,
        mime: String,
    ) = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)

    private fun view(
        request: Long,
        words: List<String>,
    ): Boolean {
        val file = lend(request, words.take(1)).firstOrNull() ?: return false
        return choose(request, viewing(file, words.getOrElse(1) { "*/*" }))
    }

    // Mail and messages.

    private fun addresses(list: String) = list.split(",").filter { it.isNotEmpty() }.toTypedArray()

    private fun mail(
        request: Long,
        words: List<String>,
    ): Boolean {
        if (words.size < 6) return false
        val (subject, isHtml, body, to, copies) = words
        val blindCopies = words[5]
        val intent =
            Intent(Intent.ACTION_SEND)
                .setType("message/rfc822")
                .putExtra(Intent.EXTRA_EMAIL, addresses(to))
                .putExtra(Intent.EXTRA_CC, addresses(copies))
                .putExtra(Intent.EXTRA_BCC, addresses(blindCopies))
                .putExtra(Intent.EXTRA_SUBJECT, subject)
        if (isHtml == "1") {
            intent.putExtra(
                Intent.EXTRA_TEXT,
                android.text.Html
                    .fromHtml(body, 0)
                    .toString(),
            )
            intent.putExtra(Intent.EXTRA_HTML_TEXT, body)
        } else {
            intent.putExtra(Intent.EXTRA_TEXT, body)
        }
        attach(intent, lend(request, words.drop(6)))
        // Only mail apps.
        intent.selector = Intent(Intent.ACTION_SENDTO, Uri.parse("mailto:"))
        return screen.startForResult(name, request, intent)
    }

    private fun message(
        request: Long,
        words: List<String>,
    ): Boolean {
        if (words.size < 3) return false
        val (body, subject, recipients) = words
        val numbers = addresses(recipients).joinToString(";")
        val files = lend(request, words.drop(3))
        val intent =
            if (files.isEmpty()) {
                Intent(Intent.ACTION_SENDTO, Uri.fromParts("smsto", numbers, null))
            } else {
                Intent(Intent.ACTION_SEND).also {
                    attach(it, files)
                    it.setPackage(Telephony.Sms.getDefaultSmsPackage(context))
                    it.putExtra("address", numbers)
                }
            }
        intent.putExtra("sms_body", body)
        if (subject.isNotEmpty()) intent.putExtra("subject", subject)
        return screen.startForResult(name, request, intent)
    }

    // The file screens.

    private fun pick(
        request: Long,
        words: List<String>,
    ): Boolean {
        val kinds = words.drop(1).filter { it.isNotEmpty() }
        val intent =
            Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType(kinds.singleOrNull() ?: "*/*")
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, words.firstOrNull() == "1")
        if (kinds.size > 1 && "*/*" !in kinds) intent.putExtra(Intent.EXTRA_MIME_TYPES, kinds.toTypedArray())
        return screen.startForResult(name, request, intent)
    }

    /** One file goes where the player says; several go into a folder the player picks. */
    private fun export(
        request: Long,
        paths: List<String>,
    ): Boolean {
        val files = paths.mapNotNull(::ours)
        if (files.isEmpty()) return false
        exports[request] = files
        val intent =
            if (files.size == 1) {
                Intent(Intent.ACTION_CREATE_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType(mimeOfName(files.first().name))
                    .putExtra(Intent.EXTRA_TITLE, files.first().name)
            } else {
                Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
            }
        return screen.startForResult(name, request, intent)
    }

    override fun activityResult(
        request: Long,
        result: Int,
        data: Intent?,
    ) {
        val command = waiting[request] ?: return
        val ok = result == Activity.RESULT_OK
        when (command) {
            "share", "view" -> {
                val app = chosen[request]
                if (app == null) {
                    answer(request, "closed")
                } else {
                    val kind = if (command == "view") app.packageName else activityType(app)
                    answer(request, "done", listOf(kind))
                }
            }

            "pick" -> {
                val uris = if (ok) documents(data) else emptyList()
                // Files can be large, so copying stays off the main thread.
                thread(name = "ios-file-copy") {
                    val paths = uris.mapIndexedNotNull { place, uri -> copyIn(request, place, uri) }
                    main.post {
                        answer(request, if (paths.isEmpty()) "closed" else "picked", paths)
                    }
                }
            }

            "export" -> {
                val place = data?.data?.takeIf { it.scheme == ContentResolver.SCHEME_CONTENT }
                val files = exports[request].orEmpty()
                if (!ok || place == null) {
                    answer(request, "closed")
                } else {
                    thread(name = "ios-file-export") {
                        val written = write(files, place)
                        main.post { answer(request, if (written) "done" else "failed") }
                    }
                }
            }

            // Mail and message apps never say whether anything was sent.
            else -> {
                answer(request, "closed")
            }
        }
    }

    // Copying files.

    private fun shared() = iosCache(context, "shared", screen.gameId)

    /**
     * The documents an answer of Android's file screen names.
     *
     * The answering app fills this in, so only addresses of shared content count: an item may carry none, or
     * one that names a file of Game Bridge's own.
     */
    private fun documents(data: Intent?): List<Uri> {
        val many = data?.clipData
        val named =
            if (many != null) {
                (0 until many.itemCount).mapNotNull { many.getItemAt(it).uri }
            } else {
                listOfNotNull(data?.data)
            }
        return named.filter { it.scheme == ContentResolver.SCHEME_CONTENT }
    }

    /** The file, if it is one of the game's own: its folder, its app, or what it picked. */
    private fun ours(path: String): File? {
        val file = runCatching { File(path).canonicalFile }.getOrNull() ?: return null
        val places = listOf(screen.home, screen.app, iosCache(context, "picked", screen.gameId))
        val inside = places.any { file.path.startsWith(it.canonicalPath + File.separator) }
        return file.takeIf { inside && it.isFile }
    }

    /** Copies of the game's files that another app may be let read. */
    private fun lend(
        request: Long,
        paths: List<String>,
    ): List<Uri> =
        paths.mapNotNull(::ours).mapIndexedNotNull { place, file ->
            val copy = File(shared(), "$request/$place/${file.name}")
            try {
                file.copyTo(copy, overwrite = true)
                FileProvider.getUriForFile(context, context.packageName + ".photos", copy)
            } catch (_: IOException) {
                null
            }
        }

    private fun mimeOfName(name: String): String =
        MimeTypeMap.getSingleton().getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase())
            ?: "application/octet-stream"

    /** One kind for all, or as much of it as they share. */
    private fun mimeOf(files: List<Uri>): String {
        val kinds = files.map { mimeOfName(it.lastPathSegment.orEmpty()) }.distinct()
        val families = kinds.map { it.substringBefore('/') }.distinct()
        return kinds.singleOrNull() ?: families.singleOrNull()?.let { "$it/*" } ?: "*/*"
    }

    /** A copy of the document for the game, or null when the app that holds it gives none. */
    private fun copyIn(
        request: Long,
        place: Int,
        uri: Uri,
    ): String? =
        // Another app answers for the document, and may fail in any way.
        runCatching {
            val columns = arrayOf(OpenableColumns.DISPLAY_NAME)
            val shown =
                context.contentResolver.query(uri, columns, null, null, null)?.use {
                    if (it.moveToFirst()) it.getString(0) else null
                }
            val named =
                shown
                    ?.replace('/', '_')
                    ?.replace('\n', '_')
                    ?.takeUnless { it.isBlank() || it == "." || it == ".." } ?: "picked"
            val file = File(iosCache(context, "picked", screen.gameId), "file-$request/$place/$named")
            file.parentFile?.mkdirs()
            context.contentResolver.openInputStream(uri)?.use { input ->
                file.outputStream().use { input.copyTo(it) }
                file.path
            }
        }.getOrNull()

    private fun write(
        files: List<File>,
        place: Uri,
    ): Boolean =
        runCatching {
            for (file in files) {
                val target =
                    if (files.size == 1) {
                        place
                    } else {
                        val folder =
                            DocumentsContract.buildDocumentUriUsingTree(
                                place,
                                DocumentsContract.getTreeDocumentId(place),
                            )
                        DocumentsContract.createDocument(
                            context.contentResolver,
                            folder,
                            mimeOfName(file.name),
                            file.name,
                        ) ?: throw IOException("no place for ${file.name}")
                    }
                val output = context.contentResolver.openOutputStream(target, "wt") ?: throw IOException("can't write")
                output.use { out -> file.inputStream().use { it.copyTo(out) } }
            }
        }.isSuccess

    private companion object {
        const val CHOSEN = "dev.braxten.gamebridge.SHARE_CHOSEN"
        const val REQUEST = "request"
    }
}
