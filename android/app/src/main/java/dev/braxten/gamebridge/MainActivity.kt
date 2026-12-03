package dev.braxten.gamebridge

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.Settings
import android.text.format.DateUtils
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.layout.layout
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlin.math.floor
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private val Background = Color(0xFF14161C)
private val CardColor = Color(0xFF1F2230)
private val Accent = Color(0xFF5B7CFA)
private val AccentText = Color(0xFF9FB2FF)
private val Muted = Color(0xFF9AA0AD)
private val Track = Color(0xFF2B2F3F)
private val ErrorText = Color(0xFFFF8A80)
private val NoticeText = Color(0xFFFFCC80)
/** A card's button for a step before the game can be played (Move, Convert, Install…): amber, with dark text. */
private val StepColor = Color(0xFFE0A040)
private val StepText = Color(0xFF1B1406)

/** The space around a checkbox's box inside its 48 dp touch area: a checkbox row moves left by it, so the box lines up with the text above. */
private val CheckboxInset = 14.dp

/** The space between a text button's edge and its text. */
private val TextButtonInset = 12.dp

/** The backup panel's outlined buttons: a faint accent edge. */
private val SheetOutline = BorderStroke(1.dp, Accent.copy(alpha = 0.4f))

/**
 * Where the folder picker opens. Left to itself it opens the last folder used, and a cloud
 * folder whose app is busy uploading leaves the picker blank until the upload ends.
 */
private val PHONE_STORAGE = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:")

/** One turn of the refresh arrow while a search runs. */
private const val SPIN_MILLIS = 900

/** What a game's card shows. */
sealed class CardState {
    object Ready : CardState()
    class Working(val progress: Progress) : CardState()
    object Done : CardState()
    /** `replace`: it was a replace, so trying again replaces again. */
    class Failed(val reason: String, val replace: Boolean = false) : CardState()

    /** Another copy of the game, signed by someone else, is installed: Android won't install over it. */
    object OtherCopy : CardState()
}

/** What the setup screen shows: which of Android's two permissions the user has given. */
private class Setup(val files: Boolean, val installs: Boolean)

class MainActivity : ComponentActivity() {
    companion object {
        /**
         * Whether "Install unknown apps" was on when this process started. Android opens other apps'
         * Android/obb folders (for game data) to an installer only at process start, so turning it
         * on later needs a restart.
         */
        private var installsAtStart: Boolean? = null

        /** The switch under the title is on "Originals": kept while the app runs (turning the phone rebuilds the screen), starts on "Games". */
        private var showOriginals by mutableStateOf(false)
    }

    /** Starts the app again in a new process (Android's settings changes take effect then). */
    private fun restart() {
        startActivity(Intent.makeRestartActivityTask(ComponentName(this, MainActivity::class.java)))
        Runtime.getRuntime().exit(0)
    }

    override fun onStart() {
        super.onStart()
        Confirmation.appVisible = true
    }

    override fun onStop() {
        Confirmation.appVisible = false
        super.onStop()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (installsAtStart == null) installsAtStart = packageManager.canRequestPackageInstalls()
        Backups.syncAutoBackup(this)
        enableEdgeToEdge()
        setContent {
            MaterialTheme(colorScheme = darkColorScheme(primary = Accent, background = Background, surface = CardColor)) {
                Screen()
            }
        }
    }

    /** Each card's button for the games in `found`, from what is installed now (a card that is converting or failed keeps its state). */
    private fun updateStates(found: List<Game>) {
        val states = Conversions.states
        val activeKeys = found.mapTo(HashSet()) { it.stateKey }
        if (!Conversions.unpacking) {
            states.keys.filter { (it.startsWith("ipa:") || it.startsWith("ios:")) && it !in activeKeys }.forEach(states::remove)
        }
        for (game in found) {
            val key = game.stateKey
            val state = states[key]
            if (state !is CardState.Working && state !is CardState.Failed) {
                states[key] = when {
                    // Nothing to install: it plays from its folder (or waits to unpack).
                    game.action == Action.PlayIphone || game.action == Action.UnpackIphone -> CardState.Ready
                    game.action == Action.Install && Games.isInstalled(this, game.packageName) -> CardState.Done
                    game.action == Action.Install -> CardState.Ready
                    Games.isConverted(this, game.packageName) -> CardState.Done
                    // Installed but not by Game Bridge: the original from elsewhere.
                    Games.isInstalled(this, game.packageName) -> CardState.OtherCopy
                    else -> CardState.Ready
                }
            }
        }
    }

