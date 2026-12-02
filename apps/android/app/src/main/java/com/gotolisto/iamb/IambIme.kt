package com.gotolisto.iamb

import android.inputmethodservice.InputMethodService
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.widget.Button
import android.widget.LinearLayout
import java.time.LocalDateTime
import uniffi.iamb_ffi.ImeAction
import uniffi.iamb_ffi.ImeBoundary
import uniffi.iamb_ffi.ImeEngine
import uniffi.iamb_ffi.SnippetDef

/**
 * The Iamb keyboard, quick-test version: a plain lowercase QWERTY and the Rust engine behind it.
 *
 * The contract with the engine (crates/iamb-ffi): the typed character is already in the field when
 * `onChar` is called, so the engine's `DeleteBack` counts the abbreviation and the delimiter that
 * are on screen. Edits come back as a short list, applied in order.
 */
class IambIme : InputMethodService() {

    private lateinit var engine: ImeEngine

    override fun onCreate() {
        super.onCreate()
        // Hard-coded for the quick test. The library comes from the store in a later step.
        engine = ImeEngine(
            listOf(
                SnippetDef("brb", "be right back"),
                SnippetDef("omw", "on my way"),
                SnippetDef("dd", "{date}"),
                SnippetDef("sig", "Best regards,{cursor} Ana"),
            ),
        )
    }

    override fun onDestroy() {
        engine.close()
        super.onDestroy()
    }

    override fun onStartInput(attribute: EditorInfo, restarting: Boolean) {
        super.onStartInput(attribute, restarting)
        if (attribute.inputType == InputType.TYPE_NULL) {
            // No text field: fail closed.
            engine.finishInput()
            return
        }
        val now = LocalDateTime.now()
        engine.setLocalTime(
            now.year,
            now.monthValue.toUByte(),
            now.dayOfMonth.toUByte(),
            now.hour.toUByte(),
            now.minute.toUByte(),
            now.second.toUByte(),
        )
        engine.startInput(attribute.packageName ?: "unknown", isPasswordField(attribute.inputType))
    }

    override fun onFinishInput() {
        engine.finishInput()
        super.onFinishInput()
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

    // ---- keys ----

    private fun typeChar(ch: String) {
        val ic = currentInputConnection ?: return
        ic.commitText(ch, 1)
        apply(ic, engine.onChar(ch))
    }

    private fun backspace() {
        val ic = currentInputConnection ?: return
        ic.deleteSurroundingTextInCodePoints(1, 0)
        apply(ic, engine.onBackspace())
    }

    private fun enter() {
        val ic = currentInputConnection ?: return
        val multiLine = currentInputEditorInfo?.inputType?.and(InputType.TYPE_TEXT_FLAG_MULTI_LINE) != 0
        if (multiLine) ic.commitText("\n", 1) else sendDefaultEditorAction(true)
        apply(ic, engine.onBoundary(ImeBoundary.ENTER))
    }

    private fun apply(ic: InputConnection, actions: List<ImeAction>) {
        ic.beginBatchEdit()
        try {
            for (action in actions) {
                when (action) {
                    is ImeAction.DeleteBack -> ic.deleteSurroundingTextInCodePoints(action.count.toInt(), 0)
                    is ImeAction.TypeText -> ic.commitText(action.text, 1)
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

    // ---- the keyboard view ----

    override fun onCreateInputView(): View {
        val root = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        for (row in listOf("qwertyuiop", "asdfghjkl", "zxcvbnm")) {
            val line = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            for (c in row) line.addView(key(c.toString()) { typeChar(c.toString()) })
            if (row.startsWith("z")) line.addView(key("⌫", 1.5f) { backspace() })
            root.addView(line, rowParams())
        }
        val bottom = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        bottom.addView(key(",") { typeChar(",") })
        bottom.addView(key("space", 5f) { typeChar(" ") })
        bottom.addView(key(".") { typeChar(".") })
        bottom.addView(key("↵", 1.5f) { enter() })
        root.addView(bottom, rowParams())
        return root
    }

    private fun rowParams() =
        LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)

    private fun key(label: String, weight: Float = 1f, onTap: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, weight)
        setOnClickListener { onTap() }
    }
}
