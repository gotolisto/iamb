package com.gotolisto.iamb

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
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
import android.widget.Toast
import android.provider.OpenableColumns
import android.util.Log
import com.gotolisto.iamb.sync.SyncRequests
import java.io.File
import java.io.IOException
import uniffi.iamb_ffi.FfiException
import uniffi.iamb_ffi.ImportFormat
import uniffi.iamb_ffi.LibrarySnippet

/**
 * The app's screen. First the recommended way, snippets with the user's own keyboard (the Accessibility
 * service, ADR-0035): what it reads and never reads, shown before the user turns it on, and a step that turns
 * into a check mark. Then the other ways (the text menu, the Iamb keyboard), fields to try snippets in, and
 * the snippets.
 */
class MainActivity : Activity() {

    private lateinit var serviceStep: Step
    private lateinit var restrictedHint: TextView
    private lateinit var restrictedButton: Button
    private lateinit var enableStep: Step
    private lateinit var chooseStep: Step
    private lateinit var snippetList: LinearLayout
    private lateinit var importButton: Button
    private lateinit var libraryButton: Button
    private lateinit var examplesButton: Button
    private var stopListening: (() -> Unit)? = null

    /** One setup step: a number or a check, a title, a line of detail, and its button. */
    private class Step(val badge: TextView, val detail: TextView, val button: Button)

