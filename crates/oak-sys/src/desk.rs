//! The desktop, or the phone, around Oak: opening things in the user's
//! other apps, and Oak's own program.

use std::ffi::OsStr;
use std::path::PathBuf;

/// Opens a web address, file or folder in the app the user has for it,
/// without waiting for that app.
#[cfg(not(target_os = "android"))]
pub fn open(what: impl AsRef<OsStr>) -> std::io::Result<()> {
    open::that_detached(what)
}

#[cfg(target_os = "android")]
pub fn open(what: impl AsRef<OsStr>) -> std::io::Result<()> {
    crate::android::open(&what.as_ref().to_string_lossy())
}

/// The program that runs Oak's command line (`oak --notify`, `oak-size`).
/// On Android this process is the system's app runner, not a program of
/// Oak's: there it is the launcher beside `liboak.so`
/// (`crates/oak-android/src/bin/oak.rs`), named in `OAK`.
pub fn exe() -> std::io::Result<PathBuf> {
    if cfg!(target_os = "android")
        && let Some(exe) = std::env::var_os("OAK").filter(|e| !e.is_empty())
    {
        return Ok(exe.into());
    }
    std::env::current_exe()
}
