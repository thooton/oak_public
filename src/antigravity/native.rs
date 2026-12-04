//! Antigravity's own tools, for its Gemini models.
//!
//! Gemini models are trained on the tools Google's Antigravity agent gives
//! them, and do better with those than with Oak's. So a request to an
//! Antigravity Gemini model declares Antigravity's own tools in place of the
//! Oak tools that do the same work (read_file for READ, write_file for WRITE,
//! edit_file for EDIT, run_command for EXECUTE and TASK new, manage_task for
//! TASK's other actions, search_web for SEARCH, ask_question for ASK), with
//! the declarations the Antigravity CLI sends (`assets/antigravity-tools.json`,
//! as agy 1.5.22 sends them, less what Oak has no use for: artifacts, its
//! sandbox, byte offsets and task input). Oak's other tools (NOTE, FETCH,
//! DISPLAY, kits and so on) stay as they are, and the system prompt names
//! the native tools where it named Oak's (`system`).
//!
//! A native call streams in under its own name and arguments; `to_oak` turns
//! it into the Oak call that does the same, which the chat shows (named as the
//! model called it, `_oak_shown`), runs and tracks as Oak's own. The native
//! call rides along in its input under `KEY`, so the history goes back to the
//! model exactly as it made it (`to_native`), answered the way Antigravity
//! answers it (`response`). An Oak call another model made goes back as the
//! native call that does the same. Other providers never see `KEY`
//! (`agent::for_provider_since`, and `wire` for Antigravity's other models).

use serde_json::{Value, json};

/// The input key with the native call an Oak call came from: `{"name", "args"}`.
pub const KEY: &str = "_oak_antigravity";

/// The most lines one read_file returns, as Antigravity's does.
const READ_LINES: u64 = 800;
/// The most WaitMsBeforeAsync run_command takes (ms).
const WAIT_MAX_MS: u64 = 10_000;

/// Whether `model` (Oak's id or the public one) gets the native tools: Gemini.
pub fn on(model: &str) -> bool {
    super::catalog::public_id(model).starts_with("gemini-")
}

/// Each native tool and the Oak tool (as the model is given it) it stands in
/// for: it is declared only when that Oak tool is in the request.
const NATIVE: [(&str, &str); 7] = [
    ("read_file", "READ"),
    ("run_command", "EXECUTE"),
    ("manage_task", "TASK"),
    ("write_file", "WRITE"),
    ("edit_file", "EDIT"),
    ("search_web", "SEARCH"),
    ("ask_question", "ASK"),
];

