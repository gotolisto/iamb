#!/usr/bin/env bash
# Builds the Rust engine for the phone and writes the Kotlin bindings (Linux and macOS; CI uses this).
# Windows: build-rust.ps1. Needs the rustup targets, `cargo install cargo-ndk --locked`, and the Android NDK
# (ANDROID_NDK_HOME).
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"

# 1. The engine as a .so per phone architecture, into the app's jniLibs.
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o "$here/app/src/main/jniLibs" build -p iamb-ffi --release

# 2. The Kotlin that talks to it, generated from a build of the same code on this computer.
cargo build -p iamb-ffi
case "$(uname -s)" in
  Darwin) lib="target/debug/libiamb_ffi.dylib" ;;
  *)      lib="target/debug/libiamb_ffi.so" ;;
esac
cargo run -p iamb-ffi --features cli --bin uniffi-bindgen -- generate \
  --library "$lib" --language kotlin --no-format \
  --out-dir "$here/app/src/main/java"
