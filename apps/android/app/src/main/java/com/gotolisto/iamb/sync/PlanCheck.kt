package com.gotolisto.iamb.sync

import android.app.job.JobParameters
import android.app.job.JobService

/**
 * Checks the plan with Google Play, in the ":sync" process: when the app opens, and once a day (a subscription can
 * end, or come back, while the app is closed). Started by name from the main process ([com.gotolisto.iamb.Plan.check]).
 */
class PlanCheck : JobService() {

    private var billing: PlayBilling? = null

    override fun onStartJob(params: JobParameters): Boolean {
        val b = PlayBilling(this)
        billing = b
        b.connect { ok ->
            if (!ok) {
                done(params)
                return@connect
            }
            b.refresh { done(params) }
        }
        return true
    }

    private fun done(params: JobParameters) {
        billing?.end()
        billing = null
        jobFinished(params, false)
    }

    override fun onStopJob(params: JobParameters): Boolean {
        billing?.end()
        billing = null
        return false
    }
}
