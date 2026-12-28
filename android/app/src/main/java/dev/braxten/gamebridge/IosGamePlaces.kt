// The game screens of the further process places, each declared with its own process and task in the manifest.
//
// Used by IosPlaces.kt, which picks one of these or IosGameActivity (the first place) for a game. They do nothing
// of their own: all of the screen is IosGameActivity.
//
// Main parts: one class for each place after the first.

package dev.braxten.gamebridge

/** The game screen of the second place (":ios1"). */
class IosGameActivity1 : IosGameActivity()

/** The game screen of the third place (":ios2"). */
class IosGameActivity2 : IosGameActivity()

/** The game screen of the fourth place (":ios3"). */
class IosGameActivity3 : IosGameActivity()
