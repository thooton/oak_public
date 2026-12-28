//! Host hooks that decouple `oak-providers` from the upper `oak` crate
//! (plugins, tools, blobs, and active conversation state).

use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// A vault provided by a plugin (`oak_sdk::Vault`).
pub trait VaultHost: Send + Sync {
    fn connected(&self) -> bool;
    fn name(&self) -> String;
    fn takes_new(&self) -> bool;
    fn failed(&self, e: &str) -> bool;
    fn unreachable(&self, e: &str) -> bool;
    fn cannot_keep(&self, e: &str) -> bool;
    fn list(&self, kind: &str) -> Result<Vec<Value>, String>;
    fn add(&self, kind: &str, login: &Value) -> Result<Value, String>;
    fn remove(&self, kind: &str, id: &str) -> Result<(), String>;
    fn token(&self, kind: &str, id: &str, refused: Option<&str>) -> Result<Value, String>;
}

/// A model provider registered by a plugin (`oak_sdk::ModelProvider`).
pub trait PluginProvider: Send + Sync {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn models(&self) -> Vec<Value>;
    fn logo(&self) -> Option<Vec<u8>>;
    fn stream(&self, body: &Value, on_event: &mut dyn FnMut(&str) -> bool) -> Result<(), String>;
}

pub type CanonicalToolFn = fn(&str, &Value) -> Result<(String, Value), String>;

/// Callbacks supplied once by the host application (`oak`).
pub struct Host {
    pub vault: fn() -> Option<Arc<dyn VaultHost>>,
    pub plugin_providers: fn() -> Vec<Arc<dyn PluginProvider>>,
    pub claude_usage_cutoff: fn() -> Option<crate::api::UsageCutoff>,
    pub tool_names: fn() -> Vec<String>,
    pub canonical_tool: CanonicalToolFn,
    pub definitions_as: fn(bool, bool, bool, bool) -> Value,
    pub definitions_with_kits: fn(bool, bool, bool, &[String]) -> Vec<Value>,
    pub kits_for: fn(bool) -> Vec<&'static str>,
    pub read_only_tool: fn(&str, &Value) -> bool,
    pub read_for_quick: fn(&Path, &Value) -> Result<String, String>,
    pub write_tool: fn(&Path, &Value) -> Result<String, String>,
    pub edit_tool: fn(&Path, &Value) -> Result<String, String>,
    pub search_tool: fn(&Value) -> Result<String, String>,
    pub tool_policy_for: fn(&str) -> oak_sys::Policy,
    pub goal_active_for: fn(&str) -> bool,
    pub can_ask_for: fn(&str) -> bool,
    pub blobs_data_of: fn(&Value) -> Option<String>,
    pub blobs_any_file: fn(&[Value]) -> bool,
    pub blobs_inline: fn(&mut [Value]),
    pub toolbin_dir: fn() -> Option<&'static Path>,
}

static HOST: OnceLock<Host> = OnceLock::new();

pub fn register(host: Host) {
    let _ = HOST.set(host);
}

pub fn get() -> Option<&'static Host> {
    HOST.get()
}

pub fn vault() -> Option<Arc<dyn VaultHost>> {
    get().and_then(|h| (h.vault)())
}

pub fn plugin_providers() -> Vec<Arc<dyn PluginProvider>> {
    get().map_or_else(Vec::new, |h| (h.plugin_providers)())
}

pub fn claude_usage_cutoff() -> Option<crate::api::UsageCutoff> {
    get().and_then(|h| (h.claude_usage_cutoff)())
}

pub fn tool_names() -> Vec<String> {
    get().map_or_else(Vec::new, |h| (h.tool_names)())
}

pub fn canonical_tool(name: &str, input: &Value) -> Result<(String, Value), String> {
    match get() {
        Some(h) => (h.canonical_tool)(name, input),
        None => Ok((name.to_string(), input.clone())),
    }
}

pub fn definitions_as(agent: bool, chat: bool, code: bool, basic: bool) -> Value {
    get().map_or_else(|| Value::Array(vec![]), |h| (h.definitions_as)(agent, chat, code, basic))
}

pub fn definitions_with_kits(agent: bool, chat: bool, code: bool, kits: &[String]) -> Vec<Value> {
    get().map_or_else(Vec::new, |h| (h.definitions_with_kits)(agent, chat, code, kits))
}

pub fn kits_for(agent: bool) -> Vec<&'static str> {
    get().map_or_else(Vec::new, |h| (h.kits_for)(agent))
}

pub fn read_only_tool(name: &str, input: &Value) -> bool {
    get().is_some_and(|h| (h.read_only_tool)(name, input))
}

pub fn read_for_quick(folder: &Path, input: &Value) -> Result<String, String> {
    match get() {
        Some(h) => (h.read_for_quick)(folder, input),
        None => Err("READ hook not registered".into()),
    }
}

pub fn write_tool(folder: &Path, input: &Value) -> Result<String, String> {
    match get() {
        Some(h) => (h.write_tool)(folder, input),
        None => Err("WRITE hook not registered".into()),
    }
}

pub fn edit_tool(folder: &Path, input: &Value) -> Result<String, String> {
    match get() {
        Some(h) => (h.edit_tool)(folder, input),
        None => Err("EDIT hook not registered".into()),
    }
}

pub fn search_tool(input: &Value) -> Result<String, String> {
    match get() {
        Some(h) => (h.search_tool)(input),
        None => Err("SEARCH hook not registered".into()),
    }
}

pub fn tool_policy_for(id: &str) -> oak_sys::Policy {
    get().map_or_else(oak_sys::Policy::default, |h| (h.tool_policy_for)(id))
}

pub fn goal_active_for(id: &str) -> bool {
    get().is_some_and(|h| (h.goal_active_for)(id))
}

pub fn can_ask_for(id: &str) -> bool {
    get().is_some_and(|h| (h.can_ask_for)(id))
}

pub fn blobs_data_of(b: &Value) -> Option<String> {
    if let Some(h) = get() {
        return (h.blobs_data_of)(b);
    }
    if let Some(d) = b["data"].as_str() {
        return Some(d.to_string());
    }
    let name = b["blob"].as_str()?;
    let bytes = std::fs::read(oak_sys::paths::dir().join("images").join(name)).ok()?;
    use base64::Engine;
    Some(base64::engine::general_purpose::STANDARD.encode(bytes))
}

pub fn blobs_any_file(messages: &[Value]) -> bool {
    if let Some(h) = get() {
        return (h.blobs_any_file)(messages);
    }
    let named = |b: &Value| b["type"] == "image" && b["blob"].is_string();
    messages
        .iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .any(|b| named(b) || b["content"].as_array().is_some_and(|c| c.iter().any(named)))
}

pub fn blobs_inline(messages: &mut [Value]) {
    if let Some(h) = get() {
        (h.blobs_inline)(messages);
    }
}

pub fn toolbin_dir() -> Option<&'static Path> {
    get().and_then(|h| (h.toolbin_dir)())
}
