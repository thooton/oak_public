//! The Antigravity CLI's harness, for its Gemini models: what agy (1.5.23)
//! sends them, rebuilt token for token. Gemini models are tuned on it, so
//! a request to one goes as agy would send it: agy's system prompt (for the
//! agent's kind: the main agent, a subagent of each type, a swarm member),
//! agy's tool declarations, agy's turns (`wire`), and tool results worded
//! as agy words them (`agent::agy`). The prompts and declarations are in
//! `assets/antigravity/` as captured, with the parts that vary marked
//! `@@NAME@@`; the builtin skills the prompt lists are bundled and written
//! to agy's app data folder when missing, so their paths are real.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// What a conversation is in agy's terms: its kind of agent decides its
/// prompt and tools. Saved with the conversation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Role {
    /// The user's own agent.
    #[default]
    Main,
    /// A subagent (`invoke_subagent`): `parent` is its caller's agy id.
    Subagent { parent: String, kind: SubKind },
    /// A workflow's agent (`run_workflow`): it ends with `finish`, whose
    /// `result` fits this JSON schema (as the script gave it).
    Workflow { schema: Value },
    /// A swarm's coordinator once the swarm has started.
    SwarmCoordinator,
    /// A swarm member, by its name on the board.
    SwarmWorker { name: String },
}

/// A subagent's type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubKind {
    /// `self`: the caller's prompt and tools.
    Same,
    Research,
    ImageGenerator,
    /// One `define_subagent` made.
    Custom(Custom),
}

/// A subagent type `define_subagent` defined.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Custom {
    pub name: String,
    pub description: String,
    pub system_prompt: String,
    pub write_tools: bool,
    pub subagent_tools: bool,
    pub mcp_tools: bool,
}

/// A conversation's agy state (`Conversation::agy`), for a Gemini model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub role: Role,
    /// The model names told the model (`USER_SETTINGS_CHANGE`): by the
    /// transcript index of the user message that told it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<(usize, String)>,
    /// Its background tasks (run_command, schedule, run_workflow).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<Task>,
    /// The subagent types define_subagent made.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub defined: Vec<Custom>,
    /// The subagents it invoked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<Sub>,
    /// A /goal under way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<Goal>,
    /// It sent its parent a message since its last turn ended (a
    /// subagent: no idle notice then).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub messaged: bool,
    /// A workflow agent's result, as it called finish with it (taken by
    /// the workflow when its run ends).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished: Option<Value>,
    /// How many of its turns have ended (a workflow agent's).
    #[serde(skip_serializing_if = "is_zero")]
    pub ended: u32,
    /// How many of its messages, and how many steps, its transcript logs
    /// (`brain/<id>/.system_generated/logs`).
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub logged: usize,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub logged_steps: usize,
    /// What it waits on (swarm_wait), till a post wakes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parked: Option<Waiting>,
    /// Its plan (update_steps), as last set.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub steps: Value,
}

fn is_zero_usize(n: &usize) -> bool {
    *n == 0
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A JSON schema in Gemini's form (finish's `result`): types in capitals.
pub fn gemini_schema(v: &Value) -> Value {
    let Some(o) = v.as_object() else { return json!({"type": "STRING"}) };
    let mut out = serde_json::Map::new();
    if let Some(t) = o.get("type").and_then(Value::as_str) {
        out.insert("type".into(), json!(t.to_ascii_uppercase()));
    }
    for k in ["description", "enum", "format", "nullable", "minItems", "maxItems", "minimum", "maximum"] {
        if let Some(x) = o.get(k) {
            out.insert(k.into(), x.clone());
        }
    }
    if let Some(p) = o.get("properties").and_then(Value::as_object) {
        out.insert("properties".into(), Value::Object(p.iter().map(|(k, x)| (k.clone(), gemini_schema(x))).collect()));
    }
    if let Some(i) = o.get("items") {
        out.insert("items".into(), gemini_schema(i));
    }
    if let Some(r) = o.get("required") {
        out.insert("required".into(), r.clone());
    }
    Value::Object(out)
}

