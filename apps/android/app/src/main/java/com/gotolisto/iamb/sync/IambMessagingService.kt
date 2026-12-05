package com.gotolisto.iamb.sync

import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import java.util.concurrent.TimeUnit

/**
 * Where Firebase delivers the service's push, in the ":sync" process (ADR-0036 point 5). The message is empty but
 * for `{"sync": "1"}`: it carries no snippet, name or id, and nothing in it is read. It only says "run a round".
 * No notification is shown.
 */
class IambMessagingService : FirebaseMessagingService() {

    /**
     * Runs a round now, on the sync thread: a high-priority message gives the app a short time to work in. If the
     * round asks to be tried again (no network yet), or does not finish in that time, a job runs it soon instead.
     */
    override fun onMessageReceived(message: RemoteMessage) {
        val app = applicationContext
        val again = runCatching {
            SyncProcess.io.submit<Boolean> { SyncProcess.round(app) }.get(15, TimeUnit.SECONDS)
        }.getOrDefault(true)
        if (again) SyncRequests.soon(app)
    }

    override fun onNewToken(token: String) {
        Push.newToken(applicationContext, token)
    }
}
