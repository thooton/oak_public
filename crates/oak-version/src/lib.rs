//! This build's version, commit hash and update repository.
//!
//! They are read from git when the binaries are built, but only the binaries'
//! own crate knows them (`crates/oak-app/build.rs`), which hands them over
//! here as it starts (`set`). Cargo rebuilds everything that depends on a
//! changed crate, so a version compiled into this one, which most of Oak
//! depends on, had every commit rebuild the whole app.

use std::sync::OnceLock;

/// What a build of Oak was made from.
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub version: &'static str,
    pub commit: &'static str,
    pub update_repo: &'static str,
}

static STAMP: OnceLock<Stamp> = OnceLock::new();

/// Tests have no binary to say what they were built from.
const UNSTAMPED: Stamp = Stamp { version: "0.0.0-dev", commit: "unknown", update_repo: "" };

/// Says what this build was made from: the first thing a binary does. One
/// that doesn't is taken for a test and kept off the user's data (`stamped`).
pub fn set(stamp: Stamp) {
    let _ = STAMP.set(stamp);
}

/// Whether this is one of Oak's binaries. Tests aren't: only the binaries
/// call `set`. (`oak_sys::under_test`)
pub fn stamped() -> bool {
    STAMP.get().is_some()
}

fn stamp() -> &'static Stamp {
    STAMP.get().unwrap_or(&UNSTAMPED)
}

/// This build's version: "0.2.276" for a release, "0.2.276-dev" for any
/// other build of commit 276.
pub fn version() -> &'static str {
    stamp().version
}

/// The commit it was built from (short hash, or "unknown").
pub fn commit() -> &'static str {
    stamp().commit
}

/// The GitHub repository the releases come from (empty: none).
pub fn update_repo() -> &'static str {
    stamp().update_repo
}
