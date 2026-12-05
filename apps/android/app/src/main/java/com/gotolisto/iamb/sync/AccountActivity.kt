package com.gotolisto.iamb.sync

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Typeface
import android.os.Build
import android.os.Bundle
import android.text.InputType
import android.text.format.DateUtils
import android.util.Log
import android.util.TypedValue
import android.view.View
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import uniffi.iamb_sync_ffi.AccountStatus
import uniffi.iamb_sync_ffi.SyncException

/**
 * Settings → Account, in the ":sync" process (ADR-0036 points 7 and 9), with the desktop's words: sign in with an
 * emailed link, see when the phone last synced, sync now, sign out. The link comes back here
 * (`com.gotolisto.iamb:/sign-in?code=…`); the code is traded for the session in this process only.
 */
class AccountActivity : Activity() {

    private lateinit var body: LinearLayout
    private var status: AccountStatus? = null
    private var busy = false
    private var message: String? = null
    private var messageIsError = false

    private val night get() =
        resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    private val muted get() = if (night) 0xFF9AA0A6.toInt() else 0xFF5F6368.toInt()
    private val alert get() = if (night) 0xFFF28B82.toInt() else 0xFFB3261E.toInt()

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

    /** Ends holding the live channel (ADR-0036 point 4); see [onStart]. */
    private var unbindLive: () -> Unit = {}

    /** While this screen shows, the ":sync" process holds the live channel: a change elsewhere shows up here soon. */
    override fun onStart() {
        super.onStart()
        unbindLive = SyncRequests.live(this)
    }

