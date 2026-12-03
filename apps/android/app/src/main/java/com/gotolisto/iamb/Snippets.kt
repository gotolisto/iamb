package com.gotolisto.iamb

/**
 * The test build's snippets, hard-coded. The keyboard expands them; the app lists them so the tester
 * knows what to type. They come from the store (and sync) in a later step.
 */
object Snippets {

    /** One snippet: what to type, what it becomes (template language), and how the app describes it. */
    data class Sample(val abbreviation: String, val body: String, val shown: String)

    val all = listOf(
        Sample("brb", "be right back", "be right back"),
        Sample("omw", "on my way", "on my way"),
        Sample("dd", "{date}", "today's date"),
        Sample("sig", "Best regards,{cursor} Ana", "Best regards, Ana (the caret stops after the comma)"),
    )
}
