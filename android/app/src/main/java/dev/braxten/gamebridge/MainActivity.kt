// The main screen of the Game Bridge phone app: the list of games, with its colors and card states.
//
// Android starts it as the app's launcher screen (AndroidManifest.xml). It sets up the app and shows MainScreen.kt.
// It uses Games.kt, Conversions.kt and Backups.kt for the data, and MainScreen.kt, GameCards.kt,
// GameDialogs.kt, BackupSheet.kt and RestoreDialog.kt for what it draws.
//
// Main parts: the app colors, CardState (what a card shows), and the MainActivity class.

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
import androidx.activity.SystemBarStyle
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
import androidx.compose.ui.graphics.toArgb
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

internal val Background = Color(0xFF14161C)
internal val CardColor = Color(0xFF1F2230)
internal val Accent = Color(0xFF5B7CFA)
internal val AccentText = Color(0xFF9FB2FF)
internal val Muted = Color(0xFF9AA0AD)
internal val Track = Color(0xFF2B2F3F)
internal val ErrorText = Color(0xFFFF8A80)
internal val NoticeText = Color(0xFFFFCC80)

/** A card's button for a step before the game can be played (Move, Convert, Install…): amber, with dark text. */
internal val StepColor = Color(0xFFE0A040)
internal val StepText = Color(0xFF1B1406)

/** The space around a checkbox's box inside its 48 dp touch area: a checkbox row moves left by it, so the box lines up with the text above. */
internal val CheckboxInset = 14.dp

/** The space between a text button's edge and its text. */
internal val TextButtonInset = 12.dp

/** The backup panel's outlined buttons: a faint accent edge. */
internal val SheetOutline = BorderStroke(1.dp, Accent.copy(alpha = 0.4f))

/**
 * Where the folder picker opens. Left to itself it opens the last folder used, and a cloud
 * folder whose app is busy uploading leaves the picker blank until the upload ends.
 */
internal val PHONE_STORAGE = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:")

/** One turn of the refresh arrow while a search runs. */
internal const val SPIN_MILLIS = 900

/** What a game's card shows. */
sealed class CardState {
    object Ready : CardState()

    class Working(
        val progress: Progress,
    ) : CardState()

    object Done : CardState()

    /** `replace`: it was a replace, so trying again replaces again. */
    class Failed(
        val reason: String,
        val replace: Boolean = false,
    ) : CardState()

    /** Another copy of the game, signed by someone else, is installed: Android won't install over it. */
    object OtherCopy : CardState()
}

/** What the setup screen shows: which of Android's two permissions the user has given. */
internal class Setup(
    val files: Boolean,
    val installs: Boolean,
)

class MainActivity : ComponentActivity() {
    companion object {
        /**
         * Whether "Install unknown apps" was on when this process started. Android opens other apps'
         * Android/obb folders (for game data) to an installer only at process start, so turning it
         * on later needs a restart.
         */
        internal var installsAtStart: Boolean? = null

        /** Which tab under the title is active: kept while the app runs (turning the phone rebuilds the screen). */
        internal var activeTab by mutableStateOf(HomeTab.Games)
    }

    /** Starts the app again in a new process (Android's settings changes take effect then). */
    internal fun restart() {
        startActivity(Intent.makeRestartActivityTask(ComponentName(this, MainActivity::class.java)))
        Runtime.getRuntime().exit(0)
    }

    override fun onStart() {
        super.onStart()
        Confirmation.appVisible = true
    }

    override fun onStop() {
        Confirmation.appVisible = false
        Updates.installSoon(applicationContext)
        super.onStop()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (installsAtStart == null) installsAtStart = packageManager.canRequestPackageInstalls()
        Backups.syncAutoBackup(this)
        Updates.start(applicationContext)
        // The app is dark whatever the phone's theme, so the clock and icons above it stay light.
        val clear = SystemBarStyle.dark(Color.Transparent.toArgb())
        enableEdgeToEdge(clear, clear)
        setContent {
            MaterialTheme(
                colorScheme =
                    darkColorScheme(
                        primary = Accent,
                        onPrimary = Color.White,
                        background = Background,
                        surface = CardColor,
                    ),
            ) {
                Screen()
            }
        }
    }

    /** Each card's button for the games in `found`, from what is installed now (a card that is converting or failed keeps its state). */
    internal fun updateStates(found: List<Game>) {
        val states = Conversions.states
        val activeKeys = found.mapTo(HashSet()) { it.stateKey }
        if (!Conversions.unpacking) {
            states.keys
                .filter {
                    (
                        it.startsWith(
                            "ipa:",
                        ) || it.startsWith("ios:")
                    ) && it !in activeKeys
                }.forEach(states::remove)
        }
        for (game in found) {
            val key = game.stateKey
            val state = states[key]
            if (state !is CardState.Working && state !is CardState.Failed) {
                states[key] =
                    when {
                        // Nothing to install: it plays from its folder (or waits to unpack).
                        game.action == Action.PlayIphone || game.action == Action.UnpackIphone -> CardState.Ready

                        game.action == Action.Install && Games.isInstalled(this, game.packageName) -> CardState.Done

                        game.action == Action.Install -> CardState.Ready

                        Games.isConverted(this, game.packageName) -> CardState.Done

                        // Installed but not by Game Bridge: the original from elsewhere.
                        Games.isInstalled(this, game.packageName) -> CardState.OtherCopy

                        else -> CardState.Ready
                    }
            }
        }
    }
}
