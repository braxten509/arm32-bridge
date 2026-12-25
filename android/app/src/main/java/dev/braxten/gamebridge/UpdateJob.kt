// The Android background job that keeps Game Bridge up to date.
// Used by Android's job scheduler (declared in AndroidManifest.xml, scheduled by Updates.kt). Uses Updates.kt.
// Main parts: onStartJob (the daily check, or the install once the app is closed), finish and onStopJob.

package dev.braxten.gamebridge

import android.app.job.JobParameters
import android.app.job.JobService
import android.os.Handler
import android.os.Looper
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/** Runs [Updates.check] once a day on Wi-Fi, and [Updates.installUnattended] when an update waits. */
class UpdateJob : JobService() {
    /** The runs Android still waits for, by job, each with the sign that tells it to stop. Main thread only. */
    private val runs = HashMap<Int, AtomicBoolean>()

    override fun onStartJob(params: JobParameters): Boolean {
        // The job can start the app's process by itself, before any screen has read the saved state.
        Updates.start(applicationContext)
        val stopped = AtomicBoolean(false)
        runs[params.jobId] = stopped
        thread(name = "update") {
            val finished =
                try {
                    if (params.jobId == Updates.INSTALL_JOB_ID) {
                        Updates.installUnattended(applicationContext)
                    } else {
                        Updates.check(applicationContext, stopped)
                    }
                } catch (failure: Exception) {
                    Log.w("GameBridgeUpdate", "The update job failed: $failure")
                    true
                }
            Handler(Looper.getMainLooper()).post { finish(params, stopped, finished) }
        }
        return true
    }

    /** Tells Android the run is over, unless Android itself ended it before. */
    private fun finish(
        params: JobParameters,
        stopped: AtomicBoolean,
        finished: Boolean,
    ) {
        if (runs.remove(params.jobId, stopped)) jobFinished(params, !finished)
    }

    override fun onStopJob(params: JobParameters): Boolean {
        runs.remove(params.jobId)?.set(true)
        // Leaving the app schedules the install again, so it isn't needed while the app is open.
        return Updates.enabled && (params.jobId == Updates.CHECK_JOB_ID || !Confirmation.appVisible)
    }
}
