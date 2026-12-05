#!/usr/bin/env bash
# Builds the Rust engine for the phone and writes the Kotlin bindings (Linux and macOS; CI uses this).
# Windows: build-rust.ps1. Needs the rustup targets, `cargo install cargo-ndk --locked`, and the Android NDK
# (ANDROID_NDK_HOME).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"

# 1. The two libraries as a .so per phone architecture, into the app's jniLibs (ADR-0036 point 2):
#    libiamb_ffi.so (engine and library, no network code) for the main process, and libiamb_sync_ffi.so
#    for the sync process only.
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o "$here/app/src/main/jniLibs" \
  build -p iamb-ffi -p iamb-sync-ffi --release

# 2. The Kotlin that talks to each, generated from a build of the same code on this computer.
cargo build -p iamb-ffi -p iamb-sync-ffi
case "$(uname -s)" in
  Darwin) ext="dylib" ;;
  *)      ext="so" ;;
esac
for crate in iamb_ffi iamb_sync_ffi; do
  cargo run -p iamb-ffi --features cli --bin uniffi-bindgen -- generate \
    --library "target/debug/lib$crate.$ext" --language kotlin --no-format \
    --out-dir "$here/app/src/main/java"
done