/// The declarations, as the CLI sends them (Gemini's own `parameters`
/// schema form), with this machine's OS and shell.
fn declarations() -> Vec<Value> {
    let (os, shell) = if cfg!(windows) { ("windows", "bash (Git Bash)") } else if cfg!(target_os = "macos") { ("darwin", "bash") } else { ("linux", "bash") };
    let text = include_str!("../../assets/antigravity-tools.json").replace("{os}", os).replace("{shell}", shell);
    serde_json::from_str::<Value>(&text).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// Whether Oak tool `name` (as the model is given it) is one a native tool
/// stands in for, in a request with `tools`.
fn replaced(name: &str, tools: &[Value]) -> bool {
    NATIVE.iter().any(|(_, oak)| *oak == name) && tools.iter().any(|t| t["name"] == name)
}

/// What a Gemini request declares for Oak's `tools`: the native tools that
/// stand in for those present, then Oak's others (their descriptions naming
/// the native tools: `rename`), still to be put in Gemini's form.
pub fn tools(tools: &[Value]) -> (Vec<Value>, Vec<Value>) {
    let has = |oak: &str| tools.iter().any(|t| t["name"] == oak);
    let native: Vec<Value> = declarations().into_iter().filter(|d| NATIVE.iter().any(|(n, oak)| d["name"] == *n && has(oak))).collect();
    let rest = tools
        .iter()
        .filter(|t| !t["name"].as_str().is_some_and(|n| replaced(n, tools)))
        .map(|t| {
            let mut t = t.clone();
            if let Some(d) = t["description"].as_str() {
                t["description"] = json!(rename(d, tools));
            }
            t
        })
        .collect();
    (native, rest)
}

/// Oak's system prompt for a Gemini request: the native tools named where it
/// names the Oak tools they stand in for.
pub fn system(system: &str, tools: &[Value]) -> String {
    rename(system, tools)
}

/// `text` with the Oak tools that native ones stand in for (those in
/// `tools`) called by the native names: whole words only, so TASK_NEW,
/// README or `task` stay as they are.
fn rename(text: &str, tools: &[Value]) -> String {
    let on = |oak: &str| tools.iter().any(|t| t["name"] == oak);
    let mut out = text.to_string();
    // Phrases first, where a word for word swap would read wrong.
    let phrases: [(&str, &str, &str); 5] = [
        ("TASK", "Every EXECUTE and TASK command", "Every run_command command"),
        ("TASK", "long-running commands with TASK", "long-running commands with run_command (IsDaemon: true)"),
        ("TASK", "with TASK (Xvfb", "with run_command, IsDaemon: true (Xvfb"),
        ("TASK", "TASK action=output", "manage_task Action=status"),
        ("TASK", "TASK action=list", "manage_task Action=list"),
    ];
    for (needs, from, to) in phrases {
        if on(needs) {
            out = out.replace(from, to);
        }
    }
    let words = [
        ("READ", "read_file"),
        ("WRITE", "write_file"),
        ("EDIT", "edit_file"),
        ("EXECUTE", "run_command"),
        ("TASK", "manage_task"),
        ("SEARCH", "search_web"),
        ("ASK", "ask_question"),
    ];
    for (oak, native) in words {
        if on(oak) {
            out = replace_word(&out, oak, native);
        }
    }
    out
}

/// `text` with each whole-word `word` (not next to a letter, digit or `_`)
/// replaced by `with`.
fn replace_word(text: &str, word: &str, with: &str) -> String {
    let wordy = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(word) {
        let before = rest[..i].chars().last().or_else(|| out.chars().last());
        let after = rest[i + word.len()..].chars().next();
        out.push_str(&rest[..i]);
        if before.is_some_and(wordy) || after.is_some_and(wordy) {
            out.push_str(word);
        } else {
            out.push_str(with);
        }
        rest = &rest[i + word.len()..];
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------------ native to Oak

/// A native call as the Oak call that runs it: (Oak's name, as the model is
/// given it, and input, carrying the native call under `KEY`). None for a
/// call Oak has nothing for (it stays as it came, and is refused as an
/// unknown tool).
pub fn to_oak(name: &str, args: &Value) -> Option<(String, Value)> {
    let s = |k: &str| args[k].as_str().map(str::to_string);
    let mut input = match name {
        "read_file" => {
            let mut i = json!({"path": args["Path"]});
            let start = int(&args["StartLine"]).filter(|&n| n >= 1);
            let end = int(&args["EndLine"]);
            if let Some(a) = start {
                i["offset"] = json!(a);
            }
            let from = start.unwrap_or(1);
            let limit = end.map_or(READ_LINES, |e| e.saturating_sub(from).saturating_add(1).clamp(1, READ_LINES));
            i["limit"] = json!(limit);
            i
        }
        "write_file" => json!({"path": args["Path"], "content": args["Content"]}),
        "edit_file" => {
            // Every occurrence of a Target is replaced, as Antigravity does.
            // Several Edits run all at once (`run`); the chat shows the first.
            let first = args["Edits"].as_array().and_then(|e| e.first()).unwrap_or(args);
            json!({"path": args["Path"], "old_string": first["Target"], "new_string": first["Replacement"], "replace_all": true})
        }
        "run_command" => {
            let summary = s("toolSummary").filter(|t| !t.trim().is_empty()).or_else(|| s("CommandLine").map(|c| c.lines().next().unwrap_or("").chars().take(60).collect())).unwrap_or_default();
            if args["IsDaemon"] == true {
                json!({"action": "new", "command": args["CommandLine"], "summary": summary})
            } else {
                // What it waits before the command goes to the background, in
                // EXECUTE's whole seconds.
                let ms = int(&args["WaitMsBeforeAsync"]).unwrap_or(5_000).min(WAIT_MAX_MS);
                json!({"command": args["CommandLine"], "summary": summary, "timeout": ms.div_ceil(1000).max(1)})
            }
        }
        "manage_task" => {
            let action = match s("Action").as_deref().map(str::trim) {
                Some("list") => "list",
                Some("status") => "output",
                Some("kill") => "delete",
                _ => return None,
            };
            let mut i = json!({"action": action});
            if action != "list"
                && let Some(id) = task_id(&args["TaskId"])
            {
                i["id"] = json!(id);
            }
            i
        }
        "search_web" => {
            let q = s("query").unwrap_or_default();
            let query = match s("domain").filter(|d| !d.trim().is_empty()) {
                Some(d) => format!("{q} site:{}", d.trim()),
                None => q.clone(),
            };
            json!({"objective": q, "queries": [query]})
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
            json!({"questions": qs})
        }
        _ => return None,
    };
    let oak = match name {
        "read_file" => "READ",
        "write_file" => "WRITE",
        "edit_file" => "EDIT",
        "run_command" if args["IsDaemon"] == true => "TASK",
        "run_command" => "EXECUTE",
        "manage_task" => "TASK",
        "search_web" => "SEARCH",
        _ => "ASK",
    };
    if let Some(o) = input.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    input[KEY] = json!({"name": name, "args": args});
    Some((oak.to_string(), input))
}

/// A whole number given as a number or as digits.
fn int(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64)).or_else(|| v.as_str()?.trim().parse().ok())
}

/// Oak's task id in a TaskId as the model gives it back ("3", 3, "task-3").
fn task_id(v: &Value) -> Option<u64> {
    int(v).or_else(|| {
        let s = v.as_str()?;
        let digits: String = s.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
        digits.parse().ok()
    })
}

// ------------------------------------------------------------ running

/// Runs Oak call `name` (`input`) the native way, where the native tool it
/// came from does more than Oak's: write_file's refusal to overwrite and its
/// Append, and edit_file's several Edits at once. None for any other call,
/// which Oak's tool runs as it is.
pub fn run(folder: &std::path::Path, name: &str, input: &Value) -> Option<Result<String, String>> {
    let native = &input[KEY];
    let args = &native["args"];
    let path = args["Path"].as_str()?;
    match (name, native["name"].as_str()?) {
        ("WRITE", "write_file") => {
            let file = crate::tools::resolve(folder, path);
            let content = args["Content"].as_str().unwrap_or("");
            if args["Append"] == true {
                let old = std::fs::read_to_string(&file).unwrap_or_default();
                return Some(crate::tools::write(folder, &json!({"path": path, "content": old + content})));
            }
            if file.exists() && args["Overwrite"] != true {
                return Some(Err(format!("{path} already exists. To overwrite it, retry with Overwrite=true. To edit it, view its contents first and use a code edit tool. Otherwise, choose a different file name")));
            }
            None
        }
        ("EDIT", "edit_file") => {
            let edits = args["Edits"].as_array().filter(|e| e.len() > 1)?;
            Some(edit_all(folder, path, edits))
        }
        _ => None,
    }
}

/// edit_file's Edits: each Target, found in the file as it is before the
/// call, replaced everywhere; none if any isn't there.
fn edit_all(folder: &std::path::Path, path: &str, edits: &[Value]) -> Result<String, String> {
    let file = crate::tools::resolve(folder, path);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let missing: Vec<String> = edits
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            let t = e["Target"].as_str().unwrap_or("");
            t.is_empty() || !(text.contains(t) || text.contains(&t.replace('\n', "\r\n")))
        })
        .map(|(i, _)| format!("edit {}: target content not found in the file; the Target must exactly match existing file text, including whitespace", i + 1))
        .collect();
    if !missing.is_empty() {
        return Err(format!("no edits were applied.\n{}", missing.join("\n")));
    }
    let mut count = 0;
    for (i, e) in edits.iter().enumerate() {
        let r = crate::tools::edit(folder, &json!({"path": path, "old_string": e["Target"], "new_string": e["Replacement"], "replace_all": true}))
            .map_err(|err| format!("edit {}: {err} (the edits before it were applied)", i + 1))?;
        count += r.split_once(" (").and_then(|(_, r)| r.split(' ').next()?.parse::<usize>().ok()).unwrap_or(1);
    }
    Ok(format!("Applied {} edits ({count} replacement{}) in {path}.", edits.len(), crate::plural(count)))
}

