// The main screen of the Game Bridge app: the game list, the title bar, and the setup steps.
// Used by MainActivity.onCreate. Uses the colors in MainActivity.kt, the game cards, and the dialogs.
// Main parts: Screen (the whole page), SetupSteps and SetupStep (the permission steps).

package dev.braxten.gamebridge

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.Settings
import android.view.WindowManager
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
internal fun MainActivity.Screen() {
    val scope = rememberCoroutineScope()
    var games by remember { mutableStateOf<List<Game>?>(null) }
    // The spare copies in Game Bridge/Originals, shown on the switch's other side.
    var originals by remember { mutableStateOf<List<Game>?>(null) }
    val hiddenKeys = HiddenGames.keys(this@Screen)
    val visibleGames = games?.filterNot { it.stateKey in hiddenKeys }
    val hiddenGames = games.orEmpty().filter { it.stateKey in hiddenKeys }
    // Back to Games when the active secondary tab empties (not before the list is known).
    LaunchedEffect(originals?.isEmpty(), games != null && hiddenGames.isEmpty()) {
        if (MainActivity.activeTab == HomeTab.Originals && originals?.isEmpty() == true) {
            MainActivity.activeTab = HomeTab.Games
        } else if (MainActivity.activeTab == HomeTab.Hidden && games != null && hiddenGames.isEmpty()) {
            MainActivity.activeTab = HomeTab.Games
        }
    }
    // Shown instead of the games until both permissions are given.
    var setup by remember { mutableStateOf<Setup?>(null) }
    // True while the phone is being searched (the refresh button waits).
    var searching by remember { mutableStateOf(false) }
    // Something changed during a search (a removal): search once more when it ends.
    var searchAgain by remember { mutableStateOf(false) }
    val states = Conversions.states
    val busy = Conversions.busy

    // The backup window, and the restore window opened from it (saved across screen rotation).
    var backingUp by remember { mutableStateOf(false) }
    var restoring by rememberSaveable { mutableStateOf(false) }
    // iPhone app updates deferred while the Restore dialog is open so install prompts don't overlap.
    var pendingIphoneApps by remember { mutableStateOf<List<Game>?>(null) }

    fun refresh() {
        if (searching) {
            searchAgain = true
            return
        }
        searching = true
        searchAgain = false
        scope.launch {
            val result =
                withContext(Dispatchers.IO) {
                    val needed =
                        Setup(Environment.isExternalStorageManager(), packageManager.canRequestPackageInstalls())
                    if (!needed.files || !needed.installs) return@withContext null to needed
                    Games.scan(this@Screen).also { updateStates(it.games) } to null
                }
            result.first?.let {
                games = it.games
                originals = it.originals
            }
            setup = result.second
            searching = false
            // Each iPhone game gets its own app (made or updated in the background; Android may ask).
            // Wait until any restore window closes so Android install prompts don't overlap.
            result.first?.let { found ->
                val visibleFound = found.games.filterNot { it.stateKey in HiddenGames.keys(this@Screen) }
                if (restoring || Backups.restoreState != null) {
                    pendingIphoneApps = visibleFound
                } else {
                    pendingIphoneApps = null
                    updateIphoneApps(visibleFound)
                }
            }
            if (searchAgain) refresh()
            // Android/obb opens up only in a process started with the switch on.
            if (setup == null && MainActivity.installsAtStart == false) restart()
        }
    }

    // The list the last search found shows at once; the search below then adds and removes cards.
    LaunchedEffect(Unit) {
        val saved = withContext(Dispatchers.IO) { Games.saved(this@Screen)?.also { updateStates(it.games) } }
        if (games == null && saved != null) {
            games = saved.games
            originals = saved.originals
        }
        refresh()
    }

    // Refresh when an .ipa finishes unpacking (works across screen rotation too).
    val unpacked = Conversions.unpackedCount
    var seenUnpacked by remember { mutableStateOf(unpacked) }
    LaunchedEffect(unpacked) {
        if (unpacked != seenUnpacked) {
            seenUnpacked = unpacked
            // Drop the moved .ipa card right away so it doesn't linger while the scan runs.
            val movedPath = Conversions.lastUnpackedPath
            if (movedPath != null) {
                games = games?.filterNot { it.action == Action.UnpackIphone && it.file?.path == movedPath }
            }
            refresh()
        }
    }
    LaunchedEffect(Conversions.unpackWarning) {
        Conversions.consumeUnpackWarning()?.let { Toast.makeText(this@Screen, it, Toast.LENGTH_LONG).show() }
    }

    fun convert(game: Game) =
        Conversions.convert(
            this@Screen,
            game,
            replace =
                (states[game.stateKey] as? CardState.Failed)?.replace == true,
        )

    fun unpack(game: Game) {
        val problem =
            when {
                Backups.status != null -> "Wait for the backup to finish, then unpack."
                Backups.restoring -> "Wait for the restore to finish, then unpack."
                else -> null
            }
        if (problem != null) {
            Toast.makeText(this@Screen, problem, Toast.LENGTH_LONG).show()
            return
        }
        Conversions.unpack(this@Screen, game)
    }

    // The game whose Replace dialog is showing.
    var replacing by remember { mutableStateOf<Game?>(null) }
    replacing?.let { game ->
        ReplaceDialog(game, onDismiss = { replacing = null }) {
            replacing = null
            Conversions.convert(this@Screen, game, replace = true)
        }
    }

    // The game whose Remove dialog is showing.
    var removing by remember { mutableStateOf<Game?>(null) }

    // The iPhone game whose Rename dialog is showing.
    var renaming by remember { mutableStateOf<Game?>(null) }
    renaming?.let { game ->
        RenameDialog(game, onDismiss = { renaming = null }) { name ->
            renaming = null
            IphoneGames.rename(this@Screen, game.packageName, name)
            refresh()
        }
    }

    // The game whose settings panel is showing.
    var setting by remember { mutableStateOf<Game?>(null) }
    setting?.let { game -> GameSettingsPanel(game, onDismiss = { setting = null }) }

    // Explicit pop-up when an app won't work, fails to convert/install, or cannot launch.
    var problem by remember { mutableStateOf<AppProblem?>(null) }
    problem?.let { activeProblem -> AppProblemDialog(activeProblem) { problem = null } }
    LaunchedEffect(Conversions.latestProblem) {
        Conversions.consumeProblem()?.let { problem = it }
    }

    ObserveOfflineAccess(visibleGames)

    // The game whose "Reset progress" (or for an iPhone game, "Undo reset") box is showing.
    var resetting by remember { mutableStateOf<Pair<Game, Boolean>?>(null) }
    resetting?.let { (game, undo) ->
        ResetDialog(game, undo, onDismiss = { resetting = null }) {
            resetting = null
            if (game.action == Action.PlayIphone) resetIphoneGame(game, undo) else openAppInfo(game)
        }
    }

    /**
     * Moves the games' files into the Game Bridge folder (or as `how` moves them: to Originals
     * and back), then searches again. Not while a backup reads them, nor an iPhone game's folder
     * while an iPhone game runs.
     */
    fun move(
        moving: List<Game>,
        how: (Context, Game) -> String? = Games::move,
    ) {
        val problem =
            when {
                Backups.status != null -> "Wait for the backup to finish, then move."

                Backups.restoring -> "Wait for the restore to finish, then move."

                moving.any {
                    it.action == Action.PlayIphone
                } && iphoneGameRunning() -> "Close the iPhone game first, then move."

                else -> null
            }
        if (problem != null) {
            Toast.makeText(this@Screen, problem, Toast.LENGTH_LONG).show()
            return
        }
        Conversions.move(this@Screen, moving, how) { moveProblem ->
            moveProblem?.let { Toast.makeText(this@Screen, it, Toast.LENGTH_LONG).show() }
            refresh()
        }
    }

    /**
     * Uninstalls the game and/or deletes its file, then searches again so the card updates or goes.
     * A `spare` copy's card is in Originals, and the game's own card keeps its state.
     */
    fun remove(
        game: Game,
        uninstall: Boolean,
        deleteFile: Boolean,
        spare: Boolean = false,
    ) {
        scope.launch {
            // Gone from the phone: the card goes now, not when the search below ends.
            val (problems, fileGone) =
                withContext(Dispatchers.IO) {
                    listOfNotNull(
                        if (uninstall) Installer(this@Screen).uninstall(game.packageName) else null,
                        if (deleteFile) game.file?.let(Installer(this@Screen)::delete) else null,
                    ) to (game.file?.exists() != true)
                }
            problems.firstOrNull()?.let { Toast.makeText(this@Screen, it, Toast.LENGTH_LONG).show() }
            if (spare) {
                if (fileGone) originals = originals?.filterNot { it.file == game.file }
            } else {
                states.remove(game.stateKey)
                val stillInstalled =
                    game.action != Action.PlayIphone && game.action != Action.UnpackIphone &&
                        Games.isInstalled(this@Screen, game.packageName)
                if (fileGone && !stillInstalled) {
                    games = games?.filterNot { it.packageName == game.packageName && it.file == game.file }
                }
            }
            refresh()
        }
    }

    removing?.let { game ->
        val installed =
            game.action != Action.PlayIphone && game.action != Action.UnpackIphone &&
                Games.isInstalled(this, game.packageName)
        RemoveDialog(game, installed = installed, onDismiss = { removing = null }) { uninstall, deleteFile ->
            removing = null
            remove(game, uninstall, deleteFile)
        }
    }

    // The spare copy whose Delete dialog is showing: only its file goes, even when the game is installed.
    var deletingSpare by remember { mutableStateOf<Game?>(null) }
    deletingSpare?.let { game ->
        RemoveDialog(game, installed = false, onDismiss = { deletingSpare = null }) { _, _ ->
            deletingSpare = null
            remove(game, uninstall = false, deleteFile = true, spare = true)
        }
    }

    // A long backup, restore or unpack stops if the phone sleeps and closes the app, so the screen stays on meanwhile.
    LaunchedEffect(Backups.status != null || Backups.restoring || Conversions.unpacking) {
        if (Backups.status != null || Backups.restoring ||
            Conversions.unpacking
        ) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
    }
    if (backingUp) {
        BackupSheet(visibleGames.orEmpty(), onDismiss = { backingUp = false }, onRestore = {
            backingUp = false
            restoring =
                true
        })
    }
    if (restoring || Backups.restoreState != null) {
        RestoreDialog(
            onDismiss = {
                val refreshNeeded = Backups.restoredAny
                val deferred = pendingIphoneApps
                pendingIphoneApps = null
                Backups.clearRestore()
                restoring = false
                if (refreshNeeded) refresh() else deferred?.let(::updateIphoneApps)
            },
        )
    }

    fun show(game: Game) {
        HiddenGames.unhide(this, game)
        Toast.makeText(this, "Showing ${game.label} in Games.", Toast.LENGTH_SHORT).show()
    }

    // The game whose panel is showing, and the tab it was opened from.
    var pressed by remember { mutableStateOf<Pair<Game, HomeTab>?>(null) }
    pressed?.let { (game, tab) ->
        val close = { pressed = null }
        when (tab) {
            HomeTab.Games -> {
                GamePanel(
                    game,
                    states[game.stateKey] ?: CardState.Ready,
                    busy,
                    GameActions(
                        onSettings = { setting = it },
                        onRename = { renaming = it },
                        onMove = { move(listOf(it)) },
                        onConvertAgain = { again ->
                            val issue = AppCompatibility.issueForGame(this, again)
                            if (issue == null) {
                                convert(again)
                            } else {
                                problem =
                                    AppCompatibility.problemForKnownIssue(again, issue, "Convert anyway") {
                                        convert(again)
                                    }
                            }
                        },
                        onToOriginals = { move(listOf(it), Games::moveToOriginals) },
                        onHide = {
                            HiddenGames.hide(this, it)
                            Toast.makeText(this, "${it.label} is now under Hidden.", Toast.LENGTH_SHORT).show()
                        },
                        onReset = { chosen, undo -> resetting = chosen to undo },
                        onRemove = { removing = it },
                    ),
                    close,
                )
            }

            HomeTab.Originals -> {
                SparePanel(game, busy, { move(listOf(game), Games::moveBack) }, { deletingSpare = game }, close)
            }

            HomeTab.Hidden -> {
                HiddenPanel(game, { show(game) }, close)
            }
        }
    }

    var readingLicenses by remember { mutableStateOf(false) }
    if (readingLicenses) LicensesPage { readingLicenses = false }

    // Searching the whole phone takes a moment, so only when the app opens (above) and on the refresh button.
    // Back from Android's settings: check the permissions again.
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        if (setup != null) refresh()
        // An install or removal that finished converting while the app was in the background:
        // Android wouldn't show its confirmation then, so it shows now (once).
        Confirmation.waiting.getAndSet(null)?.let { runCatching { startActivity(it) } }
    }

    Column(Modifier.fillMaxSize().background(Background).safeDrawingPadding()) {
        Row(
            Modifier.fillMaxWidth().padding(top = 18.dp, end = 14.dp, bottom = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(Modifier.weight(1f).padding(start = 18.dp)) {
                Text(
                    "Game Bridge",
                    color = PrimaryText,
                    fontSize = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    modifier = Modifier.alignByBaseline(),
                )
                Text(
                    remember { Updates.installedVersion(applicationContext) },
                    color = Muted,
                    fontSize = 14.sp,
                    maxLines = 1,
                    modifier = Modifier.alignByBaseline().padding(start = 8.dp),
                )
            }
            // Asked again as files move, so the button goes as soon as the last one has.
            val outside = visibleGames.orEmpty().filter(Game::needsMove)
            val moved = Conversions.moved
            if (setup == null && (outside.isNotEmpty() || moved != null)) {
                MoveAllButton(
                    moved?.let { (done, total) ->
                        "Moved $done/$total"
                    } ?: "Move all (${outside.size})",
                    counting =
                        moved != null,
                    enabled = !busy,
                ) { move(outside) }
                Spacer(Modifier.width(8.dp))
            }
            BackupButton(
                enabled =
                    setup == null && !Conversions.moving && !Conversions.unpacking && !Backups.restoring,
            ) {
                backingUp =
                    true
            }
            Spacer(Modifier.width(8.dp))
            val refreshing = searching || Updates.checking
            RefreshButton(
                enabled = !refreshing && setup == null,
                spinning = refreshing && setup == null,
                onClick = {
                    refresh()
                    Updates.checkNow(applicationContext)
                },
            )
        }
        // Secondary tabs appear only once Originals or Hidden holds a card.
        val spares = if (setup == null) originals.orEmpty() else emptyList()
        val hidden = if (setup == null) hiddenGames else emptyList()
        val currentTab =
            when {
                MainActivity.activeTab == HomeTab.Originals && spares.isNotEmpty() -> HomeTab.Originals
                MainActivity.activeTab == HomeTab.Hidden && hidden.isNotEmpty() -> HomeTab.Hidden
                else -> HomeTab.Games
            }
        val update = Updates.available ?: Updates.ready
        if (update != null && setup == null) UpdateBar(update)
        if (spares.isNotEmpty() || hidden.isNotEmpty()) {
            HomeTabSwitch(spares.size, hidden.size, currentTab) { MainActivity.activeTab = it }
        }
        when {
            setup != null -> {
                SetupSteps(setup!!)
            }

            currentTab == HomeTab.Originals -> {
                LazyVerticalGrid(
                    columns = GridCells.Fixed(2),
                    contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 24.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    items(spares, key = { it.file?.path ?: it.packageName }) { game ->
                        SpareCard(game, onMenu = { pressed = game to HomeTab.Originals })
                    }
                }
            }

            currentTab == HomeTab.Hidden -> {
                HiddenGamesGrid(hidden, onShow = ::show, onMenu = { pressed = it to HomeTab.Hidden })
            }

            games == null -> {
                Message("Looking for games")
            }

            games!!.isEmpty() -> {
                Message(
                    "No games yet. Download a game's APK, XAPK, APKM, APKS or IPA file, then tap ↻.",
                )
                BottomLinks { readingLicenses = true }
            }

            visibleGames.isNullOrEmpty() -> {
                Message("All games are hidden.")
                BottomLinks { readingLicenses = true }
            }

            else -> {
                LazyVerticalGrid(
                    columns = GridCells.Fixed(2),
                    contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 24.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    items(visibleGames, key = { it.file?.path ?: it.packageName }) { game ->
                        GameCard(game, states[game.stateKey] ?: CardState.Ready, busy, onConvert = {
                            when (game.action) {
                                Action.PlayIphone -> launchIphoneGame(game)?.let { problem = it }
                                Action.UnpackIphone -> unpack(game)
                                else -> convert(game)
                            }
                        }, onReplace = { replacing = game }, onMove = { move(listOf(game)) }, onMenu = {
                            pressed = game to HomeTab.Games
                        }, onOpen = {
                            launchInstalledGame(game)?.let { problem = it }
                        }, onProblem = { problem = it })
                    }
                    item(span = { GridItemSpan(maxLineSpan) }) { BottomLinks { readingLicenses = true } }
                }
            }
        }
    }
}

