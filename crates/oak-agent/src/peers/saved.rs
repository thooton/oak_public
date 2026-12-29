//! What is kept of the paired computers.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

/// How things stand between this computer and another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Link {
    #[default]
    #[serde(rename = "")]
    None,
    /// This one asked; the other hasn't answered.
    Asked,
    /// The other one asks.
    Asks,
    Linked,
}

/// Another computer on the command center.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Computer {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub link: Link,
}

/// A model another computer can run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PeerModel {
    pub id: String,
    pub name: String,
    /// `providers::Kind::id`.
    pub provider: String,
    #[serde(default)]
    pub efforts: Vec<String>,
}

/// What a connected computer says of itself: where it works and on what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub name: String,
    pub os: String,
    /// The folder, model and effort its own New screen has.
    pub folder: String,
    pub provider: String,
    pub model: String,
    pub effort: String,
    /// The folders its conversations used lately.
    pub folders: Vec<String>,
    pub models: Vec<PeerModel>,
}

/// `peers.json`: this computer's key, and what the connected ones said last
/// (so agents' tools don't change each time one goes off).
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    pub(super) key: String,
    pub(super) known: BTreeMap<String, About>,
}
