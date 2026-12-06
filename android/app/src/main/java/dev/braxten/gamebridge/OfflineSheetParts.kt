// Reusable sections, status badge cache, and diagnostics dialog for the Offline Play bottom sheet.
// Used by OfflineSheet.kt, MainScreen.kt, and GameCards.kt. Uses OfflineBridge.kt and MainActivity.kt colors.
// Main parts: OfflineBadges cache, header/mode/guide/progress cards, OfflineDiagnosticsDialog, and byte formatting.

package dev.braxten.gamebridge

import android.content.Context
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

private val GuideBackground = Color(0xFF262018)
private val GuideBorder = Color(0x73E0A040)
private val SafeOfflineBackground = Color(0xFF1A2033)
private val SafeOfflineBorder = Color(0x665B7CFA)
private val PillBackground = Color(0x335B7CFA)
private val PrimaryText = Color(0xFFE8E8EE)

/** Cached per-game offline status for subtle card labels (only shown when Record or Offline Play is on). */
object OfflineBadges {
    private val entries = mutableStateMapOf<String, OfflineStatus>()
    private val refreshMutex = Mutex()

    /**
     * Refreshes active offline badges for installed converted Android games and unpacked iPhone games,
     * optionally auto-switching closed finished games from Record to Offline Play and returning their names.
     */
    suspend fun refreshAll(
        context: Context,
        games: List<Game>,
        allowAutoSwitch: Boolean = false,
    ): List<String> =
        refreshMutex.withLock {
            val switchedLabels = mutableListOf<String>()
            val updates =
                withContext(Dispatchers.IO) {
                    games.mapNotNull { game ->
                        if (!OfflineBridge.supportsGame(context, game)) return@mapNotNull null
                        val loaded = OfflineBridge.queryStatus(context, game)
                        val switched =
                            if (allowAutoSwitch) {
                                OfflineAutoSwitch.maybeAutoSwitchToOffline(context, game, loaded)
                            } else {
                                null
                            }
                        if (switched != null) switchedLabels += game.label
                        game.stateKey to (switched ?: loaded)
                    }
                }
            updates.forEach { (key, status) -> entries[key] = status }
            switchedLabels
        }

    /** True when any tracked game in Record mode is still crawling or within the quiet settle window. */
    fun hasActivelyDownloading(): Boolean =
        entries.values.any { it.supported && it.mode == OfflineMode.Record && it.isActivelyDownloading }

    /** Updates one cached game entry right after a user edits its mode or imports a pack. */
    fun update(
        game: Game,
        status: OfflineStatus,
    ) {
        entries[game.stateKey] = status
    }

    /** Returns a short status label and tint only when Record or Offline Play is active; null when Off. */
    fun cardHint(game: Game): Pair<String, Color>? {
        val status = entries[game.stateKey] ?: return null
        if (!status.supported || status.mode == OfflineMode.Off) return null
        return when (status.mode) {
            OfflineMode.Record -> {
                when {
                    status.crawlTotal > 0 && status.crawlPending > 0 -> {
                        val prefix = if (status.crawlerRunning) "Downloading" else "Paused"
                        "$prefix · ${status.crawlChecked}/${status.crawlTotal}" to NoticeText
                    }

                    status.crawlFailedRetryable > 0 -> {
                        "Unfinished · Retry needed" to NoticeText
                    }

                    status.isLikelyFinished -> {
                        "Recorded · Ready for Offline" to AccentText
                    }

                    else -> {
                        "Recording · Network ON" to NoticeText
                    }
                }
            }

            OfflineMode.Offline -> {
                when (status.readiness) {
                    OfflineReadiness.Ready -> "Offline · Ready" to AccentText
                    OfflineReadiness.MissingOptionalArt -> "Offline · Missing art" to NoticeText
                    OfflineReadiness.Blocked -> "Offline · Needs attention" to ErrorText
                    OfflineReadiness.NotConfigured -> "Offline · No data yet" to NoticeText
                }
            }

            OfflineMode.Off -> {
                null
            }
        }
    }
}

