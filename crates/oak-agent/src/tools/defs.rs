// The tools the model gets: one definition per tool OAK runs
// (`run_definitions`), each family's actions merged into one tool
// (`families`). tools.rs runs and checks calls against these.

use super::*;

/// The tools the model gets: the tools OAK runs, with each family's as
/// one tool, every kit's included (LOAD and UNLOAD aren't). A sub-orchestrator
/// (`spawner`) sees AGENT as the main session does (its own agents),
/// without ASK and progress meters.
pub fn definitions_as(agent: bool, spawner: bool, basic: bool, goal: bool) -> Vec<Value> {
    let mut all = run_definitions(agent, spawner, basic, goal);
    all.retain(|d| d["name"] != "LOAD" && d["name"] != "UNLOAD");
    families(all, agent && !spawner)
}

/// The tools OAK runs (one for each family action), which calls are
/// checked and repaired against.
pub fn run_definitions(agent: bool, spawner: bool, basic: bool, goal: bool) -> Vec<Value> {
    let Value::Array(mut all) = definitions_with(agent && !spawner) else { unreachable!() };
    if !agent && !basic && crate::agent::advisor::installed() {
        use crate::agent::advisor::{DESCRIPTION, SEND_TOOL};
        all.push(json!({
            "name": SEND_TOOL,
            "description": DESCRIPTION,
            "input_schema": {"type": "object", "properties": {"message": {"type": "string"}}, "required": ["message"]},
            "eager_input_streaming": true,
        }));
    }
    if !agent && !basic {
        all.extend(crate::overseer::kit::definitions());
    }
    if agent {
        all.retain(|d| allowed(d["name"].as_str().unwrap_or(""), agent, spawner));
    }
    if basic {
        all.retain(|d| {
            let n = d["name"].as_str().unwrap_or("");
            // A subagent keeps AGENT, to write to the main session and its
            // siblings (a main session on a basic model starts no agents).
            BASIC_TOOLS.contains(&n) || (agent && n.starts_with("AGENT_")) || (goal && GOAL_TOOLS.contains(&n))
        });
        // It sees no images: SEARCH finds pages only.
        if let Some(d) = all.iter_mut().find(|d| d["name"] == "SEARCH") {
            *d = search_tool(false);
        }
    }
    all
}

/// SEARCH: for pages, and with `images` for images too (a search for
/// them, and one of them in full), which a call can then ask for without
/// an objective or queries.
fn search_tool(images: bool) -> Value {
    let mut description = "Search the web, like a search engine: returns a ranked list of pages, each with its title, link and a summary (not the page text). Use action=fetch on every link you want to read in full. Give the objective in plain words and one or more keyword queries; the queries run in parallel and their results are merged. By default `auto` asks DuckDuckGo, Parallel, and (when an Antigravity account is signed in) Google (Antigravity) at once and merges their rankings; `provider` asks only one. Note: Google (Antigravity) is Gemini AI search grounding (synthesized snippets and cited sources), not raw Google SERP rankings. `recency` keeps results to the past day, week, month or year. A query may keep to one site with site:example.com.".to_string();
    let mut properties = json!({
        "objective": {"type": "string", "description": "What you are trying to find out"},
        "queries": {"type": "array", "items": {"type": "string"}, "description": "1-5 keyword queries"},
        "provider": {"type": "string", "enum": ["auto", "ddg", "parallel", "google"], "description": "auto (default) asks all active engines; google uses Antigravity AI search grounding (not raw Google SERP)"},
        "recency": {"type": "string", "enum": ["day", "week", "month", "year"], "description": "Only results from the past day, week, month or year (optional; Parallel and Google (Antigravity) treat it as a preference)"},
        "max_results": {"type": "integer", "description": "How many results, 1-20 (default 10)"},
        "page": {"type": "integer", "description": format!("2 to {}: the results after those of the page before, for the same queries and max_results", search::MAX_PAGE)},
    });
    if images {
        description.push_str(" With `images` it searches for images instead, e.g. screenshots of an app's UI to work from: returns one picture, a sheet of the results' thumbnails, each with its number, title and the start of its link under it, and each one's title, size and site as text. `image` then shows one of them in full, with its link and its page's, and saves its file in the scratchpad's `images` folder (READ shows it again, DISPLAY shows it to the user).");
        properties["max_results"]["description"] = json!(format!("How many results, 1-20 (default 10); images, 1-{} (default {})", image_search::MAX_IMAGES, image_search::DEFAULT_IMAGES));
        properties["images"] = json!({"type": "boolean", "description": "Search for images instead of pages, with the same objective and queries, e.g. \"Blender 4 compositor node editor screenshot\""});
        properties["image"] = json!({"type": "string", "description": "Instead of a search (no objective or queries): the number of an image on a sheet, or any image's URL, to see it in full"});
    }
    let required: &[&str] = if images { &[] } else { &["objective", "queries"] };
    json!({
        "name": "SEARCH",
        "description": description,
        "input_schema": {"type": "object", "properties": properties, "required": required},
        "eager_input_streaming": true,
    })
}

/// The tools a session gets with `kits` loaded: a kit's tools only once it
/// is (`kit_of`), and LOAD for the others. A model with the basic tools
/// has no kits but GOAL, which comes with a goal.
pub fn definitions_with_kits(agent: bool, spawner: bool, basic: bool, kits: &[String]) -> Vec<Value> {
    definitions_with_policy(agent, spawner, basic, kits, &Policy::default())
}

pub fn definitions_with_policy(agent: bool, spawner: bool, basic: bool, kits: &[String], policy: &Policy) -> Vec<Value> {
    let has = |k: &str| kit_loaded(kits, k);
    let mut all = run_definitions(agent, spawner, basic, has("GOAL"));
    let loadable = available_kits(agent, policy);
    // MCP servers are kits too (`crate::mcp`), not for a model with the basic tools.
    let servers = if basic { vec![] } else { crate::mcp::kits().into_iter().filter(|(n, _)| policy.allows(n)).collect() };
    all.retain(|d| {
        let name = d["name"].as_str().unwrap_or("");
        if !policy.allows(name) { return false; }
        match name {
            "LOAD" | "UNLOAD" => !loadable.is_empty() || !servers.is_empty(),
            // A swarm's member talks on the board only: no AGENT.
            _ if agent && has("SWARM") && name.starts_with("AGENT_") => false,
            _ => basic || kit_of(name, agent).is_none_or(has),
        }
    });
    if let Some(load) = all.iter_mut().find(|d| d["name"] == "LOAD") {
        *load = load_tool(&loadable, &servers);
    }
    let mut out = families(all, agent && !spawner);
    // A loaded server's tool, after Oak's (also one switched off since:
    // its calls then say so).
    if !basic {
        for k in kits {
            if let Some(server) = crate::mcp::server_of_kit(k) {
                out.extend(crate::mcp::tool_defs(&server, policy));
            }
        }
    }
    out
}

/// The tools a chat gets (`CHAT_TOOLS`), the same for every model: no
/// kits, no LOAD.
pub fn chat_definitions_for(policy: &Policy) -> Vec<Value> {
    let mut all = run_definitions(false, false, false, false);
    all.retain(|d| d["name"].as_str().is_some_and(|n| chat_allows(n) && policy.allows(n)));
    families(all, false)
}

/// The kits a session can load: a subagent has AGENT always (to reach the
/// main session) and no browser. BROWSER and WINDOW are protocols too
/// (`crate::mcp`, this repository's `protocols/`): there only while
/// switched on.
pub fn kits_for(agent: bool) -> Vec<&'static str> {
    KITS.iter()
        .map(|(k, _)| *k)
        .filter(|k| {
            if LEAN {
                !agent || matches!(*k, "WEB" | "TIME" | "ACCOUNTS" | "WINDOW" | "TRANSCRIPT")
            } else {
                !agent || *k == "WINDOW" || *k == "MONITOR" || *k == "TRANSCRIPT"
            }
        })
        .filter(|k| !NATIVE.contains(k) || crate::mcp::enabled(&k.to_lowercase()))
        .filter(|k| *k != "ADVISOR" || crate::agent::advisor::installed())
        .collect()
}

pub fn available_kits(agent: bool, policy: &Policy) -> Vec<&'static str> {
    kits_for(agent).into_iter().filter(|kit| policy.kit(kit) && (*kit != "ADVISOR" || policy.allows("ADVISOR_SEND"))).collect()
}