/// Whether `v` fits JSON schema `schema` (its types, required fields and
/// enums): why not, if it doesn't.
pub fn check_schema(v: &Value, schema: &Value, at: &str) -> Result<(), String> {
    let ok = match schema["type"].as_str().map(str::to_ascii_lowercase).as_deref() {
        Some("integer") => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        Some("number") => v.is_number(),
        Some("string") => v.is_string(),
        Some("boolean") => v.is_boolean(),
        Some("array") => v.is_array(),
        Some("object") => v.is_object(),
        Some("null") => v.is_null(),
        _ => true,
    };
    if !ok {
        return Err(format!("result{at} is not of type {}", schema["type"].as_str().unwrap_or("")));
    }
    if let Some(e) = schema["enum"].as_array().filter(|e| !e.contains(v)) {
        return Err(format!("result{at} must be one of {}", Value::Array(e.clone())));
    }
    if let (Some(items), Some(a)) = (schema.get("items"), v.as_array()) {
        for (i, x) in a.iter().enumerate() {
            check_schema(x, items, &format!("{at}[{i}]"))?;
        }
    }
    if let Some(o) = v.as_object() {
        for r in schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            if !o.contains_key(r) {
                return Err(format!("result{at} is missing required property {}", json!(r)));
            }
        }
        for (k, p) in schema["properties"].as_object().into_iter().flatten() {
            if let Some(x) = o.get(k) {
                check_schema(x, p, &format!("{at}.{k}"))?;
            }
        }
    }
    Ok(())
}

/// What a swarm member waits on (swarm_wait).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Waiting {
    pub since: u64,
    pub mentions_only: bool,
}

/// A background task, as manage_task knows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    /// `<conversation>/task-<step>`.
    pub id: String,
    /// The Oak task running it (run_command); 0 for none.
    pub oak: u64,
    /// The tool that started it.
    pub tool: String,
    pub summary: String,
    /// Its command (run_command), prompt (schedule) or description.
    pub description: String,
    pub start_ms: i64,
    pub log: PathBuf,
    /// Over (finished, cancelled, fired for good).
    pub done: bool,
}

/// A subagent this conversation invoked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sub {
    /// Its agy conversation id.
    pub id: String,
    /// Its Oak conversation.
    pub oak: String,
    pub role: String,
    pub type_name: String,
    pub killed: bool,
}

/// A /goal: what it asks, since when, and how often the stop hook sent the
/// model back to it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Goal {
    pub text: String,
    pub start_ms: i64,
    pub continuations: u32,
}

/// agy's app data folder: `~/.gemini/antigravity-cli`. Conversations keep
/// their artifacts, task logs and long outputs under `brain/<id>` there,
/// as agy's do.
pub fn app_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".gemini").join("antigravity-cli")
}

/// A conversation's folder there (`brain/<id>`).
pub fn brain(conv: &str) -> PathBuf {
    app_dir().join("brain").join(conv)
}

/// The agy conversation id (a UUID) of Oak conversation `oak_id`, as
/// requests label it (`wire::request_body_for`).
pub fn conv_id(oak_id: &str) -> String {
    super::stable_uuid(&format!("antigravity:conv:session:{oak_id}"))
}

/// `file://` URI of `p`.
pub fn file_uri(p: &Path) -> String {
    format!("file://{}", p.display().to_string().replace('\\', "/"))
}

fn os_name() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
}

// ------------------------------------------------------------ times

/// `ms` as agy writes local times: `2026-12-03T21:27:10-07:00`.
pub fn local_time(ms: i64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(ms).single() {
        Some(t) => t.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        None => utc_time(ms),
    }
}

/// `ms` as agy writes UTC times: `2026-12-04T04:29:28Z`.
pub fn utc_time(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default()
}

/// `ms` as the board writes times: `2026-12-03 21:40:27` (local).
pub fn board_time(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()
}

