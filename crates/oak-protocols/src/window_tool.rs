//! The WINDOW tool (Windows): GUI apps on Oak's hidden desktop (`winctl.rs`),
//! the user's own windows (`user:0x…`), and full desktop monitors (`desktop:0`,
//! `desktop:1`, … via screen BitBlt + Win32 SendInput).
//!
//! `launch` starts an app on the hidden desktop as the conversation's own
//! (through `oak --window launch`, a child of Oak's in a kill-on-close job
//! object). `attach` asks for (or auto-approves per Settings / session) one of
//! the user's windows (`user:0x…`) or a desktop monitor (`desktop:0`).
//!
//! `act` drives the current target with a fast streaming command language,
//! sharing the same framing and partial-JSON streaming engine as BROWSER `act`:
//! each command runs immediately as the model streams it, with zero artificial
//! delay, batched arguments (`click 100,200 300,400`, `click "File" "Save"`,
//! `press ctrl+a backspace`), `;` command chaining, and Windows UI Automation
//! (`uia.rs`) control inspection so semantic targets and pixel coordinates both
//! work seamlessly.

use crate::browser::fast::{all_lines, frame, partial_commands, split, unescape};
use crate::uia;
use crate::winctl::{self, Input};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long `launch` waits for the app's first window.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(60);
/// Wait cap for `wait S` in `act`.
const WAIT_CAP_S: f64 = 10.0;
/// Repeat cap for `click T xN`.
const MAX_REPEAT: usize = 50;
/// Retry window when looking up a named UIA target that an earlier command may
/// have just opened (e.g. a menu or dialog). Zero wait when already present.
const UIA_APPEAR: Duration = Duration::from_millis(600);

/// A WINDOW target: either an HWND (hidden or attached user window) or a full
/// desktop monitor index (0 = primary).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Window(usize),
    Desktop(usize),
}

/// An app a conversation launched.
struct App {
    /// The `oak --window launch` process holding it.
    child: std::process::Child,
    /// The app's own process.
    pid: u32,
    program: String,
    /// Its first window (None: none yet).
    window: Option<usize>,
    /// Its output, in the conversation's scratchpad.
    log: PathBuf,
    /// Keeps the job that ends it with Oak.
    _job: Job,
}

/// RAII ownership of a checked kill-on-close job. Closing a conversation
/// or a failed launch closes this handle instead of leaking it until exit.
pub struct Job(usize);
impl Job {
    fn new(child: &std::process::Child) -> Result<Self, String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return Err(format!("Couldn't create app job: {}", std::io::Error::last_os_error()));
            }
            let job = Self(h as usize);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as _,
                std::mem::size_of_val(&info) as u32,
            ) == 0
                || AssignProcessToJobObject(h, child.as_raw_handle() as _) == 0
            {
                return Err(format!(
                    "Couldn't isolate app process tree: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(job)
        }
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0 as _);
        }
    }
}

