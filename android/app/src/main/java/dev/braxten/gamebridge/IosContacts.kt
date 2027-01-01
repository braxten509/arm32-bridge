// The phone's contacts for an iPhone game: reading, writing after its own question, and Android's picker.
//
// Used by IosPhoneServices.kt, as the phone services "contacts" and "contacts_save". The game's side is
// ios/src/apple/services/contacts_framework. Uses Android's ContactsContract.
//
// Contacts travel as text: one record for each data row, its columns set apart by U+001D and records by
// U+001E. A row ends with its own number and that of the raw contact it is on, so that what the game
// changes goes back to that row alone. Main parts: reading, news of changes, the picker, saving, and the
// service that only writes.

package dev.braxten.gamebridge

import android.Manifest
import android.app.Activity
import android.content.ContentProviderOperation
import android.content.ContentUris
import android.content.Intent
import android.content.OperationApplicationException
import android.content.pm.PackageManager
import android.database.ContentObserver
import android.database.Cursor
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.RemoteException
import android.provider.ContactsContract
import android.provider.ContactsContract.CommonDataKinds
import android.provider.ContactsContract.Contacts
import android.provider.ContactsContract.Data
import android.provider.ContactsContract.RawContacts
import android.util.Base64

private const val COLUMN = "\u001d"
private const val RECORD = "\u001e"
private const val DATA_COLUMNS = 10
private const val ITEM = "vnd.android.cursor.item/"
private const val PHOTO_COLUMN = "data15"

private fun clean(text: String?): String = text.orEmpty().replace(COLUMN, " ").replace(RECORD, " ")

private fun record(columns: List<String?>): String = columns.joinToString(COLUMN, transform = ::clean)

