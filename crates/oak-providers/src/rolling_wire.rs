//! Wire-level rolling-context constants and pure helpers shared with `oak::rolling`.

pub const SUMMARY_OPEN: &str = "[Summary of the earlier part of this conversation]";

pub const CLEARED: &str =
    "[Old tool output, cleared to save context. Run the tool again if you need it.]";

pub fn estimate(chars: usize) -> u64 {
    (chars as f64 / 3.5) as u64
}

pub fn is_housekeeping(text: &str) -> bool {
    text.starts_with("This is a housekeeping request from me, not part of the work:")
}

pub fn is_summary(text: &str) -> bool {
    text.starts_with(SUMMARY_OPEN)
}
