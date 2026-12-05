package com.gotolisto.iamb.sync

import android.app.job.JobParameters
import android.app.job.JobService

/**
 * A sync round that JobScheduler runs in the ":sync" process: a few seconds after a change on the phone, and
 * every 15 minutes while signed in and online (ADR-0036 point 4). JobScheduler rather than WorkManager: the app
 * has no AndroidX, and these two jobs need nothing more.
 */
class SyncJob : JobService() {

    override fun onStartJob(params: JobParameters): Boolean {
        SyncProcess.io.execute {
            val again = SyncProcess.round(applicationContext)
            // A periodic job runs again anyway; a one-off one is retried with JobScheduler's backoff.
            jobFinished(params, again && params.jobId != SyncRequests.PERIODIC)
        }
        return true
    }

    /** Android stops the job (the network went, or time is up): try again later. */
    override fun onStopJob(params: JobParameters): Boolean = true
}
