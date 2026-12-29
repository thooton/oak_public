//! What a swarm's board is kept as.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

/// A post on the board: its sequence number (from 1), who posted it (a
/// member's name, without the @), its text and when (Unix ms).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Post {
    pub seq: u64,
    pub from: String,
    pub text: String,
    pub at: i64,
}

/// A member of the swarm: the coordinator first, then those added.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    /// Its conversation.
    pub conv: String,
    /// Who added it (a member's name); empty for the coordinator.
    #[serde(default)]
    pub added_by: String,
    #[serde(default)]
    pub killed: bool,
    /// The last post it has seen (delivered to it, or read).
    #[serde(default)]
    pub seen: u64,
    /// Asleep on the board for any post (SWARM wait with
    /// `mentions_only: false`), not only those naming it.
    #[serde(default)]
    pub any: bool,
}

/// A swarm's title and members, and the monitor's last stall post.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Roster {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub members: Vec<Member>,
    /// The seq of the monitor's last stall post: it posts again only after
    /// someone else has.
    #[serde(default)]
    pub stall_at: u64,
    /// The posts that are briefs (agy's swarm, which marks them so).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub briefs: Vec<u64>,
}
