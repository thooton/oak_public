//! What is kept of tasks on disk.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

/// The files of a command: its output (stdout and stderr, as they came),
/// the exit code its bash writes on the way out (read when Oak wasn't
/// there to see it exit), and the script bash runs.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Files {
    pub(super) log: PathBuf,
    pub(super) exit: PathBuf,
    pub(super) script: PathBuf,
}

/// A task as kept across restarts (with its output in `files.log`).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Record {
    pub(super) id: u64,
    pub(super) command: String,
    pub(super) summary: String,
    pub(super) started_ms: i64,
    pub(super) ended_ms: Option<i64>,
    pub(super) exit: Option<i32>,
    pub(super) note: Option<String>,
    /// How many of its output lines the model has read.
    pub(super) cursor: usize,
    pub(super) pid: u32,
    /// Its job object's name (Windows).
    pub(super) job: String,
    /// The job's handle in its bash's handle table, which keeps the name
    /// while Oak is closed (Windows, `give_job`); 0 for none.
    pub(super) held: u64,
    pub(super) files: Files,
    pub(super) removed: bool,
    /// Left running when Oak closed.
    pub(super) detached: bool,
    /// Original EXECUTE inactivity timeout in seconds (0: default).
    pub(super) timeout_secs: u64,
}

/// A conversation's task records.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    /// When they were saved (ms since 1970): for a task found gone after a
    /// restart, about when it stopped.
    pub(super) saved_ms: i64,
    pub(super) tasks: Vec<Record>,
}

/// A task left running as Oak closed, as the taskbar widget (`tray.rs`)
/// watches it: its bash by PID and start, its output and exit-code files.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Its conversation's id.
    pub conv: String,
    pub id: u64,
    pub command: String,
    pub summary: String,
    pub pid: u32,
    pub started_ms: i64,
    pub log: PathBuf,
    pub exit: PathBuf,
}
