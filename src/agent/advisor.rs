//! The private Advisor plugin supplies the settings; Oak owns the session,
//! so an Advisor has the same worker, transcript and tools as a subagent.

use super::*;
use serde::{Deserialize, Serialize};

pub(crate) const KIT: &str = "ADVISOR";
pub(crate) const SEND_TOOL: &str = "ADVISOR_SEND";
pub(crate) const DESCRIPTION: &str = "Send a message to the session's one persistent Advisor. It remembers earlier consultations. It works in the background, receives messages on its next request, and sends its reply as a notification with your next request. Only load or use Advisor when the user explicitly asks for it.";
const DEFAULT_MODEL: &str = "antigravity/gemini-4-neon";
const NUDGE: &str = "You haven't consulted Advisor in a while. Please send it a focused question if it can help with the current work.";
const NATIVE_SEND: &str = "Use send_message with Recipient=Advisor and your question in Message.";
const OAK_SEND: &str = "Use ADVISOR_SEND with a message. If it isn't in your tool list, use LOAD with name=ADVISOR and input={\"message\":\"your question\"}.";
const NOT_LOADED: &str = "Advisor isn't loaded in this session. Load it with LOAD name=ADVISOR when the user asks.";

#[derive(Deserialize)]
struct Config {
    model: String,
    provider_id: String,
    effort: String,
    nudge_minutes: u32,
}

fn config() -> Option<Config> {
    serde_json::from_value(crate::plugins::shared("advisor.config")?).ok()
}

pub(crate) fn installed() -> bool {
    config().is_some()
}

pub(crate) fn eligible(c: &Conversation) -> bool {
    c.parent.is_none() && !c.chat && !crate::local::basic_tools(&c.model) && c.tool_policy.allows(SEND_TOOL) && c.tool_policy.kit(KIT)
}

fn kit_loaded(c: &Conversation) -> bool {
    c.prefix.kits.iter().any(|k| k == KIT)
}