// ------------------------------------------------------------ Oak to native

/// The native call an Oak tool_call block goes back to a Gemini model as:
/// the one it came from (`KEY`), or for an Oak call (another model's, or from
/// before), the native call that does the same; any other as it is.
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
            let ms = (i["timeout"].as_u64().unwrap_or(5) * 1000).clamp(500, WAIT_MAX_MS);
            ("run_command", json!({"CommandLine": v("command"), "toolSummary": v("summary"), "WaitMsBeforeAsync": ms}))
        }
        "TASK_NEW" => ("run_command", json!({"CommandLine": v("command"), "toolSummary": v("summary"), "WaitMsBeforeAsync": 500, "IsDaemon": true})),
        "TASK_LIST" => ("manage_task", json!({"Action": "list"})),
        "TASK_GET_NEW_OUTPUT" | "TASK_WAIT" => ("manage_task", json!({"Action": "status", "TaskId": i["id"].to_string()})),
        "TASK_DELETE" => ("manage_task", json!({"Action": "kill", "TaskId": i["id"].to_string()})),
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

/// Whether `name` is one of the native tools (its results get `response`).
pub fn is_native(name: &str) -> bool {
    NATIVE.iter().any(|(n, _)| *n == name)
}

/// The functionResponse `response` for native call `name` (`args`), from what
/// the Oak call that ran it returned (`text`, `error`): Antigravity's words,
/// `{"output": …}` or `{"error": …}`.
pub fn response(name: &str, args: &Value, text: &str, error: bool) -> Value {
    if error {
        return json!({"error": format!("Encountered error in tool execution: {}", error_text(name, args, text))});
    }
    let out = match name {
        "read_file" => read_output(text),
        "write_file" if args["Append"] == true => "Appended to file.".into(),
        "write_file" => "Created file.".into(),
        "edit_file" => edit_output(text),
        "run_command" => command_output(text),
        "manage_task" if args["Action"] == "list" => {
            let rows: Vec<&str> = text.lines().skip(1).filter(|l| !l.trim().is_empty()).collect();
            if rows.is_empty() { "You have no background tasks.".into() } else { format!("You have {} background task(s):\n{text}", rows.len()) }
        }
        "search_web" => format!("The search for {} returned the following results:\n{text}", json!(args["query"].as_str().unwrap_or(""))),
        _ => text.to_string(),
    };
    json!({"output": out})
}

