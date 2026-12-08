package com.gotolisto.iamb

import android.app.AlertDialog
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.InputType
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.TextUtils
import android.text.TextWatcher
import android.text.style.StyleSpan
import android.util.Log
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.AdapterView
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Spinner
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast
import uniffi.iamb_ffi.AbbreviationProblem
import uniffi.iamb_ffi.FfiException
import uniffi.iamb_ffi.LibraryFolder
import uniffi.iamb_ffi.SaveOutcome
import uniffi.iamb_ffi.SnippetDetail
import uniffi.iamb_ffi.SnippetDraft

/**
 * Writes or changes one snippet: abbreviation, label, content, folder and the On switch, with the desktop's
 * messages under the abbreviation (UX specification §4.3). Saving is explicit; until then nothing reaches the
 * library. Saved and deleted snippets go through `library.db`, so the keyboard picks them up at once and the
 * sync process sends them on its next round (ADR-0036 point 3). Runs in the main process; no network.
 */
internal class EditorActivity : Screen() {

    private var id: String? = null
    private var saved: SnippetDetail? = null
    private var folders: List<LibraryFolder> = emptyList()

    private lateinit var form: LinearLayout
    private lateinit var abbreviation: EditText
    private lateinit var abbreviationMessage: TextView
    private lateinit var abbreviationHelp: TextView
    private lateinit var showOther: Button
    private lateinit var labelField: EditText
    private lateinit var content: EditText
    private lateinit var folderPicker: Spinner
    private lateinit var on: Switch
    private lateinit var saveButton: Button
    private lateinit var previewAbbreviation: TextView
    private lateinit var previewText: TextView

    private val main = Handler(Looper.getMainLooper())
    private var check: Runnable? = null
    private var checkNumber = 0
    private var problem: AbbreviationProblem? = null
    private var otherId: String? = null
    private var busy = false