/// The kits: what each is, as LOAD's description says (BROWSER's and
/// WINDOW's from their protocol files).
const KITS: &[(&str, &str)] = &[
    ("WEB", "search the web (pages and images), fetch readable web pages, and screenshot URLs"),
    ("TIME", "anything by the clock: remind yourself later, wait until a command succeeds or its output changes without spending turns on it, and run things for the user at set times, here or in new conversations"),
    ("PROGRESS", "live progress meters shown to the user under the goal"),
    ("ACCOUNTS", "check OpenRouter credit balance and spend"),
    ("AGENT", "subagents (only when the user asks for them)"),
    ("ADVISOR", "a persistent second-opinion agent (only when the user asks for Advisor)"),
    ("BROWSER", ""),
    ("WINDOW", ""),
    ("SWARM", "coordinating a swarm of agents on a shared board"),
    ("TRANSCRIPT", "read and search conversation transcripts (yours, or a subagent's / swarm member's) via ephemeral text files in Oak's data folder"),
];

/// Oak's kits that are protocols as well.
const NATIVE: [&str; 2] = ["BROWSER", "WINDOW"];

/// The kit tool OAK runs `tool` belongs to, for a session (`agent`: a
/// subagent's AGENT is always there; a swarm's member has SWARM from its
/// start).
pub fn kit_of(tool: &str, agent: bool) -> Option<&'static str> {
    if tool == crate::agent::advisor::SEND_TOOL {
        return Some(crate::agent::advisor::KIT);
    }
    if LEAN {
        if matches!(tool, "SEARCH" | "FETCH" | "SCREENSHOT") {
            return Some("WEB");
        }
        if tool.starts_with("HEARTBEAT_") || tool.starts_with("SCHEDULE_") || tool.starts_with("TIME_") || tool == "TIMER_START" {
            return Some("TIME");
        }
        if tool.starts_with("PROGRESS_") {
            return Some("PROGRESS");
        }
        if tool == "ACCOUNTS" {
            return Some("ACCOUNTS");
        }
    }
    // (No session can load it: Oak's own conversations have it from their
    // start, `crate::overseer`.)
    if tool.starts_with("OAK_") {
        return Some(crate::overseer::kit::KIT);
    }
    if tool.starts_with("SWARM_") {
        return Some("SWARM");
    }
    if tool.starts_with("TRANSCRIPT_") {
        return Some("TRANSCRIPT");
    }
    if tool.starts_with("BROWSER_") {
        return Some("BROWSER");
    }
    if tool.starts_with("WINDOW_") {
        return Some("WINDOW");
    }
    if !LEAN && tool.starts_with("MONITOR_") {
        return Some("MONITOR");
    }
    (!agent && tool.starts_with("AGENT_")).then_some("AGENT")
}

/// LOAD, offering `kits` and MCP `servers` (name, what it is).
fn load_tool(kits: &[&str], servers: &[(String, String)]) -> Value {
    let describe = |k: &str, d: &str| {
        if d.is_empty() {
            if LEAN && k == "BROWSER" {
                "BROWSER: Oak's browser (a real Chromium you can open and drive)".to_string()
            } else if k == "WINDOW" && !super::WINDOW_TOOL {
                // (Instructions only: there is no hidden desktop here.)
                "WINDOW: how to try GUI apps on a virtual display (Xvfb), off the user's screen".to_string()
            } else {
                format!("{k}: {}", crate::mcp::native_description(k))
            }
        } else {
            format!("{k}: {d}")
        }
    };
    let list: Vec<String> = KITS.iter().filter(|(k, _)| kits.contains(k)).map(|(k, d)| describe(k, d)).chain(servers.iter().map(|(n, d)| format!("{n}: {d}"))).collect();
    let mut description = format!(
        "Loads a kit: tools or instructions you don't have by default. Its instructions come back as the result, and its tool is yours from then on. Load one only when the task needs it. Kits: {}.",
        list.join("; ")
    );
    if !servers.is_empty() {
        description += " Kits for a program (an MCP server's) have one tool named after the kit, its actions the server's tools.";
    }
    let names: Vec<&str> = kits.iter().copied().chain(servers.iter().map(|(n, _)| n.as_str())).collect();
    json!({
        "name": "LOAD",
        "description": description,
        "input_schema": {"type": "object", "properties": {
            "name": {"type": "string", "enum": names},
            "input": {"type": "object", "description": "Only when Oak says a loaded tool isn't in your tool list yet: that tool's input, to call it through LOAD."},
        }, "required": ["name"]},
        "eager_input_streaming": true,
    })
}

/// For a kit loaded where tools can't be added mid-conversation: its tool
/// as text (what it does, its actions and their fields), since the model
/// calls it through LOAD until it joins the list.
pub fn kit_help_for(kit: &str, agent: bool, policy: &Policy) -> String {
    if kit == "BROWSER" && policy.is_empty() {
        return browser_help();
    }
    let all = families(run_definitions(agent, false, false, false).into_iter().filter(|d| d["name"].as_str().is_some_and(|n| policy.allows(n))).collect(), agent);
    let Some(d) = all.iter().find(|d| d["name"] == kit) else { return String::new() };
    let required: Vec<&str> = d["input_schema"]["required"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect();
    let fields: Vec<String> = d["input_schema"]["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| {
            let what = v["enum"].as_array().map(|e| e.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("|")).unwrap_or_else(|| v["type"].as_str().unwrap_or("").to_string());
            let desc = v["description"].as_str().map(|d| format!(" ({d})")).unwrap_or_default();
            format!("- {k}{}: {what}{desc}", if required.contains(&k.as_str()) { "" } else { "?" })
        })
        .collect();
    format!("{kit}: {}\nFields:\n{}", d["description"].as_str().unwrap_or(""), fields.join("\n"))
}

/// What each family is, before its actions.
fn family_intro(family: &str, agent: bool) -> String {
    match family {
        "TASK" => format!("Background commands ({}, working folder).", SHELL.1),
        "WEB" => "Web tools.".into(),
        "NOTE" => "Your notes, which stay in your system prompt.".into(),
        "HEARTBEAT" => "Reminders while you are idle.".into(),
        "TIME" if agent => "Messages to yourself by the clock, while Oak is open. One without a check waits until you are idle. End your turn to wait: never sleep or poll for it.".into(),
        "TIME" => "Messages by the clock, while Oak is open: to yourself, or for the user at times they asked for. A reminder to yourself without a check waits until you are idle. To wait, end your turn: never sleep or poll. The user sees all of it on Home and can change it. What the user or another conversation set, change or stop only when the user asks; don't set up recurring work they didn't ask for.".into(),
        "PROGRESS" if LEAN => "Live progress meters shown to the user under the goal.".into(),
        "PROGRESS" => "Only when the user asks for one.".into(),
        "OAK" => "Oak itself, the app the user is looking at: what it shows, its tabs and conversations, its settings, its plugins (music) and the computer's volume. The user sees each change at once.".into(),
        "GOAL" => "Only while a goal is set. A goal is separate from the user's ordinary requests: the user sets it explicitly, it arrives in a <goal> message and stays listed under \"Goal\" in your system prompt until finished. With no goal listed there, there is none: don't use this tool, even for a big task.".into(),
        "BROWSER" if LEAN => FAST_INTRO_LEAN.into(),
        "BROWSER" => FAST_INTRO.into(),
        "WINDOW" if cfg!(target_os = "linux") => "The user's own desktop (desktop:0), with their real mouse and keyboard, in any conversation: use it when the user asks or the task needs it. Start with action=attach, which asks their permission (in Skydive it is attached already). The desktop shows its own permission dialog at first use and can end control at any time. You drive it with action=act, a plan in a compact command language.".into(),
        "WINDOW" => "GUI apps on Oak's hidden desktop, attached user windows (user:0x…), and full desktop monitors (desktop:0, …). You drive the current target with action=act: a fast plan in a compact command language, run immediately as you write it, with Windows UI Automation (UIA) control IDs/labels and pixel coordinates. On desktop:N, mouse actions use cursor-free UIA/background messages by default so the user's real mouse is not hijacked (`realclick`/`realdrag` available if an app ignores background clicks). Use action=start (or `apps`/`open` in action=act) to list and launch installed Windows Start Menu apps. Coordinates are pixels in the window's client area (or monitor pixels for desktop:N), as in screenshots.".into(),
        "MONITOR" => "Watches in the background, for you: a command's output or a task's, each new line (or matching line) sent to you as a <task-notification> as it appears, while your turns go on or you are idle. Nothing to wait or poll for.".into(),
        "SWARM" => "Your swarm (/swarm): its members, each an Oak agent in its own conversation in this folder, and the board they share. There are no private messages: everything goes on the board, and a post reaches at once (waking them) only the members it names: @name, @group for numbered members (fix for fix-1, fix-2...), @all".into(),
        "TRANSCRIPT" => "Inspect conversation transcripts without bloating memory: generates an ephemeral readable text file in Oak's data folder (auto-deleted after ~30 minutes) and returns both its path and the raw conversation JSON path so you can also READ or rg directly. Omit `id` for your own earlier history (including parts summarized by smart context), or pass a subagent's numeric ID or swarm `@name`.".into(),
        "AGENT" if agent => "The main session (id 0) and its other subagents.".into(),
        "AGENT" => "Subagents: other agents with your tools (except ASK), working in this folder in the background. Their messages, and the final reply each sends when it ends its turn, come to you as <agent-message> blocks with your next request.".into(),
        _ => String::new(),
    }
}

