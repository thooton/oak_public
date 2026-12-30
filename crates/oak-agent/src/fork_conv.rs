//! Pure conversation forking and side-chat cloning logic shared by `oak::fork`,
//! `oak::side_chat`, and `oak-agent` tests.

use crate::agent;
use crate::oak;
use crate::store::Conversation;

pub const FORK_MESSAGE: &str = "The session was forked to be placed in a \"side chat\". This is only a chat for asking questions or requesting small changes, so do not continue work as you were before it was forked. Only make changes to the project if the user explicitly requests so.";

pub const CHAT_FORK_MESSAGE: &str = "The conversation was forked to be placed in a \"side chat\", for asking questions on the side: do not carry on with what you were doing before it was forked unless the user asks.";

pub fn fork(
    source: &Conversation,
    id: String,
    now: i64,
    at: Option<agent::RevertTo>,
) -> Option<Conversation> {
    let mut c = copy_fork(source, id, now);
    c.messages = source.messages.clone();
    finish_fork(c, at)
}

pub fn copy_fork(source: &Conversation, id: String, now: i64) -> Conversation {
    let mut c = Conversation {
        id,
        title: fork_title(source),
        titled: true,
        folder: source.folder.clone(),
        provider: source.provider,
        model: source.model.clone(),
        effort: source.effort.clone(),
        fallbacks: source.fallbacks.clone(),
        checker: source.checker.clone(),
        role: source.role.clone(),
        custom_prompt: source.custom_prompt.clone(),
        freebuff_native_tools: source.freebuff_native_tools,
        tool_policy: source.tool_policy.clone(),
        chat: source.chat,
        code_mode: source.code_mode,
        mix: source.mix.clone(),
        format: source.format,
        rolling: source.rolling.clone(),
        prefix: source.prefix.clone(),
        memory: source.memory.clone(),
        earlier: source.earlier.clone(),
        notes: source.notes.clone(),
        next_note_id: source.next_note_id,
        marks: source.marks.clone(),
        last_message_at: now,
        ..Default::default()
    };
    c.prefix.pin = None;
    c.prefix.kits.retain(|k| k != "SWARM");
    c
}

pub fn finish_fork(mut c: Conversation, at: Option<agent::RevertTo>) -> Option<Conversation> {
    if let Some(to) = at {
        let cut = match &to {
            agent::RevertTo::Block(msg, block, was) => agent::revert_to(&mut c, *msg, *block, was),
            agent::RevertTo::End(n) => agent::revert_to_end(&mut c, *n),
        };
        if !cut {
            return None;
        }
    }
    agent::answer_lost_calls(&mut c);
    agent::quick_replies_elsewhere(&mut c);
    // A fork waits for the user: its checker reads what comes after.
    c.checked.seen = c.messages.len();
    Some(c)
}

pub fn fork_title(source: &Conversation) -> String {
    let base = source.title.trim();
    let base = if base.is_empty() { "Untitled" } else { base };
    if base.starts_with("Fork: ") {
        base.to_string()
    } else {
        format!("Fork: {base}")
    }
}

pub fn side_chat_fork(source: &Conversation, id: String, now: i64) -> Conversation {
    let mut c = copy_side_chat(source, id, now);
    c.messages = source.messages.clone();
    finish_side_chat(c)
}

pub fn copy_side_chat(source: &Conversation, id: String, now: i64) -> Conversation {
    Conversation {
        id,
        title: format!("Side chat: {}", source.title),
        titled: true,
        folder: source.folder.clone(),
        provider: source.provider,
        model: source.model.clone(),
        effort: source.effort.clone(),
        fallbacks: source.fallbacks.clone(),
        role: source.role.clone(),
        chat: source.chat,
        code_mode: source.code_mode,
        mix: source.mix.clone(),
        format: source.format,
        rolling: source.rolling.clone(),
        custom_prompt: source.custom_prompt.clone(),
        freebuff_native_tools: source.freebuff_native_tools,
        tool_policy: source.tool_policy.clone(),
        prefix: source.prefix.clone(),
        memory: source.memory.clone(),
        earlier: source.earlier.clone(),
        scratch: source.scratch.clone(),
        notes: source.notes.clone(),
        next_note_id: source.next_note_id,
        marks: source.marks.clone(),
        last_message_at: now,
        side_chat_of: Some(source.id.clone()),
        ..Default::default()
    }
}

pub fn finish_side_chat(mut c: Conversation) -> Conversation {
    agent::answer_lost_calls(&mut c);
    agent::quick_replies_elsewhere(&mut c);
    let message = if c.chat {
        CHAT_FORK_MESSAGE
    } else {
        FORK_MESSAGE
    };
    c.messages
        .push(serde_json::json!({"role": "user", "content": [oak::text(message)]}));
    c
}
