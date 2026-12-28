// The panel that opens when a game's card is pressed and held: its internet switch and everything to do with the game.
// Used by MainScreen.kt. Uses PanelParts.kt for its looks, OfflineAccess.kt for the switch, and ShowInFolder.kt.
// Main parts: GameActions (what MainScreen does for a line), GamePanel, SparePanel, HiddenPanel and InternetSwitch.

package dev.braxten.gamebridge

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** What the main screen does when a line of a game's panel is tapped. */
internal class GameActions(
    val onSettings: (Game) -> Unit,
    val onRename: (Game) -> Unit,
    val onMove: (Game) -> Unit,
    val onConvertAgain: (Game) -> Unit,
    val onToOriginals: (Game) -> Unit,
    val onHide: (Game) -> Unit,
    val onReset: (game: Game, undo: Boolean) -> Unit,
    val onRemove: (Game) -> Unit,
)

/** A game's panel. A line is there only when it can be used now; the card's own button isn't repeated. */
@Composable
internal fun MainActivity.GamePanel(
    game: Game,
    state: CardState,
    busy: Boolean,
    actions: GameActions,
    onDismiss: () -> Unit,
) {
    val done = state == CardState.Done
    val placed = !game.needsMove
    val installed = !game.isIphone && game.action != Action.UnpackIphone && Games.isInstalled(this, game.packageName)
    val plays = if (game.isIphone) placed else installed
    BottomPanel(game.label, game.icon, onDismiss) { closeThen ->
        // Null until known, so the lines keep their places while it is looked up.
        val supported by produceState<Boolean?>(if (game.isIphone) true else null, game) {
            value = withContext(Dispatchers.IO) { OfflineBridge.supportsGame(applicationContext, game) }
        }
        val converted = done && game.action == Action.Convert
        if (plays && (converted || supported == true)) {
            InternetSwitch(game, supported != false)
            PanelLine()
            if (supported != false) {
                PanelRow("Settings", R.drawable.icon_settings) { closeThen { actions.onSettings(game) } }
            }
        }
        if (game.isIphone && placed) {
            PanelRow("Rename", R.drawable.icon_edit) { closeThen { actions.onRename(game) } }
            if (!IphoneApps.isInstalled(this@GamePanel, game)) {
                PanelRow("Install app", R.drawable.icon_download, info = INSTALL_INFO) {
                    closeThen { installIphoneApp(game) }
                }
            }
        }
        if (done && !placed && !busy) {
            PanelRow("Move to ${Games.FOLDER}", R.drawable.icon_drive_file_move) { closeThen { actions.onMove(game) } }
        }
        val canConvert = game.file != null || Games.isConverted(this@GamePanel, game.packageName)
        if (converted && placed && !busy && canConvert) {
            PanelRow("Convert again", R.drawable.icon_autorenew) { closeThen { actions.onConvertAgain(game) } }
        }
        FolderRow(game, closeThen)
        if (game.file != null && !busy) {
            PanelRow("Move to Originals", R.drawable.icon_inventory_2, info = ORIGINALS_INFO) {
                closeThen { actions.onToOriginals(game) }
            }
        }
        PanelRow("Hide", R.drawable.icon_visibility_off) { closeThen { actions.onHide(game) } }
        val canRemove = !game.isIphone && (installed || game.file != null)
        if (plays || canRemove) PanelLine()
        if (plays) {
            if (game.isIphone && GameResets.canUndo(filesDir, game.file!!.nameWithoutExtension)) {
                PanelRow("Undo reset", R.drawable.icon_undo) { closeThen { actions.onReset(game, true) } }
            }
            PanelRow("Reset progress", R.drawable.icon_restart_alt, ErrorText) {
                closeThen { actions.onReset(game, false) }
            }
        }
        if (canRemove) {
            PanelRow(if (installed) "Remove" else "Delete file", R.drawable.icon_delete, ErrorText) {
                closeThen { actions.onRemove(game) }
            }
        }
    }
}

/** The panel of a spare copy in Originals. */
@Composable
internal fun MainActivity.SparePanel(
    game: Game,
    busy: Boolean,
    onMoveBack: () -> Unit,
    onDelete: () -> Unit,
    onDismiss: () -> Unit,
) {
    BottomPanel(game.label, game.icon, onDismiss) { closeThen ->
        if (!busy) PanelRow("Move back to Games", R.drawable.icon_drive_file_move) { closeThen(onMoveBack) }
        FolderRow(game, closeThen)
        // Like a game's card: an iPhone game's file isn't deleted from here.
        if (!game.isIphone) {
            PanelLine()
            PanelRow("Delete file", R.drawable.icon_delete, ErrorText) { closeThen(onDelete) }
        }
    }
}

/** The panel of a hidden game. */
@Composable
internal fun MainActivity.HiddenPanel(
    game: Game,
    onShow: () -> Unit,
    onDismiss: () -> Unit,
) {
    BottomPanel(game.label, game.icon, onDismiss) { closeThen ->
        PanelRow("Show in Games", R.drawable.icon_visibility) { closeThen(onShow) }
        FolderRow(game, closeThen)
    }
}

@Composable
private fun MainActivity.FolderRow(
    game: Game,
    closeThen: (() -> Unit) -> Unit,
) {
    val file = game.file ?: return
    PanelRow("Show in folder", R.drawable.icon_folder_open) { closeThen { showInFolder(file) } }
}

/** A game's internet access. Turning it off also ends recording. */
@Composable
internal fun MainActivity.InternetSwitch(
    game: Game,
    supported: Boolean = true,
    withIcon: Boolean = true,
) {
    val scope = rememberCoroutineScope()
    val access = OfflineAccess.access(game).takeIf { supported }
    // Read again whenever the state was, so coming back from Android's settings clears the note.
    val status = OfflineAccess.status(game)
    val blocked = access?.internet == true && status != null && !OfflineBridge.isNetworkGranted(this, game)
    PanelSwitch(
        "Internet access",
        on = access?.internet ?: !game.isIphone,
        icon = R.drawable.icon_public.takeIf { withIcon },
        info =
            when {
                !supported -> OLD_CONVERSION_INFO
                blocked -> networkBlockedInfo(game)
                else -> null
            },
        enabled = access != null,
    ) { on -> scope.launch { chooseAccess(game, Access(internet = on, record = false)) } }
}

private fun MainActivity.networkBlockedInfo(game: Game) =
    InfoNote(
        "No network permission",
        "Android keeps ${if (game.isIphone) "Game Bridge" else game.label} off the internet. " +
            "Allow Network in its permissions.",
        NoticeText,
        "Open permissions",
    ) { OfflineBridge.openNetworkPermissions(this, game) }

private val OLD_CONVERSION_INFO =
    InfoNote(
        "Internet access",
        "This game was converted by an older Game Bridge. Tap Convert again to use this switch.",
        NoticeText,
    )

private val INSTALL_INFO =
    InfoNote("Install app", "Gives the game its own icon among your phone's apps. It still plays through Game Bridge.")

private val ORIGINALS_INFO =
    InfoNote("Originals", "Keeps the game's file as a spare copy, away from your games. You can move it back anytime.")
