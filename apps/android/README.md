# Iamb for Android: test build

A keyboard (an Android input method) that expands snippets with the same Rust engine as the desktop
app. This is the **test build**: QWERTY with shift and caps lock, a numbers-and-symbols layer, a key to
switch keyboards, four hard-coded snippets, no sync, no network. It proves the engine runs inside a phone
keyboard and that password fields are left alone.

## How it works

Android does not let an app watch every keystroke system-wide, so Iamb is the keyboard. It sees the
text it commits and edits the field through an `InputConnection`. That is the desktop service's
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

- `cargo test -p iamb-ffi`: 16 unit tests and 1 doc test pass (expansion at the delimiter, several expansions in
  one field, the expected text, Backspace back to a word start, nothing in a password field, nothing before `start_input`, backspace, `{cursor}`,
  `{date}`, replacing snippets).
- The **Android** workflow builds the debug APK on a clean runner: the engine for `arm64-v8a`, `armeabi-v7a` and
  `x86_64` (cargo-ndk), the generated Kotlin, the keyboard and app screen compile, and `libiamb_ffi.so` and JNA's
  `libjnidispatch.so` are packaged.

## What is not verified

The APK has not been installed or run on a phone yet. Not yet checked: that the keyboard can be enabled and chosen,
that the native library loads on a device, and that `brb ` expands in a real app.

## Get the app without Android Studio (CI build)

The **Android** workflow (`.github/workflows/android.yml`) builds a debug APK on every pull request that
touches `apps/android`, `crates/iamb-ffi` or `crates/iamb-core`, and on demand (Actions, Android, Run workflow).

1. Open the run on GitHub, scroll to **Artifacts** and download **iamb-android-debug-apk** (GitHub asks you to
   be signed in). It is a zip with one `.apk` inside.
2. Copy the `.apk` to the phone (USB, Drive, email to yourself) and open it. Android asks to allow installing
   from this source; allow it for that one app.
3. Open Iamb and follow the steps on its screen (each one shows a check mark when done).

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
   turn the keyboard on, choose it, type `brb ` in the message field (it becomes "be right back"), and
   type `brb ` in the password field (nothing happens). A local build is numbered 1, so uninstall a CI build first.

## Decisions

1. **`unsafe`**: decided. ADR-0034 (accepted) lets `iamb-ffi` allow documented `unsafe`.
2. **Network.** The manifest has no `INTERNET` permission. Sync needs it, and Android applies permissions to
   the whole app, so the keyboard would then be able to reach the network. The owner chose one app; the
   privacy page must say what that means (ADR-0008's guarantee cannot be machine-checked per process).
3. **`panic = "abort"`** is set for release builds of the workspace. A bug in the engine would kill the
   keyboard process instead of unwinding, so the keyboard's "snippets are off" fallback cannot catch it.
   Probably right for a keyboard (Android restarts it), but decide.

## Known gaps in the test build

- No autocorrect, word suggestions, long-press accents, swipe typing or emoji.
- Backspace right after an expansion does not put the abbreviation back.
- Fill-in forms (`ShowForm`), waits and key presses (`{key:…}`) are dropped in `iamb-ffi`.
- Snippets are hard-coded; the store (`iamb-store`) comes next.
- Not checked by a test on a device or emulator yet: everything above is compiled and unit-tested, not run.
