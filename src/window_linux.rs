//! The WINDOW tool on Linux: the user's own desktop (`desktop:0`), for Skydive
//! and for `attach`.
//!
//! Input goes through the desktop's RemoteDesktop portal, so the desktop
//! itself asks the user first, shows that it is being controlled and can end
//! it at any time. A session that was ended there is never reopened silently.
//! It is the user's real mouse and keyboard: there is no background input on
//! Wayland. Pictures come from Spectacle (or the Screenshot portal), and
//! windows are listed, focused and checked through a KWin script (KDE only).
//!
//! `lib.rs` compiles this as `window_tool`; `window_tool.rs` is Windows'.

use crate::browser::fast::{all_lines, split, unescape};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, MessageIterator, connection};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value as Var};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const REMOTE_DESKTOP: &str = "org.freedesktop.portal.RemoteDesktop";
const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";
/// How long the desktop's permission dialog may wait for the user.
const DIALOG_WAIT: Duration = Duration::from_secs(180);
/// How long anything else on the bus, or a screenshot, may take.
const CALL_WAIT: Duration = Duration::from_secs(10);
/// Between moving the pointer and pressing, so the app sees it arrive.
const STEP: Duration = Duration::from_millis(16);
/// Before the picture that ends a plan, for the last input to show.
const SETTLE: Duration = Duration::from_millis(350);
const WAIT_CAP_S: f64 = 10.0;
const MAX_REPEAT: usize = 50;
const ENDED: &str = "The desktop ended remote control (the user may have stopped it). Ask the user before trying again: the next WINDOW call asks for their permission anew.";
const NO_LABELS: &str = "there is no control listing on Linux, so targets are X,Y pixels in the last screenshot";

#[derive(Default)]
struct State {
    /// The conversations that may use the desktop.
    attached: HashSet<String>,
    /// The size of the last picture the model was sent.
    model: Option<(u32, u32)>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
/// Never locked on the UI thread: it is held while the permission dialog waits.
static REMOTE: Mutex<Option<Remote>> = Mutex::new(None);
/// Counts up when control is let go of, which also ends a waiting dialog.
static EPOCH: AtomicU64 = AtomicU64::new(0);
static TOKENS: AtomicU64 = AtomicU64::new(0);
/// The running plans, by call.
static RUNNING: LazyLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = LazyLock::new(Mutex::default);

fn attached(conv: &str) -> bool {
    STATE.lock().unwrap().attached.contains(conv)
}

/// Lets `conv` use the desktop (Skydive's start). The desktop's own dialog
/// comes with the first use.
pub(crate) fn attach_desktop_direct(conv: &str) {
    STATE.lock().unwrap().attached.insert(conv.to_string());
}

/// Lets go of the desktop for `conv`, and of the portal's session with the last.
pub(crate) fn detach_desktops(conv: &str) {
    let last = {
        let mut s = STATE.lock().unwrap();
        s.attached.remove(conv) && s.attached.is_empty()
    };
    if last {
        EPOCH.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(|| {
            let mut remote = REMOTE.lock().unwrap_or_else(|e| e.into_inner());
            // (Started again meanwhile: the session is in use.)
            if STATE.lock().unwrap().attached.is_empty()
                && let Some(r) = remote.take()
            {
                r.close();
            }
        });
    }
}

/// The conversation was deleted.
pub(crate) fn end(conv: &str) {
    detach_desktops(conv);
}

/// Stops call `call`'s plan. Returns whether it was running.
pub(crate) fn cancel(call: &str) -> bool {
    RUNNING.lock().unwrap().get(call).map(|c| c.store(true, Ordering::SeqCst)).is_some()
}

/// Stops every plan (Skydive's Stop).
pub(crate) fn cancel_all() {
    for c in RUNNING.lock().unwrap().values() {
        c.store(true, Ordering::SeqCst);
    }
}

fn text(s: impl Into<String>) -> Vec<Value> {
    vec![json!({"type": "text", "text": s.into()})]
}

/// Runs a WINDOW action other than `act`.
pub(crate) fn run(conv: &str, _folder: &Path, _scratch: &Path, name: &str, input: &Value) -> Result<Vec<Value>, String> {
    let action = name.strip_prefix("WINDOW_").unwrap_or(name).to_lowercase();
    if let Some(w) = input["window"].as_str()
        && !matches!(w.trim(), "" | "desktop:0")
    {
        return Err(format!("No target {w}: on Linux the only one is desktop:0."));
    }
    let never = AtomicBool::new(false);
    match action.as_str() {
        "attach" => {
            if input["target"].as_str().is_some_and(|t| t != "desktop") {
                return Err("On Linux only target=\"desktop\" can be attached.".into());
            }
            if !attached(conv) {
                let why = input["why"].as_str().unwrap_or("");
                let choice = crate::approval::Choice { label: "Your desktop".into(), detail: "With your real mouse and keyboard".into() };
                crate::approval::ask(conv, "control your desktop", why, vec![choice], Some(0))?;
                attach_desktop_direct(conv);
            }
            shot(&never, "Attached desktop:0.")
        }
        "detach" => {
            detach_desktops(conv);
            Ok(text("Let go of desktop:0."))
        }
        "start" => {
            let app = input["app"].as_str().unwrap_or("").trim();
            if app.is_empty() {
                return Ok(text(app_list(input["query"].as_str().unwrap_or(""))));
            }
            if !attached(conv) {
                let choice = crate::approval::Choice { label: app.to_string(), detail: "Installed app".into() };
                crate::approval::ask(conv, "open an app on your desktop", &format!("Open {app:?}"), vec![choice], Some(0))?;
            }
            Ok(text(open_app(app)?))
        }
        "list" => {
            if !attached(conv) {
                return Ok(text("- desktop:0 (not attached: action=attach asks the user)"));
            }
            let windows = match windows() {
                Ok(ws) => ws.iter().rev().map(|w| format!("- {}", w.line())).collect::<Vec<_>>().join("\n"),
                Err(e) => e,
            };
            Ok(text(format!("- desktop:0 (attached, current)\n\nOpen windows, front first (`focus \"Title\"` in action=act):\n{windows}")))
        }
        "shot" => {
            need_attached(conv)?;
            shot(&never, "")
        }
        other => Err(format!("WINDOW action={other} isn't available on Linux.")),
    }
}

fn need_attached(conv: &str) -> Result<(), String> {
    if attached(conv) {
        return Ok(());
    }
    Err("The desktop isn't attached to this conversation: use action=attach with target=\"desktop\", which asks the user (in Skydive, they press Start Skydive).".into())
}

/// Runs a plan (`action=act`): its log, then a picture of the desktop.
pub(crate) fn run_act(conv: &str, call: &str, input: &Value) -> Result<Vec<Value>, String> {
    let lines = all_lines(input["commands"].as_str().unwrap_or(""));
    if lines.is_empty() {
        return Err("Give `commands`: the plan, one command per line (or `;`-separated).".into());
    }
    if let Some(w) = input["window"].as_str()
        && !matches!(w.trim(), "" | "desktop:0")
    {
        return Err(format!("No target {w}: on Linux the only one is desktop:0."));
    }
    need_attached(conv)?;
    let cancel = Arc::new(AtomicBool::new(false));
    RUNNING.lock().unwrap().insert(call.to_string(), cancel.clone());
    let mut plan = Plan { conv, cancel: &cancel, expect: None, pace: Duration::ZERO };
    let (mut log, mut skipped, mut end) = (vec![], vec![], None);
    for raw in &lines {
        let shown = raw.trim().to_string();
        if end.is_none() && plan.stopped() {
            end = Some("The plan was stopped.");
        }
        if end.is_some() {
            skipped.push(shown);
            continue;
        }
        let Some((op, args, _)) = split(raw) else { continue };
        if op == "#" {
            log.push(shown);
        } else if matches!(op.as_str(), "look" | "read" | "shot" | "screenshot") {
            log.push(shown);
            end = Some("Stopped at the screenshot.");
        } else {
            match plan.exec(&op, &args) {
                Ok(r) => log.push(format!("{shown} -> {}", r.replace('\n', "\n  "))),
                Err(e) => {
                    log.push(format!("{shown} -> ERROR: {e}"));
                    end = Some("The plan stopped at the error above.");
                }
            }
        }
    }
    let mut out = log.join("\n");
    if !skipped.is_empty() {
        let first: Vec<String> = skipped.iter().take(5).map(|s| crate::tools::one_line(s)).collect();
        out += &format!("\nNot run ({}): {}{}", skipped.len(), first.join(" | "), if skipped.len() > 5 { " | …" } else { "" });
    }
    out += &format!("\n\n{}", end.unwrap_or("Ran the whole plan."));
    let stopped = plan.stopped();
    let result = if stopped {
        text(out)
    } else {
        std::thread::sleep(SETTLE);
        match shot(&cancel, &out) {
            Ok(blocks) => blocks,
            // What ran is still worth saying.
            Err(e) => text(format!("{out}\nNo screenshot: {e}")),
        }
    };
    RUNNING.lock().unwrap().remove(call);
    Ok(result)
}

// ---------------------------------------------------------------- the plan

struct Plan<'a> {
    conv: &'a str,
    cancel: &'a AtomicBool,
    /// `expect`: the window that has to be in front for input.
    expect: Option<String>,
    pace: Duration,
}

