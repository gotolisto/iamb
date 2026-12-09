package com.gotolisto.iamb

import android.content.Context
import android.os.Build
import android.os.Bundle
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout

/**
 * The welcome pages: what the app does (WELCOME), turning on the Accessibility service with what it can and cannot
 * see, shown before the user turns it on (TURN_ON, ADR-0035 rule 8), and trying it in a practice box (TRY). The
 * first time, the three pages run in order over the home screen. With [PAGE] one page opens on its own: TURN_ON
 * from the home screen's status pill and Settings, TRY from the "Try it" tab.
 */
internal class OnboardingActivity : Screen() {

    private var page = WELCOME
    private var flow = true
    private var stopListening: (() -> Unit)? = null
    private var showRestrictedHelp = false
    private var celebrated = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        flow = !intent.hasExtra(PAGE)
        page = savedInstanceState?.getInt(PAGE) ?: intent.getIntExtra(PAGE, WELCOME)
        if (flow) markWelcomed(this)
        stopListening = Library.onChange { if (page == TRY) render() }
        Library.changed(this)
        render()
    }

    override fun onResume() {
        super.onResume()
        if (page == TURN_ON || page == TRY) render()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt(PAGE, page)
    }

    override fun onDestroy() {
        stopListening?.invoke()
        stopListening = null
        super.onDestroy()
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() = back()

    private fun back() {
        if (flow && page > WELCOME) go(page - 1) else finish()
    }

    private fun go(next: Int) {
        page = next
        celebrated = false
        showRestrictedHelp = false
        render()
    }

    override fun imported() = render()

    private fun render() {
        when (page) {
            WELCOME -> welcome()
            TURN_ON -> turnOn()
            else -> tryIt()
        }
    }

    /** "Step 2 of 3" with Back and Later, in the flow; just Back on its own. */
    private fun stepBar(step: Int): View {
        val later = if (flow && step < 3) ui.quiet("Later", Palette.STONE) { go(page + 1) } else null
        return topBar(if (flow) "Step $step of 3" else "", ::back, later).also {
            (it as LinearLayout).getChildAt(1).let { title -> (title as android.widget.TextView).apply {
                setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 13f)
                setTextColor(Palette.STONE)
            } }
        }
    }

    private fun dots(current: Int): View = row().apply {
        gravity = Gravity.CENTER
        contentDescription = "Step ${current + 1} of 3"
        for (i in 0 until 3) {
            val on = i == current
            addView(View(this@OnboardingActivity).apply { background = ui.shape(if (on) Palette.INK else 0xFFD9CFBA.toInt(), 3f) },
                LinearLayout.LayoutParams(dp(if (on) 22f else 6f), dp(6f)).apply { marginStart = dp(3f); marginEnd = dp(3f) })
        }
    }

    private fun footer(vararg views: View): LinearLayout = column().apply {
        setPadding(dp(24f), dp(10f), dp(24f), dp(16f))
        views.forEach { addView(it) }
    }

    // ---- 1. welcome ----

    private fun welcome() {
        val content = column()
        val head = row()
        head.addView(ImageView(this).apply { setImageResource(R.drawable.logo_lamb_compact) }, LinearLayout.LayoutParams(dp(40f), dp(40f)).apply { marginEnd = dp(8f) })
        head.addView(ui.text(APP_NAME, 22f, 800).apply { letterSpacing = -0.02f }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        head.addView(ui.quiet("Sign in", Palette.OCHRE) { alreadyUser() })
        content.addView(head)

        val hero = ui.card(20f).apply { elevation = dp(2f).toFloat() }
        hero.addView(example("brb", "Be right back, give me five minutes!", sunny = true))
        hero.addView(ui.divider(), ui.matchWidth(top = 14f, bottom = 14f))
        hero.addView(example(";sig", "Best regards,\nAlex Rivera", sunny = false))
        content.addView(hero, ui.matchWidth(top = 26f))

        content.addView(ui.text("Type a few letters.\nGet the whole thing.", 30f, 800).apply { letterSpacing = -0.03f }, ui.matchWidth(top = 30f))
        content.addView(ui.body("Save the emails, addresses, links and replies you type every day. Type the short version in any app and $APP_NAME fills in the rest.", 16f),
            ui.matchWidth(top = 10f))

        showScreen(content, footer = footer(
            dots(0).also { it.layoutParams = ui.matchWidth(bottom = 16f) },
            ui.primary("Get started") { go(TURN_ON) },
            ui.quiet("I already use $APP_NAME on a computer") { alreadyUser() }.apply {
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(48f)).apply { topMargin = dp(6f) }
            },
        ), sidePadding = 24f)
    }

    /** "You type [brb]" over "lambexpand writes …" in a bubble. */
    private fun example(abbreviation: String, result: String, sunny: Boolean): View {
        val box = column()
        val typed = row()
        typed.addView(ui.text("You type", 13f, 600, Palette.STONE), LinearLayout.LayoutParams(dp(84f), ViewGroup.LayoutParams.WRAP_CONTENT))
        typed.addView(ui.abbreviation(abbreviation, sp = 15f))
        box.addView(typed)
        val wrote = row().apply { gravity = Gravity.TOP }
        wrote.addView(ui.text("It writes", 13f, 600, Palette.STONE).apply { setPadding(0, dp(10f), 0, 0) },
            LinearLayout.LayoutParams(dp(84f), ViewGroup.LayoutParams.WRAP_CONTENT))
        wrote.addView(ui.text(result, 15f, 500).apply {
            background = GradientBubble.make(if (sunny) Palette.SUN else 0xFFF3EDE0.toInt(), ui)
            setPadding(dp(14f), dp(10f), dp(14f), dp(10f))
        }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        box.addView(wrote, ui.matchWidth(top = 10f))
        return box
    }

    private fun alreadyUser() {
        openAccount()
        finish()
    }

    // ---- 2. turn it on ----

    private fun turnOn() {
        markDisclosureSeen(this)
        val setup = Setup.read(this)
        val content = column()

        content.addView(FrameLayout(this).apply {
            background = ui.shape(Palette.BUTTER, 16f)
            addView(ui.icon(R.drawable.ic_shield, Palette.INK, 26f), FrameLayout.LayoutParams(dp(26f), dp(26f), Gravity.CENTER))
        }, LinearLayout.LayoutParams(dp(52f), dp(52f)).apply { topMargin = dp(4f) })
        content.addView(ui.title("One switch, and it works in every app"), ui.matchWidth(top = 16f))
        content.addView(ui.body("It works with the keyboard you already use. Android keeps the switch under Accessibility, where apps may swap text."),
            ui.matchWidth(top = 8f))

        val see = ui.card().apply { setPadding(dp(16f), dp(6f), dp(16f), dp(8f)) }
        see.addView(ui.section("What $APP_NAME can see").apply { setPadding(0, dp(10f), 0, dp(2f)) })
        promise(see, "Only the word before your cursor", "in the box you are typing in", divider = true)
        promise(see, "Never passwords", "or anything else on your screen", divider = true)
        promise(see, "Nothing is kept or sent.", "This part of $APP_NAME has no internet access at all", divider = false)
        content.addView(see, ui.matchWidth(top = 18f))

        if (setup.serviceOn) {
            val done = row().apply {
                background = ui.shape(Palette.BUTTER, 16f)
                setPadding(dp(14f), dp(12f), dp(14f), dp(12f))
            }
            done.addView(ui.icon(R.drawable.ic_check, Palette.INK, 22f).apply { (layoutParams as LinearLayout.LayoutParams).marginEnd = dp(10f) })
            done.addView(ui.text(
                if (setup.keyboardChosen) "It's on. It is paused while the $APP_NAME keyboard is your keyboard: that one expands by itself."
                else "It's on. Snippets now expand in every app.",
                15f, 600, Palette.BROWN,
            ), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            content.addView(done, ui.matchWidth(top = 18f))
        } else {
            val steps = column()
            listOf("Tap <b>Open settings</b> below", "Find <b>$APP_NAME</b> under Installed apps or Downloaded apps", "Switch it on, then come back here")
                .forEachIndexed { i, words ->
                    val line = row()
                    line.addView(ui.text("${i + 1}", 13f, 700, Palette.CARD).apply {
                        gravity = Gravity.CENTER
                        background = ui.circle(Palette.INK)
                    }, LinearLayout.LayoutParams(dp(26f), dp(26f)).apply { marginEnd = dp(12f) })
                    @Suppress("DEPRECATION")
                    line.addView(ui.text(android.text.Html.fromHtml(words), 15f), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
                    steps.addView(line, ui.matchWidth(bottom = 8f))
                }
            content.addView(steps, ui.matchWidth(top = 18f))

            // Android 13+ blocks Accessibility for apps installed from a file until the user allows it.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                if (showRestrictedHelp) {
                    val help = ui.card(16f)
                    help.addView(ui.text("Greyed out in the list?", 15f, 700))
                    help.addView(ui.body("Android blocks this for apps installed from a file until you allow it: open App info, tap ⋮ (top right), choose Allow restricted settings, then try again.", 14f),
                        ui.matchWidth(top = 4f, bottom = 12f))
                    help.addView(ui.secondary("Open App info") { openAppInfo() })
                    content.addView(help, ui.matchWidth(top = 8f))
                } else {
                    content.addView(ui.quiet("$APP_NAME is greyed out in the list?", Palette.OCHRE) {
                        showRestrictedHelp = true
                        render()
                    }.apply { layoutParams = ui.wrap(top = 2f) })
                }
            }
        }

        val main = when {
            setup.serviceOn && flow -> ui.primary("Continue") { go(TRY) }
            setup.serviceOn -> ui.primary("Done") { finish() }
            else -> ui.primary("Open settings") { openAccessibilitySettings() }.apply {
                setCompoundDrawablesRelativeWithIntrinsicBounds(0, 0, R.drawable.ic_open, 0)
                compoundDrawableTintList = android.content.res.ColorStateList.valueOf(Palette.INK)
            }
        }
        val bottom = if (flow) footer(dots(1).also { it.layoutParams = ui.matchWidth(bottom = 14f) }, main) else footer(main)
        showScreen(content, header = stepBar(2), footer = bottom, sidePadding = 24f)
    }

    private fun promise(card: LinearLayout, strong: String, rest: String, divider: Boolean) {
        val line = row().apply {
            gravity = Gravity.TOP
            setPadding(0, dp(10f), 0, dp(10f))
        }
        line.addView(ui.icon(R.drawable.ic_check, Palette.INK, 20f).apply {
            (layoutParams as LinearLayout.LayoutParams).apply { marginEnd = dp(12f); topMargin = dp(1f) }
        })
        @Suppress("DEPRECATION")
        line.addView(ui.text(android.text.Html.fromHtml("<b>${android.text.TextUtils.htmlEncode(strong)}</b> ${android.text.TextUtils.htmlEncode(rest)}"), 15f),
            LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        card.addView(line)
        if (divider) card.addView(ui.divider())
    }

    // ---- 3. try it ----

    private fun tryIt() {
        val setup = Setup.read(this)
        val snippets = Library.snippets.orEmpty().filter { it.enabled }
        val content = column()

        val pill = if (setup.working) ui.pill("$APP_NAME is on", Ui.Tone.ON) else ui.pill("Off · tap to turn on", Ui.Tone.OFF)
        if (!setup.working) {
            pill.isClickable = true
            pill.setOnClickListener { go(TURN_ON) }
        }
        content.addView(pill, ui.wrap(top = if (flow) 0f else 16f))
        content.addView(ui.title("Give it a try"), ui.matchWidth(top = 14f))

        if (snippets.isEmpty()) {
            content.addView(ui.body("You have no snippets yet. Add four examples to practise with (brb, omw, dd, sig); you can delete them later."),
                ui.matchWidth(top = 8f, bottom = 14f))
            content.addView(ui.primary("Add 4 example snippets") { addExamples() })
        } else {
            content.addView(ui.body("Tap one, then type a space. Your keyboard, your usual typing."), ui.matchWidth(top = 8f))
            val chips = FlowLayout(this, dp(8f))
            content.addView(chips, ui.matchWidth(top = 14f))
            val practice = ui.field("Type an abbreviation and a space…").apply {
                inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
                isSingleLine = false
                minLines = 3
                gravity = Gravity.TOP or Gravity.START
                contentDescription = "Practice here"
            }
            for (s in snippets.take(4)) {
                chips.addView(ui.abbreviation(s.abbreviation, sp = 14f).apply {
                    background = ui.pressable(ui.shape(Palette.CARD, 10f, 0xFFF0DCA0.toInt(), 1f), 10f)
                    setPadding(dp(12f), dp(9f), dp(12f), dp(9f))
                    isClickable = true
                    isFocusable = true
                    contentDescription = "Put ${s.abbreviation} in the practice box"
                    setOnClickListener {
                        val before = practice.text.toString()
                        val glue = if (before.isEmpty() || before.last().isWhitespace()) "" else " "
                        practice.append(glue + s.abbreviation)
                        practice.requestFocus()
                        practice.setSelection(practice.text.length)
                        (getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showSoftInput(practice, 0)
                    }
                })
            }
            content.addView(ui.fieldLabel("Practice here"))
            content.addView(practice)
            val win = row().apply {
                background = ui.shape(Palette.SUN, 14f)
                setPadding(dp(14f), dp(11f), dp(14f), dp(11f))
                visibility = if (celebrated) View.VISIBLE else View.GONE
            }
            win.addView(ui.icon(R.drawable.ic_sparkle, Palette.INK, 18f).apply { (layoutParams as LinearLayout.LayoutParams).marginEnd = dp(10f) })
            win.addView(ui.text("That's it. It works the same in every app.", 14f, 700), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            content.addView(win, ui.matchWidth(top = 10f))
            // An expansion replaces a few typed letters with many at once: celebrate the first one.
            practice.addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                    if (!celebrated && before >= 1 && count - before >= 3) {
                        celebrated = true
                        win.visibility = View.VISIBLE
                    }
                }
                override fun afterTextChanged(s: Editable?) = Unit
            })
            content.addView(ui.text("Password boxes never expand. If your keyboard autocorrects an abbreviation (omw → now), add it to your keyboard's dictionary.",
                13f, color = Palette.STONE), ui.matchWidth(top = 12f))
        }

        content.addView(ui.section("Now bring your own"), ui.matchWidth(top = 8f))
        content.addView(choice(R.drawable.ic_plus, Palette.BUTTER, "Write a snippet", "Takes about 20 seconds") { openEditor() })
        content.addView(choice(R.drawable.ic_download, Palette.DIVIDER, "Import from my computer", "Or sign in under Settings to sync") { pickLibraryFile() },
            ui.matchWidth(top = 8f))

        if (flow) {
            showScreen(content, header = stepBar(3), footer = footer(
                dots(2).also { it.layoutParams = ui.matchWidth(bottom = 14f) },
                ui.primary("Go to my snippets") { finish() },
            ), sidePadding = 24f)
        } else {
            showScreen(content, footer = tabs(Tab.TRY))
        }
    }

    private fun choice(icon: Int, tint: Int, title: String, detail: String, onTap: () -> Unit): View {
        val line = row().apply {
            background = ui.pressable(ui.shape(Palette.CARD, 16f), 16f)
            setPadding(dp(14f), dp(12f), dp(14f), dp(12f))
            isClickable = true
            isFocusable = true
            setOnClickListener { onTap() }
        }
        line.addView(FrameLayout(this).apply {
            background = ui.shape(tint, 12f)
            addView(ui.icon(icon, Palette.INK, 20f), FrameLayout.LayoutParams(dp(20f), dp(20f), Gravity.CENTER))
        }, LinearLayout.LayoutParams(dp(40f), dp(40f)).apply { marginEnd = dp(12f) })
        val words = column()
        words.addView(ui.text(title, 15f, 700))
        words.addView(ui.text(detail, 13f, color = Palette.STONE))
        line.addView(words, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        line.addView(ui.icon(R.drawable.ic_chevron, Palette.STONE, 18f))
        return line
    }

    companion object {
        /** Which page to open on its own (an Int: [WELCOME], [TURN_ON] or [TRY]). Absent: the whole flow. */
        const val PAGE = "com.gotolisto.iamb.extra.PAGE"
        const val WELCOME = 0
        const val TURN_ON = 1
        const val TRY = 2

        private const val PREFS = "onboarding"
        private const val WELCOMED = "welcomed"

        /** Whether the welcome pages have been shown on this phone. */
        fun welcomed(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(WELCOMED, false)

        private const val DISCLOSURE_SEEN = "disclosure_seen"

        /**
         * Whether this page's account of what the service reads (ADR-0035 rule 8) has been shown on this phone. Only
         * then may the app send the person straight to Android's Accessibility settings.
         */
        fun disclosureSeen(context: Context) =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(DISCLOSURE_SEEN, false)

        private fun markDisclosureSeen(context: Context) =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(DISCLOSURE_SEEN, true).apply()

        private fun markWelcomed(context: Context) =
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(WELCOMED, true).apply()
    }
}

/** A chat bubble: round corners, the bottom-left one small, like the design's "it writes" bubbles. */
internal object GradientBubble {
    fun make(color: Int, ui: Ui) = android.graphics.drawable.GradientDrawable().apply {
        setColor(color)
        val big = ui.dp(18f).toFloat()
        val small = ui.dp(6f).toFloat()
        cornerRadii = floatArrayOf(big, big, big, big, big, big, small, small)
    }
}
