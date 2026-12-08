package com.gotolisto.iamb.sync

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import com.gotolisto.iamb.Plan
import uniffi.iamb_sync_ffi.SyncException

/**
 * Hands the phone's Google Play purchases to the sync server, which asks Google about each and puts the account on
 * the plan it pays for: sync needs Merino on the server too. In the ":sync" process, on the sync thread. Only while
 * signed in; a purchase made before signing in goes at the plan check that signing in starts.
 *
 * A purchase token is never logged.
 */
internal object PlayClaims {

    private const val TAG = "IambPlay"

    /** Sends [tokens], then a round if any gave Merino, then calls [then] on the main thread. */
    fun send(context: Context, tokens: List<String>, then: () -> Unit = {}) {
        val app = context.applicationContext
        val main = Handler(Looper.getMainLooper())
        if (tokens.isEmpty() || !SyncRequests.signedIn(app)) {
            main.post(then)
            return
        }
        SyncProcess.io.execute {
            var merino = false
            for (token in tokens.distinct()) {
                try {
                    merino = SyncProcess.agent(app).claimPlayPurchase(Plan.PRODUCT, token).merino || merino
                } catch (e: SyncException) {
                    // `taken`: another account bought this subscription; it syncs that account, not this one.
                    Log.w(TAG, "the server did not take a purchase: ${e.javaClass.simpleName}")
                } catch (t: Throwable) {
                    Log.e(TAG, "a purchase could not be sent", t)
                }
            }
            if (merino) SyncRequests.soon(app)
            main.post(then)
        }
    }
}
