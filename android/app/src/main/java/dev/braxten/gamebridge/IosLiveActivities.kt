// An iPhone game's live activities as ongoing Android notifications, and its requests about its widgets.
//
// Used by IosPhoneServices.kt as the services "activities" and "widgets"; the game's side is
// ios/src/apple/services/app_widgets.rs. Uses IosWidgetStore.kt, IosWidgetDrawing.kt, IosWidgetWorker.kt (the
// picture), IosApps.kt, OpenLinkedIphoneGame.kt and res/layout/ios_activity.xml.
//
// Main parts: IosLiveActivities (the changes and the notification), and IosWidgetRequests.

package dev.braxten.gamebridge

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.widget.RemoteViews
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

internal class IosLiveActivities(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "activities"

    private val context = screen.activity.applicationContext
    private var asked = false

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        if (command != "changed" || words.size < 5) return
        val state = words[2].toIntOrNull() ?: return
        val record = IosActivityRecord(screen.app.path, words[0], words[1], state, words[3], words[4])
        when (state) {
            // A scheduled one has not started.
            PENDING -> {
                return
            }

            DISMISSED -> {
                IosWidgetStore.removeActivity(context, record.key)
                manager(context).cancel(TAG, record.key.hashCode())
            }

            else -> {
                show(record)
            }
        }
    }

    private fun show(record: IosActivityRecord) {
        askToNotify()
        IosWidgetStore.keepActivity(context, record)
        val extensions =
            IosApps
                .of(context, screen.app)
                ?.extensions
                .orEmpty()
                .filter { it.point == IosApps.WIDGET }
        IosWidgetDrawing.ask(context, extensions.map { "activity|${it.folder.path}|${record.key}" })
    }

    /** A live activity shows as a notification here, which Android shows only when the player allows. */
    private fun askToNotify() {
        val permission = Manifest.permission.POST_NOTIFICATIONS
        if (asked || screen.activity.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) return
        asked = true
        screen.activity.requestPermissions(arrayOf(permission), PERMISSION_CODE)
    }

    internal companion object {
        private const val PENDING = 0
        private const val ACTIVE = 1
        private const val DISMISSED = 3
        const val STALE = 4

        private const val TAG = "ios-activity"
        private const val CHANNEL = "ios-activities"
        private const val PERMISSION_CODE = 0x5601
        private const val LIFETIME = 8L * 60 * 60 * 1000

        private fun manager(context: Context) = context.getSystemService(NotificationManager::class.java)

        /** Shows the drawn view of an activity; one that goes on can't be swept away by accident. */
        fun post(
            context: Context,
            record: IosActivityRecord,
            picture: Bitmap,
        ) {
            val manager = manager(context)
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, "Live activities", NotificationManager.IMPORTANCE_LOW),
            )
            val open =
                Intent(context, OpenLinkedIphoneGame::class.java)
                    .setData(Uri.fromParts(TAG, record.key, null))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    .putExtra("app", record.app)
            val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            val view = RemoteViews(context.packageName, R.layout.ios_activity)
            view.setImageViewBitmap(R.id.ios_activity_picture, picture)
            val goesOn = record.state == ACTIVE || record.state == STALE
            val builder =
                Notification
                    .Builder(context, CHANNEL)
                    .setSmallIcon(R.drawable.ic_launcher_foreground)
                    .setContentTitle(iosGameName(context, File(record.app)))
                    .setStyle(Notification.DecoratedCustomViewStyle())
                    .setCustomContentView(view)
                    .setCustomBigContentView(view)
                    .setOngoing(goesOn)
                    .setOnlyAlertOnce(true)
                    .setContentIntent(PendingIntent.getActivity(context, 0, open, flags))
            // The game may be gone when it should end: iOS ends one after eight hours at the latest.
            if (goesOn) builder.setTimeoutAfter(LIFETIME)
            manager.notify(TAG, record.key.hashCode(), builder.build())
        }
    }
}

/** What the game asks about its widgets on the home screen. */
internal class IosWidgetRequests(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "widgets"

    private val context = screen.activity.applicationContext

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        if (command != "placed") return null
        val mine = IosWidgetStore.placed(context).filter { it.app == screen.app.path }
        val list = JSONArray()
        mine.forEach { list.put(JSONObject().put("kind", it.kind).put("family", it.family)) }
        return list.toString()
    }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        if (command == "reload") IosWidgetDrawing.reload(context, screen.app.path, words.firstOrNull().orEmpty())
    }
}
