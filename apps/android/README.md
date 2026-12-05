# Iamb for Android: test build

Snippets on Android with the same Rust engine as the desktop app, in three ways (ADR-0035):

1. **With your own keyboard** (recommended): an Accessibility service, `IambAccessibility`. Each time a text
   field changes, it feeds the word before the caret to the engine and, if that word is an abbreviation followed
   by a delimiter, sets the field's text and caret.
2. **The text menu**, nothing to turn on: select an abbreviation and tap **Iamb** next to Copy and Paste
   (`TextMenuActivity`, Android's `PROCESS_TEXT`). Any other selection opens a list of snippets.
3. **The Iamb keyboard** (`IambIme`), for people who prefer it: QWERTY with shift and caps lock, numbers and
   symbols, a key to switch keyboards. The Accessibility service pauses while it is the active keyboard.

This is the **test build**. It can sign in to sync (ADR-0036); the keyboard, the Accessibility service and the
text menu run in a process with no network code.

## The library

The snippets live in `library.db` (`iamb-store`, the desktop's store) in the app's no-backup files. The phone
gets them by importing the library file exported on a computer (JSON, or a CSV of snippets), or, while the
library is empty, by adding four examples (`Examples.kt`) that become ordinary snippets, by writing them in the
app's editor, or by signing in to sync (below).

`LibraryActivity` lists every personal snippet by folder, with a search field over abbreviations, labels and
content. `EditorActivity` adds, changes and deletes one snippet: abbreviation, label, content, folder and the On
switch, with the desktop's messages under the abbreviation (UX specification §4.3), checked as the user types; a
taken abbreviation blocks saving and names the other snippet and its folder. Saving is explicit, and leaving
with unsaved changes asks first. Trigger, case, tags and formatting are kept as they are (set them on a
computer); a new snippet takes its folder's defaults and abbreviation prefix. The calls are in
`crates/iamb-ffi/src/editing.rs`; every change goes through `iamb-store`, so it lands in the outbox, the
keyboard reads the library again, and `:sync` sends it a few seconds later (`SyncRequests.soon`). As on the
desktop, nothing expands in Iamb's own editor: its fields and the library's search field carry
`Expansion.NO_EXPAND` (private IME options for the keyboard, accessibility extras for the service).

`SnippetLibrary` (`crates/iamb-ffi/src/library.rs`) opens the database for one call and closes it, under
`run/store.lock`, waiting up to 3 seconds (ADR-0036 point 3). The engine is built from the personal profile's
snippets in the desktop's order (`iamb_store::personal`), with the library's date, time and delimiter settings.
In the app, `Library.kt` does every database call on one background thread and, after a change, tells the
keyboard, the Accessibility service and the screen to read the library again (`ImeEngine.reload`).

## Sync (ADR-0036)

Two processes. The main process runs the app screen, the Accessibility service, the keyboard and the text menu,
and loads only `libiamb_ffi.so` (no networking crate: `crates/iamb-service/tests/no_network.rs`). The `:sync`
process runs sign-in and sync rounds and loads `libiamb_sync_ffi.so` (`crates/iamb-sync-ffi`, over the
`iamb-sync` library). Everything in `java/com/gotolisto/iamb/sync/` except `SyncRequests.kt` is `:sync` code:

- `AccountActivity`: Settings → Account with the desktop's words (sign in with an emailed link, last synced,
  Sync now, Sign out). The link comes back to `com.gotolisto.iamb:/sign-in`, which opens this screen; the PKCE
  verifier waits in `:sync`'s private files for the link's 15 minutes.
- `KeystoreVault`: the tokens, encrypted with an AES-GCM key in Android Keystore.
- `SyncJob`: a JobScheduler round 3 seconds after a change on the phone, and every 15 minutes while signed in
  and online.
- `SyncProcess`: the agent; it refuses to load the sync library outside `:sync`.

`SyncRequests.kt` is what both processes share, with Android's APIs only: asking for a round, and an empty
broadcast (to this app only) saying the library changed, after which the keyboard and the Accessibility service
read it again. A round opens the library for each of the agent's calls, so the keyboard never waits for the
network. `check-sync-split.sh` (in CI) checks that no main-process file touches the sync library and that the
manifest puts every `.sync.` component, and only those, in `:sync`.

The build gets the project from the repository variables `IAMB_PROJECT_URL` and `IAMB_PROJECT_KEY` (as the
desktop installers). Without them the Account screen says sync is not set up. The project must allow
`com.gotolisto.iamb:/sign-in` as a redirect URL (Supabase: Authentication, URL Configuration).

Not yet: the live channel while the app is open, and the push that wakes a closed app (ADR-0036 points 4 to 6).
Until then a change from a computer arrives within 15 minutes, or at once with **Sync now**.

## The Accessibility service (ADR-0035)

It asks Android for text-changed events only. On each one that put text at the caret of an editable field that
is not a password field, it reads that field, takes the characters before the caret back to the last space
(65 at most), feeds them to the engine as if just typed (`Expansion.feed`), checks the field shows the
abbreviation (`Expansion.shows`), and sets the new text and caret. It ignores the event its own edit causes.
Nothing is kept between events. The app shows what it reads before sending the user to Android's settings.

On Android 13 and later, an app installed from a file cannot be turned on in Accessibility until the user opens
App info, taps ⋮ and chooses **Allow restricted settings**; the app explains this.

## The keyboard

The keyboard sees the text it commits and edits the field through an `InputConnection`. That is the desktop service's
shape (characters in, edits out), so `crates/iamb-ffi` wraps `iamb_core::engine::Engine`:

| Keyboard event | Engine call | Edits back |
| --- | --- | --- |
| a field gets the keyboard | `start_input(package, is_password)` | none; a password field is never matched |
| a key is pressed | `on_char("b")` (the character is already in the field) | `DeleteBack(4, expected "brb ")`, `TypeText("be right back")`, `TypeText(" ")` |
| Backspace | `on_backspace(word_start)` (word_start: the field is empty before the caret or ends in a space or punctuation) | none |
| Enter | `on_boundary(Enter)` | none (clears the buffer) |
| text gets selected, or an expansion is skipped | `on_boundary(Other)` | none (clears the buffer) |

Two rules the keyboard relies on:

- **Every expansion is closed at once.** The engine holds later matches until it hears an expansion was
  typed (the desktop injector's markers). The keyboard applies edits before it reads the next key, so
  `iamb-ffi` reports each expansion started and finished when it hands the edits over.
- **Nothing is deleted unless the field shows it.** The keyboard does not see a tap that moves the caret, so
  the engine's memory can be stale. `DeleteBack` carries the text expected before the caret; the keyboard
  reads the field (`getTextBeforeCursor`) and skips the expansion when it does not match (ignoring case,
  and at the start of a word).

If the engine fails to load or a call fails, the keyboard keeps typing and its top line says snippets are off.

## What is verified

- `apps/android/check-expansion.sh` (also in CI): 32 checks of `Expansion.kt` (what the service, the text menu
  and the keyboard share) against the real engine on a computer: first word in an empty field, after other text,
  punctuation, never mid-word, emoji, `{cursor}`, `{date}`, the check before deleting, the text menu, and the
  editor's calls (save, a taken abbreviation refused, change, delete, each followed by the engine).
- `cargo test -p iamb-ffi`: 28 unit tests and 1 doc test pass (expansion at the delimiter, several expansions in
  one field, the expected text, Backspace back to a word start, nothing in a password field, nothing before `start_input`, backspace, `{cursor}`,
  `{date}`, replacing snippets, import, and editing: a new snippet queued for sync, a change that keeps the case
  mode, taken and bad abbreviations refused with nothing written, delete, a snippet deleted meanwhile saved as
  new, the folder tree and folder defaults).
- `cargo test -p iamb-sync-ffi`: sign-in with a link that comes back to the app, the token vault, sign-out
  without an answer from the service, the library released after each call, and a round against the model of
  the server that carries snippets from the phone to a computer and back (with a library made before signing
  in).
- The **Android** workflow builds the debug APK on a clean runner: both libraries for `arm64-v8a`,
  `armeabi-v7a` and `x86_64` (cargo-ndk), the generated Kotlin, the app compiles, the sync split is checked,
  and `libiamb_ffi.so`, `libiamb_sync_ffi.so` and JNA's `libjnidispatch.so` are packaged.

## What is not verified

The keyboard was tested on a Samsung phone (owner, 2026-12-03): it installs, turns on, and expands repeatedly in a
field. The Accessibility service and the text menu have not run on a phone yet: turning the service on, its
edits in real apps (with Gboard and Samsung Keyboard), and the text menu entry are unchecked. Sync has not
run on a phone either: the sign-in link opening the app, the Keystore vault, and rounds against the real
server are unchecked. The library and editor screens have not run on a phone.

## Get the app without Android Studio (CI build)

The **Android** workflow (`.github/workflows/android.yml`) builds a debug APK on every pull request that
touches `apps/android` or the crates the app is built from, and on demand (Actions, Android, Run workflow).

1. Open the run on GitHub, scroll to **Artifacts** and download **iamb-android-debug-apk** (GitHub asks you to
   be signed in). It is a zip with one `.apk` inside.
2. Copy the `.apk` to the phone (USB, Drive, email to yourself) and open it. Android asks to allow installing
   from this source; allow it for that one app.
3. Open Iamb and follow the steps on its screen (each one shows a check mark when done). For the Accessibility
   service on Android 13 and later, allow restricted settings first (above).

Every build is signed with the same test key (`app/debug.keystore`, committed on purpose: it signs test builds
only, and its password is the public default `android`) and numbered with the CI run number, so a newer build
installs over an older one. Builds from before this change were signed with a throwaway key: uninstall that Iamb
once. A Play Store release needs its own secret key, kept out of the repository.

## Build and run it yourself (Windows, PowerShell)

1. **Install:** Android Studio. In **Settings, Languages & Frameworks, Android SDK, SDK Tools** tick
   **NDK (Side by side)** and install.
2. **Rust side**, from the repo:
   ```powershell
   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
   cargo install cargo-ndk
   ```
3. **Open the project:** in Android Studio, **Open** the `apps/android` folder (it is a complete Gradle project).
4. **Build the engine:** run `apps\android\build-rust.ps1`, which writes the `.so` files into `jniLibs` and the
   generated Kotlin into `java/uniffi`.
5. **Run** the app on a phone (USB debugging) or an emulator, then follow the steps on its screen:
   tap **Add example snippets** (or import a library file), turn the keyboard on, choose it, type `brb ` in
   the message field (it becomes "be right back"), and
   type `brb ` in the password field (nothing happens). A local build is numbered 1, so uninstall a CI build first.

## Decisions

1. **`unsafe`**: decided. ADR-0034 (accepted) lets `iamb-ffi` allow documented `unsafe`.
2. **Network**: decided. ADR-0036 (accepted): the app has `INTERNET`, and only the `:sync` process has
   network code; the keyboard's process never loads it (checked by the build, not by the OS).
3. **`panic = "abort"`** is set for release builds of the workspace. A bug in the engine would kill the
   keyboard process instead of unwinding, so the keyboard's "snippets are off" fallback cannot catch it.
   Probably right for a keyboard (Android restarts it), but decide.
4. **Accessibility service**: decided. ADR-0035 (accepted) sets what it may read and keep.

## Known gaps in the test build

- Accessibility service: it replaces the field's whole text, so an app can lose rich formatting in that field
  or its own undo history; fields that do not expose their text (some web pages, custom editors) do not expand;
  the keyboard may autocorrect an abbreviation first; an abbreviation the keyboard capitalised (`Brb`) expands
  as written (`be right back`), the engine's default case mode.

- No autocorrect, word suggestions, long-press accents, swipe typing or emoji.
- Backspace right after an expansion does not put the abbreviation back.
- Fill-in forms (`ShowForm`), waits and key presses (`{key:…}`) are dropped in `iamb-ffi`.
- The editor has no preview, no Options (trigger, capital letters), no tags, no formatting toolbar and no
  folder management; deleting asks first instead of offering Undo. Changes from another device arrive at the
  next round (within 15 minutes, or Sync now) until the push and the live channel come (ADR-0036).
- Not checked by a test on a device or emulator yet: everything above is compiled and unit-tested, not run.
