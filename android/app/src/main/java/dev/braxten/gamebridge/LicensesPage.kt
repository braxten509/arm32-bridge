// The licenses page: what Game Bridge is made of and the license each part is shared under.
// Used by MainScreen.kt (the small link under the games opens it). Uses Updates.kt's link and the colors in MainActivity.kt.
// The text is the file licenses.txt in the app's assets, written by tools/collect_licenses.py at each build.
// Main parts: BottomLinks (the links under the games), LicensesPage (the full-screen list), and the reading of the file.

package dev.braxten.gamebridge

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val LICENSES_FILE = "licenses.txt"

/** Starts a line of the file that is a heading. */
private const val HEADING = "# "

/** The small links under the games: the licenses (`onClick`) and the switch for automatic updates. */
@Composable
internal fun MainActivity.BottomLinks(onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.Center) {
        Text(
            "Licenses",
            color = AccentText,
            fontSize = 14.sp,
            modifier =
                Modifier
                    .clip(RoundedCornerShape(12.dp))
                    .clickable(onClick = onClick)
                    .padding(horizontal = 18.dp, vertical = 12.dp),
        )
        UpdatesLink()
    }
}

/** Every license, as one long list over the whole screen. */
@Composable
internal fun MainActivity.LicensesPage(onDismiss: () -> Unit) {
    val paragraphs by produceState(emptyList<String>()) {
        value = withContext(Dispatchers.IO) { readLicenses() }
    }
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(Modifier.fillMaxSize().background(Background).safeDrawingPadding()) {
            Row(
                Modifier.fillMaxWidth().padding(start = 18.dp, end = 6.dp, top = 14.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    "Licenses",
                    color = Color(0xFFE8E8EE),
                    fontSize = 22.sp,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = onDismiss) { Text("Done", color = AccentText) }
            }
            LazyColumn(contentPadding = PaddingValues(start = 18.dp, end = 18.dp, bottom = 24.dp)) {
                items(paragraphs) { paragraph ->
                    if (paragraph.startsWith(HEADING)) {
                        Text(
                            paragraph.removePrefix(HEADING),
                            color = Color(0xFFE8E8EE),
                            fontSize = 16.sp,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.padding(top = 18.dp, bottom = 6.dp),
                        )
                    } else {
                        Text(
                            paragraph,
                            color = Muted,
                            fontSize = 13.sp,
                            modifier = Modifier.padding(bottom = 10.dp),
                        )
                    }
                }
            }
        }
    }
}

/**
 * The file's paragraphs (blank lines part them), so the list only lays out the ones on screen.
 *
 * `tools/build-app.sh` makes the file; an app built without that script has none.
 */
private fun MainActivity.readLicenses(): List<String> =
    runCatching { assets.open(LICENSES_FILE).bufferedReader().use { it.readText() } }
        .getOrDefault("This copy was built without its list of licenses.")
        .split(Regex("\n\\s*\n"))
        .filter { it.isNotBlank() }
