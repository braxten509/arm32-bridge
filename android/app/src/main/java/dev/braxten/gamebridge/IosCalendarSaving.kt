// Writing one event of an iPhone game into the phone's calendar, changing no more than the game changed.
//
// Used by IosCalendar.kt, which has checked that the game may. The event comes as columns of text, as the
// game has it and as it read it; what is the same in both is left alone, and everything goes in one batch.
//
// Main parts: a new event, one occurrence of a repeating one, "this and future" (the series is cut in two),
// any other change, and the alarms.

package dev.braxten.gamebridge

import android.content.ContentProviderOperation
import android.content.ContentProviderResult
import android.content.ContentResolver
import android.content.ContentUris
import android.content.ContentValues
import android.content.OperationApplicationException
import android.os.RemoteException
import android.provider.CalendarContract
import android.provider.CalendarContract.Events
import android.provider.CalendarContract.Instances
import android.provider.CalendarContract.Reminders
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter

private const val TITLE = 2
private const val LOCATION = 3
private const val NOTES = 4
private const val START = 5
private const val END = 6
private const val ALL_DAY = 7
private const val ZONE = 8
private const val RULE = 9
private const val AVAILABILITY = 10
private const val ALARMS = 11
private const val SPAN = 12
private const val OCCURRENCE = 13

/** What a later half of a series takes over from the series it is cut from. */
private val COPIED =
    arrayOf(
        Events.CALENDAR_ID,
        Events.TITLE,
        Events.EVENT_LOCATION,
        Events.DESCRIPTION,
        Events.ALL_DAY,
        Events.EVENT_TIMEZONE,
        Events.AVAILABILITY,
        Events.DURATION,
        Events.RRULE,
        Events.DTSTART,
    )

