//! Writes the Kotlin bindings of `iamb-ffi`: `cargo run -p iamb-ffi --features cli --bin uniffi-bindgen -- generate ...`.

fn main() {
    uniffi::uniffi_bindgen_main();
}