impl Plan<'_> {
    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || !attached(self.conv)
    }

    /// Sends input, once the window `expect` named is seen to be in front.
    fn send(&self, f: impl FnOnce(&Remote) -> Result<(), String>) -> Result<(), String> {
        if let Some(q) = &self.expect {
            in_front(q)?;
        }
        with_remote(self.cancel, f)?;
        std::thread::sleep(self.pace);
        Ok(())
    }

    /// The target at `args[at]`, and how many arguments it took.
    fn point(&self, args: &[String], at: usize) -> Result<((f64, f64), usize), String> {
        let first = args.get(at).ok_or("a target is missing: X,Y")?;
        if let Some(p) = xy(first) {
            return Ok((p, 1));
        }
        if let (Ok(x), Some(Ok(y))) = (first.parse::<f64>(), args.get(at + 1).map(|a| a.parse::<f64>())) {
            return Ok(((x, y), 2));
        }
        Err(format!("{first:?} isn't X,Y: {NO_LABELS}"))
    }

    fn click(&self, p: (f64, f64), button: i32, times: usize) -> Result<(), String> {
        self.send(|r| {
            r.move_to(p)?;
            for _ in 0..times {
                std::thread::sleep(STEP);
                r.button(button, true)?;
                std::thread::sleep(STEP);
                r.button(button, false)?;
            }
            Ok(())
        })
    }

    fn type_text(&self, s: &str) -> Result<(), String> {
        self.send(|r| {
            for c in s.chars().filter(|c| *c != '\r') {
                if self.stopped() {
                    return Err("stopped while typing".into());
                }
                r.tap(char_keysym(c))?;
            }
            Ok(())
        })
    }

    fn exec(&mut self, op: &str, args: &[String]) -> Result<String, String> {
        let sent = || Ok("sent".to_string());
        let joined = || unescape(&args.join(" ")).trim().to_string();
        match op {
            "click" | "tap" | "dblclick" | "doubleclick" | "rclick" | "rightclick" | "realclick" | "realdblclick" | "realrclick" => {
                let button = if matches!(op, "rclick" | "rightclick" | "realrclick") { BTN_RIGHT } else { BTN_LEFT };
                let times = if op.contains("dbl") || op == "doubleclick" { 2 } else { 1 };
                let mut i = 0;
                while i < args.len().max(1) && !self.stopped() {
                    let (p, used) = self.point(args, i)?;
                    i += used;
                    let mut n = 1;
                    if let Some(r) = args.get(i).and_then(|a| a.strip_prefix(['x', '*'])).and_then(|r| r.parse::<usize>().ok()) {
                        n = r.clamp(1, MAX_REPEAT);
                        i += 1;
                    }
                    self.click(p, button, times * n)?;
                }
                sent()
            }
            "move" | "hover" => {
                let mut i = 0;
                while i < args.len().max(1) && !self.stopped() {
                    let (p, used) = self.point(args, i)?;
                    i += used;
                    self.send(|r| r.move_to(p))?;
                }
                sent()
            }
            "type" | "fill" | "append" if args.len() > 1 => {
                let (p, used) = self.point(args, 0)?;
                let s = unescape(&args.get(used..).unwrap_or(&[]).join(" "));
                self.click(p, BTN_LEFT, 1)?;
                let keys = chord(if op == "append" { "end" } else { "ctrl+a" })?;
                self.send(|r| r.chord(&keys))?;
                if s.is_empty() {
                    self.send(|r| r.tap(BACKSPACE))?;
                } else {
                    self.type_text(&s)?;
                }
                sent()
            }
            "type" | "fill" | "append" | "type_here" | "type_keys" => {
                if args.is_empty() {
                    return Err(format!("{op} needs text"));
                }
                self.type_text(&unescape(&args.join(" ")))?;
                sent()
            }
            "key" | "press" => {
                if args.is_empty() {
                    return Err(format!("{op} needs keys, e.g. {op} ctrl+a backspace"));
                }
                // All are read first: a misspelt one stops the line before it starts.
                let chords = args.iter().map(|a| chord(a)).collect::<Result<Vec<_>, _>>()?;
                for keys in chords {
                    if self.stopped() {
                        break;
                    }
                    self.send(|r| r.chord(&keys))?;
                }
                sent()
            }
            "drag" | "realdrag" => {
                let button = if args.iter().any(|a| a.eq_ignore_ascii_case("right")) { BTN_RIGHT } else { BTN_LEFT };
                let args: Vec<String> = args.iter().filter(|a| !matches!(a.to_ascii_lowercase().as_str(), "to" | "right" | "throw")).cloned().collect();
                let (a, used) = self.point(&args, 0)?;
                let (b, _) = self.point(&args, used)?;
                self.send(|r| {
                    r.move_to(a)?;
                    std::thread::sleep(STEP);
                    r.button(button, true)?;
                    let moved = (1..=16).try_for_each(|i| {
                        std::thread::sleep(STEP);
                        let t = i as f64 / 16.0;
                        r.move_to((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))
                    });
                    std::thread::sleep(STEP);
                    // Let go of whatever happened on the way.
                    r.button(button, false).and(moved)
                })?;
                sent()
            }
            "scroll" => {
                let (at, rest) = match self.point(args, 0) {
                    Ok((p, used)) if args.len() > used => (Some(p), &args[used..]),
                    _ => (None, args),
                };
                let n = |i: usize| rest.get(i).and_then(|a| a.parse::<i32>().ok());
                let notches = match rest.first().map(|a| a.to_ascii_lowercase()).as_deref() {
                    Some("up") => n(1).unwrap_or(5).abs(),
                    Some("down") => -n(1).unwrap_or(5).abs(),
                    _ => n(0).ok_or("scroll [X,Y] N (wheel notches: positive up, negative down), or scroll up|down [N]")?,
                };
                self.send(|r| {
                    if let Some(p) = at {
                        r.move_to(p)?;
                        std::thread::sleep(STEP);
                    }
                    r.scroll(notches.clamp(-100, 100))
                })?;
                sent()
            }
            "expect" => {
                let q = joined();
                if q.is_empty() {
                    return Err("expect needs a window title or program name, or `off`".into());
                }
                if q.eq_ignore_ascii_case("off") || q.eq_ignore_ascii_case("clear") {
                    self.expect = None;
                    return Ok("cleared".into());
                }
                let w = in_front(&q)?;
                self.expect = Some(q);
                Ok(format!("pinned to {w}"))
            }
            "focus" => {
                let q = joined();
                if q.is_empty() {
                    return Err("focus needs a window title or program name".into());
                }
                let w = focus(&q)?;
                if self.expect.is_some() {
                    self.expect = Some(q);
                }
                Ok(format!("focused {w}"))
            }
            "pace" => {
                let ms = args.first().and_then(|a| a.trim_end_matches("ms").parse::<u64>().ok()).ok_or("pace MS (0 to 500)")?;
                self.pace = Duration::from_millis(ms.min(500));
                Ok(format!("{} ms", self.pace.as_millis()))
            }
            "apps" | "startmenu" => Ok(app_list(&args.join(" "))),
            "open" | "start" => open_app(&joined()),
            "wait" => {
                let s = args.first().and_then(|a| a.trim_end_matches('s').parse::<f64>().ok()).unwrap_or(0.2).clamp(0.0, WAIT_CAP_S);
                let until = Instant::now() + Duration::from_secs_f64(s);
                while Instant::now() < until && !self.stopped() {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Ok(format!("waited {s}s"))
            }
            "say" => {
                crate::skydive::set_reply(self.conv, &joined(), false);
                Ok("shown".into())
            }
            "status" => {
                crate::skydive::set_status(self.conv, &joined());
                Ok("updated".into())
            }
            "bubble" | "highlight" | "clear" => Ok("not drawn: on-screen notes are Windows only".into()),
            _ => Err(format!("unknown command {op:?} (WINDOW's act description lists them)")),
        }
    }
}

