//! Codex: the ChatGPT plan's login (what its tokens say) and the shape of a
//! Responses request to its backend.

use base64::Engine;
use serde_json::{Value, json};

/// The Codex CLI's OAuth client.
pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
/// Who the requests say they come from: the Codex CLI, as the backend
/// expects of a Codex login.
pub const ORIGINATOR: &str = "codex_cli_rs";
/// The access token's claim with the ChatGPT account and plan.
const AUTH_CLAIM: &str = "https://api.openai.com/auth";

/// The login server's request for new tokens (a form).
#[cfg(feature = "net")]
pub fn renewal(refresh: &str) -> String {
    crate::net::form(&[("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", CLIENT_ID)])
}

/// A JWT's claims, not checked (they come from the login server, over TLS);
/// Null when it isn't one.
pub fn claims(token: &str) -> Value {
    let Some(part) = token.split('.').nth(1) else { return Value::Null };
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(part.trim_end_matches('='))
        .ok()
        .and_then(|d| serde_json::from_slice(&d).ok())
        .unwrap_or(Value::Null)
}

/// When a token expires (seconds since 1970), if it says.
pub fn expiry(token: &str) -> Option<i64> {
    claims(token)["exp"].as_f64().map(|e| e as i64)
}

/// "plus" → "Plus".
pub fn plan_name(p: &str) -> String {
    let mut c = p.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Whose login a pair of tokens is; empty where they don't say.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Identity {
    pub account_id: String,
    pub email: String,
    pub plan: String,
    /// When the access token expires (seconds since 1970), if it says.
    pub exp: Option<i64>,
}

pub fn identity(access: &str, id_token: &str) -> Identity {
    let (at, id) = (claims(access), claims(id_token));
    let pick = |a: &Value, b: &Value| [a, b].iter().find_map(|v| v.as_str().filter(|s| !s.is_empty())).unwrap_or("").to_string();
    Identity {
        account_id: pick(&at[AUTH_CLAIM]["chatgpt_account_id"], &id[AUTH_CLAIM]["chatgpt_account_id"]),
        email: pick(&id["email"], &at["https://api.openai.com/profile"]["email"]),
        plan: plan_name(&pick(&id[AUTH_CLAIM]["chatgpt_plan_type"], &at[AUTH_CLAIM]["chatgpt_plan_type"])),
        exp: expiry(access),
    }
}

/// One of a plan's usage limits: the window's length, how much of it is
/// used, and when it starts over (ms since 1970).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Window {
    pub secs: i64,
    pub percent: f64,
    pub resets_at: Option<i64>,
}

impl Window {
    /// Its label by its length.
    pub fn label(&self) -> &'static str {
        match self.secs {
            s if s < 86_400 => "5h",
            s if s < 20 * 86_400 => "Week",
            _ => "Month",
        }
    }
}

/// The limits in a wham/usage reply.
pub fn read_usage(v: &Value, now_ms: i64) -> Vec<Window> {
    [("primary_window", 18_000), ("secondary_window", 604_800)]
        .iter()
        .filter_map(|(k, usual)| {
            let w = &v["rate_limit"][*k];
            Some(Window {
                percent: w["used_percent"].as_f64()?,
                secs: w["limit_window_seconds"].as_i64().unwrap_or(*usual),
                resets_at: w["reset_at"].as_i64().map(|s| s * 1000).or(w["reset_after_seconds"].as_i64().map(|s| now_ms + s * 1000)),
            })
        })
        .collect()
}

/// Tool definitions (name, description, input_schema) as Responses functions.
pub fn wire_tools(tools: &[Value]) -> Vec<Value> {
    tools
        .iter()
        .filter(|t| t["name"].is_string() && t["input_schema"].is_object())
        .map(|t| json!({"type": "function", "name": t["name"], "description": t["description"], "parameters": t["input_schema"], "strict": false}))
        .collect()
}

/// The assistant's words as an input item.
pub fn said(text: &str) -> Value {
    json!({"type": "message", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": text, "annotations": []}]})
}

/// A tool call as an input item.
pub fn called(id: &Value, name: &Value, input: &Value) -> Value {
    json!({"type": "function_call", "call_id": id, "name": name,
        "arguments": if input.is_null() { "{}".to_string() } else { input.to_string() }})
}

/// What a Responses request is made of.
pub struct Request<'a> {
    pub model: &'a str,
    pub instructions: &'a str,
    pub input: Vec<Value>,
    /// Responses functions (`wire_tools`).
    pub tools: Vec<Value>,
    /// Tools are given but none may be called.
    pub tools_off: bool,
    pub cache_key: &'a str,
    pub effort: &'a str,
}

/// A request for the Codex backend: streamed, kept nowhere, its reasoning
/// coming back encrypted.
pub fn request_body(r: Request) -> Value {
    let mut body = json!({
        "model": r.model,
        "store": false,
        "stream": true,
        "instructions": r.instructions,
        "input": r.input,
        "text": {"verbosity": "low"},
        "include": ["reasoning.encrypted_content"],
        "prompt_cache_key": r.cache_key,
        "reasoning": {"effort": r.effort, "summary": "auto"},
    });
    if !r.tools.is_empty() {
        body["tools"] = Value::Array(r.tools);
        body["tool_choice"] = json!(if r.tools_off { "none" } else { "auto" });
        body["parallel_tool_calls"] = json!(true);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(v: Value) -> String {
        format!("h.{}.s", crate::id::base64url(v.to_string().as_bytes()))
    }

    #[test]
    fn who_the_tokens_say() {
        let at = jwt(json!({"exp": 5, AUTH_CLAIM: {"chatgpt_account_id": "acc", "chatgpt_plan_type": "free"}}));
        let id = jwt(json!({"email": "a@b.c", AUTH_CLAIM: {"chatgpt_plan_type": "plus"}}));
        assert_eq!(identity(&at, &id), Identity { account_id: "acc".into(), email: "a@b.c".into(), plan: "Plus".into(), exp: Some(5) });
        assert_eq!(identity("nonsense", ""), Identity::default());
    }

    #[test]
    fn limits() {
        let w = read_usage(&json!({"rate_limit": {"primary_window": {"used_percent": 12.5, "reset_after_seconds": 2}, "secondary_window": {"used_percent": 3, "reset_at": 9}}}), 1000);
        assert_eq!(w.iter().map(|w| (w.label(), w.percent, w.resets_at)).collect::<Vec<_>>(), [("5h", 12.5, Some(3000)), ("Week", 3.0, Some(9000))]);
    }
}