/// Puts the tools of each family into one: at the place of its first, with
/// what the family is and then what each action does (its tool's
/// description), all their fields, and `action`.
fn families(tools: Vec<Value>, agent: bool) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for t in tools {
        let name = t["name"].as_str().unwrap_or("").to_string();
        // EXECUTE does all of it.
        if LEAN && name.starts_with("TASK_") {
            continue;
        }
        let Some((family, action)) = family_of(&name) else {
            out.push(t);
            continue;
        };
        let at = match out.iter().position(|d| d["name"] == family) {
            Some(i) => i,
            None => {
                out.push(json!({
                    "name": family,
                    "description": family_intro(family, agent),
                    "input_schema": {"type": "object", "properties": {"action": {"type": "string", "enum": []}}, "required": ["action"]},
                    "eager_input_streaming": true,
                }));
                out.len() - 1
            }
        };
        let d = &mut out[at];
        let desc = d["description"].as_str().unwrap_or("").to_string();
        let sep = if desc.contains("`action`") { "; " } else { " `action`: " };
        d["description"] = json!(format!("{desc}{sep}{action}: {}", t["description"].as_str().unwrap_or("").trim_end_matches('.')));
        d["input_schema"]["properties"]["action"]["enum"].as_array_mut().unwrap().push(json!(action));
        for (k, v) in t["input_schema"]["properties"].as_object().into_iter().flatten() {
            if d["input_schema"]["properties"].get(k).is_none() {
                d["input_schema"]["properties"][k] = v.clone();
            }
        }
    }
    for d in out.iter_mut().filter(|d| FAMILIES.iter().any(|(f, _)| d["name"] == *f)) {
        d["description"] = json!(d["description"].as_str().unwrap_or("").trim().to_string() + ".");
    }
    out
}

/// What BROWSER is, before its actions.
const FAST_INTRO: &str = "Oak's browser: a real Chromium, which exists from action=open to action=close. The user sees it as a preview beside the transcript and can expand it to use it at the same time. You drive its active tab with action=act: a plan in a short command language, run line by line (or `;`-separated) while you write it. Coordinates are viewport CSS pixels, as in its screenshots. Only use it when the user explicitly asks you to use the browser tool.";

/// What BROWSER is in the lean toolset (without the user-permission gate).
const FAST_INTRO_LEAN: &str = "Oak's browser: a real Chromium, which exists from action=open to action=close. The user sees it as a preview beside the transcript and can expand it to use it at the same time. You drive its active tab with action=act: a plan in a short command language, run line by line (or `;`-separated) while you write it. Coordinates are viewport CSS pixels, as in its screenshots.";

