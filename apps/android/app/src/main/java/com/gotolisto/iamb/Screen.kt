package com.gotolisto.iamb

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Log
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Toast
import com.gotolisto.iamb.sync.SyncRequests
import java.io.File
import java.io.IOException
import uniffi.iamb_ffi.FfiException
import uniffi.iamb_ffi.ImportFormat

/** Where snippets expand on this phone right now: the Accessibility service and the Iamb keyboard. */
internal class Setup(val serviceOn: Boolean, val keyboardOn: Boolean, val keyboardChosen: Boolean) {
    companion object {
        fun read(context: Context): Setup {
            val pkg = context.packageName
            val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
            val resolver = context.contentResolver
            return Setup(
                serviceOn = Settings.Secure.getString(resolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)
                    ?.split(':')
                    ?.any { ComponentName.unflattenFromString(it)?.packageName == pkg } == true,
                keyboardOn = imm.enabledInputMethodList.any { it.packageName == pkg },
                keyboardChosen = Settings.Secure.getString(resolver, Settings.Secure.DEFAULT_INPUT_METHOD)?.startsWith("$pkg/") == true,
            )
        }
    }

    /** Snippets expand in other apps one way or the other. */
    val working get() = serviceOn || keyboardChosen
}

/**
 * What the app's screens share: the redesign's parts ([ui]), a layout drawn edge to edge (a title bar, a scrolling
 * column, a bar at the bottom and a floating button), the three tabs at the bottom, and importing a library file.
 * Screens are made in code (no AndroidX, no layout files, like the rest of the app).
 */
internal open class Screen : Activity() {

    protected val ui by lazy { Ui(this) }

    protected fun dp(v: Float) = ui.dp(v)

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

