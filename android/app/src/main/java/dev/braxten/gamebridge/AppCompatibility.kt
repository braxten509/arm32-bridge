// Compatibility checks and the "won't work" pop-up dialog for apps that cannot run or fail to install.
//
// Used by MainScreen.kt, GameCards.kt, Conversions.kt, Games.kt, and GameApks.kt. Uses Material 3
// AlertDialog and the colors in MainActivity.kt. Main parts: AppIssue and AppProblem models,
// AppCompatibility (known issues, anti-cheat detection, failure summaries), and AppProblemDialog.

package dev.braxten.gamebridge

import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.io.File
import java.util.zip.ZipFile

/** A known or detected reason why an app will not work in Game Bridge. */
data class AppIssue(
    val summary: String,
    val detail: String,
)

/** Content for the explicit pop-up shown when an app won't work, fails to install, or fails to open. */
data class AppProblem(
    val title: String,
    val summary: String?,
    val detail: String,
    val continueLabel: String? = null,
    val onContinue: (() -> Unit)? = null,
)

/** Known unplayable games, anti-tamper library checks, and plain-English failure explanations. */
object AppCompatibility {
    private const val CANCELLED_MESSAGE = "The install was cancelled."
    private val PACKER_LIBRARIES = setOf("libjiagu", "libDexHelper", "libSecShell", "libtup")

    private val knownIssues =
        mapOf(
            "com.nexon.hit.global" to
                AppIssue(
                    summary = "Online-only — servers shut down",
                    detail =
                        "Nexon permanently shut down HIT's servers in May 2019. This APK only contains the engine " +
                            "and intro videos; the actual game files were downloaded from Nexon's servers, which " +
                            "now reject it with \"Invalid service ID (-4)\". Its XIGNCODE anti-cheat also blocks " +
                            "re-signed copies.",
                ),
        )

    /** Returns a known game-specific reason why `packageName` won't work, or null if not listed. */
    fun knownIssue(packageName: String): AppIssue? = knownIssues[packageName]

    /** Parses `summary|detail` printed by `apk-convert --inspect`'s `blocker` line. */
    fun parseBlocker(raw: String?): AppIssue? {
        if (raw.isNullOrBlank()) return null
        val separator = raw.indexOf('|')
        if (separator <= 0 || separator >= raw.lastIndex) {
            return AppIssue("Incompatible app", raw.trim())
        }
        return AppIssue(
            summary = raw.substring(0, separator).trim(),
            detail = raw.substring(separator + 1).trim(),
        )
    }

    /** Checks `packageName`, any converter-reported `inspectBlocker`, and `apk`'s native library names. */
    fun issueForApk(
        packageName: String,
        apk: File,
        inspectBlocker: String? = null,
    ): AppIssue? {
        knownIssue(packageName)?.let { return it }
        parseBlocker(inspectBlocker)?.let { return it }
        return runCatching {
            ZipFile(apk).use { archive ->
                val libraries =
                    archive
                        .entries()
                        .asSequence()
                        .map { it.name }
                        .filter { it.startsWith("lib/") && it.endsWith(".so") }
                        .map { it.substringAfterLast('/') }
                        .toList()
                blockerFromLibraries(libraries)
            }
        }.getOrNull()
    }

    /** Checks `packageName` and the installed app's extracted native library directory for known blockers. */
    fun issueForInstalled(
        context: Context,
        packageName: String,
    ): AppIssue? {
        knownIssue(packageName)?.let { return it }
        val info =
            runCatching { context.packageManager.getApplicationInfo(packageName, 0) }.getOrNull() ?: return null
        val libraryDirectory = info.nativeLibraryDir?.let(::File) ?: return null
        val libraries = libraryDirectory.list()?.toList().orEmpty()
        return blockerFromLibraries(libraries)
    }

    /** Returns the compatibility issue for `game`, preferring known game-specific reasons first. */
    fun issueForGame(
        context: Context,
        game: Game,
    ): AppIssue? =
        knownIssue(game.packageName)
            ?: game.issue
            ?: if (game.file == null && game.action != Action.PlayIphone && game.action != Action.UnpackIphone) {
                issueForInstalled(context, game.packageName)
            } else {
                null
            }

    /** Detects anti-cheat or tamper-protection libraries that reject re-signed or bridged APKs. */
    fun blockerFromLibraries(fileNames: Iterable<String>): AppIssue? {
        val stems =
            fileNames.mapNotNull { file ->
                when {
                    file.endsWith("-arm32.so") -> file.removeSuffix("-arm32.so")
                    file.endsWith(".so") -> file.removeSuffix(".so")
                    else -> null
                }
            }
        return when {
            "libxigncode" in stems -> {
                AppIssue(
                    summary = "Blocked by XIGNCODE anti-cheat",
                    detail =
                        "This game uses Wellbia XIGNCODE anti-cheat, which detects re-signed or bridged APKs " +
                            "and shuts the game down on startup.",
                )
            }

            "libngsm" in stems -> {
                AppIssue(
                    summary = "Blocked by Nexon anti-cheat (NGSM)",
                    detail =
                        "This game uses Nexon Game Security (NGSM) anti-tamper protection, which rejects " +
                            "re-signed or bridged APKs and crashes on startup.",
                )
            }

            "libAppGuard" in stems || "libappguard" in stems -> {
                AppIssue(
                    summary = "Blocked by AppGuard anti-tamper",
                    detail =
                        "This game uses AppGuard anti-tamper protection, which blocks re-signed or bridged " +
                            "APKs from starting.",
                )
            }

            stems.any { it in PACKER_LIBRARIES } -> {
                AppIssue(
                    summary = "Blocked by APK tamper protection",
                    detail =
                        "This app uses a hardened APK packer that verifies the original signature and " +
                            "prevents Game Bridge from running it.",
                )
            }

            else -> {
                null
            }
        }
    }

