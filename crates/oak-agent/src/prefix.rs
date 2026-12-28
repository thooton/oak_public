//! The prefix invariant: what a conversation has sent the model (the
//! system prompt, the tools and the messages before the latest) is never
//! changed. Requests only add to it, except on a summary, a user change
//! to Allowed tools, or a revert.
//!
//! Anything that changes meanwhile reaches the model at the end of the
//! messages instead:
//!
//! - the date: "Today's date is now …";
//! - the notes' limit (the "Notes limit" setting): "The limit on your
//!   notes is now …";
//! - a tool whose definition changed (AGENT's model list follows the
//!   providers connected), and the tools of a kit loaded meanwhile (LOAD:
//!   AGENT, BROWSER, WINDOW);
//! - Claude's effort (per-message `output_config`).
//!
//! A pin (`Pin`) holds the exact system prompt sent (as rendered, so a
//! newer Oak with other prompt text, another model, role or scratchpad
//! leaves it as it was), the tools, the date and the effort. The cache
//! expiring, another account or model, the settings, a restart: none of
//! them renews it. A summary (`State::cut`) or a change in Allowed tools
//! brings it up to date at once. NOTE calls keep their text as the model
//! wrote it: the session memory shows the notes as they are now.
//!
//! A loaded kit stays where its LOAD put it, so the history the model sees
//! never shows it loading what it had from the start: its instructions are
//! LOAD's result, and its tools join after that result (`Join`: a renewal
//! puts their message back there). Only once a summary covers the LOAD
//! (`loads`, `Setup::base`) do the kit's prompt block and tools join the
//! prefix, at the renewal that summary brings.
//!
//! How the changes go depends on the provider (`Mode`):
//! - Claude: a mid-conversation system message (`role: "system"`), with
//!   `tool_addition` blocks for tools (the inline-tools beta) and
//!   `output_config` for effort (its own beta);
//! - Codex: a developer message, and an `additional_tools` item for tools;
//! - any other (OpenRouter, NodeClub, the user's own server, or Claude where
//!   the API refuses system messages): a text block at the end of the user
//!   turn they follow. Tools can't be added there, so a loaded kit's tools
//!   are reached through LOAD (`input`) until a summary covers the LOAD.
//!
//! The messages are kept with the conversation (`SysMsg`, at the transcript
//! index they come before), so every later request sends them where they
//! first were (`inject`); a summary that covers one leaves it out.
//!
//! Freebuff is the one exception, by design: the service checks that its
//! system prompt and tools are its own CLI's with the current date, so its
//! prompt is always dated today (a new day renews its cache); the messages
//! still only grow. No other provider gets this.

use crate::api::Provider;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub use oak_providers::prefix_wire::{claude_native, codex_native};
#[cfg(test)]
pub use oak_providers::prefix_wire::{
    EFFORT_BETA, INLINE_TOOLS_BETA, betas, plain_body, plain_messages, set_claude_native,
    set_codex_native,
};
use oak_providers::prefix_wire::{remind, tool_text};

/// How changes reach the model (see the module's comment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Claude,
    Codex,
    Generic,
}

impl Mode {
    /// Whether tools can be added (and redefined) mid-conversation.
    pub fn inline_tools(self) -> bool {
        self != Mode::Generic
    }
}

/// The mode for a conversation on `model`, or None for Freebuff, which
/// sends its own prompt and tools. No setting turns the invariant off.
pub fn mode(provider: Provider, model: &str) -> Option<Mode> {
    Some(match provider {
        Provider::Freebuff => return None,
        Provider::Claude if supports(model) && claude_native() => Mode::Claude,
        Provider::Codex if codex_native() => Mode::Codex,
        _ => Mode::Generic,
    })
}



/// `model` is one of `ids`, or a dated version of one.
fn one_of(model: &str, ids: &[&str]) -> bool {
    let m = model.split('[').next().unwrap_or(model);
    let dated = |r: &str| r.len() == 8 && r.chars().all(|c| c.is_ascii_digit());
    ids.iter().any(|p| m == *p || m.strip_prefix(p).and_then(|r| r.strip_prefix('-')).is_some_and(dated))
}

