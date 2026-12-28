//! Build-time version, commit hash, and update repository.
//!
//! Exposed as `static` items (not `const`s) in this isolated crate so a new
//! commit only recompiles `oak-version` and relinks downstream binaries without
//! invalidating upstream/downstream crate metadata.

/// This build's version: "0.2.276" for a release, "0.2.276-dev" for any
/// other build of commit 276.
pub static VERSION: &str = env!("OAK_VERSION");

/// The commit it was built from (short hash, or "unknown").
pub static COMMIT: &str = env!("OAK_COMMIT");

/// The GitHub repository the releases come from (empty: none).
pub static UPDATE_REPO: &str = env!("OAK_UPDATE_REPO");
