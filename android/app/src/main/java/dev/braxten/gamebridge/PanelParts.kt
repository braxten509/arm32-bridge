// The shared pieces of the panels that slide up from the bottom: the panel, its rows and boxes, and the info button.
// Used by GamePanel.kt, GameSettingsPanel.kt, GameCards.kt, MainScreen.kt, GameDialogs.kt and BackupSheet.kt.
// Uses the colors in MainActivity.kt and the icons in res/drawable (Google's Material Symbols, Apache 2.0).
// Main parts: InfoNote and InfoButton, BottomPanel, PanelRow, PanelSwitch, PanelBox and PanelLine.

package dev.braxten.gamebridge

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

internal val PrimaryText = Color(0xFFE8E8EE)

/** A box inside a panel: a step lighter than the panel itself. */
private val BoxColor = Color(0xFF262A3A)

/** What an info button tells, with the button that helps when there is one. */
internal class InfoNote(
    val title: String,
    val text: String,
    val color: Color = AccentText,
    val actionLabel: String? = null,
    val onAction: () -> Unit = {},
)

/** An "i" in a circle that opens a short explanation. */
@Composable
internal fun InfoButton(
    info: InfoNote,
    modifier: Modifier = Modifier,
) {
    var open by remember { mutableStateOf(false) }
    InfoCircle(info.title, info.color, modifier) { open = true }
    if (!open) return
    AlertDialog(
        onDismissRequest = { open = false },
        containerColor = CardColor,
        title = { Text(info.title, color = PrimaryText) },
        text = { Text(info.text, color = PrimaryText, fontSize = 14.sp) },
        confirmButton = {
            Row(Modifier.bleed(end = TextButtonInset)) {
                if (info.actionLabel != null) {
                    TextButton(onClick = {
                        open = false
                        info.onAction()
                    }) { Text(info.actionLabel, color = AccentText) }
                }
                TextButton(onClick = { open = false }) { Text("OK", color = AccentText) }
            }
        },
    )
}

/** The circled "i" alone, for a place that opens its own box. */
@Composable
internal fun InfoCircle(
    about: String,
    color: Color,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Box(
        modifier.size(40.dp).clip(CircleShape).clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            painterResource(R.drawable.icon_info),
            contentDescription = "About $about",
            tint = color,
            modifier = Modifier.size(20.dp),
        )
    }
}

/**
 * A panel that slides up from the bottom, headed by a game's icon and name.
 *
 * `content` gets a function that slides the panel down first and then does what it is given.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun BottomPanel(
    title: String,
    icon: Bitmap?,
    onDismiss: () -> Unit,
    content: @Composable ColumnScope.(closeThen: (() -> Unit) -> Unit) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    fun closeThen(action: () -> Unit) {
        scope.launch {
            sheet.hide()
            // Stopped by a drag, the panel stays open and nothing happens.
            if (!sheet.isVisible) {
                onDismiss()
                action()
            }
        }
    }
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheet,
        containerColor = CardColor,
        scrimColor = Color.Black.copy(alpha = 0.55f),
        dragHandle = { BottomSheetDefaults.DragHandle(color = Color(0xFF3B4054)) },
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(start = 20.dp, end = 20.dp, bottom = 20.dp),
        ) {
            Row(Modifier.padding(bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(44.dp).clip(RoundedCornerShape(11.dp)).background(Track)) {
                    icon?.let { Image(it.asImageBitmap(), contentDescription = null, Modifier.fillMaxSize()) }
                }
                Text(
                    title,
                    color = PrimaryText,
                    fontSize = 17.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(start = 12.dp),
                )
            }
            content(::closeThen)
        }
    }
}

/** One line of a panel: an icon, a name, an info button, a value and a control, each only when given. */
@Composable
internal fun PanelRow(
    text: String,
    icon: Int? = null,
    color: Color = PrimaryText,
    info: InfoNote? = null,
    value: String? = null,
    enabled: Boolean = true,
    end: (@Composable () -> Unit)? = null,
    onClick: (() -> Unit)? = null,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .height(50.dp)
            .then(if (onClick != null) Modifier.clickable(enabled = enabled, onClick = onClick) else Modifier),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            val tint = if (color == PrimaryText) AccentText else color
            Icon(
                painterResource(icon),
                contentDescription = null,
                tint = if (enabled) tint else Muted,
                modifier = Modifier.padding(end = 16.dp).size(24.dp),
            )
        }
        // With a value, the label takes only its own width and the value gets the rest.
        Row(if (value == null) Modifier.weight(1f) else Modifier, verticalAlignment = Alignment.CenterVertically) {
            Text(
                text,
                color = if (enabled) color else Muted,
                fontSize = 15.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (info != null) InfoButton(info)
        }
        if (value != null) {
            Text(
                value,
                color = Muted,
                fontSize = 15.sp,
                maxLines = 1,
                overflow = TextOverflow.StartEllipsis,
                textAlign = TextAlign.End,
                modifier = Modifier.padding(start = 12.dp).weight(1f),
            )
        }
        end?.invoke()
    }
}

/** The empty part of the arrow's picture right of the arrow. */
private val ArrowInset = 8.dp

/** The arrow at the end of a line that opens something. */
@Composable
internal fun PanelArrow() {
    Icon(
        painterResource(R.drawable.icon_chevron_right),
        contentDescription = null,
        tint = Muted,
        modifier = Modifier.bleed(end = ArrowInset).padding(start = 4.dp).size(22.dp),
    )
}

/** A panel line with a switch; the whole line can be tapped. */
@Composable
internal fun PanelSwitch(
    text: String,
    on: Boolean,
    icon: Int? = null,
    info: InfoNote? = null,
    enabled: Boolean = true,
    onChange: (Boolean) -> Unit,
) {
    val control: @Composable () -> Unit = {
        Switch(
            checked = on,
            onCheckedChange = onChange,
            enabled = enabled,
            colors =
                SwitchDefaults.colors(
                    checkedTrackColor = Accent,
                    checkedThumbColor = Color.White,
                    uncheckedTrackColor = Track,
                ),
        )
    }
    PanelRow(text, icon, info = info, enabled = enabled, end = control) { onChange(!on) }
}

/** Lines that belong together, in a box under a short heading. */
@Composable
internal fun PanelBox(
    heading: String,
    content: @Composable ColumnScope.() -> Unit,
) {
    Text(
        heading,
        color = Muted,
        fontSize = 13.sp,
        fontWeight = FontWeight.Medium,
        modifier = Modifier.padding(start = 2.dp, top = 6.dp, bottom = 8.dp),
    )
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(BoxColor)
            .padding(horizontal = 14.dp, vertical = 2.dp),
        content = content,
    )
    Box(Modifier.height(8.dp))
}

/** The thin line between two groups of a panel. */
@Composable
internal fun PanelLine() = HorizontalDivider(color = Track)
