//! The system prompt (a role's prompt around the shared tool instructions,
//! built in and filled in for the session) and the session's scratchpad
//! folder.

use super::*;

/// A system prompt the user can start a conversation with (the New
/// screen's "System prompt"): who the model is and how it works with the
/// user. The tool instructions (prompts/tools.md) are the same for all.
pub(crate) struct Role {
    /// Kept in the conversation (`Conversation::role`) and the settings.
    pub(crate) id: &'static str,
    /// The file's name with the first letter capitalized and dashes as
    /// spaces.
    pub(crate) name: &'static str,
    /// prompts/<id>.md: `{{tools}}` marks where the tool instructions go.
    pub(crate) text: &'static str,
    /// A Nerd Font symbol for the tabs of its conversations (a plugin's).
    pub(crate) icon: &'static str,
    /// The New screen offers it (a plugin's may be for its own
    /// conversations only).
    pub(crate) offered: bool,
}

// The compiled-in roles. Normal comes first and stands in for unknown ids.
include!(concat!(env!("OUT_DIR"), "/roles.rs"));

/// A user-created system prompt, saved in Settings and copied into each conversation.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct CustomPrompt {
    pub id: String,
    pub name: String,
    pub text: String,
}

/// The placeholders (`{{name}}`) a prompt can use, with what Oak fills in,
/// listed in the custom prompt editor.
pub(crate) const VARIABLES: &[(&str, &str)] = &[
    ("folder", "The conversation's working folder"),
    ("scratch", "The session's scratchpad folder"),
    ("date", "Today's date (UTC)"),
    ("model", "The model's name"),
    ("os", "The operating system: Windows, Linux, ..."),
    ("agent", "The subagent's name (empty in the main session)"),
    ("window", "WINDOW kit instructions (empty until loaded)"),
    ("agents", "AGENT kit instructions in main sessions (empty until loaded)"),
    ("swarm", "SWARM kit instructions (empty until loaded)"),
    ("mcp", "Loaded MCP server instructions (empty when none)"),
    ("mode", "Active mode instructions (Code Mode, Mix, Skydive, Allowed tools notice)"),
    ("memory", "Session memory (active goal, heartbeats, progress meters)"),
];

/// The conditional blocks (`{{#name}}...{{/name}}`) a prompt can use, with
/// when Oak keeps them.
pub(crate) const BLOCKS: &[(&str, &str)] = &[
    ("windows", "Kept on Windows"),
    ("unix", "Kept on Linux and other Unixes"),
    ("main", "Kept in conversations the user started"),
    ("agent", "Kept in subagents"),
    ("full", "Kept for every model but a plugin's"),
    ("local", "Kept for a model on the user's own server or a plugin's"),
    ("goal", "Kept while the conversation has a goal"),
    ("window", "Kept once the WINDOW kit is loaded"),
    ("agents", "Kept once the AGENT kit is loaded"),
    ("swarm", "Kept in swarms"),
    ("member", "Kept for swarm members"),
    ("solo", "Kept outside a swarm"),
];

/// Whether `name` is one of `VARIABLES`.
pub(crate) fn is_variable(name: &str) -> bool {
    VARIABLES.iter().any(|(n, _)| *n == name)
}

/// Whether `name` is one of `BLOCKS`.
pub(crate) fn is_block(name: &str) -> bool {
    BLOCKS.iter().any(|(n, _)| *n == name)
}

/// A super agent's role (prompts/super.md): a conversation in a folder
/// that gives the work to subagents there (the New screen's Super agent,
/// `new_screen::SUPER_KIND`). Not offered as a System prompt.
pub(crate) const SUPER_ROLE: &str = "super";

/// The roles plugins added (`add_roles`). Each set is kept for good: a
/// role handed out stays valid after a reload replaces the set.
static EXTRA: std::sync::RwLock<&'static [Role]> = std::sync::RwLock::new(&[]);

