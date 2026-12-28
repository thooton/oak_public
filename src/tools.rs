// The agent's tools. Each returns the text sent back as the tool
// result; Err means the result is marked is_error.

use serde_json::{Value, json};
pub use crate::look::{Head, one_line};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, Weak};

mod defs;
pub use defs::{definitions_with_kits, definitions_with_policy, chat_definitions_for, kit_help_for, kit_of, kits_for, models_text};
pub(crate) use defs::available_kits;
mod image_search;
mod search;
pub use image_search::{count as image_count, images, wanted as wants_images};
pub use search::{parse_results as search_results, search};

pub const MAX_OUTPUT: usize = 30_000;
const MAX_READ_OUTPUT: usize = 100_000;

/// The lean toolset, on every system: NOTE and MONITOR are disabled,
/// WEB/TIME/PROGRESS/ACCOUNTS are kits, EXECUTE uses an optional
/// inactivity timeout (default 240s, hard check-in at 2x) and
/// `background: true`, and TASK offers `list`, `stop`, and `continue`.
/// (`false` is the classic toolset.)
pub const LEAN: bool = true;

/// Default EXECUTE inactivity timeout in seconds (`LEAN`).
pub const EXECUTE_TIMEOUT_DEFAULT: u64 = 240;

/// The longest TASK wait may wait, in seconds (classic).
#[allow(dead_code)]
pub const TASK_WAIT_MAX: u64 = 180;

/// The `summary` of EXECUTE and TASK new, which the user sees in place of
/// the command.
const SUMMARY: &str = "A short present-tense label shown to the user in place of the command, e.g. \"Run the unit tests\"";

/// The shell EXECUTE and TASK new run in, as their descriptions name it.
#[cfg(windows)]
const SHELL: (&str, &str) = ("Git Bash (Windows)", "Git Bash");
#[cfg(not(windows))]
const SHELL: (&str, &str) = ("bash", "bash");

/// The range of EXECUTE's `timeout`, in seconds (in the
/// classic toolset 0 moves the command to the background at once; in the
/// lean one `background: true` does).
pub const EXECUTE_TIMEOUT_MIN: u64 = if LEAN { 1 } else { 0 };
pub const EXECUTE_TIMEOUT_MAX: u64 = 550;

/// The longest AGENT wait may wait, in seconds.
pub const AGENT_WAIT_MAX: u64 = 900;

/// Tools only a session the user started has: a subagent can't ask the
/// user, name itself, start (stop, delete) agents of its own, schedule
/// conversations or set up progress meters.
pub const MAIN_ONLY: [&str; 11] =
    ["ASK", "SCHEDULE_ADD", "SCHEDULE_REMOVE", "AGENT_NEW", "AGENT_SET", "AGENT_PAUSE", "AGENT_RESUME", "AGENT_STOP", "AGENT_DELETE", "PROGRESS_SET", "PROGRESS_REMOVE"];

/// Of MAIN_ONLY, what a sub-orchestrator (a subagent started with
/// `can_spawn`) has too: managing agents of its own.
pub const SPAWNER_TOO: [&str; 6] = ["AGENT_NEW", "AGENT_SET", "AGENT_PAUSE", "AGENT_RESUME", "AGENT_STOP", "AGENT_DELETE"];

/// Whether a session may use tool `name`: `agent` for a subagent,
/// `spawner` for a sub-orchestrator. The browser's tools (`main_only`)
/// stay with the main session even for a sub-orchestrator.
pub fn allowed(name: &str, agent: bool, spawner: bool) -> bool {
    !agent || !main_only(name) || (spawner && SPAWNER_TOO.contains(&name))
}

/// Whether the WINDOW kit has a tool here (elsewhere it is instructions).
pub const WINDOW_TOOL: bool = cfg!(any(windows, target_os = "linux"));

/// Tools the model gets as one, picked by its `action`: (the tool, its
/// actions and the tool OAK runs for each). OAK runs, checks and shows
/// the calls by those names (`canonical`), so a conversation from before
/// the families carries on as it was.
const FAMILIES: &[(&str, &[(&str, &str)])] = &[
    ("TASK", &[("list", "TASK_LIST"), ("stop", "TASK_STOP")]),
    ("WEB", &[("search", "SEARCH"), ("fetch", "FETCH"), ("screenshot", "SCREENSHOT")]),
    ("TIME", &[("set", "TIME_SET"), ("change", "TIME_CHANGE"), ("stop", "TIME_STOP"), ("run", "TIME_RUN"), ("list", "TIME_LIST")]),
    ("PROGRESS", &[("set", "PROGRESS_SET"), ("remove", "PROGRESS_REMOVE")]),
    ("OAK", &[
        ("look", "OAK_LOOK"), ("show", "OAK_SHOW"), ("close", "OAK_CLOSE"), ("start", "OAK_START"), ("send", "OAK_SEND"), ("read", "OAK_READ"),
        ("stop", "OAK_STOP"), ("resume", "OAK_RESUME"), ("change", "OAK_CHANGE"), ("delete", "OAK_DELETE"), ("set", "OAK_SET"), ("volume", "OAK_VOLUME"), ("do", "OAK_DO"),
    ]),
    ("GOAL", &[("justify", "GOAL_JUSTIFICATION"), ("finish", "GOAL_FINISH")]),
    ("SWARM", &[
        ("status", "SWARM_STATUS"), ("models", "SWARM_MODELS"), ("add", "SWARM_ADD"), ("model", "SWARM_MODEL"), ("kill", "SWARM_KILL"), ("title", "SWARM_TITLE"),
        ("post", "SWARM_POST"), ("read", "SWARM_READ"), ("wait", "SWARM_WAIT"),
    ]),
    ("AGENT", &[("new", "AGENT_NEW"), ("send", "AGENT_SEND"), ("wait", "AGENT_WAIT"), ("list", "AGENT_LIST"), ("set", "AGENT_SET"), ("pause", "AGENT_PAUSE"), ("resume", "AGENT_RESUME"), ("stop", "AGENT_STOP"), ("delete", "AGENT_DELETE")]),
    ("BROWSER", &[
        ("open", "BROWSER_OPEN"), ("close", "BROWSER_CLOSE"), ("attach", "BROWSER_ATTACH"),
        ("screenshot", "BROWSER_SCREENSHOT"), ("act", "BROWSER_ACT"), ("help", "BROWSER_HELP"),
    ]),
    ("WINDOW", &[
        ("launch", "WINDOW_LAUNCH"), ("list", "WINDOW_LIST"), ("shot", "WINDOW_SHOT"),
        ("close", "WINDOW_CLOSE"), ("attach", "WINDOW_ATTACH"), ("detach", "WINDOW_DETACH"),
        ("start", "WINDOW_START"), ("act", "WINDOW_ACT"), ("help", "WINDOW_HELP"),
    ]),
];

/// TIME's earlier actions, which a conversation that learned them still
/// calls.
const OLD_TIME: &[(&str, &str)] = &[("heartbeat", "HEARTBEAT_START"), ("timer", "TIMER_START"), ("schedule", "SCHEDULE_ADD"), ("unschedule", "SCHEDULE_REMOVE")];

/// The tool OAK runs for `action` of `family`.
fn tool_of(family: &str, action: &str) -> Option<&'static str> {
    let old = if family == "TIME" { OLD_TIME } else { &[] };
    actions_of(family)?.iter().chain(old).find(|(a, _)| *a == action).map(|(_, tool)| *tool)
}

/// The actions of the family called `name`. HEARTBEAT is part of
/// TIME; a conversation that loaded it as a kit of its own still calls it.
fn actions_of(name: &str) -> Option<&'static [(&'static str, &'static str)]> {
    const HEARTBEAT: &[(&str, &str)] = &[("start", "HEARTBEAT_START"), ("stop", "HEARTBEAT_STOP")];
    FAMILIES.iter().find(|(f, _)| *f == name).map(|(_, a)| *a).or_else(|| (name == "HEARTBEAT").then_some(HEARTBEAT))
}

/// Whether `kit` is among the kits loaded: TIME is by its older name too.
pub(crate) fn kit_loaded(kits: &[String], kit: &str) -> bool {
    kits.iter().any(|k| k == kit || (kit == "TIME" && k == "HEARTBEAT"))
}

/// Display fallback for tools the lean toolset lacks, so older transcripts still
/// show them cleanly as `FAMILY action`.
fn legacy_family_of(tool: &str) -> Option<(&'static str, &'static str)> {
    Some(match tool {
        "TASK_NEW" => ("TASK", "new"),
        "TASK_GET_NEW_OUTPUT" => ("TASK", "output"),
        "TASK_WAIT" => ("TASK", "wait"),
        "TASK_CONTINUE" => ("TASK", "continue"),
        "TASK_DELETE" => ("TASK", "delete"),
        "NOTE_NEW" => ("NOTE", "new"),
        "NOTE_UPDATE" => ("NOTE", "update"),
        "NOTE_EDIT" => ("NOTE", "edit"),
        "NOTE_APPEND" => ("NOTE", "append"),
        "NOTE_DELETE" => ("NOTE", "delete"),
        "NOTE_LIST" => ("NOTE", "list"),
        "MONITOR_START" => ("MONITOR", "start"),
        "MONITOR_STOP" => ("MONITOR", "stop"),
        "MONITOR_LIST" => ("MONITOR", "list"),
        "HEARTBEAT_START" => ("TIME", "heartbeat"),
        "HEARTBEAT_STOP" => ("TIME", "stop"),
        "TIMER_START" => ("TIME", "timer"),
        "SCHEDULE_ADD" => ("TIME", "schedule"),
        "SCHEDULE_REMOVE" => ("TIME", "unschedule"),
        _ => return None,
    })
}

