// The setting that tells an iPhone game it is the newest version, for games that stop at "Update required".
// Used by GameSettingsPanel.kt (the switch) and IosGameActivity.kt (the game's start). Uses GameSettings.kt for the file's place.
// Main parts: NewestVersion with isOn, turnOff, ask (the App Store), turnOn, refresh and env.

package dev.braxten.gamebridge

import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder

/**
 * A game's "Pretend to be up to date" setting.
 *
 * A file named after the game holds the number the App Store gave for it. With no file the setting is off,
 * and that is how every game starts.
 */
object NewestVersion {
    private const val FOLDER = "newest-version"
    private const val TIMEOUT_MILLIS = 15_000

    private fun file(
        root: File,
        id: String,
    ): File? = GameSettings.file(root, id, FOLDER)

    fun isOn(
        root: File,
        id: String,
    ): Boolean = file(root, id)?.isFile == true

    fun turnOff(
        root: File,
        id: String,
    ) {
        locked(root) { file(root, id)?.delete() }
    }

    /** Runs `change` while no other part of the app, which has a process for games, changes a number. */
    private fun locked(
        root: File,
        change: () -> Unit,
    ) {
        root.mkdirs()
        synchronized(this) {
            RandomAccessFile(File(root, "$FOLDER.lock"), "rw").use { guard ->
                guard.channel.lock().use { change() }
            }
        }
    }

    /** Puts the whole number in place at once, so a game that starts meanwhile never reads half of it. */
    private fun write(
        file: File,
        number: String,
    ) {
        file.parentFile?.mkdirs()
        val fresh = File(file.path + ".new")
        fresh.writeText(number)
        if (!fresh.renameTo(file)) fresh.delete()
    }

    /** Asks the App Store for the game's newest version; null when it doesn't list the game. */
    private fun ask(id: String): String? {
        val address = "https://itunes.apple.com/lookup?bundleId=" + URLEncoder.encode(id, "UTF-8")
        val connection = URL(address).openConnection() as HttpURLConnection
        connection.connectTimeout = TIMEOUT_MILLIS
        connection.readTimeout = TIMEOUT_MILLIS
        connection.setRequestProperty("User-Agent", "GameBridge")
        val answer =
            try {
                if (connection.responseCode != HttpURLConnection.HTTP_OK) {
                    throw IOException("the App Store answered ${connection.responseCode}")
                }
                connection.inputStream.bufferedReader().use { it.readText() }
            } finally {
                connection.disconnect()
            }
        val number =
            JSONObject(answer)
                .optJSONArray("results")
                ?.optJSONObject(0)
                ?.optString("version")
                .orEmpty()
        // It goes into the game's list of switches, which a ';' would split.
        return number.takeIf { text -> text.isNotEmpty() && text.all { it.isLetterOrDigit() || it in ".-_ " } }
    }

    /**
     * Turns the setting on with the number the App Store gives.
     *
     * False when the App Store doesn't list the game; it throws when it couldn't be asked.
     */
    fun turnOn(
        root: File,
        id: String,
    ): Boolean {
        val file = file(root, id) ?: return false
        val number = ask(id) ?: return false
        locked(root) { write(file, number) }
        return true
    }

    /** Gets the number again for the game's next start, without holding up this one. */
    fun refresh(
        root: File,
        id: String,
    ) {
        val file = file(root, id)?.takeIf { it.isFile } ?: return
        Thread {
            runCatching { ask(id) }.getOrNull()?.let { number ->
                // Turned off while the App Store was asked: it stays off.
                locked(root) { if (file.isFile) write(file, number) }
            }
        }.start()
    }

    /** The game's switch for the number, or nothing when the setting is off. */
    fun env(
        root: File,
        id: String,
    ): String {
        val number = file(root, id)?.takeIf { it.isFile }?.readText()?.trim()
        return if (number.isNullOrEmpty()) "" else ";IOS_TOLD_VERSION=$number"
    }
}
