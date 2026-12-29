//! Finding calls that never got a result (`answer_lost_calls`).
//!
//! In a file of its own because it reads JSON into types of its own: rustc
//! compiles all of a crate's serde code as one unit, by far its largest, and
//! redoes it when a line above such a type in its file is added or removed.

use serde_json::Value;

/// The first message (index) with a call that has no result, in messages
/// as JSON, as `answer_lost_calls` would find; `Some(None)` when there is
/// none, None when they don't read as it expects.
pub(super) fn lost_calls_in(messages: &[&[u8]]) -> Option<Option<usize>> {
    #[derive(serde::Deserialize)]
    struct Message<'a> {
        #[serde(default)]
        role: Value,
        #[serde(default, borrow)]
        content: Option<&'a serde_json::value::RawValue>,
    }
    #[derive(serde::Deserialize)]
    struct Block {
        #[serde(default, rename = "type")]
        kind: Value,
        #[serde(default)]
        id: Value,
        #[serde(default)]
        call_id: Value,
    }
    // Each message's role and its blocks' kinds and ids, nothing else.
    let read = |m: &[u8]| -> Option<(Value, Vec<Block>)> {
        let m: Message = serde_json::from_slice(m).ok()?;
        let blocks = match m.content {
            Some(c) if c.get().trim_start().starts_with('[') => {
                serde_json::from_str(c.get()).ok()?
            }
            _ => vec![],
        };
        Some((m.role, blocks))
    };
    // From the end, with the message after each.
    let mut next: Option<(Value, Vec<Block>)> = None;
    let mut first = None;
    for (i, m) in messages.iter().enumerate().rev() {
        let (role, blocks) = read(m)?;
        let mut calls = blocks.iter().filter(|b| b.kind == "tool_call").peekable();
        if role == "assistant" && calls.peek().is_some() {
            let answered: Option<Vec<&Value>> = match &next {
                Some((role, next)) if *role == "user" => Some(
                    next.iter()
                        .filter(|b| b.kind == "tool_result")
                        .map(|b| &b.call_id)
                        .collect(),
                ),
                Some(_) => None, // two replies in a row: not something it mends
                None => Some(vec![]),
            };
            if let Some(answered) = answered
                && calls.any(|call| !answered.contains(&&call.id))
            {
                first = Some(i);
            }
        }
        next = Some((role, blocks));
    }
    Some(first)
}
