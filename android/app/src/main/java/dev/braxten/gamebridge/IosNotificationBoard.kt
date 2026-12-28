// Keeps each game's scheduled notifications, waits for their times with alarms, and shows them.
//
// Used by IosNotifications.kt (the game's commands) and IosNotificationAlarms.kt (alarms, buttons, phone restarts).
// Uses AlarmManager without the exact-alarm permission, NotificationManager, and a file every game's process
// shares (IosSharedStore.kt).
//
// Main parts: IosNotice (one notification), keeping and alarms, the next time of a repeat, and showing.

package dev.braxten.gamebridge

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.drawable.Icon
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.ZonedDateTime

/**
 * The last time kept, the end of the year 9999.
 *
 * A game may name any date. Times and repeats held to this can be added and multiplied without running over,
 * which would make a far-off notification due at once.
 */
private const val LATEST = 253_402_300_799_000L
private const val LATEST_YEAR = 9999

/** One notification: its game, and the words the game's side gives (notification_store.rs, `words`). */
internal class IosNotice(
    val gameId: String,
    val app: String,
    val gameName: String,
    val words: List<String>,
) {
    private fun word(place: Int) = words.getOrElse(place) { "" }

    val identifier get() = word(0)
    val title get() = word(1)
    val subtitle get() = word(2)
    val body get() = word(3)
    val hasSound get() = word(4).isNotEmpty()
    val badge get() = word(5).toIntOrNull()
    val picture get() = word(6)
    val category get() = word(7)

    /** Milliseconds since 1970 when it is next due; 0 never. */
    val fire get() = (word(9).toLongOrNull() ?: 0L).coerceIn(0, LATEST)
    val every get() = ((word(10).toDoubleOrNull() ?: 0.0) * 1000).toLong().coerceIn(0, LATEST)
    val calendar get() = word(11)
    val zone get() = word(12)

    fun at(time: Long) =
        IosNotice(
            gameId,
            app,
            gameName,
            words.mapIndexed { place, old ->
                if (place ==
                    9
                ) {
                    "$time"
                } else {
                    old
                }
            },
        )

    fun json(): String =
        JSONObject()
            .put("game", gameId)
            .put("app", app)
            .put("name", gameName)
            .put("words", JSONArray(words))
            .toString()

    companion object {
        /** How many words make a notification. */
        const val WORDS = 13

        fun read(text: String): IosNotice? =
            runCatching {
                val saved = JSONObject(text)
                val words = saved.getJSONArray("words")
                IosNotice(
                    saved.getString("game"),
                    saved.getString("app"),
                    saved.getString("name"),
                    List(words.length()) { words.getString(it) },
                )
            }.getOrNull()
    }
}

/** A button of a category. */
private class Button(
    val identifier: String,
    val title: String,
    val options: Int,
    val typing: String,
)

