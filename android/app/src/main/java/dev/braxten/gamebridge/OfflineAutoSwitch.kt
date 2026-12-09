// Automatic Record -> Offline Play switching once closed games finish downloading, with manual opt-out.
// Used by MainScreen.kt, OfflineSheet.kt, and OfflineSheetParts.kt.
// Uses OfflineBridge.kt, Backups.kt and GameRecords.kt.
// Main parts: fallback state (in GameRecords) & switching rules in OfflineAutoSwitch, plus ObserveOfflineAutoSwitch.

package dev.braxten.gamebridge

import android.content.Context
import android.widget.Toast
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val AUTO_SWITCH_POLL_MILLISECONDS = 2_000L

/**
 * Coordinates switching closed games from Record to Offline Play once data capture looks complete,
 * while respecting a player's manual choice to re-enable Record without ever turning it off again.
 */
object OfflineAutoSwitch {
    private val switchLock = Any()
    private val switchedInSession = HashSet<String>()

    /** True when the player manually re-enabled Record so Game Bridge must never auto-switch it off. */
    fun isManualRecordKept(
        context: Context,
        game: Game,
        status: OfflineStatus,
    ): Boolean =
        status.autoOfflineDisabled ||
            (!status.providerReportsAutoState && GameRecords.get(context, game.stateKey).offlineKeepRecording)

    /** True when this game's current Offline Play state came from Game Bridge's automatic switch. */
    fun wasAutoSwitched(
        context: Context,
        game: Game,
        status: OfflineStatus,
    ): Boolean =
        status.autoSwitchedOffline ||
            (!status.providerReportsAutoState && GameRecords.get(context, game.stateKey).offlineAutoSwitched)

    /** Records a player's manual mode choice (persisting fallback state for older converted APKs too). */
    fun noteUserSelectedMode(
        context: Context,
        game: Game,
        previousStatus: OfflineStatus,
        chosenMode: OfflineMode,
    ) {
        synchronized(switchLock) {
            switchedInSession.remove(game.stateKey)
        }
        GameRecords.update(context, game.stateKey) { record ->
            when (chosenMode) {
                OfflineMode.Record -> {
                    val keep =
                        previousStatus.mode == OfflineMode.Offline ||
                            previousStatus.hasSavedData ||
                            previousStatus.autoSwitchedOffline ||
                            record.offlineAutoSwitched
                    record.copy(offlineAutoSwitched = false, offlineKeepRecording = record.offlineKeepRecording || keep)
                }

                OfflineMode.Offline -> {
                    record.copy(offlineAutoSwitched = false)
                }

                OfflineMode.Off -> {
                    record.copy(
                        offlineAutoSwitched = false,
                        offlineKeepRecording = record.offlineKeepRecording && previousStatus.hasSavedData,
                    )
                }
            }
        }
    }

    /**
     * Switches `game` from Record to Offline Play if the game is closed, capture appears finished,
     * and the player has not opted out by manually re-enabling Record. Returns updated status if switched.
     */
    fun maybeAutoSwitchToOffline(
        context: Context,
        game: Game,
        status: OfflineStatus,
    ): OfflineStatus? {
        if (!status.supported || status.mode != OfflineMode.Record) return null
        if (status.gameOpen) return null
        if (game.action == Action.PlayIphone && Backups.iphoneGameRunning(context)) return null
        if (!status.isLikelyFinished) return null
        synchronized(switchLock) {
            if (game.stateKey in switchedInSession) return null
            if (isManualRecordKept(context, game, status) || wasAutoSwitched(context, game, status)) return null
            val updated =
                OfflineBridge.setMode(
                    context = context,
                    game = game,
                    mode = OfflineMode.Offline,
                    manualUserChoice = false,
                    autoSwitched = true,
                )
            if (updated.mode != OfflineMode.Offline) return null
            switchedInSession.add(game.stateKey)
            GameRecords.update(context, game.stateKey) { it.copy(offlineAutoSwitched = true) }
            return updated
        }
    }

    /** Shows a brief confirmation message when one or more games auto-switch to Offline Play. */
    fun showSwitchedToast(
        context: Context,
        labels: List<String>,
    ) {
        if (labels.isEmpty()) return
        val message =
            if (labels.size == 1) {
                "${labels.first()} switched to Offline Play automatically."
            } else {
                "Switched ${labels.joinToString(", ")} to Offline Play automatically."
            }
        Toast.makeText(context, message, Toast.LENGTH_LONG).show()
    }
}

/** Refreshes game offline badges on resume and polls while closed games finish downloading to auto-switch them. */
@Composable
internal fun MainActivity.ObserveOfflineAutoSwitch(games: List<Game>?) {
    val scope = rememberCoroutineScope()
    val latestGames by rememberUpdatedState(games)

    suspend fun refreshAndNotify(list: List<Game>) {
        val switched = OfflineBadges.refreshAll(this@ObserveOfflineAutoSwitch, list, allowAutoSwitch = true)
        OfflineAutoSwitch.showSwitchedToast(this@ObserveOfflineAutoSwitch, switched)
    }

    LaunchedEffect(games) {
        games?.let { refreshAndNotify(it) }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        latestGames?.let { list -> scope.launch { refreshAndNotify(list) } }
    }
    LaunchedEffect(games, OfflineBadges.hasActivelyDownloading()) {
        while (OfflineBadges.hasActivelyDownloading()) {
            delay(AUTO_SWITCH_POLL_MILLISECONDS)
            if (!lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) break
            val list = latestGames ?: break
            refreshAndNotify(list)
        }
    }
}
