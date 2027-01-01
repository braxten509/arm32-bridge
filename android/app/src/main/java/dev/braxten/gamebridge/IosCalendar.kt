// The phone's calendars for an iPhone game: reading, writing, and Android's own event editor.
//
// Used by IosPhoneServices.kt, as the phone services "calendar", "calendar_write" (an iPhone's "add events
// only") and "reminders". The game's side is ios/src/apple/services/event_kit. Uses CalendarContract.
//
// Rows travel as text: columns set apart by U+001D and records by U+001E. Android has no reminders store,
// so the game keeps those itself and "reminders" only carries its question.
// Writing an event is in IosCalendarSaving.kt.
// Main parts: reading, news of changes, saving and removing, the editor, and the two small services.

package dev.braxten.gamebridge

import android.Manifest
import android.content.ContentUris
import android.content.ContentValues
import android.content.Intent
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.database.Cursor
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.CalendarContract
import android.provider.CalendarContract.Calendars
import android.provider.CalendarContract.Events
import android.provider.CalendarContract.Instances
import android.provider.CalendarContract.Reminders

private const val COLUMN = "\u001d"
private const val RECORD = "\u001e"

/** `EKSpan`: this event, or this and those that follow. */
internal const val THIS_EVENT = "0"

/** The columns of an event as the game's side writes it. */
internal const val ID = 0
internal const val CALENDAR = 1

private fun clean(text: String?): String = text.orEmpty().replace(COLUMN, " ").replace(RECORD, " ")

private fun rows(cursor: Cursor?): String {
    val found = mutableListOf<String>()
    cursor?.use {
        while (it.moveToNext()) {
            found.add((0 until it.columnCount).joinToString(COLUMN) { place -> clean(it.getString(place)) })
        }
    }
    return found.joinToString(RECORD)
}

/** What is told of an event, after its number, start and end. */
private val EVENT_COLUMNS =
    arrayOf(
        Events.TITLE,
        Events.EVENT_LOCATION,
        Events.DESCRIPTION,
        Events.ALL_DAY,
        Events.CALENDAR_ID,
        Events.EVENT_TIMEZONE,
        Events.RRULE,
        Events.AVAILABILITY,
        Events.STATUS,
        Events.ORGANIZER,
    )

