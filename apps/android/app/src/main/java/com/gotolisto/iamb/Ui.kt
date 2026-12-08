package com.gotolisto.iamb

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.graphics.drawable.StateListDrawable
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.EditText
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/**
 * The redesign's colours (from the logo: cream paper, ink black and one sunny yellow). One place, so every screen
 * matches the design canvas and its style guide.
 */
/** The app's name as people see it (the package stays com.gotolisto.iamb, so updates and sign-in links keep working). */
internal const val APP_NAME = "lambexpand"

internal object Palette {
    val CREAM = 0xFFF5F0E6.toInt()
    val CARD = 0xFFFFFCF6.toInt()
    val INK = 0xFF1A1814.toInt()
    val SUN = 0xFFFFC83D.toInt()
    val BUTTER = 0xFFFFEDB8.toInt()
    val OCHRE = 0xFF7A5A14.toInt()
    val BROWN = 0xFF6B4A00.toInt()
    val STONE = 0xFF6B6457.toInt()
    val BODY = 0xFF57503F.toInt()
    val LINE = 0xFFE6DECC.toInt()
    val DIVIDER = 0xFFEFE8D8.toInt()
    val AMBER = 0xFFE8A800.toInt()
    val ALERT = 0xFFB3261E.toInt()
    val ALERT_SOFT = 0xFFFDECEA.toInt()
    val ALERT_DARK = 0xFF8C1D18.toInt()
    val PRESSED = 0x1F1A1814
}

/**
 * The app's two typefaces, bundled under assets/fonts (SIL Open Font License, beside them): Plus Jakarta Sans for
 * everything, JetBrains Mono for abbreviations. Both are variable fonts; each weight is made once.
 */
internal object Fonts {
    private val made = HashMap<String, Typeface>()

    fun sans(context: Context, weight: Int = 400): Typeface = load(context, "fonts/PlusJakartaSans.ttf", weight, Typeface.SANS_SERIF)

    fun mono(context: Context, weight: Int = 600): Typeface = load(context, "fonts/JetBrainsMono.ttf", weight, Typeface.MONOSPACE)

    @Synchronized
    private fun load(context: Context, path: String, weight: Int, fallback: Typeface): Typeface =
        made.getOrPut("$path@$weight") {
            runCatching {
                Typeface.Builder(context.assets, path)
                    .setFontVariationSettings("'wght' $weight")
                    .setWeight(weight)
                    .build()
            }.getOrNull() ?: Typeface.create(fallback, if (weight >= 600) Typeface.BOLD else Typeface.NORMAL)
        }
}

/**
 * The redesign's parts, made in code (no AndroidX, no layout files, like the rest of the app): text, buttons,
 * cards, chips, status pills and fields. Pure views: no library and no network, so the sync process's Account
 * screen uses it too.
 */
internal class Ui(private val context: Context) {

    fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, context.resources.displayMetrics).toInt()

    private fun dpf(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, context.resources.displayMetrics)

    // ---- text ----

    fun text(value: CharSequence, sp: Float, weight: Int = 400, color: Int = Palette.INK) = TextView(context).apply {
        text = value
        setTextSize(TypedValue.COMPLEX_UNIT_SP, sp)
        typeface = Fonts.sans(context, weight)
        setTextColor(color)
        setLineSpacing(0f, 1.18f)
    }

    /** A screen's title: 28sp, extra bold. */
    fun title(value: CharSequence) = text(value, 28f, 800).apply { letterSpacing = -0.02f }

    /** Body text in the secondary colour. */
    fun body(value: CharSequence, sp: Float = 15f) = text(value, sp, color = Palette.BODY)

    /** A small upper-case section label, like "ACCOUNT & SYNC". */
    fun section(value: String) = text(value.uppercase(), 12f, 700, Palette.STONE).apply {
        letterSpacing = 0.06f
        setPadding(dp(4f), dp(22f), 0, dp(8f))
    }

    // ---- shapes ----

    fun shape(color: Int, radius: Float, stroke: Int? = null, strokeWidth: Float = 1f) = GradientDrawable().apply {
        setColor(color)
        cornerRadius = dpf(radius)
        if (stroke != null) setStroke(dp(strokeWidth).coerceAtLeast(1), stroke)
    }

    fun circle(color: Int) = GradientDrawable().apply {
        shape = GradientDrawable.OVAL
        setColor(color)
    }

    /** [base] that ripples when pressed, clipped to its own corners. */
    fun pressable(base: Drawable, radius: Float, pressed: Int = Palette.PRESSED): Drawable =
        RippleDrawable(ColorStateList.valueOf(pressed), base, shape(0xFF000000.toInt(), radius))

    /** A ripple on a transparent row, for list rows inside a card. */
    fun rowRipple(): Drawable = RippleDrawable(ColorStateList.valueOf(Palette.PRESSED), null, ColorDrawable(0xFF000000.toInt()))

    // ---- buttons ----

    private fun baseButton(label: String, onTap: () -> Unit) = Button(context).apply {
        text = label
        isAllCaps = false
        stateListAnimator = null
        minHeight = 0
        minWidth = 0
        minimumHeight = 0
        minimumWidth = 0
        gravity = Gravity.CENTER
        includeFontPadding = false
        setOnClickListener { onTap() }
    }

    /** The one main action of a screen: sunshine, full width, 56dp. */
    fun primary(label: String, onTap: () -> Unit) = baseButton(label, onTap).apply {
        typeface = Fonts.sans(context, 700)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
        setTextColor(ColorStateList(arrayOf(intArrayOf(-android.R.attr.state_enabled), intArrayOf()), intArrayOf(Palette.STONE, Palette.INK)))
        background = pressable(StateListDrawable().apply {
            addState(intArrayOf(-android.R.attr.state_enabled), shape(Palette.DIVIDER, 16f))
            addState(intArrayOf(), shape(Palette.SUN, 16f))
        }, 16f)
        setPadding(dp(20f), 0, dp(20f), 0)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(56f))
    }

    /** A second action: warm white with a thin border. */
    fun secondary(label: String, onTap: () -> Unit) = baseButton(label, onTap).apply {
        typeface = Fonts.sans(context, 700)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        setTextColor(Palette.INK)
        background = pressable(shape(Palette.CARD, 16f, Palette.LINE, 1.5f), 16f)
        setPadding(dp(20f), 0, dp(20f), 0)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(52f))
    }

    /** A quiet action in words only, like "I already use iamb on a computer". */
    fun quiet(label: String, color: Int = Palette.INK, onTap: () -> Unit) = baseButton(label, onTap).apply {
        typeface = Fonts.sans(context, 600)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
        setTextColor(color)
        background = pressable(ColorDrawable(0), 12f)
        setPadding(dp(12f), 0, dp(12f), 0)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(48f))
    }

    /** A round icon button (back, close), 44dp, with [description] for screen readers. */
    fun iconButton(icon: Int, description: String, onTap: () -> Unit) = ImageView(context).apply {
        setImageResource(icon)
        imageTintList = ColorStateList.valueOf(Palette.INK)
        scaleType = ImageView.ScaleType.CENTER
        contentDescription = description
        isClickable = true
        isFocusable = true
        background = RippleDrawable(ColorStateList.valueOf(Palette.PRESSED), null, circle(0xFF000000.toInt()))
        setOnClickListener { onTap() }
        layoutParams = LinearLayout.LayoutParams(dp(44f), dp(44f))
    }

    fun icon(res: Int, color: Int = Palette.INK, size: Float = 22f) = ImageView(context).apply {
        setImageResource(res)
        imageTintList = ColorStateList.valueOf(color)
        scaleType = ImageView.ScaleType.FIT_CENTER
        layoutParams = LinearLayout.LayoutParams(dp(size), dp(size))
    }

    // ---- cards, chips and pills ----

    /** A warm white card, 18dp corners, no border. */
    fun card(padding: Float = 0f) = LinearLayout(context).apply {
        orientation = LinearLayout.VERTICAL
        background = shape(Palette.CARD, 18f)
        clipToOutline = true
        val p = dp(padding)
        setPadding(p, p, p, p)
    }

    fun divider() = View(context).apply {
        setBackgroundColor(Palette.DIVIDER)
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(1f))
    }

    /** An abbreviation, always mono and always in a chip: butter when on, grey when off. */
    fun abbreviation(value: String, on: Boolean = true, sp: Float = 13f) = TextView(context).apply {
        text = value
        setTextSize(TypedValue.COMPLEX_UNIT_SP, sp)
        typeface = Fonts.mono(context, 600)
        setTextColor(if (on) Palette.BROWN else Palette.BODY)
        background = shape(if (on) Palette.BUTTER else Palette.DIVIDER, 8f)
        setPadding(dp(8f), dp(4f), dp(8f), dp(4f))
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
        includeFontPadding = false
    }

    enum class Tone { ON, OFF, NEUTRAL }

    /** A status pill with a dot: "On in every app", "Off · tap to turn on". */
    fun pill(label: String, tone: Tone) = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        val (bg, fg, dot) = when (tone) {
            Tone.ON -> Triple(Palette.BUTTER, Palette.BROWN, Palette.AMBER)
            Tone.OFF -> Triple(Palette.ALERT_SOFT, Palette.ALERT_DARK, 0xFFD93025.toInt())
            Tone.NEUTRAL -> Triple(Palette.DIVIDER, Palette.BODY, Palette.STONE)
        }
        background = pressable(shape(bg, 999f), 999f)
        setPadding(dp(12f), dp(7f), dp(14f), dp(7f))
        addView(View(context).apply { background = circle(dot) }, LinearLayout.LayoutParams(dp(8f), dp(8f)).apply { marginEnd = dp(8f) })
        addView(text(label, 13f, 700, fg))
    }

    /** A small label on the right of a settings row: "On", "Set up", "Always on". */
    fun tag(label: String, on: Boolean) = text(label, 12f, 700, if (on) Palette.BROWN else Palette.BODY).apply {
        background = shape(if (on) Palette.BUTTER else Palette.DIVIDER, 999f)
        setPadding(dp(10f), dp(5f), dp(10f), dp(5f))
    }

    /** A rounded filter or suggestion chip; [selected] ones are ink. */
    fun chip(label: CharSequence, selected: Boolean, onTap: () -> Unit) = text(label, 14f, 700, if (selected) Palette.CARD else Palette.BODY).apply {
        background = pressable(
            if (selected) shape(Palette.INK, 999f) else shape(Palette.CARD, 999f, Palette.LINE, 1f),
            999f,
        )
        gravity = Gravity.CENTER
        minHeight = dp(36f)
        setPadding(dp(14f), 0, dp(14f), 0)
        isClickable = true
        isFocusable = true
        isSelected = selected
        setOnClickListener { onTap() }
    }

    // ---- fields ----

    /** A text field: warm white, 14dp corners, a thin border that turns amber while typing (red while activated: an error). */
    fun field(hint: String, mono: Boolean = false) = EditText(context).apply {
        this.hint = hint
        setHintTextColor(0xFF9C9482.toInt())
        setTextColor(if (mono) Palette.BROWN else Palette.INK)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, if (mono) 17f else 16f)
        typeface = if (mono) Fonts.mono(context, 600) else Fonts.sans(context, 400)
        background = StateListDrawable().apply {
            addState(intArrayOf(android.R.attr.state_activated), shape(Palette.CARD, 14f, Palette.ALERT, 2f))
            addState(intArrayOf(android.R.attr.state_focused), shape(Palette.CARD, 14f, Palette.AMBER, 2f))
            addState(intArrayOf(), shape(Palette.CARD, 14f, Palette.LINE, 1.5f))
        }
        setPadding(dp(14f), dp(13f), dp(14f), dp(13f))
        layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
    }

    /** A field's label above it. */
    fun fieldLabel(value: String) = text(value, 13f, 700, 0xFF3E382C.toInt()).apply { setPadding(0, dp(18f), 0, dp(6f)) }

    // ---- layout helpers ----

    fun matchWidth(top: Float = 0f, bottom: Float = 0f) =
        LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
            topMargin = dp(top)
            bottomMargin = dp(bottom)
        }

    fun wrap(top: Float = 0f) =
        LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(top) }
}

