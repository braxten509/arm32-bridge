// What an iPhone app's signature says it may do, and how much of that Apple's signature proves.
//
// Used by IosApps.kt (the maker's team, and the web domains and identifier an app claims). The game's own side reads
// the same list in ios/src/apple/shared/entitlements.rs. Uses Plist.kt and IosAppleSignature.kt.
//
// Proven is what the signature holds together: Apple's root vouches for the signer, the signer signed the program's
// code directory, and the directory records the list of entitlements. The program's pages are not checked against
// the directory: a decrypted game fails that and is the same game. Which program runs is TrustedGames.kt's matter.
//
// Main parts: entitlements (as claimed), proven, the code directory, and the Mach-O reading.

package dev.braxten.gamebridge

import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest

/** What Apple's signature proves about a program. */
internal class IosProof(
    /** The maker's team. */
    val team: String,
    /** The app's identifier with its prefix, "PREFIX.bundle.id", as a website names it. */
    val appId: String,
)

internal object IosSignature {
    private const val SIGNATURE_COMMAND = 0x1d
    private val SIGNATURE_MARK = 0xfade0cc0.toInt()
    private val DIRECTORY_MARK = 0xfade0c02.toInt()
    private val ENTITLEMENTS_MARK = 0xfade7171.toInt()
    private val MESSAGE_MARK = 0xfade0b01.toInt()
    private val MACH_64_MARK = 0xfeedfacf.toInt()
    private val MACH_32_MARK = 0xfeedface.toInt()
    private val FAT_MARK = 0xcafebabe.toInt()
    private val FAT_64_MARK = 0xcafebabf.toInt()
    private const val ARM_64_CHIP = 0x0100000c

    /** Where the parts stand in the signature. */
    private const val DIRECTORY = 0
    private const val ENTITLEMENTS = 5
    private const val MESSAGE = 0x10000

    /** From this version on a code directory names its team, at this place in it. */
    private const val TEAM_VERSION = 0x20200
    private const val TEAM_PLACE = 48

    private const val TEAM_KEY = "com.apple.developer.team-identifier"
    private const val APPLICATION_KEY = "application-identifier"
    private const val TEAM_LENGTH = 10

    // Bounds on what is read, so a damaged program can't ask for gigabytes. A large game's code directory holds a
    // hash for every page.
    private const val MOST_BYTES = 1 shl 20
    private const val MOST_DIRECTORY_BYTES = 32 shl 20
    private const val MOST_PARTS = 64

    /** The entitlements the app in `folder`, whose program is `program`, claims; null when they can't be read. */
    fun entitlements(
        folder: File,
        program: File,
    ): Map<*, *>? =
        runCatching { list(parts(program)?.get(ENTITLEMENTS)) }.getOrNull()
            ?: runCatching { profile(File(folder, "embedded.mobileprovision")) }.getOrNull()

    /** What Apple's signature on `program` proves; null when it proves nothing. */
    fun proven(program: File): IosProof? = runCatching { proof(parts(program)) }.getOrNull()

    private fun proof(parts: Map<Int, ByteArray>?): IosProof? {
        val directory = parts?.get(DIRECTORY) ?: return null
        val entitlements = parts[ENTITLEMENTS] ?: return null
        val message = parts[MESSAGE] ?: return null
        if (mark(directory) != DIRECTORY_MARK || mark(message) != MESSAGE_MARK) return null
        val signer = IosAppleSignature.signer(message.copyOfRange(8, message.size), directory) ?: return null
        if (!records(directory, ENTITLEMENTS, entitlements)) return null
        val listed = list(entitlements) ?: return null
        val appId = listed[APPLICATION_KEY] as? String ?: return null
        val prefix = appId.substringBefore('.', "")
        val team = listed[TEAM_KEY] as? String ?: prefix
        if (team.length != TEAM_LENGTH || !team.all(Char::isLetterOrDigit)) return null
        val named = directoryTeam(directory)
        if (named != null && named != team) return null
        // A developer's own certificate speaks only for its team.
        if (signer.team != null && (signer.team != team || prefix != team)) return null
        return IosProof(team, appId)
    }

    private fun mark(part: ByteArray) = ByteBuffer.wrap(part).getInt(0)

    private fun list(part: ByteArray?): Map<*, *>? {
        if (part == null || mark(part) != ENTITLEMENTS_MARK) return null
        return Plist.read(part.copyOfRange(8, part.size)) as? Map<*, *>
    }

