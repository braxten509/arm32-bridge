// The app-wide state of conversions, moves and iPhone unpacks, kept while the screen turns.
// Used by the game cards and dialogs (MainScreen.kt, GameCards.kt), Backups, and AutoBackupJob.kt.
// Uses Converter.kt, Installer.kt and Games.kt to do the work, and shows it as a CardState per game.
// Main parts: states (each card), busy and moving flags, then convert, unpack and move.

package dev.braxten.gamebridge

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Conversion state for the whole app process, not one screen: turning the
 * phone rebuilds the screen, and a conversion running for the old screen must
 * stay tracked so a second one can't start over it.
 */
object Conversions {
    /** Each game's card, by stateKey (package name, or ipa:<path> for an unpacked-not-yet .ipa). */
    val states = mutableStateMapOf<String, CardState>()

    /** True while a conversion, move, or .ipa unpack runs (one at a time). */
    var busy by mutableStateOf(false)
        private set

    /** True while game files move into the Game Bridge folder (a backup waits: it reads them). */
    val moving get() = moved != null

    /** True while an iPhone .ipa archive is unpacking into Game Bridge/iPhone (a backup waits). */
    var unpacking by mutableStateOf(false)
        private set

    /** Path of the last .ipa moved to Originals on unpack, so MainActivity can drop its card without disk I/O. */
    var lastUnpackedPath by mutableStateOf<String?>(null)
        private set

    /** Increments each time an .ipa finishes unpacking, so MainActivity refreshes even after rotation. */
    var unpackedCount by mutableStateOf(0)
        private set

    /** A non-fatal warning from the last unpack (e.g. .ipa couldn't move to Originals); consumed by MainActivity. */
    var unpackWarning by mutableStateOf<String?>(null)
        private set

    fun consumeUnpackWarning(): String? = unpackWarning.also { unpackWarning = null }

    /** The latest conversion, install, or unpack failure to show in an explicit pop-up; consumed by MainScreen. */
    var latestProblem by mutableStateOf<AppProblem?>(null)
        private set

    fun consumeProblem(): AppProblem? = latestProblem.also { latestProblem = null }

    /** While games move: how many are done of how many. */
    var moved by mutableStateOf<Pair<Int, Int>?>(null)
        private set

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    /** `replace`: remove a copy of the game signed by someone else (Android asks), then install this one. */
    fun convert(
        context: Context,
        game: Game,
        replace: Boolean = false,
    ) {
        if (busy || Backups.restoring || (game.file == null && !Games.isConverted(context, game.packageName))) return
        busy = true
        val appContext = context.applicationContext
        val key = game.stateKey
        scope.launch {
            val outcome =
                withContext(Dispatchers.IO) {
                    Converter(appContext, Installer(appContext))
                        .convert(game, replace) { progress ->
                            scope.launch { states[key] = CardState.Working(progress) }
                        }.also { game.checkFiles() }
                }
            states[key] =
                when (outcome) {
                    is Outcome.Installed -> CardState.Done
                    is Outcome.Failed -> CardState.Failed(outcome.reason, replace)
                    is Outcome.OtherCopy -> CardState.OtherCopy
                }
            if (outcome is Outcome.Failed) {
                AppCompatibility.problemForFailure(game, outcome.reason)?.let { latestProblem = it }
            }
            busy = false
        }
    }

    /** Unpacks an iPhone .ipa into Game Bridge/iPhone and moves the .ipa into Game Bridge/Originals. */
    fun unpack(
        context: Context,
        game: Game,
    ) {
        val ipa = game.file ?: return
        if (busy || Backups.status != null || Backups.restoring) return
        busy = true
        unpacking = true
        val appContext = context.applicationContext
        val key = game.stateKey
        states[key] = CardState.Working(Progress(0, "Unpacking…"))
        scope.launch {
            try {
                val outcome =
                    withContext(Dispatchers.IO) {
                        Games.unpackIpa(appContext, ipa) { progress ->
                            scope.launch { states[key] = CardState.Working(progress) }
                        }
                    }
                when (outcome) {
                    is UnpackOutcome.Done -> {
                        if (outcome.movedIpa) {
                            states[key] = CardState.Working(Progress(100, "Done"))
                            lastUnpackedPath = ipa.path
                        } else {
                            states.remove(key)
                            lastUnpackedPath = null
                        }
                        if (outcome.warning != null) unpackWarning = outcome.warning
                        unpackedCount++
                    }

                    is UnpackOutcome.Failed -> {
                        states[key] = CardState.Failed(outcome.reason)
                        AppCompatibility.problemForFailure(game, outcome.reason)?.let { latestProblem = it }
                    }
                }
            } finally {
                unpacking = false
                busy = false
            }
        }
    }

    /**
     * Moves the games' files into the Game Bridge folder (or as `how` moves them: to Originals and
     * back), then `onDone` with the first problem, or null.
     */
    fun move(
        context: Context,
        games: List<Game>,
        how: (Context, Game) -> String? = Games::move,
        onDone: (String?) -> Unit,
    ) {
        if (busy || Backups.status != null || Backups.restoring) return
        busy = true
        moved = 0 to games.size
        val appContext = context.applicationContext
        scope.launch {
            val problem =
                withContext(Dispatchers.IO) {
                    games
                        .mapIndexedNotNull { index, game ->
                            how(appContext, game).also {
                                game.checkFiles()
                                scope.launch { moved = index + 1 to games.size }
                            }
                        }.firstOrNull()
                }
            moved = null
            busy = false
            onDone(problem)
        }
    }
}
