// The game cards of the Game Bridge app: one card per game with its picture, state and buttons.
// Used by MainScreen.kt. Uses the colors in MainActivity.kt, the dialogs in GameDialogs.kt, and Games.kt.
// Main parts: GameCard (the card), CardTop, SpareCard, CardContent (the state text) and CardButton.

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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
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
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.floor

@Composable
internal fun MainActivity.GameCard(
    game: Game,
    state: CardState,
    busy: Boolean,
    onConvert: () -> Unit,
    onReplace: () -> Unit,
    onRemove: () -> Unit,
    onRename: () -> Unit,
    onSettings: () -> Unit,
    onOffline: () -> Unit,
    onReset: (undo: Boolean) -> Unit,
    onMove: () -> Unit,
    onToOriginals: () -> Unit,
    onHide: () -> Unit,
    onOpen: () -> Unit,
    onProblem: (AppProblem) -> Unit,
) {
    // Outside the Game Bridge folder: Move comes before anything else (an installed game keeps Open).
    val outside = remember(game, Conversions.moved) { Games.needsMove(game) }
    val issue = remember(game) { AppCompatibility.issueForGame(this@GameCard, game) }
    // Press and hold a card for its menu; a running conversion can't be removed under itself.
    var menu by remember { mutableStateOf(false) }
    // For a game whose data file isn't in place.
    var dataWhy by remember { mutableStateOf(false) }
    if (dataWhy) DataDialog(game, onDismiss = { dataWhy = false })
    val guardedOpen: () -> Unit = {
        if (issue != null) {
            onProblem(AppCompatibility.problemForKnownIssue(game, issue, "Open anyway", onOpen))
        } else {
            onOpen()
        }
    }
    val guardedConvert: () -> Unit = {
        if (issue != null && game.action != Action.PlayIphone) {
            val label = if (game.action == Action.Install) "Install anyway" else "Convert anyway"
            onProblem(AppCompatibility.problemForKnownIssue(game, issue, label, onConvert))
        } else {
            onConvert()
        }
    }
    Box {
        Column(
            Modifier
                .clip(RoundedCornerShape(16.dp))
                .background(CardColor)
                .combinedClickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = {
                        when {
                            outside && state != CardState.Done -> {}

                            state is CardState.Failed -> {
                                onProblem(
                                    AppCompatibility.problemForFailure(game, state.reason)
                                        ?: AppProblem("${game.label} didn't install", null, state.reason),
                                )
                            }

                            issue != null -> {
                                val (continueLabel, continueAction) =
                                    when {
                                        state == CardState.Done -> "Open anyway" to onOpen
                                        state == CardState.Ready && !outside -> "Convert anyway" to onConvert
                                        else -> null to null
                                    }
                                onProblem(
                                    AppCompatibility.problemForKnownIssue(
                                        game,
                                        issue,
                                        continueLabel,
                                        continueAction,
                                    ),
                                )
                            }

                            state == CardState.OtherCopy && !busy -> {
                                onReplace()
                            }

                            needsDataNotice(game, state) -> {
                                dataWhy = true
                            }
                        }
                    },
                    onLongClick = { if (state !is CardState.Working) menu = true },
                ).padding(14.dp)
                .fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) { CardContent(game, state, busy, outside, issue, guardedConvert, onReplace, onMove, guardedOpen) }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Track) {
            val close = { menu = false }
            if (state == CardState.Done) {
                MenuItem("Open") {
                    close()
                    guardedOpen()
                }
            }
            if (outside) {
                if (!busy) {
                    MenuItem("Move to ${Games.FOLDER}") {
                        close()
                        onMove()
                    }
                }
            } else if (game.action == Action.PlayIphone) {
                MenuItem("Play") {
                    close()
                    onConvert()
                }
                MenuItem("Rename") {
                    close()
                    onRename()
                }
                MenuItem("Settings…") {
                    close()
                    onSettings()
                }
                MenuItem("Offline Play…") {
                    close()
                    onOffline()
                }
                MenuItem("Reset progress…") {
                    close()
                    onReset(false)
                }
                if (GameResets.canUndo(filesDir, game.file!!.nameWithoutExtension)) {
                    MenuItem("Undo reset") {
                        close()
                        onReset(true)
                    }
                }
                if (!IphoneApps.isInstalled(this@GameCard, game)) {
                    MenuItem("Install app") {
                        close()
                        installIphoneApp(game)
                    }
                }
            } else if (!busy && (game.file != null || (state == CardState.Done && game.action == Action.Convert))) {
                when (state) {
                    CardState.Ready -> {
                        if (game.file != null) {
                            MenuItem(
                                when (game.action) {
                                    Action.UnpackIphone -> "Unpack"
                                    Action.Install -> "Install"
                                    else -> "Convert"
                                },
                            ) {
                                close()
                                guardedConvert()
                            }
                        }
                    }

                    CardState.Done -> {
                        if (game.action == Action.Convert &&
                            (game.file != null || Games.isConverted(this@GameCard, game.packageName))
                        ) {
                            MenuItem("Convert again") {
                                close()
                                guardedConvert()
                            }
                        }
                    }

                    is CardState.Failed -> {
                        if (game.file != null || Games.isConverted(this@GameCard, game.packageName)) {
                            MenuItem("Try again") {
                                close()
                                onConvert()
                            }
                        }
                    }

                    CardState.OtherCopy -> {
                        if (game.file != null) {
                            MenuItem("Replace") {
                                close()
                                onReplace()
                            }
                        }
                    }

                    is CardState.Working -> {}
                }
            }
            // Only the card's file goes; it then shows under Originals.
            if (game.file != null && !busy) {
                MenuItem("Move to Originals") {
                    close()
                    onToOriginals()
                }
            }
            val installed =
                game.action != Action.PlayIphone && game.action != Action.UnpackIphone &&
                    Games.isInstalled(this@GameCard, game.packageName)
            if (game.action != Action.PlayIphone &&
                installed
            ) {
                MenuItem("Offline Play…") {
                    close()
                    onOffline()
                }
                MenuItem("Reset progress…") {
                    close()
                    onReset(false)
                }
            }
            MenuItem("Hide from Game Bridge") {
                close()
                onHide()
            }
            if (game.action != Action.PlayIphone &&
                (installed || game.file != null)
            ) {
                MenuItem(if (installed) "Remove" else "Delete file", ErrorText) {
                    close()
                    onRemove()
                }
            }
        }
    }
}

