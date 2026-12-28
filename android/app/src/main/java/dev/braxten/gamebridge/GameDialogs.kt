// The pop-up boxes a game card opens: data notice, rename, replace, reset, remove, and Move all.
// Used by GameCards.kt and MainScreen.kt. Uses the iPhone app helpers and Games.kt.
// Main parts: DataDialog, RenameDialog, ReplaceDialog, ResetDialog, RemoveDialog, MoveAllButton.

package dev.braxten.gamebridge

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * A game that needs a separate data file shows a notice when the file isn't in place: before
 * converting only when it isn't on the phone at all (else it is copied on install), after
 * installing whenever it is still missing.
 */
internal fun MainActivity.needsDataNotice(
    game: Game,
    state: CardState,
): Boolean = state !is CardState.Working && game.dataMissing && (game.looseData == null || state == CardState.Done)

/** What the game data file is and what to do about it. */
@Composable
internal fun MainActivity.DataDialog(
    game: Game,
    onDismiss: () -> Unit,
) {
    val size = Games.knownData[game.dataFile]?.let { " (about ${it.size / 1_000_000} MB)" }.orEmpty()
    val next =
        when (val found = game.looseData) {
            null -> "Put it, or the .zip it came in, in Downloads. Then tap ↻ and Convert."
            else -> "It is in ${found.where}. Press and hold the card, then tap Convert again."
        }
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = CardColor,
        title = { Text("${game.label} needs its game data", color = Color(0xFFE8E8EE)) },
        text = {
            Text(
                "The game comes with a second file, its OBB or data file$size, and stops without it. $next\n\n" +
                    game.dataFile.orEmpty(),
                color = PrimaryText,
                fontSize = 14.sp,
            )
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("OK", color = AccentText) } },
    )
}

/** Makes or updates the iPhone games' own apps, one at a time, off the main thread. */
internal fun MainActivity.updateIphoneApps(games: List<Game>) {
    if (games.none { it.action == Action.PlayIphone }) return
    IphoneGames.updateShortcuts(this, games)
    Thread {
        val problems = IphoneApps.update(applicationContext, games)
        problems.firstOrNull()?.let { runOnUiThread { Toast.makeText(this, it, Toast.LENGTH_LONG).show() } }
    }.start()
}

/** The card's "Install app": asks again even after a no. */
internal fun MainActivity.installIphoneApp(game: Game) {
    Thread {
        val problem = IphoneApps.install(applicationContext, game)
        runOnUiThread {
            Toast
                .makeText(
                    this,
                    problem ?: "${game.label} is now in your apps.",
                    Toast.LENGTH_LONG,
                ).show()
        }
    }.start()
}

