// Persistent list of games hidden from Game Bridge, plus the home tab bar and hidden-game card.
// Used by MainScreen.kt, MainActivity.kt, and GameCards.kt. Uses MainActivity.kt colors and Games.kt.
// Main parts: HomeTab, HiddenGames preference store, HomeTabSwitch pill bar, and HiddenCard.

package dev.braxten.gamebridge

import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.background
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
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private const val HIDDEN_PREFERENCES_NAME = "hidden_games"
private const val KEY_HIDDEN_GAMES = "hidden_state_keys"

/** Which section pill is active under the Game Bridge title. */
internal enum class HomeTab {
    Games,
    Originals,
    Hidden,
}

/**
 * Remembers games the player chose to hide from Game Bridge without moving or deleting their files.
 *
 * Uses each game's `stateKey` (Android package name, or iPhone `.app`/`.ipa` path key) so hiding an
 * APK in Downloads keeps newer builds of that same package hidden until the player unhides it.
 */
object HiddenGames {
    private val preferencesLock = Any()
    private var loaded by mutableStateOf(false)
    private var hiddenKeys by mutableStateOf<Set<String>>(emptySet())

    /** Returns the live set of hidden game keys, loading from preferences on first access. */
    fun keys(context: Context): Set<String> {
        ensureLoaded(context)
        return hiddenKeys
    }

    /** Hides `game` from the Games grid, Move all, and backups until the player taps Show under Hidden. */
    fun hide(
        context: Context,
        game: Game,
    ) {
        update(context) { current -> current + game.stateKey }
    }

    /** Brings a previously hidden `game` back into the Games grid immediately. */
    fun unhide(
        context: Context,
        game: Game,
    ) {
        update(context) { current -> current - game.stateKey }
    }

    private fun ensureLoaded(context: Context) {
        if (loaded) return
        synchronized(preferencesLock) {
            if (loaded) return
            val stored =
                context
                    .getSharedPreferences(HIDDEN_PREFERENCES_NAME, Context.MODE_PRIVATE)
                    .getStringSet(KEY_HIDDEN_GAMES, emptySet())
                    .orEmpty()
                    .toSet()
            hiddenKeys = stored
            loaded = true
        }
    }

    private fun update(
        context: Context,
        transform: (Set<String>) -> Set<String>,
    ) {
        synchronized(preferencesLock) {
            ensureLoaded(context)
            val updated = transform(hiddenKeys)
            hiddenKeys = updated
            context
                .getSharedPreferences(HIDDEN_PREFERENCES_NAME, Context.MODE_PRIVATE)
                .edit()
                .putStringSet(KEY_HIDDEN_GAMES, updated)
                .apply()
        }
    }
}

/**
 * Pill tab bar under the title: "Games", plus "Originals (N)" and/or "Hidden (N)" only when non-empty.
 */
@Composable
internal fun MainActivity.HomeTabSwitch(
    originals: Int,
    hidden: Int,
    selected: HomeTab,
    onChoose: (HomeTab) -> Unit,
) {
    val tabs =
        buildList {
            add(HomeTab.Games to "Games")
            if (originals > 0) add(HomeTab.Originals to "Originals ($originals)")
            if (hidden > 0) add(HomeTab.Hidden to "Hidden ($hidden)")
        }
    Row(
        Modifier
            .padding(start = 12.dp, end = 12.dp, bottom = 12.dp)
            .fillMaxWidth()
            .height(40.dp)
            .clip(CircleShape)
            .background(CardColor)
            .padding(3.dp),
    ) {
        tabs.forEach { (tab, label) ->
            val chosen = tab == selected
            Box(
                Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .clip(CircleShape)
                    .background(if (chosen) Accent else Color.Transparent)
                    .clickable { onChoose(tab) }
                    .padding(horizontal = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    label,
                    color = if (chosen) Color.White else Muted,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** Two-column grid of hidden games, each with a direct Show button to restore it to Game Bridge. */
@Composable
internal fun MainActivity.HiddenGamesGrid(hidden: List<Game>) {
    LazyVerticalGrid(
        columns = GridCells.Fixed(2),
        contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        items(hidden, key = { it.file?.path ?: it.packageName }) { game ->
            HiddenCard(game) {
                HiddenGames.unhide(this@HiddenGamesGrid, game)
                Toast
                    .makeText(
                        this@HiddenGamesGrid,
                        "Showing ${game.label} in Game Bridge.",
                        Toast.LENGTH_SHORT,
                    ).show()
            }
        }
    }
}

/**
 * A game card shown under the Hidden tab, matching GameCard geometry with a direct Show button
 * and a long-press menu to bring the game back into Game Bridge.
 */
@Composable
internal fun MainActivity.HiddenCard(
    game: Game,
    onShow: () -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val subtitle =
        when (game.action) {
            Action.PlayIphone, Action.UnpackIphone -> "iPhone game"
            else -> game.place
        }
    Box {
        Column(
            Modifier
                .clip(RoundedCornerShape(16.dp))
                .background(CardColor)
                .combinedClickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = {},
                    onLongClick = { menu = true },
                ).padding(14.dp)
                .fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            CardTop(game)
            Text(
                subtitle,
                color = Muted,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
            Spacer(Modifier.height(10.dp))
            Box(Modifier.fillMaxWidth().height(36.dp), contentAlignment = Alignment.Center) {
                OutlinedButton(
                    onClick = onShow,
                    border = SheetOutline,
                    contentPadding = PaddingValues(0.dp),
                    modifier = Modifier.fillMaxSize(),
                ) {
                    Text("Show", color = AccentText, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                }
            }
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, containerColor = Track) {
            MenuItem("Show in Game Bridge") {
                menu = false
                onShow()
            }
        }
    }
}
