//! What the worker bridge's two ends send each other.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Idle,
    Running,
    Ok,
    Error,
    Timeout,
    Cancelled,
}

/// Only metadata, not the report (the transcript already has that).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct External {
    pub turns: u64,
    pub last: Status,
    pub elapsed: u64,
    pub last_tool: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Info {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) turns: u64,
    pub(super) status: Status,
    pub(super) elapsed: u64,
    pub(super) last_tool: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Start {
    pub(super) name: String,
    pub(super) prompt: String,
    pub(super) cwd: PathBuf,
    pub(super) session: Option<String>,
    pub(super) timeout: Option<u64>,
    pub(super) model: Option<String>,
    #[serde(default)]
    pub(super) effort: Option<String>,
}

/// A model a worker can run on, with the effort levels it takes.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Choice {
    pub(super) id: String,
    pub(super) provider: String,
    pub(super) efforts: Vec<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) enum Request {
    Run(Start),
    Status(String),
    Stop(String),
    List,
    Models,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Outcome {
    pub(super) status: Status,
    pub(super) elapsed: u64,
    pub text: String,
    pub(super) error: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) enum Frame {
    Error(String),
    Started(Info),
    Finished(Outcome),
    Info(Info),
    List(Vec<Info>),
    Models(Vec<Choice>),
}

#[derive(Deserialize, Serialize)]
pub(super) struct Endpoint {
    pub(super) port: u16,
    pub(super) secret: [u8; 32],
}