// ------------------------------------------------------------ prompts

macro_rules! prompt {
    ($f:literal) => {
        include_str!(concat!("../../../../assets/antigravity/prompts/", $f))
    };
}

/// The system prompt of an agent of `role`, working in `folder`, as agy
/// conversation `conv`.
pub fn system_prompt(role: &Role, folder: &Path, conv: &str) -> String {
    let (template, skills, rules) = match role {
        Role::Main | Role::Workflow { .. } | Role::SwarmCoordinator => (prompt!("main.txt").to_string(), Skills::All, true),
        Role::SwarmWorker { name } => (prompt!("swarm_worker.txt").replace("@@NAME@@", name), Skills::Worker, true),
        Role::Subagent { kind, parent } => match kind {
            SubKind::Same => (format!("{}{}", prompt!("main.txt"), prompt!("subagent_reminder.txt")).replace("@@PARENT@@", parent), Skills::All, true),
            SubKind::Research => (prompt!("research.txt").replace("@@PARENT@@", parent), Skills::User, true),
            SubKind::ImageGenerator => (prompt!("image_generator.txt").replace("@@PARENT@@", parent), Skills::User, false),
            SubKind::Custom(c) => {
                let mut t = prompt!("custom.txt").replace("@@PARENT@@", parent).replace("@@AGENT_PROMPT@@", &c.system_prompt);
                // One that may invoke subagents is told how (none listed).
                if c.subagent_tools {
                    let w = prompt!("swarm_worker.txt");
                    if let (Some(a), Some(b), Some(at)) = (w.find("<subagents>\n"), w.find("</subagents>\n"), t.find("<subagent_reminder>")) {
                        t.insert_str(at, &w[a..b + "</subagents>\n".len()]);
                    }
                }
                (t, Skills::User, true)
            }
        },
    };
    let skills = skill_lines(folder, skills);
    let mut t = template;
    // A prompt whose skill list is empty goes without the section.
    if skills.is_empty() {
        if let (Some(a), Some(b)) = (t.find("<skills>\n"), t.find("</skills>\n")) {
            t.replace_range(a..b + "</skills>\n".len(), "");
        }
    } else {
        t = t.replace("@@SKILLS@@", &skills);
    }
    let rules = if rules { rules_block(folder) } else { String::new() };
    t = t.replace("@@RULES@@", &rules);
    let folder = folder.display().to_string();
    let t = t
        .replace("@@OS@@", os_name())
        .replace("@@WORKSPACE@@", &folder)
        .replace("@@APPDATA@@", &app_dir().display().to_string())
        .replace("@@CONV@@", conv);
    t.trim_end().to_string()
}

// ------------------------------------------------------------ rules

/// The folders rules come from: the repository's root (the nearest folder
/// up with `.git`) down to `folder`; only `folder` outside a repository.
fn rule_dirs(folder: &Path) -> Vec<PathBuf> {
    let up: Vec<&Path> = folder.ancestors().collect();
    match up.iter().position(|d| d.join(".git").exists()) {
        Some(root) => up[..=root].iter().rev().map(|d| d.to_path_buf()).collect(),
        None => vec![folder.to_path_buf()],
    }
}

/// agy's per-file cap on a rule (bytes), cut at a line boundary.
const RULE_MAX: usize = 24_000;

