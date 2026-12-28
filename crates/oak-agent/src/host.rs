//! Host hooks decoupling `oak-agent` from the upper `oak` UI/plugin crate.

use eframe::egui;
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone)]
pub struct ScheduleMe {
    pub id: String,
    pub folder: String,
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub beats: Vec<crate::store::Heartbeat>,
    pub sub: bool,
    pub runs: bool,
}

impl ScheduleMe {
    pub fn of(c: &crate::store::Conversation) -> Self {
        Self {
            id: c.id.clone(),
            folder: c.folder.display().to_string(),
            provider: c.provider().id().to_string(),
            model: c.model.clone(),
            effort: c.effort.clone(),
            beats: c.heartbeats.clone(),
            sub: c.parent.is_some(),
            runs: !c.chat && c.tool_policy.allows("EXECUTE"),
        }
    }
}

pub struct Host {
    pub plugins_context: fn() -> Option<egui::Context>,
    pub plugins_shared: fn(&str) -> Option<Value>,
    pub plugin_rewriter: fn() -> Option<&'static dyn crate::rewrites::Rewriting>,
    pub remote_center: fn() -> Option<(String, String)>,
    pub overseer_kit_definitions: fn() -> Vec<Value>,
    pub overseer_kit_ask: fn(&egui::Context, &str, &Value) -> Result<String, String>,
    pub schedule_memory_lines: fn(&crate::store::Conversation) -> Vec<String>,
    pub schedule_tool_run: fn(&ScheduleMe, &str, &Value, i64) -> Result<String, String>,
    pub transcript_shown: fn(&Value) -> String,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub fn register(host: Host) {
    let _ = HOST.set(host);
}

pub fn plugins_context() -> Option<egui::Context> {
    HOST.get().and_then(|h| (h.plugins_context)())
}

pub fn plugins_shared(name: &str) -> Option<Value> {
    HOST.get().and_then(|h| (h.plugins_shared)(name))
}

pub fn plugin_rewriter() -> Option<&'static dyn crate::rewrites::Rewriting> {
    HOST.get().and_then(|h| (h.plugin_rewriter)())
}

pub fn remote_center() -> Option<(String, String)> {
    HOST.get().and_then(|h| (h.remote_center)())
}

pub fn overseer_kit_definitions() -> Vec<Value> {
    HOST.get().map_or_else(Vec::new, |h| (h.overseer_kit_definitions)())
}

pub fn overseer_kit_ask(ctx: &egui::Context, name: &str, input: &Value) -> Result<String, String> {
    match HOST.get() {
        Some(h) => (h.overseer_kit_ask)(ctx, name, input),
        None => Err("OAK kit is unavailable.".into()),
    }
}

pub fn schedule_memory_lines(c: &crate::store::Conversation) -> Vec<String> {
    HOST.get().map_or_else(Vec::new, |h| (h.schedule_memory_lines)(c))
}

pub fn schedule_tool_run(me: &ScheduleMe, name: &str, input: &Value, now: i64) -> Result<String, String> {
    match HOST.get() {
        Some(h) => (h.schedule_tool_run)(me, name, input, now),
        None => Err("TIME tool is unavailable.".into()),
    }
}

pub fn transcript_shown(b: &Value) -> String {
    if let Some(h) = HOST.get() {
        return (h.transcript_shown)(b);
    }
    if let Some(n) = b["_oak_shown"].as_str() {
        return n.to_string();
    }
    crate::tools::shown_name(
        &crate::tools::canonical_cow(b["name"].as_str().unwrap_or(""), &b["input"]).0,
    )
}