/// BROWSER act: the command language and how to plan in it.
const FAST_ACT: &str = r#"run `commands`, a plan of commands (one per line, or separated by `;`), in the active tab. Each command runs as soon as you have written it (while you write the rest), every action waits for the page to go quiet, and the first command that fails ends the plan: the later lines are reported as not run. The result says what each line did, then lists the page: controls as [id] kind "label" (with value=, options=, checked, disabled, focused, offscreen, (col: header), (in: "row text")), and visible text as quoted lines in page order (text just above or inside a control usually belongs to it). An id stays with its element across listings and re-renders, so ids from an earlier listing work when what they name is back.
Targets T: an id from the listing, or quoted visible text, looked up on the live page when the line runs (waiting up to a second, so it works on things earlier lines make appear): "Save", or "Edit" near "Theo Patel" (the match closest to that text, in its row first). A field's label names the field.
click T [x3] ... | dblclick T ... | rclick T ... | hover T ... (multiple targets batch in order: e.g. click "File" "Save" or click 12 15 18)
type T "text" (replaces its value; picks the option of a drop-down; \n is a new line) | append T "text" | clear T | type_here "text" (into what has the focus)
press KEY ... (Enter, Tab, Escape, ArrowDown, Control+a; press T KEY focuses T first) | select T "option"
scroll up|down|left|right [px] | scroll T (into view) | drag T to T | drag T by DX DY
clickxy X,Y ... (batched coordinate clicks, e.g. clickxy 100,200 300,400) | stroke X,Y X,Y ... (press, move through the points, release: drawing on canvases)
find "text" (scrolls to it on the page and highlights it; returns the passage around it) | show T ["note"] (highlights a control for the user)
goto URL | back | forward | reload | newtab [URL] | tab ID | tabs | closetab [ID]
dialog accept|dismiss ["text"] (answers the open alert, confirm or prompt; before the click that opens one, answers that one)
upload T "file" ... (relative to the working folder) | wait S (up to 10) | waitfor "text" [gone] [timeout=S]
peek T T ... [then COMMAND] (opens each in turn and returns what appeared for each, e.g. then press Escape)
eval "script" (JavaScript in the page: its value, promises awaited; keep on its own line)
look (stops here: the result lists the page) | screenshot (stops here, with an image of the viewport instead of the list)
resize W H [mobile] | emulate key=value ... (user_agent, locale, timezone, latitude, longitude, color_scheme, offline, headers, permissions, reset) | cookies [all] [url=U] [path=FILE] | setcookies path=FILE or cookies=[...] | deletecookies [name=N] [url=U] [domain=D] [all] | cleardata [what=all|cookies|storage|cache] [origin=O] | console | network [filter=F] [id=N] [path=FILE] | profiles [delete=NAME]
# text (a note to yourself; nothing runs)
Write the whole plan you can already see, not one step: plan through page changes with quoted-text targets for what will be there (dialog buttons, the next form's fields, menu entries), e.g. click "Contacts" / click "Edit" near "Theo Patel" / type "Phone" "+1 555 0100" / click "Save". End with look only when what follows depends on something you must read first. To read several items' details, peek them all at once rather than opening them one by one. Canvas apps: screenshot for coordinates, then clickxy and stroke."#;

/// WINDOW act: fast streaming desktop & GUI command language.
const WINDOW_FAST_ACT: &str = r#"run `commands`, a plan of commands (one per line, or separated by `;`), on the current target (or `window`). Each command runs immediately as you write it, and the first error ends the plan. Input commands log `-> sent` (meaning input was dispatched, not verified by the app—use `shot` or `look` to verify before risky follow-ups). At the end, Oak returns the action log and a Windows UI Automation (UIA) control listing as [id] kind "label" (x,y), plus a screenshot when you ask for `shot` or when UIA exposes no controls (games, canvases, Blender).
Coordinates match the sent screenshot 1:1 (including UIA `(x,y)`, clicks, drags, bubbles, and highlights—no manual scaling needed).
On desktop:N targets, mouse actions are cursor-free by default (UIA patterns + background window messages — the user's real mouse is not moved). If a custom/DirectInput app ignores background clicks or drags, use `realclick` / `realdblclick` / `realrclick` / `realdrag` (which immediately restore the user's cursor afterwards).
Targets T: `X,Y` pixel coordinates (in screenshot space), a UIA control `[id]` / `id`, or quoted label `"Save"` (optionally `near "Text"`).
focus "Title/exe" (brings matching window to foreground) | expect "Title/exe" (pins this batch to that foreground window—aborts immediately if focus changes; `expect off` clears) | pace MS (optional pause between actions, 0–500 ms, useful for 3D/game viewports)
click T [x3] ... | dblclick T ... | rclick T ... | move T ... (batch multiple targets on one line: e.g. click 100,200 300,400 500,600 or click "File" "Save")
realclick T ... | realdblclick T ... | realrclick T ... | realdrag T1 to T2 (hardware SendInput fallback, cursor restored)
type "text" (sends real layout keystrokes where focus is; \n and \t supported) | type T "text" (clicks T, Ctrl+A, types) | append T "text" | type_here "text" | type_keys "text"
key KEY ... | press KEY ... (enter, tab, escape, backspace, delete, up/down/left/right, home, end, pageup, pagedown, f1-f12, space, ctrl+s, shift+d, shift+tab, alt+f4, win+r; batch multiple keys: press tab tab enter)
drag T1 to T2 [right] [throw] (e.g. drag 100,200 to 400,300)
scroll [T] LINES | scroll up|down [LINES] (positive LINES scrolls up, negative down)
apps [filter] (lists installed Windows Start Menu apps) | open "App Name" / start "App Name" (launches a Start Menu app, UWP/Store app, or ms-settings: URI directly)
resize W H (windows only) | window ID (switch target mid-plan: hidden:0x…, user:0x…, desktop:0) | wait S (up to 10)
say "text" | status "2-4 words" | bubble T "note" | highlight T [W H] ["note"] | clear (on-screen Skydive overlays)
look (stops here, returns fresh UIA listing) | shot (stops here, returns screenshot + UIA listing)
# text (a note to yourself; nothing runs)
Write full multi-step plans in one call. Pin risky keyboard batches with `expect "AppName"` (or `focus "AppName"; expect "AppName"`). For desktop:N targets, tapping Escape stops a running plan immediately."#;

/// WINDOW act on Linux (`window_linux.rs`).
const WINDOW_LINUX_ACT: &str = r#"run `commands`, a plan of commands (one per line, or separated by `;`), on the user's desktop. The first error ends the plan. `sent` means the input was sent, not that the app took it: the screenshot every plan ends with shows that.
Targets T are `X,Y` pixels in the last screenshot (there is no control listing).
click T [x3] ... | dblclick T ... | rclick T ... | move T ... (several targets on one line: click 100,200 300,400)
type "text" (where the focus is; \n and \t work) | type T "text" (clicks T, Ctrl+A, types) | append T "text"
key KEY ... (enter, tab, escape, backspace, delete, up/down/left/right, home, end, pageup, pagedown, f1-f12, space, ctrl+s, alt+f4, super; several: key tab tab enter)
drag T to T [right] | scroll [T] N (wheel notches: positive up, negative down) | scroll up|down [N]
focus "Title or program" (brings that window to the front; KDE) | expect "Title or program" (stops the plan unless that window is in front, checked before every input; `expect off` clears; KDE)
apps [filter] (installed apps) | open "App Name" | wait S (up to 10) | pace MS (a pause after each input, up to 500)
say "text" | status "2-4 words" (Skydive's bar)
shot (stops here with a screenshot)
# text (a note to yourself; nothing runs)
Pin risky keyboard input with `focus "App"; expect "App"`."#;

/// BROWSER action=help: each action, what it does and its fields.
pub fn browser_help() -> String {
    let defs = definitions_with(false);
    let mut out = String::from(
        "BROWSER drives Oak's browser: a real Chromium page, which exists from action=open to action=close (the other actions fail while it is closed). The user sees it as a preview beside the transcript and can expand it to use it at the same time. One page. Coordinates are viewport CSS pixels, as in its screenshots. Fields go beside `action`.\n",
    );
    let Some((_, actions)) = FAMILIES.iter().find(|(f, _)| *f == "BROWSER") else { return out };
    for (action, tool) in actions.iter().filter(|(a, _)| *a != "help") {
        let Some(d) = defs.as_array().into_iter().flatten().find(|d| d["name"] == *tool) else { continue };
        let required: Vec<&str> = d["input_schema"]["required"].as_array().into_iter().flatten().filter_map(|r| r.as_str()).collect();
        let fields: Vec<String> = d["input_schema"]["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{k}{}: {}", if required.contains(&k.as_str()) { "" } else { "?" }, v["type"].as_str().unwrap_or("")))
            .collect();
        let fields = if fields.is_empty() { String::new() } else { format!(" ({})", fields.join(", ")) };
        out += &format!("- {action}{fields}: {}\n", d["description"].as_str().unwrap_or(""));
    }
    out
}

fn definitions_with(agent: bool) -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name": name,
            "description": description,
            "input_schema": {"type": "object", "properties": properties, "required": required},
            "eager_input_streaming": true,
        })
    };

    let (send, list) = if agent {
        (
            "message the main session (id 0) or another subagent; it arrives with their next request, even mid-work, and wakes them if idle. Your final reply reaches the main session by itself, so use this for what it should know sooner: progress, findings it is waiting for, or a question",
            "the main session (id 0) and its subagents: ID, state (working, idle or paused), name",
        )
    } else {
        (
            "message agent `id`, to steer it, answer it or give it more to do; it arrives with its next request, even mid-work (after the tools it is running), and wakes it if idle",
            "your subagents: ID, state (working, idle or paused), when it last changed, name",
        )
    };
    let mut all = json!([
        tool("READ", "Read a file. Text files come back with line numbers (use offset/limit, default 2000 lines). PDFs return extracted text by page (offset/limit are 1-based page numbers, default 20 pages). Images (PNG, JPEG, GIF, WebP) come back as the image. Audio files (MP3, WAV, OGG, M4A, FLAC, OPUS, AAC) return a timestamped transcript and a description of the other sounds (use start_sec/end_sec to window long files). Videos (MP4, MOV, WebM, MKV, etc.) return a timestamp-labeled frame contact sheet (use start_sec, end_sec, frames or fps; pass audio=true to also transcribe/describe the video's audio track).",
            json!({"path": {"type": "string", "description": "File path, absolute or relative to the working folder"},
                   "offset": {"type": "integer", "description": "1-based line (text) or page (PDF) to start at"},
                   "limit": {"type": "integer", "description": "Number of lines (text) or pages (PDF) to read"},
                   "start_sec": {"type": "number", "description": "Audio/video: start time in seconds (default 0)"},
                   "end_sec": {"type": "number", "description": "Audio/video: end time in seconds"},
                   "frames": {"type": "integer", "description": "Video: number of frames on the contact sheet (1-24, default 12)"},
                   "fps": {"type": "number", "description": "Video: sample rate in frames per second (overrides frames, capped at 24 frames)"},
                   "audio": {"type": "boolean", "description": "Video: also include a timestamped speech & sound description of the audio track (default false)"}}), &["path"]),
        tool("WRITE", "Create or overwrite a file with the given content. Parent folders are created.",
            json!({"path": {"type": "string"}, "content": {"type": "string"}}), &["path", "content"]),
        tool("EDIT", "Replace exact strings in a file. For one edit, pass old_string and new_string (old_string must appear exactly once unless replace_all is true). For several separate non-overlapping edits in the same file, pass `edits`: an array of `{old_string, new_string, replace_all?}` objects, all located against the pre-edit file and applied atomically in one pass. Read the file first.",
            json!({"path": {"type": "string"},
                   "old_string": {"type": "string"},
                   "new_string": {"type": "string"},
                   "replace_all": {"type": "boolean"},
                   "edits": {"type": "array", "description": "Multiple non-overlapping edits to apply atomically to the same file",
                             "items": {"type": "object", "properties": {
                                 "old_string": {"type": "string"},
                                 "new_string": {"type": "string"},
                                 "replace_all": {"type": "boolean"}},
                                 "required": ["old_string", "new_string"]}}}), &["path"]),
        if LEAN {
            tool("EXECUTE", &format!("Run a command in {} in the working folder ($SCRATCH is your scratchpad path). Without `action`, runs `command` and waits up to `timeout` seconds of inactivity ({EXECUTE_TIMEOUT_MIN} to {EXECUTE_TIMEOUT_MAX}, default {EXECUTE_TIMEOUT_DEFAULT}) with a hard check-in at twice `timeout`. A command still running then keeps running: wait for it again with `action=\"continue\"`, end it with `action=\"stop\"`, or go on with anything else, and you are told when it ends, with its output. Set `background: true` for servers, watchers and long-running jobs: it returns at once with a task ID and a log path (`$SCRATCH/task-output/task<id>.output`), and you are told when it ends in the same way. `action=\"list\"` shows the commands still running and those that ended.", SHELL.0),
                json!({"action": {"type": "string", "enum": ["run", "continue", "stop", "list"], "description": "Omit (or \"run\") to run `command`; continue: wait again, with the same timeout; stop: SIGINT, then SIGKILL after 2 seconds; list: ID, running time, status, log path and start of each command"},
                       "command": {"type": "string", "description": "Shell command to run (required when running a command)"},
                       "summary": {"type": "string", "description": SUMMARY},
                       "timeout": {"type": "integer", "description": format!("Optional inactivity timeout in seconds ({EXECUTE_TIMEOUT_MIN} to {EXECUTE_TIMEOUT_MAX}, default {EXECUTE_TIMEOUT_DEFAULT}); hard check-in at 2x timeout")},
                       "background": {"type": "boolean", "description": "Start it in the background and return at once"},
                       "id": {"type": "integer", "description": "Which command to continue or stop, by its task ID; only needed when several are running"}}), &[])
        } else {
            tool("EXECUTE", &format!("Run a command in {} in the working folder and wait up to `timeout` seconds ({EXECUTE_TIMEOUT_MIN} to {EXECUTE_TIMEOUT_MAX}). If it is still running then, or the user sends a message, it keeps running as a background task and you get its task ID.", SHELL.0),
                json!({"command": {"type": "string"},
                       "summary": {"type": "string", "description": SUMMARY},
                       "timeout": {"type": "integer", "description": "Seconds to wait; pick one that fits the command"}}), &["command", "summary", "timeout"])
        },
        tool("CD", "Switch your working folder to `path`, an existing folder, for the rest of the session: relative paths, EXECUTE and new tasks use it from then on (running tasks keep theirs; your scratchpad stays where it is). Runs on its own, after the calls before it in the reply and before those after it.",
            json!({"path": {"type": "string", "description": "The folder: absolute, ~ for the home folder, or relative to the current working folder"}}), &["path"]),
        tool("TASK_LIST", if LEAN { "the tasks: ID, running time, status, log path, start of the command" } else { "the tasks: ID, running time, status, start of the command" }, json!({}), &[]),
        tool("TASK_STOP", "stop task `id` (SIGINT, then SIGKILL after 2 seconds) and remove it",
            json!({"id": {"type": "integer"}}), &["id"]),
        tool("TASK_CONTINUE", "keep waiting for task `id` to finish using its original inactivity timeout and 2x wall-clock check-in (cannot change timeout); the user can interrupt the wait",
            json!({"id": {"type": "integer"}}), &["id"]),
        tool("TASK_NEW", "start `command` (for servers, watchers and other long-running commands); returns its task ID, and you are notified when it finishes",
            json!({"command": {"type": "string"}, "summary": {"type": "string", "description": SUMMARY}}), &["command", "summary"]),
        tool("TASK_GET_NEW_OUTPUT", "the lines task `id` printed since the last call, and whether it is still running (without `id`: the task started last in the same reply)",
            json!({"id": {"type": "integer"}}), &[]),
        tool("TASK_WAIT", "wait for task `id` to finish, up to `timeout` seconds; the user can interrupt the wait. To start a task and wait for it in one reply, leave out `id`: it means the task started last in that reply",
            json!({"id": {"type": "integer"}, "timeout": {"type": "integer", "description": format!("Seconds to wait (1 to {TASK_WAIT_MAX})")}}), &["timeout"]),
        tool("TASK_DELETE", "stop task `id` (SIGINT, then SIGKILL after 2 seconds) and remove it",
            json!({"id": {"type": "integer"}}), &["id"]),
        search_tool(true),
        tool("NOTE_NEW", "save `text`; returns its ID",
            json!({"text": {"type": "string"}}), &["text"]),
        tool("NOTE_UPDATE", "replace note `id`'s text, in full, so it holds the current state of what it tracks",
            json!({"id": {"type": "integer"}, "text": {"type": "string"}}), &["id", "text"]),
        tool("NOTE_EDIT", "replace `old_string` in note `id` with `new_string` (exactly once, unless replace_all)",
            json!({"id": {"type": "integer"}, "old_string": {"type": "string"}, "new_string": {"type": "string"},
                   "replace_all": {"type": "boolean"}}), &["id", "old_string", "new_string"]),
        tool("NOTE_APPEND", "add `text` to the end of note `id`, on a new line",
            json!({"id": {"type": "integer"}, "text": {"type": "string"}}), &["id", "text"]),
        tool("NOTE_DELETE", "delete note `id`, or several at once with `ids`",
            json!({"id": {"type": "integer"}, "ids": {"type": "array", "items": {"type": "integer"}, "description": "For delete: several notes at once"}}), &[]),
        tool("NOTE_LIST", "your notes as they are now, each with its size in tokens, and their total against the limit", json!({}), &[]),
        tool("HEARTBEAT_START", "have Oak send you `message` every `interval_minutes` minutes, e.g. to check on a long job; returns its ID",
            json!({"message": {"type": "string", "description": "What to tell you each time, e.g. what to check"},
                   "interval_minutes": {"type": "integer", "description": "1 to 10080"}}), &["message", "interval_minutes"]),
        tool("HEARTBEAT_STOP", "stop heartbeat `id`, as soon as it is no longer needed", json!({"id": {"type": "integer"}}), &["id"]),
        tool("TIME_SET", "have Oak send `message` at a time you say, which starts a turn: once with `in` or `at`, again and again with `every` (`in` or `at` with it is the first time), on `days` at a time, or by a `cron` line. With `check`, Oak runs that command at each time instead of waking you, and the message comes, with what it printed, only when `send_if` holds: the way to wait for something (`every` 1m, `check`, `times` 1, `until` as the longest to wait) or to watch it. The result has the next times, and what the check says now",
            json!({"message": {"type": "string", "description": "What to do then. A new conversation knows only this, so say all it needs there"},
                   "name": {"type": "string", "description": "A few words the user sees, e.g. \"Morning check\""},
                   "in": {"type": "string", "description": "From now: \"90s\", \"20m\", \"1h30m\""},
                   "at": {"type": "string", "description": "Local time: \"18:30\" (the next one), \"tomorrow 09:00\" or \"2027-01-31 09:00\""},
                   "every": {"type": "string", "description": "\"5m\", \"2h\", \"1d\"; a minute at least, 5m for a new conversation"},
                   "days": {"type": "array", "items": {"type": "string", "enum": ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]}, "description": "With `at` as a time of day"},
                   "cron": {"type": "string", "description": "Five fields in local time, e.g. \"*/10 9-17 * * 1-5\""},
                   "times": {"type": "integer", "description": "End after the message came this often; 0: no end"},
                   "until": {"type": "string", "description": "End at this time (as `at`) or after this long (as `in`); with a check that never held you are told; \"none\": no end"},
                   "check": {"type": "string", "description": "A shell command, at most 60s, in `folder`; \"\" takes it away"},
                   "send_if": {"type": "string", "enum": ["ok", "fails", "changes"], "description": "The check exits with 0 (the default), exits with anything else, or prints something new"},
                   "to": {"type": "string", "enum": ["here", "new", "own"], "description": "This conversation (the default), a new one each time, or one new one used every time"},
                   "folder": {"type": "string", "description": "For the check and a new conversation; this one's if left out"},
                   "model": {"type": "string", "description": "A model's ID, for a new conversation; yours if left out"},
                   "effort": {"type": "string"}}), &["message"]),
        tool("TIME_CHANGE", "change `id`: any field of set, what you leave out stays; `on` false pauses it, true starts it again",
            json!({"id": {"type": "integer"}, "on": {"type": "boolean"}}), &["id"]),
        tool("TIME_STOP", "end and remove `id`, as soon as it is no longer needed", json!({"id": {"type": "integer"}}), &["id"]),
        tool("TIME_RUN", "send the message of `id` now, whatever its check says; its times stay", json!({"id": {"type": "integer"}}), &["id"]),
        tool("TIME_LIST", "the local time, and what is set in and for this conversation with its next and last runs; `all` for everything in Oak", json!({"all": {"type": "boolean"}}), &[]),
        tool("PROGRESS_SET", &format!("a meter under the goal showing `label` and a value: the last line `command` prints ({}, at most {}s; run now and every `interval_minutes`), starting with `x/y`, `N%` or a number. The same label replaces one; returns its ID and the first reading", SHELL.1, crate::progress::RUN_TIMEOUT.as_secs()),
            json!({"label": {"type": "string", "description": "A few words, e.g. \"Tests passing\""},
                   "command": {"type": "string"},
                   "interval_minutes": {"type": "integer", "description": "1 to 10080"}}), &["label", "command", "interval_minutes"]),
        tool("PROGRESS_REMOVE", "remove meter `id`", json!({"id": {"type": "integer"}}), &["id"]),
        tool("GOAL_JUSTIFICATION", "once you have completed all of it, record `justification`: how you did, in its entirety (calling it again replaces it)",
            json!({"justification": {"type": "string"}}), &["justification"]),
        tool("GOAL_FINISH", "finish the goal, once the justification accurately reflects how you fulfilled it in its entirety. This stops automatic goal continuations",
            json!({}), &[]),
        tool("FETCH", "Fetch a web page as readable text (headings start with #, links show as `text (url)`). Long pages come in parts of 30000 characters.",
            json!({"url": {"type": "string"},
                   "raw": {"type": "boolean", "description": "Return the page source (HTML, CSS, JS) instead"},
                   "render": {"type": "boolean", "description": "Run the page's scripts in headless Chrome first, for pages built by JavaScript (slower)"},
                   "wait_ms": {"type": "integer", "description": "With render: how long scripts may run, default 2000"},
                   "start": {"type": "integer", "description": "Character to start at, to read on in a long page"}}), &["url"]),
        tool("SCREENSHOT", "Screenshot a web page (http(s):// or file:///) in headless Chrome and see it. The window is 1280x800 unless you give width and height (a bigger height shows more of a long page); wait_ms (default 2000) lets scripts and animations run first.",
            json!({"url": {"type": "string"}, "width": {"type": "integer"}, "height": {"type": "integer"},
                   "wait_ms": {"type": "integer"},
                   "path": {"type": "string", "description": "Also save the PNG here (relative to the working folder)"}}), &["url"]),
        tool("ASK", "Ask the user questions when a decision is genuinely theirs (not for things you can find out yourself). Give options to click when there are clear choices; they can always write their own answer instead. Without an active goal it waits for the answers. While a goal is active it doesn't wait: the user is asked asynchronously, you keep working on the goal, and a later message brings the questions and answers together. A new ASK replaces questions still unanswered, so to add to them, call ASK again with the full list of questions you want answered.",
            json!({"questions": {"type": "array", "description": "1-6 questions", "items": {"type": "object", "properties": {
                       "question": {"type": "string"},
                       "options": {"type": "array", "items": {"type": "string"}, "description": "Choices to click (may be empty)"},
                       "multiple": {"type": "boolean", "description": "Allow picking several options"}},
                   "required": ["question"]}}}), &["questions"]),
        tool("DISPLAY", &format!("Show files to the user in the chat: images as pictures (GIFs play), videos in a player, text files as a preview, others as a link. Use it to show results (screenshots, charts, recordings, reports) instead of only naming their paths. Only the user sees them. 1 to {DISPLAY_MAX} files."),
            json!({"paths": {"type": "array", "items": {"type": "string"}, "description": "File paths, absolute or relative to the working folder"}}), &["paths"]),
        tool("AGENT_NEW", "start one on the task in `prompt`, which must be complete and self-contained (it sees nothing of this conversation; give agents that change files separate parts); returns its ID at once",
            agent_new_properties(), &["name", "prompt"]),
        tool("AGENT_SEND", send,
            json!({"id": {"type": "integer", "description": if agent { "0 for the main session, or another agent's ID" } else { "The agent's ID" }},
                   "message": {"type": "string"}}), &["id", "message"]),
        tool("AGENT_WAIT", &format!("wait until a message from {} arrives (it follows this tool's result), the user writes, or `timeout` seconds pass (1 to {AGENT_WAIT_MAX})", if agent { "the main session or another agent" } else { "a subagent (a final reply counts)" }),
            json!({"timeout": {"type": "integer", "description": format!("For wait: seconds, 1 to {AGENT_WAIT_MAX}")}}), &["timeout"]),
        tool("AGENT_LIST", list, json!({}), &[]),
        tool("AGENT_SET", "switch agent `id` to another `model` and/or `effort` (the same choices as new), from its next request",
            json!({"id": {"type": "integer"}, "model": {"type": "string"}, "effort": {"type": "string"}}), &["id"]),
        tool("AGENT_PAUSE", "pause agent `id` after its current request: it does nothing (messages wait) until resume. Or, given `model` instead, every agent on that model (an id, a family like opus or sol, or a provider like codex); the others carry on, and the result names both",
            json!({"id": {"type": "integer"}, "model": {"type": "string"}}), &[]),
        tool("AGENT_RESUME", "let paused agent `id` carry on; or, given `model` instead, every paused agent on that model (as for pause)",
            json!({"id": {"type": "integer"}, "model": {"type": "string"}}), &[]),
        tool("ACCOUNTS", "The OpenRouter credit, now: how much is left, of how much was bought, and spent through Oak since it started.",
            json!({}), &[]),
        tool("BROWSER_OPEN", "start the browser (the user sees it fade in beside the transcript), then go to `url` if given; `width`,`height` set the viewport (default 1920x1080). Its profile (cookies, logins, storage) is the conversation's own, or with `profile` a named one any conversation can open (one browser at a time), to keep logins between them; open with another `profile` switches",
            json!({"url": {"type": "string"}, "width": {"type": "integer"}, "height": {"type": "integer"},
                   "profile": {"type": "string", "description": "A named profile (made on first use)"}}), &[]),
        tool("BROWSER_CLOSE", "end the browser (it fades out), or let go of the user's tab; the other actions fail until open", json!({}), &[]),
        tool("BROWSER_ATTACH", "ask the user for one of their own browser's tabs (Brave, Chrome or Edge with Oak's extension): Oak shows them their tabs with `title` (part of the one you mean) picked first and `why` (auto-approved if enabled for this session or in Settings); actions then go to that tab until close",
            json!({"why": {"type": "string", "description": "What you will do in it, for the user"}, "title": {"type": "string", "description": "Part of the tab's title or address"}}), &["why"]),
        tool("BROWSER_SCREENSHOT", "see the viewport", json!({}), &[]),
        tool("BROWSER_ACT", FAST_ACT, json!({"commands": {"type": "string", "description": "The plan: one command per line (or `;`-separated)"}}), &["commands"]),
        tool("BROWSER_HELP", "this help", json!({}), &[]),
        // Its description and kits are the session's (`load_tool`).
        tool("LOAD", "", json!({"name": {"type": "string"}, "input": {"type": "object"}}), &["name"]),
        tool("UNLOAD", "Unloads a kit you loaded with LOAD and won't need again soon. Its tool is off from then on (calls to it are refused), and its tool and instructions leave your context at the next summary of earlier context, so they stop costing tokens with every request. LOAD it again if you need it later.",
            json!({"name": {"type": "string", "description": "The kit, as you loaded it"}}), &["name"]),
        tool("AGENT_STOP", "stop agent `id` while it works: it goes idle without a final reply (a running command becomes one of its tasks) and keeps its conversation, so send can give it more to do",
            json!({"id": {"type": "integer"}}), &["id"]),
        tool("AGENT_DELETE", "delete agent `id` you no longer need: it stops, its tasks are killed and its conversation is removed, with no final reply",
            json!({"id": {"type": "integer"}}), &["id"]),
    ]);
    let list = all.as_array_mut().expect("a list");
    list.extend(swarm_definitions().as_array().cloned().unwrap_or_default());
    if !LEAN {
        list.extend(monitor_definitions().as_array().cloned().unwrap_or_default());
    }
    // WINDOW's (where it has no tool, WINDOW is instructions).
    if super::WINDOW_TOOL {
        list.extend(window_definitions().as_array().cloned().unwrap_or_default());
    }
    if LEAN {
        list.retain(|d| {
            let n = d["name"].as_str().unwrap_or("");
            !n.starts_with("NOTE_")
                && !n.starts_with("HEARTBEAT_")
                && !matches!(n, "TASK_NEW" | "TASK_GET_NEW_OUTPUT" | "TASK_WAIT" | "TASK_CONTINUE" | "TASK_DELETE")
        });
    } else {
        list.retain(|d| !matches!(d["name"].as_str(), Some("TASK_STOP" | "TASK_CONTINUE")) && !d["name"].as_str().is_some_and(|n| n.starts_with("TIME_")));
    }
    all
}

