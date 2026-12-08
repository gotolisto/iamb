package com.gotolisto.iamb

import android.annotation.SuppressLint
import com.gotolisto.iamb.Expansion.refreshClock
import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.StateListDrawable
import android.inputmethodservice.InputMethodService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.InputType
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.WindowInsets
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.LinearLayout
import android.widget.TextView
import uniffi.iamb_ffi.ImeAction
import uniffi.iamb_ffi.ImeBoundary
import uniffi.iamb_ffi.ImeEngine

/**
 * The Iamb keyboard, test version: QWERTY with shift, a numbers-and-symbols layer, and the Rust engine
 * behind it.
 *
 * The contract with the engine (crates/iamb-ffi): the typed character is already in the field when
 * `onChar` is called, so the engine's `DeleteBack` counts the abbreviation and the delimiter that are on
 * screen. Edits come back as a short list, applied in order, and only when the field really shows what
 * the engine expects before the caret (the user may have tapped elsewhere in the field since).
 *
 * If the engine fails to load or fails a call, the keyboard keeps typing and says snippets are off.
 */
class IambIme : InputMethodService() {

    private enum class Layer { LETTERS, SYMBOLS }
    private enum class Shift { OFF, ONCE, LOCKED }

    private var engine: ImeEngine? = null
    private var stopListening: (() -> Unit)? = null

    /** Why snippets are off, shown on the keyboard; null while they work. */
    private var engineProblem: String? = null

    /** A short note for the tester (why an expansion was skipped), shown on the top line for a few seconds. */
    private var note: String? = null
    private val clearNote = Runnable { note = null; updateStatus() }

    private var layer = Layer.LETTERS
    private var shift = Shift.OFF
    private var lastShiftTap = 0L
    private var passwordField = false

    /** A field of Iamb's own editor: nothing is expanded there (it is where abbreviations are written). */
    private var ownField = false
    private var selStart = -1
    private var selEnd = -1

    private var status: TextView? = null
    private var keys: LinearLayout? = null
    private val letterKeys = mutableListOf<Pair<TextView, Char>>()
    private var shiftView: TextView? = null
    private val handler = Handler(Looper.getMainLooper())

    // ---- lifecycle ----

    override fun onCreate() {
        super.onCreate()
        Library.engine(this) { built ->
            engine?.close()
            engine = built
            engineProblem = if (built == null) "Snippets are off: the library did not load." else null
            // A field may have got the keyboard while the library was loading.
            val info = currentInputEditorInfo
            if (built != null && currentInputStarted && info != null && info.inputType != InputType.TYPE_NULL) {
                refreshClock()
                withEngine(Unit) { it.startInput(info.packageName ?: "unknown", passwordField || ownField) }
            }
            updateStatus()
        }
        // After an import, an edit or a sync, the engine reads the library again.
        stopListening = Library.onChange {
            engine?.let { Library.reload(this, it) }
            updateStatus()
        }
    }

    override fun onDestroy() {
        stopListening?.invoke()
        stopListening = null
        handler.removeCallbacksAndMessages(null)
        engine?.close()
        engine = null
        super.onDestroy()
    }

    override fun onStartInput(attribute: EditorInfo, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        selStart = attribute.initialSelStart
        selEnd = attribute.initialSelEnd
        passwordField = isPasswordField(attribute.inputType)
        ownField = attribute.packageName == packageName &&
            attribute.privateImeOptions?.contains(Expansion.NO_EXPAND) == true
        if (attribute.inputType == InputType.TYPE_NULL) {
            // No text field: fail closed.
            withEngine(Unit) { it.finishInput() }
            return
        }
        refreshClock()
        withEngine(Unit) { it.startInput(attribute.packageName ?: "unknown", passwordField || ownField) }
    }

    override fun onStartInputView(info: EditorInfo, restarting: Boolean) {
        super.onStartInputView(info, restarting)
        layer = when (info.inputType and InputType.TYPE_MASK_CLASS) {
            InputType.TYPE_CLASS_NUMBER, InputType.TYPE_CLASS_PHONE, InputType.TYPE_CLASS_DATETIME -> Layer.SYMBOLS
            else -> Layer.LETTERS
        }
        shift = Shift.OFF
        autoShift()
        render()
    }