/// The `<user_rules>` section: each GEMINI.md and AGENTS.md from the
/// global config and the rule folders (`rule_dirs`), whole; empty when
/// there are none.
pub fn rules_block(folder: &Path) -> String {
    let config = app_dir().parent().map(|g| g.join("config")).unwrap_or_default();
    let mut files: Vec<PathBuf> = vec![];
    for d in std::iter::once(config).chain(rule_dirs(folder)) {
        for name in ["GEMINI.md", "AGENTS.md"] {
            let f = d.join(name);
            if f.is_file() && !files.contains(&f) {
                files.push(f);
            }
        }
    }
    let mut out = String::new();
    for f in files {
        let Ok(mut text) = std::fs::read_to_string(&f) else { continue };
        if text.len() > RULE_MAX {
            let cut = text[..RULE_MAX].rfind('\n').map_or(RULE_MAX, |i| i + 1);
            text.truncate(cut);
        }
        let p = f.display();
        out.push_str(&format!("<RULE[{p}]>\n{text}\n</RULE[{p}]>\n"));
    }
    if out.is_empty() {
        return out;
    }
    format!(
        "<user_rules>\nThe following are user-defined rules that you MUST ALWAYS FOLLOW WITHOUT ANY EXCEPTION. These rules take precedence over any other instructions.\nReview them carefully and always take them into account when you generate responses and code:\n{out}</user_rules>\n"
    )
}

// ------------------------------------------------------------ skills

/// Which skills a prompt lists.
#[derive(Clone, Copy, PartialEq)]
enum Skills {
    /// The builtin ones agy mounts, and the user's.
    All,
    /// A swarm member's: the builtins but swarm_pane, and the user's.
    Worker,
    /// The user's only.
    User,
}

/// The builtin skills agy mounts for the main agent (their folders), as
/// bundled with Oak.
const BUILTIN: [&str; 6] = ["agy-customizations", "antigravity_guide", "conversations", "run-workflow", "swarm_monitor", "swarm_pane"];

/// The bundled builtin skills' files: (path under `builtin/skills`, text).
const BUILTIN_FILES: [(&str, &str); 17] = [
    ("native_swarm/SKILL.md", include_str!("../../../../assets/antigravity/skills/native_swarm/SKILL.md")),
    ("agy-customizations/SKILL.md", include_str!("../../../../assets/antigravity/skills/agy-customizations/SKILL.md")),
    ("agy-customizations/docs/hooks.md", include_str!("../../../../assets/antigravity/skills/agy-customizations/docs/hooks.md")),
    ("agy-customizations/docs/json_configs.md", include_str!("../../../../assets/antigravity/skills/agy-customizations/docs/json_configs.md")),
    ("agy-customizations/docs/mcp_servers.md", include_str!("../../../../assets/antigravity/skills/agy-customizations/docs/mcp_servers.md")),
    ("agy-customizations/docs/plugins.md", include_str!("../../../../assets/antigravity/skills/agy-customizations/docs/plugins.md")),
    ("agy-customizations/docs/rules.md", include_str!("../../../../assets/antigravity/skills/agy-customizations/docs/rules.md")),
    ("agy-customizations/docs/skills.md", include_str!("../../../../assets/antigravity/skills/agy-customizations/docs/skills.md")),
    ("antigravity_guide/SKILL.md", include_str!("../../../../assets/antigravity/skills/antigravity_guide/SKILL.md")),
    ("antigravity_guide/references/app.md", include_str!("../../../../assets/antigravity/skills/antigravity_guide/references/app.md")),
    ("antigravity_guide/references/cli.md", include_str!("../../../../assets/antigravity/skills/antigravity_guide/references/cli.md")),
    ("antigravity_guide/references/ide.md", include_str!("../../../../assets/antigravity/skills/antigravity_guide/references/ide.md")),
    ("antigravity_guide/references/sdk.md", include_str!("../../../../assets/antigravity/skills/antigravity_guide/references/sdk.md")),
    ("conversations/SKILL.md", include_str!("../../../../assets/antigravity/skills/conversations/SKILL.md")),
    ("run-workflow/SKILL.md", include_str!("../../../../assets/antigravity/skills/run-workflow/SKILL.md")),
    ("swarm_monitor/SKILL.md", include_str!("../../../../assets/antigravity/skills/swarm_monitor/SKILL.md")),
    ("swarm_pane/SKILL.md", include_str!("../../../../assets/antigravity/skills/swarm_pane/SKILL.md")),
];

