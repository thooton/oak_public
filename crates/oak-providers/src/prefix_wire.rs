//! Wire-level prefix helpers shared between `oak-providers` (`api`, `codex`)
//! and `oak::prefix`.

use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

/// The beta for `tool_addition` blocks.
pub const INLINE_TOOLS_BETA: &str = "inline-tools-2026-09-15";

/// The beta for a system message's `output_config` (per-message effort).
pub const EFFORT_BETA: &str = "mid-conversation-output-config-2026-07-01";

/// How LOAD-only kit tools are described when not in the main tool list.
pub const THROUGH_LOAD: &str = "call it through LOAD";

static CODEX_NATIVE: AtomicBool = AtomicBool::new(true);
pub fn codex_native() -> bool { CODEX_NATIVE.load(Ordering::Relaxed) }
pub fn set_codex_native(on: bool) { CODEX_NATIVE.store(on, Ordering::Relaxed); }

static CLAUDE_NATIVE: AtomicBool = AtomicBool::new(true);
pub fn claude_native() -> bool { CLAUDE_NATIVE.load(Ordering::Relaxed) }
pub fn set_claude_native(on: bool) { CLAUDE_NATIVE.store(on, Ordering::Relaxed); }

/// The betas a Claude body needs for its system messages.
pub fn betas(body: &Value) -> Vec<&'static str> {
    let sys: Vec<&Value> = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "system")
        .collect();
    let mut out = vec![];
    if sys
        .iter()
        .any(|m| m["content"].as_array().is_some_and(|c| c.iter().any(|b| b["type"] != "text")))
    {
        out.push(INLINE_TOOLS_BETA);
    }
    if sys.iter().any(|m| m.get("output_config").is_some()) {
        out.push(EFFORT_BETA);
    }
    out
}

pub fn tool_text(def: &Value, listed: bool) -> String {
    let name = def["name"].as_str().unwrap_or("");
    if listed {
        format!("The {name} tool's definition is now:\n{def}")
    } else if crate::host::kits_for(false).contains(&name) {
        format!(
            "The {name} tool isn't in your tool list here: {THROUGH_LOAD}, with name={name} and the tool's input in `input`. It is:\n{def}"
        )
    } else {
        format!(
            "The {name} tool isn't in your tool list here, so it can't be called until earlier context is summarized. It is:\n{def}"
        )
    }
}

pub fn remind(out: &mut Vec<Value>, i: usize, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let block = json!({"type": "text", "text": format!("<system-reminder>\n{}\n</system-reminder>", lines.join("\n"))});
    match out.get_mut(i.wrapping_sub(1)).filter(|m| m["role"] == "user") {
        Some(m) => m["content"]
            .as_array_mut()
            .into_iter()
            .for_each(|c| c.push(block.clone())),
        None => out.insert(i, json!({"role": "user", "content": [block]})),
    }
}

/// `body` (Claude's) for an API that refuses its system messages.
pub fn plain_body(mut body: Value) -> Value {
    let tools = body["tools"].as_array().cloned().unwrap_or_default();
    if let Some(messages) = body["messages"].as_array_mut() {
        *messages = plain_messages(std::mem::take(messages), &tools);
    }
    body
}

/// `messages` with their system messages flattened into `<system-reminder>` blocks.
pub fn plain_messages(messages: Vec<Value>, tools: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(messages.len());
    for m in messages {
        if m["role"] != "system" {
            out.push(m);
            continue;
        }
        let blocks = m["content"].as_array().cloned().unwrap_or_default();
        let def = |b: &Value| match b["type"].as_str() {
            Some("tool_definition") => Some(b["definition"].clone()),
            Some("tool_addition") => Some(b["tool"]["definition"].clone()),
            _ => None,
        };
        let mut lines: Vec<String> = blocks
            .iter()
            .filter_map(def)
            .map(|d| tool_text(&d, tools.iter().any(|t| t["name"] == d["name"])))
            .collect();
        lines.extend(
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .filter(|t| !t.is_empty())
                .map(str::to_string),
        );
        let i = out.len();
        remind(&mut out, i, &lines);
    }
    out
}