    override fun onFinishInput() {
        withEngine(Unit) { it.finishInput() }
        super.onFinishInput()
    }

    override fun onUpdateSelection(
        oldSelStart: Int,
        oldSelEnd: Int,
        newSelStart: Int,
        newSelEnd: Int,
        candidatesStart: Int,
        candidatesEnd: Int,
    ) {
        super.onUpdateSelection(oldSelStart, oldSelEnd, newSelStart, newSelEnd, candidatesStart, candidatesEnd)
        selStart = newSelStart
        selEnd = newSelEnd
        // Selecting text ends the word being typed: whatever is typed next replaces the selection.
        if (newSelStart != newSelEnd) withEngine(Unit) { it.onBoundary(ImeBoundary.OTHER) }
    }

    /** A password field: nothing is matched or kept there (Iamb's privacy rule, ADR-0012). */
    private fun isPasswordField(inputType: Int): Boolean {
        val cls = inputType and InputType.TYPE_MASK_CLASS
        val variation = inputType and InputType.TYPE_MASK_VARIATION
        return when (cls) {
            InputType.TYPE_CLASS_TEXT ->
                variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD
            InputType.TYPE_CLASS_NUMBER -> variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD
            else -> false
        }
    }

    // ---- the engine ----

    /** Runs one engine call. A failure turns snippets off for this session instead of crashing the keyboard. */
    private fun <T> withEngine(fallback: T, call: (ImeEngine) -> T): T {
        val e = engine ?: return fallback
        return try {
            call(e)
        } catch (t: Throwable) {
            Log.e(TAG, "an engine call failed; snippets are off until the keyboard restarts", t)
            engine = null
            runCatching { e.close() }
            engineProblem = "Snippets are off after an error. Switch keyboards to restart them."
            updateStatus()
            fallback
        }
    }

    /** The phone's time, for `{date}` and `{time}`. Cheap; done before every key so a long-open field stays right. */
    private fun refreshClock() {
        withEngine(Unit) { it.refreshClock() }
    }

