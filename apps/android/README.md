# Iamb for Android: quick test

A keyboard (an Android input method) that expands snippets with the same Rust engine as the desktop
app. This is the **quick test**: a plain lowercase QWERTY, four hard-coded snippets, no sync, no
network. It proves the engine runs inside a phone keyboard and that password fields are left alone.

## How it works

Android does not let an app watch every keystroke system-wide, so Iamb is the keyboard. It sees the
text it commits and edits the field through an `InputConnection`. That is the desktop service's
shape (characters in, edits out), so `crates/iamb-ffi` wraps `iamb_core::engine::Engine`:

| Keyboard event | Engine call | Edits back |
| --- | --- | --- |
| a field gets the keyboard | `start_input(package, is_password)` | none; a password field is never matched |
| a key is pressed | `on_char("b")` (the character is already in the field) | `DeleteBack(4)`, `TypeText("be right back")`, `TypeText(" ")` |
| Backspace | `on_backspace()` | none |
| Enter | `on_boundary(Enter)` | none (clears the buffer) |

## What is verified

- `cargo test -p iamb-ffi`: 10 unit tests and 1 doc test pass (expansion at the delimiter, nothing in a
  password field, nothing before `start_input`, backspace, `{cursor}`, `{date}`, replacing snippets).
- The **Android** workflow builds the debug APK on a clean runner: the engine for `arm64-v8a` and `x86_64` (cargo-ndk), the
  generated Kotlin, the keyboard and test screen compile, and `libiamb_ffi.so` and JNA's `libjnidispatch.so` are packaged.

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
3. Open Iamb and follow the four steps on its screen.

The APK is signed with a debug key that each CI run makes fresh: fine for testing, not for the Play Store. Because
the key differs between runs, Android refuses to install a newer build over an older one ("app not installed"):
uninstall Iamb first.

## Build and run it yourself (Windows, PowerShell)

1. **Install:** Android Studio. In **Settings, Languages & Frameworks, Android SDK, SDK Tools** tick
   **NDK (Side by side)** and install.
2. **Rust side**, from the repo:
   ```powershell
   rustup target add aarch64-linux-android x86_64-linux-android
   cargo install cargo-ndk
   ```
3. **Open the project:** in Android Studio, **Open** the `apps/android` folder (it is a complete Gradle project).
4. **Build the engine:** run `apps\android\build-rust.ps1`, which writes the `.so` files into `jniLibs` and the
   generated Kotlin into `java/uniffi`.
5. **Run** the app on a phone (USB debugging) or an emulator, then follow the four steps on its screen:
   turn the keyboard on, choose it, type `brb ` in the normal field (it becomes "be right back"), and
   type `brb ` in the password field (nothing happens).

## Decisions

1. **`unsafe`**: decided. ADR-0034 (accepted) lets `iamb-ffi` allow documented `unsafe`.
2. **Network.** The manifest has no `INTERNET` permission. Sync needs it, and Android applies permissions to
   the whole app, so the keyboard would then be able to reach the network. The owner chose one app; the
   privacy page must say what that means (ADR-0008's guarantee cannot be machine-checked per process).
3. **`panic = "abort"`** is set for release builds of the workspace. A bug in the engine would kill the
   keyboard process instead of unwinding. Probably right for a keyboard (Android restarts it), but decide.

## Known gaps in the quick test

- Lowercase letters only, no shift, digits or symbols, no autocorrect. It is a test harness, not a keyboard.
- Tapping to move the caret does not clear the engine's buffer yet (`onUpdateSelection`).
- Fill-in forms (`ShowForm`), waits and key presses are dropped in `iamb-ffi`.
- Snippets are hard-coded; the store (`iamb-store`) comes next.