fn xy(s: &str) -> Option<(f64, f64)> {
    let (x, y) = s.trim_matches(['(', ')']).split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

// ---------------------------------------------------------------- keys

const BTN_LEFT: i32 = 0x110;
const BTN_RIGHT: i32 = 0x111;
const BACKSPACE: i32 = 0xff08;

/// The X keysym that types `c`.
fn char_keysym(c: char) -> i32 {
    match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        ' '..='~' | '\u{a0}'..='\u{ff}' => c as i32,
        _ => 0x0100_0000 | c as i32,
    }
}

/// `ctrl+shift+p` as keysyms, in the order they are pressed.
fn chord(s: &str) -> Result<Vec<i32>, String> {
    let s = s.trim();
    // (`ctrl++` is Ctrl and the plus key.)
    let (mods, key) = match s.strip_suffix('+') {
        Some(rest) => (rest.strip_suffix('+').unwrap_or(rest), "+"),
        None => s.rsplit_once('+').unwrap_or(("", s)),
    };
    mods.split('+').filter(|m| !m.is_empty()).chain([key]).map(keysym).collect()
}

fn keysym(name: &str) -> Result<i32, String> {
    let lower = name.trim().to_lowercase();
    let mut chars = lower.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Ok(char_keysym(c));
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<i32>().ok()).filter(|n| (1..=24).contains(n)) {
        return Ok(0xffbd + n);
    }
    Ok(match lower.as_str() {
        "ctrl" | "control" => 0xffe3,
        "shift" => 0xffe1,
        "alt" => 0xffe9,
        "altgr" => 0xfe03,
        "win" | "super" | "meta" | "cmd" => 0xffeb,
        "enter" | "return" => 0xff0d,
        "tab" => 0xff09,
        "escape" | "esc" => 0xff1b,
        "backspace" => BACKSPACE,
        "delete" | "del" => 0xffff,
        "insert" | "ins" => 0xff63,
        "space" => 0x20,
        "plus" => '+' as i32,
        "minus" => '-' as i32,
        "left" | "arrowleft" => 0xff51,
        "up" | "arrowup" => 0xff52,
        "right" | "arrowright" => 0xff53,
        "down" | "arrowdown" => 0xff54,
        "home" => 0xff50,
        "end" => 0xff57,
        "pageup" | "pgup" => 0xff55,
        "pagedown" | "pgdn" => 0xff56,
        "menu" => 0xff67,
        "printscreen" | "print" => 0xff61,
        "capslock" => 0xffe5,
        _ => return Err(format!("unknown key {name:?}")),
    })
}