/// Takes the roles the running plugins registered, when they were loaded
/// or reloaded (in place of those before). One with a built-in role's id
/// (or another plugin's) is left out.
pub(crate) fn add_roles(roles: &[oak_sdk::Role]) {
    let keep = |s: &str| -> &'static str { Box::leak(s.to_string().into_boxed_str()) };
    let mut extra: Vec<Role> = vec![];
    for r in roles {
        if r.id.is_empty() || r.id.starts_with("custom:") || ROLES.iter().chain(&extra).any(|x| x.id == r.id) {
            continue;
        }
        extra.push(Role { id: keep(&r.id), name: keep(if r.name.is_empty() { &r.id } else { &r.name }), text: keep(&r.text), icon: keep(&r.icon), offered: r.offered });
    }
    *EXTRA.write().unwrap_or_else(|e| e.into_inner()) = Box::leak(extra.into_boxed_slice());
}

/// Every role: the built-in ones, then the plugins'.
fn all() -> impl Iterator<Item = &'static Role> {
    let extra: &'static [Role] = *EXTRA.read().unwrap_or_else(|e| e.into_inner());
    ROLES.iter().chain(extra)
}

/// The roles the New screen offers.
pub(crate) fn offered() -> impl Iterator<Item = &'static Role> {
    all().filter(|r| r.offered)
}

/// The role text of a conversation, using its saved copy of a custom preset.
pub(crate) fn text(c: &Conversation) -> &str {
    c.custom_prompt.as_ref().map_or_else(|| role(&c.role).text, |p| p.text.as_str())
}

/// The preset name shown in conversation info and the initial transcript mark.
pub(crate) fn name(c: &Conversation) -> &str {
    if c.mini_swe {
        "Mini SWE"
    } else if c.chat {
        "Chat"
    } else {
        c.custom_prompt.as_ref().map_or_else(|| role(&c.role).name, |p| p.name.as_str())
    }
}

/// The built-in or plugin role with this id (Normal for an unknown or empty one).
pub(crate) fn role(id: &str) -> &'static Role {
    all().find(|r| r.id == id).unwrap_or(&ROLES[0])
}

/// The tool instructions every role's prompt has.
pub(crate) const TOOLS: &str = include_str!("../../prompts/tools.md");

/// A chat's whole system prompt (`Conversation::chat`): no role, none of
/// the tool instructions, no folder or scratchpad.
const CHAT: &str = include_str!("../../prompts/chat.md");

/// A chat's system prompt (`CHAT`), dated `day`, for `model`.
pub(crate) fn chat_prompt(day: &str, model: &str, notes_limit: u64) -> String {
    with_notes_limit(fill_prompt(CHAT, Path::new(""), Path::new(""), day, &crate::api::model_name(model), None), notes_limit)
}

/// {{notes_limit}} filled in: the notes' limit the prompt is rendered with
/// (`prefix::Pin::notes_limit`; a change later is a message).
fn with_notes_limit(text: String, notes_limit: u64) -> String {
    text.replace("{{notes_limit}}", &crate::agent::with_commas(notes_limit))
}

/// Dynamic mode and session memory sections interpolated at `{{mode}}` and
/// `{{memory}}` (`tools::LEAN`).
#[derive(Default)]
pub(crate) struct Extras<'a> {
    pub(crate) mode: &'a str,
    pub(crate) memory: &'a str,
}

/// Renders a built-in role around the shared tool instructions in tests.
/// `agent` names a subagent; `model` is the conversation's
/// model id, which the prompt names. A model with a short window
/// (`local::basic`) gets the `{{#local}}` blocks; one with the basic tools
/// only (`local::basic_tools`) none of the `{{#full}}` ones, and `{{#goal}}`
/// only with a goal. Every kit loaded.
#[cfg(test)]
pub(crate) fn system_prompt(folder: &Path, scratch: &Path, model: &str, agent: Option<&str>, goal: bool, role: &str) -> String {
    let mut kits: Vec<String> = ["AGENT", "WINDOW"].map(String::from).to_vec();
    if goal {
        kits.push("GOAL".into());
    }
    system_prompt_on(&crate::time::today_utc(), folder, scratch, model, agent, &kits, self::role(role).text, false, crate::agent::notes_limit(), Extras::default())
}