/// SWARM's actions (`agent::swarm`).
fn swarm_definitions() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"name": name, "description": description, "input_schema": {"type": "object", "properties": properties, "required": required}, "eager_input_streaming": true})
    };
    let model = json!({"type": "string", "description": "A model id from action=models; leave it out for your own model"});
    let effort = json!({"type": "string", "enum": crate::agent::EFFORTS, "description": "How hard it thinks; leave it out for your own"});
    let name = json!({"type": "string", "description": "A member's name, without the @"});
    let since = json!({"type": "integer", "description": "The highest seq you have read"});
    json!([
        tool("SWARM_STATUS", "the swarm's title, the board's head, and each member: its state (working, waiting, stopped, killed), model and who added it", json!({}), &[]),
        tool("SWARM_MODELS", "the models members can run on, by provider", json!({}), &[]),
        tool("SWARM_ADD", "add member `name` (or `n` copies, or one per item of `tasks`, named name-1, name-2...) to work on `brief`, its whole assignment: it is posted on the board as yours (\"@name brief\") and is the member's first message, and it starts at once in this folder (or in its own Git worktree when `worktree: true`)", 
            json!({"name": {"type": "string", "description": "A member's name, without the @; for add, short and lowercase, for its job (parser, verifier), never reused"},
                   "brief": {"type": "string", "description": "What it owns, what it must not touch, what it needs to know and what done looks like (with what to post then)"},
                   "n": {"type": "integer", "description": "For add: that many copies on the same brief (2 to 16)"},
                   "tasks": {"type": "array", "items": {"type": "string"}, "description": "For add: one slice per copy, each added to the shared brief"},
                   "worktree": {"type": "boolean", "description": "Give each new member its own linked Git worktree and branch (default false)"},
                   "model": model.clone(), "effort": effort.clone()}), &["name", "brief"]),
        tool("SWARM_MODEL", "switch member `name` (default you) to another `model` and/or `effort` from its next request, keeping its conversation (without `model`, another member goes on yours); a member whose turn failed takes it up again", 
            json!({"name": name, "model": model, "effort": effort}), &[]),
        tool("SWARM_KILL", "remove member `name` (or a numbered group) for good: it stops and does nothing more, and the name can't be used again", json!({"name": name}), &["name"]),
        tool("SWARM_TITLE", "name the swarm (the coordinator's)", json!({"title": {"type": "string"}}), &["title"]),
        tool("SWARM_POST", "post `text` on the board, as you: every member can read it, and those it names get it at once", json!({"text": {"type": "string"}}), &["text"]),
        tool("SWARM_READ", "the board, oldest first, each post with its seq and author: those after `since`, or without it the latest 20", json!({"since": since}), &[]),
        tool("SWARM_WAIT", "sleep on the board until a post you are meant to see arrives, ending your turn (waiting costs nothing); returns at once instead with the posts after `since` that would wake you", 
            json!({"since": since, "mentions_only": {"type": "boolean", "description": "For wait: wake only for posts naming you or @all (default true); false wakes you for any post"}}), &[]),
        tool("TRANSCRIPT_READ", "read formatted messages from a conversation transcript (defaults to the last 20 messages of your own conversation; pass `id` for a subagent or swarm member). Also returns the ephemeral readable text path (kept ~30 min) and raw JSON path",
            json!({"id": {"type": "string", "description": "Optional target: omit (or \"0\"/\"self\") for your own transcript, a subagent's numeric ID (e.g. \"1\"), or a swarm member name (\"@worker\")"},
                   "from": {"type": "integer", "description": "0-based starting message index (inclusive)"},
                   "to": {"type": "integer", "description": "0-based ending message index (exclusive)"},
                   "full": {"type": "boolean", "description": "Show full block contents without 3000-char clipping (default false)"}}), &[]),
        tool("TRANSCRIPT_SEARCH", "search a conversation transcript (case-insensitive substring) on disk and return matching lines with message labels, plus the ephemeral readable text path (kept ~30 min) and raw JSON path",
            json!({"query": {"type": "string", "description": "Text to search for across messages, thinking, and tool calls/results"},
                   "id": {"type": "string", "description": "Optional target: omit for your own transcript, a subagent's numeric ID, or a swarm member name"},
                   "max_matches": {"type": "integer", "description": "Maximum matching messages to return (1-50, default 20)"}}), &["query"]),
    ])
}