    @Composable
    private fun Screen() {
        val scope = rememberCoroutineScope()
        var games by remember { mutableStateOf<List<Game>?>(null) }
        // The spare copies in Game Bridge/Originals, shown on the switch's other side.
        var originals by remember { mutableStateOf<List<Game>?>(null) }
        // Back to the games when the last spare copy goes (not before the list is known, which would undo a kept choice).
        LaunchedEffect(originals?.isEmpty()) { if (originals?.isEmpty() == true) showOriginals = false }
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
                val result = withContext(Dispatchers.IO) {
                    val needed = Setup(Environment.isExternalStorageManager(), packageManager.canRequestPackageInstalls())
                    if (!needed.files || !needed.installs) return@withContext null to needed
                    Games.scan(this@MainActivity).also { updateStates(it.games) } to null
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
                    if (restoring || Backups.restoreState != null) pendingIphoneApps = found.games
                    else {
                        pendingIphoneApps = null
                        updateIphoneApps(found.games)
                    }
                }
                if (searchAgain) refresh()
                // Android/obb opens up only in a process started with the switch on.
                if (setup == null && installsAtStart == false) restart()
            }
        }

        // The list the last search found shows at once; the search below then adds and removes cards.
        LaunchedEffect(Unit) {
            val saved = withContext(Dispatchers.IO) { Games.saved(this@MainActivity)?.also { updateStates(it.games) } }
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
            Conversions.consumeUnpackWarning()?.let { Toast.makeText(this@MainActivity, it, Toast.LENGTH_LONG).show() }
        }

        fun convert(game: Game) =
            Conversions.convert(this@MainActivity, game, replace = (states[game.stateKey] as? CardState.Failed)?.replace == true)

        fun unpack(game: Game) {
            val problem = when {
                Backups.status != null -> "Wait for the backup to finish, then unpack."
                Backups.restoring -> "Wait for the restore to finish, then unpack."
                else -> null
            }
            if (problem != null) {
                Toast.makeText(this@MainActivity, problem, Toast.LENGTH_LONG).show()
                return
            }
            Conversions.unpack(this@MainActivity, game)
        }

        // The game whose Replace dialog is showing.
        var replacing by remember { mutableStateOf<Game?>(null) }
        replacing?.let { game ->
            ReplaceDialog(game, onDismiss = { replacing = null }) {
                replacing = null
                Conversions.convert(this@MainActivity, game, replace = true)
            }
        }

        // The game whose Remove dialog is showing.
        var removing by remember { mutableStateOf<Game?>(null) }

        // The iPhone game whose Rename dialog is showing.
        var renaming by remember { mutableStateOf<Game?>(null) }
        renaming?.let { game ->
            RenameDialog(game, onDismiss = { renaming = null }) { name ->
                renaming = null
                IphoneGames.rename(this@MainActivity, game.packageName, name)
                refresh()
            }
        }

        // The iPhone game whose Settings box is showing.
        var setting by remember { mutableStateOf<Game?>(null) }
        setting?.let { game -> SettingsDialog(game, onDismiss = { setting = null }) }

        // The game whose "Reset progress…" (or for an iPhone game, "Undo reset") box is showing.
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
        fun move(moving: List<Game>, how: (Context, Game) -> String? = Games::move) {
            val problem = when {
                Backups.status != null -> "Wait for the backup to finish, then move."
                Backups.restoring -> "Wait for the restore to finish, then move."
                moving.any { it.action == Action.PlayIphone } && iphoneGameRunning() -> "Close the iPhone game first, then move."
                else -> null
            }
            if (problem != null) {
                Toast.makeText(this@MainActivity, problem, Toast.LENGTH_LONG).show()
                return
            }
            Conversions.move(this@MainActivity, moving, how) { moveProblem ->
                moveProblem?.let { Toast.makeText(this@MainActivity, it, Toast.LENGTH_LONG).show() }
                refresh()
            }
        }

        /**
         * Uninstalls the game and/or deletes its file, then searches again so the card updates or goes.
         * A `spare` copy's card is in Originals, and the game's own card keeps its state.
         */
        fun remove(game: Game, uninstall: Boolean, deleteFile: Boolean, spare: Boolean = false) {
            scope.launch {
                val problems = withContext(Dispatchers.IO) {
                    listOfNotNull(
                        if (uninstall) Installer(this@MainActivity).uninstall(game.packageName) else null,
                        if (deleteFile) game.file?.let(Installer(this@MainActivity)::delete) else null,
                    )
                }
                problems.firstOrNull()?.let { Toast.makeText(this@MainActivity, it, Toast.LENGTH_LONG).show() }
                // Gone from the phone: the card goes now, not when the search below ends.
                val fileGone = game.file?.exists() != true
                if (spare) {
                    if (fileGone) originals = originals?.filterNot { it.file == game.file }
                } else {
                    states.remove(game.stateKey)
                    val stillInstalled = game.action != Action.PlayIphone && game.action != Action.UnpackIphone &&
                        Games.isInstalled(this@MainActivity, game.packageName)
                    if (fileGone && !stillInstalled) {
                        games = games?.filterNot { it.packageName == game.packageName && it.file == game.file }
                    }
                }
                refresh()
            }
        }

        removing?.let { game ->
            val installed = game.action != Action.PlayIphone && game.action != Action.UnpackIphone && Games.isInstalled(this, game.packageName)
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
            if (Backups.status != null || Backups.restoring || Conversions.unpacking) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }
        if (backingUp) BackupSheet(games.orEmpty(), onDismiss = { backingUp = false }, onRestore = { backingUp = false; restoring = true })
        if (restoring || Backups.restoreState != null) RestoreDialog(
            onDismiss = {
                val refreshNeeded = Backups.restoredAny
                val deferred = pendingIphoneApps
                pendingIphoneApps = null
                Backups.clearRestore()
                restoring = false
                if (refreshNeeded) refresh() else deferred?.let(::updateIphoneApps)
            },
        )

        // Searching the whole phone takes a moment, so only when the app opens (above) and on the refresh button.
        // Back from Android's settings: check the permissions again.
        LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
            if (setup != null) refresh()
            // An install or removal that finished converting while the app was in the background:
            // Android wouldn't show its confirmation then, so it shows now (once).
            Confirmation.waiting.getAndSet(null)?.let { runCatching { startActivity(it) } }
        }

        Column(Modifier.fillMaxSize().background(Background).safeDrawingPadding()) {
            Row(Modifier.fillMaxWidth().padding(end = 14.dp), verticalAlignment = Alignment.Bottom) {
                Text(
                    "Game Bridge",
                    color = Color(0xFFE8E8EE),
                    fontSize = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f).padding(start = 18.dp, top = 22.dp, bottom = 4.dp),
                )
                // Asked again as files move, so the button goes as soon as the last one has.
                val outside = games.orEmpty().filter(Games::needsMove)
                val moved = Conversions.moved
                if (setup == null && (outside.isNotEmpty() || moved != null)) {
                    MoveAllButton(moved?.let { (done, total) -> "Moved $done/$total" } ?: "Move all (${outside.size})", counting = moved != null, enabled = !busy) { move(outside) }
                    Spacer(Modifier.width(8.dp))
                }
                BackupButton(enabled = setup == null && !Conversions.moving && !Conversions.unpacking && !Backups.restoring) { backingUp = true }
                Spacer(Modifier.width(8.dp))
                RefreshButton(enabled = !searching && setup == null, spinning = searching && setup == null, onClick = ::refresh)
            }
            // Only once Originals holds a spare copy.
            val spares = if (setup == null) originals.orEmpty() else emptyList()
            val onOriginals = showOriginals && spares.isNotEmpty()
            Text(
                if (onOriginals) "Spare copies kept in ${Games.FOLDER}/Originals." else "Game APKs, XAPKs, IPAs and data files on this phone.",
                color = Muted,
                fontSize = 13.sp,
                modifier = Modifier.padding(start = 18.dp, bottom = 14.dp),
            )
            if (spares.isNotEmpty()) {
                TabSwitch(spares.size, onOriginals) { showOriginals = it }
            }
            when {
                setup != null -> SetupSteps(setup!!)
                onOriginals -> LazyVerticalGrid(
                    columns = GridCells.Fixed(2),
                    contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 24.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    items(spares, key = { it.file?.path ?: it.packageName }) { game ->
                        SpareCard(game, busy, onMoveBack = { move(listOf(game), Games::moveBack) }, onDelete = { deletingSpare = game })
                    }
                }
                games == null -> Message("Looking for games…")
                games!!.isEmpty() -> Message("No games or game bundles on this phone. Download a game's APK, XAPK, APKM, APKS or IPA file, then tap ↻.")
                else -> LazyVerticalGrid(
                    columns = GridCells.Fixed(2),
                    contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 24.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    items(games!!, key = { it.file?.path ?: it.packageName }) { game ->
                        GameCard(game, states[game.stateKey] ?: CardState.Ready, busy, onConvert = {
                            when (game.action) {
                                Action.PlayIphone -> IphoneGames.play(this@MainActivity, game)
                                Action.UnpackIphone -> unpack(game)
                                else -> convert(game)
                            }
                        }, onReplace = { replacing = game }, onRemove = { removing = game }, onRename = { renaming = game }, onSettings = { setting = game }, onReset = { undo -> resetting = game to undo }, onMove = { move(listOf(game)) }, onToOriginals = { move(listOf(game), Games::moveToOriginals) }, onOpen = {
                            packageManager.getLaunchIntentForPackage(game.packageName)?.let(::startActivity)
                        })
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
    private fun SetupSteps(setup: Setup) {
        Column(Modifier.padding(horizontal = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                "Two quick steps before your first game",
                color = Color(0xFFE8E8EE),
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.padding(start = 6.dp, top = 4.dp),
            )
            SetupStep(1, "Find games", "Lets Game Bridge see game files in Downloads and your other folders.", setup.files) {
                startActivity(Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName")))
            }
            SetupStep(2, "Install games", "Lets Game Bridge install the games it converts, and copy their game data.", setup.installs) {
                startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")))
            }
            Text(
                "Android asks you to confirm each game install.",
                color = Muted,
                fontSize = 12.sp,
                modifier = Modifier.padding(start = 6.dp),
            )
        }
    }

    @Composable
    private fun SetupStep(number: Int, title: String, text: String, done: Boolean, onAllow: () -> Unit) {
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(CardColor).padding(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(28.dp).clip(CircleShape).background(if (done) Track else Accent), contentAlignment = Alignment.Center) {
                Text("$number", color = if (done) Muted else Color.White, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            }
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                Text(title, color = Color(0xFFE8E8EE), fontSize = 15.sp)
                Text(text, color = Muted, fontSize = 12.sp, modifier = Modifier.padding(top = 2.dp))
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

    /** The round "search the phone again" button next to the title; dimmed while a search runs. */
    @Composable
    private fun RefreshButton(enabled: Boolean, spinning: Boolean, onClick: () -> Unit) {
        // Turns while a search runs, counterclockwise like the arrow points; when it ends, the turn
        // finishes instead of jumping back.
        val turn = remember { Animatable(0f) }
        LaunchedEffect(spinning) {
            if (spinning) {
                while (true) turn.animateTo(turn.value - 360f, tween(SPIN_MILLIS, easing = LinearEasing))
            } else {
                val end = floor(turn.value / 360f) * 360f
                turn.animateTo(end, tween(((turn.value - end) / 360f * SPIN_MILLIS).toInt(), easing = LinearEasing))
                turn.snapTo(0f)
            }
        }
        Box(
            Modifier.size(40.dp).clip(CircleShape).background(CardColor).clickable(enabled = enabled, onClick = onClick),
            contentAlignment = Alignment.Center,
        ) {
            RefreshIcon(if (enabled || spinning) AccentText else Muted, turn.value)
        }
    }

    /**
     * A circle arrow drawn by hand: a font's arrow sign sits off-center and is too thin. The
     * whole shape (ring plus arrowhead) is centered, so the arrowhead doesn't pull it up and right.
     * It turns `degrees` around the ring's own middle, which then sits still; turning the whole
     * drawing would swing the ring around the button's middle by that centering shift.
     */
    @Composable
    private fun RefreshIcon(color: Color, degrees: Float = 0f) {
        Canvas(Modifier.size(24.dp)) {
            val stroke = 2.8.dp.toPx()
            val head = 5.5.dp.toPx()
            val radius = (size.minDimension - stroke) / 2 - 2.5.dp.toPx()
            val start = Math.toRadians(-60.0)
            val tip = Offset(center.x + radius * Math.cos(start).toFloat(), center.y + radius * Math.sin(start).toFloat())
            // The arrowhead points back along the ring from where it starts.
            val forward = Offset(Math.sin(start).toFloat(), -Math.cos(start).toFloat())
            val outward = Offset(Math.cos(start).toFloat(), Math.sin(start).toFloat())
            val corners = listOf(tip + forward * head, tip + outward * (head * 0.75f), tip - outward * (head * 0.75f))
            val xs = corners.map { it.x } + listOf(center.x - radius - stroke / 2, center.x + radius + stroke / 2)
            val ys = corners.map { it.y } + listOf(center.y - radius - stroke / 2, center.y + radius + stroke / 2)
            translate(center.x - (xs.min() + xs.max()) / 2, center.y - (ys.min() + ys.max()) / 2) { rotate(degrees, pivot = center) {
                drawArc(
                    color, startAngle = -60f, sweepAngle = 290f, useCenter = false,
                    topLeft = Offset(center.x - radius, center.y - radius), size = Size(radius * 2, radius * 2),
                    style = Stroke(stroke, cap = StrokeCap.Round),
                )
                drawPath(Path().apply {
                    moveTo(corners[0].x, corners[0].y)
                    lineTo(corners[1].x, corners[1].y)
                    lineTo(corners[2].x, corners[2].y)
                    close()
                }, color)
            } }
        }
    }

    @Composable
    private fun Message(text: String) {
        Text(text, color = Muted, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 18.dp, vertical = 8.dp))
    }

    @Composable
    private fun GameCard(game: Game, state: CardState, busy: Boolean, onConvert: () -> Unit, onReplace: () -> Unit, onRemove: () -> Unit, onRename: () -> Unit, onSettings: () -> Unit, onReset: (undo: Boolean) -> Unit, onMove: () -> Unit, onToOriginals: () -> Unit, onOpen: () -> Unit) {
        // Outside the Game Bridge folder: Move comes before anything else (an installed game keeps Open).
        val outside = remember(game, Conversions.moved) { Games.needsMove(game) }
        // Press and hold a card for its menu; a running conversion can't be removed under itself.
        var menu by remember { mutableStateOf(false) }
        // A failed card shows a short line; tapping the card shows the whole reason.
        var why by remember { mutableStateOf(false) }
        // Likewise for a game whose data file isn't in place.
        var dataWhy by remember { mutableStateOf(false) }
        if (dataWhy) DataDialog(game, onDismiss = { dataWhy = false })
        if (why && state is CardState.Failed) {
            AlertDialog(
                onDismissRequest = { why = false },
                containerColor = CardColor,
                title = { Text(if (game.action == Action.UnpackIphone) "${game.label} didn't unpack" else "${game.label} didn't install", color = Color(0xFFE8E8EE)) },
                text = { Text(state.reason, color = Muted, fontSize = 14.sp) },
                confirmButton = { TextButton(onClick = { why = false }) { Text("OK", color = AccentText) } },
            )
        }
        Box {
            Column(
                Modifier.clip(RoundedCornerShape(16.dp)).background(CardColor)
                    .combinedClickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = {
                            when {
                                outside && state != CardState.Done -> {}
                                state is CardState.Failed -> why = true
                                state == CardState.OtherCopy && !busy -> onReplace()
                                needsDataNotice(game, state) -> dataWhy = true
                            }
                        },
                        onLongClick = { if (state !is CardState.Working) menu = true },
                    )
                    .padding(14.dp).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) { CardContent(game, state, busy, outside, onConvert, onReplace, onMove, onOpen) }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Track) {
                val close = { menu = false }
                if (state == CardState.Done) MenuItem("Open") { close(); onOpen() }
                if (outside) {
                    if (!busy) MenuItem("Move to ${Games.FOLDER}") { close(); onMove() }
                } else if (game.action == Action.PlayIphone) {
                    MenuItem("Play") { close(); onConvert() }
                    MenuItem("Rename") { close(); onRename() }
                    MenuItem("Settings…") { close(); onSettings() }
                    MenuItem("Reset progress…") { close(); onReset(false) }
                    if (GameResets.canUndo(filesDir, game.file!!.nameWithoutExtension)) MenuItem("Undo reset") { close(); onReset(true) }
                    if (!IphoneApps.isInstalled(this@MainActivity, game)) MenuItem("Install app") { close(); installIphoneApp(game) }
                } else if (game.file != null && !busy) when (state) {
                    CardState.Ready -> MenuItem(when (game.action) {
                        Action.UnpackIphone -> "Unpack"
                        Action.Install -> "Install"
                        else -> "Convert"
                    }) { close(); onConvert() }
                    CardState.Done -> if (game.action == Action.Convert) MenuItem("Convert again") { close(); onConvert() }
                    is CardState.Failed -> MenuItem("Try again") { close(); onConvert() }
                    CardState.OtherCopy -> MenuItem("Replace") { close(); onReplace() }
                    is CardState.Working -> {}
                }
                // Only the card's file goes; it then shows under Originals.
                if (game.file != null && !busy) MenuItem("Move to Originals") { close(); onToOriginals() }
                val installed = game.action != Action.PlayIphone && game.action != Action.UnpackIphone &&
                    Games.isInstalled(this@MainActivity, game.packageName)
                if (game.action != Action.PlayIphone && installed) MenuItem("Reset progress…") { close(); onReset(false) }
                if (game.action != Action.PlayIphone && (installed || game.file != null)) MenuItem(if (installed) "Remove" else "Delete file", ErrorText) { close(); onRemove() }
            }
        }
    }

    @Composable
    private fun MenuItem(text: String, color: Color = Color(0xFFE8E8EE), onClick: () -> Unit) {
        DropdownMenuItem(text = { Text(text, color = color, fontSize = 14.sp) }, onClick = onClick)
    }

    /** A card's icon and name. */
    @Composable
    private fun CardTop(game: Game) {
        Box(Modifier.size(72.dp).clip(RoundedCornerShape(18.dp)).background(Track)) {
            game.icon?.let { Image(it.asImageBitmap(), contentDescription = null, modifier = Modifier.fillMaxSize()) }
        }
        Spacer(Modifier.height(10.dp))
        Text(
            game.label,
            color = Color(0xFFE8E8EE),
            fontSize = 14.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
    }

    /**
     * "Games" | "Originals (N)" under the title, as wide as the grid: a pill with the chosen side
     * filled in the accent blue.
     */
    @Composable
    private fun TabSwitch(originals: Int, onOriginals: Boolean, onChoose: (Boolean) -> Unit) {
        Row(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 12.dp).fillMaxWidth().height(40.dp).clip(CircleShape).background(CardColor).padding(3.dp)) {
            listOf(false to "Games", true to "Originals ($originals)").forEach { (side, text) ->
                val chosen = side == onOriginals
                Box(
                    Modifier.weight(1f).fillMaxHeight().clip(CircleShape).background(if (chosen) Accent else Color.Transparent)
                        .clickable { onChoose(side) },
                    contentAlignment = Alignment.Center,
                ) { Text(text, color = if (chosen) Color.White else Muted, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1) }
            }
        }
    }

    /**
     * A spare copy in Game Bridge/Originals: its icon and name, nothing to press. Press and hold
     * it to move it back among the games, or to delete it.
     */
    @Composable
    private fun SpareCard(game: Game, busy: Boolean, onMoveBack: () -> Unit, onDelete: () -> Unit) {
        var menu by remember { mutableStateOf(false) }
        // Like a game's card: an iPhone game's file isn't deleted from here.
        val canDelete = game.action != Action.PlayIphone
        Box {
            Column(
                Modifier.clip(RoundedCornerShape(16.dp)).background(CardColor)
                    .combinedClickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = {},
                        onLongClick = { if (!busy || canDelete) menu = true },
                    )
                    .padding(14.dp).fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                CardTop(game)
                Text("Spare copy", color = Muted, fontSize = 11.sp, maxLines = 1, modifier = Modifier.padding(top = 3.dp))
            }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Track) {
                val close = { menu = false }
                if (!busy) MenuItem("Move back") { close(); onMoveBack() }
                if (canDelete) MenuItem("Delete file", ErrorText) { close(); onDelete() }
            }
        }
    }

    @Composable
    private fun CardContent(game: Game, state: CardState, busy: Boolean, outside: Boolean, onConvert: () -> Unit, onReplace: () -> Unit, onMove: () -> Unit, onOpen: () -> Unit) {
        Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
            CardTop(game)
            // Same line in every state, so a failure doesn't make the card taller than its neighbour.
            if (outside && state != CardState.Done && state !is CardState.Working) {
                Text("${game.place} · move first", color = NoticeText, fontSize = 11.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 3.dp))
            } else if (state is CardState.Failed) {
                Text(if (game.action == Action.UnpackIphone) "Didn't unpack · tap for why" else "Didn't install · tap for why", color = ErrorText, fontSize = 11.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 3.dp))
            } else if (state == CardState.OtherCopy) {
                Text("Already installed · tap to replace", color = NoticeText, fontSize = 11.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 3.dp))
            } else if (needsDataNotice(game, state)) {
                Text("Needs game data · tap", color = NoticeText, fontSize = 11.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 3.dp))
            } else {
                // Where the game file is until it is installed.
                val subtext = when {
                    game.action == Action.PlayIphone -> "iPhone game"
                    game.action == Action.UnpackIphone -> if (game.place == "${Games.FOLDER}/iPhone" || game.place.endsWith("/${Games.FOLDER}/iPhone")) "iPhone game" else "${game.place} · iPhone game"
                    state == CardState.Done -> "Installed"
                    else -> game.place
                }
                Text(subtext, color = Muted, fontSize = 11.sp, maxLines = 1,
                    overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 3.dp))
            }
            Spacer(Modifier.height(10.dp))
            // Every state uses the same 36dp slot, so cards keep their height while converting.
            Box(Modifier.fillMaxWidth().height(36.dp), contentAlignment = Alignment.Center) {
                when {
                    outside && state != CardState.Done && state !is CardState.Working -> CardButton("Move", play = false, enabled = !busy, onClick = onMove)
                    else -> when (state) {
                    CardState.Ready -> when (game.action) {
                        // Playing an iPhone game doesn't wait for a conversion.
                        Action.PlayIphone -> CardButton("Play", play = true, enabled = true, onClick = onConvert)
                        Action.UnpackIphone -> CardButton("Unpack", play = false, enabled = !busy, onClick = onConvert)
                        Action.Install -> CardButton("Install", play = false, enabled = !busy, onClick = onConvert)
                        Action.Convert -> CardButton("Convert", play = false, enabled = !busy, onClick = onConvert)
                    }
                    is CardState.Working -> Column(Modifier.fillMaxWidth()) {
                        Text("${state.progress.percent}% · ${state.progress.text}", color = Muted, fontSize = 12.sp, maxLines = 1,
                            overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth())
                        Spacer(Modifier.height(8.dp))
                        LinearProgressIndicator(
                            progress = { state.progress.percent / 100f },
                            color = Accent,
                            trackColor = Track,
                            modifier = Modifier.fillMaxWidth().height(4.dp),
                        )
                    }
                    CardState.Done -> CardButton("Play", play = true, enabled = true, onClick = onOpen)
                    CardState.OtherCopy -> CardButton("Replace", play = false, enabled = !busy, onClick = onReplace)
                    is CardState.Failed -> CardButton("Try again", play = false, enabled = !busy, onClick = onConvert)
                    }
                }
            }
        }
    }

    /**
     * A card's button, filling its slot: Play in the accent blue, every step before a game can be
     * played (Move, Convert, Install, Replace, Try again) in amber.
     */
    @Composable
    private fun CardButton(text: String, play: Boolean, enabled: Boolean, onClick: () -> Unit) {
        Button(
            onClick = onClick,
            enabled = enabled,
            colors = if (play) ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White)
                else ButtonDefaults.buttonColors(containerColor = StepColor, contentColor = StepText),
            contentPadding = PaddingValues(0.dp),
            modifier = Modifier.fillMaxSize(),
        ) { Text(text, fontSize = 13.sp) }
    }

    /**
     * A game that needs a separate data file shows a notice when the file isn't in place: before
     * converting only when it isn't on the phone at all (else it is copied on install), after
     * installing whenever it is still missing.
     */
    private fun needsDataNotice(game: Game, state: CardState): Boolean =
        state !is CardState.Working && !game.dataInPlace && (game.looseData == null || state == CardState.Done)

    /** What the game data file is and what to do about it. */
    @Composable
    private fun DataDialog(game: Game, onDismiss: () -> Unit) {
        val known = Games.knownData[game.dataFile]
        val size = known?.let { " For this game it's about ${it.size / 1_000_000} MB." } ?: " It is usually a few hundred MB."
        val next = when (val found = game.looseData) {
            null -> "Get it from the same place you got the game. Put the file, or the .zip it came in, in Downloads. " +
                "Then tap ↻ and Convert: Game Bridge finds it, checks it and puts it where the game looks for it."
            else -> "Found it in ${found.where}. Press and hold the card, tap Convert again, and Game Bridge puts it where the game looks for it."
        }
        AlertDialog(
            onDismissRequest = onDismiss,
            containerColor = CardColor,
            title = { Text("${game.label} needs its game data", color = Color(0xFFE8E8EE)) },
            text = {
                Column {
                    Text("Besides the APK, this game comes with a second, big file holding its pictures, sounds and levels. " +
                        "Download sites call it the \"cache\", \"OBB\" or \"data\" file; it ends in .obb and often comes " +
                        "in a .zip together with the APK.$size Without it the game stops while loading.",
                        color = Muted, fontSize = 14.sp)
                    Text(next, color = Color(0xFFE8E8EE), fontSize = 14.sp, modifier = Modifier.padding(vertical = 10.dp))
                    Text("Its exact name: ${game.dataFile.orEmpty()}", color = Muted, fontSize = 12.sp)
                }
            },
            confirmButton = { TextButton(onClick = onDismiss) { Text("OK", color = AccentText) } },
        )
    }

    /**
     * Asks before replacing a copy of the game that came from elsewhere: Android won't install a
     * copy signed by Game Bridge over it, so it has to go, and its saved progress with it.
     */
    /** Makes or updates the iPhone games' own apps, one at a time, off the main thread. */
    private fun updateIphoneApps(games: List<Game>) {
        if (games.none { it.action == Action.PlayIphone }) return
        IphoneGames.updateShortcuts(this, games)
        Thread {
            val problems = IphoneApps.update(applicationContext, games)
            problems.firstOrNull()?.let { runOnUiThread { Toast.makeText(this, it, Toast.LENGTH_LONG).show() } }
        }.start()
    }

    /** The card's "Install app": asks again even after a no. */
    private fun installIphoneApp(game: Game) {
        Thread {
            val problem = IphoneApps.install(applicationContext, game)
            runOnUiThread { Toast.makeText(this, problem ?: "${game.label} is now in your apps.", Toast.LENGTH_LONG).show() }
        }.start()
    }

    /** A new name for an iPhone game; empty goes back to the game's own name. */
    @Composable
    private fun RenameDialog(game: Game, onDismiss: () -> Unit, onConfirm: (String) -> Unit) {
        var name by remember { mutableStateOf(game.label) }
        AlertDialog(
            onDismissRequest = onDismiss,
            containerColor = CardColor,
            title = { Text("Rename ${game.label}", color = Color(0xFFE8E8EE)) },
            text = {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    singleLine = true,
                    colors = OutlinedTextFieldDefaults.colors(
                        focusedTextColor = Color(0xFFE8E8EE),
                        unfocusedTextColor = Color(0xFFE8E8EE),
                        focusedBorderColor = AccentText,
                        cursorColor = AccentText,
                    ),
                )
            },
            confirmButton = { TextButton(onClick = { onConfirm(name) }) { Text("Rename", color = AccentText) } },
            dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel", color = AccentText) } },
        )
    }

    /** An iPhone game's on/off settings (GameSettings); each switch is saved as it's flipped. */
    @Composable
    private fun SettingsDialog(game: Game, onDismiss: () -> Unit) {
        var choices by remember { mutableStateOf(GameSettings.choices(filesDir, game.packageName)) }
        AlertDialog(
            onDismissRequest = onDismiss,
            containerColor = CardColor,
            title = { Text("${game.label} settings", color = Color(0xFFE8E8EE)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    for (item in GameSettings.settings) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(item.title, color = Color(0xFFE8E8EE), fontSize = 15.sp)
                                Text(item.description, color = Muted, fontSize = 13.sp)
                            }
                            Spacer(Modifier.width(12.dp))
                            Switch(
                                checked = choices[item.key] == true,
                                onCheckedChange = { on ->
                                    GameSettings.set(filesDir, game.packageName, item.key, on)
                                    choices = GameSettings.choices(filesDir, game.packageName)
                                },
                                colors = SwitchDefaults.colors(checkedTrackColor = AccentText),
                            )
                        }
                    }
                    Text("Changes apply the next time the game starts.", color = Muted, fontSize = 13.sp)
                }
            },
            confirmButton = { TextButton(onClick = onDismiss) { Text("Done", color = AccentText) } },
        )
    }

    @Composable
    private fun ReplaceDialog(game: Game, onDismiss: () -> Unit, onConfirm: () -> Unit) {
        AlertDialog(
            onDismissRequest = onDismiss,
            containerColor = CardColor,
            title = { Text("Replace ${game.label}?", color = Color(0xFFE8E8EE)) },
            text = {
                Text(
                    "${game.label} is already installed from somewhere else, and Android only lets one copy in. " +
                        "Game Bridge first makes its copy, then removes the installed one (Android asks you) and installs " +
                        "its copy. Saved progress is deleted with the old copy, unless the game saves it online. " +
                        "Updates from the Play Store stop for this game.",
                    color = Muted, fontSize = 14.sp,
                )
            },
            confirmButton = { TextButton(onClick = onConfirm) { Text("Replace", color = ErrorText) } },
            dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel", color = AccentText) } },
        )
    }

    /**
     * An iPhone game's "Reset progress…" or "Undo reset", off the main thread: the game is closed
     * first, then GameResets moves its saves (not while a backup reads them).
     */
    private fun resetIphoneGame(game: Game, undo: Boolean) {
        if (Backups.status != null || Backups.restoring || Backups.resetting) {
            Toast.makeText(this, if (Backups.restoring) "Wait for the restore to finish, then reset." else "Wait for the backup to finish, then reset.", Toast.LENGTH_LONG).show()
            return
        }
        val name = game.file!!.nameWithoutExtension
        Backups.resetting = true
        Thread {
            try {
                Backups.closeIphoneGame(applicationContext)
                val problem = if (undo) GameResets.undo(filesDir, name) else GameResets.reset(filesDir, name)
                val done = if (undo) "${game.label} has its saves from before the reset back." else "${game.label} starts fresh. \"Undo reset\" in its menu brings the saves back."
                runOnUiThread { Toast.makeText(this, problem ?: done, Toast.LENGTH_LONG).show() }
            } finally {
                Backups.resetting = false
            }
        }.start()
    }

    /** An Android game's saves are its own app's data: only its App info page can clear them. */
    private fun openAppInfo(game: Game) {
        startActivity(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", game.packageName, null)))
    }

    /** Asks before resetting a game's progress (or undoing an iPhone game's reset). */
    @Composable
    private fun ResetDialog(game: Game, undo: Boolean, onDismiss: () -> Unit, onConfirm: () -> Unit) {
        val (title, text, button) = when {
            undo -> Triple("Undo the reset of ${game.label}?", "The saves from before the reset come back. Progress made since then is lost.", "Undo reset")
            game.action == Action.PlayIphone -> Triple("Reset ${game.label}?", "The game starts from the beginning. Its old saves are kept aside, so \"Undo reset\" can bring them back until the next reset.", "Reset")
            else -> Triple("Reset ${game.label}?", "Android's App info page for the game opens. Tap Storage & cache, then Clear storage. This can't be undone.", "Open App info")
        }
        AlertDialog(
            onDismissRequest = onDismiss,
            containerColor = CardColor,
            title = { Text(title, color = Color(0xFFE8E8EE)) },
            text = { Text(text, color = Muted, fontSize = 14.sp) },
            confirmButton = {
                Row(Modifier.bleed(end = TextButtonInset), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = onDismiss) { Text("Cancel", color = AccentText) }
                    TextButton(onClick = onConfirm) { Text(button, color = ErrorText) }
                }
            },
        )
    }

    /**
     * Asks before removing. An installed game is uninstalled (its saves go with it), with a box to
     * delete the original file too when it is on the phone; a game that is only a file offers
     * to delete that file.
     */
    @Composable
    private fun RemoveDialog(game: Game, installed: Boolean, onDismiss: () -> Unit, onConfirm: (uninstall: Boolean, deleteFile: Boolean) -> Unit) {
        var deleteFile by remember { mutableStateOf(false) }
        val fileName = game.file?.let { "${game.place}/${it.name}" }
        AlertDialog(
            onDismissRequest = onDismiss,
            containerColor = CardColor,
            title = { Text(if (installed) "Remove ${game.label}?" else "Delete ${game.label}'s file?", color = Color(0xFFE8E8EE)) },
            text = {
                Column {
                    Text(
                        if (installed) "This uninstalls the game and its saved progress." else "$fileName will be deleted from this phone.",
                        color = Muted, fontSize = 14.sp,
                    )
                    if (installed && fileName != null) {
                        Row(
                            Modifier.padding(top = 14.dp).bleed(start = CheckboxInset).clip(RoundedCornerShape(8.dp)).clickable { deleteFile = !deleteFile }
                                .padding(end = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Checkbox(deleteFile, onCheckedChange = { deleteFile = it },
                                colors = CheckboxDefaults.colors(checkedColor = Accent, uncheckedColor = AccentText))
                            Column {
                                Text("Also delete the original file", color = Color(0xFFE8E8EE), fontSize = 14.sp)
                                Text(fileName, color = Muted, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                }
            },
            confirmButton = {
                Row(Modifier.bleed(end = TextButtonInset), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = onDismiss) { Text("Cancel", color = AccentText) }
                    TextButton(onClick = { onConfirm(installed, !installed || deleteFile) }) {
                        Text(if (installed) "Remove" else "Delete", color = ErrorText)
                    }
                }
            },
        )
    }

    /** The round backup button next to refresh: an arrow going up out of a tray. */
    /** "Move all (N)" next to the backup button, while games are outside the Game Bridge folder; "Moved 2/6" while they move. */
    @Composable
    private fun MoveAllButton(text: String, counting: Boolean, enabled: Boolean, onClick: () -> Unit) {
        val colors = ButtonDefaults.buttonColors(containerColor = Accent)
        Button(
            onClick = onClick,
            enabled = enabled,
            // Same look while it counts, so it doesn't turn gray.
            colors = if (counting) ButtonDefaults.buttonColors(containerColor = Accent, disabledContainerColor = Accent, disabledContentColor = colors.contentColor) else colors,
            contentPadding = PaddingValues(horizontal = 14.dp),
            modifier = Modifier.height(40.dp),
        ) { Text(text, fontSize = 13.sp) }
    }

    /** Game Bridge's iPhone game screen runs in its own process (":ios"), alive while a game plays. */
    private fun iphoneGameRunning() = Backups.iphoneGameRunning(this)

    @Composable
    private fun BackupButton(enabled: Boolean, onClick: () -> Unit) {
        Box(
            Modifier.size(40.dp).clip(CircleShape).background(CardColor).clickable(enabled = enabled, onClick = onClick),
            contentAlignment = Alignment.Center,
        ) {
            val color = if (enabled) AccentText else Muted
            Canvas(Modifier.size(24.dp)) {
                val stroke = 2.6.dp.toPx()
                val style = Stroke(stroke, cap = StrokeCap.Round, join = androidx.compose.ui.graphics.StrokeJoin.Round)
                val left = size.width * 0.2f
                val right = size.width * 0.8f
                val bottom = size.height * 0.82f
                // The tray.
                drawPath(Path().apply {
                    moveTo(left, size.height * 0.6f)
                    lineTo(left, bottom)
                    lineTo(right, bottom)
                    lineTo(right, size.height * 0.6f)
                }, color, style = style)
                // The arrow.
                val top = size.height * 0.16f
                drawLine(color, Offset(center.x, size.height * 0.64f), Offset(center.x, top), stroke, StrokeCap.Round)
                drawPath(Path().apply {
                    moveTo(center.x - size.width * 0.2f, top + size.height * 0.2f)
                    lineTo(center.x, top)
                    lineTo(center.x + size.width * 0.2f, top + size.height * 0.2f)
                }, color, style = style)
            }
        }
    }

    /**
     * The backup panel, up from the bottom: the folder and the last backup, then Restore and Back up.
     * While a backup runs it shows what is being copied and how far the whole backup is, with Cancel
     * and Hide; when one finishes here, what it saved.
     */
    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun BackupSheet(games: List<Game>, onDismiss: () -> Unit, onRestore: () -> Unit) {
        val context = this@MainActivity
        val scope = rememberCoroutineScope()
        val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
        // Slides down first, then goes (not when the slide was stopped, by a drag, and it stays open).
        fun close(then: () -> Unit) {
            scope.launch {
                sheet.hide()
                if (!sheet.isVisible) then()
            }
        }
        var folder by remember { mutableStateOf(Backups.folder(context)) }
        var autoOn by remember { mutableStateOf(Backups.autoEnabled(context)) }
        var autoDays by remember { mutableStateOf(Backups.autoDays(context)) }
        var converted by remember { mutableStateOf<List<Pair<String, java.io.File?>>?>(null) }
        var iphone by remember { mutableStateOf<List<Backups.IphoneSave>>(emptyList()) }
        LaunchedEffect(Unit) {
            withContext(Dispatchers.IO) {
                iphone = Backups.iphoneGames(context, games)
                converted = Backups.convertedGames(context, games)
            }
        }
        var folderName by remember { mutableStateOf(Backups.savedFolderName(context)) }
        LaunchedEffect(folder) { folder?.let { folderName = withContext(Dispatchers.IO) { Backups.folderName(context, it) } } }
        val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { tree ->
            if (tree != null) {
                Backups.setFolder(context, tree)
                folderName = null
                folder = Backups.folder(context)
            }
        }
        val status = Backups.status
        // Whether a backup ran while this panel was open, so it shows what it saved afterwards.
        var ran by remember { mutableStateOf(status != null) }
        LaunchedEffect(status) { if (status != null) ran = true }
        val count = converted?.let { it.size + iphone.size }
        val folderText = if (folder == null) "Not chosen yet" else folderName ?: "Loading…"
        ModalBottomSheet(
            onDismissRequest = onDismiss,
            sheetState = sheet,
            containerColor = CardColor,
            scrimColor = Color.Black.copy(alpha = 0.55f),
            dragHandle = { BottomSheetDefaults.DragHandle(color = Track) },
        ) {
            Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, bottom = 24.dp)) {
                Text("Backups", color = Color(0xFFE8E8EE), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                Spacer(Modifier.height(6.dp))
                val progress = Backups.progress
                when {
                    status != null -> {
                        Row(Modifier.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(if (Backups.stopping) "Stopping…" else progress?.let { "Backing up ${it.label}" } ?: status, color = Color(0xFFE8E8EE), fontSize = 15.sp, maxLines = 1,
                                overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                            progress?.let { Text("${it.percent}%", color = AccentText, fontSize = 15.sp, modifier = Modifier.padding(start = 12.dp)) }
                        }
                        LinearProgressIndicator(
                            progress = { (progress?.percent ?: 0) / 100f },
                            color = Accent,
                            trackColor = Track,
                            drawStopIndicator = {},
                            gapSize = 0.dp,
                            modifier = Modifier.fillMaxWidth().padding(top = 12.dp).height(6.dp).clip(RoundedCornerShape(3.dp)),
                        )
                        Text(if (Backups.stopping) "Finishing the file it is copying" else (progress?.let { "${it.detail} · " } ?: "") + "keep Game Bridge open",
                            color = Muted, fontSize = 12.sp, modifier = Modifier.padding(top = 8.dp))
                        Row(Modifier.fillMaxWidth().padding(top = 22.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            val canCancel = !Backups.stopping
                            OutlinedButton(enabled = canCancel, onClick = { Backups.cancel() },
                                border = BorderStroke(1.dp, if (canCancel) ErrorText.copy(alpha = 0.5f) else Track), modifier = Modifier.weight(1f).height(44.dp)) {
                                Text("Cancel", color = if (canCancel) ErrorText else Muted, fontSize = 14.sp)
                            }
                            OutlinedButton(onClick = { close(onDismiss) }, border = SheetOutline, modifier = Modifier.weight(1f).height(44.dp)) {
                                Text("Hide", color = AccentText, fontSize = 14.sp)
                            }
                        }
                    }
                    ran && Backups.problem == null && !Backups.stopped -> {
                        val size = android.text.format.Formatter.formatShortFileSize(context, Backups.lastSize(context))
                        val saved = Backups.lastGames(context)
                        SheetRow("Backed up just now", "$saved ${if (saved == 1) "game" else "games"} · $size") {
                            Text("✓", color = AccentText, fontSize = 18.sp)
                        }
                        SheetRow("Folder", folderText, divider = false) {}
                        Button(
                            onClick = { close(onDismiss) },
                            colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White),
                            modifier = Modifier.fillMaxWidth().padding(top = 20.dp).height(44.dp),
                        ) { Text("Done", fontSize = 14.sp) }
                    }
                    else -> {
                        SheetRow("Folder", folderText) {
                            TextButton(onClick = { pick.launch(PHONE_STORAGE) }, modifier = Modifier.bleed(end = TextButtonInset)) {
                                Text(if (folder == null) "Choose" else "Change", color = AccentText, fontSize = 14.sp)
                            }
                        }
                        val autoDetail = when {
                            folder == null -> "Pick a folder first"
                            !autoOn -> "Off"
                            else -> "Runs in the background on Wi-Fi"
                        }
                        SheetRow("Automatic backup", autoDetail, divider = !autoOn, bottomPadding = if (autoOn) 8.dp else 13.dp) {
                            Switch(
                                checked = autoOn,
                                onCheckedChange = { on ->
                                    autoOn = on
                                    Backups.setAutoEnabled(context, on)
                                },
                                colors = SwitchDefaults.colors(checkedTrackColor = AccentText),
                            )
                        }
                        if (autoOn) {
                            Row(
                                Modifier.fillMaxWidth().padding(bottom = 14.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                listOf(1 to "Daily", 3 to "Every 3 days", 7 to "Weekly").forEach { (days, label) ->
                                    val picked = autoDays == days
                                    Box(
                                        Modifier
                                            .weight(1f)
                                            .height(34.dp)
                                            .clip(CircleShape)
                                            .background(if (picked) Accent else Track)
                                            .clickable {
                                                autoDays = days
                                                Backups.setAutoDays(context, days)
                                            },
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Text(
                                            label,
                                            color = if (picked) Color.White else Muted,
                                            fontSize = 12.sp,
                                            fontWeight = FontWeight.Medium,
                                            maxLines = 1,
                                        )
                                    }
                                }
                            }
                            HorizontalDivider(color = Track)
                        }
                        val last = Backups.lastBackup(context)
                        val lastText = when {
                            count == null -> "Looking for games…"
                            Backups.problem != null -> "Didn't finish"
                            Backups.stopped -> "Stopped partway"
                            last == 0L -> "Never"
                            // Backups from before Game Bridge counted their games say only when.
                            else -> (if (System.currentTimeMillis() - last < DateUtils.MINUTE_IN_MILLIS) "Just now" else DateUtils.getRelativeTimeSpanString(last).toString()) +
                                Backups.lastGames(context).let { if (it > 0) " · $it ${if (it == 1) "game" else "games"}" else "" }
                        }
                        SheetRow("Last backup", lastText, divider = Backups.problem == null && !Backups.stopped) {}
                        Backups.problem?.let { Text(it, color = ErrorText, fontSize = 12.sp, modifier = Modifier.padding(top = 10.dp)) }
                        if (Backups.stopped) Text("Back up again to finish. Files already copied aren't copied again.", color = Muted, fontSize = 12.sp,
                            modifier = Modifier.padding(top = 10.dp))
                        // The Game Bridge folder is backed up even with no game installed.
                        val canBackUp = folder != null && count != null
                        val canRestore = folder != null
                        Row(Modifier.fillMaxWidth().padding(top = 20.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            OutlinedButton(enabled = canRestore, onClick = { close(onRestore) }, border = if (canRestore) SheetOutline else BorderStroke(1.dp, Track),
                                modifier = Modifier.weight(1f).height(44.dp)) {
                                Text("Restore", color = if (canRestore) AccentText else Muted, fontSize = 14.sp)
                            }
                            Button(
                                enabled = canBackUp,
                                onClick = { Backups.backUp(context, converted.orEmpty(), iphone) },
                                colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White, disabledContainerColor = Track, disabledContentColor = Muted),
                                modifier = Modifier.weight(1.4f).height(44.dp),
                            ) { Text(if (Backups.problem != null) "Try again" else "Back up", fontSize = 14.sp) }
                        }
                    }
                }
            }
        }
    }

    /** One row of the backup panel: a name with a line under it, and its control on the right. */
    @Composable
    private fun SheetRow(title: String, detail: String, divider: Boolean = true, bottomPadding: Dp = 13.dp, onClick: (() -> Unit)? = null, end: @Composable () -> Unit) {
        Column {
            Row(
                Modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier).padding(top = 13.dp, bottom = bottomPadding),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f).padding(end = 12.dp)) {
                    Text(title, color = Color(0xFFE8E8EE), fontSize = 15.sp)
                    Text(detail, color = Muted, fontSize = 12.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 2.dp))
                }
                end()
            }
            if (divider) HorizontalDivider(color = Track)
        }
    }

    /**
     * Lets a control reach out past its slot by its own see-through padding, so the visible part
     * (a button's text, a checkbox's box) lines up with the dialog's text edges.
     */
    private fun Modifier.bleed(start: Dp = 0.dp, end: Dp = 0.dp) = layout { measurable, constraints ->
        val (left, extra) = start.roundToPx() to (start + end).roundToPx()
        val placeable = measurable.measure(constraints.offset(horizontal = extra))
        layout(placeable.width - extra, placeable.height) { placeable.place(-left, 0) }
    }

    /** One row in the Restore games dialog: the backup and whether it is already on this phone. */
    private class RestoreRow(val game: SavedGame, val installed: Boolean, val onPhone: Boolean)

    /** A crisp drawn check mark (consistent stroke across devices, optically centered in its box). */
    @Composable
    private fun CheckMark(color: Color, modifier: Modifier = Modifier.size(14.dp)) {
        Canvas(modifier) {
            val stroke = 2.dp.toPx()
            drawPath(
                Path().apply {
                    moveTo(size.width * 0.18f, size.height * 0.52f)
                    lineTo(size.width * 0.42f, size.height * 0.76f)
                    lineTo(size.width * 0.84f, size.height * 0.26f)
                },
                color,
                style = Stroke(stroke, cap = StrokeCap.Round, join = androidx.compose.ui.graphics.StrokeJoin.Round),
            )
        }
    }

    /**
     * The games in the backup folder with checkboxes so the user can restore all missing games in
     * one tap or uncheck any to skip. iPhone games that already have files and saves on this phone
     * start unchecked so newer progress isn't overwritten unless checked manually.
     */
    @Composable
    private fun RestoreDialog(onDismiss: () -> Unit) {
        val context = this@MainActivity
        val state = Backups.restoreState
        val running = state?.running == true
        var rows by remember { mutableStateOf<List<RestoreRow>?>(null) }
        var loadError by remember { mutableStateOf<String?>(null) }
        var selected by remember { mutableStateOf<Set<String>>(emptySet()) }
        var initialized by remember { mutableStateOf(false) }

        DisposableEffect(Unit) {
            Backups.restoreDialogOpen = true
            onDispose { Backups.restoreDialogOpen = false }
        }

        val busyReason = when {
            Backups.status != null -> "Wait for the backup to finish, then restore."
            Conversions.busy -> "Wait for the current task to finish, then restore."
            else -> null
        }

        fun snapshotRows(games: List<SavedGame>): List<RestoreRow> =
            games.map { game -> RestoreRow(game, installed = game.inPlace(context), onPhone = game.iphoneOnPhone(context)) }

        LaunchedEffect(Unit) {
            val existing = Backups.restoreState?.allGames
            val loaded = withContext(Dispatchers.IO) {
                if (existing != null) Result.success(existing) else runCatching { Backups.list(context) }
            }
            val list = loaded.getOrElse { failure ->
                loadError = "Couldn't read the backup folder: ${failure.message ?: failure.javaClass.simpleName}"
                emptyList()
            }
            val built = withContext(Dispatchers.IO) { snapshotRows(list) }
            rows = built
            if (!initialized) {
                selected = built.filter { !it.installed && !it.onPhone }.mapTo(HashSet()) { it.game.key }
                initialized = true
            }
        }

        // Refresh installed/on-phone status when a restore run finishes, keeping only unfinished ones checked.
        LaunchedEffect(state?.running, state) {
            val finished = state?.takeIf { !it.running } ?: return@LaunchedEffect
            val currentRows = rows ?: return@LaunchedEffect
            val refreshed = withContext(Dispatchers.IO) { snapshotRows(currentRows.map { it.game }) }
            rows = refreshed
            selected = refreshed.filter { row ->
                if (row.installed) return@filter false
                when (finished.items[row.game.key]) {
                    is RestoreItemState.Done -> false
                    is RestoreItemState.Failed, is RestoreItemState.Stopped -> true
                    else -> row.game.key in selected && !row.onPhone
                }
            }.mapTo(HashSet()) { it.game.key }
        }

        val list = rows.orEmpty()
        val checkableKeys = list.filter { !it.installed }.mapTo(HashSet()) { it.game.key }
        val missingKeys = list.filter { !it.installed && !it.onPhone }.mapTo(HashSet()) { it.game.key }
        val toggleTarget = missingKeys.ifEmpty { checkableKeys }
        val allSelected = toggleTarget.isNotEmpty() && toggleTarget.all { it in selected }
        val chosen = list.filter { !it.installed && it.game.key in selected }.map { it.game }

        AlertDialog(
            onDismissRequest = { if (!running) onDismiss() },
            containerColor = CardColor,
            title = {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text("Restore games", color = Color(0xFFE8E8EE), modifier = Modifier.weight(1f))
                    if (!running && toggleTarget.isNotEmpty()) {
                        TextButton(
                            onClick = { selected = if (allSelected) emptySet() else toggleTarget },
                            modifier = Modifier.bleed(end = TextButtonInset),
                        ) {
                            Text(if (allSelected) "Clear all" else "Select all", color = AccentText, fontSize = 13.sp)
                        }
                    }
                }
            },
            text = {
                Column {
                    if (state != null) {
                        if (state.running) {
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    if (state.stopping) "Stopping…" else "Restoring ${state.currentLabel}",
                                    color = Color(0xFFE8E8EE),
                                    fontSize = 13.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                                Text(
                                    "${(state.index + 1).coerceAtMost(state.games.size)} of ${state.games.size}",
                                    color = AccentText,
                                    fontSize = 13.sp,
                                    modifier = Modifier.padding(start = 10.dp),
                                )
                            }
                            LinearProgressIndicator(
                                progress = { state.overallFraction },
                                color = Accent,
                                trackColor = Track,
                                drawStopIndicator = {},
                                gapSize = 0.dp,
                                modifier = Modifier.fillMaxWidth().padding(top = 8.dp).height(5.dp).clip(RoundedCornerShape(3.dp)),
                            )
                        } else {
                            val done = state.items.values.count { it is RestoreItemState.Done }
                            val failed = state.items.values.count { it is RestoreItemState.Failed }
                            val total = state.games.size
                            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                val summary = when {
                                    failed == 0 && !state.stopped -> "Restored $done ${if (done == 1) "game" else "games"}"
                                    state.stopped -> "Stopped · restored $done of $total" + if (failed > 0) " · $failed didn't finish" else ""
                                    else -> "Restored $done of $total · $failed didn't finish"
                                }
                                Text(
                                    summary,
                                    color = if (failed > 0) ErrorText else if (state.stopped) Muted else Color(0xFFE8E8EE),
                                    fontSize = 13.sp,
                                    modifier = Modifier.weight(1f),
                                )
                                if (failed == 0 && !state.stopped) CheckMark(AccentText, Modifier.padding(start = 8.dp).size(16.dp))
                            }
                        }
                        HorizontalDivider(color = Track, modifier = Modifier.padding(top = 10.dp, bottom = 6.dp))
                    }
                    if (busyReason != null && !running) {
                        Text(busyReason, color = NoticeText, fontSize = 12.sp, modifier = Modifier.padding(bottom = 8.dp))
                    }
                    Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
                        when {
                            loadError != null -> Text(loadError!!, color = ErrorText, fontSize = 13.sp)
                            rows == null -> Text("Reading the backup…", color = Muted, fontSize = 14.sp)
                            list.isEmpty() -> Text("No finished backups in this folder.", color = Muted, fontSize = 14.sp)
                        }
                        list.forEach { row ->
                            val game = row.game
                            val itemState = state?.items?.get(game.key)
                            val checkable = !running && !row.installed
                            val checked = game.key in selected
                            val dim = row.installed || (running && itemState == null)
                            Row(
                                Modifier
                                    .fillMaxWidth()
                                    .bleed(start = 6.dp, end = 6.dp)
                                    .clip(RoundedCornerShape(10.dp))
                                    .then(
                                        if (checkable) Modifier.clickable {
                                            selected = if (checked) selected - game.key else selected + game.key
                                        } else Modifier,
                                    )
                                    .padding(horizontal = 6.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (!running) {
                                    Box(Modifier.width(30.dp), contentAlignment = Alignment.CenterStart) {
                                        when {
                                            row.installed -> Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) { CheckMark(Muted) }
                                            checked -> Box(
                                                Modifier.size(20.dp).clip(RoundedCornerShape(4.dp)).background(Accent),
                                                contentAlignment = Alignment.Center,
                                            ) { CheckMark(Color.White) }
                                            else -> Box(
                                                Modifier.size(20.dp).clip(RoundedCornerShape(4.dp)).border(1.8.dp, AccentText, RoundedCornerShape(4.dp)),
                                            )
                                        }
                                    }
                                }
                                Box(Modifier.size(36.dp).alpha(if (dim) 0.5f else 1f).clip(RoundedCornerShape(8.dp)).background(Track)) {
                                    game.icon?.let { Image(it.asImageBitmap(), contentDescription = null, modifier = Modifier.fillMaxSize()) }
                                }
                                Column(Modifier.weight(1f).padding(start = 10.dp)) {
                                    Text(
                                        game.label,
                                        color = if (dim) Muted else Color(0xFFE8E8EE),
                                        fontSize = 14.sp,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    val baseDetail = listOf(
                                        game.versionName.takeIf { it.isNotEmpty() }?.let { "v$it" },
                                        android.text.format.Formatter.formatShortFileSize(context, game.size),
                                        game.savesFrom?.let { "saved " + DateUtils.getRelativeTimeSpanString(it, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE) },
                                    ).filterNotNull().joinToString(" · ")
                                    val (detail, detailColor, detailLines) = when (itemState) {
                                        is RestoreItemState.Working -> Triple(itemState.detail, AccentText, 1)
                                        is RestoreItemState.Failed -> Triple(itemState.reason, ErrorText, 2)
                                        else -> Triple(baseDetail, Muted, 1)
                                    }
                                    Text(detail, color = detailColor, fontSize = 11.sp, maxLines = detailLines, overflow = TextOverflow.Ellipsis)
                                }
                                val statusTag: Pair<String, Color>? = if (running) {
                                    when {
                                        row.installed -> "Installed" to Muted
                                        itemState is RestoreItemState.Done -> "Done" to AccentText
                                        itemState is RestoreItemState.Working -> "Working…" to Muted
                                        itemState is RestoreItemState.Waiting -> "Waiting" to Muted
                                        itemState is RestoreItemState.Failed -> "Failed" to ErrorText
                                        itemState is RestoreItemState.Stopped -> "Stopped" to Muted
                                        else -> "Skipped" to Muted
                                    }
                                } else {
                                    when {
                                        itemState is RestoreItemState.Done -> "Done" to AccentText
                                        itemState is RestoreItemState.Failed -> "Failed" to ErrorText
                                        itemState is RestoreItemState.Stopped -> "Stopped" to Muted
                                        row.installed -> "Installed" to Muted
                                        row.onPhone -> "On phone" to Muted
                                        else -> null
                                    }
                                }
                                statusTag?.let { (text, color) ->
                                    Text(text, color = color, fontSize = 12.sp, maxLines = 1, modifier = Modifier.padding(start = 8.dp))
                                }
                            }
                        }
                    }
                }
            },
            confirmButton = {
                if (state != null && state.running) {
                    val canStop = !state.stopping
                    OutlinedButton(
                        enabled = canStop,
                        onClick = { Backups.stopRestore() },
                        border = BorderStroke(1.dp, if (canStop) ErrorText.copy(alpha = 0.5f) else Track),
                    ) {
                        Text(if (canStop) "Stop" else "Stopping…", color = if (canStop) ErrorText else Muted, fontSize = 14.sp)
                    }
                } else {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        TextButton(onClick = onDismiss) { Text("Close", color = AccentText) }
                        if (checkableKeys.isNotEmpty()) {
                            Button(
                                enabled = chosen.isNotEmpty() && busyReason == null,
                                onClick = { Backups.restoreAll(context, list.map { it.game }, chosen) },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = Accent,
                                    contentColor = Color.White,
                                    disabledContainerColor = Track,
                                    disabledContentColor = Muted,
                                ),
                            ) {
                                Text(if (chosen.isNotEmpty()) "Restore (${chosen.size})" else "Restore", fontSize = 14.sp)
                            }
                        }
                    }
                }
            },
        )
    }
}