// ---------------------------------------------------------------- the portal

type Options<'a> = HashMap<&'a str, Var<'a>>;

/// A RemoteDesktop session the user allowed, with the monitor they shared.
struct Remote {
    conn: Connection,
    session: OwnedObjectPath,
    stream: u32,
    /// The shared monitor in the desktop's own coordinates.
    pos: (f64, f64),
    size: (f64, f64),
}

impl Remote {
    fn alive(&self) -> bool {
        let get = ("org.freedesktop.portal.Session", "version");
        self.conn.call_method(Some(PORTAL), self.session.as_str(), Some("org.freedesktop.DBus.Properties"), "Get", &get).is_ok()
    }

    fn close(&self) {
        let _ = self.conn.call_method(Some(PORTAL), self.session.as_str(), Some("org.freedesktop.portal.Session"), "Close", &());
    }

    fn notify<B: serde::Serialize + zbus::zvariant::DynamicType>(&self, method: &str, body: &B) -> Result<(), String> {
        self.conn.call_method(Some(PORTAL), PORTAL_PATH, Some(REMOTE_DESKTOP), method, body).map(|_| ()).map_err(|e| e.to_string())
    }

    /// Moves the pointer to a pixel of the last picture the model was sent.
    fn move_to(&self, (x, y): (f64, f64)) -> Result<(), String> {
        let (w, h) = STATE.lock().unwrap().model.unwrap_or_else(|| crate::images::scaled_size(self.size.0 as u32, self.size.1 as u32));
        if x < 0.0 || y < 0.0 || x > w as f64 || y > h as f64 {
            return Err(format!("{x},{y} is outside the {w}x{h} screenshot"));
        }
        let at = ((x * self.size.0 / w as f64).min(self.size.0 - 1.0), (y * self.size.1 / h as f64).min(self.size.1 - 1.0));
        self.notify("NotifyPointerMotionAbsolute", &(&self.session, Options::new(), self.stream, at.0, at.1))
    }

    fn button(&self, button: i32, down: bool) -> Result<(), String> {
        self.notify("NotifyPointerButton", &(&self.session, Options::new(), button, down as u32))
    }

    /// `notches` of the wheel up (negative: down). KDE's portal takes a
    /// discrete step for one unit, a fifteenth of a notch (and its smooth
    /// scrolling goes the other way than the portal says).
    fn scroll(&self, notches: i32) -> Result<(), String> {
        let step = if on_kde() { 15 } else { 1 };
        for _ in 0..notches.abs() {
            self.notify("NotifyPointerAxisDiscrete", &(&self.session, Options::new(), 0u32, -step * notches.signum()))?;
            std::thread::sleep(Duration::from_millis(8));
        }
        Ok(())
    }

    fn key(&self, keysym: i32, down: bool) -> Result<(), String> {
        self.notify("NotifyKeyboardKeysym", &(&self.session, Options::new(), keysym, down as u32))
    }

    fn tap(&self, keysym: i32) -> Result<(), String> {
        self.chord(&[keysym])
    }