pub(crate) fn loaded(c: &Conversation) -> bool {
    installed() && eligible(c) && kit_loaded(c)
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct State {
    pub(crate) child: Option<u64>,
    pub(crate) nudges: bool,
    last_activity: i64,
}

impl State {
    pub(crate) fn is_empty(&self) -> bool {
        self.child.is_none() && !self.nudges
    }

    fn nudge_due(&self, now: i64, minutes: u32) -> bool {
        self.nudges && now.saturating_sub(self.last_activity) >= i64::from(minutes) * 60_000
    }
}

pub(crate) fn set_nudges(c: &mut Conversation, on: bool) {
    if loaded(c) {
        c.advisor.nudges = on;
        c.advisor.last_activity = api::now_ms();
        c.save();
    }
}

/// Only joins an existing request. An idle session isn't woken (or billed)
/// just to remind it, and missed intervals don't pile up.
pub(super) fn notice(c: &mut Conversation, now: i64) -> Option<String> {
    if !loaded(c) { return None; }
    let config = config()?;
    if !c.advisor.nudge_due(now, config.nudge_minutes.clamp(1, 30)) { return None; }
    let native = agy::on(c);
    let how = if native { NATIVE_SEND } else if c.code_mode {
        "Use await ADVISOR_SEND({message: ...}) inside REPL."
    } else { OAK_SEND };
    c.advisor.last_activity = now;
    c.save();
    let body = format!("{NUDGE} {how}");
    Some(if native { crate::antigravity::agy::system_message(&body) } else { agent_message("Oak", false, &body) })
}

pub(super) fn load_tool(w: &Worker, input: &Value) -> Result<String, String> {
    if !installed() { return Err("The Advisor plugin isn't running. Turn it on in Home → Plugins.".into()); }
    {
        let mut c = w.conv.lock().unwrap();
        if !eligible(&c) { return Err("Advisor isn't available in this conversation.".into()); }
        if !kit_loaded(&c) {
            c.prefix.kits.push(KIT.into());
            c.advisor.last_activity = api::now_ms();
            c.save();
        }
    }
    if let Some(i) = input.get("input").filter(|v| !v.is_null()) {
        return w.advisor_send(i["message"].as_str().unwrap_or(""));
    }
    Ok(format!("Advisor is loaded. {DESCRIPTION} {OAK_SEND}"))
}

pub(super) fn unload(w: &Worker) -> Result<String, String> {
    let mut c = w.conv.lock().unwrap();
    if !kit_loaded(&c) { return Err("Advisor isn't loaded.".into()); }
    c.prefix.kits.retain(|k| k != KIT);
    c.save();
    Ok("Unloaded the Advisor kit. Its session and history are kept. Load it again with LOAD name=ADVISOR when the user asks for Advisor.".into())
}

/// The reply format is determined by the receiver, not the sender. This
/// bridges the two harnesses without adding tools to agy's request schema.
pub(super) fn reply(parent: &Session, from: &str, final_reply: bool, text: &str) {
    let native = agy::on(&parent.conv.lock().unwrap());
    let text = if native {
        crate::antigravity::agy::message(api::now_ms(), from, false, &format!("Advisor{}: {text}", if final_reply { " replied" } else { "" }))
    } else {
        agent_message("Advisor", final_reply, text)
    };
    parent.deliver(text);
}

fn child_of(c: &Conversation, id: u64, model: String, effort: String, provider: api::Provider) -> Conversation {
    use crate::antigravity::agy::{Role, State as AgyState, SubKind};
    Conversation {
        id: format!("{}-agent{id}", c.id),
        title: "Advisor".into(),
        titled: true,
        folder: c.folder.clone(),
        provider: Some(provider),
        model,
        effort,
        role: c.role.clone(),
        custom_prompt: c.custom_prompt.clone(),
        freebuff_native_tools: c.freebuff_native_tools,
        tool_policy: c.tool_policy.clone(),
        last_message_at: api::now_ms(),
        rolling: rolling::State { off: c.rolling.off, ..Default::default() },
        parent: Some(c.id.clone()),
        agent_id: id,
        is_advisor: true,
        // Native Gemini runs a normal `self` subagent, even when its
        // parent is on Oak's harness. No Oak tools or system prompt leak in.
        agy: AgyState { role: Role::Subagent { parent: agy::conv_id(c), kind: SubKind::Same }, ..Default::default() },
        ..Default::default()
    }
}

impl Worker {
    pub(super) fn advisor_send(&self, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() { return Err("The message is empty.".into()); }
        let cfg = config().ok_or("The Advisor plugin isn't running.")?;
        // Parallel sends from one reply must see the same worker and queue
        // messages on it in the order in which we accept them.
        static SEND: Mutex<()> = Mutex::new(());
        let _send = SEND.lock().unwrap();
        let mut c = self.conv.lock().unwrap();
        if !loaded(&c) { return Err(NOT_LOADED.into()); }
        let model = cfg.model;
        let provider = api::Provider::from_id(&cfg.provider_id).ok_or("Unknown Advisor model provider.")?;
        if matches!(provider, api::Provider::Local | api::Provider::Plugin) {
            return Err("Choose a model that can run a subagent in Plugins → Advisor.".into());
        }
        if !provider.on() {
            return Err(format!("Advisor is set to {model}. Sign in to {} or choose another model in Plugins → Advisor.", provider.name()));
        }
        if (model != DEFAULT_MODEL || provider != api::Provider::Antigravity)
            && !api::known_models().iter().any(|m| m.id == model && m.provider == provider)
        {
            return Err(format!("Advisor model {model} is unavailable. Choose another model in Plugins → Advisor."));
        }
        let effort = effort_for(&model, &cfg.effort);
        let from = agy::conv_id(&c);
        let prior = c.advisor.child.and_then(|n| c.agents.iter().find(|a| a.id == n)).and_then(|a| find_session(&a.conv));
        let first = prior.is_none();
        let s = if let Some(s) = prior {
            drop(c);
            s.command(Command::Model(provider, model.clone()));
            s.command(Command::Effort(effort.clone()));
            s
        } else {
            // A deleted child doesn't leave a second (stale) row behind.
            if let Some(n) = c.advisor.child { c.agents.retain(|a| a.id != n); }
            c.next_agent_id += 1;
            let id = c.next_agent_id;
            let conv = child_of(&c, id, model.clone(), effort.clone(), provider);
            c.advisor.child = Some(id);
            c.agents.push(store::AgentRef { id, conv: conv.id.clone(), name: "Advisor".into() });
            c.save();
            drop(c);
            conv.save();
            let id = conv.id.clone();
            let s = Session::start(conv, self.ctx.clone());
            SPAWNED.lock().unwrap().push((id, s.clone()));
            s
        };
        let text = if first {
            format!("You are Advisor, a persistent second opinion for the parent session. Investigate as needed and give actionable advice in your reply. Do not change files unless asked.\n\n{text}")
        } else { text.into() };
        // For an Advisor, the native agent-message is provider-neutral
        // history: agy uses it as-is, and other providers read its text.
        s.deliver(crate::antigravity::agy::message(api::now_ms(), &from, false, &text));
        let mut c = self.conv.lock().unwrap();
        c.advisor.last_activity = api::now_ms();
        c.save();
        self.ctx.request_repaint();
        Ok(format!("Sent to the persistent Advisor on {model}. It gets the message on its next request and replies via a notification with yours."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advisor_neon_uses_native_self_agent_wire() {
        use crate::antigravity::{self, agy as harness};
        let parent = Conversation { id: "advisor-parent".into(), model: "claude-opus-5-5".into(), ..Default::default() };
        assert!(!agy::on(&parent));
        let mut child = child_of(&parent, 1, DEFAULT_MODEL.into(), "high".into(), api::Provider::Antigravity);
        let message = harness::message(1_700_000_000_000, &agy::conv_id(&parent), false, "Check the assumptions.");
        child.messages = vec![json!({"role": "user", "content": [oak::text(&message)]})].into();
        let (worker, _session) = super::super::tests::idle_worker("advisor-wire", child);
        let (req, ..) = worker.request_body();
        let ids = req.agy.as_ref().expect("Advisor must go through agy's harness");
        let role = harness::Role::Subagent { parent: agy::conv_id(&parent), kind: harness::SubKind::Same };
        assert_eq!(req.system, harness::system_prompt(&role, Path::new(req.folder.as_deref().unwrap()), &ids.conv));
        assert_eq!(req.tools, harness::declarations(&role));
        let runtime = antigravity::runtime_model(&req.model, req.effort.as_deref().unwrap());
        let body = antigravity::request_body_for(&req, "test-project", &runtime, 0, 1_700_000_000_000);
        let labels = &body["request"]["labels"];
        assert_eq!(body["model"], "gemini-4-neon-high");
        assert_eq!(labels["model_enum"], "MODEL_PLACEHOLDER_M532");
        assert_eq!(labels["subagent_type"], "self");
        assert_eq!(labels["parent_cascade_id"], agy::conv_id(&parent));
        assert_eq!(labels["root_cascade_id"], agy::conv_id(&parent));
        assert_eq!(body["request"]["generationConfig"]["thinkingConfig"], json!({"includeThoughts": true, "thinkingLevel": "HIGH"}));
        assert_eq!(body["request"]["contents"][0]["parts"][0]["text"], message);
    }

    #[test]
    fn advisor_nudge_timer_and_child_survive_reload() {
        let mut state = State::default();
        assert!(!state.nudge_due(600_000, 5));
        state.nudges = true;
        state.last_activity = 10;
        state.child = Some(7);
        assert!(!state.nudge_due(300_009, 5));
        assert!(state.nudge_due(300_010, 5));
        state.last_activity = 300_010;
        let restored: State = serde_json::from_value(json!(state)).unwrap();
        assert_eq!(restored.child, Some(7));
        assert!(restored.nudges);
        assert!(!restored.nudge_due(300_011, 5));
        assert!(restored.nudge_due(600_010, 5));
    }

    #[test]
    fn advisor_load_state_follows_the_kit() {
        let mut c = Conversation { model: "claude-opus-5-5".into(), ..Default::default() };
        assert!(!kit_loaded(&c));
        c.prefix.kits.push(KIT.into());
        assert!(kit_loaded(&c));
        c.prefix.kits.push("WINDOW".into());
        c.prefix.kits.retain(|k| k != KIT);
        assert!(!kit_loaded(&c));
    }
}