internal class IosNotificationBoard(
    private val context: Context,
) {
    private val kept = IosSharedStore(File(context.filesDir, "$KEPT.json"))
    private val manager = context.getSystemService(NotificationManager::class.java)
    private val alarms = context.getSystemService(AlarmManager::class.java)

    private fun key(
        gameId: String,
        identifier: String,
    ) = "$SCHEDULED$gameId$BETWEEN_WORDS$identifier"

    init {
        takeOverPreferences()
    }

    /** What earlier versions kept in preferences, which processes can't share, moves into the file once. */
    private fun takeOverPreferences() {
        if (File(context.filesDir, "$KEPT.json").isFile) return
        val old = context.getSharedPreferences(KEPT, Context.MODE_PRIVATE)
        val entries = old.all
        if (entries.isEmpty()) return
        val moved =
            kept.change { saved ->
                for ((key, value) in entries) {
                    saved.put(key, if (value is Set<*>) JSONArray(value) else value)
                }
            }
        // Busy: they stay where they are until the next time.
        if (moved != null) old.edit().clear().commit()
    }

    private fun word(key: String): String? = kept.read().optString(key).ifEmpty { null }

    private fun keep(
        key: String,
        value: String,
    ) = kept.change { it.put(key, value) }

    /** Every scheduled notification whose key starts so. */
    private fun scheduled(start: String): List<IosNotice> {
        val saved = kept.read()
        return saved
            .keys()
            .asSequence()
            .filter { it.startsWith(start) }
            .mapNotNull { IosNotice.read(saved.optString(it)) }
            .toList()
    }

    fun schedule(notice: IosNotice) {
        keep(key(notice.gameId, notice.identifier), notice.json())
        arm(notice)
    }

    fun all(gameId: String): List<IosNotice> = scheduled("$SCHEDULED$gameId$BETWEEN_WORDS")

    fun cancel(
        gameId: String,
        identifier: String,
    ) {
        alarms.cancel(alarm(gameId, identifier))
        kept.change { it.remove(key(gameId, identifier)) }
    }

    fun cancelAll(gameId: String) = all(gameId).forEach { cancel(gameId, it.identifier) }

    /** Sets the alarms of every game anew, as after a restart of the phone, which forgets them. */
    fun armAll() = scheduled(SCHEDULED).forEach(::arm)

    private fun alarm(
        gameId: String,
        identifier: String,
    ): PendingIntent {
        val intent =
            Intent(context, IosNotificationAlarms::class.java)
                .setAction(IosNotificationAlarms.DUE)
                .setData(address(gameId, identifier, ""))
                .putExtra(IosNotificationAlarms.GAME, gameId)
                .putExtra(IosNotificationAlarms.IDENTIFIER, identifier)
        return PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
    }

    /**
     * Android may put an inexact alarm off by three quarters of the wait, so a long wait is taken in steps that even
     * then end in time.
     */
    private fun arm(notice: IosNotice) {
        if (notice.fire <= 0) return
        val now = System.currentTimeMillis()
        val wait = notice.fire - now
        val time = if (wait > SHORT_WAIT) now + minOf(wait / 7 * 4, LONGEST_STEP) else notice.fire
        alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, time, alarm(notice.gameId, notice.identifier))
    }

    /** A notification's alarm or timer went off: keeps the next repeat and shows it, or hands it to the game. */
    fun cameDue(
        gameId: String,
        identifier: String,
    ) {
        val notice = word(key(gameId, identifier))?.let(IosNotice::read) ?: return
        val now = System.currentTimeMillis()
        if (notice.fire > now + EARLY) return arm(notice)
        val next = next(notice, maxOf(now, notice.fire))
        if (next == null) cancel(gameId, identifier) else schedule(notice.at(next))
        val front = IosNotifications.front
        if (front?.gameId == gameId) {
            front.due(identifier)
        } else {
            post(notice, true, notice.hasSound, true)
        }
    }

    private fun next(
        notice: IosNotice,
        after: Long,
    ): Long? {
        val next =
            when {
                // Both are at most LATEST, so neither the product nor the sum runs over.
                notice.every > 0 -> notice.fire + notice.every * ((after - notice.fire) / notice.every + 1)

                notice.calendar.isEmpty() -> null

                else -> nextMatch(notice.calendar, notice.zone, after)
            }
        return next?.takeIf { it < LATEST }
    }

    /**
     * The first time after `after` that matches `year,month,day,hour,minute,second,weekday` (empty: not given).
     * Parts finer than the finest one given start over; coarser ones that are not given match any.
     */
    private fun nextMatch(
        calendar: String,
        zoneName: String,
        after: Long,
    ): Long? {
        val parts = calendar.split(",").map { it.toIntOrNull() }
        if (parts.size != 7) return null
        val zone = runCatching { ZoneId.of(zoneName) }.getOrDefault(ZoneId.systemDefault())
        val (year, month, day) = parts
        val weekday = parts[6]
        val finest = maxOf(parts.take(6).indexOfLast { it != null }, if (weekday != null) 2 else -1)

        fun values(
            place: Int,
            all: IntRange,
        ): IntRange = parts[place]?.let { it..it } ?: if (place > finest) all.first..all.first else all

        val months = values(1, 1..12)
        val days = if (weekday != null && day == null) 1..31 else values(2, 1..31)
        if (year != null && year > LATEST_YEAR) return null
        var date: LocalDate = Instant.ofEpochMilli(after).atZone(zone).toLocalDate()
        if (year != null && year > date.year) date = LocalDate.of(year, 1, 1)
        repeat(MOST_DAYS) {
            if (year != null && date.year > year) return null
            val matches =
                (month == null || date.monthValue == month) &&
                    date.monthValue in months &&
                    date.dayOfMonth in days &&
                    (weekday == null || date.dayOfWeek.value % 7 + 1 == weekday)
            if (matches) {
                for (hour in values(3, 0..23)) {
                    for (minute in values(4, 0..59)) {
                        for (second in values(5, 0..59)) {
                            if (hour !in 0..23 || minute !in 0..59 || second !in 0..59) return null
                            val time = ZonedDateTime.of(date.atTime(hour, minute, second), zone)
                            val millis = time.toInstant().toEpochMilli()
                            if (millis > after) return millis
                        }
                    }
                }
            }
            date = date.plusDays(1)
        }
        return null
    }

    // Showing.

    /** How far this game may show notifications: "0" not, "1" quietly, "2" fully. */
    fun allow(
        gameId: String,
        level: String,
    ) {
        keep(ALLOWED + gameId, level)
    }

    fun keepCategories(
        gameId: String,
        words: List<String>,
    ) {
        keep(CATEGORIES + gameId, words.joinToString(BETWEEN_WORDS))
    }

    /** The buttons of a category and whether swiping it away is told. */
    private fun category(
        gameId: String,
        name: String,
    ): Pair<List<Button>, Boolean> {
        val words = word(CATEGORIES + gameId)?.split(BETWEEN_WORDS).orEmpty()
        var place = 0
        while (place + 3 <= words.size) {
            val options = words[place + 1].toIntOrNull() ?: 0
            val count = words[place + 2].toIntOrNull() ?: 0
            val end = place + 3 + count * 4
            if (words[place] == name && end <= words.size) {
                val buttons =
                    words.subList(place + 3, end).chunked(4).map {
                        Button(it[0], it[1], it[2].toIntOrNull() ?: 0, it[3])
                    }
                return buttons to (options and TELLS_DISMISS != 0)
            }
            place = end
        }
        return emptyList<Button>() to false
    }

    private fun address(
        gameId: String,
        identifier: String,
        action: String,
    ): Uri = Uri.fromParts("gamebridge-notification", "$gameId/$identifier/$action", null)

    /** What a tap or a button does: open the game with it, or only tell the game. */
    private fun answer(
        notice: IosNotice,
        action: String,
        opens: Boolean,
        typed: Boolean,
    ): PendingIntent {
        val change = if (typed) PendingIntent.FLAG_MUTABLE else PendingIntent.FLAG_IMMUTABLE
        val flags = change or PendingIntent.FLAG_UPDATE_CURRENT
        val data = address(notice.gameId, notice.identifier, action)
        if (opens) {
            val intent =
                Intent(context, OpenNotifiedIphoneGame::class.java)
                    .setData(data)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    .putExtra("app", notice.app)
                    .putExtra(TAPPED, notice.identifier + BETWEEN_WORDS + action)
            return PendingIntent.getActivity(context, 0, intent, flags)
        }
        val intent =
            Intent(context, IosNotificationAlarms::class.java)
                .setAction(IosNotificationAlarms.ANSWER)
                .setData(data)
                .putExtra(IosNotificationAlarms.GAME, notice.gameId)
                .putExtra(IosNotificationAlarms.IDENTIFIER, notice.identifier)
                .putExtra(IosNotificationAlarms.ACTION, action)
        return PendingIntent.getBroadcast(context, 0, intent, flags)
    }

    private fun channel(
        notice: IosNotice,
        banner: Boolean,
        sound: Boolean,
    ): String {
        val (kind, label) =
            when {
                !banner -> "quiet" to " (quiet)"
                sound -> "sound" to ""
                else -> "silent" to " (no sound)"
            }
        val id = "ios:${notice.gameId}:$kind"
        val importance = if (banner) NotificationManager.IMPORTANCE_HIGH else NotificationManager.IMPORTANCE_LOW
        val channel = NotificationChannel(id, notice.gameName + label, importance)
        if (kind == "silent") channel.setSound(null, null)
        manager.createNotificationChannel(channel)
        return id
    }

    fun post(
        notice: IosNotice,
        banner: Boolean,
        sound: Boolean,
        stays: Boolean,
    ) {
        val level = word(ALLOWED + notice.gameId) ?: "0"
        if (level == "0" || !manager.areNotificationsEnabled()) return
        val full = level == "2"
        val text = listOf(notice.subtitle, notice.body).filter { it.isNotEmpty() }.joinToString("\n")
        val made =
            Notification
                .Builder(context, channel(notice, banner && full, sound && full))
                .setSmallIcon(R.drawable.ic_launcher_foreground)
                .setContentTitle(notice.title.ifEmpty { notice.gameName })
                .setContentText(text)
                .setAutoCancel(true)
                .setShowWhen(true)
                .setContentIntent(answer(notice, DEFAULT_ACTION, true, false))
        if (notice.title.isNotEmpty()) made.setSubText(notice.gameName)
        notice.badge?.let { made.setNumber(it) }
        val picture = picture(notice.picture)
        if (picture == null) {
            made.setStyle(Notification.BigTextStyle().bigText(text))
        } else {
            made.setLargeIcon(picture)
            made.setStyle(Notification.BigPictureStyle().bigPicture(picture).setSummaryText(text))
        }
        if (!stays) made.setTimeoutAfter(BANNER_MILLIS)
        val (buttons, tellsDismiss) = category(notice.gameId, notice.category)
        if (tellsDismiss) made.setDeleteIntent(answer(notice, DISMISS_ACTION, false, false))
        val icon = Icon.createWithResource(context, R.drawable.ic_launcher_foreground)
        for (button in buttons) {
            val typed = button.typing.isNotEmpty()
            val opens = button.options and OPENS_GAME != 0
            val action =
                Notification.Action.Builder(
                    icon,
                    button.title,
                    answer(notice, button.identifier, opens, typed),
                )
            if (typed) action.addRemoteInput(RemoteInput.Builder(TYPED).setLabel(button.typing).build())
            made.addAction(action.build())
        }
        view(notice)?.let { made.addAction(Notification.Action.Builder(icon, "View", it).build()) }
        manager.notify(notice.identifier, notice.gameId.hashCode(), made.build())
    }

    /** What opens the app's own view of the notification, when an extension of it draws this category. */
    private fun view(notice: IosNotice): PendingIntent? {
        if (notice.category.isEmpty()) return null
        val extension =
            IosApps.of(context, File(notice.app))?.extensions?.firstOrNull { extension ->
                val categories = extension.attributes["UNNotificationExtensionCategory"]
                extension.point == IosApps.NOTIFICATION_CONTENT &&
                    (categories == notice.category || (categories as? List<*>)?.contains(notice.category) == true)
            } ?: return null
        val words = listOf(notice.identifier, notice.title, notice.subtitle, notice.body, notice.category)
        val intent =
            IosExtensionActivity
                .intent(context, extension.folder)
                .setData(address(notice.gameId, notice.identifier, "view"))
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                .putExtra(IosExtensionActivity.NOTIFICATION, words.joinToString(BETWEEN_WORDS))
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        return PendingIntent.getActivity(context, 0, intent, flags)
    }

    /** The attached picture, made small enough to show; its size is read before it is decoded. */
    private fun picture(path: String): Bitmap? {
        val file = File(path)
        if (path.isEmpty() || !file.isFile || file.length() > MOST_PICTURE_BYTES) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(path, bounds)
        val side = maxOf(bounds.outWidth, bounds.outHeight)
        if (side <= 0) return null
        var sample = 1
        while (side / sample > MOST_PICTURE_SIDE) sample *= 2
        return BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    fun remove(
        gameId: String,
        identifier: String,
    ) = manager.cancel(identifier, gameId.hashCode())

    /** The identifiers of the game's notifications still in Android's list. */
    fun showing(gameId: String): List<String> =
        manager.activeNotifications.filter { it.id == gameId.hashCode() }.mapNotNull { it.tag }

    /** Keeps a button pressed while the game isn't running, for its next start. */
    fun keepAnswer(
        gameId: String,
        answer: String,
    ) {
        kept.change { saved ->
            val answers = saved.optJSONArray(ANSWERS + gameId) ?: JSONArray()
            if ((0 until answers.length()).none { answers.optString(it) == answer }) answers.put(answer)
            saved.put(ANSWERS + gameId, answers)
        }
    }

    fun takeAnswers(gameId: String): Set<String> {
        if (!kept.read().has(ANSWERS + gameId)) return emptySet()
        return kept
            .change { saved ->
                val answers = saved.optJSONArray(ANSWERS + gameId) ?: JSONArray()
                saved.remove(ANSWERS + gameId)
                (0 until answers.length()).map { answers.optString(it) }.toSet()
            }.orEmpty()
    }

    private companion object {
        /** The name of the shared file and of the preferences it replaces. */
        const val KEPT = "ios-notifications"
        const val SCHEDULED = "scheduled:"
        const val ALLOWED = "allowed:"
        const val CATEGORIES = "categories:"
        const val ANSWERS = "answers:"
        const val SHORT_WAIT = 60_000L

        /** The longest one alarm waits before it is set again: thirty days. */
        const val LONGEST_STEP = 30L * 24 * 60 * 60 * 1000
        const val EARLY = 1_000L
        const val BANNER_MILLIS = 6_000L
        const val MOST_PICTURE_BYTES = 10L * 1024 * 1024
        const val MOST_PICTURE_SIDE = 1024
        const val MOST_DAYS = 366 * 9
        const val OPENS_GAME = 1 shl 2
        const val TELLS_DISMISS = 1
        const val DEFAULT_ACTION = "com.apple.UNNotificationDefaultActionIdentifier"
        const val DISMISS_ACTION = "com.apple.UNNotificationDismissActionIdentifier"
    }
}