    /// Presses the keys in order and lets go of them in reverse, also of
    /// those already down when one fails: a stuck Ctrl would be the user's.
    fn chord(&self, keys: &[i32]) -> Result<(), String> {
        let mut result = Ok(());
        let mut down = 0;
        for &k in keys {
            result = self.key(k, true);
            if result.is_err() {
                break;
            }
            down += 1;
        }
        std::thread::sleep(Duration::from_millis(4));
        for &k in keys[..down].iter().rev() {
            result = result.and(self.key(k, false));
        }
        std::thread::sleep(Duration::from_millis(4));
        result
    }
}

/// Runs `f` with the session, which the user is asked for if there is none.
fn with_remote<T>(cancel: &AtomicBool, f: impl FnOnce(&Remote) -> Result<T, String>) -> Result<T, String> {
    let mut remote = REMOTE.lock().unwrap_or_else(|e| e.into_inner());
    let r = match remote.take() {
        Some(r) if r.alive() => r,
        Some(_) => {
            forget_permission();
            return Err(ENDED.into());
        }
        None => open_remote(cancel)?,
    };
    let result = f(&r);
    if result.is_err() && !r.alive() {
        forget_permission();
        return Err(ENDED.into());
    }
    *remote = Some(r);
    result
}

/// Where the portal's restore token is kept: with it the desktop doesn't ask
/// again, if the user chose that in its dialog.
fn token_file() -> PathBuf {
    crate::store::dir().join("desktop-control.token")
}

fn forget_permission() {
    let _ = std::fs::remove_file(token_file());
}

fn token() -> String {
    format!("oak{}_{}", std::process::id(), TOKENS.fetch_add(1, Ordering::SeqCst))
}

/// Calls a portal method that answers through a Request, and waits for the
/// answer (`call` gets the request's token for its options).
fn request(conn: &Connection, cancel: &dyn Fn() -> bool, wait: Duration, call: impl FnOnce(&str) -> zbus::Result<zbus::Message>) -> Result<HashMap<String, OwnedValue>, String> {
    let token = token();
    let me = conn.unique_name().ok_or("no name on the session bus")?.trim_start_matches(':').replace('.', "_");
    let path = format!("/org/freedesktop/portal/desktop/request/{me}/{token}");
    let err = |e: zbus::Error| format!("The desktop portal failed: {e}");
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .and_then(|b| b.member("Response"))
        .and_then(|b| b.path(path.clone()))
        .map_err(err)?
        .build();
    // Listening before the call: the answer can't be missed.
    let mut answers = MessageIterator::for_match_rule(rule, conn, Some(4)).map_err(err)?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Some(Ok(m)) = answers.next() {
            let _ = tx.send(m);
        }
    });
    call(&token).map_err(err)?;
    let until = Instant::now() + wait;
    let answer = loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(m) => break m,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < until && !cancel() => {}
            Err(_) => {
                let _ = conn.call_method(Some(PORTAL), path.as_str(), Some("org.freedesktop.portal.Request"), "Close", &());
                return Err("The user didn't answer the desktop's permission dialog.".into());
            }
        }
    };
    let (code, results): (u32, HashMap<String, OwnedValue>) = answer.body().deserialize().map_err(err)?;
    match code {
        0 => Ok(results),
        1 => Err("The user declined in the desktop's permission dialog.".into()),
        _ => Err("The desktop refused the request.".into()),
    }
}

fn bus() -> Result<Connection, String> {
    connection::Builder::session()
        .map(|b| b.method_timeout(CALL_WAIT))
        .and_then(|b| b.build())
        .map_err(|e| format!("No session bus: {e}"))
}

/// Asks the desktop for control of the pointer and keyboard and one monitor.
fn open_remote(cancel: &AtomicBool) -> Result<Remote, String> {
    let epoch = EPOCH.load(Ordering::SeqCst);
    let gone = || cancel.load(Ordering::SeqCst) || EPOCH.load(Ordering::SeqCst) != epoch;
    let conn = bus()?;
    let made = request(&conn, &gone, CALL_WAIT, |t| {
        let o: Options = [("handle_token", t.into()), ("session_handle_token", t.into())].into();
        conn.call_method(Some(PORTAL), PORTAL_PATH, Some(REMOTE_DESKTOP), "CreateSession", &(o,))
    })?;
    let handle = made.get("session_handle").and_then(|v| <&str>::try_from(v).ok()).ok_or("The desktop portal gave no session.")?;
    let session = OwnedObjectPath::try_from(handle).map_err(|e| e.to_string())?;
    let mut remote = Remote { conn, session, stream: 0, pos: (0.0, 0.0), size: (0.0, 0.0) };
    let started = start_remote(&mut remote, &gone);
    if let Err(e) = started {
        remote.close();
        return Err(e);
    }
    Ok(remote)
}

fn start_remote(r: &mut Remote, gone: &dyn Fn() -> bool) -> Result<(), String> {
    let (conn, session) = (&r.conn, &r.session);
    let saved = std::fs::read_to_string(token_file()).ok();
    request(conn, gone, CALL_WAIT, |t| {
        // Keyboard and pointer, remembered until the user takes it back.
        let mut o: Options = [("handle_token", t.into()), ("types", 3u32.into()), ("persist_mode", 2u32.into())].into();
        if let Some(s) = &saved {
            o.insert("restore_token", s.trim().into());
        }
        conn.call_method(Some(PORTAL), PORTAL_PATH, Some(REMOTE_DESKTOP), "SelectDevices", &(session, o))
    })?;
    // Absolute positions are on a shared monitor (nothing reads its video).
    request(conn, gone, CALL_WAIT, |t| {
        let o: Options = [("handle_token", t.into()), ("types", 1u32.into()), ("multiple", false.into())].into();
        conn.call_method(Some(PORTAL), PORTAL_PATH, Some(SCREEN_CAST), "SelectSources", &(session, o))
    })?;
    let got = request(conn, gone, DIALOG_WAIT, |t| {
        let o: Options = [("handle_token", t.into())].into();
        conn.call_method(Some(PORTAL), PORTAL_PATH, Some(REMOTE_DESKTOP), "Start", &(session, "", o))
    })?;
    // A token works once; without a new one the user is asked next time.
    match got.get("restore_token").and_then(|v| <&str>::try_from(v).ok()) {
        Some(t) => {
            let _ = crate::store::write_private(&token_file(), t);
        }
        None => forget_permission(),
    }
    let devices = got.get("devices").and_then(|v| u32::try_from(v).ok()).unwrap_or(0);
    if devices & 3 != 3 {
        return Err("The user didn't allow both the keyboard and the pointer.".into());
    }
    let (stream, pos, size) = got.get("streams").and_then(|v| first_stream(v)).ok_or("The desktop shared no monitor to point at.")?;
    (r.stream, r.pos, r.size) = (stream, pos, size);
    Ok(())
}

