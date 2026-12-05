package com.gotolisto.iamb

import android.app.Activity
import android.content.res.Configuration
import android.graphics.Typeface
import android.os.Build
import android.util.TypedValue
import android.view.View
import android.view.WindowInsets
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.EditText
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import com.gotolisto.iamb.sync.SyncRequests

/**
 * What the library and editor screens share: the app's colours, text and buttons made in code (no AndroidX, no
 * layout files, like the rest of the app), and a scrolling column drawn edge to edge.
 */
internal open class Screen : Activity() {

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

    protected val night get() =
        resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    protected val accent get() = if (night) 0xFF5EC4B6.toInt() else 0xFF0F766E.toInt()
    protected val muted get() = if (night) 0xFF9AA0A6.toInt() else 0xFF5F6368.toInt()
    protected val alert get() = if (night) 0xFFF28B82.toInt() else 0xFFB3261E.toInt()

    protected fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

    /** Shows [column] in a scroll view, clear of the status bar, the navigation bar and the keyboard. */
    protected fun showColumn(column: LinearLayout): ScrollView {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            @Suppress("DEPRECATION")
            window.setDecorFitsSystemWindows(false)
        }
        val pad = dp(20f)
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
        return scroll
    }

    protected fun column() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }

    protected fun row() = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }

    protected fun wrap() =
        LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT)

    protected fun button(label: String, onTap: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        setOnClickListener { onTap() }
    }

    protected fun text(value: CharSequence, sp: Float, bold: Boolean = false, color: Int? = null) = TextView(this).apply {
        text = value
        setTextSize(TypedValue.COMPLEX_UNIT_SP, sp)
        if (bold) setTypeface(typeface, Typeface.BOLD)
        if (color != null) setTextColor(color)
    }

    /** Marks [field] as a field of Iamb's own editor: neither the keyboard nor the Accessibility service expands there. */
    protected fun noExpansion(field: EditText) {
        field.privateImeOptions = Expansion.NO_EXPAND
        field.accessibilityDelegate = object : View.AccessibilityDelegate() {
            override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfo) {
                super.onInitializeAccessibilityNodeInfo(host, info)
                info.extras.putBoolean(Expansion.NO_EXPAND, true)
            }
        }
    }

    protected fun label(value: String): View =
        text(value, 13f, color = muted).apply { setPadding(0, dp(14f), 0, dp(2f)) }
}
