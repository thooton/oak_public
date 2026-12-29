//! What a conversation keeps of its compaction.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

/// A prompt size the API reported: the request sent messages `..n` of the
/// transcript on top of the summary that ended at `base`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub base: usize,
    pub n: usize,
    pub prompt: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    /// Transcript messages before this index are replaced by the summary.
    pub cut: usize,
    pub text: String,
    pub made_at: i64,
    /// Old tool output in messages `cut..clear` is cleared (see `view`).
    pub clear: usize,
}

/// A conversation's smart-context state, saved with it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Turned off for this conversation: no new summaries. The summary in
    /// use stays in use: only a summary changes what was sent
    /// (`crate::prefix`), so turning it off or on changes nothing sent.
    pub off: bool,
    pub summary: Option<Summary>,
    /// Prompt sizes measured on the current summary (cleared when it changes).
    pub measured: Vec<Measure>,
    /// The context after the latest reply (its prompt plus the reply), in tokens.
    pub context: u64,
    pub compressions: u32,
    /// Tokens taken out of the context by all compressions, estimated.
    pub saved: u64,
    /// What the latest summary request cost.
    pub last_cost: Option<Cost>,
    /// Why the latest summary failed, if it did (cleared by the next one that works).
    pub last_error: Option<String>,
    /// Old tool output an older Oak cleared while the cache was cold, between
    /// summaries (`Clearing`): kept as it was sent until the next summary.
    pub cold: Clearing,
    /// On Quick: its count of a fresh thread a summary opened, once it read
    /// the conversation back, per token of Oak's copy it was sent
    /// (`agent::note_quick_start`), which sizes the next summary's kept part
    /// (`agent::quick_keep`); and that count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_ratio: Option<f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub quick_start: u64,
    /// On Quick: the thread Quick compacted whose next message is still to
    /// open with Oak's briefing again (`quick::rebrief`), kept so a restart
    /// in between doesn't lose it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_rebrief: Option<String>,
}

/// Tool output an older Oak cleared at a moment the prompt cache was cold
/// (it expired, or the conversation moved to another account or model).
/// Oak no longer does (only a summary changes what was sent), but a state
/// saved with one sends it as it did. For the view after the summary ending
/// at `base` only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clearing {
    pub base: usize,
    /// Old tool output in messages `base..to` is cleared, as a summary
    /// clears it.
    pub to: usize,
    /// A READ's output in messages `base..sup` is cleared when the same
    /// READ (same file and lines) came again later, before `sup`.
    pub sup: usize,
}

/// What a summary request cost, as the API reported it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub fresh: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    /// Dollars, through OpenRouter (which says what each request cost).
    #[serde(default)]
    pub usd: f64,
}
