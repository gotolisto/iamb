package com.gotolisto.iamb.sync

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.text.InputType
import android.text.format.DateUtils
import android.util.Log
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import com.gotolisto.iamb.APP_NAME
import com.gotolisto.iamb.Palette
import com.gotolisto.iamb.Plan
import com.gotolisto.iamb.Wool
import com.gotolisto.iamb.R
import com.gotolisto.iamb.Ui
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

    private val ui by lazy { Ui(this) }

    private fun dp(v: Float) = ui.dp(v)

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
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20f), dp(4f), dp(20f), dp(24f))
        }
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(8f), dp(8f), dp(8f), dp(4f))
        }
        bar.addView(ui.iconButton(R.drawable.ic_back, "Back") { finish() })
        bar.addView(ui.text("Account & sync", 17f, 700).apply { gravity = Gravity.CENTER }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        bar.addView(View(this), LinearLayout.LayoutParams(dp(44f), dp(44f)))
        body = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.addView(body)
        val scroll = ScrollView(this).apply {
            clipToPadding = false
            isVerticalScrollBarEnabled = false
            isFillViewport = true
            addView(column)
        }
        val stack = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        stack.addView(bar)
        stack.addView(scroll, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        stack.setOnApplyWindowInsetsListener { v, insets ->
            val (top, bottom) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.ime())
                bars.top to bars.bottom
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetTop to insets.systemWindowInsetBottom
            }
            v.setPadding(0, top, 0, bottom)
            insets
        }
        setContentView(stack)
        body.addView(ui.body("Reading the account…"), ui.matchWidth(top = 12f))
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
            // A Merino bought before signing in goes to the server now (PlanCheck, then PlayClaims).
            Plan.check(this)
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
            s == null -> body.addView(ui.body("Something went wrong. Try again."), ui.matchWidth(top = 12f))
            !s.configured -> body.addView(ui.body("Sync is not set up in this test build."), ui.matchWidth(top = 12f))
            s.signedIn -> signedIn(s)
            s.waitingForLink -> waiting(s)
            else -> signedOut()
        }
        message?.let {
            body.addView(ui.text(it, 14f, if (messageIsError) 600 else 400, if (messageIsError) Palette.ALERT else Palette.STONE), ui.matchWidth(top = 14f))
        }
    }

    /** The sync icon on butter, above a screen's heading. */
    private fun badge(): View = FrameLayout(this).apply {
        background = ui.shape(Palette.BUTTER, 16f)
        addView(ui.icon(R.drawable.ic_sync, Palette.INK, 26f), FrameLayout.LayoutParams(dp(26f), dp(26f), Gravity.CENTER))
    }

    private fun signedOut() {
        if (Plan.current(this) == Wool.LAMBSWOOL) {
            mostlyMerino()
            return
        }
        body.addView(badge(), LinearLayout.LayoutParams(dp(52f), dp(52f)).apply { topMargin = dp(8f) })
        body.addView(ui.title("Your snippets, everywhere you type"), ui.matchWidth(top = 16f))
        body.addView(ui.body("Sign in to have the same snippets on your computers and on this phone. Changes on either side arrive on the other."),
            ui.matchWidth(top = 8f))
        val email = ui.field("Email address").apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS
            imeOptions = EditorInfo.IME_ACTION_SEND
            isSingleLine = true
            contentDescription = "Email address"
        }
        body.addView(ui.fieldLabel("Email"))
        body.addView(email)
        val send = ui.primary("Email me a sign-in link") {
            val address = email.text.toString()
            run("Sending…") { agent -> agent.requestLink(address) to null }
        }.apply { isEnabled = !busy }
        email.setOnEditorActionListener { _, action, _ -> (action == EditorInfo.IME_ACTION_SEND).also { if (it) send.performClick() } }
        body.addView(send, ui.matchWidth(top = 14f).apply { height = dp(56f) })
        body.addView(ui.text("$APP_NAME emails you a link. Open it on this phone to finish signing in. No password is needed.", 13f, color = Palette.STONE),
            ui.matchWidth(top = 10f))
        val note = ui.card(16f)
        note.addView(ui.text("What signing in shares", 14f, 700))
        note.addView(ui.text(
            "Signing in stores all the snippets on this phone on $APP_NAME’s sync server. They are encrypted on the way " +
                "and on disk, but the server and the people who run it can read them. What you type, fill-in values " +
                "and your clipboard are never sent. The keyboard and the Accessibility service run apart from sync, " +
                "with no network code.",
            13f, color = Palette.BODY,
        ), ui.matchWidth(top = 4f))
        body.addView(note, ui.matchWidth(top = 20f))
    }

    /** On Lambswool: sync comes with Merino. */
    private fun mostlyMerino() {
        body.addView(FrameLayout(this).apply {
            background = ui.shape(Palette.BUTTER, 16f)
            addView(ImageView(this@AccountActivity).apply { setImageResource(Wool.MERINO.mark) }, FrameLayout.LayoutParams(dp(30f), dp(30f), Gravity.CENTER))
        }, LinearLayout.LayoutParams(dp(52f), dp(52f)).apply { topMargin = dp(8f) })
        body.addView(ui.title("Sync comes with Merino"), ui.matchWidth(top = 16f))
        body.addView(ui.body("With Merino, the same snippets are on your computers and on this phone, and every snippet is on. Lambswool keeps your snippets on this phone."),
            ui.matchWidth(top = 8f))
        body.addView(ui.primary("See plans") { Plan.open(this) }, ui.matchWidth(top = 18f).apply { height = dp(56f) })
    }

    override fun onResume() {
        super.onResume()
        // Back from the plans: Merino may have started.
        if (::body.isInitialized && status != null) render()
    }

    private fun waiting(s: AccountStatus) {
        body.addView(badge(), LinearLayout.LayoutParams(dp(52f), dp(52f)).apply { topMargin = dp(8f) })
        body.addView(ui.title("Check your email"), ui.matchWidth(top = 16f))
        body.addView(ui.body("$APP_NAME sent a sign-in link to ${s.email ?: "your address"}. Open it on this phone within 15 minutes."),
            ui.matchWidth(top = 8f))
        body.addView(ui.secondary("Use another address") {
            run("") { agent -> agent.cancelSignIn() to null }
        }.apply { isEnabled = !busy }, ui.matchWidth(top = 18f).apply { height = dp(52f) })
    }

    private fun signedIn(s: AccountStatus) {
        val card = ui.card()
        val who = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(14f), dp(14f), dp(14f), dp(14f))
        }
        val name = s.email ?: "your account"
        who.addView(ui.text(name.take(1).uppercase(), 16f, 700).apply {
            gravity = Gravity.CENTER
            background = ui.circle(Palette.SUN)
        }, LinearLayout.LayoutParams(dp(42f), dp(42f)).apply { marginEnd = dp(12f) })
        val words = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        words.addView(ui.text(name, 15f, 700))
        val last = s.lastSyncMs?.let {
            DateUtils.getRelativeTimeSpanString(it, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS).toString()
        }
        words.addView(ui.text(if (last == null) "Not synced yet" else "Synced $last", 13f, 600, Palette.BROWN))
        who.addView(words, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        card.addView(who)
        problemWords(s.problem)?.let {
            card.addView(ui.divider())
            card.addView(ui.text(it, 14f, 600, Palette.ALERT).apply { setPadding(dp(14f), dp(12f), dp(14f), dp(12f)) })
            if (s.problem == "plan") {
                card.addView(ui.quiet("See plans", Palette.BROWN) { Plan.open(this) }, ui.wrap().apply { marginStart = dp(4f) })
            }
        }
        body.addView(ui.title("Account & sync"), ui.matchWidth(top = 8f))
        body.addView(card, ui.matchWidth(top = 16f))
        body.addView(ui.primary(if (busy) "Syncing…" else "Sync now") {
            run("Syncing…") { agent ->
                val outcome = agent.syncNow()
                if (outcome.libraryChanged) SyncRequests.libraryChanged(this)
                agent.status() to null
            }
        }.apply { isEnabled = !busy }, ui.matchWidth(top = 18f).apply { height = dp(56f) })
        body.addView(ui.quiet("Sign out…", Palette.ALERT) { confirmSignOut() }.apply { isEnabled = !busy }, ui.wrap(top = 8f).apply {
            gravity = Gravity.CENTER_HORIZONTAL
            height = dp(48f)
        })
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
        is SyncException.Network -> "$APP_NAME could not reach the sync server. Check your connection and try again."
        is SyncException.LinkRefused ->
            "That link didn’t sign you in. It may have expired or been used already. Ask for a new one."
        is SyncException.CodeRefused -> "The sign-in could not be finished. Ask for a new link and open it on this phone."
        is SyncException.NoSignIn -> "The sign-in link was not opened within 15 minutes. Ask for a new one."
        is SyncException.SessionEnded -> "You were signed out by the sync server. Sign in again to keep syncing."
        is SyncException.UpgradeRequired -> "This version of $APP_NAME can no longer sync. Install the newest test build."
        is SyncException.SignedIn -> "This phone is signed in already."
        is SyncException.SignedOut -> "This phone is not signed in."
        is SyncException.NotConfigured -> "Sync is not set up in this test build."
        // Only a held lock is "busy"; anything else (a file or database error) is said as it is, in the few
        // content-free words the sync library gives, so a real fault is not hidden behind "busy".
        is SyncException.Library -> {
            val why = e.message.orEmpty().removePrefix("library: ").trim()
            if (why.contains("locked")) "The library is busy. Try again in a moment."
            else "The library could not be opened (${why.ifEmpty { "unknown error" }}). Try again, and tell us if it keeps happening."
        }
        is SyncException.Stopped -> if (e.message.orEmpty().contains("Plan")) PLAN_WORDS else STOPPED_WORDS
        else -> "Something went wrong. Try again."
    }

    private fun problemWords(code: String?): String? = when (code) {
        null -> null
        "network" -> "$APP_NAME could not reach the sync server. It will try again."
        "rate_limited" -> "The sync server asked $APP_NAME to wait. It will try again shortly."
        "upgrade_required" -> "This version of $APP_NAME can no longer sync. Install the newest test build."
        "plan" -> PLAN_WORDS
        "stopped" -> STOPPED_WORDS
        "library" -> "The library was busy. $APP_NAME will try again."
        else -> "The last sync failed. $APP_NAME will try again."
    }

    private companion object {
        const val TAG = "IambAccount"
        const val RETURN_ADDRESS = "com.gotolisto.iamb:/sign-in"
        const val PLAN_WORDS = "Sync comes with Merino. Your snippets stay on this phone; with Merino they sync again."
        const val STOPPED_WORDS = "Syncing stopped because of a problem with the server’s data. $APP_NAME will try again later."
    }
}
