package com.gotolisto.iamb.sync

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import com.android.billingclient.api.ProductDetails
import com.gotolisto.iamb.BuildConfig
import com.gotolisto.iamb.FlowLayout
import com.gotolisto.iamb.Palette
import com.gotolisto.iamb.Plan
import com.gotolisto.iamb.R
import com.gotolisto.iamb.Ui
import com.gotolisto.iamb.Wool
import kotlin.math.roundToInt

/**
 * The plans ("Pick your wool"): Lambswool (free, 10 snippets on), Merino (the subscription, sold through Google
 * Play) and Cashmere (for teams, not sold yet: a waitlist). In the ":sync" process, where the billing library runs;
 * opened by name from the main process ([Plan.open]).
 */
class PlansActivity : Activity() {

    private val ui by lazy { Ui(this) }
    private fun dp(v: Float) = ui.dp(v)

    private lateinit var body: LinearLayout
    private lateinit var footer: LinearLayout

    private var billing: PlayBilling? = null

    /** Merino as Google Play sells it here; null while asking, or when Play does not sell it to this app. */
    private var merino: ProductDetails? = null
    private var asking = true

    private var yearly = true
    private var chosen = Wool.MERINO
    private var message: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            @Suppress("DEPRECATION")
            window.setDecorFitsSystemWindows(false)
        }
        yearly = savedInstanceState?.getBoolean(YEARLY, true) ?: true
        chosen = savedInstanceState?.getString(CHOSEN)?.let { id -> Wool.entries.firstOrNull { it.id == id } } ?: Wool.MERINO

        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END
            setPadding(dp(8f), dp(8f), dp(8f), 0)
        }
        bar.addView(ui.iconButton(R.drawable.ic_close, "Close") { finish() })

        body = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20f), 0, dp(20f), dp(16f))
        }
        val scroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = false
            clipToPadding = false
            addView(body)
        }
        footer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20f), dp(10f), dp(20f), dp(16f))
            setBackgroundColor(Palette.CREAM)
        }
        val stack = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(Palette.CREAM)
        }
        stack.addView(bar)
        stack.addView(scroll, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        stack.addView(footer)
        stack.setOnApplyWindowInsetsListener { v, insets ->
            val (top, bottom) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val bars = insets.getInsets(WindowInsets.Type.systemBars())
                bars.top to bars.bottom
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetTop to insets.systemWindowInsetBottom
            }
            v.setPadding(0, top, 0, bottom)
            insets
        }
        setContentView(stack)
        render()

        val b = PlayBilling(this) { outcome -> bought(outcome) }
        billing = b
        b.connect { ok ->
            if (!ok) {
                asking = false
                render()
                return@connect
            }
            b.product { found ->
                merino = found
                asking = false
                render()
                if (found != null) b.refresh { render(); PlayClaims.send(this, b.held) }
            }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(YEARLY, yearly)
        outState.putString(CHOSEN, chosen.id)
    }

    override fun onDestroy() {
        billing?.end()
        billing = null
        super.onDestroy()
    }

    private fun bought(outcome: PlayBilling.Outcome) {
        message = when (outcome) {
            PlayBilling.Outcome.ACTIVE -> null
            PlayBilling.Outcome.PENDING -> "Waiting for the payment to go through. Merino starts as soon as it does."
            PlayBilling.Outcome.CANCELLED -> null
            PlayBilling.Outcome.FAILED -> "The purchase did not go through, and nothing was charged. Try again in a moment."
        }
        if (outcome == PlayBilling.Outcome.ACTIVE) {
            // The sync server needs the purchase too before it syncs this account on Merino.
            billing?.let { PlayClaims.send(this, it.held) }
            Toast.makeText(this, "Welcome to Merino! Every snippet is on.", Toast.LENGTH_LONG).show()
        }
        render()
    }

    // ----- What the screen shows -----

    private fun render() {
        val current = Plan.current(this)
        body.removeAllViews()
        body.addView(ui.title("Pick your wool"))
        body.addView(ui.body("Start free. Go unlimited when you need more."), ui.matchWidth(top = 6f))
        body.addView(periods(), ui.matchWidth(top = 16f))
        for (wool in Wool.entries) body.addView(card(wool, current), ui.matchWidth(top = if (wool == Wool.LAMBSWOOL) 14f else 10f))
        if (BuildConfig.DEBUG && merino == null && !asking) body.addView(testPanel(current), ui.matchWidth(top = 18f))
        renderFooter(current)
    }

    /** Monthly or Yearly, as two halves of one control. */
    private fun periods(): View {
        val group = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            background = ui.shape(0xFFECE4D3.toInt(), 14f)
            setPadding(dp(4f), dp(4f), dp(4f), dp(4f))
        }
        for ((label, isYearly) in listOf("Monthly" to false, "Yearly" to true)) {
            val on = yearly == isYearly
            group.addView(ui.text(label, 14f, if (on) 700 else 600, if (on) Palette.INK else Palette.BODY).apply {
                gravity = Gravity.CENTER
                background = if (on) ui.shape(0xFFFFFFFF.toInt(), 11f) else null
                if (on) elevation = dp(1f).toFloat()
                isClickable = true
                isFocusable = true
                isSelected = on
                contentDescription = "$label billing${if (on) ", selected" else ""}"
                setOnClickListener { yearly = isYearly; render() }
            }, LinearLayout.LayoutParams(0, dp(38f), 1f))
        }
        return group
    }

    private fun card(wool: Wool, current: Wool): View {
        val selected = wool == chosen
        val card = ui.card(14f).apply {
            background = ui.shape(Palette.CARD, 20f, if (selected) Palette.INK else Palette.CARD, 2f)
            if (selected) elevation = dp(3f).toFloat()
            isClickable = true
            isFocusable = true
            contentDescription = "${wool.title}, ${line(wool)}, ${price(wool)} ${per(wool)}${if (selected) ", selected" else ""}"
            setOnClickListener { chosen = wool; message = null; render() }
        }
        val top = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        top.addView(FrameLayout(this).apply {
            background = ui.shape(TILES.getValue(wool), 14f)
            addView(ImageView(this@PlansActivity).apply { setImageResource(wool.mark) }, FrameLayout.LayoutParams(dp(28f), dp(28f), Gravity.CENTER))
        }, LinearLayout.LayoutParams(dp(44f), dp(44f)).apply { marginEnd = dp(12f) })

        val words = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val name = FlowLayout(this, dp(6f))
        name.addView(ui.text(wool.title, 17f, 800))
        tag(wool, current)?.let { name.addView(it) }
        words.addView(name)
        words.addView(ui.text(line(wool), 13f, color = Palette.STONE), ui.matchWidth(top = 2f))
        top.addView(words, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))

        val cost = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.END
        }
        cost.addView(ui.text(price(wool), 18f, 800).apply { gravity = Gravity.END })
        cost.addView(ui.text(per(wool), 12f, 600, Palette.STONE).apply { gravity = Gravity.END })
        top.addView(cost, LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
            marginStart = dp(8f)
        })
        top.addView(radio(selected), LinearLayout.LayoutParams(dp(22f), dp(22f)).apply { marginStart = dp(12f) })
        card.addView(top)

        if (selected) {
            card.addView(View(this).apply { setBackgroundColor(Palette.DIVIDER) },
                LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(1f)).apply { topMargin = dp(12f); bottomMargin = dp(4f) })
            for (point in POINTS.getValue(wool)) {
                val item = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
                item.addView(ui.icon(R.drawable.ic_check, Palette.INK, 18f).apply {
                    layoutParams = LinearLayout.LayoutParams(dp(18f), dp(18f)).apply { marginEnd = dp(10f); topMargin = dp(1f) }
                })
                item.addView(ui.text(point, 14f), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
                card.addView(item, ui.matchWidth(top = 8f))
            }
        }
        return card
    }

    private fun radio(on: Boolean): View = FrameLayout(this).apply {
        background = if (on) ui.circle(Palette.INK) else ui.shape(0x00000000, 11f, 0xFFC9BFA8.toInt(), 2f)
        if (on) {
            addView(View(this@PlansActivity).apply { background = ui.circle(Palette.SUN) }, FrameLayout.LayoutParams(dp(8f), dp(8f), Gravity.CENTER))
        }
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }

    private fun tag(wool: Wool, current: Wool): View? {
        val (label, back, color) = when {
            wool == current -> Triple("Your plan", Palette.DIVIDER, Palette.BODY)
            wool == Wool.MERINO -> Triple(if (yearly) saving()?.let { "Save $it%" } ?: "Best value" else "Most popular", Palette.SUN, Palette.INK)
            wool == Wool.CASHMERE -> Triple("Coming soon", Palette.INK, Palette.CARD)
            else -> return null
        }
        return ui.text(label, 11f, 700, color).apply {
            background = ui.shape(back, 999f)
            setPadding(dp(8f), dp(3f), dp(8f), dp(3f))
        }
    }

    private fun line(wool: Wool) = when (wool) {
        Wool.LAMBSWOOL -> "Free forever · ${Plan.FREE_ON} snippets on"
        Wool.MERINO -> "Unlimited snippets, synced"
        Wool.CASHMERE -> "For teams that share snippets"
    }

    private fun offer() = PlayBilling.offer(merino, if (yearly) Plan.YEARLY else Plan.MONTHLY)

    private fun price(wool: Wool) = when (wool) {
        Wool.LAMBSWOOL -> "$0"
        Wool.MERINO -> offer()?.let { PlayBilling.price(it) } ?: if (yearly) "$29.99" else "$3.99"
        Wool.CASHMERE -> if (yearly) "$59.99" else "$5.99"
    }

    private fun per(wool: Wool) = when (wool) {
        Wool.LAMBSWOOL -> "forever"
        Wool.MERINO -> if (yearly) "a year" else "a month"
        Wool.CASHMERE -> if (yearly) "a person / year" else "a person / month"
    }

    /** How much cheaper a year of Merino is than twelve months, in percent, from Google Play's prices. */
    private fun saving(): Int? {
        val month = PlayBilling.offer(merino, Plan.MONTHLY)?.let { PlayBilling.micros(it) } ?: return 37
        val year = PlayBilling.offer(merino, Plan.YEARLY)?.let { PlayBilling.micros(it) } ?: return 37
        if (month <= 0) return null
        return ((1 - year.toDouble() / (month * 12)) * 100).roundToInt().takeIf { it > 0 }
    }

    // ----- The button at the bottom -----

    private fun renderFooter(current: Wool) {
        footer.removeAllViews()
        message?.let {
            footer.addView(ui.text(it, 14f, 600, Palette.BROWN).apply { gravity = Gravity.CENTER }, ui.matchWidth(bottom = 10f))
        }
        val (button, note) = when (chosen) {
            Wool.LAMBSWOOL -> if (current == Wool.MERINO) {
                ui.secondary("Change in Google Play") { Plan.manage(this) } to
                    "Merino is managed in Google Play: cancel it there to go back to Lambswool when this period ends."
            } else {
                ui.secondary("Stay on Lambswool") { finish() } to "Free forever. No card needed."
            }
            Wool.MERINO -> if (current == Wool.MERINO) {
                ui.secondary("Manage in Google Play") { Plan.manage(this) } to "You're on Merino: every snippet is on. Thank you!"
            } else {
                val offer = offer()
                val days = offer?.let { PlayBilling.trialDays(it) }
                val then = "${price(Wool.MERINO)} ${per(Wool.MERINO)}"
                ui.primary(if (days != null) "Try Merino free for $days days" else "Get Merino") { buy() } to when {
                    asking -> "Asking Google Play…"
                    merino == null -> "Buying Merino needs $APP_FROM_PLAY."
                    days != null -> "Then $then. Nothing to pay today: cancel in Google Play before the trial ends and you pay nothing."
                    else -> "$then. Cancel anytime in Google Play."
                }
            }
            Wool.CASHMERE -> if (joined()) {
                ui.secondary("You're on the waitlist") {} to "We tell you here as soon as team sharing is ready."
            } else {
                ui.primary("Join the Cashmere waitlist") { join() } to "Sharing snippets with a team is on its way."
            }
        }
        footer.addView(button, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(56f)))
        footer.addView(ui.text(note, 12f, color = Palette.STONE).apply {
            gravity = Gravity.CENTER
            maxLines = 3
            ellipsize = TextUtils.TruncateAt.END
        }, ui.matchWidth(top = 10f))
    }

    private fun buy() {
        val b = billing
        val product = merino
        val offer = offer()
        when {
            asking -> Toast.makeText(this, "Still asking Google Play. Try again in a moment.", Toast.LENGTH_SHORT).show()
            b == null || product == null || offer == null -> {
                message = "Google Play cannot sell Merino here. Buying works in $APP_FROM_PLAY."
                render()
            }
            !b.buy(this, product, offer) -> {
                message = "Google Play did not open. Try again in a moment."
                render()
            }
        }
    }

    // ----- Cashmere's waitlist -----

    private fun joined() = getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(JOINED, false)

    /** Opens the waitlist's page if this build has one (IAMB_WAITLIST_URL), and remembers that the person asked. */
    private fun join() {
        getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putBoolean(JOINED, true).apply()
        val url = BuildConfig.IAMB_WAITLIST_URL
        if (url.isNotEmpty()) {
            try {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
            } catch (_: ActivityNotFoundException) {
                Toast.makeText(this, "No browser opened the waitlist.", Toast.LENGTH_SHORT).show()
            }
        } else {
            Toast.makeText(this, "You're on the list. We tell you here when Cashmere is ready.", Toast.LENGTH_LONG).show()
        }
        render()
    }

    // ----- Test builds -----

    /** A test build cannot buy: Google Play sells plans only to the app it installed. Lets the tester switch. */
    private fun testPanel(current: Wool): View {
        val card = ui.card(16f).apply { background = ui.shape(Palette.CARD, 18f, Palette.LINE, 1f) }
        card.addView(ui.text("Test build", 12f, 700, Palette.STONE).apply { letterSpacing = 0.05f })
        card.addView(ui.text(
            "Google Play sells plans only to the app it installed. To see how each plan behaves, use this phone as:",
            13f, color = Palette.BODY,
        ), ui.matchWidth(top = 4f))
        val choices = FlowLayout(this, dp(8f))
        for (wool in listOf(Wool.LAMBSWOOL, Wool.MERINO)) {
            choices.addView(ui.chip(wool.title, current == wool) {
                Plan.save(this, wool)
                render()
            })
        }
        card.addView(choices, ui.matchWidth(top = 10f))
        return card
    }

    private companion object {
        const val YEARLY = "yearly"
        const val CHOSEN = "chosen"
        const val PREFS = "plans"
        const val JOINED = "cashmere_waitlist"
        const val APP_FROM_PLAY = "the app from Google Play"

        val TILES = mapOf(
            Wool.LAMBSWOOL to 0xFFF3EEE3.toInt(),
            Wool.MERINO to Palette.BUTTER,
            Wool.CASHMERE to 0xFFEFE3CC.toInt(),
        )

        val POINTS = mapOf(
            Wool.LAMBSWOOL to listOf(
                "Keep as many snippets as you like, with ${Plan.FREE_ON} on at a time",
                "Works in every app, with any keyboard",
                "Examples, folders and import from a computer",
            ),
            Wool.MERINO to listOf(
                "Unlimited snippets, all on at once",
                "Sync with your computers in seconds",
                "Everything in Lambswool",
                "Priority help by email",
            ),
            Wool.CASHMERE to listOf(
                "Everything in Merino, for each person",
                "Shared team folders, ready for everyone",
                "You choose who can edit",
            ),
        )
    }
}
