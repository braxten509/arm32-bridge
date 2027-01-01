// The phone's Bluetooth LE for an iPhone game: scanning and connecting to devices.
//
// Used by IosPhoneServices.kt, as the phone service "bluetooth". The game's side is
// ios/src/apple/services/core_bluetooth. Uses IosBluetoothDevice.kt for one connection and
// IosBluetoothServer.kt for advertising and serving. Everything here runs on the main thread.
//
// Main parts: the state, commands, scanning, and what a scan found.

package dev.braxten.gamebridge

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import java.util.UUID

/** Between the columns of a row, and between rows. */
internal const val BLUETOOTH_COLUMN = "\u001d"
internal const val BLUETOOTH_RECORD = "\u001e"

internal fun ByteArray.toHex(): String = joinToString("") { "%02x".format(it.toInt() and 0xff) }

internal fun String.fromHex(): ByteArray = ByteArray(length / 2) { substring(it * 2, it * 2 + 2).toInt(16).toByte() }

internal fun uuidOf(text: String): UUID? = runCatching { UUID.fromString(text) }.getOrNull()

private fun UUID.text(): String = toString().uppercase()

private fun List<ParcelUuid>?.joined(): String = orEmpty().joinToString(",") { it.uuid.text() }

// The host asks for the permissions before any command comes, and each use is caught if one was taken back.
@SuppressLint("MissingPermission")
internal class IosBluetooth(
    private val screen: PhoneScreen,
) : PhoneService {
    override val name = "bluetooth"

    // Its state, and stopping what was started.
    override val open = setOf("state", "stopscan", "disconnect", "stopadvertise", "removeservice")

    override val permissions =
        listOf(
            Manifest.permission.BLUETOOTH_SCAN,
            Manifest.permission.BLUETOOTH_CONNECT,
            Manifest.permission.BLUETOOTH_ADVERTISE,
        )

    private val context get() = screen.appContext
    private val handler = Handler(Looper.getMainLooper())
    private val devices = mutableMapOf<String, IosBluetoothDevice>()
    private var server: IosBluetoothServer? = null
    private var watching = false

    private val adapter: BluetoothAdapter?
        get() = context.getSystemService(BluetoothManager::class.java)?.adapter

    private fun tell(
        event: String,
        words: List<String> = emptyList(),
        bytes: ByteArray? = null,
    ) = screen.news(name, 0, event, words, bytes)

    private val switched =
        object : BroadcastReceiver() {
            override fun onReceive(
                context: Context,
                intent: Intent,
            ) {
                val state = intent.getIntExtra(BluetoothAdapter.EXTRA_STATE, BluetoothAdapter.ERROR)
                if (state != BluetoothAdapter.STATE_ON && state != BluetoothAdapter.STATE_OFF) return
                if (state == BluetoothAdapter.STATE_OFF) drop()
                tell("state")
            }
        }

    private val found =
        object : ScanCallback() {
            override fun onScanResult(
                callbackType: Int,
                result: ScanResult,
            ) = report(result)

            override fun onBatchScanResults(results: List<ScanResult>) = results.forEach(::report)
        }

    @Synchronized
    private fun watch() {
        if (watching) return
        val filter = IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED)
        context.registerReceiver(switched, filter, null, handler, Context.RECEIVER_NOT_EXPORTED)
        watching = true
    }

    override fun now(
        command: String,
        words: List<String>,
    ): String? {
        if (command != "state") return null
        val adapter = adapter
        if (adapter == null || !context.packageManager.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE)) {
            return "unsupported"
        }
        watch()
        return if (adapter.isEnabled) "on" else "off"
    }

    override fun command(
        request: Long,
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        val word = { place: Int -> words.getOrElse(place) { "" } }
        try {
            when (command) {
                "scan" -> {
                    scan(word(0))
                }

                "stopscan" -> {
                    adapter?.bluetoothLeScanner?.stopScan(found)
                }

                "connect" -> {
                    device(word(0))?.connect()
                }

                "disconnect" -> {
                    devices[word(0)]?.disconnect()
                }

                "discover" -> {
                    devices[word(0)]?.discover(word(1))
                }

                "read", "readdesc", "write", "writedesc", "notify" -> {
                    devices[word(0)]?.use(command, word(1).toIntOrNull() ?: 0, word(2), bytes)
                }

                "rssi" -> {
                    devices[word(0)]?.strength()
                }

                "addservice", "removeservice", "advertise", "stopadvertise", "update", "respond" -> {
                    serving()?.command(command, words, bytes)
                }
            }
        } catch (_: SecurityException) {
            // Taken back in Android's settings while the game ran.
            tell("state")
        } catch (_: IllegalStateException) {
            // Bluetooth went off under the command.
            tell("state")
        }
    }

    private fun device(address: String): IosBluetoothDevice? {
        devices[address]?.let { return it }
        if (!BluetoothAdapter.checkBluetoothAddress(address)) return null
        val remote = adapter?.getRemoteDevice(address) ?: return null
        return IosBluetoothDevice(context, handler, remote, ::tell).also { devices[address] = it }
    }

    private fun serving(): IosBluetoothServer? {
        server?.let { return it }
        return IosBluetoothServer(context, handler, ::tell).also { server = it }
    }

    private fun scan(services: String) {
        val scanner = adapter?.bluetoothLeScanner ?: return
        val filters =
            services.split(",").mapNotNull(::uuidOf).map {
                ScanFilter.Builder().setServiceUuid(ParcelUuid(it)).build()
            }
        val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY).build()
        scanner.stopScan(found)
        scanner.startScan(filters, settings, found)
    }

    /**
     * Words: address, local name, strength, sending power, connectable, services, maker's data, service data
     * and wanted services.
     */
    private fun report(result: ScanResult) {
        val record = result.scanRecord
        val maker = record?.manufacturerSpecificData
        // As an iPhone gives it: the maker's number, low byte first, and then its bytes.
        val made =
            if (maker == null || maker.size() == 0) {
                ""
            } else {
                val number = maker.keyAt(0)
                byteArrayOf(number.toByte(), (number shr 8).toByte()).toHex() + maker.valueAt(0).toHex()
            }
        val data =
            record
                ?.serviceData
                .orEmpty()
                .entries
                .joinToString(";") { "${it.key.uuid.text()}=${it.value.toHex()}" }
        val power = record?.txPowerLevel ?: Int.MIN_VALUE
        tell(
            "found",
            listOf(
                result.device.address,
                record?.deviceName.orEmpty(),
                result.rssi.toString(),
                if (power == Int.MIN_VALUE) "" else power.toString(),
                if (result.isConnectable) "1" else "0",
                record?.serviceUuids.joined(),
                made,
                data,
                record?.serviceSolicitationUuids.joined(),
            ),
        )
    }

    private fun drop() {
        devices.values.forEach { it.close() }
        devices.clear()
        server?.close()
        server = null
    }

    override fun stop() {
        try {
            adapter?.bluetoothLeScanner?.stopScan(found)
            drop()
        } catch (_: SecurityException) {
            devices.clear()
        } catch (_: IllegalStateException) {
            devices.clear()
        }
        if (watching) context.unregisterReceiver(switched)
        watching = false
    }
}
