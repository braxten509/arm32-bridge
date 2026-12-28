// The game cards of the Game Bridge app: one card per game with its picture, state and buttons.
// Used by MainScreen.kt. Uses the colors in MainActivity.kt, the dialogs in GameDialogs.kt, and Games.kt.
// Main parts: GameCard (the card), CardNote (its info button), CardTop, SpareCard, CardContent and CardButton.

package dev.braxten.gamebridge

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
internal fun MainActivity.GameCard(
    game: Game,
    state: CardState,
    busy: Boolean,
    onConvert: () -> Unit,
    onReplace: () -> Unit,
    onMove: () -> Unit,
    onMenu: () -> Unit,
    onOpen: () -> Unit,
    onProblem: (AppProblem) -> Unit,
) {
    // Outside the Game Bridge folder: Move comes before anything else (an installed game keeps Open).
    val outside = game.needsMove
    val issue = remember(game) { AppCompatibility.issueForGame(this@GameCard, game) }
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
    // A tap on the card tells what is wrong with the game, if anything is.
    val onTap: () -> Unit = {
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
                onProblem(AppCompatibility.problemForKnownIssue(game, issue, continueLabel, continueAction))
            }

            state == CardState.OtherCopy && !busy -> {
                onReplace()
            }

            needsDataNotice(game, state) -> {
                dataWhy = true
            }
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
                    onClick = onTap,
                    onLongClick = { if (state !is CardState.Working) onMenu() },
                ).padding(14.dp)
                .fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) { CardContent(game, state, busy, outside, guardedConvert, onReplace, onMove, guardedOpen) }
        CardNote(game, state, outside, issue, Modifier.align(Alignment.TopEnd), onTap) { dataWhy = true }
    }
}

/** Why Move comes first: the game itself lies elsewhere, or only a spare copy or its data does. */
private fun moveReason(game: Game): String =
    if (game.file?.let(Games::inPlace) == false) {
        "This game is in ${game.place}. Move puts it in the Game Bridge folder, so it can be played."
    } else {
        "A spare copy or data file of this game is in the wrong folder. Move puts it in the right one."
    }

/** The info button in a card's corner: only when something keeps the game from being played as it is. */
@Composable
private fun MainActivity.CardNote(
    game: Game,
    state: CardState,
    outside: Boolean,
    issue: AppIssue?,
    modifier: Modifier,
    onProblem: () -> Unit,
    onData: () -> Unit,
) {
    val offline = OfflineAccess.status(game)
    when {
        state is CardState.Working -> {}

        outside && state != CardState.Done -> {
            InfoButton(
                InfoNote("Move first", moveReason(game), NoticeText),
                modifier,
            )
        }

        state is CardState.Failed || issue != null -> {
            InfoCircle(game.label, ErrorText, modifier, onProblem)
        }

        needsDataNotice(game, state) -> {
            InfoCircle(game.label, NoticeText, modifier, onData)
        }

        offline?.mode == OfflineMode.Offline && offline.readiness == OfflineReadiness.Blocked -> {
            InfoButton(
                InfoNote(
                    "Saved data is missing",
                    "The game asked for something that was never saved. Turn on Internet access and Record " +
                        "in its settings, then open that part of the game again.",
                    NoticeText,
                ),
                modifier,
            )
        }
    }
}

/** A card's icon and name. Every name gets the room of two lines, so the cards of a row are equally tall. */
@Composable
internal fun MainActivity.CardTop(game: Game) {
    Box(Modifier.size(72.dp).clip(RoundedCornerShape(18.dp)).background(Track)) {
        game.icon?.let { Image(it.asImageBitmap(), contentDescription = null, modifier = Modifier.fillMaxSize()) }
    }
    Box(Modifier.padding(top = 8.dp).fillMaxWidth().height(40.dp), contentAlignment = Alignment.Center) {
        Text(
            game.label,
            color = PrimaryText,
            fontSize = 14.sp,
            lineHeight = 18.sp,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
    }
}

/**
 * A spare copy in Game Bridge/Originals: its icon and name, nothing to press. Press and hold
 * it for its panel.
 */
@Composable
internal fun MainActivity.SpareCard(
    game: Game,
    onMenu: () -> Unit,
) {
    Column(
        Modifier
            .clip(RoundedCornerShape(16.dp))
            .background(CardColor)
            .combinedClickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = {},
                onLongClick = onMenu,
            ).padding(14.dp)
            .fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) { CardTop(game) }
}

@Composable
internal fun MainActivity.CardContent(
    game: Game,
    state: CardState,
    busy: Boolean,
    outside: Boolean,
    onConvert: () -> Unit,
    onReplace: () -> Unit,
    onMove: () -> Unit,
    onOpen: () -> Unit,
) {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        CardTop(game)
        Spacer(Modifier.height(8.dp))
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