@Composable
internal fun MainActivity.MenuItem(
    text: String,
    color: Color = Color(0xFFE8E8EE),
    onClick: () -> Unit,
) {
    DropdownMenuItem(text = { Text(text, color = color, fontSize = 14.sp) }, onClick = onClick)
}

/** A card's icon and name. */
@Composable
internal fun MainActivity.CardTop(game: Game) {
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
 * A spare copy in Game Bridge/Originals: its icon and name, nothing to press. Press and hold
 * it to move it back among the games, or to delete it.
 */
@Composable
internal fun MainActivity.SpareCard(
    game: Game,
    busy: Boolean,
    onMoveBack: () -> Unit,
    onDelete: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    // Like a game's card: an iPhone game's file isn't deleted from here.
    val canDelete = game.action != Action.PlayIphone
    Box {
        Column(
            Modifier
                .clip(RoundedCornerShape(16.dp))
                .background(CardColor)
                .combinedClickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = {},
                    onLongClick = { if (!busy || canDelete) menu = true },
                ).padding(14.dp)
                .fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            CardTop(game)
            Text(
                "Spare copy",
                color = Muted,
                fontSize = 11.sp,
                maxLines = 1,
                modifier = Modifier.padding(top = 3.dp),
            )
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Track) {
            val close = { menu = false }
            if (!busy) {
                MenuItem("Move back") {
                    close()
                    onMoveBack()
                }
            }
            if (canDelete) {
                MenuItem("Delete file", ErrorText) {
                    close()
                    onDelete()
                }
            }
        }
    }
}

