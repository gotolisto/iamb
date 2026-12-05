package com.gotolisto.iamb.sync

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.ServiceConnection
import android.os.Build
import android.os.IBinder

/**
 * What both processes may use to talk about sync, without the sync library (ADR-0036 point 1): asking for a
 * round, holding the live channel while a screen is open, and saying that the library changed. Only Android's own APIs; nothing here loads native code or opens a
 * connection, so the main process (the keyboard, the Accessibility service) can call it.
 */
object SyncRequests {

    /** The round every 15 minutes while signed in (and for lost pushes, ADR-0036 point 4); kept across restarts. */
    const val PERIODIC = 1

    /** A round soon after a change made on this phone. */
    private const val SOON = 2

    private const val CHANGED = "com.gotolisto.iamb.action.LIBRARY_CHANGED"

    private fun jobs(context: Context) = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as JobScheduler

    private fun job(context: Context) = ComponentName(context, "com.gotolisto.iamb.sync.SyncJob")

    /** Whether this phone is signed in to sync: the periodic round is scheduled exactly while it is. */
    fun signedIn(context: Context): Boolean = jobs(context).getPendingJob(PERIODIC) != null

    /** The library changed on this phone: a round in a few seconds, once a network is there (if signed in). */
    fun soon(context: Context) {
        if (!signedIn(context)) return
        jobs(context).schedule(
            JobInfo.Builder(SOON, job(context))
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setMinimumLatency(3_000)
                .build(),
        )
    }

    /** Starts the rounds every 15 minutes (after signing in), or stops all rounds (after signing out). */
    fun periodic(context: Context, on: Boolean) {
        val scheduler = jobs(context)
        if (on) {
            scheduler.schedule(
                JobInfo.Builder(PERIODIC, job(context))
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setPeriodic(15 * 60 * 1000L)
                    .setPersisted(true)
                    .build(),
            )
        } else {
            scheduler.cancel(PERIODIC)
            scheduler.cancel(SOON)
        }
    }

    /**
     * Holds the live channel while a screen is open (ADR-0036 point 4): binds to the ":sync" process's LiveService
     * (by name) when signed in. Call it in `onStart`, and the returned function in `onStop`.
     */
    fun live(context: Context): () -> Unit {
        if (!signedIn(context)) return {}
        val connection = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, service: IBinder) = Unit
            override fun onServiceDisconnected(name: ComponentName) = Unit
        }
        val intent = Intent().setComponent(ComponentName(context, "com.gotolisto.iamb.sync.LiveService"))
        val bound = runCatching { context.bindService(intent, connection, Context.BIND_AUTO_CREATE) }.getOrDefault(false)
        return { if (bound) runCatching { context.unbindService(connection) } }
    }

    /** Tells the app's other process that the library changed: an empty broadcast to this app only. */
    fun libraryChanged(context: Context) {
        context.sendBroadcast(Intent(CHANGED).setPackage(context.packageName))
    }

    /** Calls [onChange] when the other process changed the library, until the returned function is called. */
    fun onLibraryChanged(context: Context, onChange: () -> Unit): () -> Unit {
        val app = context.applicationContext
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(c: Context, intent: Intent) = onChange()
        }
        val filter = IntentFilter(CHANGED)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            // Same app only (both processes share one user id).
            app.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
        } else {
            // Before Android 13 a receiver cannot be limited this way; a broadcast from elsewhere only makes the
            // app read its own library again.
            @Suppress("UnspecifiedRegisterReceiverFlag")
            app.registerReceiver(receiver, filter)
        }
        return { runCatching { app.unregisterReceiver(receiver) } }
    }
}