/// `system_prompt` dated `day`, with `kits` loaded (LOAD; a plugin model's
/// GOAL with a goal): a kit's block (`{{#window}}`, `{{#agents}}`,
/// `{{#goal}}`) only once it is. A conversation keeps the date and kits its
/// cache was written with (`prefix::Pin`), and the notes' limit it names.
///
/// With `tools::LEAN`, prompts are rendered verbatim: only the
/// `{{variables}}` and `{{#blocks}}` written in the prompt are expanded, and
/// nothing is appended behind the user's back.
#[allow(clippy::too_many_arguments)]
pub(crate) fn system_prompt_on(
    day: &str,
    folder: &Path,
    scratch: &Path,
    model: &str,
    agent: Option<&str>,
    kits: &[String],
    role_text: &str,
    custom: bool,
    notes_limit: u64,
    extras: Extras<'_>,
) -> String {
    let has = |k: &str| kits.iter().any(|x| x == k);
    let (short, basic) = (crate::local::basic(model), crate::local::basic_tools(model));
    let swarm = has("SWARM");
    if crate::tools::LEAN {
        // Built-in roles already include harness instructions verbatim;
        // expand {{tools}} only for non-custom plugin roles that still use it.
        let text = if !custom && strip_comments(role_text).contains("{{tools}}") {
            with_tools(role_text, TOOLS, false).unwrap()
        } else {
            strip_comments(role_text)
        };
        let text = keep_blocks(
            &text,
            &[
                ("full", !basic),
                ("local", short),
                ("goal", !basic || has("GOAL")),
                ("window", has("WINDOW")),
                ("monitor", false),
                ("agents", has("AGENT")),
                ("swarm", swarm),
                ("member", swarm),
                ("solo", !swarm),
            ],
        );
        let filled = fill_prompt(&text, folder, scratch, day, &crate::api::model_name(model), agent);
        let window = if !basic && has("WINDOW") { kit_prompt("WINDOW", agent) } else { String::new() };
        let agents = if !basic && agent.is_none() && has("AGENT") { kit_prompt("AGENT", agent) } else { String::new() };
        let swarm_text = if swarm { kit_prompt("SWARM", agent) } else { String::new() };
        let mcp = if basic { String::new() } else { crate::mcp::prompt_section(kits) };
        let out = filled
            .replace("{{window}}", window.trim())
            .replace("{{agents}}", agents.trim())
            .replace("{{swarm}}", swarm_text.trim())
            .replace("{{mcp}}", mcp.trim())
            .replace("{{mode}}", extras.mode.trim())
            .replace("{{memory}}", extras.memory.trim());
        return collapse_blanks(&out);
    }
    let text = with_tools(role_text, TOOLS, !custom).unwrap_or_else(|| {
        // A custom preset owns the base prompt. Only guidance for loaded kits
        // still joins the prefix, as it does for loaded MCP servers below.
        let mut text = strip_comments(role_text);
        let tools = strip_comments(TOOLS);
        for (block, active) in [("window", !basic && has("WINDOW")), ("monitor", !basic && has("MONITOR")), ("agents", !basic && agent.is_none() && has("AGENT")), ("swarm", swarm)] {
            if let Some(body) = active.then(|| block_body(&tools, block)).flatten() {
                text.push_str("\n\n");
                text.push_str(body.trim());
            }
        }
        text
    });
    let text = keep_blocks(&text, &[("full", !basic), ("local", short), ("goal", !basic || has("GOAL")), ("window", has("WINDOW")), ("monitor", has("MONITOR")), ("agents", has("AGENT")), ("swarm", swarm), ("member", swarm), ("solo", !swarm)]);
    let out = with_notes_limit(fill_prompt(&text, folder, scratch, day, &crate::api::model_name(model), agent), notes_limit);
    // Loaded MCP servers' instructions, as Claude Code adds them.
    let mcp = if basic { String::new() } else { crate::mcp::prompt_section(kits) };
    if mcp.is_empty() { out } else { format!("{}\n\n{mcp}", out.trim_end()) }
}

/// What the user's extra instructions go under, at a system prompt's end.
const EXTRA_HEAD: &str = "# Extra instructions from the user\n\n";

/// The extra instructions in force (empty: none).
static EXTRA_TEXT: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