    private val night get() =
        resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
    private val accent get() = if (night) 0xFF5EC4B6.toInt() else 0xFF0F766E.toInt()
    private val muted get() = if (night) 0xFF9AA0A6.toInt() else 0xFF5F6368.toInt()
    private val card get() = if (night) 0xFF26282B.toInt() else 0xFFF1F3F4.toInt()

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics).toInt()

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
        column.addView(text("Snippets on Android · test build $version", 14f, color = muted).apply { setPadding(0, 0, 0, dp(16f)) })

        // ---- with your own keyboard ----
        column.addView(heading("With your own keyboard").apply { setPadding(0, 0, 0, dp(6f)) })
        column.addView(disclosure())
        serviceStep = step(column, "1", "Turn on Iamb in Accessibility", "Open Accessibility settings") {
            startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        }
        restrictedHint = text(
            "Is Iamb greyed out there? Android blocks this for apps installed from a file until you allow it: " +
                "open App info, tap ⋮ (top right), choose Allow restricted settings, then try again.",
            14f, color = muted,
        )
        column.addView(restrictedHint)
        restrictedButton = Button(this).apply {
            text = "Open App info"
            isAllCaps = false
            setOnClickListener {
                startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
            }
        }
        column.addView(restrictedButton, LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply { bottomMargin = dp(6f) })

        column.addView(heading("Try it"))
        column.addView(field("Message: type an abbreviation and a space", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES))
        column.addView(field("Search box: Enter says Search", InputType.TYPE_CLASS_TEXT, EditorInfo.IME_ACTION_SEARCH))
        column.addView(field("Password: snippets never expand here", InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD))
        column.addView(text(
            "If your keyboard autocorrects an abbreviation (omw → now), add the abbreviation to your keyboard's dictionary.",
            13f, color = muted,
        ))

        column.addView(heading("Your snippets"))
        snippetList = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        column.addView(snippetList)
        libraryButton = Button(this).apply {
            text = "Open the library"
            isAllCaps = false
            setOnClickListener { startActivity(Intent(this@MainActivity, LibraryActivity::class.java)) }
        }
        column.addView(libraryButton, wrap())
        column.addView(Button(this).apply {
            text = "New snippet"
            isAllCaps = false
            setOnClickListener { startActivity(Intent(this@MainActivity, EditorActivity::class.java)) }
        }, wrap())
        importButton = Button(this).apply {
            text = "Import a library file…"
            isAllCaps = false
            setOnClickListener { pickFile() }
        }
        column.addView(importButton, wrap())
        examplesButton = Button(this).apply {
            text = "Add example snippets"
            isAllCaps = false
            setOnClickListener { addExamples() }
        }
        column.addView(examplesButton, wrap())
        column.addView(text(
            "On a computer, export your library from Iamb (Library → Export), then open the file here. " +
                "Snippets whose abbreviation is here already are left out.",
            13f, color = muted,
        ))

        // ---- sync ----
        column.addView(heading("Sync"))
        column.addView(text(
            "Sign in to have the same snippets on your computers and on this phone. Changes on either side arrive " +
                "on the other.",
            15f,
        ))
        column.addView(Button(this).apply {
            text = "Account…"
            isAllCaps = false
            // By name: the account screen runs in the sync process, and this one never loads its code.
            setOnClickListener { startActivity(Intent().setClassName(packageName, "com.gotolisto.iamb.sync.AccountActivity")) }
        }, wrap())

        // ---- other ways ----
        column.addView(heading("Other ways"))
        column.addView(text(
            "Text menu, nothing to turn on: select an abbreviation, then tap Iamb in the menu next to Copy and " +
                "Paste (it may be under ⋮). Select any other text to pick a snippet from the list.",
            15f,
        ).apply { setPadding(0, 0, 0, dp(12f)) })
        column.addView(text("The Iamb keyboard, if you prefer it to yours. While it is on, the Accessibility service pauses.", 15f).apply { setPadding(0, 0, 0, dp(8f)) })
        enableStep = step(column, "A", "Turn on the Iamb keyboard", "Open keyboard settings") {
            startActivity(Intent(Settings.ACTION_INPUT_METHOD_SETTINGS))
        }
        chooseStep = step(column, "B", "Switch to Iamb", "Choose keyboard") {
            (getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager).showInputMethodPicker()
        }

        column.addView(text(
            "The keyboard and the Accessibility service have no network code. Only sync, after you sign in, " +
                "uses the network, in a separate part of the app.",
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
        stopListening = Library.onChange { showSnippets() }
        Library.changed(this)
    }

    override fun onDestroy() {
        stopListening?.invoke()
        stopListening = null
        super.onDestroy()
    }

    /** The library's snippets, or why there are none. */
    private fun showSnippets() {
        snippetList.removeAllViews()
        val problem = Library.problem
        val list = Library.snippets
        when {
            problem != null -> snippetList.addView(text("The library could not be read: $problem", 15f, color = muted))
            list == null -> snippetList.addView(text("Reading the library…", 15f, color = muted))
            list.isEmpty() -> snippetList.addView(text(
                "No snippets on this phone yet. Write one with New snippet, import the library file you exported on a computer, or start with " +
                    "four examples (brb, omw, dd, sig) that you can delete later.",
                15f,
            ))
            else -> {
                // The first few here; all of them, by folder and with search, in the library.
                for (s in list.take(SHOWN)) snippetList.addView(row(s))
                if (list.size > SHOWN) snippetList.addView(text("and ${list.size - SHOWN} more", 14f, color = muted))
            }
        }
        examplesButton.visibility = if (list != null && list.isEmpty()) View.VISIBLE else View.GONE
        libraryButton.text = if (list.isNullOrEmpty()) "Open the library" else "Open the library (${list.size})"
    }

    private fun row(s: LibrarySnippet): View {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(6f), 0, dp(6f))
            setOnClickListener {
                startActivity(Intent(this@MainActivity, EditorActivity::class.java).putExtra(EditorActivity.SNIPPET, s.id))
            }
        }
        row.addView(text(s.abbreviation, 16f, bold = true, color = if (s.enabled) accent else muted).apply {
            typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)
            minWidth = dp(56f)
            setPadding(0, 0, dp(10f), 0)
        })
        val shown = buildString {
            append(s.label.ifEmpty { s.preview })
            if (!s.enabled) append("  (off)")
        }
        row.addView(text(shown, 16f, color = if (s.enabled) null else muted).apply { maxLines = 2 },
            LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        return row
    }

    // ---- import ----

    private fun pickFile() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/json", "text/csv", "text/comma-separated-values", "text/plain"))
        }
        @Suppress("DEPRECATION")
        startActivityForResult(intent, PICK_FILE)
    }

    @Deprecated("Activity's own result callback; this screen uses no AndroidX.")
    @Suppress("DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val uri = data?.data
        if (requestCode != PICK_FILE || resultCode != RESULT_OK || uri == null) return
        val name = displayName(uri)
        val mime = contentResolver.getType(uri)
        importFrom("library file") { dir ->
            val file = File(dir, "import")
            contentResolver.openInputStream(uri)?.use { input -> file.outputStream().use { input.copyTo(it) } }
                ?: throw IOException("the file could not be opened")
            file to formatOf(name, mime, file)
        }
    }

    private fun addExamples() {
        importFrom("examples") { dir ->
            val file = File(dir, "examples.csv")
            file.writeText(Examples.CSV)
            file to ImportFormat.CSV
        }
    }

    /** Copies the file into the app's cache, imports it on the library's thread, and says what happened. */
    private fun importFrom(what: String, prepare: (File) -> Pair<File, ImportFormat>) {
        importButton.isEnabled = false
        examplesButton.isEnabled = false
        val lib = Library.get(this)
        val dir = File(cacheDir, "import").apply { mkdirs() }
        Library.io.execute {
            val message = try {
                val (file, format) = prepare(dir)
                try {
                    val result = lib.importFile(file.path, format)
                    imported(result.imported.toInt(), result.skipped.toInt())
                } finally {
                    file.delete()
                }
            } catch (e: FfiException.Import) {
                Log.i(TAG, "the $what was not imported: ${e.message}")
                "That file could not be imported, so nothing was added. Choose a library file exported from Iamb (.json) or a CSV file of snippets."
            } catch (t: Throwable) {
                Log.e(TAG, "the $what was not imported", t)
                "The library could not be changed: ${t.message ?: t.javaClass.simpleName}"
            }
            runOnUiThread {
                importButton.isEnabled = true
                examplesButton.isEnabled = true
                Toast.makeText(this, message, Toast.LENGTH_LONG).show()
            }
            Library.edited(this)
        }
    }

    private fun imported(added: Int, skipped: Int): String {
        val first = when (added) {
            0 -> "No snippets were added."
            1 -> "Added 1 snippet."
            else -> "Added $added snippets."
        }
        val second = when (skipped) {
            0 -> ""
            1 -> " 1 was left out because its abbreviation is here already."
            else -> " $skipped were left out because their abbreviations are here already."
        }
        return first + second
    }

    private fun displayName(uri: Uri): String? =
        runCatching {
            contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        }.getOrNull()

    /** JSON or CSV, from the file's name, its type, or its first character. */
    private fun formatOf(name: String?, mime: String?, file: File): ImportFormat {
        val lower = name?.lowercase().orEmpty()
        return when {
            lower.endsWith(".json") || mime == "application/json" -> ImportFormat.JSON
            lower.endsWith(".csv") || mime == "text/csv" || mime == "text/comma-separated-values" -> ImportFormat.CSV
            else -> {
                val first = file.inputStream().use { input ->
                    generateSequence { input.read().takeIf { it >= 0 } }
                        .map { it.toChar() }
                        .firstOrNull { !it.isWhitespace() && it != '\uFEFF' }
                }
                if (first == '{') ImportFormat.JSON else ImportFormat.CSV
            }
        }
    }

    private fun wrap() =
        LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT)

    /** What the service reads and never reads, shown before the user turns it on (ADR-0035, rule 8). */
    private fun disclosure(): View {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14f), dp(12f), dp(14f), dp(12f))
            background = GradientDrawable().apply {
                cornerRadius = dp(14f).toFloat()
                setStroke(dp(1f), muted)
            }
        }
        box.addView(text("What Iamb can see", 15f, bold = true).apply { setPadding(0, 0, 0, dp(4f)) })
        box.addView(text(
            "Android lists Iamb under Accessibility because that is how an app may change text in other apps. " +
                "Iamb uses it only to swap an abbreviation for its snippet:\n" +
                "•  It looks only at the text box you are typing in, and only at the word before the cursor.\n" +
                "•  It never reads password boxes or anything else on screen.\n" +
                "•  It keeps nothing and sends nothing: it runs apart from sync, with no network code.",
            14f,
        ))
        parentMargin(box, dp(10f))
        return box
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
        val keyboardOn = imm.enabledInputMethodList.any { it.packageName == packageName }
        val keyboardChosen = Settings.Secure.getString(contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)
            ?.startsWith("$packageName/") == true
        val serviceOn = Settings.Secure.getString(contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
            ?.split(':')
            ?.any { ComponentName.unflattenFromString(it)?.packageName == packageName } == true

        show(serviceStep, "1", serviceOn,
            when {
                serviceOn && keyboardChosen -> "On, but paused: the Iamb keyboard is active and expands by itself."
                serviceOn -> "On. Type brb and a space in any app, with your own keyboard."
                else -> "In the list, open Iamb (it may be under Installed apps or Downloaded apps) and switch it on."
            },
            true,
        )
        val restricted = !serviceOn && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU
        restrictedHint.visibility = if (restricted) View.VISIBLE else View.GONE
        restrictedButton.visibility = if (restricted) View.VISIBLE else View.GONE

        show(enableStep, "A", keyboardOn, if (keyboardOn) "Done." else "In the list, switch Iamb on and accept the warning.", true)
        show(chooseStep, "B", keyboardChosen,
            when {
                keyboardChosen -> "Done. Iamb is your keyboard now; its 🌐 key switches back."
                keyboardOn -> "Pick Iamb in the list."
                else -> "Turn it on first."
            },
            keyboardOn,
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

    private fun parentMargin(view: View, bottom: Int) {
        view.layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)
            .apply { bottomMargin = bottom }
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

    private companion object {
        const val TAG = "IambMain"
        const val PICK_FILE = 1

        /** How many snippets this screen lists before "and N more". */
        const val SHOWN = 5
    }
}