/// An Oak error in the native tool's terms: its fields by their native
/// names, a missing file as Antigravity says it.
fn error_text(name: &str, args: &Value, text: &str) -> String {
    if name == "manage_task" && !matches!(args["Action"].as_str(), Some("list" | "status" | "kill")) {
        return format!("unknown Action {}: use list, status or kill", args["Action"]);
    }
    if (name == "read_file" || name == "edit_file") && (text.contains("(os error 2)") || text.contains("(os error 3)")) {
        return "file does not exist".into();
    }
    let fields: &[(&str, &str)] = match name {
        "read_file" => &[("`path`", "`Path`"), ("offset", "StartLine")],
        "write_file" => &[("`path`", "`Path`"), ("`content`", "`Content`")],
        "edit_file" => &[("`path`", "`Path`"), ("old_string not found in the file", "target content not found in the file; the Target must exactly match existing file text, including whitespace"), ("old_string", "Target"), ("new_string", "Replacement")],
        "run_command" => &[("`command`", "`CommandLine`"), ("`timeout`", "`WaitMsBeforeAsync`"), ("`summary`", "`toolSummary`")],
        "manage_task" => &[("`id`", "`TaskId`"), ("No task ", "No task with TaskId ")],
        "search_web" => &[("`queries`", "`query`"), ("`objective`", "`query`")],
        "ask_question" => &[("`multiple`", "`is_multi_select`")],
        _ => &[],
    };
    fields.iter().fold(text.to_string(), |t, (from, to)| t.replace(from, to))
}

