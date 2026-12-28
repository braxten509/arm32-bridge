// The backup panel of the Game Bridge app: the Backup button and the sheet that lists backup choices.
// Used by MainScreen.kt. Uses Backups.kt for the work and RestoreDialog.kt for the restore list.
// Main parts: BackupButton, BackupSheet (the panel), SheetRow, CheckMark.

package dev.braxten.gamebridge

import android.text.format.DateUtils
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.layout
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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
    val folderText = if (folder == null) "None" else folderName ?: ""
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
                        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                if (Backups.stopping) {
                                    "Stopping"
                                } else {
                                    progress?.let { "Backing up ${it.label}" }
                                        ?: status
                                },
                                color = PrimaryText,
                                fontSize = 15.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            InfoButton(InfoNote("Backing up", "Keep Game Bridge open until the backup is done."))
                        }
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
                    SheetRow("Backed up", "$saved ${if (saved == 1) "game" else "games"} · $size") {
                        CheckMark(AccentText, Modifier.padding(start = 10.dp).size(16.dp))
                    }
                    SheetRow("Folder", folderText, divider = false) {}
                    Button(
                        onClick = { close(onDismiss) },
                        colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White),
                        modifier = Modifier.fillMaxWidth().padding(top = 20.dp).height(44.dp),
                    ) { Text("Done", fontSize = 14.sp) }
                }

                else -> {
                    SheetRow("Folder", folderText, onClick = { pick.launch(PHONE_STORAGE) }) { PanelArrow() }
                    SheetRow(
                        "Automatic backup",
                        divider = !autoOn,
                        info = InfoNote("Automatic backup", "Backs up by itself, on Wi-Fi, once a folder is chosen."),
                    ) {
                        Switch(
                            checked = autoOn,
                            onCheckedChange = { on ->
                                autoOn = on
                                Backups.setAutoEnabled(context, on)
                            },
                            colors = SwitchDefaults.colors(checkedTrackColor = Accent, checkedThumbColor = Color.White),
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
                                ""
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
                    SheetRow("Last backup", lastText, divider = false) {}
                    Backups.problem?.let {
                        Text(
                            it,
                            color = ErrorText,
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

/** One row of the backup panel: a name, its info button, its value, and its control on the right. */
@Composable
internal fun MainActivity.SheetRow(
    title: String,
    value: String? = null,
    divider: Boolean = true,
    info: InfoNote? = null,
    onClick: (() -> Unit)? = null,
    end: @Composable () -> Unit,
) {
    PanelRow(title, value = value, info = info, onClick = onClick, end = end)
    if (divider) HorizontalDivider(color = Track)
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