@Composable
internal fun OfflineSheetHeader(
    label: String,
    status: OfflineStatus?,
) {
    Row(
        Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text(
            "$label · Offline",
            color = PrimaryText,
            fontSize = 18.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = false),
        )
        if (status != null && status.supported) {
            val (badgeColor, badgeBackground, badgeBorder) =
                when (status.readiness) {
                    OfflineReadiness.Ready -> Triple(AccentText, PillBackground, SafeOfflineBorder)
                    OfflineReadiness.MissingOptionalArt -> Triple(NoticeText, GuideBackground, GuideBorder)
                    OfflineReadiness.Blocked -> Triple(ErrorText, Color(0xFF2B191B), Color(0x80FF8A80))
                    OfflineReadiness.NotConfigured -> Triple(Muted, CardColor, Track)
                }
            Box(
                Modifier
                    .clip(RoundedCornerShape(999.dp))
                    .background(badgeBackground)
                    .border(1.dp, badgeBorder, RoundedCornerShape(999.dp))
                    .padding(horizontal = 10.dp, vertical = 3.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(status.readiness.label, color = badgeColor, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
            }
        }
    }
}

@Composable
internal fun ModeSelectorRow(
    selected: OfflineMode,
    enabled: Boolean,
    onSelect: (OfflineMode) -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(CardColor)
            .padding(4.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (option in OfflineMode.entries) {
            val active = option == selected
            Box(
                Modifier
                    .weight(1f)
                    .height(38.dp)
                    .clip(RoundedCornerShape(9.dp))
                    .background(if (active) Accent else Color.Transparent)
                    .clickable(enabled = enabled) { onSelect(option) },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    option.label,
                    color = if (active) Color.White else Muted,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
internal fun NetworkGuideCard(
    game: Game,
    status: OfflineStatus,
    networkGranted: Boolean,
    manualRecordKept: Boolean,
    autoSwitchedOffline: Boolean,
    onOpenPermissions: () -> Unit,
) {
    val isIphone = game.action == Action.PlayIphone
    val targetName = if (isIphone) "Game Bridge" else game.label
    val permissionButtonText =
        if (isIphone) "Open Game Bridge Network Permission" else "Open App Network Permission"
    when (status.mode) {
        OfflineMode.Off -> {
            Box(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(CardColor)
                    .padding(14.dp),
            ) {
                Text(
                    "Offline Play is off. Switch to Record to save game data once online, or import an offline pack.",
                    color = Muted,
                    fontSize = 13.sp,
                )
            }
        }

        OfflineMode.Record -> {
            Column(
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(14.dp))
                    .background(GuideBackground)
                    .border(1.dp, GuideBorder, RoundedCornerShape(14.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val heading =
                    when {
                        status.isLikelyFinished -> "Step 1 done · Switch to Offline Play & turn Network OFF"
                        networkGranted -> "Step 1 · Network is ON · Open game to record"
                        else -> "Step 1 · Turn Network ON while recording"
                    }
                val description =
                    when {
                        manualRecordKept -> {
                            "Manual Record is on — Game Bridge won't switch it to Offline Play automatically."
                        }

                        status.isLikelyFinished -> {
                            "Data capture looks complete. Switch to Offline Play above, then turn Network OFF for $targetName."
                        }

                        else -> {
                            "Allow Network for $targetName and play once so its files are saved. Once you close the game and downloads finish, Game Bridge switches to Offline Play automatically."
                        }
                    }
                Text(heading, color = NoticeText, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                Text(
                    description,
                    color = Color(0xFFD8D4CC),
                    fontSize = 12.5.sp,
                    lineHeight = 17.sp,
                )
                Button(
                    onClick = onOpenPermissions,
                    colors = ButtonDefaults.buttonColors(containerColor = StepColor, contentColor = StepText),
                    shape = RoundedCornerShape(10.dp),
                    modifier = Modifier.fillMaxWidth().height(40.dp),
                ) {
                    Text(permissionButtonText, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                }
            }
        }

        OfflineMode.Offline -> {
            if (networkGranted) {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(GuideBackground)
                        .border(1.dp, GuideBorder, RoundedCornerShape(14.dp))
                        .padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        if (autoSwitchedOffline) {
                            "Switched to Offline Play automatically"
                        } else {
                            "Step 2 · Turn Network OFF for Offline Play"
                        },
                        color = NoticeText,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        if (autoSwitchedOffline) {
                            "In-app network access is now off. You can also turn off Android Network permission for $targetName below, or switch back to Record anytime."
                        } else {
                            "Turn off Network permission for $targetName so the game runs strictly from saved offline data."
                        },
                        color = Color(0xFFD8D4CC),
                        fontSize = 12.5.sp,
                        lineHeight = 17.sp,
                    )
                    Button(
                        onClick = onOpenPermissions,
                        colors = ButtonDefaults.buttonColors(containerColor = StepColor, contentColor = StepText),
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier.fillMaxWidth().height(40.dp),
                    ) {
                        Text(permissionButtonText, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                    }
                }
            } else {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(SafeOfflineBackground)
                        .border(1.dp, SafeOfflineBorder, RoundedCornerShape(14.dp))
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        "Network is OFF · Playing strictly offline",
                        color = AccentText,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.weight(1f),
                    )
                    TextButton(
                        onClick = onOpenPermissions,
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp),
                    ) {
                        Text("Permissions", color = AccentText, fontSize = 12.sp)
                    }
                }
            }
        }
    }
}

@Composable
internal fun VaultProgressCard(
    status: OfflineStatus,
    enabled: Boolean,
    onToggleCrawl: () -> Unit,
    onRetryCrawl: () -> Unit,
) {
    val (completionText, completionColor, completionNote) = describeDownloadCompletion(status)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(CardColor)
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text("Saved data", color = PrimaryText, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            val fileWord = if (status.vaultEntries == 1) "file" else "files"
            Text(
                "${status.vaultEntries} $fileWord · ${formatOfflineBytes(status.vaultBytes)}",
                color = Muted,
                fontSize = 13.sp,
            )
        }
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                completionText,
                color = completionColor,
                fontSize = 12.5.sp,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.weight(1f),
            )
            if (status.mode == OfflineMode.Record && status.crawlPending > 0) {
                Text(
                    if (status.crawlerRunning) "Pause" else "Resume",
                    color = if (enabled) AccentText else Muted,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clickable(enabled = enabled, onClick = onToggleCrawl),
                )
            } else if (status.mode == OfflineMode.Record && status.crawlFailedRetryable > 0) {
                Text(
                    "Retry",
                    color = if (enabled) AccentText else Muted,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clickable(enabled = enabled, onClick = onRetryCrawl),
                )
            }
        }
        if (status.crawlTotal > 0) {
            val fraction = status.crawlChecked.toFloat() / status.crawlTotal.toFloat()
            LinearProgressIndicator(
                progress = { fraction },
                color = Accent,
                trackColor = Track,
                modifier = Modifier.fillMaxWidth().height(6.dp).clip(RoundedCornerShape(3.dp)),
            )
            val available = (status.crawlDone + status.crawlAlreadyInApk).coerceAtMost(status.crawlTotal)
            val summaryText =
                if (status.crawlServerGone > 0) {
                    "$available of ${status.crawlTotal} saved · ${status.crawlServerGone} old server files gone"
                } else {
                    "$available of ${status.crawlTotal} catalog files saved"
                }
            Text(
                summaryText,
                color = if (status.crawlServerGone > 0) NoticeText else Muted,
                fontSize = 12.sp,
            )
        }
        if (completionNote != null) {
            Text(completionNote, color = Muted, fontSize = 12.sp)
        }
        status.gameFamily?.let { family ->
            Text("Offline server family · $family", color = Muted, fontSize = 12.sp)
        }
    }
}

private fun describeDownloadCompletion(status: OfflineStatus): Triple<String, Color, String?> =
    when {
        !status.hasSavedData -> {
            Triple("Unfinished · No data saved yet", Muted, null)
        }

        status.crawlTotal > 0 && status.crawlPending > 0 -> {
            if (status.crawlerRunning) {
                Triple(
                    "Downloading · ${status.crawlChecked} of ${status.crawlTotal} checked",
                    NoticeText,
                    "${status.crawlPending} files remaining in the background.",
                )
            } else {
                Triple(
                    "Unfinished · ${status.crawlPending} files left to download",
                    NoticeText,
                    "Resume while Network is ON to finish downloading catalog art.",
                )
            }
        }

        status.crawlFailedRetryable > 0 -> {
            Triple(
                "Unfinished · ${status.crawlFailedRetryable} downloads failed",
                NoticeText,
                "Tap Retry while Network is ON to fetch the remaining files.",
            )
        }

        status.readiness == OfflineReadiness.Blocked -> {
            Triple(
                "Likely unfinished · Missing data detected",
                ErrorText,
                "Check Details or Record that screen once online to fill in missing files.",
            )
        }

        status.isRecentlyRecording -> {
            Triple(
                "Still saving · Receiving game data…",
                NoticeText,
                "Keep the game open a few seconds until downloads finish.",
            )
        }

        status.crawlTotal > 0 -> {
            Triple("Download finished · Ready for Offline Play", AccentText, null)
        }

        else -> {
            val hint =
                if (status.mode == OfflineMode.Record) {
                    "No new downloads recently. Open any other menus or levels you want saved first."
                } else {
                    null
                }
            Triple("Likely finished · Ready for Offline Play", AccentText, hint)
        }
    }

@Composable
internal fun CompactActionButton(
    text: String,
    enabled: Boolean,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        border = if (enabled) SheetOutline else BorderStroke(1.dp, Track),
        shape = RoundedCornerShape(10.dp),
        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 10.dp),
        modifier = modifier.height(40.dp),
    ) {
        Text(
            text,
            color = if (enabled) AccentText else Muted,
            fontSize = 12.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
internal fun OfflineDiagnosticsDialog(
    gameLabel: String,
    issues: List<OfflineIssue>,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = CardColor,
        title = { Text("$gameLabel · Offline details", color = PrimaryText) },
        text = {
            if (issues.isEmpty()) {
                Text("No missing files or blocked requests recorded.", color = Muted, fontSize = 14.sp)
            } else {
                Column(
                    Modifier.verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    issues.forEachIndexed { index, issue ->
                        if (index > 0) HorizontalDivider(color = Track)
                        Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                            Text(
                                if (issue.blocking) "Blocking · ${issue.kind}" else "Optional · ${issue.kind}",
                                color = if (issue.blocking) ErrorText else NoticeText,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(issue.detail, color = PrimaryText, fontSize = 13.sp)
                            if (issue.target.isNotBlank()) {
                                Text(issue.target, color = Muted, fontSize = 11.5.sp)
                            }
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Done", color = AccentText) } },
    )
}

internal fun formatOfflineBytes(bytes: Long): String =
    when {
        bytes >= 1_073_741_824L -> "%.1f GB".format(bytes / 1_073_741_824.0)
        bytes >= 1_048_576L -> "%.1f MB".format(bytes / 1_048_576.0)
        bytes >= 1_024L -> "${bytes / 1_024L} KB"
        else -> "$bytes B"
    }
