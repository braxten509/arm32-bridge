// Guided per-game Offline Play bottom sheet (Option A) with mode switch, Network guide, and packs.
// Used by MainScreen.kt. Uses OfflineBridge.kt, OfflineSheetParts.kt, and the colors in MainActivity.kt.
// Main parts: MainActivity.OfflineSheet modal bottom sheet with live refresh and export/import pickers.

package dev.braxten.gamebridge

import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Guided Option A bottom sheet for configuring Record / Offline Play, Network permissions, and packs. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MainActivity.OfflineSheet(
    game: Game,
    onDismiss: () -> Unit,
    onOpen: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var status by remember(game) { mutableStateOf<OfflineStatus?>(null) }
    var statusVersion by remember(game) { mutableStateOf(0) }
    var reloading by remember(game) { mutableStateOf(false) }
    var networkGranted by remember(game) { mutableStateOf(OfflineBridge.isNetworkGranted(this, game)) }
    var busy by remember { mutableStateOf(false) }
    var showDetails by remember { mutableStateOf(false) }

    fun reload() {
        if (reloading) return
        reloading = true
        val requestVersion = ++statusVersion
        scope.launch {
            try {
                val (finalStatus, switched) =
                    withContext(Dispatchers.IO) {
                        val loaded = OfflineBridge.queryStatus(this@OfflineSheet, game)
                        val autoSwitched = OfflineAutoSwitch.maybeAutoSwitchToOffline(this@OfflineSheet, game, loaded)
                        (autoSwitched ?: loaded) to (autoSwitched != null)
                    }
                if (requestVersion == statusVersion) {
                    status = finalStatus
                    networkGranted = OfflineBridge.isNetworkGranted(this@OfflineSheet, game)
                    OfflineBadges.update(game, finalStatus)
                    if (switched) OfflineAutoSwitch.showSwitchedToast(this@OfflineSheet, listOf(game.label))
                }
            } finally {
                reloading = false
            }
        }
    }

    LaunchedEffect(game) { reload() }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { reload() }
    LaunchedEffect(status?.isActivelyDownloading) {
        while (status?.isActivelyDownloading == true) {
            delay(2_000)
            reload()
        }
    }

    val exportPicker =
        rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { uri ->
            if (uri == null) return@rememberLauncherForActivityResult
            busy = true
            scope.launch {
                val result = withContext(Dispatchers.IO) { OfflineBridge.exportPackToUri(this@OfflineSheet, game, uri) }
                busy = false
                val message =
                    result.fold(
                        onSuccess = { bytes -> "Exported offline pack (${formatOfflineBytes(bytes)})." },
                        onFailure = { failure -> failure.message ?: "Could not export offline pack." },
                    )
                Toast.makeText(this@OfflineSheet, message, Toast.LENGTH_LONG).show()
            }
        }

    val importPicker =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri == null) return@rememberLauncherForActivityResult
            busy = true
            val requestVersion = ++statusVersion
            scope.launch {
                val result =
                    withContext(Dispatchers.IO) { OfflineBridge.importPackFromUri(this@OfflineSheet, game, uri) }
                busy = false
                result.fold(
                    onSuccess = { refreshed ->
                        if (requestVersion == statusVersion) {
                            status = refreshed
                            OfflineBadges.update(game, refreshed)
                        }
                        Toast.makeText(this@OfflineSheet, "Imported offline pack.", Toast.LENGTH_LONG).show()
                    },
                    onFailure = { failure ->
                        Toast
                            .makeText(
                                this@OfflineSheet,
                                failure.message ?: "Could not import offline pack.",
                                Toast.LENGTH_LONG,
                            ).show()
                    },
                )
            }
        }

    if (showDetails) {
        OfflineDiagnosticsDialog(
            gameLabel = game.label,
            issues = status?.issues.orEmpty(),
            onDismiss = { showDetails = false },
        )
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = Background,
        dragHandle = { BottomSheetDefaults.DragHandle(color = Color(0xFF3B4054)) },
    ) {
        val current = status
        Column(
            Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(start = 18.dp, end = 18.dp, bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            OfflineSheetHeader(game.label, current)

            if (current == null) {
                Text("Checking offline status…", color = Muted, fontSize = 14.sp)
            } else if (!current.supported) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(14.dp))
                        .background(CardColor)
                        .padding(14.dp),
                ) {
                    Text(
                        "Convert this game again with the latest Game Bridge to enable automatic Offline Play.",
                        color = Muted,
                        fontSize = 13.sp,
                    )
                }
            } else {
                ModeSelectorRow(
                    selected = current.mode,
                    enabled = !busy,
                    onSelect = { chosen ->
                        if (chosen == current.mode) return@ModeSelectorRow
                        busy = true
                        val requestVersion = ++statusVersion
                        scope.launch {
                            val updated =
                                withContext(Dispatchers.IO) {
                                    OfflineAutoSwitch.noteUserSelectedMode(this@OfflineSheet, game, current, chosen)
                                    OfflineBridge.setMode(
                                        context = this@OfflineSheet,
                                        game = game,
                                        mode = chosen,
                                        manualUserChoice = true,
                                    )
                                }
                            if (requestVersion == statusVersion) {
                                status = updated
                                networkGranted = OfflineBridge.isNetworkGranted(this@OfflineSheet, game)
                                OfflineBadges.update(game, updated)
                            }
                            busy = false
                        }
                    },
                )

                NetworkGuideCard(
                    game = game,
                    status = current,
                    networkGranted = networkGranted,
                    manualRecordKept = OfflineAutoSwitch.isManualRecordKept(this@OfflineSheet, game, current),
                    autoSwitchedOffline = OfflineAutoSwitch.wasAutoSwitched(this@OfflineSheet, game, current),
                    onOpenPermissions = { OfflineBridge.openNetworkPermissions(this@OfflineSheet, game) },
                )

                VaultProgressCard(
                    status = current,
                    enabled = !busy && game.action != Action.PlayIphone,
                    onToggleCrawl = {
                        scope.launch {
                            withContext(Dispatchers.IO) {
                                if (current.crawlerRunning) {
                                    OfflineBridge.pauseCrawl(this@OfflineSheet, game)
                                } else {
                                    OfflineBridge.startCrawl(this@OfflineSheet, game)
                                }
                            }
                            reload()
                        }
                    },
                    onRetryCrawl = {
                        scope.launch {
                            withContext(Dispatchers.IO) {
                                OfflineBridge.retryCrawl(this@OfflineSheet, game)
                            }
                            reload()
                        }
                    },
                )

                Row(
                    Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    val safeName =
                        game.label
                            .replace(Regex("[^A-Za-z0-9._-]+"), "-")
                            .trim('-')
                            .ifBlank { "game" }
                    CompactActionButton(
                        text = "Export pack",
                        enabled = !busy && current.hasSavedData,
                        modifier = Modifier.weight(1f),
                        onClick = { exportPicker.launch("$safeName-offline.gbvault") },
                    )
                    CompactActionButton(
                        text = "Import pack",
                        enabled = !busy,
                        modifier = Modifier.weight(1f),
                        onClick = { importPicker.launch(arrayOf("*/*")) },
                    )
                    CompactActionButton(
                        text = "Details (${current.issues.size})",
                        enabled = !busy,
                        modifier = Modifier.weight(1f),
                        onClick = { showDetails = true },
                    )
                }

                Button(
                    onClick = onOpen,
                    enabled = !busy,
                    colors = ButtonDefaults.buttonColors(containerColor = Accent, contentColor = Color.White),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().height(46.dp),
                ) {
                    Text(
                        "Open ${game.label}",
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}
