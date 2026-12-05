package com.gotolisto.iamb

/**
 * Four example snippets the user can add to an empty library ("Add example snippets"), as the CSV that
 * `SnippetLibrary.importFile` reads. They become ordinary snippets: they sync once the user signs in, and the
 * user can change or delete them. The expansion check (checks/ExpansionCheck.kt) imports the same file.
 */
object Examples {
    const val CSV =
        "abbreviation,label,body\n" +
            "brb,Be right back,be right back\n" +
            "omw,On my way,on my way\n" +
            "dd,Today's date,{date}\n" +
            "sig,Signature,\"Best regards,{cursor} Ana\"\n"
}
