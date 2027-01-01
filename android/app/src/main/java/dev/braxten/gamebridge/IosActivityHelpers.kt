// What IosGameActivity reads about a game, and the watcher of its crash-notice pipe.
//
// Used by IosGameActivity, IosSharing and IosPhotoPicker. Uses Android Display, Looper MessageQueue, AlertDialog,
// ParcelFileDescriptor and GameIphone.kt's icon reader.
//
// Main parts, in order: the game's identifier, name, recents card, cache and report folder, its screen rules, and
// crash stop-pipe monitoring.

package dev.braxten.gamebridge

import android.app.Activity
import android.app.ActivityManager
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.IntentSender
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.os.Environment
import android.os.Looper
import android.os.MessageQueue
import android.os.ParcelFileDescriptor
import java.io.File
import kotlin.concurrent.thread

/** How wide and high the picture of a game's card in the recent apps is made. */
private const val CARD_ICON = 192

private fun plistInfo(folder: File) = runCatching { Plist.read(File(folder, "Info.plist")) as? Map<*, *> }.getOrNull()

/** The game's CFBundleIdentifier, else its folder's name (as its card's). */
internal fun iosGameId(folder: File): String =
    (plistInfo(folder)?.get("CFBundleIdentifier") as? String)?.takeIf { it.isNotBlank() } ?: folder.name

/** The name the user gave the game, else the one in its Info.plist, else its folder's. */
internal fun iosGameName(
    context: Context,
    folder: File,
): String {
    val details = plistInfo(folder)

    fun text(key: String) = (details?.get(key) as? String)?.takeIf { it.isNotBlank() }
    return IphoneGames.customName(context, iosGameId(folder))
        ?: text("CFBundleDisplayName") ?: text("CFBundleName") ?: folder.nameWithoutExtension
}

/** Gives the game's card in the recent apps its own name and picture. */
internal fun nameIosTask(
    activity: Activity,
    app: File,
    name: String,
) {
    thread(name = "ios-card") {
        val icon = plistInfo(app)?.let { Games.iphoneIcon(app, it) }
        val small = icon?.let { Bitmap.createScaledBitmap(it, CARD_ICON, CARD_ICON, true) }
        activity.runOnUiThread {
            @Suppress("DEPRECATION")
            activity.setTaskDescription(ActivityManager.TaskDescription(name, small))
        }
    }
}

/** One game's own corner of a cache folder, so that games running side by side don't touch each other's copies. */
internal fun iosCache(
    context: Context,
    folder: String,
    gameId: String,
): File {
    val own = gameId.filter { it.isLetterOrDigit() || it == '.' || it == '-' }.trim('.')
    return File(context.cacheDir, "$folder/${own.ifEmpty { "app" }}")
}

/** Where a report goes when a game stops by mistake, readable without root. */
internal fun iosReportFolder(): File =
    File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Game Bridge/logs")

/** Screen rules read from a game's Info.plist, or defaults when missing. */
internal fun iosScreenRules(
    folderPath: String?,
    held: IphoneScreen.Orientation? = null,
): IphoneScreen.Rules {
    @Suppress("UNCHECKED_CAST")
    val info = folderPath?.let { plistInfo(File(it)) } as? Map<String, Any?> ?: emptyMap()
    return IphoneScreen.rules(info, held)
}

/** Maps a game's requested screen orientation to an Android ActivityInfo orientation constant. */
internal fun iosActivityOrientation(request: IphoneScreen.Request): Int =
    when (request) {
        IphoneScreen.Request.FIXED_PORTRAIT -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        IphoneScreen.Request.FIXED_PORTRAIT_UPSIDE_DOWN -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT
        IphoneScreen.Request.SENSOR_PORTRAIT -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        IphoneScreen.Request.FIXED_LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        IphoneScreen.Request.FIXED_REVERSE_LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
        IphoneScreen.Request.SENSOR_LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        IphoneScreen.Request.USER -> ActivityInfo.SCREEN_ORIENTATION_USER
        IphoneScreen.Request.FULL_USER -> ActivityInfo.SCREEN_ORIENTATION_FULL_USER
    }

/** Starts [intent] for a result on [activity], returning false when no handler exists or access is denied. */
@Suppress("DEPRECATION")
internal fun startIosActivityForResult(
    activity: Activity,
    intent: Intent,
    requestCode: Int,
): Boolean =
    try {
        activity.startActivityForResult(intent, requestCode)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

/** Starts [sender] for a result on [activity], returning false when sending fails or no handler exists. */
@Suppress("DEPRECATION")
internal fun startIosIntentSenderForResult(
    activity: Activity,
    sender: IntentSender,
    requestCode: Int,
): Boolean =
    try {
        activity.startIntentSenderForResult(sender, requestCode, null, 0, 0, 0)
        true
    } catch (_: IntentSender.SendIntentException) {
        false
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

/** Starts [intent] on [activity], returning false when no handler exists or access is denied. */
internal fun startIosActivity(
    activity: Activity,
    intent: Intent,
): Boolean =
    try {
        activity.startActivity(intent)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

/**
 * Watches the native crash-notice file descriptor and displays a dialog on the latest live activity
 * when the game stops by mistake.
 */
internal fun watchIosStopPipe(
    currentActivity: () -> Activity?,
    name: String,
    descriptorNumber: Int,
    onCrash: () -> Unit,
): ParcelFileDescriptor? {
    if (descriptorNumber < 0) return null
    val pipe = ParcelFileDescriptor.adoptFd(descriptorNumber)
    Looper.getMainLooper().queue.addOnFileDescriptorEventListener(
        pipe.fileDescriptor,
        MessageQueue.OnFileDescriptorEventListener.EVENT_INPUT,
    ) { descriptor, _ ->
        // 1: the report was saved, 2: it couldn't be.
        onCrash()
        val saved = runCatching { java.io.FileInputStream(descriptor).read() }.getOrDefault(-1) == 1
        val live = currentActivity()?.takeIf { !it.isFinishing && !it.isDestroyed }
        if (live != null) {
            AlertDialog
                .Builder(live, android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle("$name stopped")
                .setMessage(
                    "Something went wrong in the game. Your progress up to its last save is kept." +
                        if (saved) " A report was saved in Download/Game Bridge/logs." else "",
                ).setCancelable(false)
                .setPositiveButton("OK") { _, _ ->
                    live.finishAndRemoveTask()
                    android.os.Process.killProcess(android.os.Process.myPid())
                }.show()
        } else {
            android.os.Process.killProcess(android.os.Process.myPid())
        }
        0
    }
    return pipe
}
