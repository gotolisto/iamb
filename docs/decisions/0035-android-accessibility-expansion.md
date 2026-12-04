# ADR-0035: On Android, snippets expand with any keyboard through an Accessibility service

Status: accepted (approved by the owner on 2026-12-03, after testing the Iamb keyboard: "I do like to use the keyboard I have"). Builds on [ADR-0012](0012-keystroke-privacy.md) and [ADR-0034](0034-android-ffi-unsafe.md).

**Context.** Android gives no app the keystrokes typed into other apps. The first Android build was therefore a keyboard (an input method), and it works, but it makes the user give up the keyboard they know (Gboard, Samsung Keyboard: swipe typing, autocorrect, their languages). Android has one other way to see and change the text being typed in another app: an Accessibility service, which receives an event each time an editable field's text changes and can set that field's text and caret. Text expanders on Android use it. It is a broad permission: a service with `canRetrieveWindowContent` could read any text on screen. Google Play accepts apps that use it for something other than helping people with disabilities only after a declaration and a review, and only with a prominent disclosure in the app before the user turns it on.

**Decision.**
1. The Android app has three ways to expand, and the user picks: the **Accessibility service** (the default the app recommends), the **text menu** (select an abbreviation, tap Iamb next to Copy and Paste; Android's `PROCESS_TEXT`, no special permission), and the **Iamb keyboard** (kept for people who prefer it). All three use the same engine through `iamb-ffi`.
2. What the service listens to: text-changed events (`typeViewTextChanged`) only. It never asks for window-state, view-click, notification or any other event type, never walks the window's other views, and never reads text from a view that is not the field that changed.
3. What it reads, and when: only when the change inserted text at the caret of an editable field that is not a password field. It reads that field's text and passes the engine at most the run of characters before the caret back to the last space (64 characters at most, the engine's buffer, ADR-0012). The field's full text is held in memory only while the edit is applied, and nothing is kept between events.
4. Password fields are never read: an event or field that Android marks as a password is dropped before its text is touched. (ADR-0032's typed passwords are not offered on Android.)
5. Nothing is stored, logged or sent: no typed text, no field text, no app list in logs or on disk; the app has no `INTERNET` permission (until the sync decision of ADR-0034, which must then say what the service can reach).
6. Before deleting, the service checks that the field shows the abbreviation before the caret (the same check as the keyboard's, `DeleteBack.expected`), and it ignores the event its own edit causes.
7. The service stands down while the Iamb keyboard is the active keyboard, so a snippet never expands twice.
8. The app shows, before sending the user to Android's settings, what the service reads, what it never reads and that nothing leaves the phone. The Play listing makes the same declaration (`isAccessibilityTool="false"`).

**Consequences.**
- Snippets work with the user's own keyboard in ordinary text fields (messages, mail, notes). The edit replaces the field's whole text (`ACTION_SET_TEXT`), so in some apps it can drop rich formatting in that field or the app's own undo history, and fields that do not expose their text to accessibility (some web pages, games, custom editors) do not expand.
- The user's keyboard may autocorrect an abbreviation before Iamb sees it (`omw` to `now`); the user adds abbreviations to the keyboard's dictionary.
- An APK installed outside Google Play on Android 13 or later cannot turn the service on until the user allows "restricted settings" in the app's info screen; the app explains this.
- Google Play may reject the declaration; the keyboard and the text menu then remain.
- The trust asked of the user is larger than a keyboard's, so the rules above are what the privacy page promises, and a change to them needs a new decision.

**Rejected.**
- Keyboard only: the user rejected it after testing.
- Reading the whole screen or keeping a per-app history of field text to diff against: more than the job needs.
- Expanding through the clipboard and `ACTION_PASTE`: keeps formatting but overwrites the user's clipboard and shows a "copied" notice on recent Android versions.
- Importing snippets into the keyboard's own text shortcuts (Gboard's dictionary, Samsung's text shortcuts): no templates (`{date}`, `{cursor}`), no sync, and each keyboard differs.
