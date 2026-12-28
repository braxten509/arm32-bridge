// Each game's internet access and recording: what is chosen, what the game's saved data holds, and changing it.
// Used by GamePanel.kt, GameSettingsPanel.kt, GameCards.kt and MainScreen.kt. Uses OfflineBridge.kt.
// Main parts: Access (the two switches), OfflineAccess (the kept state, refresh, choose, import) and ObserveOfflineAccess.

package dev.braxten.gamebridge

import android.content.Context
import android.net.Uri
import android.widget.Toast
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** The two switches: may the game use the internet, and is what it downloads kept. */
data class Access(
    val internet: Boolean,
    val record: Boolean,
) {
    /**
     * The mode the game's offline engine needs for these switches.
     *
     * `Off` means the game is left alone, which is online for an Android game and offline for an iPhone
     * game. An iPhone game with nothing saved stays `Off` without internet, as it always was.
     */
    fun mode(
        iphone: Boolean,
        hasSavedData: Boolean,
    ): OfflineMode =
        when {
            internet && record -> OfflineMode.Record
            internet -> if (iphone) OfflineMode.Online else OfflineMode.Off
            iphone && !hasSavedData -> OfflineMode.Off
            else -> OfflineMode.Offline
        }

    companion object {
        /** What the switches show for a game in `mode`. */
        fun of(
            mode: OfflineMode,
            iphone: Boolean,
        ): Access =
            when (mode) {
                OfflineMode.Record -> Access(internet = true, record = true)
                OfflineMode.Online -> Access(internet = true, record = false)
                OfflineMode.Offline -> Access(internet = false, record = false)
                OfflineMode.Off -> Access(internet = !iphone, record = false)
            }
    }
}

/** The games' offline states, kept while the app runs. Only the player's own taps change a game's access. */
object OfflineAccess {
    private val statuses = mutableStateMapOf<String, OfflineStatus>()

    // What was just tapped, shown at once while the game's own app saves it.
    private val choosing = mutableStateMapOf<String, Access>()

    // One question or change at a time, so an answer from before a change never replaces the one after it.
    private val changeLock = Mutex()

    /** The game's last known state; null until it was asked. */
    fun status(game: Game): OfflineStatus? = statuses[game.stateKey]

    /** What the game's switches show; null when they can't be used. */
    fun access(game: Game): Access? {
        val status = status(game)?.takeIf { it.supported } ?: return null
        return choosing[game.stateKey] ?: Access.of(status.mode, game.isIphone)
    }

    /** Asks the game's state again. */
    suspend fun refresh(
        context: Context,
        game: Game,
    ) = change(game) {
        val status = OfflineBridge.queryStatus(context, game)
        // A game converted before version 0.7 ends its own recording unless told not to.
        val endsByItself = status.mode == OfflineMode.Record && !status.keepsRecording
        if (endsByItself) OfflineBridge.setMode(context, game, OfflineMode.Record) else status
    }

    /** Turns the game's switches; returns false when the game didn't take it. */
    suspend fun choose(
        context: Context,
        game: Game,
        access: Access,
    ): Boolean {
        choosing[game.stateKey] = access
        // Closing the panel right after a tap must not lose the change.
        withContext(NonCancellable) { change(game) { set(context, game, access) } }
        choosing.remove(game.stateKey)
        return access(game) == access
    }

    /** Takes in an offline pack. The pack may come with its own choice of access; the player's stays. */
    suspend fun importPack(
        context: Context,
        game: Game,
        pack: Uri,
    ): Result<Unit> =
        // Closing the panel must not stop it halfway, with the pack's choice in place of the player's.
        withContext(NonCancellable) {
            var result = Result.success(Unit)
            change(game) {
                val before = OfflineBridge.queryStatus(context, game)
                result = OfflineBridge.importPackFromUri(context, game, pack)
                if (before.supported) set(context, game, Access.of(before.mode, game.isIphone)) else before
            }
            result
        }

    private fun set(
        context: Context,
        game: Game,
        access: Access,
    ): OfflineStatus {
        val saved = OfflineBridge.queryStatus(context, game).hasSavedData
        return OfflineBridge.setMode(context, game, access.mode(game.isIphone, saved))
    }

    private suspend fun change(
        game: Game,
        work: () -> OfflineStatus,
    ) = changeLock.withLock { statuses[game.stateKey] = withContext(Dispatchers.IO) { work() } }
}

/** Tells the player when a game didn't take a change of its switches. */
internal suspend fun MainActivity.chooseAccess(
    game: Game,
    access: Access,
) {
    if (!OfflineAccess.choose(this, game, access)) {
        Toast.makeText(this, "Couldn't change ${game.label}'s internet access.", Toast.LENGTH_LONG).show()
    }
}

/** Asks every game's state when the list changes and when the app comes back to the front. */
@Composable
internal fun MainActivity.ObserveOfflineAccess(games: List<Game>?) {
    val scope = rememberCoroutineScope()
    val latest by rememberUpdatedState(games)

    suspend fun refresh(list: List<Game>) {
        val able = withContext(Dispatchers.IO) { list.filter { OfflineBridge.supportsGame(applicationContext, it) } }
        able.forEach { OfflineAccess.refresh(applicationContext, it) }
    }
    LaunchedEffect(games) { games?.let { refresh(it) } }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        latest?.let { list -> scope.launch { refresh(list) } }
    }
}