/// MONITOR's actions (`crate::monitor`).
fn monitor_definitions() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"name": name, "description": description, "input_schema": {"type": "object", "properties": properties, "required": required}, "eager_input_streaming": true})
    };
    use crate::monitor::{DEFAULT_MINUTES, MAX_MINUTES};
    json!([
        tool("MONITOR_START", "watch `command` (run as a new task, stopped when the watch ends) or task `task` (one you started, from its next line on): each new output line, or each containing one of `filter`'s texts, comes to you as a <task-notification> as it appears, lines that come together in one. Returns the monitor's ID. It ends at its deadline (you get one notice, to start it again if still needed), when the command exits, or on stop",
            json!({"command": {"type": "string", "description": "A command printing one line per event, e.g. `tail -f app.log`, or a loop that polls and prints what changed"},
                   "task": {"type": "integer", "description": "Instead of `command`: the ID of a task to watch"},
                   "summary": {"type": "string", "description": "A few words on what it watches, shown with each notification (and the task's summary, for `command`)"},
                   "filter": {"type": "string", "description": "Only lines containing one of these `|`-separated texts (case-insensitive), e.g. \"error|FAILED|listening on\"; default every line"},
                   "timeout_minutes": {"type": "integer", "description": format!("The deadline, 1 to {MAX_MINUTES} minutes (default {DEFAULT_MINUTES})")},
                   "persistent": {"type": "boolean", "description": "No deadline: it runs until stop, the command's exit or Oak's close"}}), &[]),
        tool("MONITOR_STOP", "end monitor `id` without a notice (its own command is stopped)", json!({"id": {"type": "integer"}}), &["id"]),
        tool("MONITOR_LIST", "the monitors running: ID, task, running time, time left, lines sent, filter, what it watches", json!({}), &[]),
    ])
}