/// Tools individually switched off by the user. No entries means Oak's defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Policy(std::collections::BTreeSet<String>);

impl Policy {
    pub fn is_empty(&self) -> bool { self.0.is_empty() }

    pub fn allows(&self, name: &str) -> bool { !self.0.contains(name) }

    pub(crate) fn set(&mut self, name: &str, on: bool) {
        if on { self.0.remove(name); } else { self.0.insert(name.into()); }
    }

    pub(crate) fn refusal(&self, name: &str) -> Option<String> {
        (!self.allows(name)).then(|| format!("Blocked: {} is disabled in Allowed tools for this conversation.", shown_name(name)))
    }

    pub(crate) fn kit(&self, kit: &str) -> bool {
        self.allows(kit) && FAMILIES.iter().find(|(f, _)| *f == kit).is_none_or(|(_, actions)| {
            actions.iter().any(|(_, name)| self.allows(name))
        })
    }
}

/// Tools offered by the selected harness, grouped for the Allowed tools panel.
pub(crate) fn catalog(chat: bool, code: bool, basic: bool, agy: Option<&crate::antigravity::agy::Role>) -> std::collections::BTreeMap<String, Vec<(String, String)>> {
    let mut groups = std::collections::BTreeMap::<String, Vec<(String, String)>>::new();
    let mut add = |group: &str, key: &str, label: &str| {
        groups.entry(group.into()).or_default().push((key.into(), label.into()));
    };
    if let Some(role) = agy {
        for d in crate::antigravity::agy::declarations(role) {
            if let Some(name) = d["name"].as_str() {
                add("Antigravity", crate::antigravity::native::permission_name(name), name);
            }
        }
        return groups;
    }
    for d in defs::run_definitions(false, false, basic, true) {
        let Some(name) = d["name"].as_str() else { continue };
        // (The Oak agent's own kit isn't one to pick.)
        if (chat && !chat_allows(name)) || defs::kit_of(name, false) == Some(crate::overseer::kit::KIT) { continue; }
        if let Some((family, action)) = family_of(name) {
            add(family, name, action);
        } else {
            let group = match name {
                "READ" | "WRITE" | "EDIT" | "CD" => "Files and folders",
                "EXECUTE" => "Commands",
                "SEARCH" | "FETCH" => "Web",
                "LOAD" | "UNLOAD" => "Kits",
                _ => "Conversation",
            };
            add(group, name, name);
        }
    }
    if !chat && !basic {
        for (kit, _) in crate::mcp::kits() {
            add("MCP kits", &kit, &kit);
            if let Some(server) = crate::mcp::server_of_kit(&kit)
                && let Some(offer) = crate::mcp::offer(&server)
            {
                for (action, _) in crate::mcp::actions(&server, &offer) {
                    add(&kit, &crate::mcp::action_key(&kit, &action), &action);
                }
            }
        }
    }
    if code { add("Code Mode", "REPL", "REPL"); }
    groups
}

/// Whether a tool OAK runs is only for a session the user started: those
/// in MAIN_ONLY, and the browser's (it belongs to the conversation it
/// was opened in).
pub fn main_only(tool: &str) -> bool {
    MAIN_ONLY.contains(&tool) || tool.starts_with("BROWSER_")
}

/// The family a tool OAK runs belongs to, and its action there:
/// `TASK_WAIT` is TASK's `wait`.
fn family_of(tool: &str) -> Option<(&'static str, &'static str)> {
    FAMILIES.iter().find_map(|(family, actions)| actions.iter().find(|(_, t)| *t == tool).map(|(a, _)| (*family, *a)))
}

/// The tool OAK runs for a call, and its input: a family's call (`TASK`
/// with `"action": "wait"`) is the action's tool (TASK_WAIT), with the
/// action taken out of the input; any other call is as it came. Fails for
/// a family call without a known action.
pub fn canonical(name: &str, input: &Value) -> Result<(String, Value), String> {
    // A protocol's tool (BLENDER with an action): `crate::mcp`.
    if let Some(r) = crate::mcp::canonical(name, input) {
        return r;
    }
    let Some(actions) = actions_of(name) else {
        return Ok((name.to_string(), input.clone()));
    };
    let list = actions.iter().map(|(a, _)| *a).collect::<Vec<_>>().join(", ");
    let action = input["action"].as_str().map(|a| a.trim().to_lowercase());
    let Some(action) = action else {
        return Err(format!("Missing required field `action` (one of {list})"));
    };
    let Some(tool) = tool_of(name, &action) else {
        return Err(format!("Unknown action `{action}` for {name}: use one of {list}"));
    };
    let mut input = input.clone();
    if let Some(o) = input.as_object_mut() {
        o.remove("action");
    }
    Ok((tool.to_string(), input))
}

/// A kit's tool called through LOAD (`{"name": "BROWSER", "input": {...}}`,
/// where tools can't join the list mid-conversation: `crate::prefix`): the
/// kit's tool and its input. For showing and naming such calls as the tool
/// they run (the transcript, which results context clearing keeps); running
/// them stays LOAD's, which checks the kit is loaded.
fn through_load<'a>(name: &str, input: &'a Value) -> Option<(String, &'a Value)> {
    if name != "LOAD" {
        return None;
    }
    let inner = input.get("input").filter(|v| v.is_object())?;
    let kit = input["name"].as_str()?.trim();
    if kit.eq_ignore_ascii_case(crate::agent::advisor::KIT) {
        return Some((crate::agent::advisor::SEND_TOOL.into(), inner));
    }
    if LEAN && kit.eq_ignore_ascii_case("ACCOUNTS") {
        return Some(("ACCOUNTS".into(), inner));
    }
    if let Some(f) = FAMILIES.iter().map(|(f, _)| *f).find(|f| f.eq_ignore_ascii_case(kit) && defs::kits_for(false).contains(f)) {
        return Some((f.to_string(), inner));
    }
    // A protocol's tool, called as its family is (not an older Oak's
    // {"tool", "arguments"}, which LOAD still runs).
    let family = crate::mcp::family_of_name(kit);
    (inner.get("action").is_some() && crate::mcp::is_family(&family)).then_some((family, inner))
}

/// The tool a call runs as (`canonical`'s name), without copying its
/// input: a family's call as its action's tool, any other (or a family
/// call without a known action) as it is named.
pub fn canonical_name<'a>(name: &'a str, input: &Value) -> &'a str {
    if let Some((kit, inner)) = through_load(name, input) {
        if kit == "ACCOUNTS" {
            return "ACCOUNTS";
        }
        // (A protocol's tool through LOAD stays LOAD here.)
        return FAMILIES.iter().find(|(f, _)| *f == kit).map_or(name, |(f, _)| canonical_name(f, inner));
    }
    let action = input["action"].as_str().map(|a| a.trim().to_lowercase());
    action.and_then(|action| tool_of(name, &action)).unwrap_or(name)
}

/// Whether a call only reads: it changes nothing on this machine or
/// elsewhere, so a reply's read-only calls may run at the same time as each
/// other. Every other call (a write, a command, the browser, window, MCP, a
/// list that isn't here, an unknown or malformed name) runs on its own, in
/// the order the calls were made: fail closed (`agent::tool_calls::waits_for`).
pub fn read_only(name: &str, input: &Value) -> bool {
    matches!(
        canonical_name(name, input),
        "READ"
            | "SEARCH"
            | "FETCH"
            | "DISPLAY"
            | "ACCOUNTS"
            | "TASK_LIST"
            | "AGENT_LIST"
            | "NOTE_LIST"
            | "SWARM_STATUS"
            | "SWARM_MODELS"
            | "SWARM_READ"
            | "MONITOR_LIST"
            | "BROWSER_HELP"
            | "OAK_LOOK"
            | "OAK_READ"
    )
}

/// A call as OAK runs and shows it, without copying a call that isn't a
/// family's (`canonical`; a family call whose action hasn't streamed in
/// yet, or is wrong, stays as it is).
pub fn canonical_cow<'a>(name: &'a str, input: &'a Value) -> (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, Value>) {
    use std::borrow::Cow;
    if let Some((kit, inner)) = through_load(name, input) {
        let (n, i) = canonical_cow(&kit, inner);
        return (Cow::Owned(n.into_owned()), Cow::Owned(i.into_owned()));
    }
    if (FAMILIES.iter().any(|(f, _)| *f == name) || crate::mcp::is_family(name))
        && let Ok((n, i)) = canonical(name, input)
    {
        return (Cow::Owned(n), Cow::Owned(i));
    }
    (Cow::Borrowed(name), Cow::Borrowed(input))
}