    override fun onStop() {
        unbindLive()
        unbindLive = {}
        super.onStop()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            @Suppress("DEPRECATION")
            window.setDecorFitsSystemWindows(false)
        }
        val pad = dp(20f)
        val column = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.addView(text("Account", 30f, bold = true).apply { setPadding(0, 0, 0, dp(12f)) })
        body = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.addView(body)
        val scroll = ScrollView(this).apply {
            clipToPadding = false
            addView(column)
        }
        scroll.setOnApplyWindowInsetsListener { v, insets ->
            val (top, bottom) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.ime())
                bars.top to bars.bottom
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetTop to insets.systemWindowInsetBottom
            }
            v.setPadding(pad, pad + top, pad, pad + bottom)
            insets
        }
        setContentView(scroll)
        body.addView(text("Reading the account…", 15f, color = muted))
        // A recreated screen (rotation) has handled its link already.
        if (savedInstanceState == null && handleLink(intent)) return
        refresh()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleLink(intent)
    }

    /** Finishes a sign-in when [intent] carries the link's return address. */
    private fun handleLink(intent: Intent?): Boolean {
        val link = intent?.data?.toString() ?: return false
        if (!link.startsWith(RETURN_ADDRESS)) return false
        run("Signing in…") { agent ->
            val signedIn = agent.finishSignIn(link)
            SyncRequests.periodic(this, true)
            SyncRequests.soon(this)
            Push.register(this)
            signedIn to "Signed in. Your snippets are syncing."
        }
        return true
    }

    private fun refresh() {
        SyncProcess.io.execute {
            val now = try {
                SyncProcess.agent(this).status()
            } catch (t: Throwable) {
                Log.e(TAG, "the account could not be read", t)
                null
            }
            runOnUiThread { status = now; render() }
        }
    }

    /** Runs [call] on the sync thread, then shows its status and message (or the error's words). */
    private fun run(working: String, call: (uniffi.iamb_sync_ffi.SyncAgent) -> Pair<AccountStatus, String?>) {
        busy = true
        message = working.ifEmpty { null }
        messageIsError = false
        render()
        SyncProcess.io.execute {
            var failed = true
            val result: Pair<AccountStatus?, String?> = try {
                val agent = SyncProcess.agent(this)
                try {
                    call(agent).also { failed = false }
                } catch (e: SyncException) {
                    agent.status() to words(e)
                }
            } catch (t: Throwable) {
                Log.e(TAG, "the account call failed", t)
                status to "Something went wrong. Try again."
            }
            val (next, said) = result
            runOnUiThread {
                busy = false
                status = next
                message = said
                messageIsError = failed
                render()
            }
        }
    }

    private fun render() {
        body.removeAllViews()
        val s = status
        when {
            s == null -> body.addView(text("Something went wrong. Try again.", 15f))
            !s.configured -> body.addView(text("Sync is not set up in this test build.", 15f))
            s.signedIn -> signedIn(s)
            s.waitingForLink -> waiting(s)
            else -> signedOut()
        }
        message?.let { body.addView(text(it, 14f, color = if (messageIsError) alert else muted).apply { setPadding(0, dp(12f), 0, 0) }) }
    }

    private fun signedOut() {
        body.addView(paragraph("Sign in to have the same snippets on your computers and on this phone."))
        body.addView(paragraph(
            "Signing in stores all the snippets on this phone on Iamb’s sync server. They are encrypted on the way " +
                "and on disk, but the server and the people who run it can read them. What you type, fill-in values " +
                "and your clipboard are never sent. The keyboard and the Accessibility service run apart from sync, " +
                "with no network code.",
            muted,
        ))
        val email = EditText(this).apply {
            hint = "Email address"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
            imeOptions = EditorInfo.IME_ACTION_SEND
            isSingleLine = true
        }
        body.addView(email)
        val send = button("Email me a sign-in link") {
            val address = email.text.toString()
            run("Sending…") { agent -> agent.requestLink(address) to null }
        }
        email.setOnEditorActionListener { _, action, _ -> (action == EditorInfo.IME_ACTION_SEND).also { if (it) send.performClick() } }
        body.addView(send, wrap())
        body.addView(paragraph("Iamb emails you a link. Open it on this phone to finish signing in. No password is needed.", muted))
    }

    private fun waiting(s: AccountStatus) {
        body.addView(text("Check your email", 18f, bold = true))
        body.addView(paragraph(
            "Iamb sent a sign-in link to ${s.email ?: "your address"}. Open it on this phone within 15 minutes.",
        ))
        body.addView(button("Use another address") {
            run("") { agent -> agent.cancelSignIn() to null }
        }, wrap())
    }

    private fun signedIn(s: AccountStatus) {
        body.addView(text("Signed in as", 14f, color = muted))
        body.addView(text(s.email ?: "your account", 17f, bold = true).apply { setPadding(0, 0, 0, dp(10f)) })
        val last = s.lastSyncMs?.let {
            DateUtils.formatDateTime(this, it, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME)
        } ?: "Not yet"
        body.addView(text("Last synced: $last", 15f))
        problemWords(s.problem)?.let { body.addView(text(it, 14f, color = alert).apply { setPadding(0, dp(6f), 0, 0) }) }
        body.addView(button(if (busy) "Syncing…" else "Sync now") {
            run("Syncing…") { agent ->
                val outcome = agent.syncNow()
                if (outcome.libraryChanged) SyncRequests.libraryChanged(this)
                agent.status() to null
            }
        }, wrap())
        body.addView(button("Sign out…") { confirmSignOut() }, wrap())
    }

    private fun confirmSignOut() {
        AlertDialog.Builder(this)
            .setTitle("Sign out of sync?")
            .setMessage(
                "This phone stops syncing. Your snippets stay on this phone, and on the server for your other " +
                    "devices. Snippets from folders others shared with you are removed from this phone.",
            )
            .setNegativeButton("Cancel", null)
            .setPositiveButton("Sign out") { _, _ ->
                run("Signing out…") { agent ->
                    SyncRequests.periodic(this, false)
                    val out = try {
                        // The service's copy of the push token goes first (signOut), then Firebase's.
                        agent.signOut()
                    } finally {
                        Push.forget(this)
                        SyncRequests.libraryChanged(this)
                    }
                    out to null
                }
            }
            .show()
    }

    private fun words(e: SyncException): String = when (e) {
        is SyncException.InvalidEmail -> "That doesn’t look like an email address."
        is SyncException.RateLimited -> "Too many sign-in emails were sent. Wait a few minutes and try again."
        is SyncException.Refused -> "The sync server refused this address."
        is SyncException.Network -> "Iamb could not reach the sync server. Check your connection and try again."
        is SyncException.LinkRefused ->
            "That link didn’t sign you in. It may have expired or been used already. Ask for a new one."
        is SyncException.CodeRefused -> "The sign-in could not be finished. Ask for a new link and open it on this phone."
        is SyncException.NoSignIn -> "The sign-in link was not opened within 15 minutes. Ask for a new one."
        is SyncException.SessionEnded -> "You were signed out by the sync server. Sign in again to keep syncing."
        is SyncException.UpgradeRequired -> "This version of Iamb can no longer sync. Install the newest test build."
        is SyncException.SignedIn -> "This phone is signed in already."
        is SyncException.SignedOut -> "This phone is not signed in."
        is SyncException.NotConfigured -> "Sync is not set up in this test build."
        is SyncException.Library -> "The library is busy. Try again in a moment."
        else -> "Something went wrong. Try again."
    }

    private fun problemWords(code: String?): String? = when (code) {
        null -> null
        "network" -> "Iamb could not reach the sync server. It will try again."
        "rate_limited" -> "The sync server asked Iamb to wait. It will try again shortly."
        "upgrade_required" -> "This version of Iamb can no longer sync. Install the newest test build."
        "stopped" -> "Syncing stopped because of a problem with the server’s data. Iamb will try again later."
        "library" -> "The library was busy. Iamb will try again."
        else -> "The last sync failed. Iamb will try again."
    }

    private fun wrap() = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT)

    private fun button(label: String, onTap: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        isEnabled = !busy
        setOnClickListener { onTap() }
    }

    private fun paragraph(value: String, color: Int? = null): View =
        text(value, 15f, color = color).apply { setPadding(0, 0, 0, dp(10f)) }

    private fun text(value: String, sp: Float, bold: Boolean = false, color: Int? = null) = TextView(this).apply {
        text = value
        setTextSize(TypedValue.COMPLEX_UNIT_SP, sp)
        if (bold) setTypeface(typeface, Typeface.BOLD)
        if (color != null) setTextColor(color)
    }

    private companion object {
        const val TAG = "IambAccount"
        const val RETURN_ADDRESS = "com.gotolisto.iamb:/sign-in"
    }
}