/// The first of the portal's streams, `a(ua{sv})`: its id, position and size.
fn first_stream(v: &Var<'_>) -> Option<(u32, (f64, f64), (f64, f64))> {
    let Var::Array(streams) = v else { return None };
    let Some(Var::Structure(s)) = streams.iter().next() else { return None };
    let [Var::U32(id), Var::Dict(props)] = s.fields() else { return None };
    let pair = |name: &str| {
        props.iter().find_map(|(k, v)| {
            let v = if let Var::Value(v) = v { v } else { v };
            match (k, v) {
                (Var::Str(k), Var::Structure(s)) if k.as_str() == name => match s.fields() {
                    [Var::I32(a), Var::I32(b)] => Some((*a as f64, *b as f64)),
                    _ => None,
                },
                _ => None,
            }
        })
    };
    let size = pair("size").filter(|s| s.0 > 0.0 && s.1 > 0.0)?;
    Some((*id, pair("position").unwrap_or_default(), size))
}

// ---------------------------------------------------------------- pictures

/// A picture of the shared monitor, after `before` and the window in front.
fn shot(cancel: &AtomicBool, before: &str) -> Result<Vec<Value>, String> {
    let png = with_remote(cancel, |r| {
        let img = image::load_from_memory(&capture(&r.conn)?).map_err(|e| format!("The screenshot didn't read: {e}"))?;
        let (x, y, w, h) = monitor_in(img.width(), img.height(), r.pos, r.size, &x_monitors())
            .ok_or("Couldn't tell which part of the screenshot is the shared monitor.")?;
        let mut png = std::io::Cursor::new(vec![]);
        img.crop_imm(x, y, w, h).write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok(png.into_inner())
    })?;
    let img = crate::images::from_bytes(&png)?;
    STATE.lock().unwrap().model = Some((img.width, img.height));
    let front = windows().ok().and_then(|ws| ws.into_iter().find(|w| w.active)).map(|w| format!(" In front: {}.", w.line())).unwrap_or_default();
    let note = format!("{before}\nScreenshot of desktop:0, {}x{} (X,Y are pixels in it).{front}", img.width, img.height);
    Ok(vec![json!({"type": "text", "text": note.trim()}), img.block()])
}

fn on_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("KDE"))
}

/// The whole desktop as an image file's bytes: from Spectacle on KDE, else
/// from the Screenshot portal.
fn capture(conn: &Connection) -> Result<Vec<u8>, String> {
    if on_kde() {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let file = dir.join(format!("{}.png", token()));
        let ran = run_for(Command::new("spectacle").args(["-b", "-n", "-f", "-o"]).arg(&file), CALL_WAIT);
        let bytes = std::fs::read(&file);
        let _ = std::fs::remove_file(&file);
        match (ran, bytes) {
            (_, Ok(b)) if !b.is_empty() => return Ok(b),
            (Err(e), _) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("Spectacle took no screenshot: {e}")),
            _ => {}
        }
    }
    let got = request(conn, &|| false, DIALOG_WAIT, |t| {
        let o: Options = [("handle_token", t.into()), ("interactive", false.into())].into();
        conn.call_method(Some(PORTAL), PORTAL_PATH, Some("org.freedesktop.portal.Screenshot"), "Screenshot", &("", o))
    })?;
    let uri = got.get("uri").and_then(|v| <&str>::try_from(v).ok()).ok_or("The desktop gave no screenshot.")?;
    let file = reqwest::Url::parse(uri).ok().and_then(|u| u.to_file_path().ok()).ok_or("The desktop's screenshot isn't a file.")?;
    let bytes = std::fs::read(&file).map_err(|e| format!("The screenshot didn't read: {e}"));
    // It was made for this request; the user's Pictures shouldn't fill up.
    let _ = std::fs::remove_file(&file);
    bytes
}

/// Runs a command to its end, or ends it after `limit`.
fn run_for(cmd: &mut Command, limit: Duration) -> std::io::Result<std::process::ExitStatus> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let until = Instant::now() + limit;
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(s);
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("it took too long"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

type Area = (u32, u32, u32, u32);

/// The X server's (XWayland's) monitors, in its own pixels.
fn x_monitors() -> Vec<Area> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::randr::ConnectionExt as _;
    let Ok((conn, screen)) = x11rb::connect(None) else { return vec![] };
    let root = conn.setup().roots[screen].root;
    let Some(got) = conn.randr_get_monitors(root, true).ok().and_then(|c| c.reply().ok()) else { return vec![] };
    got.monitors.iter().map(|m| (m.x.max(0) as u32, m.y.max(0) as u32, m.width as u32, m.height as u32)).collect()
}

