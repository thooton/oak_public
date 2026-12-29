//! What a dump reads of a conversation.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

/// What a listing reads of a file: not its messages.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
pub(super) struct Head {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) model: String,
    pub(super) parent: Option<String>,
}
