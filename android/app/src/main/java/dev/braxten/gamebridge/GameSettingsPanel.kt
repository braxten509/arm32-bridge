// A game's settings: internet access and recording, its saved data, and an iPhone game's own switches.
// Used by MainScreen.kt. Uses PanelParts.kt for its looks, OfflineAccess.kt and OfflineBridge.kt, GameSettings.kt, and NewestVersion.kt.
// Main parts: GameSettingsPanel, InternetBox, SavedDataBox, GameBox, NewestVersionSwitch, ProblemsDialog and formatOfflineBytes.

package dev.braxten.gamebridge

import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** How often the saved data's numbers are read again while a game records. */
private const val RECORDING_REFRESH_MILLISECONDS = 2_000L

private val RECORD_INFO =
    InfoNote(
        "Record",
        "Keeps a copy of what the game downloads while you play, so it can still work with internet access off.",
    )

private val NEWEST_VERSION_INFO =
    InfoNote(
        "Pretend to be up to date",
        "Tells the game it is the newest version, for games that stop and ask for an update. " +
            "It works for some games. It could hurt an online save or get an account blocked. A change counts from the game's next start.",
    )

/** Everything that can be set for one game, in boxes. */
@Composable
internal fun MainActivity.GameSettingsPanel(
    game: Game,
    onDismiss: () -> Unit,
) {
    LaunchedEffect(game) { OfflineAccess.refresh(applicationContext, game) }
    val recording = OfflineAccess.status(game)?.mode == OfflineMode.Record
    LaunchedEffect(recording) {
        while (recording) {
            delay(RECORDING_REFRESH_MILLISECONDS)
            OfflineAccess.refresh(applicationContext, game)
        }
    }
    BottomPanel(game.label, game.icon, onDismiss) {
        InternetBox(game)
        SavedDataBox(game)
        if (game.isIphone) GameBox(game)
    }
}

@Composable
private fun MainActivity.InternetBox(game: Game) {
    val scope = rememberCoroutineScope()
    val access = OfflineAccess.access(game)
    PanelBox("Internet") {
        InternetSwitch(game, withIcon = false)
        PanelLine()
        PanelSwitch(
            "Record",
            on = access?.record == true,
            info = RECORD_INFO,
            enabled = access?.internet == true,
        ) { on -> scope.launch { chooseAccess(game, Access(internet = true, record = on)) } }
    }
}

/** What the game has saved for playing without internet, and moving it out or in as one file. */
@Composable
private fun MainActivity.SavedDataBox(game: Game) {
    val scope = rememberCoroutineScope()
    val status = OfflineAccess.status(game)
    var moving by remember { mutableStateOf(false) }
    var showProblems by remember { mutableStateOf(false) }
    if (showProblems) ProblemsDialog(status?.issues.orEmpty()) { showProblems = false }

    fun tell(message: String) = Toast.makeText(this, message, Toast.LENGTH_LONG).show()
    val exportTo =
        rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/octet-stream")) { place ->
            if (place == null) return@rememberLauncherForActivityResult
            moving = true
            scope.launch {
                val result =
                    withContext(Dispatchers.IO) { OfflineBridge.exportPackToUri(applicationContext, game, place) }
                moving = false
                tell(result.fold({ "Saved data exported." }, { it.message ?: "Couldn't export the saved data." }))
            }
        }
    val importFrom =
        rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { pack ->
            if (pack == null) return@rememberLauncherForActivityResult
            moving = true
            scope.launch {
                val result = OfflineAccess.importPack(applicationContext, game, pack)
                moving = false
                tell(result.fold({ "Saved data imported." }, { it.message ?: "Couldn't import the saved data." }))
            }
        }

    PanelBox("Saved data") {
        val size =
            when {
                status == null -> ""
                !status.hasSavedData -> "None"
                status.vaultBytes == 0L -> "Built in"
                else -> formatOfflineBytes(status.vaultBytes)
            }
        PanelRow("Size", value = size)
        if (status != null && status.crawlTotal > 0) {
            PanelLine()
            DownloadsRow(game, status, scope)
        }
        if (!status?.issues.isNullOrEmpty()) {
            PanelLine()
            PanelRow("Problems", value = "${status.issues.size}", end = { PanelArrow() }) { showProblems = true }
        }
        PanelLine()
        val canExport = !moving && status?.hasSavedData == true
        PanelRow("Export", enabled = canExport, end = { PanelArrow() }) {
            val name = game.label.replace(Regex("[^A-Za-z0-9._-]+"), "-").trim('-')
            exportTo.launch("${name.ifBlank { "game" }}-offline.gbvault")
        }
        PanelLine()
        PanelRow("Import", enabled = !moving && status != null, end = { PanelArrow() }) {
            importFrom.launch(arrayOf("*/*"))
        }
    }
}

