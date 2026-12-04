// The restore pop-up of the Game Bridge app: lists saved backups and restores the ones the user picks.
// Used by BackupSheet.kt. Uses Backups.kt for reading and restoring backups, and the colors in MainActivity.kt.
// Main part: RestoreDialog.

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

/**
 * The games in the backup folder with checkboxes so the user can restore all missing games in
 * one tap or uncheck any to skip. iPhone games that already have files and saves on this phone
 * start unchecked so newer progress isn't overwritten unless checked manually.
 */
@Composable
internal fun MainActivity.RestoreDialog(onDismiss: () -> Unit) {
    val context = this@RestoreDialog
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

    val busyReason =
        when {
            Backups.status != null -> "Wait for the backup to finish, then restore."
            Conversions.busy -> "Wait for the current task to finish, then restore."
            else -> null
        }

    fun snapshotRows(games: List<SavedGame>): List<RestoreRow> =
        games.map { game ->
            RestoreRow(game, installed = game.inPlace(context), onPhone = game.iphoneOnPhone(context))
        }

    LaunchedEffect(Unit) {
        val existing = Backups.restoreState?.allGames
        val loaded =
            withContext(Dispatchers.IO) {
                if (existing != null) Result.success(existing) else runCatching { Backups.list(context) }
            }
        val list =
            loaded.getOrElse { failure ->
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
        selected =
            refreshed
                .filter { row ->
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
                            modifier =
                                Modifier
                                    .fillMaxWidth()
                                    .padding(
                                        top = 8.dp,
                                    ).height(5.dp)
                                    .clip(RoundedCornerShape(3.dp)),
                        )
                    } else {
                        val done = state.items.values.count { it is RestoreItemState.Done }
                        val failed = state.items.values.count { it is RestoreItemState.Failed }
                        val total = state.games.size
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            val summary =
                                when {
                                    failed == 0 && !state.stopped -> {
                                        "Restored $done ${if (done == 1) "game" else "games"}"
                                    }

                                    state.stopped -> {
                                        "Stopped · restored $done of $total" +
                                            if (failed > 0) " · $failed didn't finish" else ""
                                    }

                                    else -> {
                                        "Restored $done of $total · $failed didn't finish"
                                    }
                                }
                            Text(
                                summary,
                                color =
                                    if (failed >
                                        0
                                    ) {
                                        ErrorText
                                    } else if (state.stopped) {
                                        Muted
                                    } else {
                                        Color(0xFFE8E8EE)
                                    },
                                fontSize = 13.sp,
                                modifier = Modifier.weight(1f),
                            )
                            if (failed == 0 &&
                                !state.stopped
                            ) {
                                CheckMark(AccentText, Modifier.padding(start = 8.dp).size(16.dp))
                            }
                        }
                    }
                    HorizontalDivider(color = Track, modifier = Modifier.padding(top = 10.dp, bottom = 6.dp))
                }
                if (busyReason != null && !running) {
                    Text(
                        busyReason,
                        color = NoticeText,
                        fontSize = 12.sp,
                        modifier = Modifier.padding(bottom = 8.dp),
                    )
                }
                Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
                    when {
                        loadError != null -> {
                            Text(loadError!!, color = ErrorText, fontSize = 13.sp)
                        }

                        rows == null -> {
                            Text("Reading the backup…", color = Muted, fontSize = 14.sp)
                        }

                        list.isEmpty() -> {
                            Text(
                                "No finished backups in this folder.",
                                color = Muted,
                                fontSize = 14.sp,
                            )
                        }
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
                                    if (checkable) {
                                        Modifier.clickable {
                                            selected = if (checked) selected - game.key else selected + game.key
                                        }
                                    } else {
                                        Modifier
                                    },
                                ).padding(horizontal = 6.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (!running) {
                                Box(Modifier.width(30.dp), contentAlignment = Alignment.CenterStart) {
                                    when {
                                        row.installed -> {
                                            Box(
                                                Modifier.size(20.dp),
                                                contentAlignment = Alignment.Center,
                                            ) { CheckMark(Muted) }
                                        }

                                        checked -> {
                                            Box(
                                                Modifier
                                                    .size(
                                                        20.dp,
                                                    ).clip(RoundedCornerShape(4.dp))
                                                    .background(Accent),
                                                contentAlignment = Alignment.Center,
                                            ) { CheckMark(Color.White) }
                                        }

                                        else -> {
                                            Box(
                                                Modifier
                                                    .size(
                                                        20.dp,
                                                    ).clip(
                                                        RoundedCornerShape(4.dp),
                                                    ).border(1.8.dp, AccentText, RoundedCornerShape(4.dp)),
                                            )
                                        }
                                    }
                                }
                            }
                            Box(
                                Modifier
                                    .size(
                                        36.dp,
                                    ).alpha(if (dim) 0.5f else 1f)
                                    .clip(RoundedCornerShape(8.dp))
                                    .background(Track),
                            ) {
                                game.icon?.let {
                                    Image(
                                        it.asImageBitmap(),
                                        contentDescription = null,
                                        modifier = Modifier.fillMaxSize(),
                                    )
                                }
                            }
                            Column(Modifier.weight(1f).padding(start = 10.dp)) {
                                Text(
                                    game.label,
                                    color = if (dim) Muted else Color(0xFFE8E8EE),
                                    fontSize = 14.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                val baseDetail =
                                    listOf(
                                        game.versionName.takeIf { it.isNotEmpty() }?.let { "v$it" },
                                        android.text.format.Formatter
                                            .formatShortFileSize(context, game.size),
                                        game.savesFrom?.let {
                                            "saved " +
                                                DateUtils.getRelativeTimeSpanString(
                                                    it,
                                                    System.currentTimeMillis(),
                                                    DateUtils.MINUTE_IN_MILLIS,
                                                    DateUtils.FORMAT_ABBREV_RELATIVE,
                                                )
                                        },
                                    ).filterNotNull().joinToString(" · ")
                                val (detail, detailColor, detailLines) =
                                    when (itemState) {
                                        is RestoreItemState.Working -> Triple(itemState.detail, AccentText, 1)
                                        is RestoreItemState.Failed -> Triple(itemState.reason, ErrorText, 2)
                                        else -> Triple(baseDetail, Muted, 1)
                                    }
                                Text(
                                    detail,
                                    color = detailColor,
                                    fontSize = 11.sp,
                                    maxLines = detailLines,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            val statusTag: Pair<String, Color>? =
                                if (running) {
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
                                Text(
                                    text,
                                    color = color,
                                    fontSize = 12.sp,
                                    maxLines = 1,
                                    modifier = Modifier.padding(start = 8.dp),
                                )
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
                    Text(
                        if (canStop) "Stop" else "Stopping…",
                        color = if (canStop) ErrorText else Muted,
                        fontSize = 14.sp,
                    )
                }
            } else {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TextButton(onClick = onDismiss) { Text("Close", color = AccentText) }
                    if (checkableKeys.isNotEmpty()) {
                        Button(
                            enabled = chosen.isNotEmpty() && busyReason == null,
                            onClick = { Backups.restoreAll(context, list.map { it.game }, chosen) },
                            colors =
                                ButtonDefaults.buttonColors(
                                    containerColor = Accent,
                                    contentColor = Color.White,
                                    disabledContainerColor = Track,
                                    disabledContentColor = Muted,
                                ),
                        ) {
                            Text(
                                if (chosen.isNotEmpty()) "Restore (${chosen.size})" else "Restore",
                                fontSize = 14.sp,
                            )
                        }
                    }
                }
            }
        },
    )
}
