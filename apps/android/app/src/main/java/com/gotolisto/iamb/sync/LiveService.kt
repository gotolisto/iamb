package com.gotolisto.iamb.sync

import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.IBinder
import java.util.concurrent.atomic.AtomicBoolean
import uniffi.iamb_sync_ffi.LiveEvent
import uniffi.iamb_sync_ffi.SyncException

/**
 * The live channel while a screen of the app is open (ADR-0036 point 4): the screens bind to this service in
 * ":sync" ([SyncRequests.live]) when they start and unbind when they stop, so the channel is held exactly while the
 * person looks at the app. When the channel joins or says something changed, a round runs; a change made on the
 * desktop shows up on the open screen within seconds. With the app closed, a push does this instead.
 */
class LiveService : Service() {

    /**
     * One run of the channel's loop; a quick unbind and bind again starts a new one and ends the old. Ending a run
     * only clears its flag: the loop sees it within a second. (Not [LiveLink.stop] from here: it waits for the
     * link's `next`, which can wait for a round, and this runs on the main thread.)
     */
    private class Run {
        val alive = AtomicBoolean(true)
    }

    private val binder = Binder()
    private val roundQueued = AtomicBoolean(false)
    private var current: Run? = null

    override fun onBind(intent: Intent): IBinder {
        start()
        return binder
    }

    override fun onUnbind(intent: Intent): Boolean {
        stop()
        return false
    }

    override fun onDestroy() {
        stop()
        super.onDestroy()
    }

    @Synchronized
    private fun start() {
        if (current != null) return
        val run = Run()
        current = run
        Thread({ loop(run) }, "iamb-live").start()
    }

    @Synchronized
    private fun stop() {
        val run = current ?: return
        current = null
        run.alive.set(false)
    }

    @Synchronized
    private fun ended(run: Run) {
        if (current === run) current = null
    }

    private fun loop(run: Run) {
        val opened = try {
            SyncProcess.agent(applicationContext).live()
        } catch (e: SyncException) {
            // Not signed in, or a build without a sync project: nothing to hold.
            ended(run)
            return
        }
        try {
            while (run.alive.get()) {
                when (opened.next(1_000uL)) {
                    LiveEvent.UP, LiveEvent.CHANGED -> round()
                    LiveEvent.STOPPED -> break
                    LiveEvent.DOWN, LiveEvent.IDLE -> Unit
                }
            }
        } finally {
            opened.stop()
            opened.close()
            ended(run)
        }
    }

    /** One round on the sync thread; several changes while one waits make one round. */
    private fun round() {
        if (!roundQueued.compareAndSet(false, true)) return
        SyncProcess.io.execute {
            roundQueued.set(false)
            SyncProcess.round(applicationContext)
        }
    }
}