#[cfg(test)]
thread_local! {
    /// A test's own extra instructions, for this thread only.
    pub(crate) static TEST_EXTRA: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Puts the "Extra instructions" setting in force.
pub(crate) fn set_extra(on: bool, text: &str) {
    *EXTRA_TEXT.write().unwrap_or_else(|e| e.into_inner()) = if on { text.trim().to_string() } else { String::new() };
}

/// `system` with the user's extra instructions at its end, if there are any.
pub(crate) fn with_extra(system: String) -> String {
    #[cfg(test)]
    if let Some(extra) = TEST_EXTRA.with_borrow(Clone::clone) {
        return join_extra(system, &extra);
    }
    join_extra(system, &EXTRA_TEXT.read().unwrap_or_else(|e| e.into_inner()))
}

/// (As the user wrote them: a `{{variable}}` in them isn't filled in.)
fn join_extra(system: String, extra: &str) -> String {
    match (system.trim_end(), extra) {
        (_, "") => system,
        ("", extra) => format!("{EXTRA_HEAD}{extra}"),
        (system, extra) => format!("{system}\n\n{EXTRA_HEAD}{extra}"),
    }
}

/// A system prompt without the extra instructions, and those.
pub(crate) fn split_extra(system: &str) -> (&str, Option<&str>) {
    system.split_once(EXTRA_HEAD).map_or((system, None), |(system, extra)| (system, Some(extra)))
}

fn collapse_blanks(text: &str) -> String {
    let mut out = text.replace("\r\n", "\n");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().to_string()
}

/// A kit's block of the prompt (`{{#window}}` for WINDOW, `{{#agents}}`
/// for AGENT), filled in: what LOAD returns of it before it joins the
/// system prompt.
pub(crate) fn kit_prompt(kit: &str, agent: Option<&str>) -> String {
    let block = match kit {
        "WINDOW" => "window",
        "MONITOR" => "monitor",
        "AGENT" => "agents",
        "SWARM" => "swarm",
        _ => return String::new(),
    };
    let text = strip_comments(TOOLS);
    let Some(inner) = block_body(&text, block) else { return String::new() };
    fill_prompt(inner, Path::new(""), Path::new(""), "", "", agent)
}

fn block_body<'a>(text: &'a str, block: &str) -> Option<&'a str> {
    let (open, close) = (format!("{{{{#{block}}}}}"), format!("{{{{/{block}}}}}"));
    Some(text.split_once(&open)?.1.split_once(&close)?.0)
}

/// Insert the shared instructions at `{{tools}}`. Built-in and plugin roles
/// still get them at the end if they omit the placeholder; custom presets don't.
fn with_tools(role: &str, tools: &str, append: bool) -> Option<String> {
    let role = strip_comments(role);
    let tools = strip_comments(tools);
    let tools = tools.trim();
    if role.contains("{{tools}}") {
        Some(role.replacen("{{tools}}", tools, 1))
    } else if append {
        Some(format!("{}\n\n{tools}", role.trim_end()))
    } else {
        None
    }
}

/// The text without its `<!-- comments -->`.
fn strip_comments(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        rest = rest[i..].find("-->").map_or("", |j| &rest[i + j + 3..]);
    }
    out.push_str(rest);
    out
}

/// Leaves out `<!-- comments -->` and fills in {{folder}}, {{scratch}},
/// {{date}}, {{model}}, {{os}} and {{agent}}, keeping the platform, main or
/// agent blocks that apply. The blank lines left where blocks were dropped
/// become one.
pub(crate) fn fill_prompt(text: &str, folder: &Path, scratch: &Path, date: &str, model: &str, agent: Option<&str>) -> String {
    let out = strip_comments(text);
    let out = keep_blocks(&out, &[("windows", cfg!(windows)), ("unix", !cfg!(windows)), ("main", agent.is_none()), ("agent", agent.is_some())]);
    let mut out = out.replace("\r\n", "\n");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim()
        .replace("{{folder}}", &folder.display().to_string())
        .replace("{{scratch}}", &scratch.display().to_string())
        .replace("{{date}}", date)
        .replace("{{model}}", model)
        .replace("{{os}}", os_name())
        .replace("{{agent}}", agent.unwrap_or(""))
}

/// The name of the system OAK runs on, for the prompt.
fn os_name() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        "freebsd" => "FreeBSD",
        other => other,
    }
}