internal class IosCalendarSaving(
    private val resolver: ContentResolver,
    private val now: List<String>,
    private val before: List<String>,
) {
    private fun word(place: Int) = now.getOrElse(place) { "" }

    private fun changed(place: Int) = word(place) != before.getOrElse(place) { "" }

    private fun minutes(text: String) = text.split(",").mapNotNull { it.toIntOrNull() }.sorted()

    /** The saved event's number, or null when nothing could be written. */
    fun save(): Long? {
        val start = word(START).toLongOrNull() ?: return null
        val end = word(END).toLongOrNull() ?: return null
        val length = "P${(end - start) / 1000}S"
        val id = word(ID)
        if (id.isEmpty()) return make(start, end, length)
        val number = id.toLongOrNull() ?: return null
        val series = read(number) ?: return null
        val repeats = !series.getAsString(Events.RRULE).isNullOrEmpty()
        val occurrence = word(OCCURRENCE).toLongOrNull()
        return when {
            repeats && occurrence != null && word(SPAN) == THIS_EVENT -> {
                oneOccurrence(number, occurrence, length)
            }

            repeats && occurrence != null && occurrence > series.getAsLong(Events.DTSTART) -> {
                cut(number, series, occurrence, length)
            }

            else -> {
                change(number, start, end, length)
            }
        }
    }

    private fun read(number: Long): ContentValues? {
        val uri = ContentUris.withAppendedId(Events.CONTENT_URI, number)
        return resolver.query(uri, COPIED, "${Events.DELETED} = 0", null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return null
            ContentValues().also { values ->
                COPIED.forEachIndexed { place, column ->
                    if (!cursor.isNull(place)) values.put(column, cursor.getString(place))
                }
            }
        }
    }

    /** The words, whole days, time zone and availability that differ from what was read. */
    private fun words(): ContentValues {
        val values = ContentValues()
        if (changed(TITLE)) values.put(Events.TITLE, word(TITLE))
        if (changed(LOCATION)) values.put(Events.EVENT_LOCATION, word(LOCATION))
        if (changed(NOTES)) values.put(Events.DESCRIPTION, word(NOTES))
        val wholeDays = word(ALL_DAY) == "1"
        if (changed(ALL_DAY)) values.put(Events.ALL_DAY, if (wholeDays) 1 else 0)
        if (changed(ZONE) || changed(ALL_DAY)) {
            values.put(Events.EVENT_TIMEZONE, if (wholeDays) "UTC" else word(ZONE))
        }
        if (changed(AVAILABILITY)) {
            word(AVAILABILITY).toIntOrNull()?.takeIf { it >= 0 }?.let { values.put(Events.AVAILABILITY, it) }
        }
        return values
    }

    /** A single event keeps its end, a repeating one its length and rule. */
    private fun putTimes(
        values: ContentValues,
        start: Long,
        end: Long,
        length: String,
        rule: String,
    ) {
        values.put(Events.DTSTART, start)
        if (rule.isEmpty()) {
            values.put(Events.DTEND, end)
            values.putNull(Events.RRULE)
            values.putNull(Events.DURATION)
        } else {
            values.put(Events.RRULE, rule)
            values.put(Events.DURATION, length)
            values.putNull(Events.DTEND)
        }
    }

    private fun timeChanged() = changed(START) || changed(END) || changed(ALL_DAY)

    private fun make(
        start: Long,
        end: Long,
        length: String,
    ): Long? {
        val values = words()
        word(CALENDAR).toLongOrNull()?.let { values.put(Events.CALENDAR_ID, it) }
        putTimes(values, start, end, length, word(RULE))
        val batch = arrayListOf(ContentProviderOperation.newInsert(Events.CONTENT_URI).withValues(values).build())
        minutes(word(ALARMS)).forEach { batch.add(alarm(it).withValueBackReference(Reminders.EVENT_ID, 0).build()) }
        return apply(batch)?.get(0)?.uri?.let { ContentUris.parseId(it) }
    }

    private fun oneOccurrence(
        number: Long,
        occurrence: Long,
        length: String,
    ): Long? {
        val values = words()
        if (timeChanged()) {
            values.put(Events.DTSTART, word(START).toLong())
            values.put(Events.DURATION, length)
        }
        val alarms = minutes(word(ALARMS))
        val rings = alarms != minutes(before.getOrElse(ALARMS) { "" })
        if (values.size() == 0 && !rings) return number
        values.put(Events.ORIGINAL_INSTANCE_TIME, occurrence)
        val uri = ContentUris.withAppendedId(Events.CONTENT_EXCEPTION_URI, number)
        val batch = arrayListOf(ContentProviderOperation.newInsert(uri).withValues(values).build())
        if (rings) {
            batch.add(
                ContentProviderOperation
                    .newDelete(Reminders.CONTENT_URI)
                    .withSelection("${Reminders.EVENT_ID} = ?", arrayOf("0"))
                    .withSelectionBackReference(0, 0)
                    .build(),
            )
            alarms.forEach { batch.add(alarm(it).withValueBackReference(Reminders.EVENT_ID, 0).build()) }
        }
        return apply(batch)?.get(0)?.uri?.let { ContentUris.parseId(it) }
    }

    /** Ends the series just before the occurrence and starts a second one there with the changes. */
    private fun cut(
        number: Long,
        series: ContentValues,
        occurrence: Long,
        length: String,
    ): Long? {
        val rule = series.getAsString(Events.RRULE).split(";").filter { it.isNotEmpty() }
        val until =
            DateTimeFormatter
                .ofPattern("yyyyMMdd'T'HHmmss'Z'")
                .withZone(ZoneOffset.UTC)
                .format(Instant.ofEpochMilli(occurrence - 1000))
        val ended = ContentValues()
        val kept = rule.filterNot { it.startsWith("UNTIL=") || it.startsWith("COUNT=") }
        ended.put(Events.RRULE, (kept + "UNTIL=$until").joinToString(";"))
        ended.put(Events.DTSTART, series.getAsLong(Events.DTSTART))
        ended.put(Events.DURATION, series.getAsString(Events.DURATION))

        val later = ContentValues(series)
        later.putAll(words())
        if (changed(CALENDAR)) word(CALENDAR).toLongOrNull()?.let { later.put(Events.CALENDAR_ID, it) }
        val begin = if (timeChanged()) word(START).toLong() else occurrence
        val laterRule = if (changed(RULE)) word(RULE) else remaining(rule, number, series, occurrence)
        val lasts = if (timeChanged()) length else series.getAsString(Events.DURATION)
        putTimes(later, begin, begin + (word(END).toLong() - word(START).toLong()), lasts, laterRule)

        val alarms = if (changed(ALARMS)) minutes(word(ALARMS)) else alarmsOf(number)
        val uri = ContentUris.withAppendedId(Events.CONTENT_URI, number)
        val batch =
            arrayListOf(
                ContentProviderOperation.newUpdate(uri).withValues(ended).build(),
                ContentProviderOperation.newInsert(Events.CONTENT_URI).withValues(later).build(),
            )
        alarms.forEach { batch.add(alarm(it).withValueBackReference(Reminders.EVENT_ID, 1).build()) }
        return apply(batch)?.get(1)?.uri?.let { ContentUris.parseId(it) }
    }

    /** The series' rule for what is left of it: a counted one has as many fewer as came before. */
    private fun remaining(
        rule: List<String>,
        number: Long,
        series: ContentValues,
        occurrence: Long,
    ): String {
        val count = rule.firstOrNull { it.startsWith("COUNT=") }?.substringAfter('=')?.toIntOrNull()
        if (count == null) return rule.joinToString(";")
        val uri = Instances.CONTENT_URI.buildUpon()
        ContentUris.appendId(uri, series.getAsLong(Events.DTSTART))
        ContentUris.appendId(uri, occurrence - 1)
        val earlier =
            resolver
                .query(
                    uri.build(),
                    arrayOf(Instances.BEGIN),
                    "${Instances.EVENT_ID} = ? AND ${Instances.BEGIN} < ?",
                    arrayOf(number.toString(), occurrence.toString()),
                    null,
                )?.use { it.count } ?: 0
        return rule
            .map { if (it.startsWith("COUNT=")) "COUNT=${maxOf(1, count - earlier)}" else it }
            .joinToString(";")
    }

    /** A single event, or a whole series from its first occurrence: only what differs is written. */
    private fun change(
        number: Long,
        start: Long,
        end: Long,
        length: String,
    ): Long? {
        val values = words()
        if (changed(CALENDAR)) word(CALENDAR).toLongOrNull()?.let { values.put(Events.CALENDAR_ID, it) }
        if (timeChanged() || changed(RULE)) putTimes(values, start, end, length, word(RULE))
        val batch = ArrayList<ContentProviderOperation>()
        if (values.size() > 0) {
            val uri = ContentUris.withAppendedId(Events.CONTENT_URI, number)
            batch.add(ContentProviderOperation.newUpdate(uri).withValues(values).build())
        }
        val old = minutes(before.getOrElse(ALARMS) { "" })
        val new = minutes(word(ALARMS))
        (old.toSet() - new.toSet()).forEach {
            batch.add(
                ContentProviderOperation
                    .newDelete(Reminders.CONTENT_URI)
                    .withSelection(
                        "${Reminders.EVENT_ID} = ? AND ${Reminders.MINUTES} = ?",
                        arrayOf(number.toString(), it.toString()),
                    ).build(),
            )
        }
        (new.toSet() - old.toSet()).forEach { batch.add(alarm(it).withValue(Reminders.EVENT_ID, number).build()) }
        if (batch.isEmpty()) return number
        return number.takeIf { apply(batch) != null }
    }

    private fun alarm(minutes: Int): ContentProviderOperation.Builder =
        ContentProviderOperation
            .newInsert(Reminders.CONTENT_URI)
            .withValue(Reminders.MINUTES, minutes)
            .withValue(Reminders.METHOD, Reminders.METHOD_ALERT)

    private fun alarmsOf(number: Long): List<Int> {
        val found = mutableListOf<Int>()
        resolver
            .query(
                Reminders.CONTENT_URI,
                arrayOf(Reminders.MINUTES),
                "${Reminders.EVENT_ID} = ?",
                arrayOf(number.toString()),
                null,
            )?.use { while (it.moveToNext()) found.add(it.getInt(0)) }
        return found
    }

    private fun apply(batch: ArrayList<ContentProviderOperation>): Array<ContentProviderResult>? =
        try {
            resolver.applyBatch(CalendarContract.AUTHORITY, batch)
        } catch (_: OperationApplicationException) {
            null
        } catch (_: RemoteException) {
            null
        }
}
