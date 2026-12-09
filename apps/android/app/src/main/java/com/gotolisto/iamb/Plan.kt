package com.gotolisto.iamb

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ActivityNotFoundException
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.util.Log
import com.gotolisto.iamb.sync.SyncRequests
import java.io.File
import uniffi.iamb_ffi.LibrarySnippet

/** The plans, named after wool from the plainest to the finest. */
internal enum class Wool(val id: String, val title: String, val mark: Int) {
    /** Free forever: any number of snippets, [Plan.FREE_ON] of them on at a time. */
    LAMBSWOOL("lambswool", "Lambswool", R.drawable.yarn_lambswool),

    /** The subscription: every snippet on, and sync. */
    MERINO("merino", "Merino", R.drawable.yarn_merino),

    /** For teams that share snippets: not sold yet (the waitlist only). */
    CASHMERE("cashmere", "Cashmere", R.drawable.yarn_cashmere),
}

/**
 * The plan this phone is on, for both processes.
 *
 * Google Play's answer is read in the ":sync" process (the plans screen and the daily check: the billing
 * library, like every library, runs there) and kept in a small file in the app's no-backup files, which the main
 * process reads: the keyboard and the Accessibility service ask [onLimit] each time they read the library, so on
 * Lambswool only the oldest [FREE_ON] snippets that are on expand. The library itself is not changed, so nothing
 * about the plan syncs. After a change of plan the ":sync" process says the library changed, and the engines and
 * screens read it again.
 */
internal object Plan {

    private const val TAG = "IambPlan"

    /** How many snippets Lambswool keeps on at a time. */
    const val FREE_ON = 10

    /** The subscription's product in Play Console, with the base plans [MONTHLY] and [YEARLY]. */
    const val PRODUCT = "merino"
    const val MONTHLY = "monthly"
    const val YEARLY = "yearly"

    /** The checks with Google Play (JobScheduler ids; the sync jobs use 1 and 2). */
    private const val CHECK_DAILY = 10
    private const val CHECK_NOW = 11

    private fun file(context: Context) = File(context.applicationContext.noBackupFilesDir, "plan")

    /**
     * The plan as Google Play last said. Before it has said anything: Lambswool, but Merino in a test build (a
     * sideloaded test build cannot buy anything, and the person testing it keeps every snippet on; its Plans
     * screen can switch between the two).
     */
    fun current(context: Context): Wool {
        val saved = runCatching { file(context).readText().trim() }.getOrNull()
        return Wool.entries.firstOrNull { it.id == saved && it != Wool.CASHMERE }
            ?: if (BuildConfig.DEBUG) Wool.MERINO else Wool.LAMBSWOOL
    }

    /** How many snippets that are on may expand, or null for all of them. */
    fun onLimit(context: Context): UInt? = if (current(context) == Wool.LAMBSWOOL) FREE_ON.toUInt() else null

    /** Whether [s] is on but does not expand, because the plan keeps only the oldest [limit] on. */
    fun paused(s: LibrarySnippet, limit: UInt?): Boolean {
        val place = s.onOrder ?: return false
        return limit != null && place >= limit
    }

    /** Keeps [wool] as the plan (from the ":sync" process) and tells the keyboard and screens to read again. */
    fun save(context: Context, wool: Wool) {
        if (wool == current(context) && file(context).exists()) return
        val target = file(context)
        val temp = File(target.parentFile, "plan.tmp")
        try {
            temp.writeText(wool.id)
            if (!temp.renameTo(target)) target.writeText(wool.id)
        } catch (t: Throwable) {
            Log.e(TAG, "the plan could not be kept", t)
            return
        }
        SyncRequests.libraryChanged(context)
    }

    /** Opens the plans (a screen of the ":sync" process, started by name). */
    fun open(context: Context) {
        context.startActivity(Intent().setComponent(ComponentName(context, "com.gotolisto.iamb.sync.PlansActivity")))
    }

    /** Google Play's page where a subscription is changed or cancelled. */
    fun manage(context: Context) {
        val uri = Uri.parse("https://play.google.com/store/account/subscriptions?sku=$PRODUCT&package=${context.packageName}")
        try {
            context.startActivity(Intent(Intent.ACTION_VIEW, uri))
        } catch (_: ActivityNotFoundException) {
            Log.w(TAG, "nothing opens Google Play's subscriptions page")
        }
    }

    /**
     * Asks the ":sync" process to check the plan with Google Play now, and once a day from then on (a subscription
     * can end or come back while the app is closed).
     */
    fun check(context: Context) {
        val jobs = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler
        val job = ComponentName(context, "com.gotolisto.iamb.sync.PlanCheck")
        runCatching {
            jobs.schedule(JobInfo.Builder(CHECK_NOW, job).setOverrideDeadline(5_000).build())
            if (jobs.getPendingJob(CHECK_DAILY) == null) {
                jobs.schedule(
                    JobInfo.Builder(CHECK_DAILY, job)
                        .setPeriodic(24 * 60 * 60 * 1000L)
                        .setPersisted(true)
                        .build(),
                )
            }
        }.onFailure { Log.w(TAG, "the plan check was not scheduled", it) }
    }
}
