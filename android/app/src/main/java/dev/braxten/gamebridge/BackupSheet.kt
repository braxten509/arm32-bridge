// The backup panel of the Game Bridge app: the Backup button and the sheet that lists backup choices.
// Used by MainScreen.kt. Uses Backups.kt for the work and RestoreDialog.kt for the restore list.
// Main parts: BackupButton, BackupSheet (the panel), SheetRow, CheckMark.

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

/** The round backup button next to refresh: an arrow going up out of a tray. */
@Composable
internal fun MainActivity.BackupButton(
    enabled: Boolean,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .size(
                40.dp,
            ).clip(CircleShape)
            .background(CardColor)
            .clickable(enabled = enabled, onClick = onClick),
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
            drawPath(
                Path().apply {
                    moveTo(left, size.height * 0.6f)
                    lineTo(left, bottom)
                    lineTo(right, bottom)
                    lineTo(right, size.height * 0.6f)
                },
                color,
                style = style,
            )
            // The arrow.
            val top = size.height * 0.16f
            drawLine(color, Offset(center.x, size.height * 0.64f), Offset(center.x, top), stroke, StrokeCap.Round)
            drawPath(
                Path().apply {
                    moveTo(center.x - size.width * 0.2f, top + size.height * 0.2f)
                    lineTo(center.x, top)
                    lineTo(center.x + size.width * 0.2f, top + size.height * 0.2f)
                },
                color,
                style = style,
            )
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
internal fun MainActivity.BackupSheet(
    games: List<Game>,
    onDismiss: () -> Unit,
    onRestore: () -> Unit,
) {
    val context = this@BackupSheet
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
    LaunchedEffect(folder) {
        folder?.let {
            folderName =
                withContext(Dispatchers.IO) { Backups.folderName(context, it) }
        }
    }
    val pick =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { tree ->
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
                    Row(
                        Modifier.fillMaxWidth().padding(top = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            if (Backups.stopping) {
                                "Stopping…"
                            } else {
                                progress?.let { "Backing up ${it.label}" }
                                    ?: status
                            },
                            color = Color(0xFFE8E8EE),
                            fontSize = 15.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        progress?.let {
                            Text(
                                "${it.percent}%",
                                color = AccentText,
                                fontSize = 15.sp,
                                modifier = Modifier.padding(start = 12.dp),
                            )
                        }
                    }
                    LinearProgressIndicator(
                        progress = { (progress?.percent ?: 0) / 100f },
                        color = Accent,
                        trackColor = Track,
                        drawStopIndicator = {},
                        gapSize = 0.dp,
                        modifier =
                            Modifier
                                .fillMaxWidth()
                                .padding(
                                    top = 12.dp,
                                ).height(6.dp)
                                .clip(RoundedCornerShape(3.dp)),
                    )
                    Text(
                        if (Backups.stopping) {
                            "Finishing the file it is copying"
                        } else {
                            (
                                progress?.let { "${it.detail} · " }
                                    ?: ""
                            ) +
                                "keep Game Bridge open"
                        },
                        color = Muted,
                        fontSize = 12.sp,
                        modifier = Modifier.padding(top = 8.dp),
                    )
                    Row(
                        Modifier.fillMaxWidth().padding(top = 22.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        val canCancel = !Backups.stopping
                        OutlinedButton(
                            enabled = canCancel,
                            onClick = { Backups.cancel() },
                            border = BorderStroke(1.dp, if (canCancel) ErrorText.copy(alpha = 0.5f) else Track),
                            modifier = Modifier.weight(1f).height(44.dp),
                        ) {
                            Text("Cancel", color = if (canCancel) ErrorText else Muted, fontSize = 14.sp)
                        }
                        OutlinedButton(
                            onClick = { close(onDismiss) },
                            border = SheetOutline,
                            modifier = Modifier.weight(1f).height(44.dp),
                        ) {
                            Text("Hide", color = AccentText, fontSize = 14.sp)
                        }
                    }
                }

                ran && Backups.problem == null && !Backups.stopped -> {
                    val size =
                        android.text.format.Formatter
                            .formatShortFileSize(context, Backups.lastSize(context))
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
                        TextButton(
                            onClick = { pick.launch(PHONE_STORAGE) },
                            modifier = Modifier.bleed(end = TextButtonInset),
                        ) {
                            Text(if (folder == null) "Choose" else "Change", color = AccentText, fontSize = 14.sp)
                        }
                    }
                    val autoDetail =
                        when {
                            folder == null -> "Pick a folder first"
                            !autoOn -> "Off"
                            else -> "Runs in the background on Wi-Fi"
                        }
                    SheetRow(
                        "Automatic backup",
                        autoDetail,
                        divider = !autoOn,
                        bottomPadding = if (autoOn) 8.dp else 13.dp,
                    ) {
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
                    val lastText =
                        when {
                            count == null -> {
                                "Looking for games…"
                            }

                            Backups.problem != null -> {
                                "Didn't finish"
                            }

                            Backups.stopped -> {
                                "Stopped partway"
                            }

                            last == 0L -> {
                                "Never"
                            }

                            // Backups from before Game Bridge counted their games say only when.
                            else -> {
                                (
                                    if (System.currentTimeMillis() - last <
                                        DateUtils.MINUTE_IN_MILLIS
                                    ) {
                                        "Just now"
                                    } else {
                                        DateUtils.getRelativeTimeSpanString(last).toString()
                                    }
                                ) +
                                    Backups.lastGames(context).let {
                                        if (it >
                                            0
                                        ) {
                                            " · $it ${if (it == 1) "game" else "games"}"
                                        } else {
                                            ""
                                        }
                                    }
                            }
                        }
                    SheetRow("Last backup", lastText, divider = Backups.problem == null && !Backups.stopped) {}
                    Backups.problem?.let {
                        Text(
                            it,
                            color = ErrorText,
                            fontSize = 12.sp,
                            modifier = Modifier.padding(top = 10.dp),
                        )
                    }
                    if (Backups.stopped) {
                        Text(
                            "Back up again to finish. Files already copied aren't copied again.",
                            color = Muted,
                            fontSize = 12.sp,
                            modifier = Modifier.padding(top = 10.dp),
                        )
                    }
                    // The Game Bridge folder is backed up even with no game installed.
                    val canBackUp = folder != null && count != null
                    val canRestore = folder != null
                    Row(
                        Modifier.fillMaxWidth().padding(top = 20.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        OutlinedButton(
                            enabled = canRestore,
                            onClick = {
                                close(onRestore)
                            },
                            border = if (canRestore) SheetOutline else BorderStroke(1.dp, Track),
                            modifier = Modifier.weight(1f).height(44.dp),
                        ) {
                            Text("Restore", color = if (canRestore) AccentText else Muted, fontSize = 14.sp)
                        }
                        Button(
                            enabled = canBackUp,
                            onClick = { Backups.backUp(context, converted.orEmpty(), iphone) },
                            colors =
                                ButtonDefaults.buttonColors(
                                    containerColor = Accent,
                                    contentColor = Color.White,
                                    disabledContainerColor = Track,
                                    disabledContentColor = Muted,
                                ),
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
internal fun MainActivity.SheetRow(
    title: String,
    detail: String,
    divider: Boolean = true,
    bottomPadding: Dp = 13.dp,
    onClick: (() -> Unit)? = null,
    end: @Composable () -> Unit,
) {
    Column {
        Row(
            Modifier
                .fillMaxWidth()
                .then(
                    if (onClick !=
                        null
                    ) {
                        Modifier.clickable(onClick = onClick)
                    } else {
                        Modifier
                    },
                ).padding(top = 13.dp, bottom = bottomPadding),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).padding(end = 12.dp)) {
                Text(title, color = Color(0xFFE8E8EE), fontSize = 15.sp)
                Text(
                    detail,
                    color = Muted,
                    fontSize = 12.sp,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 2.dp),
                )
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
internal fun Modifier.bleed(
    start: Dp = 0.dp,
    end: Dp = 0.dp,
) = layout { measurable, constraints ->
    val (left, extra) = start.roundToPx() to (start + end).roundToPx()
    val placeable = measurable.measure(constraints.offset(horizontal = extra))
    layout(placeable.width - extra, placeable.height) { placeable.place(-left, 0) }
}

/** One row in the Restore games dialog: the backup and whether it is already on this phone. */
internal class RestoreRow(
    val game: SavedGame,
    val installed: Boolean,
    val onPhone: Boolean,
)

/** A crisp drawn check mark (consistent stroke across devices, optically centered in its box). */
@Composable
internal fun MainActivity.CheckMark(
    color: Color,
    modifier: Modifier = Modifier.size(14.dp),
) {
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
