//! uniffi-bindgen CLI entry point (library mode).
//!
//! Built only with `--features cli`; run against the compiled cdylib to
//! emit the Swift bindings.

/// Delegates straight to uniffi's bundled bindgen CLI.
fn main() {
    uniffi::uniffi_bindgen_main()
}
