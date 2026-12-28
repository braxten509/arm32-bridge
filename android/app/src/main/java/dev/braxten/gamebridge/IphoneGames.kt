// Opening unpacked iPhone games: from their card, from their own icons, and under their own names.
// Used by GameDialogs.kt, MainScreen.kt, GameApks.kt, IosGameActivity.kt and OpenIphoneGame.kt.
// Uses Android's shortcut manager, OpenIphoneGame.kt (checks a game may open), IosPlaces.kt and IosGameActivity.kt.
// Main parts: customName and rename, intent (the game screen), play, and updateShortcuts (home screen icons).

package dev.braxten.gamebridge

import android.content.Context
import android.content.Intent
import android.content.pm.ShortcutInfo
import android.content.pm.ShortcutManager
import android.graphics.drawable.Icon

/** Opening unpacked iPhone games: from their card, and from their own icons. */
object IphoneGames {
    private const val NAMES = "iphone-names"

    /** The name the user gave a game (by its CFBundleIdentifier), or null for the game's own. */
    fun customName(
        context: Context,
        id: String,
    ): String? =
        context.getSharedPreferences(NAMES, Context.MODE_PRIVATE).getString(id, null)?.takeIf { it.isNotBlank() }

    /** Renames a game; a blank name goes back to the game's own. */
    fun rename(
        context: Context,
        id: String,
        name: String,
    ) {
        val names = context.getSharedPreferences(NAMES, Context.MODE_PRIVATE).edit()
        if (name.isBlank()) names.remove(id) else names.putString(id, name.trim())
        names.commit()
    }

    /** Opening `game` through OpenIphoneGame, which asks first if Game Bridge didn't set it up or it changed. */
    private fun opening(
        context: Context,
        game: Game,
    ): Intent =
        Intent(Intent.ACTION_MAIN)
            .setClass(context, OpenIphoneGame::class.java)
            .putExtra("app", game.file!!.path)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    /** The game screen of one place for an iPhone game folder, which OpenIphoneGame has checked. */
    fun intent(
        context: Context,
        folder: java.io.File,
        screen: Class<out IosGameActivity>,
    ): Intent =
        Intent(Intent.ACTION_MAIN)
            .setClass(context, screen)
            .putExtra("app", folder.path)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    fun play(
        context: Context,
        game: Game,
    ) {
        val folder = game.file ?: return
        // The user chose this game: OpenIphoneGame trusts it if it is new (it still asks if its program changed).
        TrustedGames.choose(folder)
        context.startActivity(opening(context, game))
        publish(context, game)
    }

    private fun shortcut(
        context: Context,
        game: Game,
    ): ShortcutInfo {
        val icon = game.icon?.let(Icon::createWithBitmap) ?: Icon.createWithResource(context, R.mipmap.ic_launcher)
        return ShortcutInfo
            .Builder(context, "iphone:${game.packageName}")
            .setShortLabel(game.label)
            .setIcon(icon)
            .setIntent(opening(context, game))
            .build()
    }

    /** Shortcuts already made (pinned or in the icon menu) get the game's folder as it is now, after a move. */
    fun updateShortcuts(
        context: Context,
        games: List<Game>,
    ) {
        val shortcuts = context.getSystemService(ShortcutManager::class.java) ?: return
        val iphone = games.filter { it.action == Action.PlayIphone && it.file != null }
        if (iphone.isNotEmpty()) runCatching { shortcuts.updateShortcuts(iphone.map { shortcut(context, it) }) }
    }

    /** The game shows in Game Bridge's own icon menu (press and hold it), most recent first. */
    private fun publish(
        context: Context,
        game: Game,
    ) {
        val shortcuts = context.getSystemService(ShortcutManager::class.java) ?: return
        runCatching { shortcuts.pushDynamicShortcut(shortcut(context, game)) }
    }
}
