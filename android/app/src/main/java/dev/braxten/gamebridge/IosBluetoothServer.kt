// Advertising and serving for an iPhone game's CBPeripheralManager.
//
// Used by IosBluetooth.kt. Android's server answers on threads of its own; everything is passed to the main
// thread. The phone's name is not advertised: an iPhone game's own local name cannot be set here.
//
// Main parts: services, advertising, updates to subscribers, answers, and Android's requests.

package dev.braxten.gamebridge

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.content.Context
import android.os.Handler
import android.os.ParcelUuid

/** `CBAttributePermissions`, one bit each, and Android's for them. */
private val PERMISSIONS =
    listOf(
        1 to BluetoothGattCharacteristic.PERMISSION_READ,
        2 to BluetoothGattCharacteristic.PERMISSION_WRITE,
        4 to BluetoothGattCharacteristic.PERMISSION_READ_ENCRYPTED,
        8 to BluetoothGattCharacteristic.PERMISSION_WRITE_ENCRYPTED,
    )

/** `CBError` codes for advertising. */
private const val INVALID_PARAMETERS = 1
private const val ALREADY_ADVERTISING = 9

/** Stands for every subscriber, where a list of addresses would be. */
private const val EVERY_SUBSCRIBER = "*"

/** Reads and writes that may wait for the game's answer at one time. */
private const val MOST_ASKED = 64

/** One update on its way to every subscriber it is for. */
private class Update(
    val characteristic: BluetoothGattCharacteristic,
    val value: ByteArray,
    val targets: ArrayDeque<BluetoothDevice>,
)

/** A read or write another device waits to hear the answer of. */
private class Asked(
    val device: BluetoothDevice,
    val number: Int,
    val offset: Int,
    val answer: Boolean,
)