/// READ's numbered lines ("    12\tcode") as read_file shows them:
/// "Showing lines 1-3 of 3" and "12: code". Anything else (an empty file,
/// an image's note) as it is.
fn read_output(text: &str) -> String {
    let (mut first, mut last, mut more) = (None, 0u64, 0u64);
    let mut body: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some((n, code)) = line.split_once('\t').and_then(|(n, c)| Some((n.trim().parse::<u64>().ok()?, c))) {
            first.get_or_insert(n);
            last = n;
            body.push(format!("{n}: {code}"));
        } else if let Some(rest) = line.strip_prefix('[').filter(|l| l.contains("more lines; use offset")) {
            more = rest.split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if first.is_some() && !line.is_empty() {
            body.push(line.to_string());
        }
    }
    match first {
        Some(a) => format!("Showing lines {a}-{last} of {}\n{}", last + more, body.join("\n")),
        None => text.to_string(),
    }
}

/// EDIT's "Edited P (2 replacements; lines 5–9)" as edit_file says it.
fn edit_output(text: &str) -> String {
    let (head, tail) = text.split_once('\n').unwrap_or((text, ""));
    let parsed = head.strip_prefix("Edited ").and_then(|r| r.strip_suffix(')')).and_then(|r| r.rsplit_once(" (")).and_then(|(path, inner)| inner.split_once("; ").map(|(n, lines)| (path, n, lines)));
    let Some((path, counts, lines)) = parsed else { return text.to_string() };
    let tail = tail.replace("old_string", "Target");
    let head = format!("Made {counts} in {path} at {lines}.");
    if tail.is_empty() { head } else { format!("{head}\n{tail}") }
}

