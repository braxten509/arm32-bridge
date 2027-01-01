// Finding players on the same Wi-Fi network for an iPhone game's Multipeer Connectivity.
//
// Used by IosPhoneServices.kt, as the phone service "nearby". The game's side is
// ios/src/apple/services/multipeer, which makes the connections itself; this only announces and finds
// them with Android's network service discovery. Nothing goes past the local network.
//
// Main parts: commands, announcing, finding, and reading what was found.

package dev.braxten.gamebridge

import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import java.net.Inet4Address

/** What a discovery info key is announced under, apart from our own two. */
private const val INFO = "i."

internal class IosNearby(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "nearby"

    private val manager = screen.appContext.getSystemService(NsdManager::class.java)
    private val announced = mutableMapOf<String, NsdManager.RegistrationListener>()
    private val searches = mutableMapOf<String, NsdManager.DiscoveryListener>()

    /** Android looks one found service up at a time. */
    private val waiting = ArrayDeque<Pair<String, NsdServiceInfo>>()
    private var looking = false

    private fun tell(
        event: String,
        vararg words: String,
    ) = screen.news(name, 0, event, words.toList())

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        val id = words.getOrElse(0) { return }
        when (command) {
            "advertise" -> advertise(id, words)
            "unadvertise" -> announced.remove(id)?.let { manager.unregisterService(it) }
            "browse" -> browse(id, words.getOrElse(1) { "" })
            "unbrowse" -> searches.remove(id)?.let { manager.stopServiceDiscovery(it) }
        }
    }

    private fun kind(type: String) = "_$type._tcp"

    /** Words: number, service type, port, the peer's identifier and name, then key and value in turn. */
    private fun advertise(
        id: String,
        words: List<String>,
    ) {
        announced.remove(id)?.let { manager.unregisterService(it) }
        val word = { place: Int -> words.getOrElse(place) { "" } }
        val service = NsdServiceInfo()
        service.serviceName = word(3)
        service.serviceType = kind(word(1))
        service.port = word(2).toIntOrNull() ?: return
        service.setAttribute("name", word(4))
        words.drop(5).chunked(2).filter { it.size == 2 }.forEach {
            runCatching { service.setAttribute(INFO + it[0], it[1]) }
        }
        val listener =
            object : NsdManager.RegistrationListener {
                override fun onRegistrationFailed(
                    info: NsdServiceInfo,
                    error: Int,
                ) = tell("failed", id)

                override fun onUnregistrationFailed(
                    info: NsdServiceInfo,
                    error: Int,
                ) = Unit

                override fun onServiceRegistered(info: NsdServiceInfo) = Unit

                override fun onServiceUnregistered(info: NsdServiceInfo) = Unit
            }
        announced[id] = listener
        manager.registerService(service, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    private fun browse(
        id: String,
        type: String,
    ) {
        searches.remove(id)?.let { manager.stopServiceDiscovery(it) }
        val listener =
            object : NsdManager.DiscoveryListener {
                override fun onStartDiscoveryFailed(
                    serviceType: String,
                    error: Int,
                ) = tell("failed", id)

                override fun onStopDiscoveryFailed(
                    serviceType: String,
                    error: Int,
                ) = Unit

                override fun onDiscoveryStarted(serviceType: String) = Unit

                override fun onDiscoveryStopped(serviceType: String) = Unit

                override fun onServiceFound(service: NsdServiceInfo) = look(id, service)

                override fun onServiceLost(service: NsdServiceInfo) = tell("lost", id, service.serviceName)
            }
        searches[id] = listener
        manager.discoverServices(kind(type), NsdManager.PROTOCOL_DNS_SD, listener)
    }

    @Synchronized
    private fun look(
        id: String,
        service: NsdServiceInfo,
    ) {
        waiting.addLast(id to service)
        lookNext()
    }

    // The older call, which is there on every Android the app runs on.
    @Suppress("DEPRECATION")
    @Synchronized
    private fun lookNext() {
        if (looking) return
        val (id, service) = waiting.removeFirstOrNull() ?: return
        looking = true
        manager.resolveService(
            service,
            object : NsdManager.ResolveListener {
                override fun onResolveFailed(
                    info: NsdServiceInfo,
                    error: Int,
                ) = looked()

                override fun onServiceResolved(info: NsdServiceInfo) {
                    report(id, info)
                    looked()
                }
            },
        )
    }

    @Synchronized
    private fun looked() {
        looking = false
        lookNext()
    }

    /** Words: number, identifier, name, address, port, then key and value in turn. */
    @Suppress("DEPRECATION")
    private fun report(
        id: String,
        info: NsdServiceInfo,
    ) {
        val host = info.host ?: return
        if (host !is Inet4Address) return
        val text = { key: String -> info.attributes[key]?.toString(Charsets.UTF_8).orEmpty() }
        val words =
            mutableListOf(id, info.serviceName, text("name"), host.hostAddress.orEmpty(), info.port.toString())
        info.attributes.keys.filter { it.startsWith(INFO) }.forEach {
            words.add(it.removePrefix(INFO))
            words.add(text(it))
        }
        screen.news(name, 0, "found", words)
    }

    override fun stop() {
        announced.values.forEach { runCatching { manager.unregisterService(it) } }
        searches.values.forEach { runCatching { manager.stopServiceDiscovery(it) } }
        announced.clear()
        searches.clear()
        waiting.clear()
    }
}