/** An Android game's list of pictures to fetch while it records, with its pause and retry. */
@Composable
private fun MainActivity.DownloadsRow(
    game: Game,
    status: OfflineStatus,
    scope: CoroutineScope,
) {
    val step: Pair<String, () -> Unit>? =
        when {
            status.mode != OfflineMode.Record -> null
            status.crawlerRunning -> "Pause" to { OfflineBridge.pauseCrawl(applicationContext, game) }
            status.crawlPending > 0 -> "Resume" to { OfflineBridge.startCrawl(applicationContext, game) }
            status.crawlFailedRetryable > 0 -> "Retry" to { OfflineBridge.retryCrawl(applicationContext, game) }
            else -> null
        }
    PanelRow("Downloads", value = "${status.crawlChecked} of ${status.crawlTotal}", end = {
        if (step != null) {
            TextButton(
                onClick = {
                    scope.launch {
                        withContext(Dispatchers.IO) { step.second() }
                        OfflineAccess.refresh(applicationContext, game)
                    }
                },
                modifier = Modifier.bleed(end = TextButtonInset),
            ) { Text(step.first, color = AccentText, fontSize = 14.sp) }
        }
    })
}

/** An iPhone game's on/off settings (GameSettings); each is saved as it's flipped. */
@Composable
private fun MainActivity.GameBox(game: Game) {
    var choices by remember { mutableStateOf(GameSettings.choices(filesDir, game.packageName)) }
    PanelBox("Game") {
        GameSettings.settingsFor(game.packageName).forEachIndexed { index, item ->
            if (index > 0) PanelLine()
            PanelSwitch(
                item.title,
                on = choices[item.key] == true,
                info = InfoNote(item.title, "${item.description} A change counts from the game's next start."),
            ) { on ->
                GameSettings.set(filesDir, game.packageName, item.key, on)
                choices = GameSettings.choices(filesDir, game.packageName)
            }
        }
        PanelLine()
        NewestVersionSwitch(game)
    }
}

/** Tells the game it is the App Store's newest version (NewestVersion); turning it on asks the App Store first. */
@Composable
private fun MainActivity.NewestVersionSwitch(game: Game) {
    val scope = rememberCoroutineScope()
    var on by remember { mutableStateOf(NewestVersion.isOn(filesDir, game.packageName)) }
    var asking by remember { mutableStateOf(false) }
    PanelSwitch(
        "Pretend to be up to date",
        on = on || asking,
        info = NEWEST_VERSION_INFO,
        enabled = !asking,
    ) { turnOn ->
        if (!turnOn) {
            NewestVersion.turnOff(filesDir, game.packageName)
            on = false
            return@PanelSwitch
        }
        asking = true
        scope.launch {
            val listed =
                withContext(Dispatchers.IO) { runCatching { NewestVersion.turnOn(filesDir, game.packageName) } }
            on = listed.getOrDefault(false)
            asking = false
            if (!on) {
                val message =
                    if (listed.isSuccess) {
                        "The App Store doesn't have this game anymore."
                    } else {
                        "Couldn't reach the App Store."
                    }
                Toast.makeText(this@NewestVersionSwitch, message, Toast.LENGTH_LONG).show()
            }
        }
    }
}

/** What the game asked for that its saved data doesn't hold. */
@Composable
private fun ProblemsDialog(
    issues: List<OfflineIssue>,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = CardColor,
        title = { Text("Problems", color = PrimaryText) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
                issues.forEachIndexed { index, issue ->
                    if (index > 0) HorizontalDivider(color = Track)
                    Text(
                        issue.detail.ifBlank { issue.kind },
                        color = if (issue.blocking) ErrorText else PrimaryText,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.Medium,
                    )
                    if (issue.target.isNotBlank()) Text(issue.target, color = PrimaryText, fontSize = 13.sp)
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
