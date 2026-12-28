// One connection to a Bluetooth LE device, as CoreBluetooth has it.
//
// Used by IosBluetooth.kt. Android carries out one GATT operation at a time, while an iPhone takes several at
// once, so they wait here in line.
//
// Main parts: connecting, the line of operations, the table, reading and writing, and Android's answers.

package dev.braxten.gamebridge

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.content.Context
import android.os.Handler
import java.util.UUID

/** The descriptor a device is told notifications are wanted with. */
internal val NOTIFICATION_SETTINGS: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")

/** The largest ATT error; anything above is Android's own and told as "unlikely error". */
private const val LAST_ATT_ERROR = 0x11
private const val UNLIKELY_ERROR = 14

/** `CBError` codes. */
private const val CONNECTION_TIMEOUT = 6
private const val PERIPHERAL_DISCONNECTED = 7

private const val LARGEST_PACKET = 517

private fun attError(status: Int) = if (status in 0..LAST_ATT_ERROR) status else UNLIKELY_ERROR

@SuppressLint("MissingPermission")
internal class IosBluetoothDevice(
    private val context: Context,
    private val handler: Handler,
    private val device: BluetoothDevice,
    private val tell: (String, List<String>, ByteArray?) -> Unit,
) {
    private val address: String = device.address
    private var gatt: BluetoothGatt? = null
    private var connected = false

    /** The table's services, characteristics and descriptors; the game knows each by its place plus one. */
    private val attributes = mutableListOf<Any>()

    /** Operations not yet started; each says whether it started one Android will answer. */
    private val line = ArrayDeque<() -> Boolean>()
    private var busy = false

    /** The operation Android is to answer: its kind and what it is on. */
    private var expected: Pair<String, Any?>? = null

    /** Whether notifications were asked on or off, by characteristic, until Android answers. */
    private val switching = mutableMapOf<BluetoothGattCharacteristic, Boolean>()

    private fun say(
        event: String,
        vararg words: String,
        bytes: ByteArray? = null,
    ) = tell(event, listOf(address, *words), bytes)

    fun connect() {
        if (gatt != null) return
        open(false)
    }

    /** An iPhone waits for a device for as long as it takes, which Android's "auto connect" does. */
    private fun open(wait: Boolean) {
        gatt =
            device.connectGatt(
                context,
                wait,
                callback,
                BluetoothDevice.TRANSPORT_LE,
                BluetoothDevice.PHY_LE_1M_MASK,
                handler,
            )
        if (gatt == null) say("failed", CONNECTION_TIMEOUT.toString())
    }

    fun disconnect() {
        if (gatt == null) return
        close()
        say("disconnected", "0")
    }

    fun close() {
        gatt?.disconnect()
        gatt?.close()
        forget()
    }

    private fun forget() {
        gatt = null
        connected = false
        attributes.clear()
        line.clear()
        switching.clear()
        expected = null
        busy = false
    }

    /** Starts an operation whose answer is then the one waited for. */
    private fun expect(
        kind: String,
        attribute: Any?,
        start: () -> Boolean,
    ): Boolean {
        expected = kind to attribute
        val started = start()
        if (!started) expected = null
        return started
    }

    /**
     * Whether this answer is of the connection there is now and of the operation waited for: a late one, of a
     * connection closed since, neither moves the line on nor is told.
     */
    private fun answers(
        from: BluetoothGatt,
        kind: String,
        attribute: Any?,
    ): Boolean {
        if (from !== gatt || expected != kind to attribute) return false
        expected = null
        return true
    }

    private fun queue(operation: () -> Boolean) {
        line.addLast(operation)
        next()
    }

    private fun next() {
        while (!busy) {
            val operation = line.removeFirstOrNull() ?: return
            busy = operation()
        }
    }

    private fun done() {
        busy = false
        next()
    }

    fun discover(filter: String) {
        if (!connected) return
        if (attributes.isNotEmpty()) {
            table(filter)
            return
        }
        queue {
            asked = filter
            expect("discover", null) { gatt?.discoverServices() == true }
        }
    }

    private var asked = ""

    /** Rows of kind, number, identifier and properties (for a service: whether it is a primary one). */
    private fun table(filter: String) {
        val rows =
            attributes.mapIndexed { place, attribute ->
                val number = (place + 1).toString()
                val columns =
                    when (attribute) {
                        is BluetoothGattService -> {
                            val primary = attribute.type == BluetoothGattService.SERVICE_TYPE_PRIMARY
                            listOf("s", number, attribute.uuid.toString(), if (primary) "1" else "0")
                        }

                        is BluetoothGattCharacteristic -> {
                            listOf("c", number, attribute.uuid.toString(), attribute.properties.toString())
                        }

                        else -> {
                            listOf("d", number, (attribute as BluetoothGattDescriptor).uuid.toString())
                        }
                    }
                columns.joinToString(BLUETOOTH_COLUMN)
            }
        say("services", rows.joinToString(BLUETOOTH_RECORD), filter)
    }

    fun use(
        command: String,
        number: Int,
        option: String,
        bytes: ByteArray?,
    ) {
        if (!connected) return
        val attribute = attributes.getOrNull(number - 1) ?: return
        when {
            command == "read" && attribute is BluetoothGattCharacteristic -> {
                queue {
                    expect("read", attribute) { gatt?.readCharacteristic(attribute) == true } ||
                        refused("value", number)
                }
            }

            command == "readdesc" && attribute is BluetoothGattDescriptor -> {
                queue {
                    expect("readdesc", attribute) { gatt?.readDescriptor(attribute) == true } ||
                        refused("descvalue", number)
                }
            }

            command == "write" && attribute is BluetoothGattCharacteristic -> {
                write(attribute, number, option == "1", bytes ?: ByteArray(0))
            }

            command == "writedesc" && attribute is BluetoothGattDescriptor -> {
                queue {
                    expect("writedesc", attribute) {
                        gatt?.writeDescriptor(attribute, bytes ?: ByteArray(0)) == BluetoothStatusCodes.SUCCESS
                    } || refused("descwritten", number)
                }
            }

            command == "notify" && attribute is BluetoothGattCharacteristic -> {
                notify(attribute, number, option == "1")
            }
        }
    }

    /** Android would not start an operation: the game hears an error, and the line goes on. */
    private fun refused(
        event: String,
        number: Int,
    ): Boolean {
        say(event, number.toString(), UNLIKELY_ERROR.toString())
        return false
    }

    private fun write(
        characteristic: BluetoothGattCharacteristic,
        number: Int,
        unanswered: Boolean,
        value: ByteArray,
    ) {
        val kind =
            if (unanswered) {
                BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
            } else {
                BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT
            }
        queue {
            expect("write", characteristic) {
                gatt?.writeCharacteristic(characteristic, value, kind) == BluetoothStatusCodes.SUCCESS
            } || (!unanswered && refused("written", number))
        }
    }

    private fun notify(
        characteristic: BluetoothGattCharacteristic,
        number: Int,
        on: Boolean,
    ) {
        queue {
            val gatt = gatt
            val settings = characteristic.getDescriptor(NOTIFICATION_SETTINGS)
            val indicates = characteristic.properties and BluetoothGattCharacteristic.PROPERTY_INDICATE != 0
            val notifies = characteristic.properties and BluetoothGattCharacteristic.PROPERTY_NOTIFY != 0
            val value =
                when {
                    !on -> BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE
                    indicates && !notifies -> BluetoothGattDescriptor.ENABLE_INDICATION_VALUE
                    else -> BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                }
            if (gatt == null || !gatt.setCharacteristicNotification(characteristic, on)) {
                refused("notifying", number)
            } else if (settings == null) {
                say("notifying", number.toString(), "0", if (on) "1" else "0")
                false
            } else {
                switching[characteristic] = on
                expect("writedesc", settings) {
                    gatt.writeDescriptor(settings, value) == BluetoothStatusCodes.SUCCESS
                } || refused("notifying", number)
            }
        }
    }

    fun strength() {
        if (connected) queue { expect("rssi", null) { gatt?.readRemoteRssi() == true } }
    }

    private fun numberOf(attribute: Any): String = (attributes.indexOfFirst { it === attribute } + 1).toString()

    /** The connection is ready once the packet size is known, as an iPhone settles it by itself. */
    private fun ready(packet: Int) {
        if (connected) return
        connected = true
        say("mtu", packet.toString())
        say("connected", "0")
    }

    private val callback =
        object : BluetoothGattCallback() {
            override fun onConnectionStateChange(
                gatt: BluetoothGatt,
                status: Int,
                newState: Int,
            ) {
                if (gatt !== this@IosBluetoothDevice.gatt) return
                if (newState == BluetoothProfile.STATE_CONNECTED) {
                    if (!gatt.requestMtu(LARGEST_PACKET)) ready(23)
                } else if (newState == BluetoothProfile.STATE_DISCONNECTED) {
                    val was = connected
                    gatt.close()
                    forget()
                    if (was) {
                        val timedOut = status == BluetoothGatt.GATT_CONNECTION_TIMEOUT
                        val code = if (timedOut) CONNECTION_TIMEOUT else PERIPHERAL_DISCONNECTED
                        say("disconnected", code.toString())
                    } else {
                        // Not reached yet: go on waiting for it.
                        open(true)
                    }
                }
            }

            override fun onMtuChanged(
                gatt: BluetoothGatt,
                mtu: Int,
                status: Int,
            ) {
                if (gatt !== this@IosBluetoothDevice.gatt) return
                if (connected) say("mtu", mtu.toString()) else ready(mtu)
            }

            override fun onServicesDiscovered(
                gatt: BluetoothGatt,
                status: Int,
            ) {
                if (!answers(gatt, "discover", null)) return
                attributes.clear()
                for (service in gatt.services) {
                    attributes.add(service)
                    for (characteristic in service.characteristics) {
                        attributes.add(characteristic)
                        attributes.addAll(characteristic.descriptors)
                    }
                }
                table(asked)
                done()
            }

            override fun onCharacteristicRead(
                gatt: BluetoothGatt,
                characteristic: BluetoothGattCharacteristic,
                value: ByteArray,
                status: Int,
            ) {
                if (!answers(gatt, "read", characteristic)) return
                say("value", numberOf(characteristic), attError(status).toString(), bytes = value)
                done()
            }

            override fun onCharacteristicChanged(
                gatt: BluetoothGatt,
                characteristic: BluetoothGattCharacteristic,
                value: ByteArray,
            ) {
                if (gatt !== this@IosBluetoothDevice.gatt) return
                say("value", numberOf(characteristic), "0", bytes = value)
            }

            override fun onCharacteristicWrite(
                gatt: BluetoothGatt,
                characteristic: BluetoothGattCharacteristic,
                status: Int,
            ) {
                if (!answers(gatt, "write", characteristic)) return
                if (characteristic.writeType != BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE) {
                    say("written", numberOf(characteristic), attError(status).toString())
                }
                done()
            }

            override fun onDescriptorRead(
                gatt: BluetoothGatt,
                descriptor: BluetoothGattDescriptor,
                status: Int,
                value: ByteArray,
            ) {
                if (!answers(gatt, "readdesc", descriptor)) return
                say("descvalue", numberOf(descriptor), attError(status).toString(), bytes = value)
                done()
            }

            override fun onDescriptorWrite(
                gatt: BluetoothGatt,
                descriptor: BluetoothGattDescriptor,
                status: Int,
            ) {
                if (!answers(gatt, "writedesc", descriptor)) return
                val on = switching.remove(descriptor.characteristic)
                if (on != null && descriptor.uuid == NOTIFICATION_SETTINGS) {
                    val number = numberOf(descriptor.characteristic)
                    say("notifying", number, attError(status).toString(), if (on) "1" else "0")
                } else {
                    say("descwritten", numberOf(descriptor), attError(status).toString())
                }
                done()
            }

            override fun onReadRemoteRssi(
                gatt: BluetoothGatt,
                rssi: Int,
                status: Int,
            ) {
                if (!answers(gatt, "rssi", null)) return
                say("rssi", rssi.toString(), attError(status).toString())
                done()
            }
        }
}
