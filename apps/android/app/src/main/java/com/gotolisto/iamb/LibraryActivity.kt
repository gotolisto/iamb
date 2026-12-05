package com.gotolisto.iamb

import android.content.Intent
import android.graphics.Typeface
import android.os.Bundle
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.View
import android.widget.EditText
import android.widget.LinearLayout
import uniffi.iamb_ffi.LibrarySnippet

/**
 * The library: every snippet on the phone, by folder, with a search field and "New snippet". Tapping a snippet
 * opens it in the editor. Runs in the main process; reads go through [Library] (never the network), and the
 * list follows changes made here and by sync.
 */
internal class LibraryActivity : Screen() {

    private lateinit var search: EditText
    private lateinit var list: LinearLayout
    private var stopListening: (() -> Unit)? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val column = column()
        column.addView(text("Library", 30f, bold = true).apply { setPadding(0, 0, 0, dp(12f)) })
        search = EditText(this).apply {
            hint = "Search abbreviations, labels and content"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            isSingleLine = true
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
                override fun afterTextChanged(s: Editable?) = show()
            })
        }
        noExpansion(search)
        column.addView(search)
        column.addView(button("New snippet") { open(null) }, wrap())
        list = column()
        column.addView(list)
        showColumn(column)
        stopListening = Library.onChange { show() }
        Library.changed(this)
    }

    override fun onDestroy() {
        stopListening?.invoke()
        stopListening = null
        super.onDestroy()
    }

    private fun open(id: String?) {
        val intent = Intent(this, EditorActivity::class.java)
        if (id != null) intent.putExtra(EditorActivity.SNIPPET, id)
        startActivity(intent)
    }

    private fun show() {
        list.removeAllViews()
        val problem = Library.problem
        val all = Library.snippets
        when {
            problem != null -> { list.addView(text("The library could not be read: $problem", 15f, color = muted)); return }
            all == null -> { list.addView(text("Reading the library…", 15f, color = muted)); return }
            all.isEmpty() -> {
                list.addView(text("No snippets yet. Tap New snippet to write one, or import a library file on the first screen.", 15f))
                return
            }
        }
        val query = search.text.toString().trim().lowercase()
        val shown = all!!.filter { query.isEmpty() || matches(it, query) }
        if (shown.isEmpty()) {
            list.addView(text("No snippets match “${search.text.toString().trim()}”.", 15f, color = muted).apply {
                setPadding(0, dp(12f), 0, 0)
            })
            return
        }
        // By folder, in the folder tree's order; a snippet whose folder the list does not know (yet) goes last.
        val byFolder = shown.groupBy { it.folderId }
        val folders = Library.folders
        val oneFolder = folders.size <= 1 && byFolder.size <= 1
        for (folder in folders) {
            val snippets = byFolder[folder.id] ?: continue
            if (!oneFolder) list.addView(heading(folder.path))
            snippets.forEach { list.addView(snippetRow(it)) }
        }
        val known = folders.map { it.id }.toSet()
        val rest = shown.filter { it.folderId !in known }
        if (rest.isNotEmpty()) {
            if (!oneFolder) list.addView(heading("Other"))
            rest.forEach { list.addView(snippetRow(it)) }
        }
    }

    private fun matches(s: LibrarySnippet, query: String) =
        s.abbreviation.lowercase().contains(query) || s.label.lowercase().contains(query) ||
            s.preview.lowercase().contains(query)

    private fun heading(path: String) = text(path, 14f, bold = true, color = muted).apply { setPadding(0, dp(18f), 0, dp(4f)) }

    private fun snippetRow(s: LibrarySnippet): View {
        val row = row().apply {
            setPadding(0, dp(10f), 0, dp(10f))
            isClickable = true
            isFocusable = true
            val ripple = android.util.TypedValue()
            if (theme.resolveAttribute(android.R.attr.selectableItemBackground, ripple, true)) setBackgroundResource(ripple.resourceId)
            setOnClickListener { open(s.id) }
            contentDescription = "${s.abbreviation}, ${s.label.ifEmpty { s.preview }}${if (s.enabled) "" else ", off"}"
        }
        row.addView(text(s.abbreviation, 16f, bold = true, color = if (s.enabled) accent else muted).apply {
            typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
            minWidth = dp(64f)
            setPadding(0, 0, dp(12f), 0)
        })
        val words = column()
        if (s.label.isNotEmpty()) words.addView(text(s.label, 16f, color = if (s.enabled) null else muted).apply { maxLines = 1 })
        words.addView(text(
            if (s.enabled) s.preview else "${s.preview}  (off)",
            if (s.label.isEmpty()) 16f else 14f,
            color = muted,
        ).apply { maxLines = 2 })
        row.addView(words, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        return row
    }
}