    /** Whether the code directory holds the hash of `part` for its special slot `slot`. */
    private fun records(
        directory: ByteArray,
        slot: Int,
        part: ByteArray,
    ): Boolean {
        val words = ByteBuffer.wrap(directory)
        val hashes = words.getInt(16)
        val size = directory[36].toInt() and 0xff
        val name =
            when (directory[37].toInt()) {
                1 -> "SHA-1"
                2, 3 -> "SHA-256"
                4 -> "SHA-384"
                else -> return false
            }
        val at = hashes - slot.toLong() * size
        if (words.getInt(24) < slot || size < 20 || at < 0 || at + size > directory.size) return false
        val digest = MessageDigest.getInstance(name).digest(part)
        if (size > digest.size) return false
        return digest.copyOf(size).contentEquals(directory.copyOfRange(at.toInt(), at.toInt() + size))
    }

    private fun directoryTeam(directory: ByteArray): String? {
        val words = ByteBuffer.wrap(directory)
        if (words.getInt(8) < TEAM_VERSION) return null
        val start = words.getInt(TEAM_PLACE)
        if (start <= 0 || start >= directory.size) return null
        var end = start
        while (end < directory.size && directory[end] != 0.toByte()) end++
        return String(directory, start, end - start)
    }

    private fun at(
        file: RandomAccessFile,
        place: Long,
        length: Int,
        order: ByteOrder = ByteOrder.BIG_ENDIAN,
    ): ByteBuffer {
        require(length in 0..MOST_DIRECTORY_BYTES)
        val bytes = ByteArray(length)
        file.seek(place)
        file.readFully(bytes)
        return ByteBuffer.wrap(bytes).order(order)
    }

    /** Where the 64-bit program, else the first one, starts in a file that holds several. */
    private fun slice(file: RandomAccessFile): Long {
        val head = at(file, 0, 8)
        val mark = head.getInt(0)
        if (mark != FAT_MARK && mark != FAT_64_MARK) return 0
        val size = if (mark == FAT_64_MARK) 32 else 20
        val count = head.getInt(4).coerceIn(0, MOST_PARTS)
        val table = at(file, 8, count * size)
        val entry = (0 until count).firstOrNull { table.getInt(it * size) == ARM_64_CHIP } ?: 0
        return if (mark == FAT_64_MARK) {
            table.getLong(entry * size + 8)
        } else {
            table.getInt(entry * size + 8).toLong() and 0xffffffffL
        }
    }

    /** The signature's parts that are used, whole and by where they stand in it; null when unsigned. */
    private fun parts(program: File): Map<Int, ByteArray>? =
        RandomAccessFile(program, "r").use { file ->
            val start = slice(file)
            val header = at(file, start, 32, ByteOrder.LITTLE_ENDIAN)
            val headerSize =
                when (header.getInt(0)) {
                    MACH_64_MARK -> 32
                    MACH_32_MARK -> 28
                    else -> return null
                }
            require(header.getInt(20) <= MOST_BYTES)
            val commands = at(file, start + headerSize, header.getInt(20), ByteOrder.LITTLE_ENDIAN)
            var place = 0
            repeat(header.getInt(16)) {
                val size = commands.getInt(place + 4)
                if (commands.getInt(place) == SIGNATURE_COMMAND) {
                    return blobs(file, start + commands.getInt(place + 8))
                }
                if (size <= 0) return null
                place += size
            }
            null
        }

    private fun blobs(
        file: RandomAccessFile,
        signature: Long,
    ): Map<Int, ByteArray>? {
        val head = at(file, signature, 12)
        if (head.getInt(0) != SIGNATURE_MARK) return null
        val count = head.getInt(8).coerceIn(0, MOST_PARTS)
        val index = at(file, signature + 12, count * 8)
        val found = mutableMapOf<Int, ByteArray>()
        val wanted = setOf(DIRECTORY, ENTITLEMENTS, MESSAGE)
        for (entry in 0 until count) {
            val kind = index.getInt(entry * 8)
            // The first of each, as the engine takes it too.
            if (kind !in wanted || kind in found) continue
            val place = signature + index.getInt(entry * 8 + 4)
            val length = at(file, place, 8).getInt(4)
            require(length >= 8 && length <= if (kind == DIRECTORY) MOST_DIRECTORY_BYTES else MOST_BYTES)
            found[kind] = at(file, place, length).array()
        }
        return found
    }

    /** A profile is a signed envelope with a list in plain text inside. */
    private fun profile(file: File): Map<*, *>? {
        if (!file.isFile || file.length() > MOST_BYTES) return null
        val text = String(file.readBytes(), Charsets.ISO_8859_1)
        val start = text.indexOf("<?xml")
        val end = text.indexOf("</plist>")
        if (start < 0 || end < start) return null
        val list = text.substring(start, end + "</plist>".length).toByteArray(Charsets.ISO_8859_1)
        return (Plist.read(list) as? Map<*, *>)?.get("Entitlements") as? Map<*, *>
    }
}
