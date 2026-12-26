// Tells an iPhone game which network the phone has, and when its offline setting changes.
//
// Used by IosGameActivity from the game's start. Uses Android's ConnectivityManager and watches the
// game's offline folder. Main parts, in order: the two watchers, `current`, and `start`.
package dev.braxten.gamebridge

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.FileObserver
import android.os.Handler
import android.os.Looper
import java.io.File

internal class IosNetwork(
    context: Context,
    vault: File,
    private val networkChanged: (Int) -> Unit,
    private val modeChanged: () -> Unit,
) {
    private val manager = context.getSystemService(ConnectivityManager::class.java)
    private val handler = Handler(Looper.getMainLooper())
    private val refresh = Runnable { networkChanged(current()) }
    private val reload = Runnable { modeChanged() }
    private val callback =
        object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(
                network: Network,
                capabilities: NetworkCapabilities,
            ) {
                handler.removeCallbacks(refresh)
                handler.post(refresh)
            }

            override fun onLost(network: Network) {
                handler.removeCallbacks(refresh)
                handler.post(refresh)
            }
        }

    private val settings =
        object : FileObserver(vault, CLOSE_WRITE or MOVED_TO) {
            override fun onEvent(
                event: Int,
                path: String?,
            ) {
                if (path == "config.json") {
                    handler.removeCallbacks(reload)
                    handler.post(reload)
                }
            }
        }

    fun current(): Int {
        val capabilities = manager?.getNetworkCapabilities(manager.activeNetwork) ?: return 0
        // Joined is enough, as on the iPhone; whether the internet really answers shows when it is asked.
        if (!capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) return 0
        return when {
            capabilities.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> 1
            capabilities.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> 2
            capabilities.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> 3
            else -> 4
        }
    }

    fun start() {
        manager?.registerDefaultNetworkCallback(callback)
        settings.startWatching()
        networkChanged(current())
    }
}