internal class IosContacts(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "contacts"
    override val permissions = listOf(Manifest.permission.READ_CONTACTS)

    // Android's picker needs no permission: the player hands over what they pick.
    override val open = setOf("pick")

    private val context get() = screen.appContext
    private var watching = false

    /** What is asked of the picker, by request. */
    private val picking = mutableMapOf<Long, String>()

    private val observer =
        object : ContentObserver(Handler(Looper.getMainLooper())) {
            override fun onChange(selfChange: Boolean) = screen.news(name, 0, "changed")
        }

    private fun granted(permission: String) =
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    private fun watch() {
        if (watching || !allowed(screen) || !screen.answers.allowed(name)) return
        context.contentResolver.registerContentObserver(ContactsContract.AUTHORITY_URI, true, observer)
        watching = true
    }

    override fun resume() = watch()

    override fun stop() {
        if (watching) context.contentResolver.unregisterContentObserver(observer)
        watching = false
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        val word = words.firstOrNull().orEmpty()
        return try {
            when (command) {
                "rows" -> rows(null)
                "groups" -> groups()
                "photo" -> photo(word)
                "save" -> save(word)
                else -> null
            }
        } catch (_: SecurityException) {
            null
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    /** Every data row of every contact, or of one. */
    private fun rows(contact: String?): String {
        watch()
        val columns =
            arrayOf(Data.CONTACT_ID, Data.LOOKUP_KEY, Data.MIMETYPE) +
                Array(DATA_COLUMNS) { "data${it + 1}" } +
                arrayOf(Data._ID, Data.RAW_CONTACT_ID)
        val found = mutableListOf<String>()
        context.contentResolver
            .query(
                Data.CONTENT_URI,
                columns,
                contact?.let { "${Data.CONTACT_ID} = ?" },
                contact?.let { arrayOf(it) },
                Data.CONTACT_ID,
            )?.use { cursor ->
                while (cursor.moveToNext()) {
                    val values = columns.indices.map { textAt(cursor, it) }.toMutableList()
                    values[2] = values[2]?.removePrefix(ITEM)
                    found.add(record(values))
                }
            }
        return found.joinToString(RECORD)
    }

    private fun textAt(
        cursor: Cursor,
        column: Int,
    ): String? = if (cursor.getType(column) == Cursor.FIELD_TYPE_BLOB) "" else cursor.getString(column)

    private fun groups(): String {
        val found = mutableListOf<String>()
        context.contentResolver
            .query(
                ContactsContract.Groups.CONTENT_URI,
                arrayOf(ContactsContract.Groups._ID, ContactsContract.Groups.TITLE),
                "${ContactsContract.Groups.DELETED} = 0",
                null,
                null,
            )?.use { cursor ->
                while (cursor.moveToNext()) found.add(record(listOf(cursor.getString(0), cursor.getString(1))))
            }
        return found.joinToString(RECORD)
    }

    /** The number of the picture's row and the small picture as base 64; empty when it has none. */
    private fun photo(contact: String): String {
        context.contentResolver
            .query(
                Data.CONTENT_URI,
                arrayOf(PHOTO_COLUMN, Data._ID),
                "${Data.CONTACT_ID} = ? AND ${Data.MIMETYPE} = ?",
                arrayOf(contact, CommonDataKinds.Photo.CONTENT_ITEM_TYPE),
                null,
            )?.use { cursor ->
                while (cursor.moveToNext()) {
                    val bytes = cursor.getBlob(0) ?: continue
                    return cursor.getString(1) + COLUMN + Base64.encodeToString(bytes, Base64.NO_WRAP)
                }
            }
        return ""
    }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        if (command != "pick") return
        val kind = words.firstOrNull().orEmpty()
        val type =
            when (kind) {
                "phone" -> CommonDataKinds.Phone.CONTENT_TYPE
                "email" -> CommonDataKinds.Email.CONTENT_TYPE
                else -> Contacts.CONTENT_TYPE
            }
        picking[request] = kind
        val intent = Intent(Intent.ACTION_PICK).setType(type)
        if (!screen.startForResult(name, request, intent)) screen.news(name, request, "cancelled")
    }

    override fun activityResult(
        request: Long,
        result: Int,
        data: Intent?,
    ) {
        val kind = picking.remove(request) ?: return
        val uri = data?.data
        val picked =
            if (result == Activity.RESULT_OK && uri != null) {
                runCatching { if (kind == "contact") pickedContact(uri) else pickedValue(uri, kind) }.getOrNull()
            } else {
                null
            }
        if (picked == null) {
            screen.news(name, request, "cancelled")
        } else {
            screen.news(name, request, "picked", listOf(picked))
        }
    }

    /** A picked number or address: Android lets the one row be read without any permission. */
    private fun pickedValue(
        uri: Uri,
        kind: String,
    ): String? {
        val columns = arrayOf(Data.CONTACT_ID, Data.LOOKUP_KEY, Data.DISPLAY_NAME, "data1", "data2", "data3")
        context.contentResolver.query(uri, columns, null, null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return null
            val id = cursor.getString(0)
            val key = cursor.getString(1)
            val mime = if (kind == "phone") "phone_v2" else "email_v2"
            return listOf(
                nameRow(id, key, cursor.getString(2)),
                record(listOf(id, key, mime, cursor.getString(3), cursor.getString(4), cursor.getString(5))),
            ).joinToString(RECORD)
        }
        return null
    }

    private fun pickedContact(uri: Uri): String? {
        val columns = arrayOf(Contacts._ID, Contacts.LOOKUP_KEY, Contacts.DISPLAY_NAME)
        context.contentResolver.query(uri, columns, null, null, null)?.use { cursor ->
            if (!cursor.moveToFirst()) return null
            val id = cursor.getString(0)
            // A game this player lets read contacts gets all of the card, any other only the name they saw.
            val reads = screen.answers.allowed(name) && granted(Manifest.permission.READ_CONTACTS)
            val all = if (reads) rows(id) else ""
            return all.ifEmpty { nameRow(id, cursor.getString(1), cursor.getString(2)) }
        }
        return null
    }

    private fun nameRow(
        id: String,
        key: String,
        shown: String?,
    ): String {
        val words = shown.orEmpty().trim()
        val family = words.substringAfterLast(' ', "")
        val given = if (family.isEmpty()) words else words.substringBeforeLast(' ')
        return record(listOf(id, key, "name", words, given, family))
    }

    /** Writes the game's changes; answers with the keys of the new contacts, or null when it could not. */
    private fun save(changes: String): String? {
        if (!granted(Manifest.permission.WRITE_CONTACTS)) return null
        val operations = ArrayList<ContentProviderOperation>()
        // Where in the batch each new contact is made.
        val made = mutableListOf<Int>()
        var newContact = 0
        // The raw contacts joined into the one being changed: nothing outside them is touched.
        var joined = emptyList<Long>()
        for (line in changes.split(RECORD)) {
            val columns = line.split(COLUMN)
            val word = { place: Int -> columns.getOrElse(place) { "" } }
            when (word(0)) {
                "add" -> {
                    newContact = operations.size
                    made.add(operations.size)
                    operations.add(
                        ContentProviderOperation
                            .newInsert(RawContacts.CONTENT_URI)
                            .withValue(RawContacts.ACCOUNT_TYPE, null)
                            .withValue(RawContacts.ACCOUNT_NAME, null)
                            .build(),
                    )
                }

                // A row of the new contact.
                "row" -> {
                    operations.add(insertRow(newContact, null, columns.drop(1)))
                }

                "update" -> {
                    joined = rawContacts(word(1))
                }

                // A new row of the contact being changed, on the raw contact the game's side chose.
                "put" -> {
                    val raw = word(1).toLongOrNull()?.takeIf { it in joined } ?: joined.firstOrNull()
                    if (raw != null) operations.add(insertRow(null, raw, columns.drop(2)))
                }

                "change" -> {
                    change(word(1), columns.drop(2), joined)?.let(operations::add)
                }

                "drop" -> {
                    ownRow(word(1), joined)?.let {
                        val delete = ContentProviderOperation.newDelete(Data.CONTENT_URI)
                        operations.add(delete.withSelection(it.first, it.second).build())
                    }
                }

                "delete" -> {
                    rawContacts(word(1)).forEach {
                        val uri = ContentUris.withAppendedId(RawContacts.CONTENT_URI, it)
                        operations.add(ContentProviderOperation.newDelete(uri).build())
                    }
                }

                "addgroup" -> {
                    operations.add(
                        ContentProviderOperation
                            .newInsert(ContactsContract.Groups.CONTENT_URI)
                            .withValue(ContactsContract.Groups.TITLE, word(1))
                            .build(),
                    )
                }

                "updategroup" -> {
                    operations.add(
                        ContentProviderOperation
                            .newUpdate(group(word(1)) ?: continue)
                            .withValue(ContactsContract.Groups.TITLE, word(2))
                            .build(),
                    )
                }

                "deletegroup" -> {
                    operations.add(ContentProviderOperation.newDelete(group(word(1)) ?: continue).build())
                }

                "member" -> {
                    val raw = rawContacts(word(1)).firstOrNull() ?: continue
                    operations.add(insertRow(null, raw, listOf("group_membership", word(2))))
                }

                "unmember" -> {
                    rawContacts(word(1)).forEach {
                        operations.add(
                            ContentProviderOperation
                                .newDelete(Data.CONTENT_URI)
                                .withSelection(
                                    "${Data.RAW_CONTACT_ID} = ? AND ${Data.MIMETYPE} = ? AND data1 = ?",
                                    arrayOf(it.toString(), ITEM + "group_membership", word(2)),
                                ).build(),
                        )
                    }
                }
            }
        }
        return apply(operations, made)
    }

    /** The selection of one row, only if it is on one of these raw contacts. */
    private fun ownRow(
        row: String,
        raws: List<Long>,
    ): Pair<String, Array<String>>? {
        if (row.toLongOrNull() == null || raws.isEmpty()) return null
        val marks = raws.joinToString { "?" }
        val selection = "${Data._ID} = ? AND ${Data.RAW_CONTACT_ID} IN ($marks)"
        return selection to (listOf(row) + raws.map { it.toString() }).toTypedArray()
    }

    /** Words: the row's kind, then a column's place and its new value, again and again. */
    private fun change(
        row: String,
        words: List<String>,
        raws: List<Long>,
    ): ContentProviderOperation? {
        val (selection, arguments) = ownRow(row, raws) ?: return null
        val builder = ContentProviderOperation.newUpdate(Data.CONTENT_URI).withSelection(selection, arguments)
        words.drop(1).chunked(2).filter { it.size == 2 }.forEach { (place, value) ->
            if (words.first() == "photo") {
                builder.withValue(PHOTO_COLUMN, Base64.decode(value, Base64.DEFAULT))
            } else {
                place.toIntOrNull()?.let { builder.withValue("data${it + 1}", value.ifEmpty { null }) }
            }
        }
        return builder.build()
    }

    private fun apply(
        operations: ArrayList<ContentProviderOperation>,
        made: List<Int>,
    ): String? {
        val results =
            try {
                context.contentResolver.applyBatch(ContactsContract.AUTHORITY, operations)
            } catch (_: OperationApplicationException) {
                return null
            } catch (_: RemoteException) {
                return null
            }
        return made.joinToString(RECORD) { place -> results[place].uri?.let(::keyOf).orEmpty() }
    }

    private fun group(id: String): Uri? =
        id.toLongOrNull()?.let { ContentUris.withAppendedId(ContactsContract.Groups.CONTENT_URI, it) }

    /** A new row, of the contact made at `made` in the batch or else of `raw`. */
    private fun insertRow(
        made: Int?,
        raw: Long?,
        columns: List<String>,
    ): ContentProviderOperation {
        val builder = ContentProviderOperation.newInsert(Data.CONTENT_URI)
        if (made != null) {
            builder.withValueBackReference(Data.RAW_CONTACT_ID, made)
        } else {
            builder.withValue(Data.RAW_CONTACT_ID, raw)
        }
        val mime = columns.firstOrNull().orEmpty()
        builder.withValue(Data.MIMETYPE, ITEM + mime)
        if (mime == "photo") {
            builder.withValue(PHOTO_COLUMN, Base64.decode(columns.getOrElse(1) { "" }, Base64.DEFAULT))
        } else {
            columns.drop(1).forEachIndexed { place, value ->
                if (value.isNotEmpty()) builder.withValue("data${place + 1}", value)
            }
        }
        return builder.build()
    }

    /** The raw contacts behind a contact's key. */
    private fun rawContacts(key: String): List<Long> {
        val found = mutableListOf<Long>()
        context.contentResolver
            .query(
                Data.CONTENT_URI,
                arrayOf(Data.RAW_CONTACT_ID),
                "${Data.LOOKUP_KEY} = ?",
                arrayOf(key),
                null,
            )?.use { cursor -> while (cursor.moveToNext()) found.add(cursor.getLong(0)) }
        return found.distinct()
    }

    private fun keyOf(rawContact: Uri): String? {
        context.contentResolver
            .query(
                Data.CONTENT_URI,
                arrayOf(Data.LOOKUP_KEY),
                "${Data.RAW_CONTACT_ID} = ?",
                arrayOf(ContentUris.parseId(rawContact).toString()),
                null,
            )?.use { cursor -> if (cursor.moveToFirst()) return cursor.getString(0) }
        return null
    }
}

/** Asks to change contacts, apart from reading them. */
internal class IosContactSaving : PhoneService {
    override val name = "contacts_save"
    override val permissions = listOf(Manifest.permission.WRITE_CONTACTS)
}