/// The part of a `w`x`h` picture of the whole desktop that is the shared
/// monitor. Its place is in the desktop's units, and the picture and X's
/// monitors each have a scale of their own, so they are compared by shape.
fn monitor_in(w: u32, h: u32, pos: (f64, f64), size: (f64, f64), monitors: &[Area]) -> Option<Area> {
    let near = |a: f64, b: f64| (a - b).abs() <= 2.0 + a.abs().max(b.abs()) * 0.01;
    if monitors.len() < 2 {
        return near(w as f64 * size.1 / size.0, h as f64).then_some((0, 0, w, h));
    }
    let &(mx, my, mw, _) = monitors.iter().find(|m| {
        let s = m.2 as f64 / size.0;
        near(m.3 as f64, size.1 * s) && near(m.0 as f64, pos.0 * s) && near(m.1 as f64, pos.1 * s)
    })?;
    let all = monitors.iter().map(|m| m.0 + m.2).max()?;
    // Picture pixels for each of X's, then for each of the desktop's.
    let k = w as f64 / all as f64;
    let s = k * mw as f64 / size.0;
    let (x, y) = ((mx as f64 * k).round() as u32, (my as f64 * k).round() as u32);
    let (cw, ch) = ((size.0 * s).round() as u32, (size.1 * s).round() as u32);
    (x < w && y < h).then(|| (x, y, cw.min(w - x), ch.min(h - y)))
}

// ---------------------------------------------------------------- windows

#[derive(serde::Deserialize)]
struct Win {
    id: String,
    title: String,
    program: String,
    active: bool,
    minimized: bool,
}

impl Win {
    fn line(&self) -> String {
        let state = if self.active { ", in front" } else if self.minimized { ", minimized" } else { "" };
        format!("{:?} ({}{state})", self.title, self.program)
    }

    fn is(&self, query: &str) -> bool {
        let q = query.to_lowercase();
        self.title.to_lowercase().contains(&q) || self.program.to_lowercase().contains(&q)
    }
}

/// Runs a KWin script whose `reply(text)` is the result.
fn kwin(script: &str) -> Result<String, String> {
    let err = |e: zbus::Error| format!("Windows can only be listed and focused on KDE Plasma ({e}).");
    // A connection of its own: closing it ends the listening thread.
    let conn = bus()?;
    let me = conn.unique_name().ok_or("no name on the session bus")?.to_string();
    let mut messages = MessageIterator::from(&conn);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Some(Ok(m)) = messages.next() {
            if m.header().member().is_some_and(|n| n.as_str() == "OakReply") {
                let _ = tx.send(m.body().deserialize::<String>().unwrap_or_default());
                return;
            }
        }
    });
    let name = token();
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let file = dir.join(format!("{name}.js"));
    let source = format!("const reply = (t) => callDBus({}, \"/\", \"app.oak.Reply\", \"OakReply\", t);\n{script}", json!(me));
    crate::store::write_private(&file, source).map_err(|e| e.to_string())?;
    let kwin = |path: &str, iface: &str, method: &str, arg: Option<(&str, &str)>| match arg {
        Some(a) => conn.call_method(Some("org.kde.KWin"), path, Some(iface), method, &a),
        None => conn.call_method(Some("org.kde.KWin"), path, Some(iface), method, &()),
    };
    let scripting = "org.kde.kwin.Scripting";
    let ran = kwin("/Scripting", scripting, "loadScript", Some((&file.to_string_lossy(), &name)))
        .and_then(|m| m.body().deserialize::<i32>())
        .and_then(|id| kwin(&format!("/Scripting/Script{id}"), "org.kde.kwin.Script", "run", None))
        .map_err(err);
    let got = ran.and_then(|_| rx.recv_timeout(Duration::from_secs(3)).map_err(|_| "KWin didn't answer.".to_string()));
    let _ = conn.call_method(Some("org.kde.KWin"), "/Scripting", Some(scripting), "unloadScript", &(name.as_str(),));
    let _ = std::fs::remove_file(&file);
    let _ = conn.close();
    got
}

/// The open windows, the one in front last.
fn windows() -> Result<Vec<Win>, String> {
    let got = kwin(
        "const active = workspace.activeWindow;
reply(JSON.stringify(workspace.stackingOrder.filter((w) => (w.normalWindow || w.dialog) && !w.skipTaskbar).map((w) => ({
    id: String(w.internalId), title: String(w.caption), program: String(w.resourceClass), active: w === active, minimized: w.minimized,
}))));",
    )?;
    serde_json::from_str(&got).map_err(|e| format!("KWin's window list didn't read: {e}"))
}

/// The window in front, if it is the one `query` names.
fn in_front(query: &str) -> Result<String, String> {
    match windows()?.into_iter().find(|w| w.active) {
        Some(w) if w.is(query) => Ok(w.line()),
        Some(w) => Err(format!("expected {query:?} in front, but it is {}", w.line())),
        None => Err(format!("expected {query:?} in front, but no window is")),
    }
}

