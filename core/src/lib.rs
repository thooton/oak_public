//! What Oak's programs share: the checks, wire formats, logins and file
//! handling that don't depend on the app. The app uses it as a Rust crate;
//! `core/ffi` exports it as a C static library (`liboak_core_ffi.a`,
//! `include/oak_core.h`) for programs in other languages.

pub mod claude;
pub mod codex;
pub mod file;
pub mod id;
#[cfg(feature = "net")]
pub mod login;
#[cfg(feature = "net")]
pub mod net;
pub mod quick;
pub mod sleep;
pub mod text;
pub mod ws;
