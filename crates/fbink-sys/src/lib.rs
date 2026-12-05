//! Raw FFI bindings to FBInk. Regenerate with `scripts/gen-fbink-bindings.sh`.
//! The `kindle` and `kobo` features build FBInk for one platform each; its
//! header gives the same bindings for both, which the script checks.
//! Only available on ARM (e-reader) targets.
#![allow(non_upper_case_globals, non_camel_case_types, non_snake_case, dead_code)]
#![no_std]

#[cfg(target_arch = "arm")]
include!("bindings.rs");