/** A new name for an iPhone game; empty goes back to the game's own name. */
@Composable
internal fun MainActivity.RenameDialog(
    game: Game,
    onDismiss: () -> Unit,
    onConfirm: (String) -> Unit,
) {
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
                colors =
                    OutlinedTextFieldDefaults.colors(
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

/**
 * Asks before replacing a copy of the game that came from elsewhere.
 *
 * Android won't install a copy signed by Game Bridge over it, so it has to go, and its saved progress with it.
 */
@Composable
internal fun MainActivity.ReplaceDialog(
    game: Game,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = CardColor,
        title = { Text("Replace ${game.label}?", color = Color(0xFFE8E8EE)) },
        text = {
            Text(
                "Another copy of this game is installed. It is removed first, and its saved progress with it. " +
                    "The Play Store will no longer update this game.",
                color = PrimaryText,
                fontSize = 14.sp,
            )
        },
        confirmButton = { TextButton(onClick = onConfirm) { Text("Replace", color = ErrorText) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel", color = AccentText) } },
    )
}

/**
 * An iPhone game's "Reset progress" or "Undo reset", off the main thread: the game is closed
 * first, then GameResets moves its saves (not while a backup reads them).
 */
internal fun MainActivity.resetIphoneGame(
    game: Game,
    undo: Boolean,
) {
    if (Backups.status != null || Backups.restoring || Backups.resetting) {
        Toast
            .makeText(
                this,
                if (Backups.restoring) {
                    "Wait for the restore to finish, then reset."
                } else {
                    "Wait for the backup to finish, then reset."
                },
                Toast.LENGTH_LONG,
            ).show()
        return
    }
    val name = game.file!!.nameWithoutExtension
    Backups.resetting = true
    Thread {
        try {
            Backups.closeIphoneGame(applicationContext)
            val problem = if (undo) GameResets.undo(filesDir, name) else GameResets.reset(filesDir, name)
            val done =
                if (undo) {
                    "${game.label} has its saves from before the reset back."
                } else {
                    "${game.label} starts fresh. \"Undo reset\" in its menu brings the saves back."
                }
            runOnUiThread { Toast.makeText(this, problem ?: done, Toast.LENGTH_LONG).show() }
        } finally {
            Backups.resetting = false
        }
    }.start()
}

/** An Android game's saves are its own app's data: only its App info page can clear them. */
internal fun MainActivity.openAppInfo(game: Game) {
    startActivity(
        Intent(
            android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
            Uri.fromParts("package", game.packageName, null),
        ),
    )
}

/** Asks before resetting a game's progress (or undoing an iPhone game's reset). */
@Composable
internal fun MainActivity.ResetDialog(
    game: Game,
    undo: Boolean,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val (title, text, button) =
        when {
            undo -> {
                Triple(
                    "Undo the reset of ${game.label}?",
                    "Your old saves come back. Progress made since the reset is lost.",
                    "Undo reset",
                )
            }

            game.action == Action.PlayIphone -> {
                Triple(
                    "Reset ${game.label}?",
                    "The game starts from the beginning. Undo reset brings your saves back, until the next reset.",
                    "Reset",
                )
            }

            else -> {
                Triple(
                    "Reset ${game.label}?",
                    "On the page that opens, tap Storage & cache, then Clear storage. This can't be undone.",
                    "Open App info",
                )
            }
        }
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = CardColor,
        title = { Text(title, color = Color(0xFFE8E8EE)) },
        text = { Text(text, color = PrimaryText, fontSize = 14.sp) },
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
internal fun MainActivity.RemoveDialog(
    game: Game,
    installed: Boolean,
    onDismiss: () -> Unit,
    onConfirm: (uninstall: Boolean, deleteFile: Boolean) -> Unit,
) {
    var deleteFile by remember { mutableStateOf(false) }
    val fileName = game.file?.let { "${game.place}/${it.name}" }
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = CardColor,
        title = {
            Text(
                if (installed) "Remove ${game.label}?" else "Delete ${game.label}'s file?",
                color = Color(0xFFE8E8EE),
            )
        },
        text = {
            Column {
                Text(
                    if (installed) {
                        "This uninstalls the game and its saved progress."
                    } else {
                        "$fileName will be deleted from this phone."
                    },
                    color = PrimaryText,
                    fontSize = 14.sp,
                )
                if (installed && fileName != null) {
                    Row(
                        Modifier
                            .padding(
                                top = 14.dp,
                            ).bleed(start = CheckboxInset)
                            .clip(RoundedCornerShape(8.dp))
                            .clickable {
                                deleteFile =
                                    !deleteFile
                            }.padding(end = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Checkbox(
                            deleteFile,
                            onCheckedChange = { deleteFile = it },
                            colors = CheckboxDefaults.colors(checkedColor = Accent, uncheckedColor = AccentText),
                        )
                        Text("Also delete the original file", color = PrimaryText, fontSize = 14.sp)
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

/**
 * "Move all (N)" next to the backup button, while games are outside the Game Bridge folder.
 *
 * It reads "Moved 2/6" while they move.
 */
@Composable
internal fun MainActivity.MoveAllButton(
    text: String,
    counting: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White)
    Button(
        onClick = onClick,
        enabled = enabled,
        // Same look while it counts, so it doesn't turn gray.
        colors =
            if (counting) {
                ButtonDefaults.buttonColors(
                    containerColor = Accent,
                    contentColor = Color.White,
                    disabledContainerColor = Accent,
                    disabledContentColor = Color.White,
                )
            } else {
                colors
            },
        contentPadding = PaddingValues(horizontal = 14.dp),
        modifier = Modifier.height(40.dp),
    ) { Text(text, fontSize = 13.sp) }
}

/** Game Bridge's iPhone game screen runs in its own process (":ios"), alive while a game plays. */
internal fun MainActivity.iphoneGameRunning() = Backups.iphoneGameRunning(this)