/// A tool OAK runs as the transcript names it: a family's as the family and
/// action ("TASK wait" for TASK_WAIT, also in conversations from before the
/// families), any other as it is.
pub fn shown_name(tool: &str) -> String {
    match family_of(tool).or_else(|| legacy_family_of(tool)) {
        Some((family, action)) => format!("{family} {action}"),
        None => match crate::mcp::split(tool) {
            Some((family, action)) => format!("{family} {action}"),
            None => tool.to_string(),
        },
    }
}

/// How a call of a tool OAK runs is named to the model, e.g. `TASK
/// action=continue` for TASK_CONTINUE, `READ` for READ.
pub fn call_name(tool: &str) -> String {
    match family_of(tool).or_else(|| legacy_family_of(tool)) {
        Some((family, action)) => format!("{family} action={action}"),
        None => match crate::mcp::split(tool) {
            Some((family, action)) => format!("{family} action={action}"),
            None => tool.to_string(),
        },
    }
}

/// The names of Oak's own tools as the model gets them (families as one),
/// which a protocol's tool can't take.
pub fn tool_names() -> Vec<String> {
    let mut names: Vec<String> = defs::run_definitions(false, false, false, true).iter().filter_map(|d| d["name"].as_str()).filter(|n| family_of(n).is_none()).map(str::to_string).collect();
    names.extend(FAMILIES.iter().map(|(f, _)| f.to_string()));
    names.push("WINDOW".into());
    names
}

/// The tools of a session the user started, or (`agent`) of a subagent,
/// as the model gets them.
#[cfg(test)]
pub fn definitions(agent: bool) -> Value {
    definitions_as(agent, false, false, false)
}

/// What a plugin's model gets (`local::basic_tools`): the basics for simple
/// jobs, with no kits. No notes, heartbeats, progress meters or subagents (a
/// subagent on one keeps AGENT to write to the main session and its
/// siblings), no SCREENSHOT or SEARCH's images; GOAL only while a goal is
/// set, so that one can be finished.
pub const BASIC_TOOLS: [&str; 11] = [
    "READ", "WRITE", "EDIT", "EXECUTE", "CD", "TASK_LIST", "TASK_STOP", "SEARCH", "FETCH", "ASK", "DISPLAY",
];
/// All a chat (`store::Conversation::chat`) has: the web and the
/// conversation itself. Nothing that reaches the user's files or runs
/// anything on the machine (no file, command, task, browser, window,
/// screenshot, subagent, heartbeat or goal tool, no LOAD), so neither
/// directly nor through another tool or agent. The model is given only
/// these (`defs::chat_definitions`) and any other call is refused
/// (`chat_allows`).
pub const CHAT_TOOLS: [&str; 3] = ["SEARCH", "FETCH", "ASK"];
/// Whether a chat may run the tool OAK runs as `name` (`CHAT_TOOLS`).
pub fn chat_allows(name: &str) -> bool {
    CHAT_TOOLS.contains(&name)
}

const GOAL_TOOLS: [&str; 2] = ["GOAL_JUSTIFICATION", "GOAL_FINISH"];

/// The tools the model gets: those OAK runs, with each family's as one
/// tool. `basic`: a model with the basic tools only
/// (`BASIC_TOOLS`); `goal`: the session has a goal.
/// `agent`: a subagent; `spawner`: a sub-orchestrator (AGENT_NEW `can_spawn`).
/// Every kit's tools included.
#[cfg(test)]
pub fn definitions_as(agent: bool, spawner: bool, basic: bool, goal: bool) -> Value {
    Value::Array(defs::definitions_as(agent, spawner, basic, goal))
}

/// The most files one DISPLAY call shows.
const DISPLAY_MAX: usize = 10;
/// The start of a text file that DISPLAY shows: this many lines at most...
const DISPLAY_LINES: usize = 40;
/// ...and this many characters.
const DISPLAY_CHARS: usize = 8_000;

