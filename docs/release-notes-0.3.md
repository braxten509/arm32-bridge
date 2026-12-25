> [!NOTE]
> Made with AI (Anthropic's Claude), directed and tested on a Pixel 10 (Android 17) by Braxten Chenay. Most games have never been tried, and iPhone games are very early and experimental; see the README's warning.

**What's new in 0.3**

- **iPhone games (experimental).** Put an iPhone game's `.ipa` (or an unpacked `.app` folder) in your folders and Game Bridge unpacks it into `Game Bridge/iPhone` and plays it. 64-bit iPhone games run directly; older 32-bit ones run on the same translator as 32-bit Android games. Games written in Swift can run too, with Swift's open libraries. Each iPhone game can get its own home-screen app with its own name and icon, and you can rename it. Games worked on so far include Infinity Blade, SpellCraft, Dungeon Plunder, Crowntakers, TownCraft and Monster Life; many others won't start yet.
- **Safer game opening.** Another app can no longer make Game Bridge run a game folder it didn't set up. Games you unpacked, made an app for, or played from their card open as before; anything else (or a game whose program file changed) asks **Open this game?** first.
- **Offline Play.** Games whose servers have shut down can be played offline: Game Bridge records what a game downloads while it is online, then plays it back. A finished recording switches to Offline Play by itself, unless you turn Record back on.
- **Backups.** Back up your games and saves to a folder you pick, by hand or automatically on Wi-Fi; only changed files are copied again. Restore several games at once, from the restore list.
- **64-bit Android games** get the frame-rate helper, which lifts their frame caps.
- **More old Android games work**, built for anything from Android 5 to Android 14.
- Smaller things: hide a game from the list (press and hold its card; it moves to **Hidden**), reset a game's progress from its card, per-game settings for iPhone games, a pop-up that explains why an app won't work, and **Move all** to gather game files into the `Game Bridge` folder.

**Updating from 0.2:** install `GameBridge-0.3.apk` over it. Your converted games and their saves stay.

Needs Android 12+ on a 64-bit ARM phone. No games are included; use copies of games you own.

Source: this repository (GPL-2.0-or-later). The built app is several programs with their own licenses: the ones that include Unicorn are shared under GPL-2.0, and the 64-bit iPhone engine, which includes Swift's open libraries, under GPL-3.0. The **Licenses** link in the app lists every part.
