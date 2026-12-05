package com.gotolisto.iamb.sync

import android.content.Context
import android.util.Log
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import java.security.MessageDigest
import uniffi.iamb_sync_ffi.SyncException

/**
 * Push in the ":sync" process (ADR-0036 point 5): this phone's Firebase Cloud Messaging token goes to the service,
 * which sends an empty message when something the account can read changes; [IambMessagingService] then runs a
 * round. Firebase is set up only in ":sync" (its init provider is declared there, see AndroidManifest.xml), and only
 * in a build that has the Firebase app's values; without them there is no push and the phone syncs every 15 minutes.
 *
 * The token is never logged. What is kept here is its SHA-256 and when it was last sent, so that a process start does
 * not send it again every time; once a week it is sent anyway, in case the service forgot it.
 */
object Push {

    private const val TAG = "IambSync"
    private const val PREFS = "push"
    private const val RESEND_MS = 7L * 24 * 60 * 60 * 1000

    /** Whether Firebase was set up in this process (a build with the Firebase app's values). */
    fun available(context: Context): Boolean = FirebaseApp.getApps(context.applicationContext).isNotEmpty()

    /** Asks Firebase for this phone's token and sends it to the service if it is new (after signing in, at start). */
    fun register(context: Context) {
        val app = context.applicationContext
        if (!available(app)) return
        FirebaseMessaging.getInstance().token.addOnCompleteListener { task ->
            val token = if (task.isSuccessful) task.result else null
            if (token.isNullOrEmpty()) {
                Log.w(TAG, "no push token from Firebase")
                return@addOnCompleteListener
            }
            SyncProcess.io.execute { send(app, token) }
        }
    }

    /** Firebase gave this phone a new token. */
    fun newToken(context: Context, token: String) {
        val app = context.applicationContext
        SyncProcess.io.execute { send(app, token) }
    }

    /** Signing out, or the session ended: this phone's token is deleted at Firebase. The service drops its copy. */
    fun forget(context: Context) {
        val app = context.applicationContext
        app.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().clear().apply()
        if (available(app)) {
            runCatching { FirebaseMessaging.getInstance().deleteToken() }
        }
    }

    /** On [SyncProcess.io]. */
    private fun send(app: Context, token: String) {
        val prefs = app.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val hash = sha256(token)
        val now = System.currentTimeMillis()
        if (prefs.getString("sent", null) == hash && now - prefs.getLong("at", 0) < RESEND_MS) return
        try {
            SyncProcess.agent(app).setPushToken(token)
            prefs.edit().putString("sent", hash).putLong("at", now).apply()
        } catch (e: SyncException) {
            // Signed out, or no network: sent at the next start or the next new token.
            Log.w(TAG, "the push token was not sent: ${e.javaClass.simpleName}")
        }
    }

    private fun sha256(value: String): String =
        MessageDigest.getInstance("SHA-256").digest(value.toByteArray()).joinToString("") { "%02x".format(it) }
}