/// DISPLAY: the files as the chat shows them (kept with the result, under
/// `_oak_display`, never sent), and the confirmation for the model. Each
/// is `{path, name, bytes}` plus `image` (an image block) for an image,
/// `video` (`{size: [w, h]}`) for a video that can be played here or
/// `text` and `lines` for a text file. Files that can't be read are named
/// in the confirmation; with none readable, it fails.
pub fn display(folder: &Path, input: &Value) -> Result<(String, Vec<Value>), String> {
    let paths: Vec<&str> = input["paths"].as_array().into_iter().flatten().filter_map(|p| p.as_str()).filter(|p| !p.trim().is_empty()).collect();
    if paths.is_empty() || paths.len() > DISPLAY_MAX {
        return Err(format!("Give 1 to {DISPLAY_MAX} paths."));
    }
    let (mut shown, mut said, mut failed) = (vec![], vec![], vec![]);
    for p in paths {
        let path = resolve(folder, p.trim());
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        let bytes = match std::fs::metadata(&path) {
            Ok(m) if !m.is_file() => Err("it is not a regular file".to_string()),
            Ok(m) if crate::video::is_video_path(&path) => {
                // A video stays in its file, even when we can't play it.
                if let Err(e) = std::fs::File::open(&path) {
                    failed.push(format!("{}: {e}", path.display()));
                    continue;
                }
                let mut file = json!({"path": path.display().to_string(), "name": name, "bytes": m.len()});
                match crate::video::probe(&path) {
                    Ok(v) => {
                        let (w, h) = v.size;
                        let length = if v.length > 0.0 { format!(", {:.1} s", v.length) } else { String::new() };
                        said.push(format!("{} (video, {w}x{h}{length})", path.display()));
                        file["video"] = json!({"size": [w, h]});
                    }
                    Err(_) => said.push(format!("{} (a link that opens it)", path.display())),
                }
                shown.push(file);
                continue;
            }
            _ => std::fs::read(&path).map_err(|e| e.to_string()),
        };
        let bytes = match bytes {
            Ok(b) => b,
            Err(e) => {
                failed.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let mut file = json!({"path": path.display().to_string(), "name": name, "bytes": bytes.len()});
        let image = (crate::images::is_image_path(&path) || image::guess_format(&bytes).is_ok()).then(|| crate::images::from_bytes(&bytes).ok()).flatten();
        if let Some(img) = image {
            said.push(format!("{} (image, {}x{})", path.display(), img.width, img.height));
            file["image"] = img.block();
        } else if let Some(text) = decode_text(&bytes) {
            let lines = text.lines().count();
            let mut preview: String = text.lines().take(DISPLAY_LINES).collect::<Vec<_>>().join("\n");
            if preview.len() > DISPLAY_CHARS {
                preview.truncate(preview.floor_char_boundary(DISPLAY_CHARS));
            }
            said.push(format!("{} (text, {lines} lines; the user sees the start)", path.display()));
            file["text"] = json!(preview);
            file["lines"] = json!(lines);
        } else {
            said.push(format!("{} (a link that opens it)", path.display()));
        }
        shown.push(file);
    }
    if shown.is_empty() {
        return Err(format!("Nothing shown: {}", failed.join("; ")));
    }
    let mut out = format!("Shown to the user in the chat: {}.", said.join(", "));
    if !failed.is_empty() {
        out += &format!(" Not shown (couldn't read them): {}.", failed.join("; "));
    }
    Ok((out, shown))
}

/// Checks a tool input (which streamed in unvalidated) against its schema.
/// A family's call (`TASK` with an action) is checked as the action's
/// tool (`canonical`).
pub fn validate(name: &str, input: &Value) -> Result<(), String> {
    let (name, input) = canonical(name, input)?;
    let (name, input) = (name.as_str(), &input);
    let defs = defs::run_definitions(false, false, false, false);
    let def = defs.iter().find(|d| d["name"] == name).ok_or(format!("Unknown tool {name}"))?;
    let schema = &def["input_schema"];
    let obj = input.as_object().ok_or("Input must be an object")?;
    for r in schema["required"].as_array().unwrap() {
        if !obj.contains_key(r.as_str().unwrap()) {
            return Err(format!("Missing required field `{}`", r.as_str().unwrap()));
        }
    }
    if LEAN && name == "EXECUTE" {
        let action = match obj.get("action") {
            None => None,
            Some(v) => match v.as_str().map(|s| s.trim().to_ascii_lowercase()) {
                Some(a) if matches!(a.as_str(), "run" | "continue" | "stop") => Some(a),
                _ => return Err("Field `action` must be \"run\", \"continue\", or \"stop\"".into()),
            },
        };
        if matches!(action.as_deref(), Some("continue" | "stop")) {
            if !obj.contains_key("id") {
                return Err("Missing required field `id`".into());
            }
        } else {
            for r in ["command", "summary"] {
                if !obj.contains_key(r) {
                    return Err(format!("Missing required field `{r}`"));
                }
            }
        }
    }
    for (k, v) in obj {
        let p = &schema["properties"][k];
        let ty = p["type"].as_str().unwrap_or("");
        let ok = match ty {
            "string" => v.is_string(),
            "integer" => v.is_i64() || v.is_u64(),
            "boolean" => v.is_boolean(),
            "array" => v.as_array().is_some_and(|a| match p["items"]["type"].as_str() {
                Some("object") => a.iter().all(|x| x.is_object()),
                _ => a.iter().all(|x| x.is_string()),
            }),
            _ => true,
        };
        if !ok {
            return Err(format!("Field `{k}` must be a {ty}"));
        }
    }
    Ok(())
}

/// Names other agents' file tools give the fields of OAK's: (tool, OAK's
/// name, others).
const ALIASES: &[(&str, &str, &[&str])] = &[
    ("READ", "path", &["file_path", "filePath"]),
    ("WRITE", "path", &["file_path", "filePath"]),
    ("WRITE", "content", &["file_text"]),
    ("EDIT", "path", &["file_path", "filePath"]),
    ("EDIT", "old_string", &["old_str", "oldText", "old_text"]),
    ("EDIT", "new_string", &["new_str", "newText", "new_text"]),
    ("EDIT", "replace_all", &["replaceAll"]),
];

/// Fixes the slips models make in a call's input, as it arrives (before
/// it is shown, ordered by `waves` and checked by `validate`): field names
/// from other agents' file tools (`file_path`, `old_str`, `oldText`, …),
/// and values of the wrong shape that are unambiguous: an array sent as
/// JSON text or as its lone item, an object sent as JSON text,
/// "true"/"false" for a boolean, digits in a string for an integer, a
/// number for a string. A kit's tool called through LOAD gets the same for
/// its `input`, as that tool. Fields given as null
/// are taken out, at any depth: no tool tells null from leaving a field
/// out, and models write it for those they skip (some providers' schemas
/// ask for every field: `openrouter::sail_schema`).
pub fn repair(name: &str, mut input: Value) -> Value {
    drop_nulls(&mut input);
    let defs = defs::run_definitions(false, false, false, false);
    // A family's call is repaired as its action's tool (its `action` kept).
    let name = canonical(name, &input).map(|(n, _)| n).unwrap_or_else(|_| name.to_string());
    let name = name.as_str();
    let Some(def) = defs.iter().find(|d| d["name"] == name) else {
        return input;
    };
    let props = &def["input_schema"]["properties"];
    if let Some(obj) = input.as_object_mut() {
        for (tool, field, others) in ALIASES {
            if *tool == name
                && !obj.contains_key(*field)
                && let Some(v) = others.iter().find_map(|k| obj.remove(*k))
            {
                obj.insert(field.to_string(), v);
            }
        }
        for (k, v) in obj.iter_mut() {
            let p = &props[k.as_str()];
            let objects = p["items"]["type"] == "object";
            let fixed = match (p["type"].as_str(), &*v) {
                (Some("array"), Value::String(s)) => match serde_json::from_str::<Value>(s) {
                    Ok(a @ Value::Array(_)) => Some(a),
                    Ok(o @ Value::Object(_)) if objects => Some(json!([o])),
                    _ if !objects => Some(json!([s])),
                    _ => None,
                },
                (Some("array"), Value::Object(_)) if objects => Some(json!([v])),
                (Some("boolean"), Value::String(s)) => match s.trim() {
                    "true" => Some(json!(true)),
                    "false" => Some(json!(false)),
                    _ => None,
                },
                (Some("object"), Value::String(s)) => serde_json::from_str::<Value>(s).ok().filter(Value::is_object),
                (Some("integer"), Value::String(s)) => s.trim().parse::<i64>().ok().map(|n| json!(n)),
                (Some("string"), Value::Number(n)) => Some(json!(n.to_string())),
                _ => None,
            };
            if let Some(f) = fixed {
                *v = f;
            }
        }
    }
    // A kit's tool called through LOAD: its input repaired as that tool's,
    // as it would be called directly.
    if let Some((kit, _)) = through_load(name, &input) {
        let inner = input["input"].take();
        input["input"] = repair(&kit, inner);
    }
    input
}

/// `v` without the null fields of the objects in it.
fn drop_nulls(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|_, x| !x.is_null());
            o.values_mut().for_each(drop_nulls);
        }
        Value::Array(a) => a.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

/// A path, resolved against the working folder and with native separators
/// throughout, so messages don't show a mix like `C:\\oak\\src/main.rs`.
pub fn resolve(folder: &Path, p: &str) -> PathBuf {
    let p = PathBuf::from(native_seps(p));
    if p.is_absolute() { p } else { folder.join(p) }
}

/// The folder CD names, from working folder `folder`: `~` is the home
/// folder (`home`), an MSYS drive path (`/c/Users`) is a Windows one on
/// Windows, a relative path is joined to `folder`, and `.` and `..` are
/// taken out (without following links, so the path stays as named).
pub fn folder_path(folder: &Path, typed: &str, home: &Path) -> PathBuf {
    let mut typed = typed.trim().to_string();
    if cfg!(windows) {
        let b = typed.as_bytes();
        if b.len() >= 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && (b.len() == 2 || b[2] == b'/') {
            typed = format!("{}:/{}", (b[1] as char).to_ascii_uppercase(), &typed[b.len().min(3)..]);
        }
    }
    let p = crate::instructions::expand_home(&native_seps(&typed), home);
    let p = if p.is_absolute() { p } else { folder.join(p) };
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// `p` with Windows separators on Windows; as it is elsewhere, where a
/// backslash can be part of a name.
pub fn native_seps(p: &str) -> String {
    if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() }
}

/// A path as a key for telling files apart: Windows paths ignore case,
/// Linux ones don't.
pub fn path_key(p: &Path) -> String {
    let s = p.display().to_string();
    if cfg!(windows) { s.to_lowercase() } else { s }
}

/// How a text file is stored on disk.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    /// UTF-16 files are recognised by their byte order mark.
    fn sniff(bytes: &[u8]) -> Encoding {
        match bytes {
            [0xFF, 0xFE, ..] => Encoding::Utf16Le,
            [0xFE, 0xFF, ..] => Encoding::Utf16Be,
            _ => Encoding::Utf8,
        }
    }

    fn units(self, bytes: &[u8]) -> Vec<u16> {
        let be = self == Encoding::Utf16Be;
        bytes[2..].chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect()
    }

    /// Strict decoding, for files that will be written back.
    fn decode(self, bytes: &[u8]) -> Result<String, &'static str> {
        match self {
            Encoding::Utf8 => String::from_utf8(bytes.to_vec()).map_err(|_| "the file is not valid UTF-8"),
            _ => String::from_utf16(&self.units(bytes)).map_err(|_| "the file is not valid UTF-16"),
        }
    }

    /// The bytes to store, with the byte order mark for UTF-16.
    fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Encoding::Utf8 => text.as_bytes().to_vec(),
            Encoding::Utf16Le => [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
            Encoding::Utf16Be => [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
        }
    }
}

/// Decodes file bytes for display: UTF-16 with a BOM is converted, anything
/// else goes through lossy UTF-8. None means the file looks binary.
fn decode_text(bytes: &[u8]) -> Option<String> {
    match Encoding::sniff(bytes) {
        Encoding::Utf8 if bytes[..bytes.len().min(8192)].contains(&0) => None,
        Encoding::Utf8 => Some(String::from_utf8_lossy(bytes).into_owned()),
        enc => Some(String::from_utf16_lossy(&enc.units(bytes))),
    }
}

/// `decode_text` for bytes already owned: a UTF-8 file is kept as one
/// string, not copied again.
fn decode_owned(bytes: Vec<u8>) -> Option<String> {
    match Encoding::sniff(&bytes) {
        Encoding::Utf8 if bytes[..bytes.len().min(8192)].contains(&0) => None,
        Encoding::Utf8 => Some(match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        }),
        enc => Some(String::from_utf16_lossy(&enc.units(&bytes))),
    }
}

pub use oak_core::text::ellipsize;

/// A command's output longer than this many characters is saved to a file
/// and replaced by its path and a preview (Claude Code's threshold).
pub const PERSIST_CHARS: usize = 50_000;

/// How much of a saved result the preview shows, in bytes.
const PREVIEW_BYTES: usize = 2_000;

/// True when `out` is too long to send as it is (see `persist`).
pub fn too_large(out: &str) -> bool {
    out.len() > PERSIST_CHARS && out.chars().nth(PERSIST_CHARS).is_some()
}

/// Saves `out` as `dir/tool_results/N.txt`, N the first number from 1 with no
/// such file (it never overwrites one), and returns what the model gets
/// instead: the file's path and size and the first PREVIEW_BYTES of it (cut
/// at a line end when one is in its second half), as Claude Code words it.
/// If it can't be saved, its head and tail.
pub fn persist(out: &str, dir: &Path) -> String {
    let Some(path) = save_new(dir, out.as_bytes()) else {
        return clip(out);
    };
    let mut preview = &out[..out.floor_char_boundary(PREVIEW_BYTES)];
    if let Some(nl) = preview.rfind('\n').filter(|&nl| nl > PREVIEW_BYTES / 2) {
        preview = &preview[..nl];
    }
    let more = if preview.len() < out.len() { "\n..." } else { "" };
    format!(
        "<persisted-output>\nOutput too large ({}). Full output saved to: {}\n\nPreview (first 2KB):\n{preview}{more}\n</persisted-output>",
        file_size(out.len()),
        path.display()
    )
}

