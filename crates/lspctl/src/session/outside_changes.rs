//! What changed on disk since the server last heard (Oak's).
//!
//! A server reads a project once and then relies on the client to say which
//! files changed. Without that, it goes on answering from the files as they
//! were: references in a file edited since are missing, with nothing to show
//! for it. An editor watches the folder; here it is compared before a request.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use serde_json::{Value, json};
use url::Url;

/// A folder that takes longer than this to go through isn't watched.
const SCAN_LIMIT: Duration = Duration::from_secs(3);

type Files = BTreeMap<PathBuf, (Option<SystemTime>, u64)>;

pub(super) struct OutsideChanges {
    root: PathBuf,
    extensions: Vec<String>,
    /// None when the folder is too large.
    seen: Option<Files>,
}

impl OutsideChanges {
    /// Starts from the files as they are now: make it before the server starts.
    pub(super) fn new(root: &Path, extensions: &[String]) -> Self {
        let extensions = extensions
            .iter()
            .map(|extension| extension.to_ascii_lowercase())
            .collect::<Vec<_>>();
        Self {
            root: root.to_path_buf(),
            seen: scan(root, &extensions),
            extensions,
        }
    }

    pub(super) fn watching(&self) -> bool {
        self.seen.is_some()
    }

    /// The `FileEvent`s since the last call.
    pub(super) fn take(&mut self) -> Vec<Value> {
        let Some(seen) = &self.seen else {
            return Vec::new();
        };
        // (One slow pass is no reason to stop: the next compares again.)
        let Some(now) = scan(&self.root, &self.extensions) else {
            return Vec::new();
        };
        let event = |path: &PathBuf, kind: u8| {
            let uri = Url::from_file_path(path).ok()?;
            Some(json!({"uri": uri.to_string(), "type": kind}))
        };
        let changed = now.iter().filter_map(|(path, state)| match seen.get(path) {
            None => event(path, 1),
            Some(before) if before != state => event(path, 2),
            Some(_) => None,
        });
        let deleted = seen
            .keys()
            .filter(|path| !now.contains_key(*path))
            .filter_map(|path| event(path, 3));
        let events = changed.chain(deleted).collect();
        self.seen = Some(now);
        events
    }
}

/// The sources and project files under `root`, without what Git ignores and
/// hidden folders.
fn scan(root: &Path, extensions: &[String]) -> Option<Files> {
    let started = Instant::now();
    let mut files = Files::new();
    let walk = ignore::WalkBuilder::new(root)
        .parents(false)
        .git_global(false)
        .require_git(false)
        .filter_entry(|entry| {
            !(entry.file_type().is_some_and(|kind| kind.is_dir())
                && matches!(entry.file_name().to_str(), Some("node_modules" | "__pycache__")))
        })
        .build();
    for entry in walk.flatten() {
        if started.elapsed() > SCAN_LIMIT {
            return None;
        }
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy();
        let lower = name.to_ascii_lowercase();
        if !extensions.iter().any(|extension| lower.ends_with(extension))
            && !crate::configuration::built_in::is_project_file(&name)
        {
            continue;
        }
        if let Ok(data) = entry.metadata() {
            files.insert(entry.into_path(), (data.modified().ok(), data.len()));
        }
    }
    Some(files)
}