/// Where the builtin skills are: agy's own, or the bundled copies written
/// there (once, each file only if missing, so an installed agy's stay).
pub fn builtin_skills() -> PathBuf {
    let dir = app_dir().join("builtin").join("skills");
    static WRITTEN: std::sync::Once = std::sync::Once::new();
    let d = dir.clone();
    WRITTEN.call_once(move || {
        if oak_sys::under_test() {
            return;
        }
        for (rel, text) in BUILTIN_FILES {
            let f = d.join(rel);
            if !f.exists() {
                if let Some(p) = f.parent() {
                    let _ = std::fs::create_dir_all(p);
                }
                let _ = std::fs::write(&f, text);
            }
        }
    });
    dir
}

/// The text of builtin skill `dir`'s SKILL.md.
pub fn builtin_skill(dir: &str) -> Option<(PathBuf, &'static str)> {
    let rel = format!("{dir}/SKILL.md");
    BUILTIN_FILES.iter().find(|(p, _)| *p == rel).map(|(p, t)| (builtin_skills().join(p), *t))
}

/// A SKILL.md's `name` and `description` (its front matter).
pub fn front_matter(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    let get = |key: &str| -> Option<String> {
        let i = body.iter().position(|l| l.strip_prefix(key).is_some_and(|r| r.starts_with(':')))?;
        let v = body[i][key.len() + 1..].trim();
        if v.starts_with('>') || v.starts_with('|') {
            let folded = v.starts_with('>');
            let more: Vec<&str> = body[i + 1..].iter().take_while(|l| l.starts_with(' ') || l.starts_with('\t') || l.trim().is_empty()).map(|l| l.trim()).collect();
            let joined = if folded { more.join(" ") } else { more.join("\n") };
            return Some(joined.trim().to_string());
        }
        if let Some(q) = v.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
            return Some(serde_json::from_str::<String>(&format!("\"{q}\"")).unwrap_or_else(|_| q.to_string()));
        }
        if let Some(q) = v.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
            return Some(q.replace("''", "'"));
        }
        Some(v.to_string())
    };
    (get("name"), get("description"))
}

/// The skill folders of the user's: the workspace's (`.agents/skills` and
/// its other spellings, from `folder` up to the repository's root), the
/// global config's and `~/.agents/skills`, highest priority first.
fn user_skill_dirs(folder: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![];
    for d in rule_dirs(folder).into_iter().rev() {
        for a in [".agents", ".agent", "_agents", "_agent"] {
            dirs.push(d.join(a).join("skills"));
        }
    }
    if let Some(g) = app_dir().parent() {
        dirs.push(g.join("config").join("skills"));
    }
    if let Some(h) = dirs::home_dir() {
        dirs.push(h.join(".agents").join("skills"));
    }
    dirs
}

