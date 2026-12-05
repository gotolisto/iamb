package com.gotolisto.iamb

import android.app.AlertDialog
import android.content.Intent
import android.graphics.Typeface
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.InputType
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.TextWatcher
import android.text.style.StyleSpan
import android.util.Log
import android.view.Gravity
import android.view.View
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
    private lateinit var showOther: Button
    private lateinit var labelField: EditText
    private lateinit var content: EditText
    private lateinit var folderPicker: Spinner
    private lateinit var on: Switch
    private lateinit var saveButton: Button

    private val main = Handler(Looper.getMainLooper())
    private var check: Runnable? = null
    private var checkNumber = 0
    private var problem: AbbreviationProblem? = null
    private var otherId: String? = null
    private var busy = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        id = intent.getStringExtra(SNIPPET)
        val column = column()
        column.addView(text(if (id == null) "New snippet" else "Edit snippet", 30f, bold = true).apply {
            setPadding(0, 0, 0, dp(4f))
        })
        form = column()
        column.addView(form)
        showColumn(column)
        form.addView(text("Opening…", 15f, color = muted))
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
                        form.addView(text("The library could not be read. Try again.", 15f, color = alert))
                    },
                )
            }
        }
    }

    private fun build(state: Bundle?) {
        form.removeAllViews()
        val s = saved
        val startFolder = state?.getString(FOLDER) ?: s?.folderId ?: intent.getStringExtra(FOLDER) ?: folders.firstOrNull()?.id

        form.addView(label("Abbreviation"))
        abbreviation = EditText(this).apply {
            hint = "What you type, like ;sig"
            // No suggestions: a keyboard must not "correct" ;sig into something else.
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            typeface = Typeface.MONOSPACE
            isSingleLine = true
            setText(s?.abbreviation ?: folders.firstOrNull { it.id == startFolder }?.abbreviationPrefix.orEmpty())
            setSelection(text.length)
        }
        noExpansion(abbreviation)
        form.addView(abbreviation)
        abbreviationMessage = text("", 14f, color = alert).apply { visibility = View.GONE }
        form.addView(abbreviationMessage)
        showOther = button("Show that snippet") {
            otherId?.let { other -> startActivity(Intent(this, EditorActivity::class.java).putExtra(SNIPPET, other)) }
        }.apply { visibility = View.GONE }
        form.addView(showOther, wrap())

        form.addView(label("Label (optional)"))
        labelField = EditText(this).apply {
            hint = "A name to find it by"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            isSingleLine = true
            setText(s?.label.orEmpty())
        }
        noExpansion(labelField)
        form.addView(labelField)

        form.addView(label("Content"))
        content = EditText(this).apply {
            hint = "The text it becomes"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            isSingleLine = false
            minLines = 4
            gravity = Gravity.TOP or Gravity.START
            setText(s?.body.orEmpty())
        }
        noExpansion(content)
        form.addView(content)
        form.addView(text(
            "Macros like {date} and {cursor} work as on a computer. Fill-in blanks and key presses are left out on this phone for now.",
            13f, color = muted,
        ))

        val folderLabel = label("Folder")
        form.addView(folderLabel)
        folderPicker = Spinner(this).apply {
            adapter = ArrayAdapter(
                this@EditorActivity,
                android.R.layout.simple_spinner_dropdown_item,
                folders.map { " ".repeat(it.depth.toInt()) + it.name },
            )
            setSelection(folders.indexOfFirst { it.id == startFolder }.coerceAtLeast(0))
            onItemSelectedListener = object : AdapterView.OnItemSelectedListener {
                override fun onItemSelected(parent: AdapterView<*>?, view: View?, position: Int, rowId: Long) = scheduleCheck()
                override fun onNothingSelected(parent: AdapterView<*>?) = Unit
            }
        }
        form.addView(folderPicker)
        if (folders.size <= 1) {
            folderPicker.visibility = View.GONE
            folderLabel.visibility = View.GONE
        }

        on = Switch(this).apply {
            text = "On (expands when typed)"
            isChecked = s?.enabled ?: true
            setPadding(0, dp(14f), 0, dp(6f))
        }
        form.addView(on, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))

        val actions = row().apply { setPadding(0, dp(12f), 0, 0) }
        saveButton = button("Save") { save() }
        actions.addView(saveButton, wrap())
        actions.addView(button("Cancel") { leave() }, wrap())
        form.addView(actions)
        if (s != null) {
            form.addView(button("Delete…") { confirmDelete() }.apply { setTextColor(alert) }, wrap().apply { topMargin = dp(18f) })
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
            override fun afterTextChanged(e: Editable?) = scheduleCheck()
        })
        if (s == null) abbreviation.requestFocus()
        if (s != null || abbreviation.text.isNotEmpty()) scheduleCheck()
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
        val words = found?.let { words(it, typed) }
        abbreviationMessage.text = words ?: ""
        abbreviationMessage.visibility = if (words == null) View.GONE else View.VISIBLE
        showOther.visibility = if (otherId != null) View.VISIBLE else View.GONE
    }

    /** The UX specification's words for [p] (§4.3, messages under the Abbreviation field). */
    private fun words(p: AbbreviationProblem, typed: String): CharSequence = when (p) {
        is AbbreviationProblem.Empty -> "Type an abbreviation."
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