/**
 * The two permissions Game Bridge needs, each with a button to its page in Android's
 * settings. The screen checks again when the user comes back.
 */
@Composable
internal fun MainActivity.SetupSteps(setup: Setup) {
    Column(Modifier.padding(horizontal = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            "Two quick steps before your first game",
            color = Color(0xFFE8E8EE),
            fontSize = 17.sp,
            fontWeight = FontWeight.SemiBold,
            modifier = Modifier.padding(start = 6.dp, top = 4.dp),
        )
        SetupStep(
            1,
            "Find games",
            "Lets Game Bridge see game files in Downloads and your other folders.",
            setup.files,
        ) {
            startActivity(
                Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName")),
            )
        }
        SetupStep(
            2,
            "Install games",
            "Lets Game Bridge install the games it converts, and copy their game data.",
            setup.installs,
        ) {
            startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")))
        }
    }
}

@Composable
internal fun MainActivity.SetupStep(
    number: Int,
    title: String,
    text: String,
    done: Boolean,
    onAllow: () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(CardColor)
            .padding(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(28.dp).clip(CircleShape).background(if (done) Track else Accent),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                "$number",
                color = if (done) Muted else Color.White,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
            )
        }
        Row(Modifier.weight(1f).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(title, color = PrimaryText, fontSize = 15.sp)
            InfoButton(InfoNote(title, text))
        }
        if (done) {
            Text("✓ Done", color = AccentText, fontSize = 13.sp)
        } else {
            Button(
                onClick = onAllow,
                colors = ButtonDefaults.buttonColors(containerColor = Accent),
                contentPadding = PaddingValues(horizontal = 16.dp),
                modifier = Modifier.height(36.dp),
            ) { Text("Allow", fontSize = 13.sp) }
        }
    }
}

@Composable
internal fun MainActivity.Message(text: String) {
    Text(text, color = Muted, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 18.dp, vertical = 8.dp))
}