/// Brings the frontmost window `query` names to the front.
fn focus(query: &str) -> Result<String, String> {
    let ws = windows()?;
    let Some(w) = ws.iter().rev().find(|w| w.is(query)) else {
        let open: Vec<String> = ws.iter().rev().take(20).map(Win::line).collect();
        return Err(format!("no window matches {query:?}. Open: {}", open.join(", ")));
    };
    kwin(&format!(
        "const w = workspace.stackingOrder.find((w) => String(w.internalId) === {});
if (w) {{ w.minimized = false; workspace.activeWindow = w; }}
reply(\"\");",
        json!(w.id)
    ))?;
    std::thread::sleep(Duration::from_millis(120));
    match windows()?.into_iter().find(|n| n.active) {
        Some(n) if n.id == w.id => Ok(n.line()),
        _ => Err(format!("{} didn't come to the front", w.line())),
    }
}

// ---------------------------------------------------------------- apps

struct App {
    name: String,
    file: PathBuf,
}

/// The installed apps the desktop's menu shows, by name.
fn apps() -> Vec<App> {
    let mut roots: Vec<PathBuf> = dirs::data_dir().into_iter().collect();
    let system = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    roots.extend(system.split(':').map(PathBuf::from));
    let (mut out, mut seen) = (vec![], HashSet::new());
    for root in roots {
        let top = root.join("applications");
        let mut folders = vec![top.clone()];
        while let Some(folder) = folders.pop() {
            for e in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
                let file = e.path();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    folders.push(file);
                } else if file.extension().is_some_and(|x| x == "desktop")
                    // The user's own file stands in for the system's.
                    && seen.insert(file.strip_prefix(&top).unwrap_or(&file).to_path_buf())
                    && let Some(name) = std::fs::read_to_string(&file).ok().and_then(|t| shown_name(&t))
                {
                    out.push(App { name, file });
                }
            }
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// The name of a `.desktop` file's app (None: the menu doesn't show it).
fn shown_name(file: &str) -> Option<String> {
    let entry = file.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    let fields: HashMap<&str, &str> = entry.filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
    let on = |k: &str| fields.get(k).is_some_and(|v| *v == "true");
    (fields.get("Type") == Some(&"Application") && !on("NoDisplay") && !on("Hidden")).then(|| fields.get("Name").map(|n| n.to_string())).flatten()
}

fn app_list(query: &str) -> String {
    let q = query.trim().to_lowercase();
    let found: Vec<String> = apps().into_iter().filter(|a| a.name.to_lowercase().contains(&q)).map(|a| format!("- {}", a.name)).collect();
    if found.is_empty() {
        return format!("No installed app matches {query:?}.");
    }
    let more = if found.len() > 80 { "\n(The first 80: give a filter to narrow it.)" } else { "" };
    format!("Installed apps ({}):\n{}{more}", found.len(), found[..found.len().min(80)].join("\n"))
}

/// Opens the installed app whose name is closest to `query`.
fn open_app(query: &str) -> Result<String, String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Err("open needs an app's name".into());
    }
    let rank = |a: &App| {
        let (name, id) = (a.name.to_lowercase(), a.file.file_stem().unwrap_or_default().to_string_lossy().to_lowercase());
        [name == q, id == q, name.starts_with(&q), name.contains(&q), id.contains(&q)].iter().position(|m| *m)
    };
    let app = apps()
        .into_iter()
        .filter_map(|a| Some((rank(&a)?, a.name.len(), a)))
        .min_by_key(|(r, len, _)| (*r, *len))
        .map(|(_, _, a)| a)
        .ok_or_else(|| format!("no installed app matches {query:?} (`apps` lists them)"))?;
    // In a process group of its own: it stays open when Oak closes.
    use std::os::unix::process::CommandExt as _;
    let status = run_for(Command::new("gio").arg("launch").arg(&app.file).process_group(0), CALL_WAIT).map_err(|e| format!("couldn't run `gio launch`: {e}"))?;
    if !status.success() {
        return Err(format!("{} didn't start", app.name));
    }
    Ok(format!("opened {} (give it a moment: `wait 1`)", app.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_keys() {
        assert_eq!(chord("ctrl+shift+P").unwrap(), [0xffe3, 0xffe1, 'p' as i32]);
        assert_eq!(chord("ctrl++").unwrap(), [0xffe3, '+' as i32]);
        assert_eq!(chord("+").unwrap(), ['+' as i32]);
        assert_eq!(chord("f12").unwrap(), [0xffc9]);
        assert!(chord("ctrl+nokey").is_err());
        assert_eq!((char_keysym('é'), char_keysym('€')), (0xe9, 0x010020ac));
    }

    #[test]
    fn finds_the_shared_monitor() {
        // One monitor at 150%.
        assert_eq!(monitor_in(2880, 1620, (0.0, 0.0), (1920.0, 1080.0), &[(0, 0, 2880, 1620)]), Some((0, 0, 2880, 1620)));
        // The right one of two, with a picture at twice X's scale.
        let two = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
        assert_eq!(monitor_in(6400, 2160, (1920.0, 0.0), (1280.0, 1024.0), &two), Some((3840, 0, 2560, 2048)));
        assert_eq!(monitor_in(3200, 1080, (0.0, 0.0), (800.0, 1200.0), &two), None);
    }

    #[test]
    fn reads_desktop_entries() {
        assert_eq!(shown_name("[Desktop Entry]\nType=Application\nName=Kate\n[Desktop Action x]\nName=New").as_deref(), Some("Kate"));
        assert_eq!(shown_name("[Desktop Entry]\nType=Application\nName=Kate\nNoDisplay=true"), None);
    }

    /// Drives the desktop it runs on, so only by hand, in a nested KWin:
    /// opens `OAK_TEST_APP`, runs `OAK_TEST_PLAN` and leaves the picture in
    /// `OAK_TEST_OUT`.
    #[test]
    #[ignore]
    fn drives_a_desktop() {
        attach_desktop_direct("t");
        let run = |plan: &str| run_act("t", "c", &json!({"commands": plan})).unwrap();
        for (i, plan) in std::env::var("OAK_TEST_PLAN").unwrap().split("\n--\n").enumerate() {
            let blocks = run(plan);
            println!("{}", blocks[0]["text"].as_str().unwrap());
            if let Some(data) = blocks.get(1).and_then(|b| b["data"].as_str()) {
                use base64::Engine as _;
                let png = base64::engine::general_purpose::STANDARD.decode(data).unwrap();
                std::fs::write(format!("{}/{i}.png", std::env::var("OAK_TEST_OUT").unwrap()), png).unwrap();
            }
        }
        detach_desktops("t");
        std::thread::sleep(Duration::from_millis(500));
        assert!(REMOTE.lock().unwrap().is_none());
    }
}
