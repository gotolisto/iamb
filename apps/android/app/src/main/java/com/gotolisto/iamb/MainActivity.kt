package com.gotolisto.iamb

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/**
 * The test build's only screen: a setup checklist that shows what is done (keyboard turned on, keyboard
 * chosen), the snippets to try, and fields to try them in.
 */
class MainActivity : Activity() {

    private lateinit var enableStep: Step
    private lateinit var chooseStep: Step

    /** One setup step: a number or a check, a title, a line of detail, and its button. */
    private class Step(val badge: TextView, val detail: TextView, val button: Button)

    private val night get() =
        resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    private val accent get() = if (night) 0xFF5EC4B6.toInt() else 0xFF0F766E.toInt()
    private val muted get() = if (night) 0xFF9AA0A6.toInt() else 0xFF5F6368.toInt()
    private val card get() = if (night) 0xFF26282B.toInt() else 0xFFF1F3F4.toInt()

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Draw edge to edge on every version that can (Android 15 does it anyway), and pad for the bars below.
        // (Deprecated on 15 only because 15 always does it.)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            @Suppress("DEPRECATION")
            window.setDecorFitsSystemWindows(false)
        }
        val column = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val pad = dp(20f)

        column.addView(text("Iamb", 30f, bold = true))
        val version = runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull() ?: "?"
        column.addView(text("Snippet keyboard · test build $version", 14f, color = muted).apply { setPadding(0, 0, 0, dp(20f)) })

        enableStep = step(column, "1", "Turn on the Iamb keyboard", "Open settings") {
            startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
        }
        chooseStep = step(column, "2", "Switch to Iamb", "Choose keyboard") {
            (getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showInputMethodPicker()
        }

        column.addView(heading("Try it"))
        column.addView(field("Message: type brb and a space", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES))
        column.addView(field("Search box: Enter says Search", InputType.TYPE_CLASS_TEXT, EditorInfo.IME_ACTION_SEARCH))
        column.addView(field("Password: snippets never expand here", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD))

        column.addView(heading("Snippets in this build"))
        for (s in Snippets.all) {
            val row = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL; setPadding(0, dp(6f), 0, dp(6f)) }
            row.addView(text(s.abbreviation, 16f, bold = true, color = accent).apply {
                typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
                minWidth = dp(56f)
            })
            row.addView(text("→  ${s.shown}", 16f), LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            column.addView(row)
        }
        column.addView(text(
            "Type the abbreviation, then a space or punctuation. Backspace right after does not undo yet. " +
                "Everything stays on this phone: the app has no internet access.",
            13f, color = muted,
        ).apply { setPadding(0, dp(16f), 0, 0) })

        val scroll = ScrollView(this).apply {
            clipToPadding = false
            addView(column)
        }
        // Edge to edge (Android 15): keep content clear of the status bar, the navigation bar and the keyboard.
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
    }

    override fun onResume() {
        super.onResume()
        refreshSteps()
    }

    // The keyboard picker is a dialog: the screen gets focus back when it closes, without onResume.
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) refreshSteps()
    }

    private fun refreshSteps() {
        val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        val enabled = imm.enabledInputMethodList.any { it.packageName == packageName }
        val chosen = Settings.Secure.getString(contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)
            ?.startsWith("$packageName/") == true
        show(enableStep, "1", enabled, if (enabled) "Done." else "In the list, switch Iamb on and accept the warning.", true)
        show(chooseStep, "2", chosen,
            when {
                chosen -> "Done. Iamb is your keyboard now; the 🌐 key switches back."
                enabled -> "Pick Iamb in the list."
                else -> "Turn it on first."
            },
            enabled,
        )
    }

    private fun show(step: Step, number: String, done: Boolean, detail: String, available: Boolean) {
        step.badge.text = if (done) "✓" else number
        step.badge.background = circle(if (done) accent else muted)
        step.detail.text = detail
        step.button.visibility = if (done) View.GONE else View.VISIBLE
        step.button.isEnabled = available
    }

    private fun step(parent: LinearLayout, number: String, title: String, action: String, onTap: () -> Unit): Step {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(14f), dp(14f), dp(14f), dp(14f))
            background = GradientDrawable().apply { cornerRadius = dp(14f).toFloat(); setColor(card) }
        }
        val badge = text(number, 15f, bold = true, color = 0xFFFFFFFF.toInt()).apply {
            gravity = Gravity.CENTER
            background = circle(muted)
        }
        box.addView(badge, LinearLayout.LayoutParams(dp(30f), dp(30f)).apply { marginEnd = dp(12f) })
        val body = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        body.addView(text(title, 17f, bold = true))
        val detail = text("", 14f, color = muted)
        body.addView(detail)
        val button = Button(this).apply {
            text = action
            isAllCaps = false
            setOnClickListener { onTap() }
        }
        body.addView(button, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(6f) })
        box.addView(body, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        parent.addView(box, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(10f) })
        return Step(badge, detail, button)
    }

    private fun circle(color: Int) = GradientDrawable().apply {
        shape = GradientDrawable.OVAL
        setColor(color)
    }

    private fun heading(label: String) = text(label, 18f, bold = true).apply { setPadding(0, dp(18f), 0, dp(6f)) }

    private fun field(hint: String, type: Int, action: Int? = null) = EditText(this).apply {
        this.hint = hint
        inputType = type
        if (action != null) imeOptions = action
        layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)
            .apply { bottomMargin = dp(6f) }
    }

    private fun text(value: String, sp: Float, bold: Boolean = false, color: Int? = null) = TextView(this).apply {
        text = value
        setTextSize(TypedValue.COMPLEX_UNIT_SP, sp)
        if (bold) setTypeface(typeface, Typeface.BOLD)
        if (color != null) setTextColor(color)
    }
}
