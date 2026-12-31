//! Low-level platform, OS, process, guard, disk-sizing, CDP, and bundled
//! ripgrep modules shared across Oak's crates.

#[cfg(target_os = "android")]
pub mod android;
pub mod bench;
pub mod bin_analyze;
pub mod cdp;
pub mod cli;
pub mod desk;
pub mod disksize;
pub mod guard;
pub mod image_io;
pub mod oom;
pub mod paths;
pub mod pdf;
pub mod schedule_when;
#[cfg(windows)]
pub mod skydive_overlay;
pub mod sleeps;
pub mod time;
#[cfg(windows)]
pub mod uia;
#[cfg(windows)]
pub mod winctl;
pub mod workbench_glyphs;
pub mod workbench_icons;

pub mod ripgrep {
    include!(concat!(env!("OUT_DIR"), "/ripgrep.rs"));
}

pub mod lspctl {
    include!(concat!(env!("OUT_DIR"), "/lspctl.rs"));
}

pub(crate) use oak_sdk::plural;
pub use paths::Policy;

/// A quick hasher (FxHash's step) for what is hashed every frame.
#[derive(Default)]
pub struct QuickHasher(u64);

/// A map or set hashed with `QuickHasher`.
pub type QuickState = std::hash::BuildHasherDefault<QuickHasher>;

impl QuickHasher {
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl std::hash::Hasher for QuickHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.add(u64::from_le_bytes(c.try_into().unwrap()));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut last = [0u8; 8];
            last[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(last));
        }
    }
    fn write_u8(&mut self, n: u8) { self.add(n as u64); }
    fn write_u32(&mut self, n: u32) { self.add(n as u64); }
    fn write_u64(&mut self, n: u64) { self.add(n); }
    fn write_usize(&mut self, n: usize) { self.add(n as u64); }
    fn finish(&self) -> u64 { self.0 }
}

/// The fields `keys` of the JSON object `v` (None where missing), read in one pass.
pub fn fields<'a, const N: usize>(
    v: &'a serde_json::Value,
    keys: [&str; N],
) -> [Option<&'a serde_json::Value>; N] {
    let mut out = [None; N];
    if let serde_json::Value::Object(o) = v {
        for (k, x) in o {
            if let Some(i) = keys.iter().position(|q| *q == k.as_str()) {
                out[i] = Some(x);
            }
        }
    }
    out
}

/// Whether this is a test program rather than one of Oak's binaries, so
/// that no test touches the user's data, accounts or desktop. `cfg(test)`
/// can't tell: it is only set in the crate whose own tests are being built,
/// not in the crates that one uses.
pub fn under_test() -> bool {
    !oak_version::stamped()
}

/// The temp folder, for everything Oak puts there. Under test, the run's
/// own folder inside it (`oak-tests/<pid>`), since test runs leave theirs
/// behind (a run has no end to clean up at): the first call of a run removes
/// those older than `STALE_TEST_RUN`.
pub fn temp_dir() -> std::path::PathBuf {
    if !under_test() {
        return std::env::temp_dir();
    }
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let root = std::env::temp_dir().join("oak-tests");
        sweep_test_runs(&root);
        let d = root.join(std::process::id().to_string());
        let _ = std::fs::create_dir_all(&d);
        d
    })
    .clone()
}

/// How old a test run's folder must be before a later run removes it; no
/// run takes nearly this long.
const STALE_TEST_RUN: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

/// Removes the folders under `root` of test runs older than
/// `STALE_TEST_RUN`, this run's PID's too (it's from an earlier run, as this
/// one hasn't made it yet). Only folders named by a PID.
fn sweep_test_runs(root: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for e in entries.flatten() {
        let named_by_pid = e.file_name().to_str().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let stale = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE_TEST_RUN);
        if named_by_pid && stale && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}
