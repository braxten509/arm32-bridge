// A small JSON object in one file, which the app's processes read and change one at a time.
//
// Used by IosPlaces.kt (which game runs where), IosNotificationBoard.kt and the other stores that several iPhone
// games' processes share. Uses a lock file beside the file and org.json.
//
// Main part: IosSharedStore, with read, change and holding.

package dev.braxten.gamebridge

import android.os.SystemClock
import org.json.JSONObject
import java.io.File
import java.io.RandomAccessFile
import java.nio.channels.FileLock
import java.nio.channels.OverlappingFileLockException

/**
 * A JSON object kept in `file`.
 *
 * A change is written beside the file and renamed over it, so a reader always finds a whole one. Writers take turns
 * by a lock file, which a process that dies gives up by itself. One that keeps it longer than [MOST_WAIT] makes the
 * file busy: nothing is written, and a starting game does not hang.
 */
internal class IosSharedStore(
    private val file: File,
) {
    /** What is in the file now; empty when there is none. */
    fun read(): JSONObject =
        runCatching { if (file.isFile) JSONObject(file.readText()) else JSONObject() }.getOrDefault(JSONObject())

    /** Runs `work` on what is in the file and writes it back when it changed; null, with nothing done, when busy. */
    fun <Answer> change(work: (JSONObject) -> Answer): Answer? =
        holding { kept ->
            val before = kept.toString()
            val answer = work(kept)
            val after = kept.toString()
            if (after != before) write(after)
            answer
        }

    /** Runs `work` on what is in the file while no one changes it; null, without running it, when busy. */
    fun <Answer> holding(work: (JSONObject) -> Answer): Answer? =
        synchronized(lockOf(file.path)) {
            file.parentFile?.mkdirs()
            RandomAccessFile(File(file.path + ".lock"), "rw").use { locked ->
                val lock = lockWithin(locked) ?: return@use null
                try {
                    work(read())
                } finally {
                    runCatching { lock.release() }
                }
            }
        }

    /** The lock, tried again and again for a while; null when another process keeps it all that time. */
    private fun lockWithin(locked: RandomAccessFile): FileLock? {
        val until = SystemClock.elapsedRealtime() + MOST_WAIT
        while (true) {
            val lock =
                try {
                    locked.channel.tryLock()
                } catch (_: OverlappingFileLockException) {
                    null
                } catch (_: java.io.IOException) {
                    null
                }
            if (lock != null || SystemClock.elapsedRealtime() >= until) return lock
            SystemClock.sleep(PAUSE)
        }
    }

    private fun write(text: String) {
        val fresh = File(file.path + ".${android.os.Process.myPid()}.part")
        runCatching {
            fresh.writeText(text)
            fresh.renameTo(file)
        }
    }

    private companion object {
        const val MOST_WAIT = 2_000L
        const val PAUSE = 10L

        private val locks = mutableMapOf<String, Any>()

        @Synchronized
        fun lockOf(path: String): Any = locks.getOrPut(path) { Any() }
    }
}
