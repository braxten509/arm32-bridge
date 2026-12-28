// What the player answered, for one game, about the phone services that need an Android permission.
//
// Used by IosPhoneServices.kt, which lets a command through only for a game whose player said yes, and by
// the services that look for themselves. Android grants a permission to all of Game Bridge at once; these
// answers keep one game from using what was granted for another.
//
// One file for each game in the app's own files, outside every game's home. Main parts: naming the file,
// reading and keeping.

package dev.braxten.gamebridge

import android.content.Context
import java.io.File
import java.security.MessageDigest

internal const val SAID_YES = "yes"

/** The longest id that is its file's name, and the most of another id that its file's name starts with. */
private const val LONGEST_PLAIN = 200
private const val LONGEST_CLEANED = 100

/**
 * The name of a game's file: its id where that is a plain file name. Another id is cleaned and gets its own
 * hash after a "~", which no plain id holds, so that two games never share a file.
 */
private fun fileName(gameId: String): String {
    val cleaned = gameId.replace(Regex("[^A-Za-z0-9._-]"), "_")
    if (cleaned == gameId && gameId.length <= LONGEST_PLAIN && gameId != "." && gameId != "..") return gameId
    val hash = MessageDigest.getInstance("SHA-256").digest(gameId.toByteArray())
    return cleaned.take(LONGEST_CLEANED) + "~" + hash.joinToString("") { "%02x".format(it) }
}

internal class IosGameAnswers(
    context: Context,
    gameId: String,
) {
    private val file = File(context.filesDir, "ios-answers/" + fileName(gameId))

    private val answers: MutableMap<String, String> = read().toMutableMap()

    /** A line for each service: its name, "=", and the answer. */
    private fun read(): Map<String, String> =
        runCatching { file.readLines() }
            .getOrDefault(emptyList())
            .filter { it.contains('=') }
            .associate { it.substringBefore('=') to it.substringAfter('=') }

    @Synchronized
    fun of(service: String): String = answers[service].orEmpty()

    @Synchronized
    fun allowed(service: String): Boolean = answers[service] == SAID_YES

    /** Keeps an answer: written whole beside the old file, then put in its place. */
    @Synchronized
    fun keep(
        service: String,
        answer: String,
    ) {
        // The game's extension runs in a process of its own: what it kept meanwhile stays.
        answers.putAll(read())
        answers[service] = answer
        runCatching {
            file.parentFile?.mkdirs()
            // No game's file is named so: a plain id holds no "~", and a hash is not "new".
            val fresh = File(file.path + "~new")
            fresh.writeText(answers.entries.joinToString("") { "${it.key}=${it.value}\n" })
            fresh.renameTo(file)
        }
    }
}