    private fun apply(ic: InputConnection, actions: List<ImeAction>) {
        if (actions.isEmpty()) return
        val delete = actions.firstOrNull { it is ImeAction.DeleteBack } as ImeAction.DeleteBack?
        if (delete != null && !fieldShows(ic, delete)) {
            // The caret moved (a tap, or the app changed the text) without the engine knowing.
            // Leave the field alone rather than delete the wrong characters, and start a new word.
            Log.i(TAG, "expansion skipped: the field does not show the abbreviation before the caret")
            withEngine(Unit) { it.onBoundary(ImeBoundary.OTHER) }
            showNote("Skipped: the text before the cursor didn't match")
            return
        }
        ic.beginBatchEdit()
        try {
            for (action in actions) {
                when (action) {
                    is ImeAction.DeleteBack -> ic.deleteSurroundingTextInCodePoints(action.count.toInt(), 0)
                    is ImeAction.TypeText -> ic.commitText(action.text, 1)
                    // One Left per grapheme cluster, the engine's unit for MoveCaretBack.
                    is ImeAction.MoveCaretBack -> repeat(action.count.toInt()) {
                        ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_LEFT))
                        ic.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_LEFT))
                    }
                }
            }
        } finally {
            ic.endBatchEdit()
        }
    }

    /** The field shows the abbreviation (and delimiter) right before the caret, at the start of a word if it must be. */
    private fun fieldShows(ic: InputConnection, d: ImeAction.DeleteBack): Boolean {
        val before = ic.getTextBeforeCursor(d.expected.length + 1, 0) ?: return false
        return Expansion.shows(before, d)
    }

    // ---- keys ----

    private fun typeChar(raw: String) {
        val ic = currentInputConnection ?: return
        val ch = if (layer == Layer.LETTERS && shift != Shift.OFF) raw.uppercase() else raw
        ic.commitText(ch, 1)
        refreshClock()
        apply(ic, withEngine(emptyList()) { it.onChar(ch) })
        if (shift == Shift.ONCE) shift = Shift.OFF
        autoShift()
        refresh()
    }

    private fun backspace() {
        val ic = currentInputConnection ?: return
        if (selStart >= 0 && selStart != selEnd) {
            // Text is selected: Backspace deletes the selection.
            ic.commitText("", 1)
            withEngine(Unit) { it.onBoundary(ImeBoundary.OTHER) }
        } else if (ic.getTextBeforeCursor(1, 0).isNullOrEmpty()) {
            // Nothing before the caret: send the key, which some apps act on (removing a chip, going back).
            sendDownUpKeyEvents(KeyEvent.KEYCODE_DEL)
        } else {
            ic.deleteSurroundingTextInCodePoints(1, 0)
            // Tell the engine when the caret is now at a word start (start of the field, after a space
            // or punctuation): Backspace past what it remembers would otherwise hold the next abbreviation.
            val before = ic.getTextBeforeCursor(2, 0)
            val wordStart = before != null &&
                (before.isEmpty() || !Character.isLetterOrDigit(Character.codePointBefore(before, before.length)))
            apply(ic, withEngine(emptyList()) { it.onBackspace(wordStart) })
        }
        autoShift()
        refresh()
    }

    private fun enter() {
        val ic = currentInputConnection ?: return
        val info = currentInputEditorInfo
        val action = enterAction(info)
        when {
            action != null -> ic.performEditorAction(action)
            info != null && info.inputType and InputType.TYPE_TEXT_FLAG_MULTI_LINE != 0 -> ic.commitText("\n", 1)
            else -> sendDownUpKeyEvents(KeyEvent.KEYCODE_ENTER)
        }
        apply(ic, withEngine(emptyList()) { it.onBoundary(ImeBoundary.ENTER) })
        autoShift()
        refresh()
    }

    /** The editor action Enter performs (Send, Search, Go…), or null when Enter types a new line. */
    private fun enterAction(info: EditorInfo?): Int? {
        info ?: return null
        if (info.imeOptions and EditorInfo.IME_FLAG_NO_ENTER_ACTION != 0) return null
        val action = info.imeOptions and EditorInfo.IME_MASK_ACTION
        return if (action == EditorInfo.IME_ACTION_NONE || action == EditorInfo.IME_ACTION_UNSPECIFIED) null else action
    }

    private fun enterLabel(): String = when (enterAction(currentInputEditorInfo)) {
        EditorInfo.IME_ACTION_GO -> "Go"
        EditorInfo.IME_ACTION_SEARCH -> "Search"
        EditorInfo.IME_ACTION_SEND -> "Send"
        EditorInfo.IME_ACTION_NEXT -> "Next"
        EditorInfo.IME_ACTION_DONE -> "Done"
        EditorInfo.IME_ACTION_PREVIOUS -> "Back"
        else -> "↵"
    }

    private fun tapShift() {
        val now = SystemClock.uptimeMillis()
        shift = when {
            shift == Shift.LOCKED -> Shift.OFF
            shift == Shift.ONCE && now - lastShiftTap < DOUBLE_TAP_MS -> Shift.LOCKED
            shift == Shift.ONCE -> Shift.OFF
            else -> Shift.ONCE
        }
        lastShiftTap = now
        refresh()
    }

    /** Capitals where the field asks for them (start of a sentence, of a name…), unless caps lock is on. */
    private fun autoShift() {
        if (shift == Shift.LOCKED || layer != Layer.LETTERS) return
        val info = currentInputEditorInfo ?: return
        val ic = currentInputConnection ?: return
        val caps = info.inputType != InputType.TYPE_NULL && ic.getCursorCapsMode(info.inputType) != 0
        shift = if (caps) Shift.ONCE else Shift.OFF
    }

    private fun nextKeyboard() {
        val switched = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            switchToNextInputMethod(false)
        } else {
            val token = window?.window?.attributes?.token
            @Suppress("DEPRECATION")
            inputMethodManager().switchToNextInputMethod(token, false)
        }
        if (!switched) inputMethodManager().showInputMethodPicker()
    }

    private fun inputMethodManager() = getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager

    // ---- the keyboard view ----

    private class Palette(
        val background: Int,
        val key: Int,
        val keyPressed: Int,
        val function: Int,
        val text: Int,
        val muted: Int,
        val accent: Int,
        val onAccent: Int,
        val warning: Int,
    )

    private fun palette(): Palette {
        val night = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        return if (night) {
            Palette(0xFF1B1C1E.toInt(), 0xFF3A3C40.toInt(), 0xFF5A5D63.toInt(), 0xFF2B2D31.toInt(),
                0xFFE8EAED.toInt(), 0xFF9AA0A6.toInt(), 0xFF5EC4B6.toInt(), 0xFF0B2B27.toInt(), 0xFFF2B8B5.toInt())
        } else {
            Palette(0xFFE6E8EB.toInt(), Color.WHITE, 0xFFC9CDD2.toInt(), 0xFFD3D6DB.toInt(),
                0xFF1F2124.toInt(), 0xFF5F6368.toInt(), 0xFF0F766E.toInt(), Color.WHITE, 0xFFB3261E.toInt())
        }
    }

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics)

    override fun onCreateInputView(): View {
        val p = palette()
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(p.background)
            setPadding(dp(3f).toInt(), 0, dp(3f).toInt(), dp(4f).toInt())
        }
        status = TextView(this).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(10f).toInt(), 0, dp(10f).toInt(), 0)
            isSingleLine = true
        }
        root.addView(status, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(32f).toInt()))
        keys = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(keys, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        // Keep the keys above the gesture bar / navigation buttons when the window reaches under them.
        val basePad = dp(4f).toInt()
        root.setOnApplyWindowInsetsListener { v, insets ->
            val bottom = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                insets.getInsets(WindowInsets.Type.navigationBars()).bottom
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetBottom
            }
            v.setPadding(v.paddingLeft, v.paddingTop, v.paddingRight, basePad + bottom)
            insets
        }
        render()
        return root
    }

    private fun showNote(text: String) {
        note = text
        handler.removeCallbacks(clearNote)
        handler.postDelayed(clearNote, NOTE_MS)
        updateStatus()
    }

    private fun updateStatus() {
        val view = status ?: return
        val p = palette()
        val problem = engineProblem
        val shownNote = note
        when {
            problem != null -> { view.text = "⚠  $problem"; view.setTextColor(p.warning) }
            shownNote != null -> { view.text = "ⓘ  $shownNote"; view.setTextColor(p.text) }
            passwordField -> { view.text = "🔒  Password field: snippets are off here"; view.setTextColor(p.muted) }
            ownField -> { view.text = "$APP_NAME's editor: snippets do not expand here"; view.setTextColor(p.muted) }
            else -> {
                val count = Library.snippets?.count { it.enabled }
                view.text = when (count) {
                    null -> "Snippets on"
                    0 -> "No snippets yet  ·  open $APP_NAME to add some"
                    1 -> "Snippets on  ·  1 snippet"
                    else -> "Snippets on  ·  $count snippets"
                }
                view.setTextColor(p.muted)
            }
        }
    }

    /**
     * Updates the keys in place (letters, shift, status). Called after every key: rebuilding the views
     * there would remove the key under the finger (Backspace would never see its finger lift).
     */
    private fun refresh() {
        updateStatus()
        val caps = shift != Shift.OFF
        for ((view, c) in letterKeys) view.text = (if (caps) c.uppercaseChar() else c).toString()
        shiftView?.let(::styleShift)
    }

    /** Builds the rows for the current layer. Only when the layer or the field changes. */
    private fun render() {
        updateStatus()
        val box = keys ?: return
        box.removeAllViews()
        letterKeys.clear()
        shiftView = null
        val p = palette()
        val rows: List<List<View>> = if (layer == Layer.LETTERS) {
            fun letters(row: String) = row.map { c -> charKey(c.toString(), c.toString()).also { letterKeys += it to c } }
            listOf(
                letters("qwertyuiop"),
                listOf(spacer(0.5f)) + letters("asdfghjkl") + spacer(0.5f),
                listOf(shiftKey(p)) + letters("zxcvbnm") + backspaceKey(p),
                bottomRow(p, "?123") { layer = Layer.SYMBOLS; render() },
            )
        } else {
            fun chars(row: String) = row.map { c -> charKey(c.toString(), c.toString()) }
            listOf(
                chars("1234567890"),
                chars("@#$%&-+()/"),
                chars("*\"':;!?_") + backspaceKey(p),
                bottomRow(p, "ABC") { layer = Layer.LETTERS; autoShift(); render() },
            )
        }
        refresh()
        for (row in rows) {
            val line = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            row.forEach(line::addView)
            box.addView(line, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(52f).toInt()))
        }
    }

    private fun bottomRow(p: Palette, switchLabel: String, onSwitch: () -> Unit): List<View> = listOf(
        key(switchLabel, 1.5f, p.function, p.text, 14f, onTap = onSwitch),
        key("🌐", 1f, p.function, p.text, 16f, onLong = { inputMethodManager().showInputMethodPicker() }) { nextKeyboard() },
        charKey(",", ","),
        key("space", 4f, p.key, p.muted, 14f) { typeChar(" ") },
        charKey(".", "."),
        key(enterLabel(), 1.5f, p.accent, p.onAccent, if (enterLabel() == "↵") 20f else 14f) { enter() },
    )

    private fun charKey(label: String, value: String): TextView {
        val p = palette()
        return key(label, 1f, p.key, p.text, 21f) { typeChar(value) }
    }

    private fun shiftKey(p: Palette): View =
        key("⇧", 1.5f, p.function, p.text, 20f) { tapShift() }.also { shiftView = it }

    private fun styleShift(view: TextView) {
        val p = palette()
        val (label, bg, fg) = when (shift) {
            Shift.OFF -> Triple("⇧", p.function, p.text)
            Shift.ONCE -> Triple("⬆", p.key, p.text)
            Shift.LOCKED -> Triple("⇪", p.accent, p.onAccent)
        }
        view.text = label
        view.setTextColor(fg)
        view.background = keyBackground(bg)
        view.contentDescription = when (shift) {
            Shift.OFF -> "Shift"
            Shift.ONCE -> "Shift on"
            Shift.LOCKED -> "Caps lock on"
        }
    }

    private fun keyBackground(color: Int): StateListDrawable {
        val radius = dp(7f)
        val pressed = GradientDrawable().apply { cornerRadius = radius; setColor(palette().keyPressed) }
        val normal = GradientDrawable().apply { cornerRadius = radius; setColor(color) }
        return StateListDrawable().apply {
            addState(intArrayOf(android.R.attr.state_pressed), pressed)
            addState(intArrayOf(), normal)
        }
    }

    /** Backspace repeats while held. */
    @SuppressLint("ClickableViewAccessibility")
    private fun backspaceKey(p: Palette): View {
        val view = key("⌫", 1.5f, p.function, p.text, 20f) { }
        view.contentDescription = "Delete"
        val repeater = object : Runnable {
            override fun run() {
                // Stop if the key left the screen (keyboard hidden, layer changed) while held.
                if (!view.isAttachedToWindow || !view.isPressed) return
                backspace()
                handler.postDelayed(this, REPEAT_MS)
            }
        }
        view.setOnTouchListener { v, ev ->
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    v.isPressed = true
                    v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                    backspace()
                    handler.postDelayed(repeater, REPEAT_DELAY_MS)
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    v.isPressed = false
                    handler.removeCallbacks(repeater)
                    if (ev.actionMasked == MotionEvent.ACTION_UP) v.performClick()
                }
            }
            true
        }
        return view
    }

    private fun spacer(weight: Float) = View(this).apply {
        layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight)
    }

    private fun key(
        label: String,
        weight: Float,
        background: Int,
        foreground: Int,
        textSp: Float,
        onLong: (() -> Unit)? = null,
        onTap: () -> Unit,
    ): TextView = TextView(this).apply {
        text = label
        gravity = Gravity.CENTER
        setTextColor(foreground)
        setTextSize(TypedValue.COMPLEX_UNIT_SP, textSp)
        isSingleLine = true
        this.background = keyBackground(background)
        layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.MATCH_PARENT, weight).apply {
            val m = dp(3f).toInt()
            setMargins(m, m, m, m)
        }
        isClickable = true
        setOnClickListener {
            it.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            onTap()
        }
        if (onLong != null) {
            setOnLongClickListener {
                onLong()
                true
            }
        }
    }

    private companion object {
        const val TAG = "IambIme"
        const val DOUBLE_TAP_MS = 350L
        const val REPEAT_DELAY_MS = 400L
        const val REPEAT_MS = 50L
        const val NOTE_MS = 4000L
    }
}