    /** Whether the user tried to save: only then does an empty abbreviation get a message (no error on a new, empty form). */
    private var tried = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        id = intent.getStringExtra(SNIPPET)
        form = column()
        saveButton = ui.primary(if (id == null) "Save snippet" else "Save changes") { save() }.apply { isEnabled = false }
        val bottom = column().apply {
            setBackgroundColor(Palette.CREAM)
            setPadding(dp(20f), dp(10f), dp(20f), dp(14f))
            addView(saveButton)
        }
        showScreen(form, header = topBar(if (id == null) "New snippet" else "Edit snippet", ::leave), footer = bottom)
        form.addView(ui.body("Opening…"), ui.matchWidth(top = 12f))
        load(savedInstanceState)
    }

    /** Reads the folders and the snippet on the library's thread, then builds the form. */
    private fun load(state: Bundle?) {
        val lib = Library.get(this)
        val wanted = id
        Library.io.execute {
            val result = runCatching { lib.folders() to wanted?.let { lib.snippet(it) } }
            main.post {
                if (isFinishing || isDestroyed) return@post
                result.fold(
                    onSuccess = { (f, s) ->
                        if (wanted != null && s == null) {
                            Toast.makeText(this, "This snippet was deleted, maybe on another device.", Toast.LENGTH_LONG).show()
                            finish()
                        } else {
                            folders = f
                            saved = s
                            build(state)
                        }
                    },
                    onFailure = { t ->
                        Log.e(TAG, "the snippet could not be read", t)
                        form.removeAllViews()
                        form.addView(ui.text("The library could not be read. Try again.", 15f, color = Palette.ALERT), ui.matchWidth(top = 12f))
                    },
                )
            }
        }
    }

    private fun build(state: Bundle?) {
        form.removeAllViews()
        saveButton.isEnabled = true
        val s = saved
        val startFolder = state?.getString(FOLDER) ?: s?.folderId ?: intent.getStringExtra(FOLDER) ?: folders.firstOrNull()?.id

        // What it will do, as it is typed.
        val preview = column().apply {
            background = ui.shape(Palette.INK, 20f)
            setPadding(dp(16f), dp(14f), dp(16f), dp(16f))
        }
        preview.addView(ui.text("PREVIEW", 11f, 700, 0xFFA89F8C.toInt()).apply { letterSpacing = 0.08f })
        val typed = row()
        typed.addView(ui.text("When you type", 14f, color = 0xFFD9CFBA.toInt()), LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { marginEnd = dp(10f) })
        previewAbbreviation = ui.abbreviation("", sp = 14f).apply {
            background = ui.shape(0xFF3A3220.toInt(), 8f)
            setTextColor(0xFFFFD466.toInt())
        }
        typed.addView(previewAbbreviation)
        preview.addView(typed, ui.matchWidth(top = 8f))
        previewText = ui.text("", 15f, color = Palette.CARD).apply { maxLines = 6; ellipsize = TextUtils.TruncateAt.END }
        preview.addView(previewText, ui.matchWidth(top = 8f))
        form.addView(preview, ui.matchWidth(top = 6f))

        form.addView(ui.fieldLabel("Abbreviation"))
        abbreviation = ui.field(";sig", mono = true).apply {
            // No suggestions: a keyboard must not "correct" ;sig into something else.
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            isSingleLine = true
            contentDescription = "Abbreviation"
            setText(s?.abbreviation ?: folders.firstOrNull { it.id == startFolder }?.abbreviationPrefix.orEmpty())
            setSelection(text.length)
        }
        noExpansion(abbreviation)
        form.addView(abbreviation)
        abbreviationHelp = ui.text("What you type. Tip: start with ; so it never clashes with a real word.", 13f, color = Palette.STONE)
        form.addView(abbreviationHelp, ui.matchWidth(top = 6f))
        abbreviationMessage = ui.text("", 13f, 600, Palette.ALERT).apply { visibility = View.GONE }
        form.addView(abbreviationMessage, ui.matchWidth(top = 6f))
        showOther = ui.quiet("Show that snippet", Palette.OCHRE) {
            otherId?.let { other -> startActivity(Intent(this, EditorActivity::class.java).putExtra(SNIPPET, other)) }
        }.apply { visibility = View.GONE }
        form.addView(showOther)

        form.addView(ui.fieldLabel("It becomes"))
        content = ui.field("Best regards,\nAlex").apply {
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            isSingleLine = false
            minLines = 4
            gravity = Gravity.TOP or Gravity.START
            contentDescription = "It becomes"
            setText(s?.body.orEmpty())
        }
        noExpansion(content)
        form.addView(content)
        val macros = FlowLayout(this, dp(6f))
        for ((name, macro) in listOf("Date" to "{date}", "Time" to "{time}", "Clipboard" to "{clipboard}", "Cursor here" to "{cursor}")) {
            macros.addView(ui.text("+ $name", 13f, 600, 0xFF3E382C.toInt()).apply {
                background = ui.pressable(ui.shape(Palette.CARD, 999f, Palette.LINE, 1f), 999f)
                gravity = Gravity.CENTER
                minHeight = dp(34f)
                setPadding(dp(12f), 0, dp(12f), 0)
                isClickable = true
                isFocusable = true
                contentDescription = "Insert $name"
                setOnClickListener { insert(macro) }
            })
        }
        form.addView(macros, ui.matchWidth(top = 10f))
        form.addView(ui.text("These work as on a computer. Fill-in blanks and key presses are left out on this phone for now.", 12f, color = Palette.STONE),
            ui.matchWidth(top = 8f))

        val details = ui.card()
        val nameRow = row().apply { setPadding(dp(14f), 0, dp(14f), 0); minimumHeight = dp(54f) }
        nameRow.addView(ui.text("Name", 15f, 600), LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { marginEnd = dp(12f) })
        labelField = EditText(this).apply {
            hint = "Optional"
            setHintTextColor(0xFF9C9482.toInt())
            typeface = Fonts.sans(this@EditorActivity, 500)
            setTextColor(Palette.INK)
            textSize = 15f
            gravity = Gravity.END or Gravity.CENTER_VERTICAL
            background = null
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            isSingleLine = true
            contentDescription = "Name (optional): a name to find it by"
            setText(s?.label.orEmpty())
        }
        noExpansion(labelField)
        nameRow.addView(labelField, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        details.addView(nameRow)

        val folderRow = row().apply { setPadding(dp(14f), 0, dp(4f), 0); minimumHeight = dp(54f) }
        folderRow.addView(ui.text("Folder", 15f, 600), LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        folderPicker = Spinner(this).apply {
            adapter = ArrayAdapter(
                this@EditorActivity,
                android.R.layout.simple_spinner_dropdown_item,
                folders.map { " ".repeat(it.depth.toInt()) + it.name },
            )
            setSelection(folders.indexOfFirst { it.id == startFolder }.coerceAtLeast(0))
            contentDescription = "Folder"
            onItemSelectedListener = object : AdapterView.OnItemSelectedListener {
                override fun onItemSelected(parent: AdapterView<*>?, view: View?, position: Int, rowId: Long) = scheduleCheck()
                override fun onNothingSelected(parent: AdapterView<*>?) = Unit
            }
        }
        folderRow.addView(folderPicker, LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        if (folders.size > 1) {
            details.addView(ui.divider())
            details.addView(folderRow)
        }

        details.addView(ui.divider())
        on = Switch(this).apply {
            text = "Expands when typed"
            typeface = Fonts.sans(this@EditorActivity, 600)
            textSize = 15f
            setTextColor(Palette.INK)
            isChecked = s?.enabled ?: true
            thumbTintList = ColorStateList(arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()), intArrayOf(Palette.SUN, Palette.CARD))
            trackTintList = ColorStateList(arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()), intArrayOf(Palette.INK, 0xFFD9CFBA.toInt()))
            setPadding(dp(14f), 0, dp(14f), 0)
            minHeight = dp(54f)
        }
        details.addView(on, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        form.addView(details, ui.matchWidth(top = 20f))

        if (s != null) {
            form.addView(ui.quiet("Delete snippet…", Palette.ALERT) { confirmDelete() }.apply {
                layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(48f)).apply {
                    topMargin = dp(14f)
                    gravity = Gravity.CENTER_HORIZONTAL
                }
            })
        }

        state?.let {
            abbreviation.setText(it.getString(ABBREVIATION, abbreviation.text.toString()))
            labelField.setText(it.getString(LABEL, labelField.text.toString()))
            content.setText(it.getString(CONTENT, content.text.toString()))
            on.isChecked = it.getBoolean(ON, on.isChecked)
        }
        abbreviation.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(e: Editable?) {
                showPreview()
                scheduleCheck()
            }
        })
        content.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(e: Editable?) = showPreview()
        })
        showPreview()
        if (s == null) abbreviation.requestFocus()
        if (s != null || abbreviation.text.isNotEmpty()) scheduleCheck()
    }

    /** The preview card: the abbreviation as typed (or an example) and what it becomes. */
    private fun showPreview() {
        previewAbbreviation.text = abbreviation.text.toString().ifEmpty { ";sig" }
        previewText.text = content.text.toString().ifEmpty { "Best regards,\nAlex" }
        previewText.alpha = if (content.text.isEmpty()) 0.55f else 1f
    }

    /** Puts [macro] where the cursor is in the content (or at its end). */
    private fun insert(macro: String) {
        val start = content.selectionStart.takeIf { it >= 0 } ?: content.text.length
        val end = content.selectionEnd.takeIf { it >= 0 } ?: start
        content.text.replace(minOf(start, end), maxOf(start, end), macro)
        content.requestFocus()
        content.setSelection(minOf(start, end) + macro.length)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        if (!::abbreviation.isInitialized) return
        outState.putString(ABBREVIATION, abbreviation.text.toString())
        outState.putString(LABEL, labelField.text.toString())
        outState.putString(CONTENT, content.text.toString())
        outState.putBoolean(ON, on.isChecked)
        selectedFolder()?.let { outState.putString(FOLDER, it.id) }
    }

    private fun selectedFolder(): LibraryFolder? = folders.getOrNull(folderPicker.selectedItemPosition)

    /** Checks the abbreviation a moment after the last keystroke, on the library's thread. */
    private fun scheduleCheck() {
        if (!::abbreviation.isInitialized) return
        check?.let { main.removeCallbacks(it) }
        val number = ++checkNumber
        val typed = abbreviation.text.toString()
        val folder = selectedFolder()?.id ?: return
        val lib = Library.get(this)
        val ownId = saved?.id
        check = Runnable {
            Library.io.execute {
                val found = runCatching { lib.abbreviationProblem(typed, folder, ownId) }.getOrNull()
                main.post { if (number == checkNumber && !isDestroyed) showProblem(found, typed) }
            }
        }.also { main.postDelayed(it, 250) }
    }

    private fun showProblem(found: AbbreviationProblem?, typed: String) {
        problem = found
        otherId = (found as? AbbreviationProblem.Taken)?.id?.ifEmpty { null }
        val quiet = found is AbbreviationProblem.Empty && !tried
        val words = if (quiet) null else found?.let { words(it, typed) }
        abbreviationMessage.text = words ?: ""
        abbreviationMessage.visibility = if (words == null) View.GONE else View.VISIBLE
        abbreviationHelp.visibility = if (words == null) View.VISIBLE else View.GONE
        abbreviation.isActivated = words != null
        showOther.visibility = if (otherId != null) View.VISIBLE else View.GONE
    }

    /** The UX specification's words for [p] (§4.3, messages under the Abbreviation field). */
    private fun words(p: AbbreviationProblem, typed: String): CharSequence = when (p) {
        is AbbreviationProblem.Empty -> "Type a few letters to use as the shortcut."
        is AbbreviationProblem.Spaces -> "An abbreviation cannot contain spaces."
        is AbbreviationProblem.TooLong -> "An abbreviation can be at most 64 characters."
        is AbbreviationProblem.Unprintable -> "An abbreviation cannot contain characters that cannot be typed."
        is AbbreviationProblem.Taken -> {
            val where = if (p.folder.isEmpty()) "" else " in ${p.folder}"
            val otherCapitals = p.abbreviation.isNotEmpty() && p.abbreviation != typed
            SpannableStringBuilder().apply {
                append(typed, StyleSpan(Typeface.BOLD), Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                append(" is already the abbreviation of “${p.name}”$where")
                append(if (otherCapitals) ", in any capitals." else ".")
                append(" Each abbreviation can belong to one snippet.")
                if (otherCapitals) append(" To keep both, set Capital letters to “Exactly as written” on each, on a computer.")
            }
        }
    }

    private fun draft() = SnippetDraft(
        id = saved?.id,
        folderId = selectedFolder()?.id ?: "",
        abbreviation = abbreviation.text.toString(),
        label = labelField.text.toString(),
        body = content.text.toString(),
        enabled = on.isChecked,
    )

    /** Whether anything differs from what was saved (or, for a new snippet, anything was written). */
    private fun changed(): Boolean {
        if (!::abbreviation.isInitialized) return false
        val s = saved
        val d = draft()
        if (s == null) {
            val prefix = selectedFolder()?.abbreviationPrefix.orEmpty()
            return (d.abbreviation != prefix && d.abbreviation.isNotEmpty()) || d.label.isNotEmpty() || d.body.isNotEmpty()
        }
        return d.abbreviation != s.abbreviation || d.label != s.label || d.body != s.body ||
            d.enabled != s.enabled || d.folderId != s.folderId
    }

    private fun save() {
        if (busy) return
        if (overLimit()) {
            tried = true
            AlertDialog.Builder(this)
                .setTitle("Lambswool keeps ${Plan.FREE_ON} snippets on")
                .setMessage(
                    "You have ${Plan.FREE_ON} snippets on already. Save this one on and the newest one that is on " +
                        "will be paused until you switch one off. Merino keeps them all on.",
                )
                .setPositiveButton("See plans") { _, _ -> Plan.open(this) }
                .setNegativeButton("Save anyway") { _, _ -> store() }
                .setNeutralButton("Cancel", null)
                .show()
            return
        }
        store()
    }

    /**
     * Whether saving would turn on one more snippet than Lambswool keeps on: a new snippet that is on, or one
     * switched on here, with [Plan.FREE_ON] on already.
     */
    private fun overLimit(): Boolean {
        if (!on.isChecked || saved?.enabled == true) return false
        if (Plan.current(this) != Wool.LAMBSWOOL) return false
        val onNow = Library.snippets?.count { it.enabled } ?: return false
        return onNow >= Plan.FREE_ON
    }

    private fun store() {
        if (busy) return
        tried = true
        busy = true
        saveButton.isEnabled = false
        val draft = draft()
        val lib = Library.get(this)
        Library.io.execute {
            val result = runCatching { lib.saveSnippet(draft) }
            main.post {
                busy = false
                if (isDestroyed) return@post
                saveButton.isEnabled = true
                result.fold(
                    onSuccess = { outcome ->
                        when (outcome) {
                            is SaveOutcome.Saved -> {
                                Library.edited(this)
                                Toast.makeText(this, "Saved.", Toast.LENGTH_SHORT).show()
                                finish()
                            }
                            is SaveOutcome.Refused -> {
                                showProblem(outcome.problem, draft.abbreviation)
                                abbreviation.requestFocus()
                            }
                        }
                    },
                    onFailure = { t ->
                        Log.e(TAG, "the snippet was not saved", t)
                        val words = when (t) {
                            is FfiException.NotFound -> "Its folder was deleted, maybe on another device. Choose another folder."
                            else -> "The snippet was not saved: the library is busy. Try again in a moment."
                        }
                        Toast.makeText(this, words, Toast.LENGTH_LONG).show()
                        if (t is FfiException.NotFound) load(null)
                    },
                )
            }
        }
    }

    private fun confirmDelete() {
        val s = saved ?: return
        val name = s.label.ifEmpty { s.abbreviation }
        AlertDialog.Builder(this)
            .setTitle("Delete “$name”?")
            .setMessage("It is deleted on your other devices too, the next time they sync.")
            .setNegativeButton("Cancel", null)
            .setPositiveButton("Delete") { _, _ -> delete(s.id, name) }
            .show()
    }

    private fun delete(snippet: String, name: String) {
        val lib = Library.get(this)
        Library.io.execute {
            val result = runCatching { lib.deleteSnippet(snippet) }
            main.post {
                result.fold(
                    onSuccess = {
                        Library.edited(this)
                        Toast.makeText(this, "Deleted “$name”.", Toast.LENGTH_SHORT).show()
                        finish()
                    },
                    onFailure = { t ->
                        Log.e(TAG, "the snippet was not deleted", t)
                        Toast.makeText(this, "The snippet was not deleted: the library is busy. Try again in a moment.", Toast.LENGTH_LONG).show()
                    },
                )
            }
        }
    }

    /** Cancel and Back: leave at once, or ask first when there are unsaved changes (UX flow 2). */
    private fun leave() {
        if (!changed()) {
            finish()
            return
        }
        AlertDialog.Builder(this)
            .setTitle("Discard your changes?")
            .setMessage("The snippet stays as it was saved.")
            .setNegativeButton("Keep editing", null)
            .setPositiveButton("Discard") { _, _ -> finish() }
            .show()
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() = leave()

    override fun onDestroy() {
        check?.let { main.removeCallbacks(it) }
        super.onDestroy()
    }

    companion object {
        private const val TAG = "IambEditor"

        /** The id of the snippet to change; absent for a new snippet. */
        const val SNIPPET = "com.gotolisto.iamb.extra.SNIPPET"

        /** The folder a new snippet starts in. */
        const val FOLDER = "com.gotolisto.iamb.extra.FOLDER"

        private const val ABBREVIATION = "abbreviation"
        private const val LABEL = "label"
        private const val CONTENT = "content"
        private const val ON = "on"
    }
}
