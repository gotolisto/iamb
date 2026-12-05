package com.gotolisto.iamb

import java.text.BreakIterator
import java.time.LocalDateTime
import uniffi.iamb_ffi.ImeAction
import uniffi.iamb_ffi.ImeEngine

/**
 * What the keyboard, the Accessibility service and the text menu share: giving the engine (built over the
 * library, [Library]) the phone's time, the check before deleting, and applying the engine's edits to a field's text.
 */
object Expansion {

    /**
     * The mark on the fields of Iamb's own editor (architecture: keys typed into Iamb's own windows are not
     * expanded). The keyboard reads it from the field's private IME options, the Accessibility service from the
     * field's accessibility extras; both expand nothing there.
     */
    const val NO_EXPAND = "com.gotolisto.iamb.noExpand"

    /** The longest run of characters fed to the engine: its buffer (64) and a delimiter (ADR-0012). */
    const val MAX_TAIL = 65

    /** The phone's time, for `{date}` and `{time}`. */
    fun ImeEngine.refreshClock() {
        val now = LocalDateTime.now()
        setLocalTime(
            now.year,
            now.monthValue.toUByte(),
            now.dayOfMonth.toUByte(),
            now.hour.toUByte(),
            now.minute.toUByte(),
            now.second.toUByte(),
        )
    }

    /**
     * The field shows the abbreviation (and delimiter) right before the caret, at the start of a word if it
     * must be. `before` is the text before the caret (at least `expected.length + 1` characters of it when
     * there are that many).
     */
    fun shows(before: CharSequence, d: ImeAction.DeleteBack): Boolean {
        if (d.expected.isEmpty()) return false
        if (!before.endsWith(d.expected, ignoreCase = true)) return false
        val rest = before.length - d.expected.length
        if (!d.wordStart || rest == 0) return true
        return !Character.isLetterOrDigit(Character.codePointBefore(before, rest))
    }

    /**
     * The characters to feed the engine for a field whose text before the caret is `before`: back to the last
     * whitespace before the character just typed, so the run starts at a word start. Null when there is
     * nothing to feed or the run is longer than an abbreviation and its delimiter can be.
     */
    fun tail(before: String): String? {
        if (before.isEmpty()) return null
        var start = before.length - 1
        while (start > 0 && !Character.isWhitespace(before[start - 1])) start--
        val run = before.substring(start)
        return if (run.codePointCount(0, run.length) > MAX_TAIL) null else run
    }

    /**
     * Feeds `run` to the engine as typed characters, as if a field had just got focus, and returns the edits
     * the last character asks for. Edits fired earlier in the run belong to text the user typed before and are
     * dropped.
     */
    fun feed(engine: ImeEngine, app: String, run: String): List<ImeAction> {
        engine.refreshClock()
        engine.startInput(app, false)
        var last: List<ImeAction> = emptyList()
        var i = 0
        while (i < run.length) {
            val cp = run.codePointAt(i)
            last = engine.onChar(String(Character.toChars(cp)))
            i += Character.charCount(cp)
        }
        return last
    }

    /** A field's text and caret after an edit. */
    data class Edited(val text: String, val caret: Int)

    /**
     * Applies the engine's edits to `text` with the caret at `caret`. Null when the field does not show what
     * the engine expects before the caret: then nothing may change.
     */
    fun apply(text: String, caret: Int, actions: List<ImeAction>): Edited? {
        if (caret < 0 || caret > text.length) return null
        val delete = actions.firstOrNull { it is ImeAction.DeleteBack } as ImeAction.DeleteBack?
        if (delete != null && !shows(text.substring(0, caret), delete)) return null
        val sb = StringBuilder(text)
        var at = caret
        for (action in actions) {
            when (action) {
                is ImeAction.DeleteBack -> {
                    val start = runCatching { sb.offsetByCodePoints(at, -action.count.toInt()) }.getOrNull() ?: return null
                    sb.delete(start, at)
                    at = start
                }
                is ImeAction.TypeText -> {
                    sb.insert(at, action.text)
                    at += action.text.length
                }
                // One step left per grapheme cluster, the engine's unit for MoveCaretBack.
                is ImeAction.MoveCaretBack -> {
                    val graphemes = BreakIterator.getCharacterInstance()
                    graphemes.setText(sb.toString())
                    repeat(action.count.toInt()) {
                        val prev = graphemes.preceding(at)
                        if (prev != BreakIterator.DONE) at = prev
                    }
                }
            }
        }
        return Edited(sb.toString(), at)
    }

    /**
     * The text a snippet becomes when its abbreviation is all there is (the text menu): the typed text of the
     * expansion without the delimiter the engine types back. Null when `abbreviation` is not one.
     */
    fun render(engine: ImeEngine, abbreviation: String): String? {
        val word = abbreviation.trim()
        if (word.isEmpty() || word.any(Char::isWhitespace)) return null
        val actions = feed(engine, "text-menu", "$word ")
        if (actions.none { it is ImeAction.DeleteBack }) return null
        val typed = actions.filterIsInstance<ImeAction.TypeText>().map { it.text }.toMutableList()
        if (typed.lastOrNull() == " ") typed.removeAt(typed.lastIndex)
        return typed.joinToString("")
    }
}
