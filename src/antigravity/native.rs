//! Antigravity's own tools as calls in Oak's transcript, for its Gemini
//! models (`agy`).
//!
//! A Gemini model calls agy's tools (`agy::declarations`). A call streams
//! in under its own name and arguments; `to_oak` names it, for the chat, as
//! the Oak tool that does the same work where there is one (read_file is
//! shown as READ, run_command as EXECUTE, so the chat draws it as it draws
//! those and streams the command's output), else by its own name. Either
//! way the call itself rides along in its input under `KEY`: Oak runs it the
//! way agy does (`agent::agy`), and the history goes back to the model
//! exactly as it made it (`to_native`). An Oak call another model made (the
//! conversation moved to Gemini) goes back as the agy call that does the
//! same. Other providers never see `KEY` (`agent::for_provider_since`).

use serde_json::{Value, json};

/// The input key with the agy call an Oak call came from: `{"name", "args"}`.
pub const KEY: &str = "_oak_antigravity";

/// The most lines one read_file returns, as agy's does.
pub const READ_LINES: u64 = 800;

/// Whether `model` (Oak's id or the public one) goes through agy's harness:
/// Gemini.
pub fn on(model: &str) -> bool {
    super::catalog::public_id(model).starts_with("gemini-")
}

/// The Allowed tools key for a native call (also shared by its declaration).
pub(crate) fn permission_name(name: &str) -> &str {
    match name {
        "read_file" => "READ", "write_file" => "WRITE", "edit_file" => "EDIT",
        "run_command" => "EXECUTE", "search_web" => "SEARCH", "ask_question" => "ASK",
        _ => name,
    }
}

/// An agy call as it goes in the transcript: (the name the chat shows it
/// as, input carrying the agy call under `KEY`). None for a tool agy
/// doesn't have.
pub fn to_oak(name: &str, args: &Value) -> Option<(String, Value)> {
    if !super::agy::is_tool(name) {
        return None;
    }
    let s = |k: &str| args[k].as_str().map(str::to_string);
    let (oak, mut input) = match name {
        "read_file" => {
            let mut i = json!({"path": args["Path"]});
            let start = int(&args["StartLine"]).filter(|&n| n >= 1);
            if let Some(a) = start {
                i["offset"] = json!(a);
            }
            if let Some(e) = int(&args["EndLine"]) {
                i["limit"] = json!(e.saturating_sub(start.unwrap_or(1)).saturating_add(1).clamp(1, READ_LINES));
            }
            ("READ", i)
        }
        "write_file" => ("WRITE", json!({"path": args["Path"], "content": args["Content"]})),
        "edit_file" => {
            let first = args["Edits"].as_array().and_then(|e| e.first()).unwrap_or(args);
            ("EDIT", json!({"path": args["Path"], "old_string": first["Target"], "new_string": first["Replacement"], "replace_all": true}))
        }
        "run_command" => {
            let summary = s("toolSummary").filter(|t| !t.trim().is_empty()).unwrap_or_else(|| s("CommandLine").map(|c| c.lines().next().unwrap_or("").chars().take(60).collect()).unwrap_or_default());
            let ms = int(&args["WaitMsBeforeAsync"]).unwrap_or(5_000);
            ("EXECUTE", json!({"command": args["CommandLine"], "summary": summary, "timeout": ms.div_ceil(1000).max(1)}))
        }
        "search_web" => {
            let q = s("query").unwrap_or_default();
            ("SEARCH", json!({"objective": q, "queries": [q]}))
        }
        "ask_question" => {
            let qs: Vec<Value> = args["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|q| {
                    let mut o = json!({"question": q["question"], "options": q["options"]});
                    if q["is_multi_select"] == true {
                        o["multiple"] = json!(true);
                    }
                    o
                })
                .collect();
            ("ASK", json!({"questions": qs}))
        }
        _ => (name, if args.is_object() { args.clone() } else { json!({}) }),
    };
    if let Some(o) = input.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    input[KEY] = json!({"name": name, "args": args});
    Some((oak.to_string(), input))
}

/// A whole number given as a number or as digits.
pub fn int(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64)).or_else(|| v.as_str()?.trim().parse().ok())
}

