// Notifications of an iPhone game, as the phone service "notifications".
//
// Used by IosPhoneServices.kt (the game's commands) and IosNotificationAlarms.kt (a time that came while the game is
// in front). The game's side is ios/src/apple/services/unavailable (notification_phone.rs and its neighbors).
// Uses IosNotificationBoard.kt, which keeps and shows notifications.
//
// Main parts: the service's commands, being in front, and requests that opened the game from a notification.

package dev.braxten.gamebridge

import android.Manifest
import android.app.NotificationManager
import android.content.Intent
import android.os.Handler
import android.os.Looper

/** What a tapped notification puts on the request that opens its game. */
internal const val TAPPED = "tapped"

/** What was typed under a notification that opened its game. */
internal const val TYPED = "typed"

internal class IosNotifications(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "notifications"
    override val permissions = listOf(Manifest.permission.POST_NOTIFICATIONS)

    // The board keeps its own level for each game, which also knows quiet (provisional) notifications.
    override val open =
        setOf("schedule", "show", "cancel", "cancel_all", "remove_shown", "game_allowed", "categories", "showing")

    private val board = IosNotificationBoard(screen.activity.applicationContext)
    private val timers = Handler(Looper.getMainLooper())

    val gameId get() = screen.gameId

    override fun allowed(screen: PhoneScreen): Boolean =
        screen.activity.getSystemService(NotificationManager::class.java).areNotificationsEnabled()

    override fun start() {
        running = this
        // Buttons pressed while the game wasn't running.
        for (answer in board.takeAnswers(gameId)) hear("response", answer.split(BETWEEN_WORDS))
    }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        val given = words.filter { it.isNotEmpty() }
        when (command) {
            "schedule" -> {
                board.schedule(record(words))
                waitInFront()
            }

            "show" -> {
                val flags = words.drop(IosNotice.WORDS).map { it == "1" }
                if (flags.size >= 3) board.post(record(words), flags[0], flags[1], flags[2])
            }

            "cancel" -> {
                given.forEach { board.cancel(gameId, it) }
                waitInFront()
            }

            "cancel_all" -> {
                board.cancelAll(gameId)
                waitInFront()
            }

            "remove_shown" -> {
                given.forEach { board.remove(gameId, it) }
            }

            "game_allowed" -> {
                board.allow(gameId, words.first())
            }

            "categories" -> {
                board.keepCategories(gameId, words)
            }
        }
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? = if (command == "showing") board.showing(gameId).joinToString(BETWEEN_WORDS) else null

    private fun record(words: List<String>) =
        IosNotice(gameId, screen.app.path, iosGameName(screen.activity, screen.app), words.take(IosNotice.WORDS))

    override fun resume() {
        front = this
        waitInFront()
    }

    override fun pause() {
        if (front === this) front = null
        timers.removeCallbacksAndMessages(null)
    }

    override fun stop() {
        pause()
        if (running === this) running = null
    }

    /** While the game is in front its notifications come on time; alarms alone may be late. */
    private fun waitInFront() {
        timers.removeCallbacksAndMessages(null)
        if (front !== this) return
        val next = board.all(gameId).filter { it.fire > 0 }.minByOrNull { it.fire } ?: return
        val wait = (next.fire - System.currentTimeMillis()).coerceAtLeast(0)
        timers.postDelayed({
            board.cameDue(gameId, next.identifier)
            waitInFront()
        }, wait)
    }

    /** The game is in front and one is due: it asks the game's delegate how to show it. */
    fun due(identifier: String) = hear("due", listOf(identifier))

    fun hear(
        event: String,
        words: List<String>,
    ) = screen.news(name, 0, event, words)

    override fun opened(intent: Intent) {
        val tapped = intent.getStringExtra(TAPPED)?.split(BETWEEN_WORDS) ?: return
        intent.removeExtra(TAPPED)
        if (tapped.size < 2) return
        val (identifier, action) = tapped
        board.remove(gameId, identifier)
        hear("response", listOf(identifier, action, intent.getStringExtra(TYPED).orEmpty()))
    }

    companion object {
        /** The notifications of the game in front, and of the game whose screen is open; in the game's process. */
        var front: IosNotifications? = null
            private set
        var running: IosNotifications? = null
            private set
    }
}
