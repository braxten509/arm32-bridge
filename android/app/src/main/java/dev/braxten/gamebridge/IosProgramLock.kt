// Whether an iPhone game's program still has the App Store's lock (its code is encrypted, so nothing can run it).
//
// Used by TrustedGames.kt, whose look at a folder tells OpenIphoneGame.kt to say so instead of starting the game.
// Uses the chip numbers in GameIphone.kt. The engine refuses the same programs in ios/src/loader/mapping.rs (64-bit) and
// ios/iphone_32bit_reader/src/image/mod.rs (32-bit), but by then the game screen is already up.
//
// Main parts: isLocked, chosenPart (the part of a universal file the engine runs), and the reading of its commands.

package dev.braxten.gamebridge

import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder

internal object IosProgramLock {
    private val UNIVERSAL_MARK = 0xcafebabe.toInt()
    private val PROGRAM_64_MARK = 0xfeedfacf.toInt()
    private val PROGRAM_32_MARK = 0xfeedface.toInt()
    private const val HEADER_64_BYTES = 32
    private const val HEADER_32_BYTES = 28
    private const val PART_BYTES = 20
    private const val SUBTYPE_MASK = 0x00ffffff
    private const val PLAIN_ARM_64 = 0
    private const val PLAIN_ARM_64_VERSION_8 = 1
    private const val SIGNED_POINTERS_ARM_64 = 2
    private const val ARM_6 = 6
    private const val ARM_7 = 9
    private const val ARM_7_SWIFT = 11

    /** The commands that tell which code is encrypted (32-bit and 64-bit), and where in them the lock's number is. */
    private val ENCRYPTION_COMMANDS = setOf(0x21, 0x2c)
    private const val LOCK_NUMBER_PLACE = 16

    // Bounds on what is read, so a damaged program can't ask for gigabytes.
    private const val MOST_PARTS = 64
    private const val MOST_COMMAND_BYTES = 1 shl 20

    /** The kinds of code the engine runs, most wanted first (as in the engine's thin_arm64 and choose_slice). */
    private val WANTED_CHIPS =
        listOf(
            CPU_TYPE_ARM64 to PLAIN_ARM_64,
            CPU_TYPE_ARM64 to PLAIN_ARM_64_VERSION_8,
            CPU_TYPE_ARM64 to SIGNED_POINTERS_ARM_64,
            CPU_TYPE_ARM to ARM_7,
            CPU_TYPE_ARM to ARM_7_SWIFT,
            CPU_TYPE_ARM to ARM_6,
        )

    /** Whether the code the engine would run is locked; false too when the program can't be read. */
    fun isLocked(program: File): Boolean =
        runCatching { RandomAccessFile(program, "r").use { isLocked(it, chosenPart(it)) } }.getOrDefault(false)

    private fun read(
        file: RandomAccessFile,
        place: Long,
        length: Int,
        order: ByteOrder,
    ): ByteBuffer {
        val bytes = ByteArray(length)
        file.seek(place)
        file.readFully(bytes)
        return ByteBuffer.wrap(bytes).order(order)
    }

    /**
     * Where the part the engine runs starts; 0 for a program with one kind of code.
     *
     * Only that part counts: an unlocked copy often has just one of its parts unlocked.
     */
    private fun chosenPart(file: RandomAccessFile): Long {
        val head = read(file, 0, 8, ByteOrder.BIG_ENDIAN)
        if (head.getInt(0) != UNIVERSAL_MARK) return 0
        val count = head.getInt(4).coerceIn(0, MOST_PARTS)
        val table = read(file, 8, count * PART_BYTES, ByteOrder.BIG_ENDIAN)
        val chips =
            (0 until count).map {
                table.getInt(it * PART_BYTES) to (table.getInt(it * PART_BYTES + 4) and SUBTYPE_MASK)
            }
        val chosen = WANTED_CHIPS.map(chips::indexOf).first { it >= 0 }
        return table.getInt(chosen * PART_BYTES + 8).toLong() and 0xffffffffL
    }

    private fun isLocked(
        file: RandomAccessFile,
        start: Long,
    ): Boolean {
        val header = read(file, start, HEADER_32_BYTES, ByteOrder.LITTLE_ENDIAN)
        val headerBytes =
            when (header.getInt(0)) {
                PROGRAM_64_MARK -> HEADER_64_BYTES
                PROGRAM_32_MARK -> HEADER_32_BYTES
                else -> return false
            }
        val length = header.getInt(20)
        require(length in 0..MOST_COMMAND_BYTES)
        val commands = read(file, start + headerBytes, length, ByteOrder.LITTLE_ENDIAN)
        var place = 0
        repeat(header.getInt(16)) {
            if (commands.getInt(place) in ENCRYPTION_COMMANDS) return commands.getInt(place + LOCK_NUMBER_PLACE) != 0
            val size = commands.getInt(place + 4)
            if (size <= 0) return false
            place += size
        }
        return false
    }
}
