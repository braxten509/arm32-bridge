// What the player answered, for one game, about the phone services that need an Android permission.
//
// Used by IosPhoneServices.kt, which lets a command through only for a game whose player said yes, and by
// the services that look for themselves. Android grants a permission to all of Game Bridge at once; these
// answers keep one game from using what was granted for another.
//
// One file for each game in the app's own files, outside every game's home. Main parts: reading and keeping.

package dev.braxten.gamebridge

import android.content.Context
import java.io.File

internal const val SAID_YES = "yes"

internal class IosGameAnswers(
    context: Context,
    gameId: String,
) {
    private val file =
        File(context.filesDir, "ios-answers/" + gameId.replace(Regex("[^A-Za-z0-9._-]"), "_"))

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
            val fresh = File(file.path + ".new")
            fresh.writeText(answers.entries.joinToString("") { "${it.key}=${it.value}\n" })
            fresh.renameTo(file)
        }
    }
}