internal class IosCalendar(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "calendar"
    override val permissions = listOf(Manifest.permission.READ_CALENDAR, Manifest.permission.WRITE_CALENDAR)

    // Android's own screens need no permission.
    override val open = setOf("view", "edit")

    private val context get() = screen.appContext
    private val resolver get() = context.contentResolver
    private var watching = false

    /** What was there when the editor was opened, to tell afterwards whether it saved. */
    private class Editing(
        val id: String,
        val title: String,
        val start: String,
        /** The number of the newest event, for a new one; else the edited event as it was. */
        val before: String,
    )

    private val editing = mutableMapOf<Long, Editing>()

    private val observer =
        object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) {
                screen.news(name, 0, "changed")
            }
        }

    private fun granted(permission: String) =
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    private fun watch() {
        val reads = screen.answers.allowed(name) && granted(Manifest.permission.READ_CALENDAR)
        if (watching || !reads) return
        resolver.registerContentObserver(CalendarContract.CONTENT_URI, true, observer)
        watching = true
    }

    override fun resume() = watch()

    override fun stop() {
        if (watching) resolver.unregisterContentObserver(observer)
        watching = false
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        val word = { place: Int -> words.getOrElse(place) { "" } }
        return try {
            when (command) {
                "calendars" -> calendars()
                "events" -> between(word(0), word(1))
                "event" -> event(word(0))
                "alarms" -> alarms(word(0))
                "save" -> save(word(0))
                "remove" -> remove(word(0), word(1), word(2))
                else -> null
            }
        } catch (_: SecurityException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    private fun calendars(): String {
        watch()
        val columns =
            arrayOf(
                Calendars._ID,
                Calendars.CALENDAR_DISPLAY_NAME,
                Calendars.CALENDAR_COLOR,
                Calendars.CALENDAR_ACCESS_LEVEL,
                Calendars.ACCOUNT_NAME,
                Calendars.ACCOUNT_TYPE,
                Calendars.IS_PRIMARY,
            )
        return rows(resolver.query(Calendars.CONTENT_URI, columns, null, null, Calendars._ID))
    }

    /** Every occurrence between two times, in milliseconds. */
    private fun between(
        begin: String,
        end: String,
    ): String {
        watch()
        val uri = Instances.CONTENT_URI.buildUpon()
        ContentUris.appendId(uri, begin.toLong())
        ContentUris.appendId(uri, end.toLong())
        val columns = arrayOf(Instances.EVENT_ID, Instances.BEGIN, Instances.END) + EVENT_COLUMNS
        return rows(resolver.query(uri.build(), columns, null, null, Instances.BEGIN))
    }

    private fun event(id: String): String {
        val columns = arrayOf(Events._ID, Events.DTSTART, Events.DTEND) + EVENT_COLUMNS + Events.DURATION
        return rows(
            resolver.query(
                eventUri(id) ?: return "",
                columns,
                "${Events.DELETED} = 0",
                null,
                null,
            ),
        )
    }

    private fun alarms(id: String): String =
        rows(
            resolver.query(
                Reminders.CONTENT_URI,
                arrayOf(Reminders.MINUTES),
                "${Reminders.EVENT_ID} = ?",
                arrayOf(id),
                null,
            ),
        )

    private fun eventUri(id: String): Uri? =
        id.toLongOrNull()?.let { ContentUris.withAppendedId(Events.CONTENT_URI, it) }

    /**
     * Writes an event as the game has it, followed (after U+001E) by the event as the game read it: id (empty
     * for a new one), calendar, title, location, notes, start, end, whole days, time zone, repeat rule,
     * availability, minutes of the alarms, then span and the occurrence's start. Answers with the event's
     * number. Only what differs from what was read is written, in one batch.
     */
    private fun save(payload: String): String? {
        if (!granted(Manifest.permission.WRITE_CALENDAR)) return null
        val records = payload.split(RECORD)
        val columns = records[0].split(COLUMN).toMutableList()
        val before = records.getOrElse(1) { "" }.split(COLUMN)
        val id = columns.getOrElse(ID) { "" }
        // A game that may only add makes new events, in a calendar it isn't told of.
        if (!screen.answers.allowed(name)) {
            if (id.isNotEmpty()) return null
            columns[CALENDAR] = mainCalendar() ?: return null
        }
        return IosCalendarSaving(resolver, columns, before).save()?.toString()
    }

    /** The calendar new events go to: the main one, else the first that can be written. */
    private fun mainCalendar(): String? =
        resolver
            .query(
                Calendars.CONTENT_URI,
                arrayOf(Calendars._ID),
                "${Calendars.CALENDAR_ACCESS_LEVEL} >= ${Calendars.CAL_ACCESS_CONTRIBUTOR}",
                null,
                "${Calendars.IS_PRIMARY} DESC, ${Calendars._ID}",
            )?.use { if (it.moveToFirst()) it.getString(0) else null }

    private fun repeats(id: String): Boolean =
        resolver
            .query(eventUri(id) ?: return false, arrayOf(Events.RRULE), null, null, null)
            ?.use { it.moveToFirst() && !it.getString(0).isNullOrEmpty() } ?: false

    private fun remove(
        id: String,
        span: String,
        occurrence: String,
    ): String? {
        if (!granted(Manifest.permission.WRITE_CALENDAR)) return null
        val uri = eventUri(id) ?: return null
        val begin = occurrence.toLongOrNull()
        val done =
            if (begin == null || !repeats(id)) {
                resolver.delete(uri, null, null) > 0
            } else if (span == THIS_EVENT) {
                val values = ContentValues()
                values.put(Events.ORIGINAL_INSTANCE_TIME, begin)
                values.put(Events.STATUS, Events.STATUS_CANCELED)
                val exception = ContentUris.withAppendedId(Events.CONTENT_EXCEPTION_URI, id.toLong())
                resolver.insert(exception, values) != null
            } else {
                endBefore(uri, begin)
            }
        return if (done) "1" else null
    }

    /** Ends a repeating event just before one of its occurrences. */
    private fun endBefore(
        uri: Uri,
        begin: Long,
    ): Boolean {
        val columns = arrayOf(Events.RRULE, Events.DTSTART, Events.DURATION)
        resolver.query(uri, columns, null, null, null)?.use {
            if (!it.moveToFirst()) return false
            if (it.getLong(1) >= begin) return resolver.delete(uri, null, null) > 0
            val parts =
                it.getString(0).orEmpty().split(";").filterNot { part ->
                    part.startsWith("UNTIL=") || part.startsWith("COUNT=")
                }
            val until =
                java.time.format.DateTimeFormatter
                    .ofPattern("yyyyMMdd'T'HHmmss'Z'")
                    .withZone(java.time.ZoneOffset.UTC)
                    .format(java.time.Instant.ofEpochMilli(begin - 1000))
            val values = ContentValues()
            values.put(Events.RRULE, (parts + "UNTIL=$until").joinToString(";"))
            values.put(Events.DTSTART, it.getLong(1))
            values.put(Events.DURATION, it.getString(2))
            return resolver.update(uri, values, null, null) > 0
        }
        return false
    }

    /**
     * Android's editor, which needs no permission: "edit" with id, title, location, notes, start, end, whole
     * days and repeat rule; "view" with an id.
     */
    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        val word = { place: Int -> words.getOrElse(place) { "" } }
        val intent =
            when (command) {
                "view" -> Intent(Intent.ACTION_VIEW, eventUri(word(0)) ?: Events.CONTENT_URI)
                "edit" -> editor(word)
                else -> return
            }
        if (command == "edit") {
            val reads = reads()
            val before =
                when {
                    !reads -> ""
                    word(0).isEmpty() -> newest()
                    else -> event(word(0))
                }
            editing[request] = Editing(word(0), word(1), word(4), before)
        }
        if (!screen.startForResult(name, request, intent)) screen.news(name, request, "cancelled")
    }

    private fun editor(word: (Int) -> String): Intent {
        val existing = eventUri(word(0))
        val intent =
            if (existing !=
                null
            ) {
                Intent(Intent.ACTION_EDIT, existing)
            } else {
                Intent(Intent.ACTION_INSERT, Events.CONTENT_URI)
            }
        intent.putExtra(Events.TITLE, word(1))
        intent.putExtra(Events.EVENT_LOCATION, word(2))
        intent.putExtra(Events.DESCRIPTION, word(3))
        word(4).toLongOrNull()?.let { intent.putExtra(CalendarContract.EXTRA_EVENT_BEGIN_TIME, it) }
        word(5).toLongOrNull()?.let { intent.putExtra(CalendarContract.EXTRA_EVENT_END_TIME, it) }
        intent.putExtra(CalendarContract.EXTRA_EVENT_ALL_DAY, word(6) == "1")
        if (word(7).isNotEmpty()) intent.putExtra(Events.RRULE, word(7))
        return intent
    }

    private fun reads() = screen.answers.allowed(name) && granted(Manifest.permission.READ_CALENDAR)

    /** Android's editor says nothing of what was done, so the calendar is looked at afterwards. */
    override fun activityResult(
        request: Long,
        result: Int,
        data: Intent?,
    ) {
        val was = editing.remove(request) ?: return screen.news(name, request, "closed")
        // A game that may not read learns nothing: an iPhone's editor tells it "saved" and no more.
        if (!reads()) return screen.news(name, request, "saved")
        val saved =
            if (was.id.isEmpty()) {
                // Only an event made since the editor opened can be this one.
                find(
                    "${Events.TITLE} = ? AND ${Events.DTSTART} = ? AND ${Events._ID} > ?",
                    arrayOf(was.title, was.start, was.before.ifEmpty { "0" }),
                )
            } else {
                val now = event(was.id)
                if (now.isEmpty()) return screen.news(name, request, "deleted")
                was.id.takeIf { now != was.before }
            }
        if (saved == null) {
            screen.news(name, request, "closed")
        } else {
            screen.news(name, request, "saved", listOf(saved))
        }
    }

    private fun newest(): String = find("1 = 1", emptyArray()).orEmpty()

    /** The newest event that matches. */
    private fun find(
        where: String,
        words: Array<String>,
    ): String? =
        resolver
            .query(
                Events.CONTENT_URI,
                arrayOf(Events._ID),
                "$where AND ${Events.DELETED} = 0",
                words,
                "${Events._ID} DESC",
            )?.use { if (it.moveToFirst()) it.getString(0) else null }
}

/**
 * Asks to add events only. Android has to read the calendars to know where to add, so both permissions are
 * asked (one question); the game still sees nothing.
 */
internal class IosCalendarAdding : PhoneService {
    override val name = "calendar_write"
    override val permissions = listOf(Manifest.permission.READ_CALENDAR, Manifest.permission.WRITE_CALENDAR)
}

/** The game's reminders are its own: only the question is asked. */
internal class IosReminders : PhoneService {
    override val name = "reminders"
}
