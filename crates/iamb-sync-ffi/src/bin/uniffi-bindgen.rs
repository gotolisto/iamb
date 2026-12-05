//! Writes the Kotlin bindings of `iamb-sync-ffi`: `cargo run -p iamb-sync-ffi --features cli --bin uniffi-bindgen -- generate ...`.

fn main() {
    uniffi::uniffi_bindgen_main();
}