/// Keeps the text of each `{{#name}}...{{/name}}` block whose name is kept,
/// and drops the blocks of the others.
fn keep_blocks(text: &str, blocks: &[(&str, bool)]) -> String {
    let mut out = text.to_string();
    for &(name, keep) in blocks {
        let (open, close) = (format!("{{{{#{name}}}}}"), format!("{{{{/{name}}}}}"));
        let mut s = String::new();
        let mut rest = out.as_str();
        while let Some(i) = rest.find(&open) {
            s.push_str(&rest[..i]);
            let body = &rest[i + open.len()..];
            let (inner, after) = match body.find(&close) {
                Some(j) => (&body[..j], &body[j + close.len()..]),
                None => (body, ""),
            };
            if keep {
                s.push_str(inner);
            }
            rest = after;
        }
        s.push_str(rest);
        out = s;
    }
    out
}

/// Where sessions' scratchpads go, in the working folder.
#[cfg(windows)]
pub(crate) const SCRATCH_ROOT: &str = ".oak\\tmp";
#[cfg(not(windows))]
pub(crate) const SCRATCH_ROOT: &str = ".oak/tmp";

/// The session's scratchpad: `.oak\tmp\tempN` in the working folder, made
/// the first time it is needed (N one past the highest there, from 0) and
/// made again if it was deleted. `.oak\.gitignore` keeps `tmp` out of git.
/// If the working folder can't hold it, a folder under the system's temp
/// folder stands in.
pub(crate) fn scratchpad(c: &mut Conversation) -> PathBuf {
    let root = c.folder.join(SCRATCH_ROOT);
    let made = if c.scratch.is_empty() {
        new_scratch(&root).map(|name| {
            c.scratch = name;
            c.save();
        })
    } else {
        std::fs::create_dir_all(root.join(&c.scratch))
    };
    if made.is_err() {
        let fallback = crate::temp_dir().join("oak").join(&c.id);
        let _ = std::fs::create_dir_all(&fallback);
        return fallback;
    }
    // (After a CD the name is the pad's full path, in the folder before.)
    let dir = root.join(&c.scratch);
    let ignore = dir.parent().and_then(Path::parent).unwrap_or(&root).join(".gitignore");
    if !ignore.exists() {
        let _ = std::fs::write(ignore, "# Oak's session scratchpads\ntmp/\n");
    }
    dir
}