@Composable
internal fun MainActivity.CardContent(
    game: Game,
    state: CardState,
    busy: Boolean,
    outside: Boolean,
    issue: AppIssue?,
    onConvert: () -> Unit,
    onReplace: () -> Unit,
    onMove: () -> Unit,
    onOpen: () -> Unit,
) {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        CardTop(game)
        // Same line in every state, so a failure doesn't make the card taller than its neighbour.
        if (outside && state != CardState.Done && state !is CardState.Working) {
            Text(
                "${game.place} · move first",
                color = NoticeText,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
        } else if (state is CardState.Failed) {
            Text(
                if (game.action ==
                    Action.UnpackIphone
                ) {
                    "Didn't unpack · tap for why"
                } else {
                    "Didn't install · tap for why"
                },
                color = ErrorText,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
        } else if (issue != null && state !is CardState.Working) {
            Text(
                "Won't work · tap for why",
                color = ErrorText,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
        } else if (state == CardState.OtherCopy) {
            Text(
                "Already installed · tap to replace",
                color = NoticeText,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
        } else if (needsDataNotice(game, state)) {
            Text(
                "Needs game data · tap",
                color = NoticeText,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
        } else {
            // Where the game file is until it is installed.
            val offlineHint = OfflineBadges.cardHint(game)
            val subtext =
                offlineHint?.first ?: when {
                    game.action == Action.PlayIphone -> {
                        "iPhone game"
                    }

                    game.action == Action.UnpackIphone -> {
                        if (game.place == "${Games.FOLDER}/iPhone" ||
                            game.place.endsWith("/${Games.FOLDER}/iPhone")
                        ) {
                            "iPhone game"
                        } else {
                            "${game.place} · iPhone game"
                        }
                    }

                    state == CardState.Done -> {
                        "Installed"
                    }

                    else -> {
                        game.place
                    }
                }
            Text(
                subtext,
                color = offlineHint?.second ?: Muted,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
        }
        Spacer(Modifier.height(10.dp))
        // Every state uses the same 36dp slot, so cards keep their height while converting.
        Box(Modifier.fillMaxWidth().height(36.dp), contentAlignment = Alignment.Center) {
            when {
                outside && state != CardState.Done && state !is CardState.Working -> {
                    CardButton("Move", play = false, enabled = !busy, onClick = onMove)
                }

                else -> {
                    when (state) {
                        CardState.Ready -> {
                            when (game.action) {
                                // Playing an iPhone game doesn't wait for a conversion.
                                Action.PlayIphone -> {
                                    CardButton(
                                        "Play",
                                        play = true,
                                        enabled = true,
                                        onClick = onConvert,
                                    )
                                }

                                Action.UnpackIphone -> {
                                    CardButton(
                                        "Unpack",
                                        play = false,
                                        enabled = !busy,
                                        onClick = onConvert,
                                    )
                                }

                                Action.Install -> {
                                    CardButton(
                                        "Install",
                                        play = false,
                                        enabled = !busy,
                                        onClick = onConvert,
                                    )
                                }

                                Action.Convert -> {
                                    CardButton(
                                        "Convert",
                                        play = false,
                                        enabled = !busy,
                                        onClick = onConvert,
                                    )
                                }
                            }
                        }

                        is CardState.Working -> {
                            Column(Modifier.fillMaxWidth()) {
                                Text(
                                    "${state.progress.percent}% · ${state.progress.text}",
                                    color = Muted,
                                    fontSize = 12.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    textAlign = TextAlign.Center,
                                    modifier = Modifier.fillMaxWidth(),
                                )
                                Spacer(Modifier.height(8.dp))
                                LinearProgressIndicator(
                                    progress = { state.progress.percent / 100f },
                                    color = Accent,
                                    trackColor = Track,
                                    modifier = Modifier.fillMaxWidth().height(4.dp),
                                )
                            }
                        }

                        CardState.Done -> {
                            CardButton("Play", play = true, enabled = true, onClick = onOpen)
                        }

                        CardState.OtherCopy -> {
                            CardButton("Replace", play = false, enabled = !busy, onClick = onReplace)
                        }

                        is CardState.Failed -> {
                            CardButton("Try again", play = false, enabled = !busy, onClick = onConvert)
                        }
                    }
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
internal fun MainActivity.CardButton(
    text: String,
    play: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    Button(
        onClick = onClick,
        enabled = enabled,
        colors =
            if (play) {
                ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White)
            } else {
                ButtonDefaults.buttonColors(containerColor = StepColor, contentColor = StepText)
            },
        contentPadding = PaddingValues(0.dp),
        modifier = Modifier.fillMaxSize(),
    ) { Text(text, fontSize = 13.sp) }
}
