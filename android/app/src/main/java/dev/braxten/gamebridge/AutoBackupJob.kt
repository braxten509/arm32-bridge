// The Android background job that runs the scheduled automatic backups.
// Used by Android's job scheduler (declared in AndroidManifest.xml, scheduled by Backups.syncAutoBackup).
// Uses Backups.kt for the backup and Conversions.kt to see if a conversion is busy.
// Main parts: onStartJob (decides whether to run now or retry later) and onStopJob (stops cleanly).

package dev.braxten.gamebridge

import android.app.job.JobParameters
import android.app.job.JobService
import android.os.Environment
import android.os.Handler
import android.os.Looper

/**
 * Runs scheduled automatic backups in the background on Wi-Fi.
 * Skips while another backup, restore, conversion, or iPhone game is active; stops cleanly if
 * Android pauses the job (Wi-Fi lost or background time limit) so the next run picks up where it
 * left off without recopying finished files.
 */
class AutoBackupJob : JobService() {
    private var runningParams: JobParameters? = null
    private var stoppedBySystem = false

    override fun onStartJob(params: JobParameters): Boolean {
        if (!Backups.autoEnabled(this) || Backups.folder(this) == null) {
            Backups.syncAutoBackup(this)
            return false
        }
        if (!Environment.isExternalStorageManager()) return false
        // A backup is already running right now: no need to schedule a retry.
        if (Backups.status != null) return false
        // Retry with backoff if the user is restoring, converting, resetting, or playing an iPhone game.
        if (Backups.restoring || Backups.restoreDialogOpen || Backups.resetting || Conversions.busy ||
            Backups.iphoneGameRunning(this)
        ) {
            Handler(Looper.getMainLooper()).post { jobFinished(params, true) }
            return true
        }
        // Skip if a clean backup just finished recently.
        if (Backups.problem == null && !Backups.stopped &&
            System.currentTimeMillis() - Backups.lastBackup(this) < 15L * 60L * 1000L
        ) {
            return false
        }
        runningParams = params
        stoppedBySystem = false
        val started =
            Backups.backUpAutomatic(applicationContext) { outcome ->
                if (runningParams !== params) return@backUpAutomatic
                runningParams = null
                if (stoppedBySystem) return@backUpAutomatic
                val retry = outcome == AutoBackupOutcome.Failed && Backups.folder(applicationContext) != null
                jobFinished(params, retry)
            }
        if (!started) {
            runningParams = null
            return false
        }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        if (runningParams === params) {
            stoppedBySystem = true
            runningParams = null
            Backups.stopAutomatic()
            return true
        }
        return false
    }
}