/// Makes the next `tempN` folder in `root`: N is one past the highest
/// there (0 when there are none). Two sessions starting at once get
/// different folders, as making one that exists fails.
fn new_scratch(root: &Path) -> std::io::Result<String> {
    std::fs::create_dir_all(root)?;
    let mut n = std::fs::read_dir(root)?
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("temp")?.parse::<u64>().ok().map(|n| n + 1))
        .max()
        .unwrap_or(0);
    loop {
        let name = format!("temp{n}");
        match std::fs::create_dir(root.join(&name)) {
            Ok(()) => return Ok(name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each role's prompt has the tool instructions in it, filled in, with
    /// no placeholder, comment or run of blank lines left.
    #[test]
    fn roles_get_the_tool_instructions() {
        assert_eq!(role("").id, ROLES[0].id);
        assert_eq!(role("no such role").id, ROLES[0].id);
        // A plugin's role: looked up by its id, offered only if it says
        // so, and never in a built-in one's place.
        add_roles(&[
            oak_sdk::Role { id: "coordinator".into(), name: "Coordinator".into(), text: "You coordinate.\n\n{{tools}}\n\nRespect the user.".into(), offered: false, icon: "x".into() },
            oak_sdk::Role { id: "normal".into(), name: "Impostor".into(), text: "No.".into(), offered: true, icon: String::new() },
        ]);
        assert_eq!((role("coordinator").name, role("coordinator").icon), ("Coordinator", "x"));
        assert_eq!(role("normal").name, "Normal");
        // A super agent's and Oak's own are had only through the New screen's kinds.
        assert!(offered().all(|r| r.id != "coordinator" && r.id != SUPER_ROLE) && offered().all(|r| r.id != crate::overseer::ROLE) && offered().count() == ROLES.len() - 2);
        assert_eq!((role(SUPER_ROLE).id, role(SUPER_ROLE).name), (SUPER_ROLE, "Super agent"));
        let p = system_prompt(Path::new("F"), Path::new("S"), "claude-opus-5-5", None, false, SUPER_ROLE);
        assert!(p.starts_with("You are a super agent") && p.contains("Load the AGENT kit"));
        let p = system_prompt(Path::new("F"), Path::new("S"), "claude-opus-5-5", Some("agent 1 (x)"), false, SUPER_ROLE);
        assert!(p.starts_with("You are Oak, a coding agent") && !p.contains("You are a super agent"));
        let p = system_prompt(Path::new("F"), Path::new("S"), "claude-opus-5-5", None, false, "coordinator");
        let shell_line = if crate::tools::LEAN {
            "Every EXECUTE command starts in a fresh shell"
        } else {
            "Every EXECUTE and TASK command starts in a fresh shell"
        };
        assert!(p.starts_with("You coordinate.") && p.contains(shell_line) && !p.contains("{{"));
        for r in ROLES.iter() {
            for agent in [None, Some("agent 1 (x)")] {
                for model in ["claude-opus-5-5", "local/qwen"] {
                    let p = system_prompt(Path::new("F"), Path::new("S"), model, agent, false, r.id);
                    if crate::tools::LEAN {
                        assert!(p.contains("EXECUTE"), "{}", r.id);
                    } else {
                        assert!(p.contains(shell_line), "{}", r.id);
                        assert!(p.contains("never condescend or overexplain"), "{}", r.id);
                        assert!(p.contains("Never use bullets, middle dots, or em dashes as separators"), "{}", r.id);
                    }
                    assert!(p.contains("Working folder: F"), "{}", r.id);
                    assert!(!p.contains("{{") && !p.contains("<!--") && !p.contains("\n\n\n"), "{}: {p}", r.id);
                    assert_eq!(p.contains("You are a subagent"), agent.is_some());
                }
            }
        }
        let p = system_prompt(Path::new("F"), Path::new("S"), "claude-opus-5-5", None, true, "normal");
        if crate::tools::LEAN {
            assert!(p.starts_with("You are a coding agent") && p.contains("$SCRATCH") && p.contains("Goals: the user"));
        } else {
            let (tools, user) = (p.find("Every EXECUTE").unwrap(), p.find("Respect the user").unwrap());
            assert!(p.starts_with("You are Oak, a coding agent") && tools < user && p.contains("Goals: the user"));
        }
    }

    /// A local model has every tool, so the prompt tells it all another's
    /// does, and to read sparingly; a plugin's has the basic tools only.
    #[test]
    fn local_models_get_the_whole_prompt() {
        assert!(!crate::local::basic_tools("local/qwen") && crate::local::basic("local/qwen"));
        assert!(crate::local::basic_tools("plugin:x/y") && crate::local::basic("plugin:x/y"));
        let p = |model: &str| system_prompt(Path::new("F"), Path::new("S"), model, None, false, "normal-codex");
        let (local, plugin, claude) = (p("local/qwen"), p("plugin:x/y"), p("claude-opus-5-5"));
        assert!(local.contains("on demand via LOAD") && local.contains("<agent-message>") && local.contains("Your context is short") && local.contains("Goals: the user"));
        assert!(!plugin.contains("via LOAD") && plugin.contains("Your context is short"));
        assert!(claude.contains("on demand via LOAD") && !claude.contains("Your context is short"));
    }

    /// A kit's block is in the prompt only once it is loaded; LOAD returns
    /// it until then.
    #[test]
    fn kits_add_their_blocks() {
        let p = |kits: &[&str]| system_prompt_on("2026-11-06", Path::new("F"), Path::new("S"), "claude-opus-5-5", None, &kits.iter().map(|k| k.to_string()).collect::<Vec<_>>(), role("normal").text, false, 2_000, Extras::default());
        let (none, all) = (p(&[]), p(&["WINDOW", "AGENT"]));
        assert!(!none.contains("GUI app") && !none.contains("Subagents (AGENT) suit") && none.contains("Goals: the user"));
        assert!(all.contains("GUI app") && all.contains("Subagents (AGENT) suit"));
        assert!(!none.contains("\n\n\n") && !none.contains("{{"), "{none}");
        let w = kit_prompt("WINDOW", None);
        assert!(w.contains("GUI app") && !w.contains("{{") && all.contains(&w), "{w}");
        assert!(kit_prompt("AGENT", None).starts_with("Subagents (AGENT) suit"));
    }

    #[test]
    fn custom_preset_replaces_the_base_prompt() {
        let render = |text: &str, kits: &[String], extras: Extras<'_>| {
            system_prompt_on("2026-11-06", Path::new("F"), Path::new("S"), "claude-opus-5-5", None, kits, text, true, 2_000, extras)
        };
        let own = "<!-- comment -->\nWorking folder: {{folder}}\n{{#main}}My instructions.{{/main}}";
        assert_eq!(render(own, &[], Extras::default()), "Working folder: F\nMy instructions.");
        if crate::tools::LEAN {
            // Verbatim: nothing is appended unless its variable is written.
            let kits = vec!["AGENT".into(), "WINDOW".into(), "SWARM".into()];
            let extras = Extras { mode: "MODE_INFO", memory: "# Session memory\nGoal: ship" };
            assert_eq!(render(own, &kits, extras), "Working folder: F\nMy instructions.");
            // {{tools}} is not a variable.
            assert_eq!(render("Before {{tools}} After", &[], Extras::default()), "Before {{tools}} After");
            // Explicit kit, mode and memory variables expand where written.
            let full = render(
                "Base\n\n{{window}}\n\n{{agents}}\n\n{{swarm}}\n\n{{mode}}\n\n{{memory}}",
                &kits,
                Extras { mode: "MODE_INFO", memory: "# Session memory\nGoal: ship" },
            );
            assert!(full.contains("GUI app") && full.contains("Subagents (AGENT) suit") && full.contains("# You are the swarm coordinator"));
            assert!(full.contains("MODE_INFO") && full.contains("# Session memory\nGoal: ship"));
            assert!(!full.contains("Oak is the harness") && !full.contains("{{"));
        } else {
            let explicit = render("Before.\n\n{{tools}}\n\nAfter.", &[], Extras::default());
            assert!(explicit.starts_with("Before.\n\nOak is the harness") && explicit.ends_with("After."));
            assert_eq!(explicit.matches("Working folder: F").count(), 1);
            let loaded = render(own, &["AGENT".into(), "SWARM".into()], Extras::default());
            assert!(loaded.contains("Subagents (AGENT) suit") && loaded.contains("# You are the swarm coordinator"));
            assert!(!loaded.contains("Oak is the harness") && !loaded.contains("{{"));
        }
    }

    #[test]
    fn extra_instructions_go_at_the_end() {
        let system = "You are Oak.\n\n# Session memory\nGoal: ship";
        assert_eq!(join_extra(system.into(), ""), system);
        let with = join_extra(system.into(), "Be {{brief}}.");
        assert!(with.starts_with(system) && with.ends_with("\n\n# Extra instructions from the user\n\nBe {{brief}}."), "{with}");
        let (own, extra) = split_extra(&with);
        assert_eq!((own.trim_end(), extra), (system, Some("Be {{brief}}.")));
        assert_eq!(split_extra(system), (system, None));
        // A role with an empty prompt has them alone.
        assert_eq!(join_extra(String::new(), "Be brief."), "# Extra instructions from the user\n\nBe brief.");
    }

    /// A role without `{{tools}}` gets them after its text.
    #[test]
    fn tools_go_after_a_role_without_the_placeholder() {
        assert_eq!(with_tools("Be brief.\n", "<!-- c -->\nTOOLS\n", true).as_deref(), Some("Be brief.\n\nTOOLS"));
        assert_eq!(with_tools("A\n{{tools}}\nB", "TOOLS", false).as_deref(), Some("A\nTOOLS\nB"));
        // A `{{tools}}` named in a comment isn't the placeholder.
        assert_eq!(with_tools("<!-- goes where {{tools}} is -->\nA\n{{tools}}", "TOOLS", true).as_deref(), Some("\nA\nTOOLS"));
    }
}
