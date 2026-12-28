// What another process of Game Bridge tells the game of one place: end politely, or a notification's time or button.
//
// Used by IosPlaces.kt (the END message) and IosNotificationAlarms.kt (notifications of a game in another place).
// Declared once for each place in AndroidManifest.xml, never exported, so it runs in that place's process even
// when Android has set that process aside.
//
// Main parts: IosPlaceNews and one subclass for each further place, which only names its process.

package dev.braxten.gamebridge

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** Messages for the game of the first place (":ios"). */
open class IosPlaceNews : BroadcastReceiver() {
    companion object {
        const val END = "dev.braxten.gamebridge.END_IPHONE_GAME"
    }

    override fun onReceive(
        context: Context,
        intent: Intent,
    ) {
        if (intent.action == END) {
            IosGameActivity.endForRoom()
        } else {
            IosNotificationAlarms.handle(context.applicationContext, intent)
        }
    }
}

/** For the second place. */
class IosPlaceNews1 : IosPlaceNews()

/** For the third place. */
class IosPlaceNews2 : IosPlaceNews()

/** For the fourth place. */
class IosPlaceNews3 : IosPlaceNews()