/// The prompt's "Available skills" lines, sorted by name.
fn skill_lines(folder: &Path, which: Skills) -> String {
    let mut found: Vec<(String, PathBuf, String)> = vec![];
    let mut add = |name: String, path: PathBuf, desc: String| {
        if !found.iter().any(|(n, ..)| *n == name) {
            found.push((name, path, desc));
        }
    };
    for dir in user_skill_dirs(folder) {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut subs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        subs.sort();
        for s in subs {
            let f = s.join("SKILL.md");
            let Ok(text) = std::fs::read_to_string(&f) else { continue };
            let (name, desc) = front_matter(&text);
            let name = name.unwrap_or_else(|| s.file_name().unwrap_or_default().to_string_lossy().into_owned());
            add(name, f, desc.unwrap_or_default());
        }
    }
    if which != Skills::User {
        let dir = builtin_skills();
        for b in BUILTIN {
            if which == Skills::Worker && b == "swarm_pane" {
                continue;
            }
            let Some((_, text)) = builtin_skill(b) else { continue };
            let (name, desc) = front_matter(text);
            add(name.unwrap_or_else(|| b.to_string()), dir.join(b).join("SKILL.md"), desc.unwrap_or_default());
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.iter().map(|(n, p, d)| format!("- {n} ({}): {d}\n", p.display())).collect()
}

// ------------------------------------------------------------ tools

macro_rules! tools {
    ($f:literal) => {
        include_str!(concat!("../../../../assets/antigravity/", $f))
    };
}

/// The parsed JSON of a fixed tools asset, parsed once and kept: every
/// request of an agent asks for its role's declarations again.
fn parse_asset(text: &'static str) -> Value {
    static CACHE: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<usize, Value>>> = std::sync::LazyLock::new(Default::default);
    let key = text.as_ptr() as usize;
    if let Some(v) = CACHE.lock().unwrap().get(&key) {
        return v.clone();
    }
    let shell = if cfg!(windows) { "bash (Git Bash)" } else { "bash" };
    let text = text.replace("@@OS@@", os_name()).replace("@@SHELL@@", shell);
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    CACHE.lock().unwrap().insert(key, v.clone());
    v
}

fn parse_decls(text: &'static str) -> Vec<Value> {
    parse_asset(text).as_array().cloned().unwrap_or_default()
}

/// The tool declarations an agent of `role` gets (Gemini's form, as agy
/// sends them).
pub fn declarations(role: &Role) -> Vec<Value> {
    match role {
        Role::Main | Role::Subagent { kind: SubKind::Same, .. } => parse_decls(tools!("tools.json")),
        Role::SwarmCoordinator => parse_decls(tools!("tools_swarm_coordinator.json")),
        Role::SwarmWorker { .. } => parse_decls(tools!("tools_swarm_worker.json")),
        Role::Subagent { kind: SubKind::Research, .. } => parse_decls(tools!("tools_research.json")),
        Role::Subagent { kind: SubKind::ImageGenerator, .. } => parse_decls(tools!("tools_image_generator.json")),
        Role::Subagent { kind: SubKind::Custom(c), .. } => {
            let mut d = parse_decls(tools!("tools_custom.json"));
            if c.write_tools || c.subagent_tools {
                let keep = |n: &str| match n {
                    "write_file" | "edit_file" | "run_command" => c.write_tools,
                    "define_subagent" | "invoke_subagent" | "manage_subagents" => c.subagent_tools,
                    _ => true,
                };
                d = parse_decls(tools!("tools_custom_full.json")).into_iter().filter(|t| keep(t["name"].as_str().unwrap_or(""))).collect();
            }
            d
        }
        Role::Workflow { schema } => {
            let mut d = parse_decls(tools!("tools.json"));
            let extra = parse_asset(tools!("tools_extra.json"));
            let mut finish = extra["finish"].clone();
            finish["parameters"]["properties"]["result"] = gemini_schema(schema);
            d.push(finish);
            d
        }
    }
}

/// Whether `name` is one of agy's tools (any agent's).
pub fn is_tool(name: &str) -> bool {
    matches!(
        name,
        "read_file"
            | "run_command"
            | "manage_task"
            | "update_steps"
            | "send_message"
            | "schedule"
            | "invoke_subagent"
            | "define_subagent"
            | "manage_subagents"
            | "write_file"
            | "edit_file"
            | "search_web"
            | "run_workflow"
            | "swarm"
            | "ask_question"
            | "generate_image"
            | "finish"
            | "post_message"
            | "read_board"
            | "swarm_wait"
    )
}

// ------------------------------------------------------------ models

/// agy's name for runtime model `runtime` (`gemini-4-neon-high`): the
/// catalog's name with its tier, "Gemini 4 Neon (High)".
pub fn display_name(model: &str, runtime: &str) -> String {
    let base = super::catalog::model_name(model);
    let tier = ["-xhigh", "-high", "-medium", "-low"].iter().find(|s| runtime.ends_with(*s)).map(|s| match *s {
        "-xhigh" => "XHigh",
        "-high" => "High",
        "-medium" => "Medium",
        _ => "Low",
    });
    match tier {
        Some(t) => format!("{base} ({t})"),
        None => base,
    }
}

/// agy's thinking config for a Gemini 4 runtime model (by its tier).
pub fn thinking_config(runtime: &str) -> Option<Value> {
    let level = if runtime.ends_with("-xhigh") {
        json!(100)
    } else if runtime.ends_with("-high") {
        json!("HIGH")
    } else if runtime.ends_with("-medium") {
        json!("MEDIUM")
    } else if runtime.ends_with("-low") {
        json!("LOW")
    } else {
        return None;
    };
    Some(json!({"includeThoughts": true, "thinkingLevel": level}))
}

// ------------------------------------------------------------ messages

/// What agy puts before a tool's error.
pub const TOOL_ERROR: &str = "Encountered error in tool execution: ";

/// The opening of each system message agy puts in a turn.
pub const SYSTEM_MESSAGE_HEAD: &str = "The following is a <SYSTEM_MESSAGE> not actually sent by the user. It is provided by the system as important information to pay attention to.\n\n<SYSTEM_MESSAGE>\n";

/// A system message with `body` (agy's words, as they go in the tags).
pub fn system_message(body: &str) -> String {
    format!("{SYSTEM_MESSAGE_HEAD}{body}\n</SYSTEM_MESSAGE>")
}

/// A message from `sender` (a task, an agent, "system") as agy delivers
/// it: high priority unless `low`.
pub fn message(at_ms: i64, sender: &str, low: bool, content: &str) -> String {
    let p = if low { "MESSAGE_PRIORITY_LOW" } else { "MESSAGE_PRIORITY_HIGH" };
    system_message(&format!("[Message] timestamp={} sender={sender} priority={p} content={content}", utc_time(at_ms)))
}

/// Whether a user-turn text is one of agy's system messages.
pub fn is_system_message(text: &str) -> bool {
    text.starts_with(SYSTEM_MESSAGE_HEAD)
}

/// The slash command `text` starts with that agy explains to the model,
/// and what it says of it (`/goal`; a skill's, like `/swarm`).
fn slash_item(text: &str) -> Option<String> {
    let word = text.split_whitespace().next()?;
    match word {
        "/goal" => Some(format!("/goal is a [Slash Command]:\n{GOAL_SLASH}\n")),
        "/swarm" => {
            let (path, text) = builtin_skill("native_swarm")?;
            Some(format!(
                "/swarm is a [Slash Command]:\n<SKILL>The user has explicitly invoked the (swarm) skill. You must strictly follow the instructions in this skill to process their request. The path to the skill file is:\n{}\nHere are its contents:\n{}</SKILL>\n",
                path.display(),
                skill_body(text)
            ))
        }
        _ => None,
    }
}

/// A SKILL.md without its front matter, as agy inlines one.
fn skill_body(text: &str) -> &str {
    let body = match text.strip_prefix("---\n").and_then(|r| r.find("\n---\n").map(|i| &r[i + 5..])) {
        Some(b) => b,
        None => text,
    };
    body.trim_start_matches('\n').trim_end()
}

/// What agy says of `/goal`.
pub const GOAL_SLASH: &str = "The user has marked this task with /goal, indicating that this task is intended to run for a long time without user input, e.g. overnight. You should be extra thorough and only stop when you are confident the goal has been completely fulfilled. The system will force you to continue execution, prompting you to audit your work until completion. Once complete, include <!-- GOAL_COMPLETE --> in your response. If the user explicitly asked to stop or cancel this goal, include <!-- GOAL_CANCELLED --> in your response to cancel the goal.";

/// The marks a reply ends a goal with.
pub const GOAL_COMPLETE: &str = "<!-- GOAL_COMPLETE -->";
pub const GOAL_CANCELLED: &str = "<!-- GOAL_CANCELLED -->";

/// The user's message `text`, sent at `at_ms`, as agy wraps it; with the
/// model setting's change when the model differs from the one before
/// (`from`: None for the first message).
pub fn user_request(text: &str, at_ms: i64, model_change: Option<(Option<&str>, &str)>) -> String {
    let mut s = format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: {}.\n", local_time(at_ms));
    if let Some(item) = slash_item(text) {
        s.push_str(&format!(
            "\nThe user has mentioned some items in the form @[ITEM]. Here is extra information about the items that were mentioned by the user, in the order that they appear:\n\n{item}"
        ));
    }
    s.push_str("</ADDITIONAL_METADATA>");
    if let Some((from, to)) = model_change {
        s.push_str(&format!(
            "\n<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection` from {} to {to}. No need to comment on this change if the user doesn't ask about it. If reporting what model you are, please use a human readable name instead of the exact string.\n</USER_SETTINGS_CHANGE>",
            from.unwrap_or("None")
        ));
    }
    s
}

/// The stop hook's message when a reply ends a goal's turn without
/// finishing it (`n`: the continuation's number; `spent`: since the goal
/// began).
pub fn goal_continue(goal: &str, n: u32, spent_ms: i64) -> String {
    system_message(&format!(
        "Stop hook blocked termination: You are still working toward the user's goal. Do not stop until the task is fully complete.\n\nTime spent so far: {}\nContinuation: #{n}\n\nBefore concluding, verify your work:\n1. Re-read the original request and identify every concrete deliverable.\n2. Build a checklist that maps every explicit requirement and deliverable to concrete evidence.\n3. For each deliverable, confirm it is done by checking actual output: file contents, test results, build logs, etc.\n4. Wanting to be done or having spent effort is not the same as being done. Only real evidence counts.\n5. If anything is unfinished or unverified, keep going. If anything is uncertain, then spend more time to validate.\n\nOnce every deliverable is genuinely complete, include <!-- GOAL_COMPLETE --> in your response to signal you are finished.\n\nIf the user explicitly asked to stop or cancel this goal, include <!-- GOAL_CANCELLED --> in your response to cancel the goal.\n\nIf there is still work to do, take the next step now.\n\nOriginal request: {goal}",
        go_duration(spent_ms)
    ))
}

/// A duration as Go prints one, whole seconds: `3s`, `1m5s`, `2h0m3s`.
pub fn go_duration(ms: i64) -> String {
    let s = (ms.max(0) / 1000) as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}h{m}m{s}s")
    } else if m > 0 {
        format!("{m}m{s}s")
    } else {
        format!("{s}s")
    }
}

