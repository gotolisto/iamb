package com.gotolisto.iamb

import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.res.Configuration
import android.os.Bundle
import android.util.Log
import android.widget.Toast
import uniffi.iamb_ffi.ImeEngine

/**
 * "Iamb" in the text menu (next to Copy and Paste), for any app and any keyboard, with no special permission
 * (Android's PROCESS_TEXT). The selected text is replaced by its snippet when it is an abbreviation; otherwise
 * a list of the snippets opens and the one picked replaces the selection.
 */
class TextMenuActivity : Activity() {

    private var engine: ImeEngine? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val selected = intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString() ?: ""
        val readOnly = intent.getBooleanExtra(Intent.EXTRA_PROCESS_TEXT_READONLY, false)
        if (readOnly) {
            Toast.makeText(this, "This text can't be changed here.", Toast.LENGTH_SHORT).show()
            finish()
            return
        }
        val e = try {
            Expansion.newEngine()
        } catch (t: Throwable) {
            Log.e(TAG, "the engine did not load", t)
            Toast.makeText(this, "Iamb's snippets could not load.", Toast.LENGTH_SHORT).show()
            finish()
            return
        }
        engine = e
        val direct = Expansion.render(e, selected)
        if (direct != null) {
            finishWith(direct)
            return
        }
        val night = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        val theme = if (night) android.R.style.Theme_DeviceDefault_Dialog_Alert else android.R.style.Theme_DeviceDefault_Light_Dialog_Alert
        val labels = Snippets.all.map { "${it.abbreviation}  →  ${it.shown}" }.toTypedArray()
        AlertDialog.Builder(this, theme)
            .setTitle("Replace with a snippet")
            .setItems(labels) { _, which ->
                val text = Expansion.render(e, Snippets.all[which].abbreviation)
                if (text != null) finishWith(text) else finish()
            }
            .setOnCancelListener { finish() }
            .show()
    }

    override fun onDestroy() {
        engine?.close()
        engine = null
        super.onDestroy()
    }

    private fun finishWith(text: String) {
        setResult(RESULT_OK, Intent().putExtra(Intent.EXTRA_PROCESS_TEXT, text))
        finish()
    }

    private companion object {
        const val TAG = "IambTextMenu"
    }
}
