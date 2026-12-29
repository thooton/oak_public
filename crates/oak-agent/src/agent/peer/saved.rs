//! What peers are kept as and sent.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

/// A mirror's side (`Conversation::peer`): where the conversation runs.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Peer {
    pub computer: String,
    /// The computer's name, as it was last.
    pub name: String,
    /// What to start there, until it was.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub start: Value,
    /// Why there is nothing there any more: it was deleted, or the computers
    /// were disconnected.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub gone: String,
    /// What it has of the messages and of the rest, as the other end named it.
    pub(super) have: String,
    pub(super) parts: BTreeMap<String, String>,
    /// When it was moved to the command center (`center_move`; 0: started
    /// there), in ms since 1970.
    #[serde(skip_serializing_if = "is_zero")]
    pub moved: i64,
    /// The last message to its parent it took, and how many it sent.
    pub(super) got: u64,
    pub(super) sent: u64,
}

/// The running side (`Conversation::from`): who started it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct From {
    pub computer: String,
    pub name: String,
    /// The mirror's id there.
    pub(super) key: String,
    pub(super) seen: Vec<String>,
    /// Messages for its parent, numbered, until its computer has them.
    pub(super) out: Vec<(u64, String)>,
    pub(super) last: u64,
}

/// The parts of a conversation a mirror shows, its messages aside.
#[derive(Serialize, Deserialize)]
pub(super) struct Shown {
    pub(super) title: String,
    pub(super) titled: bool,
    pub(super) folder: PathBuf,
    pub(super) provider: String,
    pub(super) model: String,
    pub(super) effort: String,
    pub(super) chat: bool,
    pub(super) goal: String,
    pub(super) goal_endless: bool,
    pub(super) goal_paused: bool,
    pub(super) goal_finished: bool,
    pub(super) goal_justification: String,
    pub(super) pending_ask: Value,
    pub(super) limit_wait: Option<i64>,
    pub(super) spent: f64,
    pub(super) tokens: crate::store::Tokens,
    pub(super) agent_tokens: crate::store::Tokens,
    pub(super) served_by: String,
    pub(super) progress: String,
    pub(super) progress_at: i64,
    pub(super) last_message_at: i64,
}