/// Writes `bytes` to the first `dir/tool_results/N.txt` (N from 1) that
/// doesn't exist yet. Each name is claimed with create_new, so two calls at
/// once get different files and none is overwritten.
fn save_new(dir: &Path, bytes: &[u8]) -> Option<PathBuf> {
    use std::io::Write;
    let dir = dir.join("tool_results");
    std::fs::create_dir_all(&dir).ok()?;
    for n in 1u64.. {
        let path = dir.join(format!("{n}.txt"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => return f.write_all(bytes).ok().map(|_| path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// A size as Claude Code shows it: "512 bytes", "108.5KB", "2.3MB".
fn file_size(bytes: usize) -> String {
    let one = |x: f64, unit: &str| format!("{}{unit}", format!("{x:.1}").trim_end_matches(".0"));
    match bytes {
        b if b < 1024 => format!("{b} bytes"),
        b if b < 1024 * 1024 => one(b as f64 / 1024.0, "KB"),
        b => one(b as f64 / (1024.0 * 1024.0), "MB"),
    }
}

/// Keeps the head and tail of long output.
pub fn clip(s: &str) -> String {
    if s.len() <= MAX_OUTPUT {
        return s.to_string();
    }
    let head = &s[..s.floor_char_boundary(MAX_OUTPUT / 2)];
    let tail = &s[s.ceil_char_boundary(s.len() - MAX_OUTPUT / 2)..];
    format!("{head}\n\n[… {} characters omitted …]\n\n{tail}", s.len() - head.len() - tail.len())
}

pub fn read(folder: &Path, input: &Value) -> Result<String, String> {
    read_file(folder, input, Some(MAX_READ_OUTPUT))
}

/// Quick sends file results over its own transport; keep its smaller output budget.
pub(crate) fn read_for_quick(folder: &Path, input: &Value) -> Result<String, String> {
    read_file(folder, input, None)
}

fn read_file(folder: &Path, input: &Value, page_bytes: Option<usize>) -> Result<String, String> {
    let path = resolve(folder, input["path"].as_str().unwrap());
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = bytes.len();
    let text = decode_owned(bytes)
        .ok_or_else(|| format!("{} looks like a binary file ({len} bytes), so it isn't shown. Inspect it with EXECUTE (e.g. `xxd`, `file`).", path.display()))?;
    let offset = input["offset"].as_u64().unwrap_or(1).max(1) as usize;
    let limit = input["limit"].as_u64().unwrap_or(2000) as usize;
    read_text(&text, offset, limit, page_bytes)
}

/// The lines `offset..offset + limit` of `text`, numbered like a file, with
/// a note on how to read on. The lines are not collected first: a long
/// file is only walked while its lines are needed.
fn read_text(text: &str, offset: usize, limit: usize, page_bytes: Option<usize>) -> Result<String, String> {
    use std::fmt::Write as _;
    if text.is_empty() {
        return Ok("(empty file)".into());
    }
    // `str::lines` ends at a final newline and has no empty line after it.
    let total = memchr::memchr_iter(b'\n', text.as_bytes()).count() + usize::from(!text.ends_with('\n'));
    if offset > total {
        return Err(format!("Offset {offset} is past the end of the file, which has {total} lines."));
    }
    let mut out = String::with_capacity(page_bytes.unwrap_or(MAX_OUTPUT).min(1 << 20));
    let mut shown_end = offset - 1;
    for (i, line) in text.lines().enumerate().skip(offset - 1).take(limit) {
        let line = if line.len() > 2000 { &line[..line.floor_char_boundary(2000)] } else { line };
        let num = i + 1;
        let need = (num.ilog10() as usize + 1).max(6) + 1 + line.len() + 1;
        if page_bytes.is_some_and(|max| out.len() + need > max) {
            break;
        }
        let _ = writeln!(out, "{num:>6}\t{line}");
        shown_end = num;
    }
    if shown_end < total {
        let _ = write!(out, "\n[{} more lines; use offset {} to continue]", total - shown_end, shown_end + 1);
    }
    Ok(if page_bytes.is_some() { out } else { clip(&out) })
}

/// The file a path names, however it is named (through a symlink, `..`,
/// or a folder that is a link), even when it doesn't exist yet.
fn real_path(path: &Path) -> PathBuf {
    let (mut p, mut rest) = (path, vec![]);
    loop {
        if let Ok(real) = std::fs::canonicalize(p) {
            return rest.iter().rev().fold(real, |acc, name| acc.join(name));
        }
        match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                p = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// A lock per file, held by WRITE and EDIT from reading the file to
/// writing it, so that two agents (or an agent and a subagent) changing
/// one file at once can't interleave and lose one change. The calls of a
/// single reply are already put in order by the tool batch (`agent::tool_calls`).
fn file_lock(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<String, Weak<Mutex<()>>>>> = LazyLock::new(Default::default);
    let key = path_key(&real_path(path));
    let mut locks = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    locks.retain(|_, l| l.strong_count() > 0);
    if let Some(l) = locks.get(&key).and_then(Weak::upgrade) {
        return l;
    }
    let l = Arc::new(Mutex::new(()));
    locks.insert(key, Arc::downgrade(&l));
    l
}

pub fn write(folder: &Path, input: &Value) -> Result<String, String> {
    let path = resolve(folder, input["path"].as_str().unwrap());
    let lock = file_lock(&path);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let content = input["content"].as_str().unwrap();
    // Overwriting a UTF-16 file keeps it UTF-16.
    let enc = std::fs::read(&path).map(|b| Encoding::sniff(&b)).unwrap_or(Encoding::Utf8);
    std::fs::write(&path, enc.encode(content)).map_err(|e| format!("{}: {e}", path.display()))?;
    let note = if enc == Encoding::Utf8 { "" } else { ", kept as UTF-16" };
    Ok(format!("Wrote {} ({} lines{note})", path.display(), content.lines().count()))
}

pub fn edit(folder: &Path, input: &Value) -> Result<String, String> {
    let path = resolve(folder, input["path"].as_str().unwrap());
    let lock = file_lock(&path);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let enc = Encoding::sniff(&bytes);
    let text = enc.decode(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let (old, new) = (input["old_string"].as_str().unwrap(), input["new_string"].as_str().unwrap());
    if old.is_empty() {
        return Err("old_string is empty".into());
    }
    if old == new {
        return Err("old_string and new_string are the same".into());
    }
    let all = input["replace_all"].as_bool().unwrap_or(false);
    let take = if all { usize::MAX } else { 1 };
    // Files with CRLF endings: match the model's LF text against them too.
    let crlf = !text.contains(old) && text.contains("\r\n") && text.contains(&old.replace('\n', "\r\n"));
    let (exact_old, exact_new) = if crlf { (old.replace('\n', "\r\n"), new.replace('\n', "\r\n")) } else { (old.to_string(), new.to_string()) };
    let count = text.matches(&exact_old).count();
    let (spans, new, loose) = if count > 0 {
        if count > 1 && !all {
            return Err(format!("old_string appears {count} times; add context to make it unique or set replace_all"));
        }
        let spans: Vec<(usize, usize)> = text.match_indices(&exact_old).take(take).map(|(i, m)| (i, i + m.len())).collect();
        (spans, exact_new, false)
    } else {
        // Not there as it is: try again ignoring trailing whitespace and
        // reading typographic quotes, dashes and spaces as ASCII ones.
        let spans = loose_find(&text, old);
        match spans.len() {
            0 => return Err("old_string not found in the file".into()),
            n if n > 1 && !all => {
                return Err(format!(
                    "old_string isn't in the file exactly, and appears {n} times when trailing whitespace is ignored and curly quotes, Unicode dashes and special spaces are read as ASCII; add context to make it unique or set replace_all"
                ));
            }
            _ => {}
        }
        let lf = new.replace("\r\n", "\n");
        let new = if text.contains("\r\n") { lf.replace('\n', "\r\n") } else { lf };
        (spans.into_iter().take(take).collect(), new, true)
    };
    let out = splice(&text, &spans, &new);
    if out == text {
        return Err("The edit leaves the file unchanged.".into());
    }
    std::fs::write(&path, enc.encode(&out)).map_err(|e| e.to_string())?;
    let n = spans.len();
    let mut msg = format!("Edited {} ({n} replacement{}; {})", path.display(), crate::plural(n), line_ranges(&edited_lines(&text, &spans, &new)));
    if loose {
        msg.push_str(
            "\nold_string matched only once trailing whitespace was ignored and curly quotes, Unicode dashes and special spaces were read as ASCII ones. \
             Only the matched text was replaced; the rest of the file is as it was.",
        );
    }
    Ok(msg)
}

/// `text` with each span (start, end, in order, apart) replaced by `new`.
fn splice(text: &str, spans: &[(usize, usize)], new: &str) -> String {
    let (mut out, mut last) = (String::with_capacity(text.len()), 0);
    for &(a, b) in spans {
        out.push_str(&text[last..a]);
        out.push_str(new);
        last = b;
    }
    out.push_str(&text[last..]);
    out
}

/// How the loose match reads a character: typographic quotes, dashes and
/// spaces as their ASCII counterparts.
fn loosen(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
        '\u{201C}'..='\u{201F}' => '"',
        '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
        '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => ' ',
        c => c,
    }
}

/// `text` read loosely (each line without its trailing whitespace, CRLF
/// as LF, characters through `loosen`), and for each character of that
/// where it came from in `text`: (start in the loose text, start and end
/// in `text`). A newline stands for the whitespace that ended its line
/// and the line ending.
fn loose(text: &str) -> (String, Vec<(usize, usize, usize)>) {
    let (mut out, mut map, mut at) = (String::new(), vec![], 0);
    for line in text.split_inclusive('\n') {
        let body = line.strip_suffix('\n').unwrap_or(line);
        let kept = body.trim_end();
        for (i, c) in kept.char_indices() {
            map.push((out.len(), at + i, at + i + c.len_utf8()));
            out.push(loosen(c));
        }
        if body.len() < line.len() {
            map.push((out.len(), at + kept.len(), at + line.len()));
            out.push('\n');
        }
        at += line.len();
    }
    (out, map)
}

/// Where `old` is in `text` when both are read loosely: spans of `text`,
/// in order. Each covers just what matched, so the rest of the lines it
/// touches stays as it is.
fn loose_find(text: &str, old: &str) -> Vec<(usize, usize)> {
    let (hay, map) = loose(text);
    let needle = loose(old).0;
    if needle.is_empty() {
        return vec![];
    }
    hay.match_indices(&needle)
        .map(|(s, m)| {
            let first = map.partition_point(|c| c.0 < s);
            let last = map.partition_point(|c| c.0 < s + m.len()) - 1;
            (map[first].1, map[last].2)
        })
        .collect()
}

/// Where replacing the spans of `text` with `new` puts each in the edited
/// file: (first line, last line), from 1.
fn edited_lines(text: &str, spans: &[(usize, usize)], new: &str) -> Vec<(usize, usize)> {
    // Lines the new text spans (a deletion still marks the line it was on).
    let span = new.trim_end_matches('\n').matches('\n').count();
    let (mut out, mut line, mut last) = (vec![], 1, 0);
    for &(a, b) in spans {
        // Lines before this match in the edited file: those before it in
        // the original, plus what earlier replacements added or removed.
        line += text[last..a].matches('\n').count();
        out.push((line, line + span));
        line += new.matches('\n').count();
        last = b;
    }
    out
}

/// "line 5", "lines 5–9", or several, at most five ("…" after).
fn line_ranges(r: &[(usize, usize)]) -> String {
    let one = |&(a, b): &(usize, usize)| if a == b { a.to_string() } else { format!("{a}–{b}") };
    let mut parts: Vec<String> = r.iter().take(5).map(one).collect();
    if r.len() > 5 {
        parts.push("…".into());
    }
    let single = r.len() == 1 && r[0].0 == r[0].1;
    format!("{} {}", if single { "line" } else { "lines" }, parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_fits_a_long_briefing_on_one_page() {
        let line = "x".repeat(320);
        let text = format!("{line}\n").repeat(145);
        assert!(text.len() > MAX_OUTPUT);
        let out = read_text(&text, 1, 2000, Some(MAX_READ_OUTPUT)).unwrap();
        let expected: String = (1..=145).map(|i| format!("{i:>6}\t{line}\n")).collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn read_pages_resume_at_the_first_unshown_line() {
        let line = "é".repeat(160);
        let text = format!("{line}\n").repeat(400);
        let out = read_text(&text, 1, 2000, Some(MAX_READ_OUTPUT)).unwrap();
        let (body, _) = out.split_once("\n\n[").unwrap();
        let next = body.lines().count() + 1;
        assert_eq!(next, 305);
        assert!(out.ends_with("[96 more lines; use offset 305 to continue]"));
        let rest = read_text(&text, next, 2000, Some(MAX_READ_OUTPUT)).unwrap();
        let expected: String = (1..=400).map(|i| format!("{i:>6}\t{line}\n")).collect();
        assert_eq!(format!("{body}\n{rest}"), expected);
    }

    /// SEARCH is one tool for pages and images: a search for pages still
    /// checks as before, one image in full needs no queries (its number
    /// may come as a number), and a model with the
    /// basic tools gets it without them.
    #[test]
    fn search_takes_images_too() {
        assert!(validate("SEARCH", &json!({"objective": "x", "queries": ["x"], "page": 2})).is_ok());
        assert!(validate("SEARCH", &json!({"queries": ["x"], "images": true, "max_results": 24})).is_ok());
        let image = repair("SEARCH", json!({"image": 14}));
        assert_eq!(image, json!({"image": "14"}));
        assert!(validate("SEARCH", &image).is_ok() && wants_images(&image));
        assert!(validate("SEARCH", &json!({"images": "yes"})).is_err());
        let name = if LEAN { "WEB" } else { "SEARCH" };
        let search = |basic: bool| definitions_as(false, false, basic, false).as_array().unwrap().iter().find(|d| d["name"] == name).cloned().unwrap();
        let (full, basic) = (search(false), search(true));
        assert!(full["input_schema"]["properties"]["image"].is_object() && full["description"].as_str().unwrap().contains("`images`"));
        assert_eq!(full["input_schema"]["required"], if LEAN { json!(["action"]) } else { json!([]) });
        assert!(basic["input_schema"]["properties"]["images"].is_null() && basic["input_schema"]["properties"]["image"].is_null());
        assert_eq!(basic["input_schema"]["required"], if LEAN { json!(["action"]) } else { json!(["objective", "queries"]) });
        assert!(!basic["description"].as_str().unwrap().contains("image"));
        assert!(definitions_as(false, false, false, false).as_array().unwrap().iter().all(|d| d["name"] != "IMAGES"));
    }

    /// Fields a model wrote as null are left out, at any depth.
    #[test]
    fn repair_drops_nulls() {
        if LEAN {
            let exec = repair("EXECUTE", json!({"command": "npm run dev", "summary": "Dev", "timeout": null, "background": null}));
            assert_eq!(exec, json!({"command": "npm run dev", "summary": "Dev"}));
            assert!(validate("EXECUTE", &exec).is_ok());
        } else {
            let task = repair("TASK", json!({"action": "new", "command": "npm run dev", "id": null, "summary": "Dev", "timeout": null}));
            assert_eq!(task, json!({"action": "new", "command": "npm run dev", "summary": "Dev"}));
            assert!(validate("TASK", &task).is_ok());
        }
        let ask = repair("ASK", json!({"questions": [{"question": "Which?", "options": ["a", "b"], "multiple": null}]}));
        assert_eq!(ask, json!({"questions": [{"question": "Which?", "options": ["a", "b"]}]}));
        let load = repair("LOAD", json!({"name": "BROWSER", "input": null}));
        assert_eq!(load, json!({"name": "BROWSER"}));
    }

    /// CD's path: relative to the folder, `~`, `.` and `..` resolved, and
    /// an MSYS drive path on Windows.
    #[test]
    fn cd_paths() {
        let (w, home) = if cfg!(windows) { (Path::new(r"C:\work\oak"), Path::new(r"C:\Users\me")) } else { (Path::new("/work/oak"), Path::new("/home/me")) };
        let p = |t: &str| folder_path(w, t, home).display().to_string();
        if cfg!(windows) {
            assert_eq!(p("src"), r"C:\work\oak\src");
            assert_eq!(p("../other/./x/.."), r"C:\work\other");
            assert_eq!(p("~/proj"), r"C:\Users\me\proj");
            assert_eq!(p("/d/games/x"), r"D:\games\x");
            assert_eq!(p("/c"), r"C:\");
            assert_eq!(p("D:/a/b"), r"D:\a\b");
            assert_eq!(p(r"C:\..\.."), r"C:\");
        } else {
            assert_eq!(p("src"), "/work/oak/src");
            assert_eq!(p("../other/./x/.."), "/work/other");
            assert_eq!(p("~/proj"), "/home/me/proj");
            assert_eq!(p("/d/games"), "/d/games");
        }
    }

    /// A call's tool name without its input copied is `canonical`'s.
    #[test]
    fn canonical_name_matches() {
        let calls = [
            ("TASK", json!({"action": "wait", "id": 1})),
            ("TASK", json!({"action": " Wait "})),
            ("TASK", json!({"action": "nope"})),
            ("TASK", json!({})),
            ("AGENT", json!({"action": "new"})),
            ("READ", json!({"action": "wait"})),
            ("EXECUTE", json!({"command": "ls"})),
            ("LOAD", json!({"name": "BROWSER", "input": {"action": "click", "ref": 3}})),
            ("LOAD", json!({"name": "agent", "input": {"action": "wait"}})),
            ("LOAD", json!({"name": "BROWSER", "input": {"action": "nope"}})),
            ("LOAD", json!({"name": "BROWSER"})),
            ("LOAD", json!({"name": "TASK", "input": {"action": "wait"}})),
        ];
        for (name, input) in &calls {
            assert_eq!(canonical_name(name, input), canonical_cow(name, input).0, "{name} {input}");
        }
    }

    /// A kit's tool called through LOAD (where tools can't join the list
    /// mid-conversation) is shown and kept as the tool it runs.
    #[test]
    fn calls_through_load_are_their_tool() {
        let call = json!({"name": "BROWSER", "input": {"action": "act", "commands": "look"}});
        let (name, input) = canonical_cow("LOAD", &call);
        assert_eq!((name.as_ref(), input.as_ref()), ("BROWSER_ACT", &json!({"commands": "look"})));
        assert_eq!(shown_name(&name), "BROWSER act");
        assert_eq!(canonical_name("LOAD", &json!({"name": "AGENT", "input": {"action": "wait"}})), "AGENT_WAIT");
        // Loading a kit, or a name that isn't a kit's, stays LOAD.
        assert_eq!(canonical_name("LOAD", &json!({"name": "BROWSER"})), "LOAD");
        assert_eq!(canonical_name("LOAD", &json!({"name": "TASK", "input": {"action": "wait"}})), "LOAD");
        assert_eq!(canonical_name("LOAD", &json!({"name": "WINDOW", "input": {"action": "act", "commands": "click 1,2"}})), "WINDOW_ACT");
    }

    /// A kit's tool called through LOAD is repaired as that tool would be
    /// called directly, its input sent as JSON text included; a LOAD that
    /// loads a kit, or names no kit, stays as it came.
    #[test]
    fn calls_through_load_are_repaired_as_their_tool() {
        let send = repair("LOAD", json!({"name": "AGENT", "input": {"action": "send", "id": "3", "message": "hi"}}));
        assert_eq!(send, json!({"name": "AGENT", "input": {"action": "send", "id": 3, "message": "hi"}}));
        let (name, input) = canonical_cow("LOAD", &send);
        assert_eq!(name, "AGENT_SEND");
        assert!(validate(&name, &input).is_ok());
        let text = repair("LOAD", json!({"name": "AGENT", "input": "{\"action\": \"send\", \"id\": 3, \"message\": \"hi\"}"}));
        assert_eq!(text, send);
        let open = repair("LOAD", json!({"name": "browser", "input": {"action": "open", "width": "1280"}}));
        assert_eq!(open["input"], json!({"action": "open", "width": 1280}));
        assert_eq!(repair("LOAD", json!({"name": "AGENT"})), json!({"name": "AGENT"}));
        assert_eq!(repair("LOAD", json!({"name": "TASK", "input": {"action": "wait", "id": "1"}}))["input"]["id"], "1");
    }

    /// TASK wait is retired: no model is given it, and a call is refused
    /// (unless carried on from before), with what to do instead.
    #[test]
    fn task_wait_is_enabled_by_default_and_can_be_hidden() {
        let mut policy = Policy::default();
        let actions = |p: &Policy| definitions_with_policy(false, false, false, &[], p).into_iter()
            .find(|d| d["name"] == "TASK").unwrap()["input_schema"]["properties"]["action"]["enum"].clone();
        if LEAN {
            assert_eq!(actions(&policy), json!(["list", "stop"]));
            assert!(validate("EXECUTE", &json!({"command": "echo hi", "summary": "Hi"})).is_ok());
            assert!(validate("EXECUTE", &json!({"action": "continue", "id": 1})).is_ok());
            assert!(validate("EXECUTE", &json!({"action": "stop", "id": 1})).is_ok());
            assert!(validate("EXECUTE", &json!({"action": "continue"})).is_err());
            assert!(validate("TASK", &json!({"action": "wait", "id": 1})).is_err());
            policy.set("TASK_STOP", false);
            assert!(!actions(&policy).as_array().unwrap().contains(&json!("stop")));
            assert!(actions(&policy).as_array().unwrap().contains(&json!("list")));
            assert!(policy.refusal("TASK_STOP").unwrap().contains("Blocked"));
        } else {
            assert!(actions(&policy).as_array().unwrap().contains(&json!("wait")));
            assert!(validate("TASK", &json!({"action": "wait", "id": 1, "timeout": 2})).is_ok());
            policy.set("TASK_WAIT", false);
            assert!(!actions(&policy).as_array().unwrap().contains(&json!("wait")));
            assert!(actions(&policy).as_array().unwrap().contains(&json!("output")));
            assert!(policy.refusal("TASK_WAIT").unwrap().contains("Blocked"));
        }
    }

    /// A kit's tools are there once it is loaded; LOAD offers the others.
    #[test]
    fn kits_load_their_tools() {
        let names = |v: Vec<Value>| v.iter().map(|d| d["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let kits = |k: &[&str]| k.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let main = names(definitions_with_kits(false, false, false, &[]));
        assert!(main.contains(&"LOAD".into()) && !main.contains(&"AGENT".into()) && !main.contains(&"BROWSER".into()) && main.contains(&"GOAL".into()));
        if LEAN {
            assert_eq!(
                main,
                ["READ", "WRITE", "EDIT", "EXECUTE", "CD", "TASK", "GOAL", "ASK", "DISPLAY", "LOAD", "UNLOAD"]
            );
            assert!(!kits_for(false).iter().any(|k| *k == "NOTE" || *k == "MONITOR"));
        }
        let loaded = definitions_with_kits(false, false, false, &kits(&["AGENT", "BROWSER"]));
        assert!(names(loaded.clone()).contains(&"AGENT".into()) && names(loaded.clone()).contains(&"BROWSER".into()));
        let browser = loaded.iter().find(|d| d["name"] == "BROWSER").unwrap();
        assert!(browser["input_schema"]["properties"]["url"].is_object(), "the whole family once loaded");
        // A subagent has AGENT, and its allowed kits to load (and MCP servers).
        let sub = definitions_with_kits(true, false, false, &[]);
        let load = sub.iter().find(|d| d["name"] == "LOAD").unwrap();
        assert!(names(sub.clone()).contains(&"AGENT".into()));
        let offered = load["input_schema"]["properties"]["name"]["enum"].as_array().unwrap().clone();
        if LEAN {
            assert_eq!(offered[0], "WEB");
            assert!(offered.iter().any(|k| k == "TIME") && offered.iter().any(|k| k == "ACCOUNTS") && offered.iter().any(|k| k == "WINDOW"));
            assert!(!offered.iter().any(|k| k == "AGENT" || k == "BROWSER" || k == "MONITOR"));
        } else {
            assert_eq!(offered[0], "WINDOW");
            assert!(!offered.iter().any(|k| k == "AGENT" || k == "BROWSER"));
        }
        // The basic tools: no LOAD; GOAL with a goal.
        assert!(!names(definitions_with_kits(false, false, true, &[])).iter().any(|n| n == "LOAD" || n == "GOAL"));
        assert!(names(definitions_with_kits(false, false, true, &kits(&["GOAL"]))).contains(&"GOAL".into()));
        assert_eq!((kit_of("BROWSER_ACT", false), kit_of("AGENT_NEW", false), kit_of("AGENT_SEND", true), kit_of("READ", false)), (Some("BROWSER"), Some("AGENT"), None, None));
        if LEAN {
            assert_eq!((kit_of("SEARCH", false), kit_of("HEARTBEAT_START", false), kit_of("PROGRESS_SET", false), kit_of("ACCOUNTS", false)), (Some("WEB"), Some("TIME"), Some("PROGRESS"), Some("ACCOUNTS")));
        }
        assert!(kit_help_for("AGENT", false, &Policy::default()).contains("- action: new|send"));
    }

    /// TIME is one kit for everything by the clock; a conversation that
    /// learned its earlier actions, or HEARTBEAT as a kit of its own, still
    /// calls those.
    #[test]
    fn time_is_a_kit_with_heartbeats() {
        let kits = |k: &str| vec![k.to_string()];
        let actions = |agent: bool, kit: &str| {
            let d = definitions_with_kits(agent, false, false, &kits(kit)).into_iter().find(|d| d["name"] == "TIME");
            d.map(|d| d["input_schema"]["properties"]["action"]["enum"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect::<Vec<_>>().join(" "))
        };
        if LEAN {
            assert_eq!(actions(false, "TIME").unwrap(), "set change stop run list");
            assert_eq!(actions(true, "TIME"), actions(false, "TIME"));
            assert_eq!(actions(false, "HEARTBEAT"), actions(false, "TIME"));
            assert_eq!(actions(false, "WEB"), None);
            assert_eq!(canonical("TIME", &json!({"action": "timer", "minutes": 5})).unwrap(), ("TIMER_START".into(), json!({"minutes": 5})));
            assert_eq!(canonical("TIME", &json!({"action": "stop", "id": 5})).unwrap(), ("TIME_STOP".into(), json!({"id": 5})));
            assert_eq!((call_name("TIME_STOP").as_str(), call_name("HEARTBEAT_STOP").as_str()), ("TIME action=stop", "TIME action=stop"));
        } else {
            assert_eq!(actions(false, "TIME"), None);
            assert!(!definitions_with_kits(false, false, false, &[]).iter().any(|d| d["name"].as_str().unwrap().starts_with("SCHEDULE") || d["name"].as_str().unwrap().starts_with("TIME")));
        }
        assert_eq!(canonical("HEARTBEAT", &json!({"action": "stop", "id": 2})).unwrap(), ("HEARTBEAT_STOP".into(), json!({"id": 2})));
        assert_eq!(canonical_name("HEARTBEAT", &json!({"action": "start"})), "HEARTBEAT_START");
    }

    /// A sub-orchestrator manages agents of its own, but still can't ask
    /// the user or set progress meters; a plain subagent can do neither.
    #[test]
    fn sub_orchestrators_manage_their_own_agents_only() {
        assert!(allowed("AGENT_NEW", false, false));
        assert!(!allowed("AGENT_NEW", true, false));
        assert!(allowed("AGENT_NEW", true, true) && allowed("AGENT_DELETE", true, true));
        assert!(!allowed("ASK", true, true) && !allowed("PROGRESS_SET", true, true));
        let names = |v: Value| v.as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let sub = names(definitions_as(true, true, false, false));
        let agent = definitions_as(true, true, false, false).as_array().unwrap().iter().find(|d| d["name"] == "AGENT").cloned().unwrap();
        assert!(!sub.contains(&"ASK".to_string()));
        assert!(agent["input_schema"]["properties"]["action"]["enum"].as_array().unwrap().contains(&json!("new")));
    }

    /// Long output is saved whole, and the model gets its path, its size and
    /// a preview cut at a line end; short output isn't.
    #[test]
    fn long_output_is_saved_with_a_preview() {
        let out: String = (0..2100).map(|i| format!("line {i:05} of the output\n")).collect();
        assert!(too_large(&out) && !too_large(&out[..PERSIST_CHARS]));
        assert!(!too_large(&"é".repeat(PERSIST_CHARS)), "counts characters, not bytes");
        let dir = crate::temp_dir().join(format!("oak-persist-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let results = dir.join("tool_results");
        std::fs::create_dir_all(&results).unwrap();
        std::fs::write(results.join("2.txt"), "taken").unwrap();
        let shown = persist(&out, &dir);
        let path = results.join("1.txt");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), out);
        // The next skips the number that is taken and overwrites nothing.
        persist(&out, &dir);
        assert_eq!(std::fs::read_to_string(results.join("2.txt")).unwrap(), "taken");
        assert_eq!(std::fs::read_to_string(results.join("3.txt")).unwrap(), out);
        assert!(shown.starts_with(&format!("<persisted-output>\nOutput too large (51.3KB). Full output saved to: {}\n\nPreview (first 2KB):\nline 00000", path.display())), "{shown}");
        assert!(shown.ends_with("of the output\n...\n</persisted-output>"), "{shown}");
        assert!(shown.len() < PREVIEW_BYTES + 300);
        assert_eq!((file_size(512), file_size(2048), file_size(3 * 1024 * 1024)), ("512 bytes".into(), "2KB".into(), "3MB".into()));
    }

    fn scratch(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = crate::temp_dir().join("oak-tools-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn utf16le(s: &str) -> Vec<u8> {
        [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect()
    }

    #[test]
    fn edit_keeps_utf16_and_crlf() {
        let p = scratch("edit16.txt", &utf16le("one\r\ntwo\r\nthree\r\n"));
        let input = json!({"path": p.to_str().unwrap(), "old_string": "one\ntwo", "new_string": "ONE\ntwö"});
        edit(Path::new("C:\\"), &input).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), utf16le("ONE\r\ntwö\r\nthree\r\n"));
    }

    /// Runs an EDIT on a scratch file holding `text`: the result, and the
    /// file after it.
    fn edit_text(name: &str, text: &str, old: &str, new: &str, all: bool) -> (Result<String, String>, String) {
        let p = scratch(name, text.as_bytes());
        let input = json!({"path": p.to_str().unwrap(), "old_string": old, "new_string": new, "replace_all": all});
        let r = edit(Path::new("C:\\"), &input);
        (r, std::fs::read_to_string(&p).unwrap())
    }

    #[test]
    fn edit_matches_loosely() {
        // Trailing whitespace the model left out.
        let (r, out) = edit_text("loose1.txt", "fn a() {   \n    x = 1;\t\n}\n", "fn a() {\n    x = 1;", "fn a() {\n    x = 2;", false);
        assert!(r.as_ref().unwrap().contains("(1 replacement; lines 1–2)\nold_string matched only once"), "{r:?}");
        assert_eq!(out, "fn a() {\n    x = 2;\t\n}\n");
        // Typographic quotes and dashes: only the matched text changes, the
        // rest of its line (and file) keeps its characters.
        let (r, out) = edit_text("loose2.txt", "say(“hi”) // it’s – fine\nnext\u{a0}\n", "say(\"hi\")", "say(\"bye\")", false);
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(out, "say(\"bye\") // it’s – fine\nnext\u{a0}\n");
        let (_, out) = edit_text("loose3.txt", "a = b \u{2212} c\u{2002}d\n", "b - c d", "b + c", false);
        assert_eq!(out, "a = b + c\n");
        // CRLF files: the replacement gets CRLF too, other lines are kept.
        let (r, out) = edit_text("loose4.txt", "a  \r\nb\r\nc \r\n", "a\nb\n", "A\nB\n", false);
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(out, "A\r\nB\r\nc \r\n");
        // Unique only when read exactly is still unique; loosely twice isn't.
        let (r, _) = edit_text("loose5.txt", "f(‘a’)\nf(’a’)\n", "f('a')", "g()", false);
        assert!(r.unwrap_err().contains("appears 2 times when trailing whitespace is ignored"));
        let (r, out) = edit_text("loose6.txt", "f(‘a’)\nf(’a’)\n", "f('a')", "g()", true);
        assert!(r.unwrap().contains("(2 replacements; lines 1, 2)"));
        assert_eq!(out, "g()\ng()\n");
        // Exact matches don't go near it, and missing text is still missing.
        let (r, out) = edit_text("loose7.txt", "x  \ny\n", "x  ", "z", false);
        assert!(!r.unwrap().contains("matched only once"));
        assert_eq!(out, "z\ny\n");
        let (r, _) = edit_text("loose8.txt", "abc\n", "abd", "x", false);
        assert_eq!(r.unwrap_err(), "old_string not found in the file");
        // A loose match that changes nothing is refused, not written.
        let (r, out) = edit_text("loose9.txt", "“q”\n", "\"q\"", "“q”", false);
        assert!(r.unwrap_err().contains("unchanged"));
        assert_eq!(out, "“q”\n");
    }

    /// Agents editing one file at once each keep their change.
    #[test]
    fn edits_of_one_file_take_turns() {
        let dir = crate::temp_dir().join(format!("oak-edit-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("f.txt"), "END\n".to_string() + &"filler line\n".repeat(20_000)).unwrap();
        // Named two ways, as one file.
        let names = ["f.txt", "./f.txt"];
        std::thread::scope(|s| {
            for i in 0..16 {
                let dir = &dir;
                s.spawn(move || {
                    let input = json!({"path": names[i % 2], "old_string": "END\n", "new_string": format!("line {i}\nEND\n")});
                    edit(dir, &input).unwrap();
                });
            }
        });
        let out = std::fs::read_to_string(dir.join("f.txt")).unwrap();
        for i in 0..16 {
            assert!(out.contains(&format!("line {i}\n")), "line {i} lost");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod l09_bench {
    use super::*;

    #[test]
    #[ignore]
    fn bench_tool_outputs() {
        use std::time::Instant;
        let folder = crate::temp_dir().join(format!("oak-l09-output-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let line = "abcdefghij klmnopqrst uvwxyz0123 456789ABCD efghijk\n";
        let mut big = String::with_capacity(21_000_000);
        while big.len() < 20_000_000 {
            big.push_str(line);
        }
        let path = folder.join("big.txt");
        std::fs::write(&path, &big).unwrap();
        let input = json!({"path": path.to_str().unwrap()});
        let mut times = vec![];
        for _ in 0..5 {
            let t = Instant::now();
            let out = read(&folder, &input).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            std::hint::black_box(&out);
        }
        times.sort_by(f64::total_cmp);
        println!("READ 20 MB file (first page): median {:.2} ms", times[2]);
        let t = Instant::now();
        let out = read_text(&big, 1, 2000, Some(MAX_READ_OUTPUT)).unwrap();
        println!("read_text 20 MB in memory (first page): {:.2} ms, {} bytes shown", t.elapsed().as_secs_f64() * 1000.0, out.len());
        let t = Instant::now();
        let d = decode_text(big.as_bytes());
        println!("decode_text 20 MB valid UTF-8: {:.2} ms ({:?})", t.elapsed().as_secs_f64() * 1000.0, d.as_ref().map(|s| s.len()));
        std::hint::black_box(&d);
        let owned_bytes = big.clone().into_bytes();
        let t = Instant::now();
        let o = decode_owned(owned_bytes);
        println!("decode_owned 20 MB valid UTF-8: {:.2} ms ({:?})", t.elapsed().as_secs_f64() * 1000.0, o.as_ref().map(|s| s.len()));
        std::hint::black_box(&o);
        let bigout = "x".repeat(20_000_000);
        let t = Instant::now();
        let large = too_large(&bigout);
        println!("too_large 20 MB ascii: {:.3} ms ({large})", t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        let c = clip(&bigout);
        println!("clip 20 MB ascii: {:.2} ms ({} bytes)", t.elapsed().as_secs_f64() * 1000.0, c.len());
        std::hint::black_box(&c);
        let _ = std::fs::remove_dir_all(&folder);
    }
}