/// The agy call an Oak tool_call block goes back to a Gemini model as: the
/// one it came from (`KEY`), or for an Oak call (another model's), the agy
/// call that does the same; any other as it is.
pub fn to_native(b: &Value) -> (String, Value) {
    let input = &b["input"];
    if let Some(name) = input[KEY]["name"].as_str() {
        return (name.to_string(), input[KEY]["args"].clone());
    }
    let name = b["name"].as_str().unwrap_or("tool");
    let (oak, i) = crate::tools::canonical(name, input).unwrap_or_else(|_| (name.to_string(), input.clone()));
    let v = |k: &str| i[k].clone();
    let args = match oak.as_str() {
        "READ" => {
            let mut a = json!({"Path": v("path")});
            let from = i["offset"].as_u64().unwrap_or(1).max(1);
            if i["offset"].is_u64() {
                a["StartLine"] = json!(from);
            }
            if let Some(n) = i["limit"].as_u64() {
                a["EndLine"] = json!(from + n.max(1) - 1);
            }
            ("read_file", a)
        }
        "WRITE" => ("write_file", json!({"Path": v("path"), "Content": v("content"), "Overwrite": true})),
        "EDIT" => ("edit_file", json!({"Path": v("path"), "Target": v("old_string"), "Replacement": v("new_string")})),
        "EXECUTE" => {
            let ms = (i["timeout"].as_u64().unwrap_or(5) * 1000).clamp(500, 10_000);
            ("run_command", json!({"CommandLine": v("command"), "toolSummary": v("summary"), "WaitMsBeforeAsync": ms}))
        }
        "TASK_NEW" => ("run_command", json!({"CommandLine": v("command"), "toolSummary": v("summary"), "WaitMsBeforeAsync": 500, "IsDaemon": true})),
        "TASK_LIST" => ("manage_task", json!({"Action": "list"})),
        "TASK_GET_NEW_OUTPUT" | "TASK_WAIT" | "TASK_CONTINUE" => ("manage_task", json!({"Action": "status", "TaskId": i["id"].to_string()})),
        "TASK_DELETE" | "TASK_STOP" => ("manage_task", json!({"Action": "kill", "TaskId": i["id"].to_string()})),
        "SEARCH" => {
            let q = i["queries"][0].as_str().or(i["objective"].as_str()).unwrap_or("");
            ("search_web", json!({"query": q}))
        }
        "ASK" => {
            let qs: Vec<Value> = i["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|q| json!({"question": q["question"], "options": q["options"], "is_multi_select": q["multiple"] == true}))
                .collect();
            ("ask_question", json!({"questions": qs}))
        }
        _ => {
            let mut clean = input.clone();
            if let Some(o) = clean.as_object_mut() {
                o.remove(KEY);
            }
            return (name.to_string(), clean);
        }
    };
    let (n, mut a) = args;
    if let Some(o) = a.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    (n.to_string(), a)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each agy call is shown as the Oak call that does the same (or by its
    /// own name), carrying itself back (`to_native`); an Oak call goes back
    /// as the agy one.
    #[test]
    fn native_calls_run_as_oaks_and_go_back_as_made() {
        let cases = [
            ("read_file", json!({"Path": "/a.rs", "StartLine": 10, "EndLine": 19}), "READ", json!({"path": "/a.rs", "offset": 10, "limit": 10})),
            ("read_file", json!({"Path": "/a.rs"}), "READ", json!({"path": "/a.rs"})),
            ("write_file", json!({"Path": "/b", "Content": "x"}), "WRITE", json!({"path": "/b", "content": "x"})),
            ("edit_file", json!({"Path": "/b", "Edits": [{"Target": "a", "Replacement": "b"}, {"Target": "c", "Replacement": "d"}]}), "EDIT", json!({"path": "/b", "old_string": "a", "new_string": "b", "replace_all": true})),
            ("run_command", json!({"CommandLine": "ls", "toolSummary": "List", "WaitMsBeforeAsync": 2500}), "EXECUTE", json!({"command": "ls", "summary": "List", "timeout": 3})),
            ("manage_task", json!({"Action": "status", "TaskId": "x/task-3"}), "manage_task", json!({"Action": "status", "TaskId": "x/task-3"})),
            ("update_steps", json!({"steps": []}), "update_steps", json!({"steps": []})),
        ];
        for (name, args, oak, want) in cases {
            let (n, mut input) = to_oak(name, &args).unwrap();
            assert_eq!(n, oak, "{name}");
            assert_eq!(input[KEY], json!({"name": name, "args": args}));
            let block = json!({"type": "tool_call", "id": "c", "name": n, "input": input.clone()});
            assert_eq!(to_native(&block), (name.to_string(), args.clone()));
            input.as_object_mut().unwrap().remove(KEY);
            assert_eq!(input, want, "{name}");
        }
        assert!(to_oak("NOTE", &json!({})).is_none());
        let back = |name: &str, input: Value| to_native(&json!({"type": "tool_call", "name": name, "input": input}));
        assert_eq!(back("READ", json!({"path": "a", "offset": 5, "limit": 10})), ("read_file".into(), json!({"Path": "a", "StartLine": 5, "EndLine": 14})));
        assert_eq!(back("EXECUTE", json!({"command": "ls", "summary": "s", "timeout": 60})).1["WaitMsBeforeAsync"], 10_000);
        assert!(on("antigravity/gemini-4-neon") && !on("antigravity/claude-opus-4-6"));
    }
}