/// SWARM action=models: the models a swarm's members can run on, by
/// provider (as AGENT new's list has them).
pub fn models_text() -> String {
    let models: Vec<crate::api::Model> = crate::api::known_models().into_iter().filter(|m| !matches!(m.provider, crate::api::Provider::Local | crate::api::Provider::Plugin | crate::api::Provider::Freebuff)).collect();
    if models.is_empty() {
        return "No models are loaded yet.".into();
    }
    model_list(&models)
}

/// WINDOW's actions (`window_tool.rs`).
fn window_definitions() -> Value {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"name": name, "description": description, "input_schema": {"type": "object", "properties": properties, "required": required}, "eager_input_streaming": true})
    };
    if cfg!(target_os = "linux") {
        return json!([
            tool("WINDOW_LIST", "the desktop and its open windows", json!({}), &[]),
            tool("WINDOW_SHOT", "a screenshot of the desktop", json!({}), &[]),
            tool("WINDOW_ACT", WINDOW_LINUX_ACT, json!({"commands": {"type": "string", "description": "The plan: one command per line (or `;`-separated)"}}), &["commands"]),
            tool("WINDOW_ATTACH", "ask the user for control of their desktop, before anything else here (already given in Skydive); returns a screenshot", json!({"why": {"type": "string", "description": "What you will do, shown to the user"}}), &["why"]),
            tool("WINDOW_DETACH", "let go of the desktop", json!({}), &[]),
            tool("WINDOW_START", "with `app`, opens an installed app; without, lists them (filtered by `query`)", json!({"app": {"type": "string", "description": "The app's name, or part of it"}, "query": {"type": "string"}}), &[]),
            tool("WINDOW_HELP", "this help", json!({}), &[]),
        ]);
    }
    let window = json!({"type": "string", "description": "Target id from list (hidden:0x…, user:0x…, or desktop:0); default your current target"});
    json!([
        tool("WINDOW_LAUNCH", "start `program` (a path, relative to the working folder, or a program on the PATH) with `args` on the hidden desktop, its window `width`x`height` (default 1280x800); waits for its window (up to 60 s) and returns a screenshot + UIA controls. It is yours until close (or Oak exits)",
            json!({"program": {"type": "string"}, "args": {"type": "array", "items": {"type": "string"}, "description": "Literal arguments for ordinary executables. For cmd.exe /c or /k, pass the whole command as one string after the switch, using cmd's quotes (not C backslash escapes); Oak supplies /s and the outer quote pair."}, "width": {"type": "integer"}, "height": {"type": "integer"}}), &["program"]),
        tool("WINDOW_LIST", "list hidden-desktop windows, attached user windows, desktop monitors (desktop:0, …), and (when auto-approve is on) open user windows", json!({}), &[]),
        tool("WINDOW_SHOT", "screenshot + UIA controls of the current target (or `window`)", json!({"window": window.clone()}), &[]),
        tool("WINDOW_ACT", WINDOW_FAST_ACT, json!({"commands": {"type": "string", "description": "The plan: one command per line (or `;`-separated)"}, "window": window.clone()}), &["commands"]),
        tool("WINDOW_CLOSE", "ask a hidden-desktop window to close (ended if still running 5 s later; not for user windows or desktops)", json!({"window": window.clone()}), &[]),
        tool("WINDOW_ATTACH", "ask the user for one of their own windows (`target`=\"window\", default, with optional `title` hint) or a full desktop monitor (`target`=\"desktop\", optional `monitor` index default 0, for full screen + cursor-free UIA/background desktop control). Auto-approved when enabled for this session or in Settings",
            json!({"why": {"type": "string", "description": "What you will do, shown to the user"}, "target": {"type": "string", "enum": ["window", "desktop"], "description": "window (default) or desktop (full monitor)"}, "title": {"type": "string", "description": "Part of the window's title or program name (for target=window)"}, "monitor": {"type": "integer", "description": "Monitor index, 0 = primary (for target=desktop)"}}), &["why"]),
        tool("WINDOW_DETACH", "let go of an attached user window or desktop monitor", json!({"window": window}), &[]),
        tool("WINDOW_START", "Windows Start Menu tool: with `app`, launches a matching installed Start Menu app (classic `.lnk` shortcut, UWP/Microsoft Store app, or `ms-settings:` URI) directly on the desktop without touching the Start button or mouse; without `app`, lists installed Start Menu apps (optionally filtered by `query`)",
            json!({"app": {"type": "string", "description": "Name of the Start Menu app to launch (fuzzy matched, e.g. \"Paint\", \"Visual Studio Code\", \"Calculator\", \"Settings\") or URI"}, "query": {"type": "string", "description": "Optional filter when listing Start Menu apps (omit `app` to list)"}}), &[]),
        tool("WINDOW_HELP", "this help", json!({}), &[]),
    ])
}

