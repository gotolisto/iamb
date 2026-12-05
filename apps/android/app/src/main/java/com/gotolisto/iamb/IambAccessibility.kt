package com.gotolisto.iamb

import android.accessibilityservice.AccessibilityService
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import uniffi.iamb_ffi.ImeEngine

/**
 * Expands snippets with whatever keyboard the user has (ADR-0035).
 *
 * Android tells the service each time an editable field's text changes. When the change put text at the
 * caret, the service takes the run of characters before the caret back to the last space, feeds it to the
 * engine as if it had just been typed, and applies the edits the engine asks for to that field: the field's
 * new text (`ACTION_SET_TEXT`) and caret (`ACTION_SET_SELECTION`).
 *
 * The rules of ADR-0035: text-changed events only; password fields are dropped before their text is read;
 * only the field that changed is read; nothing is kept between events, logged or sent; the field must show
 * the abbreviation before anything is deleted; the service's own edit is ignored; and the service stands down
 * while the Iamb keyboard is the active keyboard, which expands by itself.
 */
class IambAccessibility : AccessibilityService() {

    private var engine: ImeEngine? = null
    private var stopListening: (() -> Unit)? = null

    /** The text the service just set, so the event it causes is not taken for typing. Cleared by that event. */
    private var ownEdit: String? = null
    private var ownEditAt = 0L

    override fun onServiceConnected() {
        super.onServiceConnected()
        Library.engine(this) { built ->
            engine?.close()
            engine = built
        }
        // After an import, an edit or a sync, the engine reads the library again.
        stopListening = Library.onChange { engine?.let { Library.reload(this, it) } }
    }

    override fun onDestroy() {
        stopListening?.invoke()
        stopListening = null
        engine?.close()
        engine = null
        super.onDestroy()
    }

    override fun onInterrupt() = Unit

    override fun onAccessibilityEvent(event: AccessibilityEvent) {
        if (event.eventType != AccessibilityEvent.TYPE_VIEW_TEXT_CHANGED) return
        // Password fields are dropped before anything is read (ADR-0035, rule 4).
        if (event.isPassword) return
        // Only text put in, not deletions or a cleared field.
        if (event.addedCount <= 0) return
        val e = engine ?: return
        if (iambKeyboardActive()) return

        val node = event.source ?: return
        if (!node.isEditable || node.isPassword) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && node.isShowingHintText) return
        // Iamb's own editor, where abbreviations are written: nothing expands there.
        if (event.packageName == packageName && node.extras.getBoolean(Expansion.NO_EXPAND)) return
        val text = node.text?.toString() ?: return

        val own = ownEdit
        if (own != null) {
            ownEdit = null
            if (text == own && SystemClock.uptimeMillis() - ownEditAt < OWN_EDIT_MS) return
        }

        // The change must end at the caret: typing, not text put somewhere else.
        val end = event.fromIndex + event.addedCount
        val selStart = node.textSelectionStart
        val selEnd = node.textSelectionEnd
        val caret = if (selEnd >= 0) selEnd else end
        if (selStart >= 0 && selStart != selEnd) return
        if (caret != end || caret > text.length) return

        val run = Expansion.tail(text.substring(0, caret)) ?: return
        val app = event.packageName?.toString() ?: "unknown"
        val actions = try {
            Expansion.feed(e, app, run)
        } catch (t: Throwable) {
            Log.e(TAG, "an engine call failed; snippets are off until the service restarts", t)
            engine = null
            runCatching { e.close() }
            return
        }
        if (actions.isEmpty()) return
        val edited = Expansion.apply(text, caret, actions)
        if (edited == null) {
            Log.i(TAG, "expansion skipped: the field does not show the abbreviation before the caret")
            return
        }

        ownEdit = edited.text
        ownEditAt = SystemClock.uptimeMillis()
        val setText = Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, edited.text)
        }
        if (!node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, setText)) {
            ownEdit = null
            Log.i(TAG, "the app did not accept the edit")
            return
        }
        val select = Bundle().apply {
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, edited.caret)
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, edited.caret)
        }
        node.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, select)
    }

    /** The Iamb keyboard expands by itself; two expanders on one field would expand twice. */
    private fun iambKeyboardActive(): Boolean =
        Settings.Secure.getString(contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)
            ?.startsWith("$packageName/") == true

    private companion object {
        const val TAG = "IambAccessibility"
        const val OWN_EDIT_MS = 2000L
    }
}
