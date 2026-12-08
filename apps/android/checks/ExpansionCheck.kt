// The logic the Accessibility service, the text menu and the keyboard share (Expansion.kt), run on a
// computer against the real engine: no phone or emulator needed. Run by check-expansion.sh (and CI).

import com.gotolisto.iamb.Expansion
import uniffi.iamb_ffi.ImeAction

var failed = 0
fun check(name: String, ok: Boolean, detail: Any? = null) {
    println((if (ok) "ok   " else "FAIL ") + name + (if (!ok && detail != null) "  -> $detail" else ""))
    if (!ok) failed++
}

/** What the service does for a field whose text is `text` with the caret at the end. */
fun service(e: uniffi.iamb_ffi.ImeEngine, text: String): Expansion.Edited? {
    val run = Expansion.tail(text) ?: return null
    val actions = Expansion.feed(e, "com.example.chat", run)
    if (actions.isEmpty()) return null
    return Expansion.apply(text, text.length, actions)
}

fun main() {
    // The engine is built the way the phone builds it: over a library, here one holding the four examples.
    val dir = java.nio.file.Files.createTempDirectory("iamb-check").toFile()
    val lib = uniffi.iamb_ffi.SnippetLibrary(java.io.File(dir, "library").path)
    check("a new library is empty", lib.snippets().isEmpty())
    val csv = java.io.File(dir, "examples.csv").apply { writeText(com.gotolisto.iamb.Examples.CSV) }
    val added = lib.importFile(csv.path, uniffi.iamb_ffi.ImportFormat.CSV)
    check("the examples import", added.imported == 4u && added.skipped == 0u, added)
    check("importing them again adds nothing", lib.importFile(csv.path, uniffi.iamb_ffi.ImportFormat.CSV).imported == 0u)
    check("the list is by abbreviation", lib.snippets().map { it.abbreviation } == listOf("brb", "dd", "omw", "sig"), lib.snippets())
    val e = uniffi.iamb_ffi.ImeEngine.fromLibrary(lib, null)
    check("tail after a space", Expansion.tail("hello brb ") == "brb ", Expansion.tail("hello brb "))
    check("tail at field start", Expansion.tail("brb ") == "brb ")
    check("tail empty", Expansion.tail("") == null)
    check("tail too long", Expansion.tail("x".repeat(70) + " ") == null)

    check("first word in an empty field", service(e, "brb ") == Expansion.Edited("be right back ", 14), service(e, "brb "))
    check("after other text", service(e, "Sure, brb ")?.text == "Sure, be right back ", service(e, "Sure, brb "))
    check("again in the same field", service(e, "Sure, be right back omw ")?.text == "Sure, be right back on my way ")
    check("punctuation delimiter", service(e, "ok brb.")?.text == "ok be right back.", service(e, "ok brb."))
    check("mid-word never", service(e, "xbrb ") == null, service(e, "xbrb "))
    check("not yet (no delimiter)", service(e, "brb") == null)
    // The engine's default case mode types the snippet as written: an auto-capitalised "Brb" still expands.
    check("capitalised by the keyboard", service(e, "Brb ")?.text == "be right back ", service(e, "Brb "))
    check("after an emoji", service(e, "👍 brb ")?.text == "👍 be right back ", service(e, "👍 brb "))
    val sig = service(e, "sig ")
    // A {cursor} snippet does not type the delimiter back: the caret goes inside the text.
    check("cursor marker", sig?.text == "Best regards, Ana" && sig.caret == "Best regards,".length, sig)
    val dd = service(e, "dd ")
    check("date", dd != null && Regex("""\d{4}-\d{2}-\d{2} """).matches(dd.text), dd)

    // The check before deleting: the field no longer shows the abbreviation at the caret.
    val actions = Expansion.feed(e, "app", "brb ")
    check("guard refuses a moved caret", Expansion.apply("brb x", 5, actions) == null)
    check("guard refuses a bad caret", Expansion.apply("brb ", 99, actions) == null)

    check("text menu: abbreviation", Expansion.render(e, "brb") == "be right back", Expansion.render(e, "brb"))
    check("text menu: with spaces around", Expansion.render(e, " omw ") == "on my way")
    check("text menu: signature", Expansion.render(e, "sig") == "Best regards, Ana", Expansion.render(e, "sig"))
    check("text menu: not an abbreviation", Expansion.render(e, "hello") == null)
    check("text menu: two words", Expansion.render(e, "brb omw") == null)

    // After an import (later an edit or a sync) the engine reads the library again.
    val more = java.io.File(dir, "more.csv").apply { writeText("abbreviation,body\nty,thank you\n") }
    lib.importFile(more.path, uniffi.iamb_ffi.ImportFormat.CSV)
    check("not before a reload", service(e, "ty ") == null)
    e.reload(lib, null)
    check("after a reload", service(e, "ty ")?.text == "thank you ", service(e, "ty "))
    // The free plan (Plan.onLimit): only the oldest snippets that are on expand; the library keeps them all on.
    e.reload(lib, 0u)
    check("a limit of 0 pauses every snippet", service(e, "ty ") == null)
    check("paused snippets stay on in the library", lib.snippets().all { it.enabled })
    e.reload(lib, null)

    // The editor (EditorActivity): save, refuse a taken abbreviation, change, delete; the engine follows on reload.
    val root = lib.folders().first().id
    fun draft(id: String?, abbreviation: String, body: String) =
        uniffi.iamb_ffi.SnippetDraft(id, root, abbreviation, "", body, true)
    val saved = lib.saveSnippet(draft(null, "addr", "1 Main Street"))
    check("editor: saves a new snippet", saved is uniffi.iamb_ffi.SaveOutcome.Saved, saved)
    val id = (saved as? uniffi.iamb_ffi.SaveOutcome.Saved)?.id
    val taken = lib.saveSnippet(draft(null, "BRB", "other"))
    check(
        "editor: a taken abbreviation is refused",
        (taken as? uniffi.iamb_ffi.SaveOutcome.Refused)?.problem is uniffi.iamb_ffi.AbbreviationProblem.Taken,
        taken,
    )
    check("editor: spaces are refused", lib.abbreviationProblem("a b", root, null) == uniffi.iamb_ffi.AbbreviationProblem.Spaces)
    lib.saveSnippet(draft(id, "addr", "2 Side Street"))
    e.reload(lib, null)
    check("editor: a change expands", service(e, "addr ")?.text == "2 Side Street ", service(e, "addr "))
    lib.deleteSnippet(id ?: "")
    e.reload(lib, null)
    check("editor: a deleted snippet no longer expands", service(e, "addr ") == null, service(e, "addr "))

    e.close()
    lib.close()
    dir.deleteRecursively()
    println(if (failed == 0) "ALL PASSED" else "$failed FAILED")
    if (failed > 0) kotlin.system.exitProcess(1)
}