    /** Builds the pop-up shown for a known or detected incompatibility before converting or opening. */
    fun problemForKnownIssue(
        game: Game,
        issue: AppIssue,
        continueLabel: String? = null,
        onContinue: (() -> Unit)? = null,
    ): AppProblem =
        AppProblem(
            title = "${game.label} won't work",
            summary = issue.summary,
            detail = issue.detail,
            continueLabel = continueLabel,
            onContinue = onContinue,
        )

    /** Builds the pop-up shown when conversion, unpacking, or installation fails (null on deliberate cancel). */
    fun problemForFailure(
        game: Game,
        reason: String,
    ): AppProblem? {
        if (reason == CANCELLED_MESSAGE) return null
        val isUnpack = game.action == Action.UnpackIphone
        val title =
            when {
                isUnpack -> "${game.label} didn't unpack"
                reason.contains("no ARM code", ignoreCase = true) -> "${game.label} won't work"
                reason.contains("already has 64-bit code", ignoreCase = true) -> "${game.label} doesn't need converting"
                reason.contains("Android refuses this game", ignoreCase = true) -> "${game.label} won't install"
                else -> "${game.label} didn't install"
            }
        val summary =
            when {
                isUnpack -> "Could not unpack this iPhone archive"
                reason.contains("no ARM code", ignoreCase = true) -> "Unsupported architecture"
                reason.contains("already has 64-bit code", ignoreCase = true) -> "Already a 64-bit app"
                reason.contains("Not enough free space", ignoreCase = true) -> "Phone storage is full"
                reason.contains("Android refuses this game", ignoreCase = true) -> "Too old for this Android version"
                reason.contains("clashes with an installed app", ignoreCase = true) -> "Conflicts with another app"
                else -> "Conversion or install failed"
            }
        return AppProblem(title = title, summary = summary, detail = reason)
    }

    /** Builds the pop-up shown when an installed game cannot be launched. */
    fun problemForLaunchFailure(
        game: Game,
        reason: String,
    ): AppProblem =
        AppProblem(
            title = "${game.label} won't open",
            summary = "Could not start the app",
            detail = reason,
        )
}

/** Attempts to launch an installed Android game and returns a pop-up problem if Android cannot open it. */
internal fun MainActivity.launchInstalledGame(game: Game): AppProblem? {
    val intent =
        packageManager.getLaunchIntentForPackage(game.packageName)
            ?: return AppCompatibility.problemForLaunchFailure(
                game,
                "${game.label} does not provide a launchable Android activity, or it is no longer installed.",
            )
    return runCatching { startActivity(intent) }.exceptionOrNull()?.let { error ->
        AppCompatibility.problemForLaunchFailure(
            game,
            error.message ?: "Android refused to start ${game.label}.",
        )
    }
}

/** Attempts to launch an unpacked iPhone game and returns a pop-up problem if it cannot start. */
internal fun MainActivity.launchIphoneGame(game: Game): AppProblem? {
    if (game.file == null || !game.file.exists()) {
        return AppCompatibility.problemForLaunchFailure(
            game,
            "${game.label}'s unpacked app folder is missing from storage.",
        )
    }
    return runCatching { IphoneGames.play(this, game) }.exceptionOrNull()?.let { error ->
        AppCompatibility.problemForLaunchFailure(
            game,
            error.message ?: "Could not open ${game.label}.",
        )
    }
}

/** Explicit pop-up dialog telling the user an app will not work and explaining why. */
@Composable
internal fun MainActivity.AppProblemDialog(
    problem: AppProblem,
    onDismiss: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = CardColor,
        title = { Text(problem.title, color = Color(0xFFE8E8EE)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (problem.summary != null) {
                    Text(
                        problem.summary,
                        color = ErrorText,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                }
                Text(problem.detail, color = PrimaryText, fontSize = 14.sp)
            }
        },
        confirmButton = {
            Row(Modifier.bleed(end = TextButtonInset), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (problem.continueLabel != null && problem.onContinue != null) {
                    TextButton(onClick = {
                        onDismiss()
                        problem.onContinue.invoke()
                    }) {
                        Text(problem.continueLabel, color = Muted)
                    }
                }
                TextButton(onClick = onDismiss) { Text("OK", color = AccentText) }
            }
        },
    )
}