#[derive(Default)]
struct State {
    /// Each conversation's apps.
    apps: HashMap<String, Vec<App>>,
    /// Each conversation's current target.
    current: HashMap<String, Target>,
    /// The user's own windows each conversation was allowed.
    attached: HashMap<String, Vec<usize>>,
    /// Desktop monitors each conversation was allowed.
    desktops: HashMap<String, Vec<usize>>,
    /// Last desktop HWND touched by cursor-free desktop input (for background typing).
    last_desktop_hwnd: HashMap<String, usize>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

/// A window id as the tool shows it.
pub fn shown_id(w: usize) -> String {
    if is_users(w) { format!("user:{w:#x}") } else { format!("hidden:{w:#x}") }
}

fn shown_target(t: Target) -> String {
    match t {
        Target::Window(w) => shown_id(w),
        Target::Desktop(m) => format!("desktop:{m}"),
    }
}

/// Whether `w` is a window of the user's own that a conversation attached.
pub fn is_users(w: usize) -> bool {
    STATE.lock().unwrap().attached.values().any(|v| v.contains(&w))
}

fn desktop_allowed(conv: &str, idx: usize) -> bool {
    STATE.lock().unwrap().desktops.get(conv).is_some_and(|v| v.contains(&idx))
}

/// Parses a target id (`hidden:0x…`, `user:0x…`, `desktop:0`, `desktop`, `0x…`,
/// or a number) and checks conversation `conv`'s permission to use it.
fn parse_target_for(conv: &str, v: &Value) -> Result<Option<Target>, String> {
    if let Value::String(s) = v {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        if trimmed.eq_ignore_ascii_case("desktop") || trimmed.to_ascii_lowercase().starts_with("desktop:") {
            let idx = if trimmed.eq_ignore_ascii_case("desktop") {
                0usize
            } else {
                let tail = trimmed.split_once(':').map(|(_, r)| r).unwrap_or("0").trim();
                tail.parse::<usize>().map_err(|_| format!("Not a desktop id: {trimmed} (use desktop:0, desktop:1, …)"))?
            };
            if !desktop_allowed(conv, idx) {
                return Err(format!(
                    "desktop:{idx} isn't attached: ask for it first with action=attach target=desktop monitor={idx}."
                ));
            }
            if winctl::monitor(idx).is_none() {
                return Err(format!("No monitor desktop:{idx} found."));
            }
            return Ok(Some(Target::Desktop(idx)));
        }
    }
    let users = matches!(v, Value::String(s) if s.trim().starts_with("user:"));
    let w = parse_id(&match v {
        Value::String(s) => Value::String(s.trim().trim_start_matches("user:").to_string()),
        v => v.clone(),
    })?;
    let Some(w) = w else { return Ok(None) };
    if !crate::mcp::blender_run::can_use(w, conv) {
        return Err("That Blender belongs to another agent. Load BLENDER for your own independent instance.".into());
    }
    if others_app(conv, w) {
        return Err("That window is another agent's app. Launch your own (action=launch).".into());
    }
    let allowed = STATE.lock().unwrap().attached.get(conv).is_some_and(|a| a.contains(&w));
    if allowed {
        return Ok(Some(Target::Window(w)));
    }
    if users || !on_hidden(w) {
        return Err(format!(
            "{} isn't a window you may use: the user's own windows need permission (action=attach), and the hidden desktop's are in action=list.",
            if users { format!("user:{w:#x}") } else { format!("{w:#x}") }
        ));
    }
    Ok(Some(Target::Window(w)))
}

/// Whether `w` belongs to an app another conversation launched.
fn others_app(conv: &str, w: usize) -> bool {
    let pid = winctl::process_of(w);
    STATE.lock().unwrap().apps.iter().any(|(id, apps)| {
        id != conv && apps.iter().any(|a| a.window == Some(w) || (pid != 0 && a.pid == pid))
    })
}

/// Whether `w` is a window on the hidden desktop.
fn on_hidden(w: usize) -> bool {
    winctl::on_desktop(move |d| d.is_some_and(|d| d.list().contains(&w))).unwrap_or(false)
}

/// A window id as given: `hidden:0x…`, `0x…` or a number.
fn parse_id(v: &Value) -> Result<Option<usize>, String> {
    let s = match v {
        Value::Null => return Ok(None),
        Value::Number(n) => return n.as_u64().map(|n| Some(n as usize)).ok_or("`window` is an id from action=list".into()),
        Value::String(s) => s.trim(),
        _ => return Err("`window` is an id from action=list".into()),
    };
    if s.is_empty() {
        return Ok(None);
    }
    if s.starts_with("user:") {
        return Err("That is a window of the user's own desktop: attach it first with action=attach.".into());
    }
    let s = s.strip_prefix("hidden:").unwrap_or(s);
    let n = match s.strip_prefix("0x") {
        Some(h) => usize::from_str_radix(h, 16),
        None => s.parse(),
    };
    n.map(Some).map_err(|_| format!("Not a window id: {s} (ids look like hidden:0x1a2b, user:0x1a2b, or desktop:0)"))
}

/// The conversation's current window (HWND), if it is a window and still alive.
/// Used by `window_view.rs` and Blender integrations.
pub fn current(conv: &str) -> Option<usize> {
    match *STATE.lock().unwrap().current.get(conv)? {
        Target::Window(w) if winctl::alive(w) => Some(w),
        _ => None,
    }
}

/// The conversation's current target (window or desktop monitor), if still valid.
pub fn current_target(conv: &str) -> Option<Target> {
    match *STATE.lock().unwrap().current.get(conv)? {
        Target::Window(w) if winctl::alive(w) => Some(Target::Window(w)),
        Target::Desktop(m) if winctl::monitor(m).is_some() => Some(Target::Desktop(m)),
        _ => None,
    }
}

pub fn set_current(conv: &str, w: usize) {
    STATE.lock().unwrap().current.insert(conv.to_string(), Target::Window(w));
}

fn set_current_target(conv: &str, t: Target) {
    STATE.lock().unwrap().current.insert(conv.to_string(), t);
}

/// Attaches monitor `monitor` directly without prompting (for Skydive mode).
pub fn attach_desktop_direct(conv: &str, monitor: usize) -> Result<String, String> {
    let m = winctl::monitor(monitor).ok_or_else(|| format!("No monitor desktop:{monitor} found."))?;
    let mut s = STATE.lock().unwrap();
    let list = s.desktops.entry(conv.to_string()).or_default();
    if !list.contains(&monitor) {
        list.push(monitor);
    }
    s.current.insert(conv.to_string(), Target::Desktop(monitor));
    Ok(format!("desktop:{monitor} ({}x{}, {})", m.width, m.height, m.name))
}

/// Detaches all desktop monitors for `conv` (when stopping Skydive mode).
pub fn detach_desktops(conv: &str) {
    let mut s = STATE.lock().unwrap();
    s.desktops.remove(conv);
    s.last_desktop_hwnd.remove(conv);
    if matches!(s.current.get(conv), Some(Target::Desktop(_))) {
        s.current.remove(conv);
    }
}

fn target_alive(t: Target) -> bool {
    match t {
        Target::Window(w) => winctl::alive(w),
        Target::Desktop(m) => winctl::monitor(m).is_some(),
    }
}

fn target_size(t: Target) -> (i32, i32) {
    match t {
        Target::Window(w) => winctl::size(w),
        Target::Desktop(m) => winctl::monitor(m).map_or((0, 0), |mi| (mi.width, mi.height)),
    }
}

/// Returns `((actual_w, actual_h), (model_w, model_h))` where `model` is the
/// exact pixel size of screenshots sent to the model (capped at 1568 px long
/// edge by `images::scaled_size`). All coordinates shown to or accepted from
/// the model live in `model` space so image pixels and click coords match 1:1.
fn coord_space(t: Target) -> ((i32, i32), (i32, i32)) {
    let (aw, ah) = target_size(t);
    if aw <= 0 || ah <= 0 {
        return ((aw, ah), (aw, ah));
    }
    let (mw, mh) = crate::images::scaled_size(aw as u32, ah as u32);
    ((aw, ah), (mw as i32, mh as i32))
}

fn scale_point((x, y): (i32, i32), from: (i32, i32), to: (i32, i32)) -> (i32, i32) {
    if from.0 <= 0 || from.1 <= 0 || from == to {
        return (x, y);
    }
    let nx = ((x as f64) * (to.0 as f64) / (from.0 as f64)).round() as i32;
    let ny = ((y as f64) * (to.1 as f64) / (from.1 as f64)).round() as i32;
    (nx.clamp(0, to.0.saturating_sub(1)), ny.clamp(0, to.1.saturating_sub(1)))
}

fn to_actual(t: Target, x: i32, y: i32) -> (i32, i32) {
    let (actual, model) = coord_space(t);
    scale_point((x, y), model, actual)
}

fn scale_extent(t: Target, w: i32, h: i32) -> (i32, i32) {
    let (actual, model) = coord_space(t);
    if model.0 <= 0 || model.1 <= 0 || actual == model {
        return (w, h);
    }
    (
        ((w as f64) * (actual.0 as f64) / (model.0 as f64)).round().max(1.0) as i32,
        ((h as f64) * (actual.1 as f64) / (model.1 as f64)).round().max(1.0) as i32,
    )
}

fn scale_snap_to_model(snap: &mut uia::Snapshot, t: Target) {
    let (actual, model) = coord_space(t);
    if actual.0 <= 0 || actual.1 <= 0 || actual == model {
        return;
    }
    for c in &mut snap.controls {
        let (mx, my) = scale_point((c.x, c.y), actual, model);
        c.x = mx;
        c.y = my;
    }
    for txt in &mut snap.texts {
        let (mx, my) = scale_point((txt.x, txt.y), actual, model);
        txt.x = mx;
        txt.y = my;
    }
}

fn target_title(t: Target) -> String {
    match t {
        Target::Window(w) => winctl::window_title(w),
        Target::Desktop(m) => {
            let mon = winctl::monitor(m).map(|mi| format!("{} {}x{}", mi.name, mi.width, mi.height)).unwrap_or_default();
            let fg = winctl::foreground_window().map(|w| format!("; foreground: {:?} ({})", winctl::window_title(w), winctl::program_of(w))).unwrap_or_default();
            format!("Desktop {m} ({mon}{fg})")
        }
    }
}

/// Inspects the UIA control tree of target `t`, with control coordinates
/// normalized into the 1:1 screenshot coordinate space.
fn inspect(t: Target) -> Result<uia::Snapshot, String> {
    let mut snap = match t {
        Target::Desktop(m) => {
            let mi = winctl::monitor(m).ok_or_else(|| format!("No monitor desktop:{m} found."))?;
            uia::inspect_desktop(mi.x, mi.y, mi.width, mi.height)
        }
        Target::Window(w) if crate::mcp::blender_run::port_of_window(w).is_some() => Ok(uia::Snapshot::default()),
        Target::Window(w) if is_users(w) => {
            let origin = winctl::client_origin(w);
            let bounds = winctl::size(w);
            uia::inspect_window(w, origin, bounds)
        }
        Target::Window(w) => {
            winctl::on_desktop(move |_| {
                let origin = winctl::client_origin(w);
                let bounds = winctl::size(w);
                uia::inspect_window(w, origin, bounds)
            })?
        }
    }?;
    scale_snap_to_model(&mut snap, t);
    Ok(snap)
}

/// Runs WINDOW's action `name` (`WINDOW_LAUNCH`, `WINDOW_LIST`, `WINDOW_SHOT`,
/// `WINDOW_ATTACH`, `WINDOW_DETACH`, `WINDOW_CLOSE`, `WINDOW_ACT`) for
/// conversation `conv`.
pub fn run(conv: &str, folder: &Path, scratch: &Path, name: &str, input: &Value) -> Result<Vec<Value>, String> {
    let action = name.strip_prefix("WINDOW_").unwrap_or(name).to_lowercase();
    match action.as_str() {
        "launch" => return launch(conv, folder, scratch, input),
        "list" => return list(conv),
        "attach" => return attach(conv, input),
        "start" => return start_menu(conv, input),
        "act" => return run_act(conv, "", input),
        _ => {}
    }
    let given = parse_target_for(conv, &input["window"])?;
    let t = match given {
        Some(t) => t,
        None => match current_target(conv) {
            Some(t) => t,
            None => return Err("No current window or desktop for this agent. Launch an app, attach a window/desktop, or select one from action=list.".into()),
        },
    };
    if let Target::Window(w) = t
        && !crate::mcp::blender_run::can_use(w, conv)
    {
        return Err("That Blender belongs to another agent.".into());
    }
    if !target_alive(t) {
        return Err(format!("Target {} is no longer available (see action=list).", shown_target(t)));
    }
    set_current_target(conv, t);
    match action.as_str() {
        "shot" => shot_target(t, None, true),
        "close" => match t {
            Target::Desktop(_) => Err("That is a desktop monitor: use action=detach to let go (or `key alt+f4` in action=act to close the foreground app).".into()),
            Target::Window(w) if is_users(w) => Err("That is the user's own window: ask them to close it if it should be (action=detach lets go of it).".into()),
            Target::Window(w) => close(conv, w),
        },
        "detach" => Ok(vec![json!({"type": "text", "text": detach(conv, t)?})]),
        other => Err(format!("Unknown WINDOW action `{other}` (use action=act for clicks, typing, keys, drags, scrolling, resize, and UIA look).")),
    }
}

/// Dispatches `i` to target `t` immediately, with zero intentional post-delay.
/// For `Target::Desktop`, uses cursor-free input (UIA + background window
/// messages) so the user's real mouse cursor is never hijacked.
fn act_target(t: Target, i: Input, last_desktop_hwnd: Option<usize>) -> Result<Option<usize>, String> {
    match t {
        Target::Desktop(m) => winctl::desktop_input_gentle(m, i, last_desktop_hwnd),
        Target::Window(w) if is_users(w) => {
            winctl::input_gently(w, i)?;
            Ok(last_desktop_hwnd)
        }
        Target::Window(w) => {
            if let Some(port) = crate::mcp::blender_run::port_of_window(w) {
                if !matches!(i, Input::Resize { .. } | Input::Close) {
                    crate::mcp::blender_run::input(port, &i)?;
                    return Ok(last_desktop_hwnd);
                }
                winctl::on_desktop(move |_| winctl::input(w, i))??;
                return Ok(last_desktop_hwnd);
            }
            winctl::on_desktop(move |_| winctl::input(w, i))??;
            Ok(last_desktop_hwnd)
        }
    }
}

/// Lists or launches installed Windows Start Menu apps (classic `.lnk`
/// shortcuts and UWP/Store apps) directly on the user's desktop.
fn start_menu(conv: &str, input: &Value) -> Result<Vec<Value>, String> {
    let app = input["app"].as_str().unwrap_or("").trim();
    if app.is_empty() {
        let query = input["query"].as_str().unwrap_or("").trim();
        return Ok(vec![json!({"type": "text", "text": format_start_menu_apps(query)})]);
    }
    let has_desktop = STATE.lock().unwrap().desktops.get(conv).is_some_and(|v| !v.is_empty());
    if !has_desktop && !crate::approval::is_auto_approved(conv) {
        let choice = crate::approval::Choice { label: app.to_string(), detail: "Windows Start Menu app".into() };
        crate::approval::ask(conv, "launch a Start Menu app on your desktop", &format!("Launch {app:?} from your Start Menu"), vec![choice], Some(0))?;
    }
    let msg = winctl::start_menu_launch(app)?;
    Ok(vec![json!({"type": "text", "text": msg})])
}

fn format_start_menu_apps(query: &str) -> String {
    let apps = winctl::start_menu_apps(query);
    if apps.is_empty() {
        return if query.trim().is_empty() {
            "No Start Menu apps found.".into()
        } else {
            format!("No Start Menu apps matching {:?}.", query.trim())
        };
    }
    let total = apps.len();
    let shown: Vec<String> = apps.iter().take(80).map(|a| format!("- {}", a.name)).collect();
    let header = if query.trim().is_empty() {
        format!("Start Menu apps ({total} total{}):", if total > 80 { ", showing first 80 — pass a filter to narrow" } else { "" })
    } else {
        format!("Start Menu apps matching {:?} ({total}):", query.trim())
    };
    format!("{header}\n{}", shown.join("\n"))
}

/// A screenshot of target `t`, optionally with a UIA listing appended.
fn shot_target(t: Target, before: Option<&str>, with_uia: bool) -> Result<Vec<Value>, String> {
    let img = target_picture(t)?;
    let (width, height) = (img.width(), img.height());
    let mut png = std::io::Cursor::new(vec![]);
    img.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    let img = crate::images::from_bytes(&png.into_inner())?;
    let dims = if img.width != width {
        format!("{}x{} (x,y match this image 1:1; physical {width}x{height})", img.width, img.height)
    } else {
        format!("{width}x{height} (x,y are pixels in it)")
    };
    let title = target_title(t);
    let mut note = format!(
        "{}Screenshot of {} \"{title}\", {dims}.",
        before.map(|b| format!("{b} ")).unwrap_or_default(),
        shown_target(t)
    );
    if with_uia && let Ok(snap) = inspect(t) && (!snap.controls.is_empty() || !snap.texts.is_empty()) {
        note += &format!("\n\nControls (UIA):\n{}", snap.format());
    }
    Ok(vec![json!({"type": "text", "text": note}), img.block()])
}

/// Target `t`'s picture: monitor BitBlt for desktop, Blender/PrintWindow for windows.
fn target_picture(t: Target) -> Result<image::RgbaImage, String> {
    match t {
        Target::Desktop(m) => winctl::desktop_picture(m),
        Target::Window(w) => picture(w),
    }
}

/// Window `w`'s picture: from Blender itself for a Blender Oak runs (the
/// hidden desktop can't capture its OpenGL), else its client area.
pub fn picture(w: usize) -> Result<image::RgbaImage, String> {
    match crate::mcp::blender_run::port_of_window(w) {
        Some(port) => crate::mcp::blender_run::window_frame(port).ok_or("Blender didn't answer within 5 seconds (busy?).".into()),
        None if is_users(w) => winctl::picture(w),
        None => winctl::on_desktop(move |_| winctl::picture(w))?,
    }
}

fn list(conv: &str) -> Result<Vec<Value>, String> {
    let ws = winctl::on_desktop(|d| d.map(|d| d.list()).unwrap_or_default())?;
    let ws: Vec<usize> = ws.into_iter().filter(|&w| crate::mcp::blender_run::can_use(w, conv) && !others_app(conv, w)).collect();
    let s = STATE.lock().unwrap();
    let mine: Vec<u32> = s.apps.get(conv).into_iter().flatten().map(|a| a.pid).collect();
    let cur = s.current.get(conv).copied();
    let attached: Vec<usize> = s.attached.get(conv).into_iter().flatten().copied().filter(|&w| winctl::alive(w)).collect();
    let desktops: Vec<usize> = s.desktops.get(conv).into_iter().flatten().copied().collect();
    drop(s);

    let mut sections = Vec::new();
    if ws.is_empty() {
        sections.push("No windows on the hidden desktop.".to_string());
    } else {
        let lines: Vec<String> = ws
            .iter()
            .map(|&w| {
                let line = winctl::line(w).replacen(&format!("window {w:#x}"), &shown_id(w), 1);
                let mut tags = vec![];
                if let Some(b) = crate::mcp::blender_run::describe(w, conv) {
                    tags.push(b);
                }
                if mine.contains(&winctl::process_of(w)) {
                    tags.push("yours");
                }
                if cur == Some(Target::Window(w)) {
                    tags.push("current");
                }
                if tags.is_empty() { line } else { format!("{line}  ({})", tags.join(", ")) }
            })
            .collect();
        sections.push(format!("Windows on the hidden desktop (id, process, client size, title):\n{}", lines.join("\n")));
    }

    if !attached.is_empty() {
        let lines: Vec<String> = attached
            .iter()
            .map(|&w| {
                let line = winctl::line(w).replacen(&format!("window {w:#x}"), &format!("user:{w:#x}"), 1);
                if cur == Some(Target::Window(w)) { format!("{line}  (current)") } else { line }
            })
            .collect();
        sections.push(format!("Attached user windows:\n{}", lines.join("\n")));
    }

    let mons = winctl::monitors();
    if !mons.is_empty() {
        let lines: Vec<String> = mons
            .iter()
            .map(|m| {
                let mut tags = vec![];
                if m.primary {
                    tags.push("primary");
                }
                if desktops.contains(&m.index) {
                    tags.push("attached");
                }
                if cur == Some(Target::Desktop(m.index)) {
                    tags.push("current");
                }
                let tag_s = if tags.is_empty() { String::new() } else { format!("  ({})", tags.join(", ")) };
                format!("desktop:{}  {}  {}x{} at {},{}{tag_s}", m.index, m.name, m.width, m.height, m.x, m.y)
            })
            .collect();
        sections.push(format!("Desktop monitors (attach with action=attach target=desktop monitor=N):\n{}", lines.join("\n")));
    }

    // When auto-approve is enabled for this conversation (or globally), show
    // open user windows too so the model can attach by exact title immediately.
    if crate::approval::is_auto_approved(conv) {
        let open: Vec<String> = winctl::user_windows()
            .into_iter()
            .filter(|w| !attached.contains(w))
            .take(30)
            .map(|w| format!("- {:?} ({})", winctl::window_title(w), winctl::program_of(w)))
            .collect();
        if !open.is_empty() {
            sections.push(format!("Open user windows available to attach (auto-approve is on):\n{}", open.join("\n")));
        }
    }

    Ok(vec![json!({"type": "text", "text": sections.join("\n\n")})])
}

/// Asks (or auto-approves) for one of the user's own windows or a desktop monitor.
fn attach(conv: &str, input: &Value) -> Result<Vec<Value>, String> {
    let why = input["why"].as_str().unwrap_or("").trim();
    if why.is_empty() {
        return Err("Say why in `why`: the user reads it before choosing.".into());
    }
    let target_kind = input["target"].as_str().unwrap_or("window").trim().to_ascii_lowercase();
    if target_kind == "desktop" || target_kind == "monitor" || target_kind == "screen" {
        let mons = winctl::monitors();
        if mons.is_empty() {
            return Err("No display monitors found.".into());
        }
        let wanted = input["monitor"].as_u64().unwrap_or(0) as usize;
        let suggested = Some(wanted.min(mons.len() - 1));
        let choices: Vec<crate::approval::Choice> = mons
            .iter()
            .map(|m| crate::approval::Choice {
                label: format!("Desktop monitor {}{} ({}x{})", m.index, if m.primary { " (Primary)" } else { "" }, m.width, m.height),
                detail: m.name.clone(),
            })
            .collect();
        let i = crate::approval::ask(conv, "your desktop monitor (full screen & real mouse/keyboard)", why, choices, suggested)?;
        let m = &mons[i];
        let t = Target::Desktop(m.index);
        {
            let mut s = STATE.lock().unwrap();
            let list = s.desktops.entry(conv.to_string()).or_default();
            if !list.contains(&m.index) {
                list.push(m.index);
            }
            s.current.insert(conv.to_string(), t);
        }
        let done = format!(
            "Attached desktop:{} ({}x{}, {}). Mouse input uses cursor-free UIA/background messages by default so your mouse is not hijacked (`realclick`/`realdrag` available as fallback; tapping Escape stops a running plan); let go with action=detach when done.",
            m.index, m.width, m.height, m.name
        );
        return shot_target(t, Some(&done), true);
    }

    let taken: Vec<usize> = STATE.lock().unwrap().attached.get(conv).cloned().unwrap_or_default();
    let ws: Vec<usize> = winctl::user_windows().into_iter().filter(|w| !taken.contains(w)).collect();
    let choices: Vec<crate::approval::Choice> = ws
        .iter()
        .map(|&w| crate::approval::Choice { label: winctl::window_title(w), detail: winctl::program_of(w) })
        .collect();
    let hint = input["title"].as_str().unwrap_or("").trim().to_lowercase();
    let suggested = (!hint.is_empty())
        .then(|| choices.iter().position(|c| c.label.to_lowercase().contains(&hint) || c.detail.to_lowercase().contains(&hint)))
        .flatten();
    if crate::approval::is_auto_approved(conv) && suggested.is_none() && ws.len() > 1 {
        let listing: Vec<String> = choices.iter().take(25).map(|c| format!("- {:?} ({})", c.label, c.detail)).collect();
        return Err(format!(
            "Auto-approve is on, but {} open user windows exist and `title` ({:?}) didn't match one. Call action=attach again with `title` matching one of:\n{}",
            ws.len(),
            input["title"].as_str().unwrap_or(""),
            listing.join("\n")
        ));
    }
    let i = crate::approval::ask(conv, "one of your windows", why, choices, suggested)?;
    let w = ws[i];
    if !winctl::alive(w) {
        return Err("The window the user picked has closed meanwhile.".into());
    }
    let t = Target::Window(w);
    {
        let mut s = STATE.lock().unwrap();
        s.attached.entry(conv.to_string()).or_default().push(w);
        s.current.insert(conv.to_string(), t);
    }
    let done = format!(
        "Attached user:{w:#x} (\"{}\", {}). It is on the user's screen and they may use it too: act on what you see, and let go with action=detach when done.",
        winctl::window_title(w),
        winctl::program_of(w)
    );
    shot_target(t, Some(&done), true)
}

/// Lets go of an attached user window or desktop monitor.
fn detach(conv: &str, t: Target) -> Result<String, String> {
    let mut s = STATE.lock().unwrap();
    match t {
        Target::Window(w) => {
            let list = s.attached.entry(conv.to_string()).or_default();
            let Some(i) = list.iter().position(|&x| x == w) else {
                return Err(format!("{w:#x} isn't one of the user's windows you attached."));
            };
            list.remove(i);
            if s.current.get(conv) == Some(&t) {
                s.current.remove(conv);
            }
            Ok(format!("Let go of the user's window user:{w:#x}."))
        }
        Target::Desktop(m) => {
            let list = s.desktops.entry(conv.to_string()).or_default();
            let Some(i) = list.iter().position(|&x| x == m) else {
                return Err(format!("desktop:{m} isn't attached."));
            };
            list.remove(i);
            if list.is_empty() {
                s.last_desktop_hwnd.remove(conv);
            }
            if s.current.get(conv) == Some(&t) {
                s.current.remove(conv);
            }
            Ok(format!("Let go of desktop:{m}."))
        }
    }
}

// ------------------------------------------------------------ Fast WINDOW act

enum Done {
    Ok(String),
    Look,
    Shot,
}

enum Stop {
    Look,
    Shot,
    Error,
    Cancelled,
    Escaped,
}

/// A parsed point or UIA control reference.
enum PointArg {
    XY(i32, i32),
    Control { query: String, near: Option<String> },
}

fn parse_xy_token(s: &str) -> Option<(i32, i32)> {
    let (a, b) = s.trim_matches(['(', ')']).split_once(',')?;
    let x: f64 = a.trim().parse().ok()?;
    let y: f64 = b.trim().parse().ok()?;
    Some((x.round() as i32, y.round() as i32))
}

fn is_bare_int(s: &str) -> bool {
    let s = s.trim();
    let rest = s.strip_prefix('-').unwrap_or(s);
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

struct WindowRun {
    conv: String,
    target: Target,
    cancel: Arc<AtomicBool>,
    last_desktop_hwnd: Option<usize>,
    /// Optional focus guard (`expect "Blender"`): aborts before any desktop
    /// input if the foreground window no longer matches.
    focus_guard: Option<String>,
    /// Optional pacing between batched actions/keys (`pace MS`, up to 500 ms).
    pace_ms: u64,
    /// Whether the last input was keys (else the pointer), and when.
    last_input: Option<(bool, std::time::Instant)>,
    snap: Option<uia::Snapshot>,
    log: Vec<String>,
    skipped: Vec<String>,
    stop: Option<Stop>,
}

impl WindowRun {
    fn new(conv: String, target: Target, cancel: Arc<AtomicBool>) -> Self {
        let last_desktop_hwnd = STATE.lock().unwrap().last_desktop_hwnd.get(&conv).copied();
        Self {
            conv,
            target,
            cancel,
            last_desktop_hwnd,
            focus_guard: None,
            pace_ms: 0,
            last_input: None,
            snap: None,
            log: vec![],
            skipped: vec![],
            stop: None,
        }
    }

    fn check_focus_guard(&self) -> Result<(), String> {
        if matches!(self.target, Target::Desktop(_))
            && let Some(ref q) = self.focus_guard
        {
            winctl::foreground_matches(q)?;
        }
        Ok(())
    }

    fn remember_desktop_hwnd(&mut self, next: Option<usize>) {
        if next != self.last_desktop_hwnd {
            self.last_desktop_hwnd = next;
            let mut s = STATE.lock().unwrap();
            match next {
                Some(w) => {
                    s.last_desktop_hwnd.insert(self.conv.clone(), w);
                }
                None => {
                    s.last_desktop_hwnd.remove(&self.conv);
                }
            }
        }
    }

    /// Lets the app draw a frame between the pointer and the keys: one that
    /// gets a click and the text for what it focuses in the same frame (egui,
    /// games) gives the text to what had the focus before, or to nothing.
    fn settle(&mut self, i: &Input) {
        const FRAMES: Duration = Duration::from_millis(80);
        let keys = matches!(i, Input::Type(_) | Input::Key(_));
        if let Some((were_keys, at)) = self.last_input
            && were_keys != keys
        {
            std::thread::sleep(FRAMES.saturating_sub(at.elapsed()));
        }
        self.last_input = Some((keys, std::time::Instant::now()));
    }

    fn act(&mut self, i: Input) -> Result<(), String> {
        self.check_focus_guard()?;
        self.settle(&i);
        let next = act_target(self.target, i, self.last_desktop_hwnd)?;
        self.remember_desktop_hwnd(next);
        if self.pace_ms > 0 {
            std::thread::sleep(Duration::from_millis(self.pace_ms));
        }
        Ok(())
    }

    fn act_real(&mut self, i: Input) -> Result<(), String> {
        self.check_focus_guard()?;
        match self.target {
            Target::Desktop(m) => {
                self.settle(&i);
                winctl::desktop_input_real(m, i)?;
                if self.pace_ms > 0 {
                    std::thread::sleep(Duration::from_millis(self.pace_ms));
                }
                Ok(())
            }
            Target::Window(_) => self.act(i),
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || !target_alive(self.target)
    }

    fn escaped(&self) -> bool {
        matches!(self.target, Target::Desktop(_)) && winctl::escape_pressed()
    }

    fn ensure_snap(&mut self) -> &uia::Snapshot {
        if self.snap.is_none() {
            self.snap = Some(inspect(self.target).unwrap_or_default());
        }
        self.snap.as_ref().unwrap()
    }

    /// Resolves a UIA target (id or quoted text, optionally `near "text"`),
    /// retrying briefly if a freshly opened menu/dialog hasn't populated yet.
    fn resolve_uia(&mut self, query: &str, near: Option<&str>) -> Result<(i32, i32, String), String> {
        let deadline = Instant::now() + UIA_APPEAR;
        let is_id = {
            let t = query.trim().trim_start_matches('#');
            !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
        };
        loop {
            let found = {
                let s = self.ensure_snap();
                s.find(query, near).map(|c| (c.x, c.y, format!("[{}] {} {:?}", c.id, c.kind, c.name)))
            };
            if let Ok(hit) = found {
                return Ok(hit);
            }
            if is_id || Instant::now() >= deadline || self.cancelled() || self.escaped() {
                return found;
            }
            std::thread::sleep(Duration::from_millis(50));
            self.snap = Some(inspect(self.target).unwrap_or_default());
        }
    }

    /// Parses one target argument starting at `args[at]`, returning `(PointArg, consumed)`.
    fn parse_one_target(&mut self, args: &[String], at: usize) -> Result<(PointArg, usize), String> {
        let tok = args.get(at).ok_or("a target is missing: X,Y, a UIA [id], or quoted label")?;
        if let Some((x, y)) = parse_xy_token(tok) {
            return Ok((PointArg::XY(x, y), 1));
        }
        // Two bare integers like `click 500 300`: treat as (X, Y) when there
        // are exactly 2 remaining bare integers and either UIA is empty or at
        // least one number is larger than the UIA control count.
        if at + 1 < args.len() && is_bare_int(tok) && is_bare_int(&args[at + 1]) {
            let a: i32 = tok.parse().unwrap_or(0);
            let b: i32 = args[at + 1].parse().unwrap_or(0);
            let max_id = self.snap.as_ref().map_or(0, |s| s.controls.len() as i32);
            let remaining_just_pair = at + 2 == args.len()
                || (at + 3 == args.len() && args[at + 2].starts_with(['x', '*']));
            if remaining_just_pair && (max_id == 0 || a > max_id || b > max_id || a < 0 || b < 0) {
                return Ok((PointArg::XY(a, b), 2));
            }
        }
        let near = match args.get(at + 1).map(String::as_str) {
            Some("near") => Some(args.get(at + 2).ok_or("`near` needs the text beside the target")?.clone()),
            _ => None,
        };
        let used = if near.is_some() { 3 } else { 1 };
        Ok((PointArg::Control { query: tok.clone(), near }, used))
    }

    fn resolve_point(&mut self, p: PointArg) -> Result<(i32, i32), String> {
        let (mx, my) = match p {
            PointArg::XY(x, y) => (x, y),
            PointArg::Control { query, near } => self.resolve_uia(&query, near.as_deref()).map(|(x, y, _)| (x, y))?,
        };
        Ok(to_actual(self.target, mx, my))
    }

    fn line(&mut self, raw: &str) {
        let shown = raw.trim().to_string();
        if shown.is_empty() {
            return;
        }
        if self.stop.is_none() {
            if self.escaped() {
                self.stop = Some(Stop::Escaped);
            } else if self.cancelled() {
                self.stop = Some(Stop::Cancelled);
            }
        }
        if self.stop.is_some() {
            self.skipped.push(shown);
            return;
        }
        let Some((op, args, _rest)) = split(raw) else { return };
        if op == "#" {
            self.log.push(shown);
            return;
        }
        match self.exec(&op, &args) {
            Ok(Done::Ok(r)) => {
                if r.contains('\n') {
                    self.log.push(format!("{shown} ->\n  {}", r.replace('\n', "\n  ")));
                } else {
                    self.log.push(format!("{shown} -> {r}"));
                }
            }
            Ok(Done::Look) => {
                self.log.push(shown);
                self.stop = Some(Stop::Look);
            }
            Ok(Done::Shot) => {
                self.log.push(shown);
                self.stop = Some(Stop::Shot);
            }
            Err(e) => {
                self.log.push(format!("{shown} -> ERROR: {e}"));
                self.stop = Some(Stop::Error);
            }
        }
    }

    fn exec(&mut self, op: &str, args: &[String]) -> Result<Done, String> {
        let ok = |s: &str| Ok(Done::Ok(s.to_string()));
        match op {
            "look" | "read" => Ok(Done::Look),
            "shot" | "screenshot" => Ok(Done::Shot),
            "click" | "tap" | "dblclick" | "doubleclick" | "rclick" | "rightclick" | "realclick" | "realdblclick" | "realrclick" => {
                let real = op.starts_with("real");
                let (right, double) = match op {
                    "dblclick" | "doubleclick" | "realdblclick" => (false, true),
                    "rclick" | "rightclick" | "realrclick" => (true, false),
                    _ => (false, false),
                };
                if args.is_empty() {
                    return Err(format!("{op} needs target(s): {op} X,Y ... or {op} \"Save\" ..."));
                }
                let mut i = 0;
                let mut count = 0usize;
                while i < args.len() {
                    if self.cancelled() || self.escaped() {
                        break;
                    }
                    let (target, used) = self.parse_one_target(args, i)?;
                    i += used;
                    let reps = if let Some(r) = args.get(i).and_then(|a| a.strip_prefix(['x', '*'])).and_then(|n| n.parse::<usize>().ok()) {
                        i += 1;
                        r.clamp(1, MAX_REPEAT)
                    } else {
                        1
                    };
                    let (x, y) = self.resolve_point(target)?;
                    for _ in 0..reps {
                        if self.cancelled() || self.escaped() {
                            break;
                        }
                        if real {
                            self.act_real(Input::Click { x, y, right, double })?;
                        } else {
                            self.act(Input::Click { x, y, right, double })?;
                        }
                        if matches!(self.target, Target::Desktop(_)) {
                            crate::skydive::add_ripple(&self.conv, x, y);
                        }
                        count += 1;
                    }
                    // Clicking can open menus/dialogs; invalidate cached UIA for subsequent batched targets.
                    self.snap = None;
                }
                if count <= 1 { ok("sent") } else { Ok(Done::Ok(format!("sent ({count} clicks)"))) }
            }
            "move" | "hover" => {
                if args.is_empty() {
                    return Err(format!("{op} needs target(s): {op} X,Y ... or {op} \"Menu\""));
                }
                let mut i = 0;
                while i < args.len() {
                    if self.cancelled() || self.escaped() {
                        break;
                    }
                    let (target, used) = self.parse_one_target(args, i)?;
                    i += used;
                    let (x, y) = self.resolve_point(target)?;
                    self.act(Input::Move { x, y })?;
                }
                self.snap = None;
                ok("sent")
            }
            "type" | "fill" | "append" | "type_keys" => {
                if args.is_empty() {
                    return Err(format!("{op} needs text: {op} \"text\" or {op} TARGET \"text\""));
                }
                if op != "append" && args.len() == 1 {
                    let text = unescape(&args[0]);
                    self.act(Input::Type(text))?;
                    self.snap = None;
                    return ok("sent");
                }
                let (target, used) = self.parse_one_target(args, 0)?;
                if args.len() <= used {
                    return Err(format!("{op} needs the text: {op} TARGET \"text\""));
                }
                let text = unescape(&args[used..].join(" "));
                let (x, y) = self.resolve_point(target)?;
                self.act(Input::Click { x, y, right: false, double: false })?;
                if op == "append" {
                    self.act(Input::Key("end".into()))?;
                } else {
                    self.act(Input::Key("ctrl+a".into()))?;
                }
                if text.is_empty() {
                    self.act(Input::Key("backspace".into()))?;
                } else {
                    self.act(Input::Type(text))?;
                }
                self.snap = None;
                ok("sent")
            }
            "type_here" => {
                if args.is_empty() {
                    return Err("type_here needs text: type_here \"text\"".into());
                }
                let text = unescape(&args.join(" "));
                self.act(Input::Type(text))?;
                self.snap = None;
                ok("sent")
            }
            "key" | "press" => {
                if args.is_empty() {
                    return Err(format!("{op} needs key(s): {op} enter or {op} ctrl+a backspace"));
                }
                for (idx, k) in args.iter().enumerate() {
                    if self.cancelled() || self.escaped() {
                        break;
                    }
                    if idx > 0 && self.pace_ms == 0 && matches!(self.target, Target::Desktop(_)) {
                        // Tiny inter-key breath for rapid desktop batches so 3D/game viewports
                        // don't coalesce consecutive keystrokes.
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    self.act(Input::Key(k.clone()))?;
                }
                self.snap = None;
                ok("sent")
            }
            "drag" | "realdrag" => {
                let real = op == "realdrag";
                let mut right = false;
                let mut throw = false;
                let filtered: Vec<String> = args
                    .iter()
                    .filter(|a| match a.to_ascii_lowercase().as_str() {
                        "right" => {
                            right = true;
                            false
                        }
                        "throw" => {
                            throw = true;
                            false
                        }
                        _ => true,
                    })
                    .cloned()
                    .collect();
                let (from, to) = if filtered.len() == 4 && filtered.iter().all(|s| is_bare_int(s)) {
                    (
                        to_actual(self.target, filtered[0].parse().unwrap_or(0), filtered[1].parse().unwrap_or(0)),
                        to_actual(self.target, filtered[2].parse().unwrap_or(0), filtered[3].parse().unwrap_or(0)),
                    )
                } else {
                    let (a, mut idx) = self.parse_one_target(&filtered, 0)?;
                    if filtered.get(idx).is_some_and(|s| s.eq_ignore_ascii_case("to")) {
                        idx += 1;
                    }
                    let (b, _) = self.parse_one_target(&filtered, idx)?;
                    (self.resolve_point(a)?, self.resolve_point(b)?)
                };
                if real {
                    self.act_real(Input::Drag { from, to, right, throw })?;
                } else {
                    self.act(Input::Drag { from, to, right, throw })?;
                }
                self.snap = None;
                ok("sent")
            }
            "scroll" => {
                if args.is_empty() {
                    return Err("scroll needs LINES (positive up, negative down) or TARGET LINES".into());
                }
                let (x, y, lines) = if args.len() == 1 && is_bare_int(&args[0]) {
                    let (w, h) = target_size(self.target);
                    (w / 2, h / 2, args[0].parse::<i32>().unwrap_or(-3))
                } else if matches!(args[0].to_ascii_lowercase().as_str(), "up" | "down") {
                    let (w, h) = target_size(self.target);
                    let mag = args.get(1).and_then(|a| a.parse::<i32>().ok()).unwrap_or(5).abs();
                    let lines = if args[0].eq_ignore_ascii_case("up") { mag } else { -mag };
                    (w / 2, h / 2, lines)
                } else if args.len() == 3 && is_bare_int(&args[0]) && is_bare_int(&args[1]) && is_bare_int(&args[2]) {
                    let (ax, ay) = to_actual(self.target, args[0].parse().unwrap_or(0), args[1].parse().unwrap_or(0));
                    (ax, ay, args[2].parse().unwrap_or(0))
                } else {
                    let (target, used) = self.parse_one_target(args, 0)?;
                    let lines = args
                        .get(used)
                        .and_then(|a| a.parse::<i32>().ok())
                        .ok_or("scroll TARGET LINES (positive scrolls up, negative down)")?;
                    let (x, y) = self.resolve_point(target)?;
                    (x, y, lines)
                };
                self.act(Input::Scroll { x, y, lines })?;
                self.snap = None;
                ok("sent")
            }
            "expect" => {
                let query = unescape(&args.join(" "));
                let trimmed = query.trim();
                if trimmed.is_empty() {
                    return Err("expect needs a window title or program name (e.g. expect \"Blender\"), or `expect off` to clear.".into());
                }
                if trimmed.eq_ignore_ascii_case("off") || trimmed.eq_ignore_ascii_case("clear") {
                    self.focus_guard = None;
                    return ok("focus guard cleared");
                }
                let (w, desc) = winctl::foreground_matches(trimmed)?;
                self.focus_guard = Some(trimmed.to_string());
                self.remember_desktop_hwnd(Some(w));
                Ok(Done::Ok(format!("pinned to {desc}")))
            }
            "focus" => {
                let query = unescape(&args.join(" "));
                let trimmed = query.trim();
                if trimmed.is_empty() {
                    return Err("focus needs a window title or program name (e.g. focus \"Blender\").".into());
                }
                let (w, desc) = winctl::focus_window_matching(trimmed)?;
                self.remember_desktop_hwnd(Some(w));
                if self.focus_guard.is_some() {
                    self.focus_guard = Some(trimmed.to_string());
                }
                self.snap = None;
                Ok(Done::Ok(format!("focused {desc}")))
            }
            "pace" => {
                let ms = args
                    .first()
                    .and_then(|a| a.trim_end_matches("ms").parse::<u64>().ok())
                    .ok_or("pace MS (e.g. `pace 30`, or `pace 0` to disable; max 500)")?;
                self.pace_ms = ms.min(500);
                Ok(Done::Ok(format!("pacing {}ms", self.pace_ms)))
            }
            "resize" => {
                let nums: Vec<i32> = args
                    .iter()
                    .flat_map(|a| a.split(['x', 'X', ',']))
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse().ok())
                    .collect();
                let [width, height] = nums[..] else { return Err("resize W H".into()) };
                self.act(Input::Resize { width, height })?;
                self.snap = None;
                let (cw, ch) = target_size(self.target);
                Ok(Done::Ok(format!("client area is {cw}x{ch}")))
            }
            "apps" | "startmenu" => {
                let query = args.join(" ");
                Ok(Done::Ok(format_start_menu_apps(&query)))
            }
            "open" | "start" => {
                let query = unescape(&args.join(" "));
                if query.trim().is_empty() {
                    return Err(format!("{op} needs an app name: {op} \"Paint\" or {op} \"Visual Studio Code\""));
                }
                let msg = winctl::start_menu_launch(&query)?;
                self.snap = None;
                Ok(Done::Ok(msg))
            }
            "wait" => {
                let s = args.first().and_then(|a| a.trim_end_matches('s').parse::<f64>().ok()).unwrap_or(0.2).clamp(0.0, WAIT_CAP_S);
                let until = Instant::now() + Duration::from_secs_f64(s);
                while Instant::now() < until && !self.cancelled() && !self.escaped() {
                    std::thread::sleep(Duration::from_millis(25));
                }
                self.snap = None;
                Ok(Done::Ok(format!("waited {s}s")))
            }
            "window" | "target" => {
                let id = args.first().ok_or("window ID (hidden:0x…, user:0x…, or desktop:0)")?;
                let next = parse_target_for(&self.conv, &json!(id))?.ok_or("window ID missing")?;
                if !target_alive(next) {
                    return Err(format!("Target {} is not available.", shown_target(next)));
                }
                self.target = next;
                set_current_target(&self.conv, next);
                self.snap = None;
                Ok(Done::Ok(format!("switched to {}", shown_target(next))))
            }
            "say" => {
                let text = unescape(&args.join(" "));
                if text.trim().is_empty() {
                    return Err("say needs text: say \"Done!\"".into());
                }
                crate::skydive::set_reply(&self.conv, &text, false);
                ok("shown")
            }
            "status" => {
                let label = args.join(" ");
                crate::skydive::set_status(&self.conv, &label);
                ok("updated")
            }
            "bubble" => {
                let (target, used) = self.parse_one_target(args, 0)?;
                let text = unescape(&args.get(used..).unwrap_or(&[]).join(" "));
                if text.trim().is_empty() {
                    return Err("bubble needs a target and text: bubble X,Y \"Click here\"".into());
                }
                let (x, y) = self.resolve_point(target)?;
                crate::skydive::add_bubble(&self.conv, x, y, text);
                ok("shown")
            }
            "highlight" => {
                let (target, mut idx) = self.parse_one_target(args, 0)?;
                let (x, y) = self.resolve_point(target)?;
                let (mut w, mut h) = (96, 44);
                if idx + 1 < args.len() && is_bare_int(&args[idx]) && is_bare_int(&args[idx + 1]) {
                    let rw = args[idx].parse().unwrap_or(96);
                    let rh = args[idx + 1].parse().unwrap_or(44);
                    (w, h) = scale_extent(self.target, rw, rh);
                    idx += 2;
                }
                let note = unescape(&args.get(idx..).unwrap_or(&[]).join(" "));
                crate::skydive::add_highlight(&self.conv, x, y, w, h, note);
                ok("highlighted")
            }
            "clear" => {
                crate::skydive::clear_annotations(&self.conv);
                ok("cleared")
            }
            _ => Err(format!("unknown command {op:?} (WINDOW's act description lists them)")),
        }
    }

    fn finish(self) -> Vec<Value> {
        let ran = self.log.len();
        let summary = match self.stop {
            Some(Stop::Error) => format!("The plan stopped at the error above ({ran} line{} done).", crate::plural(ran)),
            Some(Stop::Cancelled) => "The plan stopped: the user sent a message.".to_string(),
            Some(Stop::Escaped) => "The plan stopped: the user pressed Escape.".to_string(),
            _ if self.skipped.is_empty() => format!("Ran {ran} line{}.", crate::plural(ran)),
            _ => format!(
                "Stopped at {} ({ran} line{} done).",
                if matches!(self.stop, Some(Stop::Shot)) { "shot" } else { "look" },
                crate::plural(ran)
            ),
        };
        let mut out = self.log.join("\n");
        if !self.skipped.is_empty() {
            let n = self.skipped.len();
            let first: Vec<String> = self.skipped.iter().take(5).map(|s| crate::tools::one_line(s)).collect();
            out += &format!(
                "\nNot run ({n} line{}): {}{}",
                crate::plural(n),
                first.join(" | "),
                if n > 5 { " | …" } else { "" }
            );
        }
        let ((aw, ah), (mw, mh)) = coord_space(self.target);
        let dims = if (aw, ah) != (mw, mh) {
            format!("{mw}x{mh} (1:1 image coords; physical {aw}x{ah})")
        } else {
            format!("{aw}x{ah}")
        };
        out += &format!("\n\n{summary}\nTarget: {} \"{}\" ({dims})", shown_target(self.target), target_title(self.target));

        let snap = inspect(self.target).ok();
        let uia_empty = snap.as_ref().is_none_or(|s| s.controls.is_empty());
        if let Some(s) = &snap {
            out += &format!("\n\nControls (UIA):\n{}", s.format());
        }

        let mut blocks = vec![json!({"type": "text", "text": out})];
        // Attach a screenshot when requested, or automatically if UIA exposed
        // no interactive controls (canvas/OpenGL/DirectX/game).
        if (matches!(self.stop, Some(Stop::Shot)) || uia_empty)
            && let Ok(shot) = shot_target(self.target, None, false)
            && let Some(img) = shot.get(1)
        {
            blocks.push(img.clone());
        }
        blocks
    }
}

// ----------------------------------------------------------------- streaming

type Outcome = Result<Vec<Value>, String>;

struct Stream {
    lines: Option<mpsc::Sender<String>>,
    sent: usize,
    done: Option<mpsc::Receiver<Outcome>>,
    cancel: Arc<AtomicBool>,
    at: Instant,
}

static STREAMS: LazyLock<Mutex<HashMap<String, Stream>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn start_stream(conv: String, target: Target) -> Stream {
    let (tx, rx) = mpsc::channel::<String>();
    let (dtx, drx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let _ = std::thread::Builder::new().name("window-act".into()).spawn(move || {
        let mut run = WindowRun::new(conv, target, c);
        for line in rx {
            run.line(&line);
        }
        let _ = dtx.send(Ok(run.finish()));
    });
    Stream { lines: Some(tx), sent: 0, done: Some(drx), cancel, at: Instant::now() }
}

/// A WINDOW `action=act` call's partial JSON input as it streams in: its
/// complete commands start running immediately, in order.
pub fn feed(conv: &str, call: &str, partial: &str) {
    if call.is_empty() {
        return;
    }
    let Some(commands) = partial_commands(partial) else { return };
    let (lines, _, _) = frame(&commands);
    let mut streams = STREAMS.lock().unwrap();
    streams.retain(|_, s| s.at.elapsed() < Duration::from_secs(3600));
    if !streams.contains_key(call) {
        if lines.is_empty() {
            return;
        }
        // Only pre-stream when there is already a current target (an explicit
        // `window` field in JSON may not have streamed yet; if partial mentions
        // `"window"`, wait for completion so we don't hit the wrong target).
        if partial.contains("\"window\"") {
            return;
        }
        let Some(target) = current_target(conv) else { return };
        streams.insert(call.to_string(), start_stream(conv.to_string(), target));
    }
    let Some(s) = streams.get_mut(call) else { return };
    if let Some(tx) = &s.lines {
        for l in lines.iter().skip(s.sent) {
            let _ = tx.send(l.clone());
        }
    }
    s.sent = s.sent.max(lines.len());
}

/// WINDOW `action=act`, complete: runs any remaining lines (or all of them if
/// nothing streamed yet) and returns the action log + UIA tree (+ screenshot).
pub fn run_act(conv: &str, call: &str, input: &Value) -> Outcome {
    let lines = all_lines(input["commands"].as_str().unwrap_or(""));
    if lines.is_empty() {
        cancel(call);
        return Err("Give `commands`: the plan, one command per line (or `;`-separated).".into());
    }
    let done = {
        let mut streams = STREAMS.lock().unwrap();
        streams.get_mut(call).and_then(|s| {
            let tx = s.lines.take()?;
            for l in lines.iter().skip(s.sent) {
                let _ = tx.send(l.clone());
            }
            s.done.take()
        })
    };
    if let Some(done) = done {
        let r = done.recv().unwrap_or_else(|_| Err("WINDOW act ended unexpectedly.".into()));
        STREAMS.lock().unwrap().remove(call);
        return r;
    }
    let target = match parse_target_for(conv, &input["window"])? {
        Some(t) => t,
        None => current_target(conv).ok_or(
            "No current window or desktop for this agent. Launch an app, attach a window/desktop, or pass `window` from action=list.",
        )?,
    };
    if !target_alive(target) {
        return Err(format!("Target {} is no longer available.", shown_target(target)));
    }
    set_current_target(conv, target);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    if !call.is_empty() {
        STREAMS.lock().unwrap().insert(
            call.to_string(),
            Stream { lines: None, sent: 0, done: None, cancel: cancel_flag.clone(), at: Instant::now() },
        );
    }
    let mut run = WindowRun::new(conv.to_string(), target, cancel_flag);
    for l in &lines {
        run.line(l);
    }
    let out = run.finish();
    if !call.is_empty() {
        STREAMS.lock().unwrap().remove(call);
    }
    Ok(out)
}

/// Stops call `call`'s WINDOW plan after the line it is on. Returns whether it
/// had already started streaming.
pub fn cancel(call: &str) -> bool {
    if call.is_empty() {
        return false;
    }
    let mut streams = STREAMS.lock().unwrap();
    let Some(s) = streams.get_mut(call) else { return false };
    s.cancel.store(true, Ordering::SeqCst);
    s.lines = None;
    if s.done.is_some() {
        streams.remove(call);
    }
    true
}

/// Emergency-cancels every active WINDOW `act` stream immediately (used by
/// Skydive's Stop button and global Escape × 2 abort).
pub fn cancel_all() {
    let mut streams = STREAMS.lock().unwrap();
    for s in streams.values_mut() {
        s.cancel.store(true, Ordering::SeqCst);
        s.lines = None;
    }
    streams.retain(|_, s| s.done.is_none());
}

// ------------------------------------------------------------------ launch / close

/// The program `launch` was given: a path relative to the folder if it is
/// one there, else as given (a name on the PATH).
fn program_path(folder: &Path, program: &str) -> String {
    let p = Path::new(program);
    if p.is_relative() && (program.contains(['/', '\\']) || folder.join(p).exists()) {
        let joined = folder.join(p);
        if joined.exists() {
            return joined.to_string_lossy().into_owned();
        }
    }
    program.to_string()
}

fn launch(conv: &str, folder: &Path, scratch: &Path, input: &Value) -> Result<Vec<Value>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("Couldn't find Oak's program: {e}"))?;
    launch_with(&exe, conv, folder, scratch, input)
}

/// `launch` through Oak program `exe`.
fn launch_with(exe: &Path, conv: &str, folder: &Path, scratch: &Path, input: &Value) -> Result<Vec<Value>, String> {
    let program = input["program"].as_str().map(str::trim).filter(|p| !p.is_empty()).ok_or("Missing required field `program`")?;
    let args: Vec<String> = match &input["args"] {
        Value::Array(a) => a.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect(),
        Value::String(s) if !s.trim().is_empty() => s.split_whitespace().map(str::to_string).collect(),
        _ => vec![],
    };
    let width = input["width"].as_u64().unwrap_or(1280).clamp(200, 7680) as u32;
    let height = input["height"].as_u64().unwrap_or(800).clamp(150, 4320) as u32;
    let path = program_path(folder, program);
    let _ = std::fs::create_dir_all(scratch);
    let stem: String = Path::new(program)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let log = scratch.join(format!("window-{}-{}.log", if stem.is_empty() { "app" } else { &stem }, crate::api::now_ms()));
    let Started { child, pid, window: w, job } = start(exe, program, &path, &args, &[], folder, &log, (width, height))?;
    let mut s = STATE.lock().unwrap();
    s.apps.entry(conv.to_string()).or_default().push(App {
        child,
        pid,
        program: program.to_string(),
        window: Some(w),
        log: log.clone(),
        _job: job,
    });
    s.current.insert(conv.to_string(), Target::Window(w));
    drop(s);
    let done = format!(
        "Launched {program} on the hidden desktop (process {pid}); its window is {} and is your current target. The user sees it live beside the transcript. Its output goes to {}. It runs until action=close (or Oak exits).",
        shown_id(w),
        log.display()
    );
    shot_target(Target::Window(w), Some(&done), true)
}

/// An app started on the hidden desktop.
pub struct Started {
    pub child: std::process::Child,
    pub pid: u32,
    pub window: usize,
    pub job: Job,
}

/// Starts `path` (shown as `program`) with `args` and `env` on the hidden
/// desktop through Oak program `exe`'s `--window launch`, in `folder`, its
/// output to `log`, its window `size`; waits for that window.
#[allow(clippy::too_many_arguments)]
pub fn start(
    exe: &Path,
    program: &str,
    path: &str,
    args: &[String],
    env: &[(&str, String)],
    folder: &Path,
    log: &Path,
    size: (u32, u32),
) -> Result<Started, String> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--window", "launch", "--job-wait", "--desktop", winctl::DESKTOP, "--size", &format!("{}x{}", size.0, size.1), "--"])
        .arg(path)
        .args(args);
    cmd.envs(env.iter().map(|(k, v)| (*k, v.as_str())));
    cmd.current_dir(folder)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| format!("Couldn't start {program}: {e}"))?;
    let job = match Job::new(&child) {
        Ok(job) => job,
        Err(e) => {
            kill_tree(child.id());
            return Err(e);
        }
    };
    child
        .stdin
        .as_mut()
        .ok_or("App launcher has no start pipe")?
        .write_all(b"\n")
        .map_err(|e| format!("Couldn't release app launcher: {e}"))?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let log_file = std::sync::Arc::new(Mutex::new(std::fs::File::create(log).ok()));
    let pump = |r: Box<dyn std::io::Read + Send>, tx: std::sync::mpsc::Sender<String>, f: std::sync::Arc<Mutex<Option<std::fs::File>>>| {
        let _ = std::thread::Builder::new().name("window-app-output".into()).spawn(move || {
            for line in BufReader::new(r).lines() {
                let Ok(line) = line else { break };
                if let Some(f) = f.lock().unwrap().as_mut() {
                    let _ = writeln!(f, "{line}");
                }
                let _ = tx.send(line);
            }
        });
    };
    if let Some(o) = stdout {
        pump(Box::new(o), tx.clone(), log_file.clone());
    }
    if let Some(e) = stderr {
        pump(Box::new(e), tx, log_file);
    }
    let started = std::time::Instant::now();
    let (mut pid, mut window, mut said) = (0u32, None, vec![]);
    while started.elapsed() < LAUNCH_TIMEOUT {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => {
                if let Some(p) = line
                    .split("(pid ")
                    .nth(1)
                    .and_then(|r| r.split(')').next())
                    .and_then(|p| p.parse().ok())
                    .filter(|_| line.starts_with("Started "))
                {
                    pid = p;
                } else if let Some(id) = line
                    .strip_prefix("window 0x")
                    .and_then(|r| r.split_whitespace().next())
                    .and_then(|h| usize::from_str_radix(h, 16).ok())
                {
                    window = Some(id);
                    break;
                } else if said.len() < 20
                    || line.starts_with("oak --window:")
                    || line.starts_with("The app exited")
                    || line.starts_with("A window of another")
                {
                    said.push(line);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
        if let Ok(Some(_)) = child.try_wait() {
            while let Ok(line) = rx.recv_timeout(Duration::from_millis(100)) {
                said.push(line);
            }
            break;
        }
    }
    let Some(window) = window else {
        let exited = matches!(child.try_wait(), Ok(Some(_))) || said.iter().any(|l| l.starts_with("The app exited"));
        let handed_off = said.iter().any(|l| l.starts_with("A window of another"));
        if !exited {
            kill_tree(child.id());
        }
        let tail = said.iter().rev().take(8).rev().cloned().collect::<Vec<_>>().join("\n");
        return Err(format!(
            "{program} {}.{}",
            if handed_off {
                "handed off to a program already running (as Windows 11's Store apps do), whose window isn't yours to drive: such apps can't run here"
            } else if exited {
                "exited without showing a window"
            } else {
                "showed no window within 60 seconds, so it was ended"
            },
            if tail.is_empty() { String::new() } else { format!(" Its output:\n{tail}") }
        ));
    };
    Ok(Started { child, pid, window, job })
}

/// Ends a process and those it started.
pub fn kill_tree(pid: u32) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .creation_flags(0x0800_0000)
        .output();
}

/// Closes window `w`: asks it to; an app this conversation launched is
/// ended if it is still running after 5 seconds (all its windows gone).
fn close(conv: &str, w: usize) -> Result<Vec<Value>, String> {
    if crate::mcp::blender_run::port_of_window(w).is_some() {
        if !crate::mcp::blender_run::can_use(w, conv) {
            return Err("That Blender belongs to another agent.".into());
        }
        let text = crate::mcp::blender_run::close_for(conv, false)?;
        return Ok(close_result(conv, w, "Blender", &format!(" {text}")));
    }
    let pid = winctl::process_of(w);
    let title = winctl::window_title(w);
    winctl::on_desktop(move |_| winctl::input(w, Input::Close))??;
    let mine = {
        let mut s = STATE.lock().unwrap();
        let apps = s.apps.entry(conv.to_string()).or_default();
        apps.iter().position(|a| a.pid == pid || a.window == Some(w)).map(|i| apps.remove(i))
    };
    let mut ended = String::new();
    if let Some(mut app) = mine {
        let t = std::time::Instant::now();
        while t.elapsed() < Duration::from_secs(5) && !matches!(app.child.try_wait(), Ok(Some(_))) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if !matches!(app.child.try_wait(), Ok(Some(_))) {
            kill_tree(app.child.id());
            ended = format!(" {} didn't exit within 5 seconds, so it was ended.", app.program);
        } else {
            ended = format!(" {} exited.", app.program);
        }
        let _ = (app.window, &app.log);
    }
    Ok(close_result(conv, w, &title, &ended))
}

/// Clears the closed window before formatting its result. `shown_id`
/// reads STATE too: never call it while holding the state lock.
fn close_result(conv: &str, w: usize, title: &str, ended: &str) -> Vec<Value> {
    {
        let mut s = STATE.lock().unwrap();
        if s.current.get(conv) == Some(&Target::Window(w)) {
            s.current.remove(conv);
        }
    }
    vec![json!({"type": "text", "text": format!("Asked {} \"{title}\" to close.{ended}", shown_id(w))})]
}

/// Ends the apps conversation `conv` launched (it was deleted).
pub fn end(conv: &str) {
    let apps = {
        let mut s = STATE.lock().unwrap();
        s.current.remove(conv);
        s.attached.remove(conv);
        s.desktops.remove(conv);
        s.last_desktop_hwnd.remove(conv);
        s.apps.remove(conv).unwrap_or_default()
    };
    for a in apps {
        kill_tree(a.child.id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_window_and_desktop_ids() {
        assert_eq!(parse_id(&json!("hidden:0x1a2b")).unwrap(), Some(0x1a2b));
        assert_eq!(parse_id(&json!("0x10")).unwrap(), Some(16));
        assert_eq!(parse_id(&json!(42)).unwrap(), Some(42));
        assert_eq!(parse_id(&Value::Null).unwrap(), None);
        assert!(parse_id(&json!("user:0x10")).unwrap_err().contains("user's own"));
        assert!(parse_id(&json!("nope")).is_err());
        assert_eq!(shown_id(0x1a2b), "hidden:0x1a2b");
        assert!(parse_target_for("unattached-conv", &json!("desktop:0")).unwrap_err().contains("isn't attached"));
        assert_eq!(parse_xy_token("120,340"), Some((120, 340)));
        assert_eq!(parse_xy_token("(50, 75)"), Some((50, 75)));
        assert_eq!(parse_xy_token("Save"), None);

        // 1:1 screenshot coordinate scaling round-trips cleanly.
        assert_eq!(crate::images::scaled_size(1920, 1080), (1568, 882));
        assert_eq!(crate::images::scaled_size(1280, 800), (1280, 800));
        assert_eq!(scale_point((960, 540), (1920, 1080), (1568, 882)), (784, 441));
        assert_eq!(scale_point((784, 441), (1568, 882), (1920, 1080)), (960, 540));
        assert_eq!(scale_point((640, 400), (1280, 800), (1280, 800)), (640, 400));
    }

    #[test]
    fn close_releases_state_before_formatting() {
        const CHILD: &str = "OAK_TEST_WINDOW_CLOSE_RESULT";
        if std::env::var_os(CHILD).is_some() {
            let conv = "close-lock-test";
            set_current(conv, 0x123);
            let result = close_result(conv, 0x123, "Argument probe", " python.exe exited.");
            assert_eq!(result[0]["text"], "Asked hidden:0x123 \"Argument probe\" to close. python.exe exited.");
            assert!(!STATE.lock().unwrap().current.contains_key(conv));
            set_current(conv, 0x456);
            close_result(conv, 0x123, "Argument probe", "");
            assert_eq!(STATE.lock().unwrap().current.get(conv), Some(&Target::Window(0x456)));
            return;
        }
        use std::os::windows::process::CommandExt;
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "window_tool::tests::close_releases_state_before_formatting", "--nocapture"])
            .env(CHILD, "1")
            .creation_flags(0x0800_0000)
            .spawn()
            .unwrap();
        let began = std::time::Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "close-result regression failed: {status}");
                break;
            }
            if began.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("close result deadlocked while formatting the window id");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore]
    fn drives_an_app() {
        let scratch = crate::temp_dir().join("oak-window-tool-test");
        let folder = std::env::current_dir().unwrap();
        let oak = folder.join("target/debug/oak.exe");
        assert!(oak.exists(), "cargo build first");
        let r = launch_with(&oak, "t", &folder, &scratch, &json!({"program": "charmap.exe"})).unwrap();
        println!("{}", r[0]["text"]);
        assert_eq!(r[1]["type"], "image");
        let r = run("t", &folder, &scratch, "WINDOW_ACT", &json!({"commands": "click 60,90; key ctrl+a; shot"})).unwrap();
        assert_eq!(r[1]["type"], "image");
        println!("{}", r[0]["text"]);
        println!("{}", run("t", &folder, &scratch, "WINDOW_LIST", &json!({})).unwrap()[0]["text"]);
        assert!(current("t").is_some());
        end("t");
    }

    /// What is typed right after a click lands whole in the field clicked,
    /// in an app that draws in frames: Oak, on an empty folder of its own.
    #[test]
    #[ignore]
    fn types_in_what_it_clicked() {
        let scratch = crate::temp_dir().join("oak-window-typing-test");
        let folder = std::path::absolute("../../").unwrap();
        let oak = folder.join("target/debug/oak.exe");
        assert!(oak.exists(), "cargo build first");
        std::fs::create_dir_all(scratch.join("home")).unwrap();
        let start = scratch.join("start.cmd");
        let home: String = ["USERPROFILE", "HOME", "APPDATA", "LOCALAPPDATA"].iter().map(|v| format!("set {v}=%~dp0home\r\n")).collect();
        std::fs::write(&start, format!("@echo off\r\nset OAK_DIR=%~dp0oak\r\n{home}set OAK_NO_UPDATE=1\r\n\"{}\"\r\n", oak.display())).unwrap();
        launch_with(&oak, "typing", &folder, &scratch, &json!({"program": "cmd.exe", "args": ["/c", start], "width": 1280, "height": 900})).unwrap();
        let act = |commands: &str| {
            let r = run("typing", &folder, &scratch, "WINDOW_ACT", &json!({"commands": commands})).unwrap();
            r[0]["text"].as_str().unwrap().to_string()
        };
        // Oak's two search boxes: in the sidebar and over the recents.
        let (one, two) = ("120,209", "774,451");
        let clear = format!("click {one}\nwait 0.3\nkey ctrl+a backspace\nwait 0.3\nclick {two}\nwait 0.3\nkey ctrl+a backspace\nwait 0.3\n");
        let mut wrong = vec![];
        for n in 0..10 {
            // (Not with a Ctrl+A in between, which takes long enough to hide
            // a missing pause.)
            let said = act(&format!("{clear}click {one}\ntype_keys \"Fox {n} (é€) \"\nclick {two}\ntype_here \"AIza {n}\"\nclick {one}\ntype_keys \"🙂\"\nwait 1\nlook"));
            let fields = said.split("Controls").nth(1).unwrap_or("");
            if !(fields.contains(&format!("\"AIza {n}\"")) && fields.contains(&format!("Fox {n} (é€)")) && fields.contains('🙂')) {
                wrong.push(said);
            }
        }
        end("typing");
        assert!(wrong.is_empty(), "{} of 10 wrong:\n{}", wrong.len(), wrong.join("\n----\n"));
    }
}