/// EXECUTE's output (ending "[exit code 0, ran 2s]", or moved to the
/// background as a task), or TASK new's "Started task 3.", as run_command
/// says them.
fn command_output(text: &str) -> String {
    if let Some(id) = text.strip_prefix("Started task ").and_then(|r| r.trim_end().strip_suffix('.')) {
        return format!("Tool is running as a background task with task id: {id}");
    }
    if let Some(rest) = text.strip_prefix("Output so far:\n") {
        let (out, why) = rest.rsplit_once("\n\n").unwrap_or((rest, ""));
        let id = why.split("it is now task ").nth(1).and_then(|r| r.split(' ').next()).unwrap_or("?");
        let out = if out == "(none)" { "No output yet.".to_string() } else { format!("Output so far:\n{out}") };
        return format!("Tool is running as a background task with task id: {id}\nThe command did not finish within the wait time; you will be notified when it finishes.\n\n{out}");
    }
    if let Some(i) = text.rfind("\n[exit code ").or_else(|| text.starts_with("[exit code ").then_some(0))
        && let Ok(code) = text[i..].trim_start().trim_start_matches("[exit code ").split([']', ',']).next().unwrap_or("").trim().parse::<i64>()
    {
        let out = &text[..i];
        return if out.trim().is_empty() {
            format!("Command exited with code {code}.\n\nNo output from the command.")
        } else {
            format!("Command exited with code {code}.\n\nCommand output:\n{out}")
        };
    }
    format!("Command output:\n{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Vec<Value> {
        ["READ", "WRITE", "EDIT", "EXECUTE", "TASK", "SEARCH", "ASK", "NOTE", "CD"]
            .iter()
            .map(|n| json!({"name": n, "description": format!("{n} tool; see EXECUTE and README"), "input_schema": {"type": "object"}}))
            .collect()
    }

    /// The native tools stand in for Oak's that do the same work, Oak's
    /// others stay, and names in descriptions and the prompt follow.
    #[test]
    fn gemini_gets_antigravitys_tools() {
        let (native, rest) = super::tools(&tools());
        let names: Vec<&str> = native.iter().filter_map(|d| d["name"].as_str()).collect();
        assert_eq!(names, ["read_file", "write_file", "edit_file", "run_command", "manage_task", "search_web", "ask_question"]);
        assert!(native.iter().all(|d| d["parameters"]["type"] == "OBJECT"));
        assert!(native[3]["description"].as_str().unwrap().contains("Shell: "));
        let rest: Vec<&str> = rest.iter().filter_map(|d| d["name"].as_str()).collect();
        assert_eq!(rest, ["NOTE", "CD"]);
        let (_, rest) = super::tools(&tools());
        assert_eq!(rest[0]["description"], "NOTE tool; see run_command and README");
        // A chat (no files or commands) gets only those it has.
        let chat: Vec<Value> = tools().into_iter().filter(|t| t["name"] == "SEARCH" || t["name"] == "NOTE").collect();
        let (native, _) = super::tools(&chat);
        assert_eq!(native.len(), 1);
        let prompt = "Use READ, WRITE and EDIT for files. Every EXECUTE and TASK command starts fresh. Run servers and other long-running commands with TASK. TASK_NEW, README, TASK action=list.";
        assert_eq!(
            system(prompt, &tools()),
            "Use read_file, write_file and edit_file for files. Every run_command command starts fresh. Run servers and other long-running commands with run_command (IsDaemon: true). TASK_NEW, README, manage_task Action=list."
        );
        assert!(on("antigravity/gemini-3.8-flash") && !on("antigravity/claude-opus-4-6"));
    }

    /// Each native call runs as the Oak call that does the same, carrying
    /// itself back (`to_native`), and an Oak call goes back as the native one.
    #[test]
    fn native_calls_run_as_oaks_and_go_back_as_made() {
        let cases = [
            ("read_file", json!({"Path": "/a.rs", "StartLine": 10, "EndLine": 19}), "READ", json!({"path": "/a.rs", "offset": 10, "limit": 10})),
            ("read_file", json!({"Path": "/a.rs"}), "READ", json!({"path": "/a.rs", "limit": 800})),
            ("write_file", json!({"Path": "/b", "Content": "x"}), "WRITE", json!({"path": "/b", "content": "x"})),
            ("edit_file", json!({"Path": "/b", "Target": "x", "Replacement": "y"}), "EDIT", json!({"path": "/b", "old_string": "x", "new_string": "y", "replace_all": true})),
            ("edit_file", json!({"Path": "/b", "Edits": [{"Target": "a", "Replacement": "b"}, {"Target": "c", "Replacement": "d"}]}), "EDIT", json!({"path": "/b", "old_string": "a", "new_string": "b", "replace_all": true})),
            ("run_command", json!({"CommandLine": "ls", "toolSummary": "List", "WaitMsBeforeAsync": 2500}), "EXECUTE", json!({"command": "ls", "summary": "List", "timeout": 3})),
            ("run_command", json!({"CommandLine": "npm run dev", "toolSummary": "Dev server", "WaitMsBeforeAsync": 500, "IsDaemon": true}), "TASK", json!({"action": "new", "command": "npm run dev", "summary": "Dev server"})),
            ("manage_task", json!({"Action": "status", "TaskId": "task-3"}), "TASK", json!({"action": "output", "id": 3})),
            ("manage_task", json!({"Action": "kill", "TaskId": "4"}), "TASK", json!({"action": "delete", "id": 4})),
            ("manage_task", json!({"Action": "list"}), "TASK", json!({"action": "list"})),
            ("search_web", json!({"query": "serde json", "domain": "docs.rs"}), "SEARCH", json!({"objective": "serde json", "queries": ["serde json site:docs.rs"]})),
            ("ask_question", json!({"questions": [{"question": "Which?", "options": ["a", "b"], "is_multi_select": true}]}), "ASK", json!({"questions": [{"question": "Which?", "options": ["a", "b"], "multiple": true}]})),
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
        assert!(to_oak("manage_task", &json!({"Action": "send_input"})).is_none());
        // Another model's Oak calls go back as native ones.
        let back = |name: &str, input: Value| to_native(&json!({"type": "tool_call", "name": name, "input": input}));
        assert_eq!(back("READ", json!({"path": "a", "offset": 5, "limit": 10})), ("read_file".into(), json!({"Path": "a", "StartLine": 5, "EndLine": 14})));
        assert_eq!(back("TASK", json!({"action": "output", "id": 2})), ("manage_task".into(), json!({"Action": "status", "TaskId": "2"})));
        assert_eq!(back("EXECUTE", json!({"command": "ls", "summary": "s", "timeout": 60})).1["WaitMsBeforeAsync"], 10_000);
        assert_eq!(back("NOTE", json!({"action": "list"})), ("NOTE".into(), json!({"action": "list"})));
    }

    /// Oak's results come back in Antigravity's words.
    #[test]
    fn results_read_as_antigravitys() {
        let out = |name: &str, args: Value, text: &str, err: bool| response(name, &args, text, err);
        assert_eq!(out("read_file", json!({}), "     1\tline one\n     2\t\n     3\thi\n\n[7 more lines; use offset 4 to continue]", false)["output"], "Showing lines 1-3 of 10\n1: line one\n2: \n3: hi");
        assert_eq!(out("read_file", json!({}), "/x/missing.txt: No such file or directory (os error 2)", true)["error"], "Encountered error in tool execution: file does not exist");
        assert_eq!(out("run_command", json!({}), "total 12\n[exit code 0]", false)["output"], "Command exited with code 0.\n\nCommand output:\ntotal 12");
        assert_eq!(out("run_command", json!({}), "\n[exit code 1, ran 2s]", false)["output"], "Command exited with code 1.\n\nNo output from the command.");
        assert_eq!(out("run_command", json!({"IsDaemon": true}), "Started task 3.", false)["output"], "Tool is running as a background task with task id: 3");
        let moved = out("run_command", json!({}), "Output so far:\nbuilding\n\nThe command was still running after 10s (timeout 10s), so it was moved to the background: it is now task 4 and still running. Use TASK action=output with id 4 to read new output; you will be notified when it finishes.", false);
        assert!(moved["output"].as_str().unwrap().starts_with("Tool is running as a background task with task id: 4\n"), "{moved}");
        assert!(moved["output"].as_str().unwrap().ends_with("Output so far:\nbuilding"), "{moved}");
        assert_eq!(out("edit_file", json!({}), "Edited /b (1 replacement; line 3)", false)["output"], "Made 1 replacement in /b at line 3.");
        assert_eq!(out("edit_file", json!({}), "old_string not found in the file", true)["error"], "Encountered error in tool execution: target content not found in the file; the Target must exactly match existing file text, including whitespace");
        assert_eq!(out("write_file", json!({}), "Wrote /b (1 lines)", false)["output"], "Created file.");
        assert_eq!(out("manage_task", json!({"Action": "list"}), "id\ttime\tstatus\tcommand\n", false)["output"], "You have no background tasks.");
        assert_eq!(out("manage_task", json!({"Action": "status"}), "Invalid input: Missing required field `id`", true)["error"], "Encountered error in tool execution: Invalid input: Missing required field `TaskId`");
        assert!(out("manage_task", json!({"Action": "send_input"}), "Unknown tool manage_task", true)["error"].as_str().unwrap().contains("use list, status or kill"));
    }
}