@SuppressLint("MissingPermission")
internal class IosBluetoothServer(
    private val context: Context,
    private val handler: Handler,
    private val tell: (String, List<String>, ByteArray?) -> Unit,
) {
    private val manager = context.getSystemService(BluetoothManager::class.java)
    private var server: BluetoothGattServer? = null

    /** The game's number of each characteristic. */
    private val numbers = mutableMapOf<BluetoothGattCharacteristic, String>()

    /** Values that never change, which the game is not asked for. */
    private val fixed = mutableMapOf<BluetoothGattCharacteristic, ByteArray>()

    /** Services waiting for Android to take the one before. */
    private val adding = ArrayDeque<BluetoothGattService>()
    private var addingNow = false

    private val subscribers = mutableMapOf<BluetoothGattCharacteristic, MutableSet<BluetoothDevice>>()
    private val packets = mutableMapOf<String, Int>()
    private val asked = mutableMapOf<Int, Asked>()
    private var askedCount = 0
    private val updates = ArrayDeque<Update>()
    private var sending = false

    fun command(
        command: String,
        words: List<String>,
        bytes: ByteArray?,
    ) {
        val word = { place: Int -> words.getOrElse(place) { "" } }
        when (command) {
            "addservice" -> add(word(0))
            "removeservice" -> uuidOf(word(0))?.let { server?.getService(it) }?.let { server?.removeService(it) }
            "advertise" -> advertise(word(0))
            "stopadvertise" -> manager.adapter.bluetoothLeAdvertiser?.stopAdvertising(advertised)
            "update" -> update(word(0), word(1), bytes ?: ByteArray(0))
            "respond" -> respond(word(0).toIntOrNull() ?: 0, word(1).toIntOrNull() ?: 0, bytes ?: ByteArray(0))
        }
    }

    fun close() {
        manager.adapter.bluetoothLeAdvertiser?.stopAdvertising(advertised)
        server?.close()
        server = null
        subscribers.clear()
        updates.clear()
        asked.clear()
        packets.clear()
        sending = false
        adding.clear()
        addingNow = false
    }

    /** Rows: `s` identifier and primary; `c` number, identifier, properties, permissions, value; `d`. */
    private fun add(table: String) {
        var service: BluetoothGattService? = null
        var characteristic: BluetoothGattCharacteristic? = null
        for (row in table.split(BLUETOOTH_RECORD)) {
            val columns = row.split(BLUETOOTH_COLUMN)
            val word = { place: Int -> columns.getOrElse(place) { "" } }
            when (word(0)) {
                "s" -> {
                    val kind =
                        if (word(2) == "0") {
                            BluetoothGattService.SERVICE_TYPE_SECONDARY
                        } else {
                            BluetoothGattService.SERVICE_TYPE_PRIMARY
                        }
                    service = BluetoothGattService(uuidOf(word(1)) ?: return, kind)
                }

                "c" -> {
                    val wanted = word(4).toIntOrNull() ?: 0
                    val permissions =
                        PERMISSIONS.filter { wanted and it.first != 0 }.fold(0) { all, pair -> all or pair.second }
                    val uuid = uuidOf(word(2)) ?: continue
                    val made = BluetoothGattCharacteristic(uuid, word(3).toIntOrNull() ?: 0, permissions)
                    numbers[made] = word(1)
                    if (word(5) != "-") fixed[made] = word(5).fromHex()
                    val subscribable =
                        BluetoothGattCharacteristic.PROPERTY_NOTIFY or BluetoothGattCharacteristic.PROPERTY_INDICATE
                    if (made.properties and subscribable != 0) {
                        made.addDescriptor(
                            BluetoothGattDescriptor(
                                NOTIFICATION_SETTINGS,
                                BluetoothGattDescriptor.PERMISSION_READ or BluetoothGattDescriptor.PERMISSION_WRITE,
                            ),
                        )
                    }
                    service?.addCharacteristic(made)
                    characteristic = made
                }

                "d" -> {
                    val uuid = uuidOf(word(1)) ?: continue
                    if (uuid == NOTIFICATION_SETTINGS) continue
                    val made = BluetoothGattDescriptor(uuid, BluetoothGattDescriptor.PERMISSION_READ)
                    described[made] = word(2).fromHex()
                    characteristic?.addDescriptor(made)
                }
            }
        }
        adding.addLast(service ?: return)
        addNext()
    }

    private val described = mutableMapOf<BluetoothGattDescriptor, ByteArray>()

    private fun open(): BluetoothGattServer? {
        server?.let { return it }
        server = manager.openGattServer(context, callback)
        return server
    }

    private fun addNext() {
        if (addingNow) return
        val service = adding.removeFirstOrNull() ?: return
        addingNow = true
        if (open()?.addService(service) != true) {
            addingNow = false
            tell("added", listOf(service.uuid.toString(), INVALID_PARAMETERS.toString()), null)
            addNext()
        }
    }

    private val advertised =
        object : AdvertiseCallback() {
            override fun onStartSuccess(settingsInEffect: AdvertiseSettings) = tell("advertising", listOf("0"), null)

            override fun onStartFailure(errorCode: Int) {
                val code =
                    if (errorCode == ADVERTISE_FAILED_ALREADY_STARTED) ALREADY_ADVERTISING else INVALID_PARAMETERS
                tell("advertising", listOf(code.toString()), null)
            }
        }

    private fun advertise(services: String) {
        val advertiser = manager.adapter.bluetoothLeAdvertiser
        if (advertiser == null) {
            tell("advertising", listOf(INVALID_PARAMETERS.toString()), null)
            return
        }
        // A server has to be open for others to connect to what is advertised.
        open()
        val settings =
            AdvertiseSettings
                .Builder()
                .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_BALANCED)
                .setConnectable(true)
                .build()
        // One long identifier fits in a packet; the others go into the answer to a scan.
        val uuids = services.split(",").mapNotNull(::uuidOf)
        val first = AdvertiseData.Builder()
        val rest = AdvertiseData.Builder()
        uuids.take(1).forEach { first.addServiceUuid(ParcelUuid(it)) }
        uuids.drop(1).forEach { rest.addServiceUuid(ParcelUuid(it)) }
        advertiser.startAdvertising(settings, first.build(), rest.build(), advertised)
    }

    private fun update(
        number: String,
        addresses: String,
        value: ByteArray,
    ) {
        val characteristic = numbers.entries.firstOrNull { it.value == number }?.key ?: return
        val wanted = addresses.split(",").filter { it.isNotEmpty() }
        val targets =
            subscribers[characteristic].orEmpty().filter { addresses == EVERY_SUBSCRIBER || it.address in wanted }
        updates.addLast(Update(characteristic, value, ArrayDeque(targets)))
        send()
    }

    /** Android sends one notification at a time; the game hears "sent" once for each update. */
    private fun send() {
        while (!sending) {
            val update = updates.firstOrNull() ?: return
            val device = update.targets.removeFirstOrNull()
            if (device == null) {
                updates.removeFirst()
                tell("sent", emptyList(), null)
                continue
            }
            val indicate = update.characteristic.properties and BluetoothGattCharacteristic.PROPERTY_NOTIFY == 0
            sending =
                server?.notifyCharacteristicChanged(device, update.characteristic, indicate, update.value) ==
                BluetoothStatusCodes.SUCCESS
        }
    }

    private fun respond(
        number: Int,
        result: Int,
        value: ByteArray,
    ) {
        val request = asked.remove(number) ?: return
        server?.sendResponse(request.device, request.number, result, request.offset, value)
    }

    private fun ask(
        event: String,
        request: Asked,
        characteristic: BluetoothGattCharacteristic,
        value: ByteArray?,
    ) {
        val number = numbers[characteristic] ?: return
        // Only what Android waits for is kept; a write without response has number 0, which answers nothing.
        var waiting = 0
        if (request.answer) {
            if (asked.size >= MOST_ASKED) {
                server?.sendResponse(request.device, request.number, BluetoothGatt.GATT_FAILURE, request.offset, null)
                return
            }
            askedCount += 1
            waiting = askedCount
            asked[waiting] = request
        }
        tell(event, listOf(request.device.address, waiting.toString(), number, request.offset.toString()), value)
    }

    private fun answer(
        device: BluetoothDevice,
        request: Int,
        offset: Int,
        value: ByteArray,
    ) {
        val rest = if (offset < value.size) value.copyOfRange(offset, value.size) else ByteArray(0)
        server?.sendResponse(device, request, BluetoothGatt.GATT_SUCCESS, offset, rest)
    }

    private fun subscription(
        event: String,
        device: BluetoothDevice,
        characteristic: BluetoothGattCharacteristic,
    ) {
        val number = numbers[characteristic] ?: return
        val packet = packets[device.address] ?: 23
        tell(event, listOf(device.address, number, packet.toString()), null)
    }

    private val callback =
        object : BluetoothGattServerCallback() {
            override fun onServiceAdded(
                status: Int,
                service: BluetoothGattService,
            ) {
                handler.post {
                    addingNow = false
                    val code = if (status == BluetoothGatt.GATT_SUCCESS) 0 else INVALID_PARAMETERS
                    tell("added", listOf(service.uuid.toString(), code.toString()), null)
                    addNext()
                }
            }

            override fun onConnectionStateChange(
                device: BluetoothDevice,
                status: Int,
                newState: Int,
            ) {
                if (newState != BluetoothProfile.STATE_DISCONNECTED) return
                handler.post {
                    for ((characteristic, devices) in subscribers) {
                        if (devices.remove(device)) subscription("unsubscribed", device, characteristic)
                    }
                    updates.forEach { it.targets.remove(device) }
                    // Nothing can be answered to a device that is gone.
                    asked.values.removeAll { it.device == device }
                    packets.remove(device.address)
                    sending = false
                    send()
                }
            }

            override fun onMtuChanged(
                device: BluetoothDevice,
                mtu: Int,
            ) {
                handler.post { packets[device.address] = mtu }
            }

            override fun onNotificationSent(
                device: BluetoothDevice,
                status: Int,
            ) {
                handler.post {
                    sending = false
                    send()
                }
            }

            override fun onCharacteristicReadRequest(
                device: BluetoothDevice,
                requestId: Int,
                offset: Int,
                characteristic: BluetoothGattCharacteristic,
            ) {
                handler.post {
                    val value = fixed[characteristic]
                    if (value != null) {
                        answer(device, requestId, offset, value)
                    } else {
                        ask("read", Asked(device, requestId, offset, true), characteristic, null)
                    }
                }
            }

            override fun onCharacteristicWriteRequest(
                device: BluetoothDevice,
                requestId: Int,
                characteristic: BluetoothGattCharacteristic,
                preparedWrite: Boolean,
                responseNeeded: Boolean,
                offset: Int,
                value: ByteArray?,
            ) {
                val bytes = value?.copyOf() ?: ByteArray(0)
                handler.post {
                    ask("write", Asked(device, requestId, offset, responseNeeded), characteristic, bytes)
                }
            }

            override fun onDescriptorReadRequest(
                device: BluetoothDevice,
                requestId: Int,
                offset: Int,
                descriptor: BluetoothGattDescriptor,
            ) {
                handler.post {
                    val value =
                        if (descriptor.uuid == NOTIFICATION_SETTINGS) {
                            if (subscribers[descriptor.characteristic]?.contains(device) == true) {
                                BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                            } else {
                                BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE
                            }
                        } else {
                            described[descriptor] ?: ByteArray(0)
                        }
                    answer(device, requestId, offset, value)
                }
            }

            override fun onDescriptorWriteRequest(
                device: BluetoothDevice,
                requestId: Int,
                descriptor: BluetoothGattDescriptor,
                preparedWrite: Boolean,
                responseNeeded: Boolean,
                offset: Int,
                value: ByteArray?,
            ) {
                val on = value?.firstOrNull()?.let { it.toInt() != 0 } == true
                handler.post {
                    if (responseNeeded) {
                        server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, null)
                    }
                    if (descriptor.uuid != NOTIFICATION_SETTINGS) return@post
                    val devices = subscribers.getOrPut(descriptor.characteristic) { mutableSetOf() }
                    if (on && devices.add(device)) {
                        subscription("subscribed", device, descriptor.characteristic)
                    } else if (!on && devices.remove(device)) {
                        subscription("unsubscribed", device, descriptor.characteristic)
                    }
                }
            }
        }
}
