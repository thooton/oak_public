//! Updating the Android app. A release's APK goes to `updates` in the app's
//! cache, and Android's own installer puts it in place once the user says yes
//! there: an app that targets Android 9 (`AndroidManifest.xml`) can't do
//! without. Android takes it only when it is signed with the key of the app
//! installed, which `OakActivity` checks first, to say so in plain words.
//!
//! The releases' APK has no plugins, while one built with `--plugins` does. So
//! that updating one to the other loses none, the packed ones are copied to
//! `packed-plugins` in Oak's folder first. They count only while the app has
//! none packed itself (`plugins`): an old copy never hides a newer one.

use crate::store;
use std::path::{Path, PathBuf};

fn apk() -> PathBuf {
    // (In the app's cache: `oak::android`.)
    oak_sys::temp_dir().join("updates").join("oak.apk")
}

fn kept_plugins() -> PathBuf {
    store::dir().join("packed-plugins")
}

/// The plugins' libraries in `dir`.
fn libraries(dir: &Path) -> Vec<PathBuf> {
    let read = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    read.filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("liboak_plugin_") && n.ends_with(".so"))).collect()
}

/// The folder Android unpacked the app's libraries to.
fn packed() -> Option<PathBuf> {
    std::env::var_os("OAK_LIBS").map(PathBuf::from)
}

/// Where the plugins that came with the app are: in the app, else those kept
/// from before an update.
pub fn plugins() -> PathBuf {
    packed().filter(|d| !libraries(d).is_empty()).unwrap_or_else(kept_plugins)
}

/// The APK is installed by now, or was never wanted.
pub(super) fn remove_leftovers() {
    let _ = std::fs::remove_file(apk());
}

/// Keeps the release's APK for the installer, and the plugins packed into
/// the app it replaces.
pub(super) fn keep(bytes: &[u8]) -> Result<(), String> {
    let apk = apk();
    let dir = apk.parent().unwrap();
    std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&apk, bytes)).map_err(|e| format!("Couldn't save the download: {e}"))?;
    keep_plugins().map_err(|e| format!("Couldn't keep the plugins packed into this Oak, so nothing was installed: {e}"))
}

fn keep_plugins() -> std::io::Result<()> {
    let all = packed().map(|d| libraries(&d)).unwrap_or_default();
    if all.is_empty() {
        return Ok(());
    }
    // Whole before it takes the older ones' place.
    let (to, new) = (kept_plugins(), store::dir().join("packed-plugins.new"));
    let clear = |d: &Path| if d.exists() { std::fs::remove_dir_all(d) } else { Ok(()) };
    clear(&new)?;
    std::fs::create_dir_all(&new)?;
    for p in all {
        std::fs::copy(&p, new.join(p.file_name().unwrap_or_default()))?;
    }
    clear(&to)?;
    std::fs::rename(&new, &to)
}

/// Opens Android's installer with the APK kept.
pub(super) fn install() -> Result<(), String> {
    match oak_sys::android::call("install", &apk().to_string_lossy()).as_deref() {
        Some("") => Ok(()),
        Some(why) => Err(why.to_string()),
        None => Err("Android didn't open its installer.".into()),
    }
}
