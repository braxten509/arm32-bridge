// Wakes for a game's notification: its time came, a button was pressed, or the phone restarted.
//
// Used by Android (declared in AndroidManifest.xml, in the games' process) through the alarms and buttons of
// IosNotificationBoard.kt. Uses IosNotificationBoard.kt and IosNotifications.kt.
//
// Main part: IosNotificationAlarms.

package dev.braxten.gamebridge

import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Runs without the game: it never touches the engine. */
class IosNotificationAlarms : BroadcastReceiver() {
    companion object {
        const val DUE = "dev.braxten.gamebridge.NOTIFICATION_DUE"
        const val ANSWER = "dev.braxten.gamebridge.NOTIFICATION_ANSWER"
        const val GAME = "game"
        const val IDENTIFIER = "identifier"
        const val ACTION = "action"
    }

    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        val board = IosNotificationBoard(context.applicationContext)
        when (intent.action) {
            // Alarms don't outlast a restart of the phone or an update of the app.
            Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> {
                board.armAll()
            }

            DUE -> {
                val game = intent.getStringExtra(GAME) ?: return
                board.cameDue(game, intent.getStringExtra(IDENTIFIER) ?: return)
            }

            ANSWER -> {
                answered(board, intent)
            }
        }
    }

    private fun answered(
        board: IosNotificationBoard,
        intent: Intent,
    ) {
        val game = intent.getStringExtra(GAME) ?: return
        val identifier = intent.getStringExtra(IDENTIFIER) ?: return
        val action = intent.getStringExtra(ACTION) ?: return
        val typed =
            RemoteInput
                .getResultsFromIntent(intent)
                ?.getCharSequence(TYPED)
                ?.toString()
                .orEmpty()
        board.remove(game, identifier)
        val words = listOf(identifier, action, typed)
        val running = IosNotifications.running
        if (running?.gameId == game) {
            running.hear("response", words)
        } else {
            board.keepAnswer(game, words.joinToString(BETWEEN_WORDS))
        }
    }
}