/// Whether `model` takes mid-conversation system messages (Sonnet 5 and
/// older models don't).
pub fn supports(model: &str) -> bool {
    one_of(model, &["claude-opus-5-5", "claude-opus-5", "claude-opus-4-8", "claude-sonnet-5-5", "claude-haiku-5-5"])
        || model.starts_with("claude-fable-")
        || model.starts_with("claude-mythos-")
}

/// Whether `model` takes a per-message effort (Claude Fable 5 and Opus 4.8
/// don't).
pub fn supports_effort(model: &str) -> bool {
    one_of(model, &["claude-opus-5-5", "claude-opus-5", "claude-sonnet-5-5", "claude-haiku-5-5", "claude-fable-5-2", "claude-mythos-5-2", "claude-fable-5-1", "claude-mythos-5-1"])
}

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
    /// summary acted) renews it, and nothing else does. None in a state
    /// from an older Oak: the cut it is on now is taken as it.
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
}

fn is_zero(n: &u64) -> bool {
    *n == 0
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

fn hash(v: &Value) -> String {
    let d = Sha256::digest(v.to_string().as_bytes());
    d[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether a system message at `at` is in the view after summary cut `cut`.
fn in_view(at: usize, cut: usize) -> bool {
    cut == 0 || at > cut
}

/// What a request is built with, and how.
pub struct Setup {
    pub mode: Mode,
    /// The transcript's length, and the summary cut the request is built on
    /// (another one than the pin's renews it).
    pub n: usize,
    pub cut: usize,
    /// The transcript ends with a user turn (where a message may go).
    pub add: bool,
    /// The effort can change per message (else it isn't held).
    pub effort_per_message: bool,
    /// What the request would go with without the pin: every kit loaded.
    pub now: Pin,
    /// What a renewal holds: `now` with only the kits whose LOAD the view
    /// doesn't show (a summary covers it, or there is none), and their
    /// tools.
    pub base: Pin,
    /// Where the tools of the kits loaded in view join (`loads`).
    pub joins: Vec<Join>,
    /// About how many tokens the notes take now (`agent::notes_tokens`), for
    /// what a new limit says.
    pub notes: u64,
}

/// A kit's tool that joins the conversation after the kit's LOAD.
#[derive(Clone, Debug, PartialEq)]
pub struct Join {
    pub tool: String,
    pub kit: String,
    /// The transcript index after the LOAD's result.
    pub at: usize,
    /// The result said to call the tool through LOAD (where tools can't be
    /// added).
    pub through: bool,
}

/// A kit's first LOAD in a transcript.
#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub kit: String,
    /// The message with the call.
    pub call: usize,
    /// The message after the one with its result.
    pub join: usize,
    /// Its result said to call the kit's tool through LOAD.
    pub through: bool,
}

/// What a LOAD's result says where the kit's tool can't join the list.
pub const THROUGH_LOAD: &str = "call it through LOAD";

/// The kit a LOAD call loads (not one calling a kit's tool through it):
/// Oak's kits in upper case, an MCP server's as `mcp::kit_id` names it.
fn loads_kit(b: &Value) -> Option<String> {
    (b["type"] == "tool_call" && b["name"] == "LOAD" && b["input"].get("input").is_none_or(Value::is_null))
        .then(|| crate::mcp::kit_named(b["input"]["name"].as_str().unwrap_or("")))
        .filter(|k| !k.is_empty())
}

/// The kit an UNLOAD call unloads.
fn unloads_kit(b: &Value) -> Option<String> {
    (b["type"] == "tool_call" && b["name"] == "UNLOAD")
        .then(|| crate::mcp::kit_named(b["input"]["name"].as_str().unwrap_or("")))
        .filter(|k| !k.is_empty())
}

/// Each kit's first LOAD in `messages` that worked, in order (an UNLOAD
/// that worked starts the kit over: the next LOAD is its first again).
#[cfg(test)]
pub fn loads(messages: &[Value]) -> Vec<Load> {
    let mut f = Loads::default();
    f.add(0, messages);
    f.out
}

/// `loads` of a conversation's messages: those on disk only are read once
/// (in parts) and what they hold kept, until what is held starts
/// elsewhere (`Messages::loads_memo`).
pub fn loads_of(messages: &crate::store::Messages) -> Vec<Load> {
    let base = messages.base();
    let mut f = {
        let mut memo = messages.loads_memo.lock().unwrap_or_else(|e| e.into_inner());
        match memo.as_ref().filter(|(at, _)| *at == base) {
            Some((_, f)) => f.clone(),
            None => {
                let mut f = Loads::default();
                messages.each_on_disk(base, |k, part| f.add(k, part));
                *memo = Some((base, f.clone()));
                f
            }
        }
    };
    f.add(base, &messages[base..]);
    f.out
}

/// `loads`, worked out a part at a time.
#[derive(Clone, Default)]
pub struct Loads {
    out: Vec<Load>,
    /// The LOAD calls without a result yet: id, kit, message.
    open: Vec<(Value, String, usize)>,
    /// The UNLOAD calls without a result yet: id, kit.
    unloading: Vec<(Value, String)>,
}

impl Loads {
    /// Goes on with `messages`, the first of which is message `from`.
    fn add(&mut self, from: usize, messages: &[Value]) {
        for (k, m) in messages.iter().enumerate() {
            let k = from + k;
            for b in m["content"].as_array().into_iter().flatten() {
                if let Some(kit) = loads_kit(b) {
                    self.open.push((b["id"].clone(), kit, k));
                } else if let Some(kit) = unloads_kit(b) {
                    self.unloading.push((b["id"].clone(), kit));
                } else if b["type"] == "tool_result"
                    && let Some(i) = self.unloading.iter().position(|(id, _)| *id == b["call_id"])
                {
                    let (_, kit) = self.unloading.swap_remove(i);
                    if b["is_error"] != true {
                        self.out.retain(|l| l.kit != kit);
                    }
                } else if b["type"] == "tool_result"
                    && let Some(i) = self.open.iter().position(|(id, ..)| *id == b["call_id"])
                {
                    let (_, kit, call) = self.open.swap_remove(i);
                    if b["is_error"] != true && !self.out.iter().any(|l| l.kit == kit) {
                        let through = b["content"].as_str().is_some_and(|t| t.contains(THROUGH_LOAD));
                        self.out.push(Load { kit, call, join: k + 1, through });
                    }
                }
            }
        }
    }
}

impl State {
    /// Holds what requests go with from now on (at the first request, or a
    /// summary on cut `cut`), which says all the system messages said: they
    /// go. The system prompt is rendered for it by the request (`system`).
    pub fn renew(&mut self, n: usize, cut: usize, now: &Pin) {
        self.pin = Some(Pin { system: String::new(), ..now.clone() });
        self.sys.clear();
        self.folded = n;
        self.cut = Some(cut);
    }

    /// The system prompt the pin holds, rendered by `render` from what it
    /// holds the first time (after a renewal, or for a pin an older Oak
    /// kept, rendered as that Oak did), then kept as it is.
    pub fn system(&mut self, render: impl FnOnce(&Pin) -> String) -> String {
        let Some(p) = self.pin.as_mut() else { return render(&Pin::default()) };
        if p.system.is_empty() {
            p.system = render(p);
        }
        p.system.clone()
    }

    /// After a renewal: the tools of the kits loaded in view, back after
    /// their LOADs, where they joined (`Join`). Where tools can't be added,
    /// a tool whose LOAD said it was in the list (the conversation moved
    /// from a model that takes them) is told in text, to be called through
    /// LOAD.
    fn rejoin(&mut self, s: &Setup) {
        for j in &s.joins {
            let Some(t) = s.now.tools.iter().find(|t| t["name"] == j.tool.as_str()) else { continue };
            let msg = SysMsg { at: j.at, kind: format!("tool:{}", j.tool), key: hash(t), ..Default::default() };
            if s.mode.inline_tools() {
                self.sys.push(SysMsg { tools: vec![t.clone()], ..msg });
            } else if !j.through {
                let text = format!("The {} tool isn't in your tool list here: {THROUGH_LOAD}, with name={} and the tool's input in `input`. It is:\n{t}", j.tool, j.kit);
                self.sys.push(SysMsg { text, ..msg });
            }
        }
        self.sys.sort_by_key(|m| m.at);
    }

    /// The transcript was cut back to `messages` (a revert): kits whose
    /// LOAD went are unloaded, kits whose UNLOAD went are loaded again, and
    /// what was told after the cut goes; what stays is sent as it was. (A
    /// pin holds a kit whose LOAD went only if the revert went back past the
    /// summary that covered the LOAD: that summary goes, and its cut with
    /// it, which renews the pin.)
    pub fn reverted(&mut self, messages: &crate::store::Messages) {
        let n = messages.len();
        let loads = loads_of(messages);
        self.kits.retain(|k| loads.iter().any(|l| &l.kit == k));
        // (SWARM isn't: a fork leaves it out on purpose.)
        for l in loads.iter().filter(|l| l.kit != "SWARM") {
            if !self.kits.contains(&l.kit) {
                self.kits.push(l.kit.clone());
            }
        }
        self.sys.retain(|m| m.at <= n);
        self.folded = self.folded.min(n);
    }

    /// What the model was last told of `kind` in the view after `cut`.
    fn said(&self, kind: &str, cut: usize) -> Option<&str> {
        self.sys.iter().rev().find(|s| s.kind == kind && in_view(s.at, cut)).map(|s| s.key.as_str())
    }

    /// For a request: what it goes with (the pin, renewed first when a
    /// summary acted or the user changed Allowed tools), with system messages
    /// added for what changed since (before transcript message `n`, after
    /// the user turn that ends it).
    pub fn prepare(&mut self, s: Setup) -> Pin {
        // A state from an older Oak: the cut it is on is its own.
        if self.pin.is_some() && self.cut.is_none() {
            self.cut = Some(s.cut);
        }
        // A summary acted (its cut moved, or covers a kit's LOAD).
        let summary = self.cut != Some(s.cut) || self.pin.as_ref().is_some_and(|p| s.base.kits.iter().any(|k| !p.kits.contains(k)));
        let tool_settings_changed = self.pin.as_ref().is_some_and(|p| {
            match (&p.tool_policy, &s.now.tool_policy) {
                (Some(old), Some(now)) => old != now,
                (None, Some(now)) => !now.is_empty() || p.tools.iter().any(|t| {
                    // Restore TASK wait (Linux) / refresh legacy TASK pins.
                    t["name"] == "REPL" || (!crate::tools::LEAN && t["name"] == "TASK" && !t["input_schema"]["properties"]["action"]["enum"]
                        .as_array().is_some_and(|a| a.contains(&json!("wait"))))
                }),
                (_, None) => false,
            }
        });
        // A local model's pin from an older Oak, which gave it the basic tools
        // only: without LOAD it could reach no kit until a summary.
        let gained_load = crate::local::serves(&s.now.model) && {
            let loads = |tools: &[Value]| tools.iter().any(|t| t["name"] == "LOAD");
            loads(&s.base.tools) && self.pin.as_ref().is_some_and(|p| !p.tools.is_empty() && !loads(&p.tools))
        };
        if self.pin.is_none() || summary || tool_settings_changed || gained_load {
            self.renew(s.n, s.cut, &s.base);
            self.rejoin(&s);
        }
        // What a pin from an older Oak didn't hold: what it held without
        // knowing (the folder, the tools and model as they are now, as an
        // older Oak sent them).
        if let Some(p) = self.pin.as_mut() {
            if p.folder.is_empty() {
                p.folder = s.now.folder.clone();
            }
            if p.tools.is_empty() && p.tool_policy.is_none() {
                p.tools = s.base.tools.clone();
            }
            if p.tool_policy.is_none() {
                p.tool_policy = s.now.tool_policy.clone();
            }
            if p.model.is_empty() {
                p.model = s.now.model.clone();
            }
            // (A system prompt not rendered yet names the limit it is
            // rendered with; one an older Oak rendered names none, so the
            // model is told it below.)
            if p.notes_limit == 0 && p.system.is_empty() {
                p.notes_limit = s.now.notes_limit;
            }
        }
        let pin = self.pin.clone().unwrap_or_default();
        let (now, cut) = (&s.now, s.cut);
        let mut new = vec![];
        let msg = |kind: String, key: String| SysMsg { at: s.n, kind, key, ..Default::default() };
        if self.said("date", cut).unwrap_or(&pin.day) != now.day {
            new.push(SysMsg { text: format!("Today's date is now {}.", now.day), ..msg("date".into(), now.day.clone()) });
        }
        // Another model isn't told it was switched to: it reads the
        // conversation as its own, under the system prompt as sent (which
        // names the model it was rendered for, until a summary renews it).
        // What a switch changes that the model needs (tools it can't call
        // here, a kit's tool through LOAD) is told below as any change is.
        // ("model" messages an older Oak sent stay where they were.)
        // The "Notes limit" setting changed (none for a session without notes).
        let limit = now.notes_limit.to_string();
        let told = self.said("notes_limit", cut).map(str::to_string).unwrap_or_else(|| pin.notes_limit.to_string());
        if now.notes_limit != 0 && told != limit {
            let n = crate::agent::with_commas(now.notes_limit);
            let mut text = match told.parse::<u64>().unwrap_or(0) {
                0 => format!(
                    "Your notes are now limited to about {n} tokens in all: Oak refuses a new note, or an update that makes a note longer, \
                     that would take them past it."
                ),
                was => format!("The limit on your notes is now about {n} tokens in all (it was {}).", crate::agent::with_commas(was)),
            };
            if s.notes > now.notes_limit && crate::agent::notes_alert_on() {
                text += &format!(
                    " They take about {} now, over it: shorten or delete notes (NOTE action=update with less text, or action=delete) \
                     before adding one or making one longer.",
                    s.notes
                );
            }
            new.push(SysMsg { text, ..msg("notes_limit".into(), limit) });
        }
        for t in &now.tools {
            let name = t["name"].as_str().unwrap_or("");
            let (kind, key) = (format!("tool:{name}"), hash(t));
            let held = pin.tools.iter().find(|p| p["name"] == name);
            let said = self.said(&kind, cut).map(str::to_string).or_else(|| held.map(hash));
            if said.as_deref() == Some(key.as_str()) {
                continue;
            }
            let changed = match name {
                "AGENT" => "The AGENT tool changed: the models and computers it can start agents on are now those in its new definition.".to_string(),
                _ => format!("The {name} tool changed: its new definition replaces the one before."),
            };
            match (s.mode.inline_tools(), held) {
                (true, None) => new.push(SysMsg { tools: vec![t.clone()], ..msg(kind, key) }),
                (true, Some(_)) => new.push(SysMsg { tools: vec![t.clone()], text: changed, ..msg(kind, key) }),
                (false, Some(_)) => new.push(SysMsg { text: format!("{changed} It is now:\n{t}"), ..msg(kind, key) }),
                // A kit's tool is reached through LOAD (its result says so);
                // another (a plugin's model, with fewer tools, came first)
                // joins the list with the next summary.
                (false, None) => {}
            }
        }
        let held_effort = if s.effort_per_message { pin.effort.clone() } else { now.effort.clone() };
        if s.mode == Mode::Claude && s.effort_per_message
            && let Some(e) = &now.effort
            && self.said("effort", cut).or(held_effort.as_deref()) != Some(e.as_str())
        {
            new.push(SysMsg { effort: Some(e.clone()), ..msg("effort".into(), e.clone()) });
        }
        if s.add {
            self.sys.extend(new);
        }
        Pin { effort: held_effort, ..pin }
    }

    /// `view` (the messages a request sends: the transcript's `n` messages
    /// from summary cut `cut` on, after the summary and its acknowledgement
    /// when there is one) with the system messages in their places, as
    /// `mode` sends them.
    pub fn inject(&self, mode: Mode, view: Vec<Value>, cut: usize, n: usize) -> Vec<Value> {
        let mut at: Vec<usize> = self.sys.iter().filter(|s| in_view(s.at, cut) && s.at <= n).map(|s| s.at).collect();
        at.dedup();
        if at.is_empty() {
            return view;
        }
        // Where transcript message `k` is in the view.
        let offset = view.len().saturating_sub(n.saturating_sub(cut));
        let pos = |k: usize| offset + k.saturating_sub(cut);
        let mut out = view;
        // From the last, so the earlier places stay where they are.
        for &k in at.iter().rev() {
            let group: Vec<&SysMsg> = self.sys.iter().filter(|s| s.at == k && in_view(s.at, cut)).filter(|s| !s.text.is_empty() || !s.tools.is_empty() || s.effort.is_some()).collect();
            if group.is_empty() {
                continue;
            }
            let text: Vec<&str> = group.iter().map(|s| s.text.as_str()).filter(|t| !t.is_empty()).collect();
            let mut i = pos(k).min(out.len());
            if mode == Mode::Generic {
                // A text block at the end of the user turn before; the tools
                // a message told where they could be added, in text.
                let listed = |name: &str| self.pin.as_ref().is_some_and(|p| p.tools.iter().any(|t| t["name"] == name));
                let mut lines: Vec<String> = group.iter().flat_map(|s| &s.tools).map(|t| tool_text(t, listed(t["name"].as_str().unwrap_or("")))).collect();
                lines.extend(text.iter().map(|t| t.to_string()));
                remind(&mut out, i, &lines);
                continue;
            }
            let mut content: Vec<Value> = group.iter().flat_map(|s| &s.tools).map(|t| json!({"type": "tool_definition", "definition": t})).collect();
            content.extend(text.iter().map(|t| json!({"type": "text", "text": t})));
            let mut m = json!({"role": "system", "content": content});
            if let Some(e) = group.iter().rev().find_map(|s| s.effort.as_ref()) {
                m["effort"] = json!(e);
            }
            // Claude: a message with content must come right before a reply
            // (or end the request).
            if mode == Mode::Claude && !m["content"].as_array().is_some_and(Vec::is_empty) {
                while i < out.len() && out[i]["role"] != "assistant" {
                    i += 1;
                }
            }
            out.insert(i, m);
        }
        out
    }

    /// Folds, in `view` (as for `inject`), what the transcript before the
    /// last renewal says twice: a NOTE call's text (the session memory has
    /// the notes), the result of a LOAD whose kit the pin holds (only a
    /// pin an older Oak renewed holds a kit whose LOAD is in view), and the
    /// instructions of a LOAD an UNLOAD before the renewal took back.
    pub fn fold(&self, view: &mut [Value], cut: usize, n: usize) {
        if self.folded <= cut {
            return;
        }
        let offset = view.len().saturating_sub(n.saturating_sub(cut));
        let end = (offset + self.folded - cut).min(view.len());
        let mut loads: Vec<(Value, String)> = vec![];
        let held = self.pin.as_ref().map(|p| p.kits.as_slice()).unwrap_or_default();
        // The LOADs a later UNLOAD (before the renewal too, so this is
        // decided once, at the renewal) took back: their instructions go.
        let mut gone: Vec<(Value, String)> = vec![];
        {
            // LOAD calls whose result worked, UNLOAD and LOAD calls waiting
            // for theirs: (id, kit).
            let mut done: Vec<(Value, String)> = vec![];
            let mut unloading: Vec<(Value, String)> = vec![];
            let mut pending: Vec<(Value, String)> = vec![];
            for m in &view[offset..end] {
                for b in m["content"].as_array().into_iter().flatten() {
                    if let Some(kit) = loads_kit(b) {
                        pending.push((b["id"].clone(), kit));
                    } else if let Some(kit) = unloads_kit(b) {
                        unloading.push((b["id"].clone(), kit));
                    } else if b["type"] == "tool_result" && b["is_error"] != true {
                        if let Some(i) = pending.iter().position(|(id, _)| *id == b["call_id"]) {
                            done.push(pending.swap_remove(i));
                        } else if let Some(i) = unloading.iter().position(|(id, _)| *id == b["call_id"]) {
                            let (_, kit) = unloading.swap_remove(i);
                            gone.extend(done.extract_if(.., |(_, k)| *k == kit));
                        }
                    }
                }
            }
        }
        for m in &mut view[offset..end] {
            let Some(content) = m["content"].as_array_mut() else { continue };
            for b in content {
                match b["type"].as_str() {
                    Some("tool_call") => {
                        if let Some(kit) = loads_kit(b).filter(|k| held.contains(k)) {
                            loads.push((b["id"].clone(), kit));
                        }
                    }
                    Some("tool_result") if b["is_error"] != true => {
                        if let Some((_, kit)) = gone.iter().find(|(id, _)| *id == b["call_id"]) {
                            b["content"] = json!(format!("Loaded {kit} (unloaded later with UNLOAD)."));
                        } else if let Some((_, kit)) = loads.iter().find(|(id, _)| *id == b["call_id"]) {
                            b["content"] = json!(format!("Loaded {kit}: it is in your tools and system prompt now."));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}



#[cfg(test)]
mod tests {
    use super::*;

    fn tools(models: &[&str]) -> Vec<Value> {
        vec![json!({"name": "READ"}), json!({"name": "AGENT", "input_schema": {"properties": {"model": {"enum": models}}}})]
    }

    fn now(day: &str, effort: &str, tools: Vec<Value>) -> Pin {
        Pin { day: day.into(), kits: vec![], effort: Some(effort.into()), tools, folder: "F".into(), model: "M".into(), system: String::new(), notes_limit: 0, ..Default::default() }
    }

    fn setup(mode: Mode, n: usize, now: Pin) -> Setup {
        Setup { mode, n, cut: 0, add: true, effort_per_message: true, base: now.clone(), now, joins: vec![], notes: 0 }
    }


    /// Nothing changed: no messages, the tools as built.
    #[test]
    fn unchanged_prefix_adds_nothing() {
        let mut s = State::default();
        let p = s.prepare(setup(Mode::Claude, 1, now("2026-11-06", "high", tools(&["a"]))));
        assert_eq!((p.day.as_str(), p.tools.clone()), ("2026-11-06", tools(&["a"])));
        s.prepare(setup(Mode::Claude, 3, now("2026-11-06", "high", tools(&["a"]))));
        assert!(s.sys.is_empty());
    }

    /// A new day, another model list, another effort and a loaded kit: the
    /// prompt, tools and effort stay as the cache has them, and one message
    /// tells each change, once.
    #[test]
    fn changes_become_system_messages() {
        let mut s = State::default();
        s.prepare(setup(Mode::Claude, 1, now("2026-11-06", "high", tools(&["a"]))));
        let mut t = tools(&["a", "b"]);
        t.push(json!({"name": "BROWSER"}));
        let p = s.prepare(setup(Mode::Claude, 7, now("2026-11-07", "low", t.clone())));
        assert_eq!((p.day.as_str(), p.effort.as_deref(), p.tools.clone()), ("2026-11-06", Some("high"), tools(&["a"])));
        let kinds: Vec<&str> = s.sys.iter().map(|m| m.kind.as_str()).collect();
        assert_eq!(kinds, ["date", "tool:AGENT", "tool:BROWSER", "effort"]);
        assert!(s.sys.iter().all(|m| m.at == 7));
        assert_eq!(s.sys[1].tools, vec![t[1].clone()]);
        assert!(s.sys[2].text.is_empty(), "a loaded kit's result says what it is");
        s.prepare(setup(Mode::Claude, 9, now("2026-11-07", "low", t.clone())));
        assert_eq!(s.sys.len(), 4, "told once");
        // Back to the first list and effort: told again.
        s.prepare(setup(Mode::Claude, 11, now("2026-11-07", "high", tools(&["a"]))));
        assert_eq!(s.sys.len(), 6);
        // Another model: not told (a switch is seamless), the prompt still
        // naming the first.
        let other = Pin { model: "N".into(), ..now("2026-11-07", "high", tools(&["a"])) };
        let p = s.prepare(setup(Mode::Claude, 13, other.clone()));
        assert_eq!((p.model.as_str(), s.sys.len()), ("M", 6));
        assert!(s.sys.iter().all(|m| m.kind != "model" && !m.text.contains("model is now")));
        s.prepare(setup(Mode::Claude, 15, other));
        assert_eq!(s.sys.len(), 6);
        // Renewed only by a summary: everything as built, the messages gone.
        let p = s.prepare(Setup { cut: 10, ..setup(Mode::Claude, 17, now("2026-11-08", "high", t.clone())) });
        assert_eq!((p.day.as_str(), p.tools.clone(), s.sys.len(), s.folded, s.cut), ("2026-11-08", t, 0, 17, Some(10)));
    }


    /// The system prompt is rendered once per renewal, and kept as it was
    /// whatever the prompt would say now.
    #[test]
    fn the_system_prompt_is_kept_as_sent() {
        let mut s = State::default();
        s.prepare(setup(Mode::Claude, 1, now("2026-11-06", "high", tools(&["a"]))));
        assert_eq!(s.system(|p| format!("prompt on {} for {}", p.day, p.model)), "prompt on 2026-11-06 for M");
        s.prepare(setup(Mode::Claude, 3, Pin { model: "N".into(), ..now("2026-11-09", "low", tools(&["b"])) }));
        assert_eq!(s.system(|_| "another prompt".into()), "prompt on 2026-11-06 for M");
        // A summary renews it.
        s.prepare(Setup { cut: 2, ..setup(Mode::Claude, 5, now("2026-11-09", "low", tools(&["b"]))) });
        assert_eq!(s.system(|_| "another prompt".into()), "another prompt");
        // Saved and loaded: the same.
        let mut back: State = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.system(|_| "newer Oak".into()), "another prompt");
    }


    fn m(r: &str, t: &str) -> Value {
        json!({"role": r, "content": [{"type": "text", "text": t}]})
    }

    fn sys(at: usize, t: &str) -> SysMsg {
        SysMsg { at, kind: "date".into(), key: t.into(), text: t.into(), ..Default::default() }
    }

    fn texts(v: &[Value]) -> Vec<String> {
        v.iter().map(|x| x["content"].as_array().unwrap().iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("+")).collect()
    }

    /// Each message goes before the transcript message it came before; a
    /// summary leaves out those it covers.
    #[test]
    fn inject_places_messages() {
        let s = State { sys: vec![sys(1, "d1"), sys(3, "d3")], ..Default::default() };
        let out = s.inject(Mode::Claude, vec![m("user", "q0"), m("assistant", "a1"), m("user", "q2")], 0, 3);
        assert_eq!(texts(&out), ["q0", "d1", "a1", "q2", "d3"]);
        assert_eq!(out[1]["role"], "system");
        // Summary at cut 4 of a 6-message transcript: [summary, ack, t4, t5].
        let s = State { sys: vec![sys(3, "d3"), sys(5, "x5")], ..Default::default() };
        let out = s.inject(Mode::Codex, vec![m("user", "S"), m("assistant", "ack"), m("user", "t4"), m("assistant", "t5")], 4, 6);
        assert_eq!(texts(&out), ["S", "ack", "t4", "x5", "t5"]);
    }


    /// A revert unloads the kits whose LOADs it took and drops what was
    /// told after its point; the pin stays (only a summary renews it).
    #[test]
    fn a_revert_unloads_kits_and_drops_later_messages() {
        let call = json!({"role": "assistant", "content": [{"type": "tool_call", "id": "a", "name": "LOAD", "input": {"name": "AGENT"}}]});
        let result = json!({"role": "user", "content": [{"type": "tool_result", "call_id": "a", "content": "Loaded AGENT."}]});
        let mut s = State {
            kits: vec!["AGENT".into(), "BROWSER".into()],
            sys: vec![SysMsg { at: 3, ..Default::default() }, SysMsg { at: 7, ..Default::default() }],
            folded: 7,
            pin: Some(Pin { kits: vec!["BROWSER".into()], ..Default::default() }),
            cut: Some(0),
        };
        s.reverted(&vec![m("user", "go"), call, result].into());
        assert_eq!(s.kits, ["AGENT"]);
        assert_eq!(s.sys.len(), 1);
        assert_eq!(s.folded, 3);
        assert!(s.pin.is_some());
    }


    /// Where the API refuses system messages, what they said goes as the
    /// text `Mode::Generic` sends, byte for byte, so the session's later
    /// requests (in that mode) send the same.
    #[test]
    fn a_plain_body_says_what_its_system_messages_said() {
        crate::init_test_providers_host();
        let browser = json!({"name": "BROWSER", "input_schema": {}});
        let state = State {
            pin: Some(Pin { tools: vec![json!({"name": "READ"})], ..Default::default() }),
            sys: vec![sys(1, "Today's date is now d."), SysMsg { at: 3, kind: "tool:BROWSER".into(), key: "k".into(), tools: vec![browser.clone()], ..Default::default() }],
            ..Default::default()
        };
        let view = vec![m("user", "q0"), m("assistant", "a1"), m("user", "q2"), m("assistant", "a3")];
        let generic = state.inject(Mode::Generic, view.clone(), 0, 4);
        let claude = state.inject(Mode::Claude, view, 0, 4);
        let wire = |v: &[Value]| json!({"tools": [{"name": "READ"}], "messages": crate::wire_anthropic::messages(v, "anthropic", true)});
        assert_eq!(plain_body(wire(&claude)), wire(&generic));
        let told = generic[2]["content"][1]["text"].as_str().unwrap();
        assert!(told.starts_with("<system-reminder>\nThe BROWSER tool isn't in your tool list here: call it through LOAD"), "{told}");
    }
}
