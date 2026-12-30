//! What a conversation keeps of its cached prefix.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

/// A conversation's stable prefix.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub pin: Option<Pin>,
    pub sys: Vec<SysMsg>,
    /// The kits loaded (LOAD), in the order they were.
    pub kits: Vec<String>,
    /// The transcript's length when the pin was last renewed: what came
    /// before is folded (`fold`).
    pub folded: usize,
    /// The summary cut the pin was renewed on: a request on another cut (a
    /// summary acted) renews it. None in a state from an older Oak: the cut
    /// it is on now is taken as it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cut: Option<usize>,
}

/// What a request goes with besides its messages: the date, kits and model
/// its system prompt is built with, its effort and its tools. As built for
/// it (`Setup::now`) or as held since the last summary (`Pin`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pin {
    pub day: String,
    pub kits: Vec<String>,
    pub effort: Option<String>,
    pub tools: Vec<Value>,
    /// Tool settings used to render this prefix. None is from before Allowed tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_policy: Option<crate::tools::Policy>,
    /// The working folder the system prompt names. A CD's result tells the
    /// model of the new one, so no message is needed (empty in a pin from
    /// an older Oak: the folder then is the folder now, as it never changed).
    pub folder: String,
    /// The model the system prompt names (its id).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// The system prompt as it was sent (without the session memory, which
    /// changes only with a summary as well). Empty until the request that
    /// renewed the pin rendered it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub system: String,
    /// The notes' limit the system prompt names, in tokens (0: it names
    /// none: a session without notes, or a pin from an older Oak).
    #[serde(skip_serializing_if = "is_zero")]
    pub notes_limit: u64,
    /// The system prompt tells the model of the conversation's checker.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub checker: bool,
}

/// A change the model is told of, before transcript message `at`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SysMsg {
    pub at: usize,
    /// "date", "model", "effort", "notes_limit" or "tool:NAME".
    pub kind: String,
    /// What it brings, to tell whether a newer one is needed: the date, the
    /// effort, the notes' limit, a hash of the tool's definition.
    pub key: String,
    /// What it says (may be empty).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// Tool definitions it adds or replaces.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Value>,
    /// The effort from here on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}
