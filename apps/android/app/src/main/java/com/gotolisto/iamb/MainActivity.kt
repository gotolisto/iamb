package com.gotolisto.iamb

import android.content.Intent
import android.content.res.ColorStateList
import android.os.Bundle
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import uniffi.iamb_ffi.LibrarySnippet

/**
 * The app's home: every snippet on the phone, with search and folder chips, whether snippets expand right now
 * (the status pill), and a button for a new snippet. The first time, the welcome pages open over it
 * ([OnboardingActivity]). Runs in the main process; reads go through [Library] (never the network), and the list
 * follows changes made here and by sync.
 */
internal class MainActivity : Screen() {

    private lateinit var status: FlowLayout
    private lateinit var limitNote: LinearLayout
    private lateinit var offNote: LinearLayout
    private var limit: UInt? = null
    private lateinit var search: android.widget.EditText
    private lateinit var chips: FlowLayout
    private lateinit var list: LinearLayout
    private var folder: String? = null
    private var stopListening: (() -> Unit)? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        folder = savedInstanceState?.getString(FOLDER)

        val content = column()
        val head = row()
        head.addView(ImageView(this).apply {
            setImageResource(R.drawable.logo_lamb_compact)
            contentDescription = null
        }, LinearLayout.LayoutParams(dp(36f), dp(36f)).apply { marginEnd = dp(10f) })
        head.addView(ui.title("Snippets"), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        content.addView(head)

        status = FlowLayout(this, dp(8f))
        content.addView(status, ui.matchWidth(top = 10f))

        offNote = column()
        content.addView(offNote, ui.matchWidth(top = 12f))

        limitNote = column()
        content.addView(limitNote, ui.matchWidth(top = 12f))

        search = ui.field("Search snippets").apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            imeOptions = EditorInfo.IME_ACTION_SEARCH
            isSingleLine = true
            setCompoundDrawablesRelativeWithIntrinsicBounds(R.drawable.ic_search, 0, 0, 0)
            compoundDrawableTintList = ColorStateList.valueOf(Palette.STONE)
            compoundDrawablePadding = dp(10f)
            contentDescription = "Search snippets"
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
                override fun afterTextChanged(s: Editable?) = show()
            })
        }
        noExpansion(search)
        content.addView(search, ui.matchWidth(top = 14f))

        chips = FlowLayout(this, dp(8f))
        content.addView(chips, ui.matchWidth(top = 12f))

        list = column()
        content.addView(list, ui.matchWidth(top = 6f))

        showScreen(content, footer = tabs(Tab.SNIPPETS), floating = newButton())
        stopListening = Library.onChange { show() }
        Library.changed(this)

        if (savedInstanceState == null && !OnboardingActivity.welcomed(this)) {
            startActivity(Intent(this, OnboardingActivity::class.java))
        }
        if (savedInstanceState == null) Plan.check(this)
    }

    override fun onResume() {
        super.onResume()
        showStatus()
    }

    // The keyboard picker is a dialog: the screen gets focus back when it closes, without onResume.
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) showStatus()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        folder?.let { outState.putString(FOLDER, it) }
    }

    override fun onDestroy() {
        stopListening?.invoke()
        stopListening = null
        super.onDestroy()
    }

    /** "On in every app", or "Off · tap to turn on", which opens the page that turns it on. */
    private fun showStatus() {
        status.removeAllViews()
        val setup = Setup.read(this)
        val pill = when {
            setup.keyboardChosen -> ui.pill("On · with the lambexpand keyboard", Ui.Tone.ON)
            setup.serviceOn -> ui.pill("On in every app", Ui.Tone.ON)
            else -> ui.pill("Off · tap to turn on", Ui.Tone.OFF)
        }
        pill.isClickable = true
        pill.setOnClickListener {
            if (setup.working) startActivity(Intent(this, SettingsActivity::class.java))
            else startActivity(Intent(this, OnboardingActivity::class.java).putExtra(OnboardingActivity.PAGE, OnboardingActivity.TURN_ON))
        }
        status.addView(pill)
        showOffNote(setup)
        if (Plan.current(this) == Wool.LAMBSWOOL) {
            val on = Library.snippets?.count { it.enabled } ?: 0
            val plan = ui.pill("${minOf(on, Plan.FREE_ON)} of ${Plan.FREE_ON} on · Lambswool", Ui.Tone.NEUTRAL)
            plan.isClickable = true
            plan.contentDescription = "${minOf(on, Plan.FREE_ON)} of ${Plan.FREE_ON} snippets on, Lambswool plan. See plans"
            plan.setOnClickListener { Plan.open(this) }
            status.addView(plan)
        }
    }

    /**
     * When expansion is off: a card whose button goes straight to Android's Accessibility settings. Android switches the
     * service off at times (when it stops the app, for one), and the person has to switch it on again by hand. Only
     * after the turn-on page has shown what the service reads (ADR-0035 rule 8); before that the pill opens that page.
     */
    private fun showOffNote(setup: Setup) {
        offNote.removeAllViews()
        if (setup.working || !OnboardingActivity.disclosureSeen(this)) {
            offNote.visibility = View.GONE
            return
        }
        offNote.visibility = View.VISIBLE
        val card = ui.card(16f).apply { background = ui.shape(Palette.BUTTER, 18f) }
        card.addView(ui.text("Snippets are not expanding", 16f, 800))
        card.addView(ui.text(
            "$APP_NAME is switched off in Accessibility. Android does this at times, for example when it puts the app to sleep. Switch it on again to keep expanding.",
            14f, color = Palette.BODY,
        ), ui.matchWidth(top = 6f))
        card.addView(ui.primary("Turn on") { openAccessibilitySettings() }, ui.matchWidth(top = 12f).apply { height = dp(48f) })
        offNote.addView(card, ui.matchWidth())
    }

    /** On Lambswool with more than 10 snippets on: how many are paused, and the way out. */
    private fun showLimit(all: List<LibrarySnippet>) {
        limitNote.removeAllViews()
        val paused = all.count { Plan.paused(it, limit) }
        if (paused == 0) {
            limitNote.visibility = View.GONE
            return
        }
        limitNote.visibility = View.VISIBLE
        val card = ui.card(16f).apply { background = ui.shape(Palette.BUTTER, 18f) }
        val top = row()
        top.addView(ImageView(this).apply { setImageResource(Wool.LAMBSWOOL.mark) }, LinearLayout.LayoutParams(dp(28f), dp(28f)).apply { marginEnd = dp(10f) })
        top.addView(ui.text(if (paused == 1) "1 snippet is paused" else "$paused snippets are paused", 16f, 800),
            LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        card.addView(top)
        card.addView(ui.text(
            "Lambswool keeps ${Plan.FREE_ON} snippets on at a time: the oldest ones. Switch some off, or get Merino to have them all.",
            14f, color = Palette.BODY,
        ), ui.matchWidth(top = 6f))
        card.addView(ui.primary("See plans") { Plan.open(this) }, ui.matchWidth(top = 12f).apply { height = dp(48f) })
        limitNote.addView(card, ui.matchWidth())
    }

    private fun newButton(): View = Button(this).apply {
        text = "New"
        isAllCaps = false
        typeface = Fonts.sans(this@MainActivity, 700)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        setTextColor(Palette.INK)
        setCompoundDrawablesRelativeWithIntrinsicBounds(R.drawable.ic_plus, 0, 0, 0)
        compoundDrawableTintList = ColorStateList.valueOf(Palette.INK)
        compoundDrawablePadding = dp(6f)
        contentDescription = "New snippet"
        stateListAnimator = null
        minWidth = 0
        minimumWidth = 0
        minHeight = dp(56f)
        elevation = dp(6f).toFloat()
        background = ui.pressable(ui.shape(Palette.SUN, 18f), 18f)
        setPadding(dp(16f), 0, dp(20f), 0)
        setOnClickListener { openEditor() }
    }

    private fun show() {
        list.removeAllViews()
        chips.removeAllViews()
        val problem = Library.problem
        val all = Library.snippets
        when {
            problem != null -> { list.addView(ui.body("The library could not be read: $problem"), ui.matchWidth(top = 16f)); return }
            all == null -> { list.addView(ui.body("Reading your snippets…"), ui.matchWidth(top = 16f)); return }
            all.isEmpty() -> { limitNote.visibility = View.GONE; empty(); return }
        }
        search.visibility = View.VISIBLE
        all!!
        limit = Plan.onLimit(this)
        showLimit(all)
        showStatus()

        // Folder chips: All, then each folder that holds snippets. They wrap; they never scroll sideways.
        val counts = all.groupingBy { it.folderId }.eachCount()
        val folders = Library.folders.filter { (counts[it.id] ?: 0) > 0 }
        if (folder != null && folders.none { it.id == folder }) folder = null
        if (folders.size > 1) {
            chips.visibility = View.VISIBLE
            chips.addView(ui.chip(countLabel("All", all.size), folder == null) { folder = null; show() })
            for (f in folders) {
                chips.addView(ui.chip(countLabel(f.name, counts[f.id] ?: 0), folder == f.id) { folder = f.id; show() })
            }
        } else {
            chips.visibility = View.GONE
        }

        val query = search.text.toString().trim().lowercase()
        val shown = all.filter { (folder == null || it.folderId == folder) && (query.isEmpty() || matches(it, query)) }
        if (shown.isEmpty()) {
            val typed = search.text.toString().trim()
            list.addView(ui.body("Nothing matches “$typed”.").apply { gravity = Gravity.CENTER }, ui.matchWidth(top = 32f))
            list.addView(ui.quiet("Write a new snippet", Palette.OCHRE) { openEditor() }.apply {
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(48f)).apply {
                    gravity = Gravity.CENTER_HORIZONTAL
                }
            })
            return
        }

        // With every folder shown, a heading over each folder's snippets, in the folder tree's order.
        if (folder == null && folders.size > 1) {
            val byFolder = shown.groupBy { it.folderId }
            for (f in Library.folders) {
                val snippets = byFolder[f.id] ?: continue
                list.addView(ui.section(f.path))
                snippets.forEach { addRow(it) }
            }
            val known = Library.folders.map { it.id }.toSet()
            val rest = shown.filter { it.folderId !in known }
            if (rest.isNotEmpty()) {
                list.addView(ui.section("Other"))
                rest.forEach { addRow(it) }
            }
        } else {
            list.addView(View(this), LinearLayout.LayoutParams(1, dp(8f)))
            shown.forEach { addRow(it) }
        }
    }

    private fun countLabel(name: String, count: Int) = "$name  $count"

    private fun matches(s: LibrarySnippet, query: String) =
        s.abbreviation.lowercase().contains(query) || s.label.lowercase().contains(query) ||
            s.preview.lowercase().contains(query)

    /** One snippet: its abbreviation in a chip, its name, and the start of its text. */
    private fun addRow(s: LibrarySnippet) {
        val paused = Plan.paused(s, limit)
        val state = when {
            !s.enabled -> " · off"
            paused -> " · paused"
            else -> ""
        }
        val card = row().apply {
            gravity = Gravity.TOP
            background = ui.pressable(ui.shape(Palette.CARD, 16f), 16f)
            setPadding(dp(14f), dp(12f), dp(14f), dp(12f))
            isClickable = true
            isFocusable = true
            alpha = if (s.enabled && !paused) 1f else 0.6f
            contentDescription = "${s.abbreviation}, ${s.label.ifEmpty { s.preview }}${state.replace(" · ", ", ")}"
            setOnClickListener { openEditor(s.id) }
        }
        card.addView(ui.abbreviation(s.abbreviation, s.enabled && !paused).apply { maxWidth = dp(140f) },
            LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
                marginEnd = dp(12f)
                topMargin = dp(1f)
            })
        val words = column()
        val name = s.label.ifEmpty { s.preview }
        words.addView(ui.text(name + state, 15f, 700).apply {
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        })
        if (s.label.isNotEmpty()) {
            words.addView(ui.text(s.preview, 13f, color = Palette.STONE).apply {
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
            })
        }
        card.addView(words, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        list.addView(card, ui.matchWidth(bottom = 8f))
    }

    /** No snippets yet: the lamb, and three ways to start. */
    private fun empty() {
        search.visibility = View.GONE
        chips.visibility = View.GONE
        val box = ui.card(20f).apply { gravity = Gravity.CENTER_HORIZONTAL }
        box.addView(ImageView(this).apply { setImageResource(R.drawable.logo_lamb) }, LinearLayout.LayoutParams(dp(112f), dp(112f)))
        box.addView(ui.text("No snippets yet", 20f, 800).apply { gravity = Gravity.CENTER }, ui.matchWidth(top = 8f))
        box.addView(ui.body("Save the replies, addresses and links you type every day. Type the short version anywhere and lambexpand writes the rest.").apply {
            gravity = Gravity.CENTER
        }, ui.matchWidth(top = 6f, bottom = 16f))
        box.addView(ui.primary("Write my first snippet") { openEditor() })
        box.addView(ui.secondary("Add 4 example snippets") { addExamples() }, ui.matchWidth(top = 10f).apply { height = dp(52f) })
        box.addView(ui.secondary("Import from a computer") { pickLibraryFile() }, ui.matchWidth(top = 10f).apply { height = dp(52f) })
        list.addView(box, ui.matchWidth(top = 18f))
        list.addView(ui.text(
            "On a computer, export your library from lambexpand (Library → Export), then import the file here. Or sign in under Settings to sync.",
            13f, color = Palette.STONE,
        ).apply { gravity = Gravity.CENTER }, ui.matchWidth(top = 14f))
    }

    private companion object {
        const val FOLDER = "folder"
    }
}
