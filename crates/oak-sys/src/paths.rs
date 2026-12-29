//! Shared filesystem, data-directory, JSON, path, output-clipping, and timing
//! helpers used across Oak's crates.

use oak_core::file::write_replacing;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Maximum characters returned inline by tool outputs before clipping.
pub const MAX_OUTPUT: usize = 30_000;

/// Oak's data folder (`%APPDATA%\oak` on Windows, `~/.config/oak` on Linux,
/// or `OAK_DIR` when set).
pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("OAK_DIR") {
        let d = PathBuf::from(d);
        let _ = std::fs::create_dir_all(d.join("conversations"));
        return d;
    }
    static DEFAULT_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DEFAULT_DIR
        .get_or_init(|| {
            // (A test that is to see the user's own folder names it in OAK_DIR.)
            let d = if crate::under_test() {
                crate::temp_dir().join("oak-test-profile")
            } else {
                dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("oak")
            };
            let _ = std::fs::create_dir_all(d.join("conversations"));
            d
        })
        .clone()
}

/// Oak's `work` directory for conversations without a user folder.
pub fn work_dir() -> PathBuf {
    dir().join("work")
}

/// `folder` is one Oak made for a conversation without one.
pub fn is_own_folder(folder: &Path) -> bool {
    folder.parent().is_some_and(|p| p == work_dir())
}

/// The folder of conversation `id`, which has none of the user's.
pub fn work_folder(id: &str) -> PathBuf {
    work_dir().join(id)
}

/// Writes a file whole or not at all (see `oak_core::file`).
pub fn write_atomic(path: &Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    write_replacing(path, data.as_ref(), false, true)
}

/// `write_atomic` without waiting for the data to reach the disk.
pub fn write_atomic_unsynced(path: &Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    write_replacing(path, data.as_ref(), false, false)
}

/// Writes a file only its owner can read, whole or not at all.
pub fn write_private(path: &Path, data: impl AsRef<[u8]>) -> std::io::Result<()> {
    write_replacing(path, data.as_ref(), true, true)
}

/// A JSON file read as a `T`; None when it is missing or doesn't read as one.
pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    std::fs::read(path)
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
}

/// `v` as pretty JSON, written whole or not at all (`write_atomic`).
pub fn write_json(path: &Path, v: &impl Serialize) -> std::io::Result<()> {
    write_atomic(
        path,
        serde_json::to_vec_pretty(v).map_err(std::io::Error::other)?,
    )
}

/// `v` as pretty JSON, in a file only its owner can read (`write_private`).
pub fn write_private_json(path: &Path, v: &impl Serialize) -> std::io::Result<()> {
    write_private(
        path,
        serde_json::to_vec_pretty(v).map_err(std::io::Error::other)?,
    )
}

pub fn native_seps(p: &str) -> String {
    if cfg!(windows) {
        p.replace('/', "\\")
    } else {
        p.to_string()
    }
}

/// A path, resolved against the working folder and with native separators throughout.
pub fn resolve(folder: &Path, p: &str) -> PathBuf {
    let p = PathBuf::from(native_seps(p));
    if p.is_absolute() { p } else { folder.join(p) }
}

/// Keeps the head and tail of long output.
pub fn clip(s: &str) -> String {
    if s.len() <= MAX_OUTPUT {
        return s.to_string();
    }
    let head = &s[..s.floor_char_boundary(MAX_OUTPUT / 2)];
    let tail = &s[s.ceil_char_boundary(s.len() - MAX_OUTPUT / 2)..];
    format!(
        "{head}\n\n[… {} characters omitted …]\n\n{tail}",
        s.len() - head.len() - tail.len()
    )
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

pub fn fmt_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

pub fn fmt_took(d: Duration) -> String {
    if d.as_secs() < 60 {
        format!("{:.1}s", d.as_secs_f64())
    } else {
        fmt_duration(d)
    }
}

pub fn log_crash(text: &str) {
    append_crash(
        &dir().join("crash.log"),
        std::thread::current().name().unwrap_or("(unnamed)"),
        text,
    );
}

pub fn append_crash(path: &Path, thread: &str, text: &str) {
    use std::io::Write;
    const MAX: u64 = 4 << 20;
    let ms = now_ms();
    let entry = format!(
        "==== {} (unix ms {ms}), Oak {} ({}) (pid {}), thread {thread:?}\n{text}\n\n",
        crate::time::full_time(ms, crate::time::local_offset_ms()),
        oak_version::version(),
        oak_version::commit(),
        std::process::id(),
    );
    let big = std::fs::metadata(path).is_ok_and(|m| m.len() > MAX);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(!big)
        .write(true)
        .truncate(big)
        .open(path)
    {
        let _ = f.write_all(entry.as_bytes());
    }
}

/// Extension trait for taking a char-boundary prefix of a string.
pub trait Head {
    fn head(&self, n: usize) -> String;
}

impl Head for str {
    fn head(&self, n: usize) -> String {
        oak_core::text::head(self, n).to_string()
    }
}

/// Tools individually switched off by the user. No entries means Oak's defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Policy(std::collections::BTreeSet<String>);

type FamilyActionsFn = fn(&str) -> Option<&'static [(&'static str, &'static str)]>;

static POLICY_SHOWN_NAME: std::sync::OnceLock<fn(&str) -> String> = std::sync::OnceLock::new();
static POLICY_FAMILY_ACTIONS: std::sync::OnceLock<FamilyActionsFn> = std::sync::OnceLock::new();

impl Policy {
    pub fn register_hooks(
        shown_name: fn(&str) -> String,
        family_actions: FamilyActionsFn,
    ) {
        let _ = POLICY_SHOWN_NAME.set(shown_name);
        let _ = POLICY_FAMILY_ACTIONS.set(family_actions);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn allows(&self, name: &str) -> bool {
        !self.0.contains(name)
    }

    pub fn set(&mut self, name: &str, on: bool) {
        if on {
            self.0.remove(name);
        } else {
            self.0.insert(name.into());
        }
    }

    pub fn refusal(&self, name: &str) -> Option<String> {
        (!self.allows(name)).then(|| {
            let shown = POLICY_SHOWN_NAME
                .get()
                .map_or_else(|| name.to_string(), |f| f(name));
            format!("Blocked: {shown} is disabled in Allowed tools for this conversation.")
        })
    }

    pub fn kit(&self, kit: &str) -> bool {
        self.allows(kit)
            && POLICY_FAMILY_ACTIONS
                .get()
                .and_then(|f| f(kit))
                .is_none_or(|actions| actions.iter().any(|(_, name)| self.allows(name)))
    }
}