/**
 * Lays its children out in rows that wrap, left to right: chips never scroll sideways (the design's rule for
 * every phone screen).
 */
internal class FlowLayout(context: Context, private val gap: Int) : ViewGroup(context) {

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        val inner = width - paddingLeft - paddingRight
        var x = 0
        var y = 0
        var rowHeight = 0
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            if (child.visibility == GONE) continue
            child.measure(MeasureSpec.makeMeasureSpec(inner, MeasureSpec.AT_MOST), MeasureSpec.makeMeasureSpec(0, MeasureSpec.UNSPECIFIED))
            if (x > 0 && x + child.measuredWidth > inner) {
                x = 0
                y += rowHeight + gap
                rowHeight = 0
            }
            x += child.measuredWidth + gap
            rowHeight = maxOf(rowHeight, child.measuredHeight)
        }
        setMeasuredDimension(width, y + rowHeight + paddingTop + paddingBottom)
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        val inner = r - l - paddingLeft - paddingRight
        val rtl = layoutDirection == LAYOUT_DIRECTION_RTL
        var x = 0
        var y = 0
        var rowHeight = 0
        for (i in 0 until childCount) {
            val child = getChildAt(i)
            if (child.visibility == GONE) continue
            val w = child.measuredWidth
            if (x > 0 && x + w > inner) {
                x = 0
                y += rowHeight + gap
                rowHeight = 0
            }
            val left = if (rtl) paddingLeft + inner - x - w else paddingLeft + x
            child.layout(left, paddingTop + y, left + w, paddingTop + y + child.measuredHeight)
            x += w + gap
            rowHeight = maxOf(rowHeight, child.measuredHeight)
        }
    }
}