    protected fun column() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }

    protected fun row() = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
    }

    /**
     * Shows a screen: [content] scrolls between [header] (stays on top) and [footer] (stays at the bottom, above
     * the keyboard); [floating] sits over the content's bottom end, above the footer. Clear of the status bar,
     * the navigation bar and the keyboard. Nothing scrolls sideways.
     */
    protected fun showScreen(
        content: LinearLayout,
        header: View? = null,
        footer: View? = null,
        floating: View? = null,
        sidePadding: Float = 20f,
    ): ScrollView {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            @Suppress("DEPRECATION")
            window.setDecorFitsSystemWindows(false)
        }
        val side = dp(sidePadding)
        val scroll = ScrollView(this).apply {
            clipToPadding = false
            isVerticalScrollBarEnabled = false
            isHorizontalScrollBarEnabled = false
            isFillViewport = true
            overScrollMode = View.OVER_SCROLL_NEVER
            addView(content, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }
        val bottomRoom = if (floating != null) dp(88f) else dp(24f)
        content.setPadding(side, if (header == null) dp(20f) else dp(4f), side, bottomRoom)

        val stack = column()
        if (header != null) stack.addView(header, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        stack.addView(scroll, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        if (footer != null) stack.addView(footer, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))

        val root = FrameLayout(this)
        root.addView(stack, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        val floatingParams = FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM or Gravity.END)
        if (floating != null) root.addView(floating, floatingParams)

        var footerHeight = 0
        root.setOnApplyWindowInsetsListener { _, insets ->
            val (top, bottom) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.ime())
                bars.top to bars.bottom
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetTop to insets.systemWindowInsetBottom
            }
            stack.setPadding(0, top, 0, bottom)
            floatingParams.setMargins(0, 0, side, bottom + footerHeight + dp(16f))
            floating?.layoutParams = floatingParams
            insets
        }
        // The footer's height is known only after layout: place the floating button again once it changes.
        footer?.addOnLayoutChangeListener { v, _, _, _, _, _, _, _, _ ->
            if (v.height != footerHeight) {
                footerHeight = v.height
                root.post { root.requestApplyInsets() }
            }
        }
        setContentView(root)
        return scroll
    }

    /** A title bar: an optional back button on the left, a centred [title], and an optional [end] view. */
    protected fun topBar(title: String, onBack: (() -> Unit)?, end: View? = null): View {
        val bar = row().apply { setPadding(dp(8f), dp(8f), dp(8f), dp(4f)) }
        val back = onBack?.let { action -> ui.iconButton(R.drawable.ic_back, "Back") { action() } }
        bar.addView(back ?: View(this), LinearLayout.LayoutParams(dp(68f), dp(44f)))
        bar.addView(ui.text(title, 17f, 700).apply { gravity = Gravity.CENTER }, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        bar.addView(end ?: View(this), LinearLayout.LayoutParams(dp(68f), dp(44f)))
        return bar
    }

    // ---- the tabs at the bottom ----

    protected enum class Tab { SNIPPETS, TRY, SETTINGS }

    /** Snippets · Try it · Settings. The Snippets screen is the root; the other two open over it. */
    protected fun tabs(current: Tab): View {
        val bar = row().apply {
            setBackgroundColor(Palette.CARD)
            setPadding(0, dp(8f), 0, dp(6f))
            gravity = Gravity.TOP
        }
        val box = column().apply { setBackgroundColor(Palette.CARD) }
        box.addView(View(this).apply { setBackgroundColor(Palette.DIVIDER) }, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(1f)))
        box.addView(bar)
        for ((tab, icon, label) in listOf(
            Triple(Tab.SNIPPETS, R.drawable.ic_snippets, "Snippets"),
            Triple(Tab.TRY, R.drawable.ic_pencil, "Try it"),
            Triple(Tab.SETTINGS, R.drawable.ic_settings, "Settings"),
        )) {
            val on = tab == current
            val item = column().apply {
                gravity = Gravity.CENTER_HORIZONTAL
                isClickable = true
                isFocusable = true
                contentDescription = label
                isSelected = on
                background = ui.rowRipple()
                setPadding(0, dp(2f), 0, dp(4f))
                setOnClickListener { if (!on) go(tab) }
            }
            val iconBox = FrameLayout(this).apply {
                if (on) background = ui.shape(Palette.BUTTER, 999f)
                addView(ui.icon(icon, if (on) Palette.INK else Palette.STONE), FrameLayout.LayoutParams(dp(22f), dp(22f), Gravity.CENTER))
            }
            item.addView(iconBox, LinearLayout.LayoutParams(dp(60f), dp(30f)))
            item.addView(ui.text(label, 12f, if (on) 700 else 600, if (on) Palette.INK else Palette.STONE).apply {
                setPadding(0, dp(3f), 0, 0)
            })
            bar.addView(item, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
        }
        return box
    }

    private fun go(tab: Tab) {
        val root = this is MainActivity
        when (tab) {
            Tab.SNIPPETS -> Unit
            Tab.TRY -> startActivity(Intent(this, OnboardingActivity::class.java).putExtra(OnboardingActivity.PAGE, OnboardingActivity.TRY))
            Tab.SETTINGS -> startActivity(Intent(this, SettingsActivity::class.java))
        }
        if (!root) finish()
        @Suppress("DEPRECATION")
        overridePendingTransition(0, 0)
    }

    // ---- shared actions ----

    protected fun openEditor(id: String? = null) {
        val intent = Intent(this, EditorActivity::class.java)
        if (id != null) intent.putExtra(EditorActivity.SNIPPET, id)
        startActivity(intent)
    }

    /** The Account screen, in the sync process: started by name, so this process never loads its code. */
    protected fun openAccount() {
        startActivity(Intent().setClassName(packageName, "com.gotolisto.iamb.sync.AccountActivity"))
    }

    protected fun openAccessibilitySettings() = startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))

    protected fun openAppInfo() =
        startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))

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

    // ---- importing a library file, or the examples ----

    /** Lets the user pick a library file exported from Iamb on a computer (JSON), or a CSV file. */
    protected fun pickLibraryFile() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "*/*"
            putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/json", "text/csv", "text/comma-separated-values", "text/plain"))
        }
        @Suppress("DEPRECATION")
        startActivityForResult(intent, PICK_FILE)
    }

    @Deprecated("Activity's own result callback; this app uses no AndroidX.")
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

    /** Adds the four example snippets (brb, omw, dd, sig), which the user can delete later. */
    protected fun addExamples() {
        importFrom("examples") { dir ->
            val file = File(dir, "examples.csv")
            file.writeText(Examples.CSV)
            file to ImportFormat.CSV
        }
    }

    /** Called on the main thread when an import has finished, whatever happened. */
    protected open fun imported() = Unit

    /** Copies the file into the app's cache, imports it on the library's thread, and says what happened. */
    private fun importFrom(what: String, prepare: (File) -> Pair<File, ImportFormat>) {
        val lib = Library.get(this)
        val dir = File(cacheDir, "import").apply { mkdirs() }
        Library.io.execute {
            val message = try {
                val (file, format) = prepare(dir)
                try {
                    val result = lib.importFile(file.path, format)
                    importedWords(result.imported.toInt(), result.skipped.toInt())
                } finally {
                    file.delete()
                }
            } catch (e: FfiException.Import) {
                Log.i(TAG, "the $what was not imported: ${e.message}")
                "That file could not be imported, so nothing was added. Choose a library file exported from $APP_NAME (.json) or a CSV file of snippets."
            } catch (t: Throwable) {
                Log.e(TAG, "the $what was not imported", t)
                "The library could not be changed: ${t.message ?: t.javaClass.simpleName}"
            }
            runOnUiThread {
                Toast.makeText(this, message, Toast.LENGTH_LONG).show()
                imported()
            }
            Library.edited(this)
        }
    }

    private fun importedWords(added: Int, skipped: Int): String {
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
                        .firstOrNull { !it.isWhitespace() && it != '﻿' }
                }
                if (first == '{') ImportFormat.JSON else ImportFormat.CSV
            }
        }
    }

    private companion object {
        const val TAG = "IambScreen"
        const val PICK_FILE = 1
    }
}