/// The summary prompt agy's compaction sends (`manual`: the user asked
/// for it, with /compact).
pub fn compact_prompt(manual: bool) -> String {
    let mut s = COMPACT_PROMPT.to_string();
    if manual {
        s.push_str("\n\n\nON-DEMAND COMPACTION:\nThe user triggered this compaction. Follow any instructions in their latest message, if present.");
    }
    s
}

const COMPACT_PROMPT: &str = include_str!("../../../../assets/antigravity/prompts/compact.txt");

/// The turn a compaction's summary (`summary`, made at `at_ms`) opens the
/// conversation with after it; `requests`: the user's requests before it.
pub fn context_summary(summary: &str, at_ms: i64, requests: &[String]) -> String {
    let list: String = requests.iter().enumerate().map(|(i, r)| format!("{}. {r}\n", i + 1)).collect();
    format!(
        "<CONTEXT_SUMMARY>\nThe following is a summary of the conversation history that has been truncated to fit within the context window:\n\nThis summary was generated at {}.\n\n# User Requests\nThe following were the most recent user requests in chronological order:\n{list}\n# Previous Session Summary:\n{summary}\n\n# Conversation Logs\nStart with the compact transcript; if a step has `truncated_fields`, read only that specific line in `transcript_full.jsonl`:\n- `<appDataDir>/brain/<conversation-id>/.system_generated/logs/transcript.jsonl`\n- `<appDataDir>/brain/<conversation-id>/.system_generated/logs/transcript_full.jsonl`\n</CONTEXT_SUMMARY>",
        local_time(at_ms)
    )
}
