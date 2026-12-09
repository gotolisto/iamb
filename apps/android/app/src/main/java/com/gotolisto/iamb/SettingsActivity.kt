package com.gotolisto.iamb

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout

/**
 * Settings: the account and sync (the Account screen runs in the sync process and is started by name), where
 * snippets expand on this phone (the Accessibility service, the lambexpand keyboard, the text menu), importing,
 * the examples, and what the app can see. Runs in the main process; no network.
 */
internal class SettingsActivity : Screen() {

    private lateinit var content: LinearLayout

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        content = column()
        showScreen(content, footer = tabs(Tab.SETTINGS))
        render()
    }

    override fun onResume() {
        super.onResume()
        render()
    }

    // The keyboard picker is a dialog: the screen gets focus back when it closes, without onResume.
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) render()
    }

    private fun render() {
        content.removeAllViews()
        val setup = Setup.read(this)
        content.addView(ui.title("Settings"))
        content.addView(planCard(), ui.matchWidth(top = 16f))

        content.addView(ui.section("Account & sync"))
        val account = ui.card()
        val syncTag = if (Plan.current(this) == Wool.LAMBSWOOL && !com.gotolisto.iamb.sync.SyncRequests.signedIn(this)) ui.tag("Merino", false) else null
        account.addView(item(R.drawable.ic_sync, "Account and sync", "Sign in to have the same snippets on your computers and this phone", syncTag) { openAccount() })
        content.addView(account, ui.matchWidth())

        content.addView(ui.section("Where snippets expand"))
        val ways = ui.card()
        ways.addView(item(
            R.drawable.ic_sparkle, "With your keyboard",
            when {
                setup.serviceOn && setup.keyboardChosen -> "Paused while the $APP_NAME keyboard is your keyboard"
                setup.serviceOn -> "Recommended · through Accessibility"
                else -> "Recommended · turn it on in Accessibility"
            },
            ui.tag(if (setup.serviceOn) "On" else "Off", setup.serviceOn),
        ) {
            startActivity(Intent(this, OnboardingActivity::class.java).putExtra(OnboardingActivity.PAGE, OnboardingActivity.TURN_ON))
        })
        ways.addView(ui.divider())
        val (keyboardTag, keyboardDetail) = when {
            setup.keyboardChosen -> "Active" to "It is your keyboard now; its 🌐 key switches back"
            setup.keyboardOn -> "Choose" to "Turned on. Tap to make it your keyboard"
            else -> "Set up" to "If you'd rather switch keyboards"
        }
        ways.addView(item(R.drawable.ic_keyboard, "$APP_NAME keyboard", keyboardDetail, ui.tag(keyboardTag, setup.keyboardChosen)) {
            if (setup.keyboardOn) {
                (getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showInputMethodPicker()
            } else {
                startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
            }
        })
        ways.addView(ui.divider())
        ways.addView(item(R.drawable.ic_select, "Text menu", "Select text, then tap $APP_NAME next to Copy and Paste (it may be under ⋮)", ui.tag("Always on", true), null))
        content.addView(ways, ui.matchWidth())

        content.addView(ui.section("Your snippets"))
        val more = ui.card()
        more.addView(item(R.drawable.ic_download, "Import from a computer", "A library file exported from $APP_NAME (.json) or a CSV file", null) { pickLibraryFile() })
        more.addView(ui.divider())
        more.addView(item(R.drawable.ic_plus, "Add example snippets", "brb, omw, dd and sig, to try things out", null) { addExamples() })
        content.addView(more, ui.matchWidth())

        content.addView(ui.section("About"))
        val about = ui.card()
        about.addView(item(R.drawable.ic_shield, "Privacy: what $APP_NAME can see", null, null) {
            startActivity(Intent(this, OnboardingActivity::class.java).putExtra(OnboardingActivity.PAGE, OnboardingActivity.TURN_ON))
        })
        about.addView(ui.divider())
        about.addView(item(R.drawable.ic_star, "Show the welcome again", null, null) {
            startActivity(Intent(this, OnboardingActivity::class.java))
        })
        content.addView(about, ui.matchWidth())

        val version = runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull() ?: "?"
        content.addView(ui.text(
            "$APP_NAME $version\nThe keyboard and the Accessibility service have no network code. Only sync, after you sign in, uses the network, in a separate part of the app.",
            12f, color = Palette.STONE,
        ).apply { gravity = Gravity.CENTER }, ui.matchWidth(top = 18f))
    }

    /** The plan: Lambswool with how many snippets are on, or Merino; both lead to the plans. */
    private fun planCard(): View {
        val wool = Plan.current(this)
        val card = ui.card(14f).apply {
            background = ui.pressable(ui.shape(Palette.CARD, 20f), 20f)
            isClickable = true
            isFocusable = true
            setOnClickListener { Plan.open(this@SettingsActivity) }
        }
        val top = row()
        top.addView(FrameLayout(this).apply {
            background = ui.shape(if (wool == Wool.MERINO) Palette.BUTTER else Palette.CREAM, 14f)
            addView(ImageView(this@SettingsActivity).apply { setImageResource(wool.mark) }, FrameLayout.LayoutParams(dp(28f), dp(28f), Gravity.CENTER))
        }, LinearLayout.LayoutParams(dp(44f), dp(44f)).apply { marginEnd = dp(12f) })
        val words = column()
        val on = Library.snippets?.count { it.enabled } ?: 0
        if (wool == Wool.MERINO) {
            words.addView(ui.text("Merino", 16f, 800))
            words.addView(ui.text("Every snippet on, and sync", 13f, color = Palette.STONE))
        } else {
            words.addView(ui.text("Lambswool · Free", 16f, 800))
            words.addView(ui.text("${minOf(on, Plan.FREE_ON)} of ${Plan.FREE_ON} snippets on", 13f, color = Palette.STONE))
        }
        top.addView(words, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        top.addView(ui.text(if (wool == Wool.MERINO) "Manage" else "See plans", 13f, 700).apply {
            background = ui.shape(if (wool == Wool.MERINO) Palette.CREAM else Palette.SUN, 999f)
            setPadding(dp(12f), dp(7f), dp(12f), dp(7f))
        })
        card.addView(top)
        if (wool == Wool.LAMBSWOOL) {
            val share = (minOf(on, Plan.FREE_ON).toFloat() / Plan.FREE_ON).coerceIn(0f, 1f)
            val bar = LinearLayout(this).apply { background = ui.shape(Palette.DIVIDER, 4f) }
            bar.addView(View(this).apply { background = ui.shape(if (on >= Plan.FREE_ON) Palette.ALERT else Palette.AMBER, 4f) },
                LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, share))
            bar.addView(View(this), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1f - share))
            card.addView(bar, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(8f)).apply { topMargin = dp(12f) })
        }
        return card
    }

    /** A settings row: an icon, a title with an optional line under it, and a tag or a chevron on the right. */
    private fun item(icon: Int, title: String, detail: String?, end: View?, onTap: (() -> Unit)?): View {
        val line = row().apply {
            setPadding(dp(14f), dp(12f), dp(14f), dp(12f))
            minimumHeight = dp(56f)
            if (onTap != null) {
                background = ui.rowRipple()
                isClickable = true
                isFocusable = true
                setOnClickListener { onTap() }
            }
        }
        line.addView(FrameLayout(this).apply {
            background = ui.shape(Palette.CREAM, 10f)
            addView(ui.icon(icon, Palette.INK, 18f), FrameLayout.LayoutParams(dp(18f), dp(18f), Gravity.CENTER))
        }, LinearLayout.LayoutParams(dp(34f), dp(34f)).apply { marginEnd = dp(12f) })
        val words = column()
        words.addView(ui.text(title, 15f, 700))
        if (detail != null) words.addView(ui.text(detail, 13f, color = Palette.STONE))
        line.addView(words, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        when {
            end != null -> line.addView(end, LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { marginStart = dp(10f) })
            onTap != null -> line.addView(ui.icon(R.drawable.ic_chevron, Palette.STONE, 18f).apply {
                (layoutParams as LinearLayout.LayoutParams).marginStart = dp(8f)
            })
        }
        return line
    }
}
