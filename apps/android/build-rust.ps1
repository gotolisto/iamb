# Builds the Rust engine for the phone and writes the Kotlin bindings. Run from anywhere (PowerShell).
# Needs: rustup targets (aarch64-linux-android, armv7-linux-androideabi, x86_64-linux-android), `cargo install cargo-ndk`,
# and the Android NDK installed through Android Studio's SDK Manager (ANDROID_NDK_HOME set, or cargo-ndk finds it
# under %LOCALAPPDATA%\Android\Sdk\ndk).
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$root = Resolve-Path (Join-Path $here '..\..')
Push-Location $root
try {
    # 1. The engine as a .so per phone architecture, into the app's jniLibs.
    cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o (Join-Path $here 'app\src\main\jniLibs') build -p iamb-ffi --release

    # 2. The Kotlin that talks to it, generated from a build of the same code on this computer.
    cargo build -p iamb-ffi
    cargo run -p iamb-ffi --features cli --bin uniffi-bindgen -- generate `
        --library target\debug\iamb_ffi.dll --language kotlin --no-format `
        --out-dir (Join-Path $here 'app\src\main\java')
}
finally {
    Pop-Location
}