/// AGENT new's input: the name and prompt, and the model and effort to
/// pick from (the models this OAK can use, by provider, each with what it
/// suits).
fn agent_new_properties() -> Value {
    // The user's own llama.cpp server isn't offered: it serves one request
    // at a time, so an agent there would wait on the session that started it.
    // A plugin's models are offered like any other.
    let models: Vec<crate::api::Model> = crate::api::known_models().into_iter().filter(|m| m.provider != crate::api::Provider::Local).collect();
    let mut effort = "How hard the agent thinks; leave it out for your own. Lower is faster and cheaper.".to_string();
    for m in models.iter().filter_map(|m| crate::openrouter::model(&m.id)) {
        effort += &fewer_efforts(m.name, m.efforts);
    }
    effort += &ultra_note(&models);
    let mut props = json!({
        "name": {"type": "string", "description": "A short name for the agent, a few words (shown to the user)"},
        "prompt": {"type": "string"},
        "effort": {"type": "string", "enum": crate::agent::EFFORTS, "description": effort},
        "can_spawn": {"type": "boolean", "description": "Only from the main session: the agent may start, stop and delete agents of its own (a sub-orchestrator); theirs can't."},
        "worktree": {"type": "boolean", "description": "Start this subagent in its own linked Git worktree and branch so its edits stay isolated from your working folder (default false)."},
    });
    // The computers connected to this one, each with what it can run.
    let computers = crate::peers::for_agents();
    let mut ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    for m in computers.iter().flat_map(|(_, a)| &a.models).filter(|m| m.provider != crate::api::Provider::Local.id()) {
        if !ids.contains(&m.id.as_str()) {
            ids.push(&m.id);
        }
    }
    if !ids.is_empty() {
        props["model"] = json!({
            "type": "string",
            "enum": ids,
            "description": format!("Leave it out for your own model. {}", model_list(&models)),
        });
    }
    if !computers.is_empty() {
        let each: Vec<String> = computers.iter().map(|(_, a)| computer_line(a)).collect();
        props["computer"] = json!({"type": "string", "description": format!("Run it on another computer of the user's, by name, in the Oak there: it has that computer's files, programs and accounts and none of yours, so say in `prompt` all it needs, and have it report in its reply. Leave it out for this computer. {}", each.join(" "))});
        props["folder"] = json!({"type": "string", "description": "Only with `computer`: the folder there it works in (absolute). Left out, the one that computer's Oak starts in."});
    }
    props
}

/// A connected computer, for AGENT new's `computer`: "Desk (linux; starts in
/// /home/sam/oak): claude-opus-5-5, gpt-6-astra."
fn computer_line(a: &crate::peers::About) -> String {
    let models: Vec<&str> = a.models.iter().filter(|m| m.provider != crate::api::Provider::Local.id()).map(|m| m.id.as_str()).collect();
    let folder = if a.folder.trim().is_empty() { "a folder of its own".to_string() } else { a.folder.trim().to_string() };
    format!("{} ({}; starts in {folder}): {}.", a.name, a.os, if models.is_empty() { "no models".to_string() } else { models.join(", ") })
}

/// "a, b and c".
fn and(v: &[&str]) -> String {
    match v.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// " DeepSeek V4.1 Flash 1214: only low, high and max.": for a model with
/// fewer of the standard effort levels than Claude (`agent::effort_for`;
/// the others go up to the next), else "".
fn fewer_efforts(name: &str, levels: &[&str]) -> String {
    let have: Vec<&str> = levels.iter().copied().filter(|e| crate::agent::STANDARD_EFFORTS.contains(e)).collect();
    if crate::agent::STANDARD_EFFORTS.iter().all(|e| levels.contains(e)) {
        return String::new();
    }
    if have.is_empty() {
        return format!(" {name}: no levels (ignored).");
    }
    format!(" {name}: only {}.", and(&have))
}

/// " ultra: GPT-6.2 Astra and GPT-6.2 Sol only.": which of `models` have
/// ultra (the others take their highest), when any do.
fn ultra_note(models: &[crate::api::Model]) -> String {
    let names: Vec<&str> = models.iter().filter(|m| crate::agent::efforts(&m.id).contains(&"ultra")).map(|m| m.name.as_str()).collect();
    if names.is_empty() {
        return String::new();
    }
    format!(" ultra: {} only.", and(&names))
}

/// AGENT new's model list: the models by provider, each with what it
/// suits, e.g. "Claude: claude-opus-5-5 most capable, claude-sonnet-5-5
/// for most work. OpenAI, on the user's ChatGPT plan: gpt-6-astra most
/// capable."
fn model_list(models: &[crate::api::Model]) -> String {
    use crate::api::Provider;
    let mut groups: Vec<(Provider, Vec<String>)> = vec![];
    for m in models {
        let item = match model_note(m) {
            "" => m.id.clone(),
            note => format!("{} {note}", m.id),
        };
        match groups.iter_mut().find(|(p, _)| *p == m.provider) {
            Some((_, items)) => items.push(item),
            None => groups.push((m.provider, vec![item])),
        }
    }
    groups
        .iter()
        .map(|(p, items)| {
            let head = match p {
                Provider::OpenRouter => "Via OpenRouter, paid per token (:free ones free but rate-limited), far cheaper, for bulk or simple work",
                Provider::Codex => "OpenAI, on the user's ChatGPT plan",
                Provider::Antigravity => "Google Antigravity (Gemini, Claude, GPT-OSS), on the user's Google account",
                Provider::Freebuff => "Freebuff, billed in hours, a pipe with its own agent that can't start subagents",
                Provider::Local => "The user's own server",
                Provider::NodeClub => "NodeClub, an OpenAI-compatible API",
                Provider::Refuseless => "Refuseless, abliterated (refusal-removed) open models, paid per token",
                Provider::MuseCode => "Meta's Muse models (Muse Code's), paid per token",
                Provider::AiStudio => "reads audio only",
                Provider::Quick => "AWS Quick, which runs its own agent, with Oak's tools in the conversation's folder",
                Provider::Plugin => crate::provided::name(),
                Provider::Claude => "Claude",
            };
            format!("{head}: {}.", items.join(", "))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a model suits, for AGENT new's model list (its provider is said
/// once, before its models).
fn model_note(m: &crate::api::Model) -> &'static str {
    let id = m.id.to_lowercase();
    if matches!(m.provider, crate::api::Provider::OpenRouter | crate::api::Provider::Freebuff | crate::api::Provider::Local | crate::api::Provider::NodeClub | crate::api::Provider::Refuseless | crate::api::Provider::Plugin) {
        ""
    } else if m.provider == crate::api::Provider::MuseCode {
        match id.split('-').nth(1) {
            Some("wonder") => "most capable",
            Some("ember") => "cheapest",
            _ if id.ends_with("-contributor") => "cheaper, Meta trains on what it is sent",
            _ => "for most work",
        }
    } else if id.contains("astra") || id.contains("opus") {
        "most capable"
    } else if id.contains("sol") || id.contains("sonnet") {
        "for most work"
    } else if id.contains("terra") {
        "lighter"
    } else if id.contains("luna") || id.contains("haiku") {
        "fastest"
    } else {
        ""
    }
}
