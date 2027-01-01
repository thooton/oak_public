//! Fast browsing: BROWSER drives the page with one action, act, whose
//! `commands` are a plan in a small command language, one command per line
//! (or `;`-separated on one line): `click 12`, `click 12 15 18`,
//! `type "Email" "a@b.c"`, `click "Save"`, `look`. Each command runs as soon
//! as the model has written it, while the rest of the call is still streaming
//! in (`feed`, from the reply, as the call's input grows; `run` when the call
//! is complete). Every action waits for the page to go quiet (no DOM changes
//! for a moment and no fetch or XHR in flight), and the first command that
//! fails ends the plan. The result says what each line did, then lists the
//! page: its controls with ids that stay with their elements across listings
//! and re-renders (`fast.js`), and its text.

use super::*;

/// The page helper (`window.__oakFast`), installed once per document.
const PAGE_JS: &str = include_str!("fast.js");
/// Settle: this long without DOM changes and with no request in flight.
const QUIET_MS: u64 = 20;
/// Settle: at most this long, or BUSY_CAP_MS while requests are in flight.
const CAP_MS: u64 = 400;
const BUSY_CAP_MS: u64 = 2000;
/// A target that isn't there yet (quoted text, or an id after a re-render) is
/// looked for again until this long has passed.
const APPEAR: Duration = Duration::from_millis(1000);
/// `click T x5`: at most this many.
const MAX_REPEAT: usize = 50;
/// `peek`: at most this many items.
const PEEK_MAX: usize = 30;
/// `wait S`: at most this many seconds.
const WAIT_CAP_S: f64 = 10.0;
/// What one line may return (eval, peek, network...), in characters.
const RESULT_MAX: usize = 6000;

// ------------------------------------------------------------------ language

/// Whether quote `c` opens a quoted argument after `before` (at its start,
/// after a space, or after `key=`), so an apostrophe in a word doesn't.
fn opens(c: char, before: &str) -> bool {
    (c == '"' || c == '\'') && (before.is_empty() || before.ends_with(char::is_whitespace) || before.ends_with('='))
}

/// Whether the current line holds raw code or a comment where `;` must not
/// split commands.
fn keeps_semicolons(cur: &str) -> bool {
    let t = cur.trim_start();
    if t.starts_with('#') {
        return true;
    }
    let word = t.split_whitespace().next().unwrap_or("");
    matches!(word.to_ascii_lowercase().as_str(), "eval" | "js" | "script")
}

/// Streamed text cut into commands: the complete commands (a newline or `;`
/// outside quotes ends one — except `;` inside `eval`/`js`/`script` or `#`
/// lines; a newline inside quotes is part of the argument), what follows the
/// last, and whether a quote or escape is still open there.
pub fn frame(text: &str) -> (Vec<String>, String, bool) {
    let (mut lines, mut cur) = (vec![], String::new());
    let (mut quote, mut escaped) = (None::<char>, false);
    for c in text.chars() {
        if escaped {
            escaped = false;
        } else if let Some(q) = quote {
            if c == '\\' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
        } else if opens(c, &cur) {
            quote = Some(c);
        } else if c == '\n' || (c == ';' && !keeps_semicolons(&cur)) {
            if !cur.trim().is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            cur.clear();
            continue;
        }
        cur.push(c);
    }
    let open = quote.is_some() || escaped;
    (lines, cur, open)
}

/// Every command of a complete plan (its last line too).
pub fn all_lines(text: &str) -> Vec<String> {
    let (mut lines, rest, _) = frame(text);
    if !rest.trim().is_empty() {
        lines.push(rest);
    }
    lines
}

/// One line: its command (lower case; `#` for a comment), arguments (quotes
/// removed, `[12]` as `12`), and the raw text after the command (for eval).
/// None for a blank line. List markers and backticks around it are dropped.
pub fn split(line: &str) -> Option<(String, Vec<String>, String)> {
    let mut line = line.trim();
    if line.is_empty() {
        return None;
    }
    if let Some(c) = line.strip_prefix('#') {
        return Some(("#".into(), vec![c.trim().to_string()], c.trim().to_string()));
    }
    for marker in ["- ", "* "] {
        if let Some(r) = line.strip_prefix(marker) {
            line = r.trim_start();
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(['.', ')']) && line[digits + 1..].starts_with(' ') {
        line = line[digits + 1..].trim_start();
    }
    let line = line.trim_matches('`').trim();
    let tokens = tokens(line).unwrap_or_else(|| line.split_whitespace().map(String::from).collect());
    let op = tokens.first()?.to_lowercase();
    let rest = line.split_once(char::is_whitespace).map_or("", |(_, r)| r).trim().to_string();
    let args = tokens[1..]
        .iter()
        .map(|t| {
            let inner = t.strip_prefix('[').and_then(|t| t.strip_suffix(']'));
            match inner {
                Some(n) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => n.to_string(),
                _ => t.clone(),
            }
        })
        .collect();
    Some((op, args, rest))
}

/// Shell-like words: whitespace separates them, quotes group (opening as in
/// `opens`); inside, \" and \\ stand for themselves and other escapes stay as
/// they are (`type` makes \n a new line). None when a quote isn't closed.
fn tokens(line: &str) -> Option<Vec<String>> {
    let (mut out, mut cur, mut started) = (vec![], String::new(), false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            if started {
                out.push(std::mem::take(&mut cur));
                started = false;
            }
            continue;
        }
        if opens(c, if started { &cur } else { "" }) {
            started = true;
            loop {
                match chars.next()? {
                    '\\' => match chars.next()? {
                        e if e == c || e == '\\' => cur.push(e),
                        e => {
                            cur.push('\\');
                            cur.push(e);
                        }
                    },
                    e if e == c => break,
                    e => cur.push(e),
                }
            }
            continue;
        }
        started = true;
        cur.push(c);
    }
    if started {
        out.push(cur);
    }
    Some(out)
}

/// Typed text: \n is a new line and \t a tab.
pub fn unescape(s: &str) -> String {
    s.replace("\\n", "\n").replace("\\t", "\t")
}

/// `key=value` arguments as a tool's input (a value that is JSON is taken as
/// such: numbers, true, lists...); a bare word is `word: true`.
fn fields(args: &[String]) -> Value {
    let mut m = serde_json::Map::new();
    for a in args {
        match a.split_once('=') {
            Some((k, v)) if !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => {
                m.insert(k.to_string(), serde_json::from_str(v).unwrap_or_else(|_| json!(v)));
            }
            _ => {
                m.insert(a.clone(), json!(true));
            }
        }
    }
    Value::Object(m)
}

/// Whether an argument is an element id (12, [12], #12).
fn is_id(s: &str) -> bool {
    let s = s.trim_start_matches('#');
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// A string as a JavaScript literal.
fn lit(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

/// What a date or time input takes: 3/14/2026 is 2026-03-14, 2:30 pm is
/// 14:30; anything else as it is.
fn iso(kind: &str, text: &str) -> String {
    let t = text.trim();
    if kind == "date" {
        let p: Vec<&str> = t.split(['/', '-']).collect();
        if p.len() == 3 && p[2].len() == 4 && p.iter().all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit())) {
            let (m, d) = (p[0].parse::<u32>().unwrap_or(0), p[1].parse::<u32>().unwrap_or(0));
            return format!("{}-{m:02}-{d:02}", p[2]);
        }
    }
    if kind == "time" {
        let lower = t.to_lowercase();
        let (clock, pm, am) = match (lower.strip_suffix("pm"), lower.strip_suffix("am")) {
            (Some(c), _) => (c.trim().to_string(), true, false),
            (_, Some(c)) => (c.trim().to_string(), false, true),
            _ => (lower.clone(), false, false),
        };
        if let Some((h, m)) = clock.split_once(':')
            && let (Ok(h), true) = (h.parse::<u32>(), m.len() == 2 && m.chars().all(|c| c.is_ascii_digit()))
        {
            let h = if pm { h % 12 + 12 } else if am { h % 12 } else { h };
            return format!("{h:02}:{m}");
        }
    }
    t.to_string()
}

/// A long result, cut to RESULT_MAX characters.
fn bounded(s: &str) -> String {
    let n = s.chars().count();
    if n <= RESULT_MAX {
        return s.to_string();
    }
    let kept: String = s.chars().take(RESULT_MAX).collect();
    format!("{kept}\n[… {} more characters]", n - RESULT_MAX)
}

// --------------------------------------------------------------------- a run

/// What a command did: a result, or a stop that asks for a fresh look.
enum Done {
    Ok(String),
    Look,
    Shot,
}

/// Why a plan ended before its last line.
enum Stop {
    Look,
    Shot,
    Error,
    Cancelled,
}

/// One plan's run, line by line.
struct Run {
    inst: Arc<Instance>,
    folder: PathBuf,
    cancel: Arc<AtomicBool>,
    log: Vec<String>,
    skipped: Vec<String>,
    stop: Option<Stop>,
    /// `dialog accept|dismiss` before the dialog opened: how to answer it.
    policy: Option<(bool, String)>,
    events: Vec<String>,
}

impl Run {
    fn new(inst: Arc<Instance>, folder: PathBuf, cancel: Arc<AtomicBool>) -> Run {
        Run { inst, folder, cancel, log: vec![], skipped: vec![], stop: None, policy: None, events: vec![] }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst) || self.inst.is_closed()
    }

    /// Runs one line, unless the plan has ended (then it is listed as not run).
    fn line(&mut self, raw: &str) {
        let shown = raw.trim().to_string();
        if shown.is_empty() {
            return;
        }
        if self.stop.is_none() && self.cancelled() {
            self.stop = Some(Stop::Cancelled);
        }
        if self.stop.is_some() {
            self.skipped.push(shown);
            return;
        }
        let Some((op, args, rest)) = split(raw) else { return };
        if op == "#" {
            self.log.push(shown);
            return;
        }
        self.inst.view.lock().unwrap().actor = Actor::Agent;
        match self.exec(&op, &args, &rest) {
            Ok(Done::Ok(r)) => {
                let r = bounded(&r);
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

    /// The result: what each line did, where the page is, and the page now:
    /// its controls, or its image when the plan asked for that (both when it
    /// has a canvas, which the controls don't show).
    fn finish(mut self) -> Vec<Value> {
        let page = self.inst.ready();
        if let Ok(p) = &page {
            self.settle(p, self.inst.navs());
        }
        let ran = self.log.len();
        let summary = match self.stop {
            Some(Stop::Error) => format!("The plan stopped at the error above ({ran} line{} done).", crate::plural(ran)),
            Some(Stop::Cancelled) => "The plan stopped: the user sent a message.".to_string(),
            _ if self.skipped.is_empty() => format!("Ran {ran} line{}.", crate::plural(ran)),
            _ => format!("Stopped at {} ({ran} line{} done).", if matches!(self.stop, Some(Stop::Shot)) { "screenshot" } else { "look" }, crate::plural(ran)),
        };
        let mut out = self.log.join("\n");
        if !self.skipped.is_empty() {
            let n = self.skipped.len();
            let first: Vec<String> = self.skipped.iter().take(5).map(|s| crate::tools::one_line(s)).collect();
            out += &format!("\nNot run ({n} line{}): {}{}", crate::plural(n), first.join(" | "), if n > 5 { " | …" } else { "" });
        }
        for e in &self.events {
            out += &format!("\n({e})");
        }
        out += "\n\n";
        out += &self.inst.report(&summary);
        let mut canvas = false;
        if let Ok(p) = &page
            && self.inst.dialog_open().is_none()
        {
            match self.js(p, "window.__oakFast.list()") {
                Ok(l) => {
                    canvas = l["canvas"] == true;
                    if !matches!(self.stop, Some(Stop::Shot)) {
                        out += &format!("\n\nThe page now:\n{}", l["text"].as_str().unwrap_or(""));
                    }
                }
                Err(e) => out += &format!("\n\n(The page couldn't be listed: {e}. look again in a moment.)"),
            }
        }
        let mut blocks = vec![json!({"type": "text", "text": out})];
        if (matches!(self.stop, Some(Stop::Shot)) || canvas)
            && let Ok(shot) = self.inst.screenshot()
            && let Some(img) = shot.get(1)
        {
            blocks.push(img.clone());
        }
        blocks
    }

    /// Runs `expr` with the page helper there (installed first if this
    /// document hasn't got it yet).
    fn js(&self, page: &Cdp, expr: &str) -> Result<Value, String> {
        let guarded = format!("(window.__oakFast && window.__oakFast.v === 1) ? ({expr}) : '__oak_boot'");
        let v = self.inst.eval(page, &guarded, CALL_TIMEOUT)?;
        if v != "__oak_boot" {
            return Ok(v);
        }
        self.inst.eval(page, PAGE_JS, CALL_TIMEOUT)?;
        self.inst.eval(page, &guarded, CALL_TIMEOUT)
    }

    /// After an action: a dialog answered as `dialog` said beforehand, a
    /// navigation waited for, then the page quiet.
    fn settle(&mut self, page: &Cdp, navs: u64) {
        for _ in 0..2 {
            self.answer_dialog(page);
            let moving = {
                let v = self.inst.view.lock().unwrap();
                v.loading || v.navs != navs
            };
            if moving {
                self.inst.settle(navs);
                self.answer_dialog(page);
            }
            if self.inst.dialog_open().is_some() {
                return;
            }
            let _ = self.js(page, &format!("window.__oakFast.settle({QUIET_MS}, {CAP_MS}, {BUSY_CAP_MS})"));
            if !moving && !self.inst.view.lock().unwrap().loading {
                return;
            }
        }
    }

    fn answer_dialog(&mut self, page: &Cdp) {
        let Some(d) = self.inst.view.lock().unwrap().dialog.as_ref().map(|d| (d.kind.clone(), d.message.clone())) else { return };
        let Some((accept, text)) = self.policy.take() else { return };
        if page.call("Page.handleJavaScriptDialog", json!({"accept": accept, "promptText": text})).is_ok() {
            self.inst.mutate_active_tab(|t| t.dialog = None);
            self.events.push(format!("{} the page's {} dialog {:?}", if accept { "accepted" } else { "dismissed" }, d.0, d.1));
        }
    }

    fn dialog_error(&self) -> Option<String> {
        self.inst.view.lock().unwrap().dialog.as_ref().map(|d| {
            format!("The page opened a {} dialog ({:?}) and waits on it: answer it with `dialog accept` or `dialog dismiss`.", d.kind, d.message)
        })
    }

    /// The id a target names (the arguments from `at`: an id, or quoted text,
    /// optionally `near "text"`), and how many arguments it took. Text, and an
    /// id gone in a re-render, are looked for again until APPEAR has passed.
    fn target(&self, page: &Cdp, args: &[String], at: usize) -> Result<(String, usize), String> {
        let t = args.get(at).ok_or("a target is missing: an id from the listing, or quoted text")?;
        let near = match args.get(at + 1).map(String::as_str) {
            Some("near") => Some(args.get(at + 2).ok_or("`near` needs the text beside the target")?.as_str()),
            _ => None,
        };
        let used = if near.is_some() { 3 } else { 1 };
        let deadline = Instant::now() + APPEAR;
        if is_id(t) {
            let id = t.trim_start_matches('#');
            let q = lit(id);
            loop {
                let there = self.js(page, &format!("!!(window.__oakFast.el({q}) || (window.__oakFast.list(), window.__oakFast.el({q})))"))?;
                if there == true {
                    return Ok((id.to_string(), used));
                }
                if Instant::now() >= deadline || self.cancelled() {
                    return Err(format!("element {id} is not on the page now (look again)"));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        loop {
            let r = self.js(page, &format!("window.__oakFast.find({}, {})", lit(t), lit(near.unwrap_or(""))))?;
            if let Some(id) = r["id"].as_str() {
                if r["ambiguous"] == true {
                    return Err(format!("{} elements match {t:?}: use its id, or add near \"<text beside it>\"", r["count"]));
                }
                return Ok((id.to_string(), used));
            }
            if Instant::now() >= deadline || self.cancelled() {
                let n = near.unwrap_or("");
                return Err(match r["error"].as_str() {
                    Some("near") => format!("no text {n:?} on the page to look near"),
                    Some("row") => format!("nothing matching {t:?} in the row of {n:?}"),
                    _ if near.is_some() => format!("no element matching {t:?} near {n:?} (look at the page)"),
                    _ => format!("no element matching {t:?} (look at the page)"),
                });
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Element `id` brought into view: its centre and what it is.
    fn point(&self, page: &Cdp, id: &str) -> Result<(f64, f64, Value), String> {
        let r = self.js(page, &format!("window.__oakFast.at({})", lit(id)))?;
        if let Some(e) = r["error"].as_str() {
            return Err(e.to_string());
        }
        Ok((r["x"].as_f64().unwrap_or(0.0), r["y"].as_f64().unwrap_or(0.0), r))
    }

    /// A DevTools call that gives up when the page opens a dialog.
    fn call(&self, page: &Cdp, method: &str, params: Value) -> Result<Value, String> {
        page.call_until(method, params, CALL_TIMEOUT, &|| self.inst.dialog_open()).map_err(|e| e.to_string())
    }

    /// The backend node of what `expr` (an element) evaluates to.
    fn node(&self, page: &Cdp, expr: &str) -> Result<u64, String> {
        let r = self.call(page, "Runtime.evaluate", json!({"expression": expr, "objectGroup": "oak-fast"}));
        let node = r.and_then(|r| {
            let id = r["result"]["objectId"].as_str().ok_or("The element is no longer on the page (look again).")?.to_string();
            let n = self.call(page, "DOM.describeNode", json!({"objectId": id}))?;
            n["node"]["backendNodeId"].as_u64().ok_or_else(|| "The element is unavailable.".to_string())
        });
        page.send("Runtime.releaseObjectGroup", json!({"objectGroup": "oak-fast"}));
        node
    }

    fn focus(&self, page: &Cdp, id: &str) -> Result<(), String> {
        let node = self.node(page, &format!("window.__oakFast.el({})", lit(id)))?;
        native_input::focus(&|m, p| self.call(page, m, p), node)
    }

    /// A key, or a combination (Control+a; cmd and command mean Control).
    fn key(&self, page: &Cdp, combo: &str) -> Result<(), String> {
        let n = combo.split('+').count();
        let parts: Vec<String> = combo
            .split('+')
            .enumerate()
            .map(|(i, p)| if i + 1 < n && matches!(p.to_lowercase().as_str(), "cmd" | "command") { "Control".into() } else { p.to_string() })
            .collect();
        let (k, mods) = parse_combo(&parts.join("+"))?;
        let typing = mods & 7 == 0 && k.text.is_some();
        self.call(page, "Input.dispatchKeyEvent", k.event(if typing { "keyDown" } else { "rawKeyDown" }, mods, typing))?;
        self.call(page, "Input.dispatchKeyEvent", k.event("keyUp", mods, false))?;
        Ok(())
    }

    fn drag_between(&self, page: &Cdp, (x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> Result<(), String> {
        self.inst.agent_move(page, x0, y0, 0, GLIDE)?;
        self.call(page, "Input.dispatchMouseEvent", json!({"type": "mousePressed", "x": x0, "y": y0, "button": "left", "buttons": 1, "clickCount": 1}))?;
        std::thread::sleep(Duration::from_millis(10));
        for i in 1..=DRAG_MOVES {
            let k = f64::from(i) / f64::from(DRAG_MOVES);
            self.inst.agent_move(page, x0 + (x1 - x0) * k, y0 + (y1 - y0) * k, 1, Duration::ZERO)?;
            std::thread::sleep(DRAG_TIME / DRAG_MOVES);
        }
        self.call(page, "Input.dispatchMouseEvent", json!({"type": "mouseReleased", "x": x1, "y": y1, "button": "left", "buttons": 0, "clickCount": 1}))?;
        Ok(())
    }

    /// One of BROWSER's own actions, as the separate actions run it: its
    /// result without the page line (the plan's result ends with that).
    fn routed(&self, tool: &str, input: &Value) -> Result<String, String> {
        let r = self.inst.call(tool, input, &self.folder)?;
        Ok(r.lines().filter(|l| !l.starts_with("Page: ") && !l.starts_with("Page (tab")).collect::<Vec<_>>().join("\n").trim().to_string())
    }

    fn attached_refuses(&self, what: &str) -> Result<(), String> {
        match self.inst.tab {
            Some(_) => Err(format!("Not in the user's own tab ({what} would change their browser).")),
            None => Ok(()),
        }
    }

    fn exec(&mut self, op: &str, args: &[String], rest: &str) -> Result<Done, String> {
        let page = self.inst.ready()?;
        let page = &*page;
        if !matches!(op, "dialog" | "tabs" | "tab" | "closetab" | "newtab" | "look" | "wait") {
            self.answer_dialog(page);
            if let Some(e) = self.dialog_error() {
                return Err(e);
            }
        }
        let navs = self.inst.navs();
        let ok = |s: &str| Ok(Done::Ok(s.to_string()));
        let text_of = |from: usize| unescape(&args.get(from..).unwrap_or(&[]).join(" "));
        match op {
            "look" | "read" => Ok(Done::Look),
            "screenshot" => Ok(Done::Shot),
            "click" | "tap" | "dblclick" | "doubleclick" | "rclick" | "rightclick" | "mclick" => {
                let (button, clicks) = match op {
                    "dblclick" | "doubleclick" => ("left", 2),
                    "rclick" | "rightclick" => ("right", 1),
                    "mclick" => ("middle", 1),
                    _ => ("left", 1),
                };
                if args.is_empty() {
                    return Err("a target is missing: an id from the listing, or quoted text".into());
                }
                let mut i = 0;
                while i < args.len() {
                    let (id, used) = self.target(page, args, i)?;
                    i += used;
                    let reps = if let Some(r) = args.get(i).and_then(|a| a.strip_prefix(['x', '*'])).and_then(|n| n.parse::<usize>().ok()) {
                        i += 1;
                        r.clamp(1, MAX_REPEAT)
                    } else {
                        1
                    };
                    for _ in 0..reps {
                        if self.cancelled() {
                            break;
                        }
                        let navs = self.inst.navs();
                        let (x, y, _) = self.point(page, &id)?;
                        self.inst.click_at(page, x, y, button, clicks)?;
                        self.settle(page, navs);
                    }
                    if self.cancelled() {
                        break;
                    }
                }
                ok("ok")
            }
            "type" | "fill" | "append" => {
                let (id, used) = self.target(page, args, 0)?;
                if args.len() <= used {
                    return Err(format!("{op} needs the text: {op} T \"text\""));
                }
                let text = text_of(used);
                let (x, y, p) = self.point(page, &id)?;
                if p["select"] == true {
                    let r = self.js(page, &format!("window.__oakFast.choose({}, {})", lit(&id), lit(&text)))?;
                    if let Some(e) = r["error"].as_str() {
                        return Err(e.to_string());
                    }
                    self.settle(page, navs);
                    return Ok(Done::Ok(format!("chose {}", r["chosen"])));
                }
                let kind = p["type"].as_str().unwrap_or("");
                if op != "append" && matches!(kind, "date" | "time" | "datetime-local" | "month" | "week") {
                    let r = self.js(page, &format!("window.__oakFast.setValue({}, {})", lit(&id), lit(&iso(kind, &text))))?;
                    if let Some(e) = r["error"].as_str() {
                        return Err(e.to_string());
                    }
                    self.settle(page, navs);
                    return Ok(Done::Ok(format!("set to {}", r["value"])));
                }
                if p["editable"] == true {
                    self.focus(page, &id)?;
                } else {
                    // A label or a wrapper: clicking it should focus its field.
                    self.inst.click_at(page, x, y, "left", 1)?;
                    std::thread::sleep(Duration::from_millis(25));
                    let focused = self.inst.eval(page, "(() => { const a = document.activeElement; return !!a && (a.isContentEditable || /^(INPUT|TEXTAREA)$/.test(a.tagName)); })()", CALL_TIMEOUT)?;
                    if focused != true {
                        return Err(format!("element {id} is not a text field, and clicking it focused none"));
                    }
                }
                if op == "append" {
                    if p["editable"] == true {
                        self.js(page, &format!("window.__oakFast.caretToEnd({})", lit(&id)))?;
                    } else {
                        self.key(page, "End")?;
                    }
                } else {
                    native_input::select_all(&|m, p| self.call(page, m, p))?;
                }
                if text.is_empty() {
                    self.key(page, "Backspace")?;
                } else {
                    native_input::insert(&|m, p| self.call(page, m, p), &text)?;
                }
                self.settle(page, navs);
                ok("ok")
            }
            "type_here" => {
                let text = text_of(0);
                native_input::insert(&|m, p| self.call(page, m, p), &text)?;
                self.settle(page, navs);
                ok("typed")
            }
            "clear" => {
                let (id, _) = self.target(page, args, 0)?;
                self.point(page, &id)?;
                self.focus(page, &id)?;
                native_input::select_all(&|m, p| self.call(page, m, p))?;
                self.key(page, "Backspace")?;
                self.settle(page, navs);
                ok("cleared")
            }
            "press" | "key" => {
                if args.is_empty() {
                    return Err("press needs a key: press Enter".into());
                }
                let mut keys = args;
                if args.len() >= 2 && is_id(&args[0]) {
                    let (id, _) = self.target(page, args, 0)?;
                    self.point(page, &id)?;
                    self.focus(page, &id)?;
                    keys = &args[1..];
                }
                for k in keys {
                    let navs = self.inst.navs();
                    self.key(page, k)?;
                    self.settle(page, navs);
                }
                ok("ok")
            }
            "select" => {
                let (id, used) = self.target(page, args, 0)?;
                let label = text_of(used);
                self.point(page, &id)?;
                let r = self.js(page, &format!("window.__oakFast.choose({}, {})", lit(&id), lit(&label)))?;
                if let Some(e) = r["error"].as_str() {
                    return Err(e.to_string());
                }
                self.settle(page, navs);
                Ok(Done::Ok(format!("chose {}", r["chosen"])))
            }
            "hover" => {
                if args.is_empty() {
                    return Err("a target is missing: an id from the listing, or quoted text".into());
                }
                let mut i = 0;
                while i < args.len() {
                    let (id, used) = self.target(page, args, i)?;
                    i += used;
                    let navs = self.inst.navs();
                    let (x, y, _) = self.point(page, &id)?;
                    self.inst.agent_move(page, x, y, 0, GLIDE)?;
                    self.settle(page, navs);
                    if self.cancelled() {
                        break;
                    }
                }
                ok("ok")
            }
            "scroll" => {
                let dir = args.first().map(|a| a.to_lowercase());
                match dir.as_deref() {
                    None | Some("up" | "down" | "left" | "right") => {
                        let (w, h) = self.inst.viewport_size();
                        let dir = dir.unwrap_or_else(|| "down".into());
                        let vertical = dir == "up" || dir == "down";
                        let by = args.get(1).and_then(|a| a.trim_end_matches("px").parse::<f64>().ok()).unwrap_or(if vertical { h as f64 * 0.8 } else { w as f64 * 0.8 });
                        let sign = if dir == "up" || dir == "left" { -1.0 } else { 1.0 };
                        let (dx, dy) = if vertical { (0.0, by * sign) } else { (by * sign, 0.0) };
                        let (x, y) = (w as f64 / 2.0, h as f64 / 2.0);
                        self.inst.agent_move(page, x, y, 0, GLIDE)?;
                        self.call(page, "Input.dispatchMouseEvent", json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy}))?;
                        self.settle(page, navs);
                        let s = self.inst.eval(page, SCROLL_JS, CALL_TIMEOUT)?;
                        Ok(Done::Ok(format!("the page is at {} of {} px", s[0], s[1])))
                    }
                    Some(_) => {
                        let (id, _) = self.target(page, args, 0)?;
                        self.point(page, &id)?;
                        self.settle(page, navs);
                        ok("in view")
                    }
                }
            }
            "drag" => {
                let (a, used) = self.target(page, args, 0)?;
                match args.get(used).map(String::as_str) {
                    Some("to") => {
                        let (b, _) = self.target(page, args, used + 1)?;
                        let (x1, y1, _) = self.point(page, &b)?;
                        // Bringing the end into view may have moved the start.
                        let (x0, y0, _) = self.point(page, &a)?;
                        self.drag_between(page, (x0, y0), (x1, y1))?;
                    }
                    Some("by") => {
                        let num = |i: usize| args.get(i).and_then(|v| v.parse::<f64>().ok()).ok_or("drag T by DX DY: two numbers of pixels");
                        let (dx, dy) = (num(used + 1)?, num(used + 2)?);
                        let (x0, y0, _) = self.point(page, &a)?;
                        self.drag_between(page, (x0, y0), (x0 + dx, y0 + dy))?;
                    }
                    _ => return Err("drag T to T, or drag T by DX DY".into()),
                }
                self.settle(page, navs);
                ok("ok")
            }
            "find" => {
                let q = args.join(" ");
                let r = self.js(page, &format!("window.__oakFast.seek({})", lit(&q)))?;
                if r.is_null() {
                    return ok("not found on this page");
                }
                let (x, y) = (r["x"].as_f64().unwrap_or(0.0), r["y"].as_f64().unwrap_or(0.0));
                let _ = self.inst.agent_move(page, x, y, 0, GLIDE);
                Ok(Done::Ok(format!("found: …{}…", r["passage"].as_str().unwrap_or(""))))
            }
            "show" => {
                let (id, used) = self.target(page, args, 0)?;
                let note = args.get(used..).unwrap_or(&[]).join(" ");
                let r = self.js(page, &format!("window.__oakFast.mark({}, {})", lit(&id), lit(&note)))?;
                if let Some(e) = r["error"].as_str() {
                    return Err(e.to_string());
                }
                let _ = self.inst.agent_move(page, r["x"].as_f64().unwrap_or(0.0), r["y"].as_f64().unwrap_or(0.0), 0, GLIDE);
                ok("shown on the page")
            }
            "goto" | "open" => {
                if args.is_empty() {
                    return Err("goto needs a URL".into());
                }
                let url = address(&args.join(" "), false);
                let r = self.call(page, "Page.navigate", json!({"url": url}))?;
                if let Some(e) = r["errorText"].as_str().filter(|e| !e.is_empty()) {
                    return Err(format!("couldn't open {url}: {e}"));
                }
                self.inst.mutate_active_tab(|t| t.loading = true);
                self.settle(page, navs);
                Ok(Done::Ok(format!("opened {url}")))
            }
            "back" | "forward" => {
                self.inst.history(if op == "back" { -1 } else { 1 })?;
                self.settle(page, navs);
                ok("ok")
            }
            "reload" => {
                self.call(page, "Page.reload", json!({}))?;
                self.inst.mutate_active_tab(|t| t.loading = true);
                self.settle(page, navs);
                ok("reloaded")
            }
            "newtab" => {
                self.attached_refuses("tabs")?;
                let url = args.first().map(|u| address(u, false));
                let id = self.inst.new_tab_impl(url.as_deref())?;
                if url.is_some()
                    && let Ok(p) = self.inst.ready()
                {
                    self.settle(&p, navs);
                }
                Ok(Done::Ok(format!("opened tab #{id}; you are in it now (tab ID switches)")))
            }
            "tab" => {
                self.attached_refuses("tabs")?;
                let id = args.first().and_then(|a| a.trim_start_matches('#').parse::<u64>().ok()).ok_or("tab needs a tab's id, from tabs")?;
                self.inst.switch_tab_impl(id)?;
                Ok(Done::Ok(format!("switched to tab #{id}")))
            }
            "tabs" => Ok(Done::Ok(self.inst.list_tabs())),
            "closetab" => {
                self.attached_refuses("tabs")?;
                let id = args.first().and_then(|a| a.trim_start_matches('#').parse::<u64>().ok());
                let closed = self.inst.close_tab_impl(id)?;
                Ok(Done::Ok(format!("closed tab #{closed}")))
            }
            "dialog" => {
                let accept = !matches!(args.first().map(|a| a.to_lowercase()).as_deref(), Some("dismiss" | "cancel" | "no"));
                let text = args.get(1..).unwrap_or(&[]).join(" ");
                if self.inst.view.lock().unwrap().dialog.is_some() {
                    self.call(page, "Page.handleJavaScriptDialog", json!({"accept": accept, "promptText": text}))?;
                    self.inst.mutate_active_tab(|t| t.dialog = None);
                    self.settle(page, navs);
                    return ok(if accept { "accepted the dialog" } else { "dismissed the dialog" });
                }
                self.policy = Some((accept, text));
                ok(if accept { "the next dialog will be accepted" } else { "the next dialog will be dismissed" })
            }
            "clickxy" => {
                let pts = parse_xy_points(args)?;
                let (w, h) = self.inst.viewport_size();
                for &(x, y) in &pts {
                    if x < 0.0 || y < 0.0 || x >= w as f64 || y >= h as f64 {
                        return Err(format!("({x}, {y}) is outside the viewport ({w}x{h})"));
                    }
                }
                for (x, y) in pts {
                    if self.cancelled() {
                        break;
                    }
                    let navs = self.inst.navs();
                    self.inst.click_at(page, x, y, "left", 1)?;
                    self.settle(page, navs);
                }
                ok("ok")
            }
            "stroke" => {
                let pts: Vec<(f64, f64)> = args
                    .iter()
                    .filter_map(|a| {
                        let (x, y) = a.trim_matches(['(', ')']).split_once(',')?;
                        Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
                    })
                    .collect();
                if pts.len() < 2 {
                    return Err("stroke needs at least two points: stroke 100,100 300,200".into());
                }
                let (x0, y0) = pts[0];
                self.inst.agent_move(page, x0, y0, 0, GLIDE)?;
                self.call(page, "Input.dispatchMouseEvent", json!({"type": "mousePressed", "x": x0, "y": y0, "button": "left", "buttons": 1, "clickCount": 1}))?;
                for w in pts.windows(2) {
                    let ((ax, ay), (bx, by)) = (w[0], w[1]);
                    let steps = ((bx - ax).hypot(by - ay) / 12.0).clamp(2.0, 25.0) as u32;
                    for i in 1..=steps {
                        let k = f64::from(i) / f64::from(steps);
                        self.inst.agent_move(page, ax + (bx - ax) * k, ay + (by - ay) * k, 1, Duration::ZERO)?;
                    }
                }
                let (x1, y1) = pts[pts.len() - 1];
                self.call(page, "Input.dispatchMouseEvent", json!({"type": "mouseReleased", "x": x1, "y": y1, "button": "left", "buttons": 0, "clickCount": 1}))?;
                self.settle(page, navs);
                Ok(Done::Ok(format!("stroke of {} points", pts.len())))
            }
            "wait" => {
                let s = args.first().and_then(|a| a.trim_end_matches('s').parse::<f64>().ok()).unwrap_or(0.5).clamp(0.0, WAIT_CAP_S);
                let until = Instant::now() + Duration::from_secs_f64(s);
                while Instant::now() < until && !self.cancelled() {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Ok(Done::Ok(format!("waited {s}s")))
            }
            "waitfor" => {
                let text = args.iter().filter(|a| *a != "gone" && !a.starts_with("timeout=")).cloned().collect::<Vec<_>>().join(" ");
                if text.is_empty() {
                    return Err("waitfor needs the text: waitfor \"Saved\"".into());
                }
                let gone = args.iter().any(|a| a == "gone");
                let timeout = args.iter().find_map(|a| a.strip_prefix("timeout=")).and_then(|t| t.parse::<u64>().ok()).unwrap_or(10).clamp(1, WAIT_MAX_S);
                let js = WAIT_JS.replace("__TEXT__", &lit(&text));
                let t = Instant::now();
                loop {
                    if let Some(e) = self.dialog_error() {
                        return Err(e);
                    }
                    let there = self.inst.eval(page, &js, Duration::from_secs(5)).ok().and_then(|v| v.as_bool()).unwrap_or(false);
                    if there != gone {
                        return Ok(Done::Ok(format!("{} after {:.1}s", if gone { "gone" } else { "there" }, t.elapsed().as_secs_f32())));
                    }
                    if t.elapsed().as_secs() >= timeout || self.cancelled() {
                        return Err(format!("{text:?} {} after {timeout}s", if gone { "is still on the page" } else { "didn't show on the page" }));
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
            "peek" => self.peek(page, args),
            "upload" => {
                let (id, used) = self.target(page, args, 0)?;
                let paths: Vec<PathBuf> = args.get(used..).unwrap_or(&[]).iter().map(|p| crate::tools::resolve(&self.folder, p.trim())).collect();
                if paths.is_empty() {
                    return Err("upload T \"file\": give the file (relative to the working folder)".into());
                }
                if let Some(missing) = paths.iter().find(|p| !p.is_file()) {
                    return Err(format!("no file {}", missing.display()));
                }
                let r = self.call(page, "Runtime.evaluate", json!({"expression": format!("window.__oakFast.fileInput({})", lit(&id)), "objectGroup": "oak-fast"}));
                let files: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                let set = r.and_then(|r| {
                    let object = r["result"]["objectId"].as_str().ok_or(format!("no file input at or around element {id}"))?.to_string();
                    self.call(page, "DOM.setFileInputFiles", json!({"files": files, "objectId": object}))
                });
                page.send("Runtime.releaseObjectGroup", json!({"objectGroup": "oak-fast"}));
                set?;
                self.settle(page, navs);
                Ok(Done::Ok(format!("set {} file{}", files.len(), crate::plural(files.len()))))
            }
            "eval" | "js" | "script" => {
                let code = match tokens(rest) {
                    Some(t) if t.len() == 1 && rest.starts_with(['"', '\'']) => t[0].clone(),
                    _ => rest.to_string(),
                };
                if code.trim().is_empty() {
                    return Err("eval needs a script: eval \"document.title\"".into());
                }
                let v = self.inst.eval_model(page, &code, CALL_TIMEOUT)?;
                self.settle(page, navs);
                Ok(Done::Ok(match v {
                    Value::Null => "undefined or null".into(),
                    Value::String(s) => s,
                    v => serde_json::to_string_pretty(&v).unwrap_or_default(),
                }))
            }
            "resize" => {
                self.attached_refuses("resize")?;
                let n = |i: usize| args.get(i).and_then(|v| v.parse::<u64>().ok()).ok_or("resize W H [mobile]");
                let input = json!({"width": n(0)?, "height": n(1)?, "mobile": args.iter().any(|a| a == "mobile")});
                Ok(Done::Ok(self.routed("BROWSER_RESIZE", &input)?))
            }
            "emulate" | "cookies" | "setcookies" | "deletecookies" | "cleardata" | "console" | "network" => {
                let tool = match op {
                    "emulate" => "BROWSER_EMULATE",
                    "cookies" => "BROWSER_COOKIES",
                    "setcookies" => "BROWSER_SET_COOKIES",
                    "deletecookies" => "BROWSER_DELETE_COOKIES",
                    "cleardata" => "BROWSER_CLEAR_DATA",
                    "console" => "BROWSER_CONSOLE",
                    _ => "BROWSER_NETWORK",
                };
                Ok(Done::Ok(self.routed(tool, &fields(args))?))
            }
            "profiles" => Ok(Done::Ok(super::model_profiles(&self.inst.conv, &fields(args))?)),
            _ => Err(format!("unknown command {op:?} (BROWSER's act description lists them)")),
        }
    }

    /// peek A B C [then COMMAND]: opens each in turn and says what appeared
    /// for it (lines new since before), running COMMAND after each.
    fn peek(&mut self, page: &Cdp, args: &[String]) -> Result<Done, String> {
        let at = args.iter().position(|a| a.eq_ignore_ascii_case("then")).unwrap_or(args.len());
        let items = &args[..at];
        let then = args
            .get(at + 1..)
            .filter(|t| !t.is_empty())
            .map(|t| t.iter().map(|a| if a.contains(char::is_whitespace) { lit(a) } else { a.clone() }).collect::<Vec<_>>().join(" "));
        if items.is_empty() {
            return Err("peek needs ids or quoted texts: peek 4 7 9 then press Escape".into());
        }
        let base: std::collections::HashSet<String> = self.listed(page)?.into_iter().collect();
        let mut out = vec![];
        for item in items.iter().take(PEEK_MAX) {
            if self.cancelled() {
                break;
            }
            let seen = self.peek_one(page, item, &base).unwrap_or_else(|e| format!("ERROR: {e}"));
            out.push(format!("<peek {item}>\n{seen}"));
            if let Some(t) = &then
                && let Some((op, a, rest)) = split(t)
            {
                let _ = self.exec(&op, &a, &rest);
            }
        }
        Ok(Done::Ok(format!("what appeared after opening each:\n{}", out.join("\n"))))
    }

    fn peek_one(&mut self, page: &Cdp, item: &str, base: &std::collections::HashSet<String>) -> Result<String, String> {
        let navs = self.inst.navs();
        let (id, _) = self.target(page, &[item.to_string()], 0)?;
        let (x, y, _) = self.point(page, &id)?;
        self.inst.click_at(page, x, y, "left", 1)?;
        self.settle(page, navs);
        let new: Vec<String> = self.listed(page)?.into_iter().filter(|l| !l.trim().is_empty() && !base.contains(l)).take(16).collect();
        let text: String = new.join("\n").chars().take(1000).collect();
        Ok(if text.is_empty() { "(nothing new appeared)".into() } else { text })
    }

    fn listed(&self, page: &Cdp) -> Result<Vec<String>, String> {
        Ok(self.js(page, "window.__oakFast.list()")?["text"].as_str().unwrap_or("").lines().map(String::from).collect())
    }
}

// ----------------------------------------------------------------- streaming

type Outcome = Result<Vec<Value>, String>;

/// A plan running while its call streams in: its lines go to `lines` as they
/// are complete, and its result comes on `done` once `lines` closes.
struct Stream {
    lines: Option<mpsc::Sender<String>>,
    sent: usize,
    done: Option<mpsc::Receiver<Outcome>>,
    cancel: Arc<AtomicBool>,
    at: Instant,
}

/// The plans running, by their call's id.
static STREAMS: LazyLock<Mutex<HashMap<String, Stream>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn start(inst: Arc<Instance>, folder: PathBuf) -> Stream {
    let (tx, rx) = mpsc::channel::<String>();
    let (dtx, drx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    std::thread::spawn(move || {
        let _busy = Busy::new(&inst);
        let mut run = Run::new(inst, folder, c);
        for line in rx {
            run.line(&line);
        }
        let _ = dtx.send(Ok(run.finish()));
    });
    Stream { lines: Some(tx), sent: 0, done: Some(drx), cancel, at: Instant::now() }
}

/// The `commands` written so far in a tool call's partial input (JSON
/// still being written), once its action is act; decoded as far as it goes.
pub fn partial_commands(partial: &str) -> Option<String> {
    let value_of = |key: &str| -> Option<&str> {
        let at = partial.find(key)? + key.len();
        let r = partial[at..].trim_start().strip_prefix(':')?.trim_start();
        r.strip_prefix('"')
    };
    if !value_of("\"action\"")?.starts_with("act\"") {
        return None;
    }
    let raw = value_of("\"commands\"")?;
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => {
                let Some(e) = chars.next() else { break };
                match e {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        if hex.len() < 4 {
                            break;
                        }
                        let Ok(n) = u32::from_str_radix(&hex, 16) else { break };
                        if (0xD800..0xDC00).contains(&n) {
                            // A pair: its second half, once it is written.
                            let next: String = chars.by_ref().take(6).collect();
                            let Some(lo) = next.strip_prefix("\\u").filter(|h| h.len() == 4).and_then(|h| u32::from_str_radix(h, 16).ok()) else { break };
                            out.extend(char::from_u32(0x10000 + ((n - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3FF)));
                        } else {
                            out.extend(char::from_u32(n));
                        }
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    Some(out)
}

/// Parses one or more `(x, y)` coordinate pairs from command arguments:
/// supports `X Y`, `X,Y`, or multiple batched pairs `X1,Y1 X2,Y2 ...` / `X1 Y1 X2 Y2 ...`.
pub fn parse_xy_points(args: &[String]) -> Result<Vec<(f64, f64)>, String> {
    let mut nums = Vec::new();
    for a in args {
        for part in a.split(',') {
            let p = part.trim().trim_matches(['(', ')']);
            if p.is_empty() {
                continue;
            }
            let v: f64 = p.parse().map_err(|_| format!("expected coordinates X,Y (got {a:?})"))?;
            nums.push(v);
        }
    }
    if nums.len() < 2 || nums.len() % 2 != 0 {
        return Err("expected coordinate pair(s): X,Y [X2,Y2 ...]".into());
    }
    Ok(nums.chunks_exact(2).map(|c| (c[0], c[1])).collect())
}

/// The `tool` call a reply is writing at block `index`, as (id, partial
/// input), when its commands may run as they come: only the tool's own call
/// (one made through LOAD runs once it is complete), and only when no call
/// before it in the reply but NOTE could change what it acts on.
pub fn streamable_for(blocks: &[Value], index: usize, tool: &str) -> Option<(String, String)> {
    let b = blocks.get(index)?;
    if b["type"] != "tool_call" || b["name"] != tool {
        return None;
    }
    if blocks[..index].iter().any(|e| e["type"] == "tool_call" && e["name"] != "NOTE") {
        return None;
    }
    Some((b["id"].as_str()?.to_string(), b["_oak_partial"].as_str()?.to_string()))
}

/// A BROWSER act call's input so far (`partial`, from the reply): its
/// complete commands start running in the conversation's browser, in order.
pub fn feed(conv: &str, call: &str, partial: &str, folder: &Path) {
    feed_now(conv, call, partial, folder);
}

fn feed_now(conv: &str, call: &str, partial: &str, folder: &Path) {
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
        let Some(inst) = get(conv).filter(|i| !i.is_closed()) else { return };
        streams.insert(call.to_string(), start(inst, folder.to_path_buf()));
    }
    let Some(s) = streams.get_mut(call) else { return };
    if let Some(tx) = &s.lines {
        for l in lines.iter().skip(s.sent) {
            let _ = tx.send(l.clone());
        }
    }
    s.sent = s.sent.max(lines.len());
}

/// BROWSER act, complete: the lines not run yet (all of them when nothing
/// streamed), then the plan's result.
pub fn run(conv: &str, call: &str, input: &Value, folder: &Path) -> Outcome {
    let lines = all_lines(input["commands"].as_str().unwrap_or(""));
    if lines.is_empty() {
        cancel(call);
        return Err("Give `commands`: the plan, one command per line.".into());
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
        let r = done.recv().unwrap_or_else(|_| Err("Fast browsing's run ended unexpectedly.".into()));
        STREAMS.lock().unwrap().remove(call);
        return r;
    }
    let inst = get(conv).ok_or(CLOSED)?;
    let _busy = Busy::new(&inst);
    let cancel = Arc::new(AtomicBool::new(false));
    STREAMS.lock().unwrap().insert(call.to_string(), Stream { lines: None, sent: 0, done: None, cancel: cancel.clone(), at: Instant::now() });
    let mut run = Run::new(inst, folder.to_path_buf(), cancel);
    for l in &lines {
        run.line(l);
    }
    let out = run.finish();
    STREAMS.lock().unwrap().remove(call);
    Ok(out)
}

/// Stops call `call`'s plan after the line it is on (the user sent a message,
/// or the call won't run). Whether it had started.
pub fn cancel(call: &str) -> bool {
    let mut streams = STREAMS.lock().unwrap();
    let Some(s) = streams.get_mut(call) else { return false };
    s.cancel.store(true, Ordering::SeqCst);
    // Closing its lines lets it end; a result nobody waits for is dropped.
    s.lines = None;
    if s.done.is_some() {
        streams.remove(call);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_keeps_quoted_newlines() {
        let (lines, rest, open) = frame("click 12\ntype \"Notes\" \"a\nb\"\nclick \"Sa");
        assert_eq!(lines, ["click 12", "type \"Notes\" \"a\nb\""]);
        assert_eq!(rest, "click \"Sa");
        assert!(open);
        let (lines, _, open) = frame("type 3 \"don't\"\nclick it's\n");
        assert_eq!(lines, ["type 3 \"don't\"", "click it's"]);
        assert!(!open);
        // Semicolon chaining splits outside quotes, but preserves JS eval and comments.
        let (lines, rest, open) = frame("click 1; type \"A\" \"x;y\"; click 2\neval \"a(); b();\"\n# note; keep");
        assert_eq!(lines, ["click 1", " type \"A\" \"x;y\"", " click 2", "eval \"a(); b();\""]);
        assert_eq!(rest, "# note; keep");
        assert!(!open);
        assert_eq!(parse_xy_points(&["100,200".into(), "300,400".into()]).unwrap(), vec![(100.0, 200.0), (300.0, 400.0)]);
        assert_eq!(parse_xy_points(&["10".into(), "20".into()]).unwrap(), vec![(10.0, 20.0)]);
    }

    #[test]
    fn splitting() {
        let (op, args, _) = split("- Click [12] x3").unwrap();
        assert_eq!((op.as_str(), args), ("click", vec!["12".to_string(), "x3".to_string()]));
        let (_, args, _) = split("click \"Edit\" near \"Theo Patel\"").unwrap();
        assert_eq!(args, ["Edit", "near", "Theo Patel"]);
        let (_, args, _) = split(r#"type "Bio" "say \"hi\"\nbye""#).unwrap();
        assert_eq!(unescape(&args[1]), "say \"hi\"\nbye");
        let (_, args, _) = split(r#"emulate timezone=Asia/Tokyo headers={"X-A":"b"} note="two words""#).unwrap();
        let f = fields(&args);
        assert_eq!(f["timezone"], "Asia/Tokyo");
        assert_eq!(f["headers"]["X-A"], "b");
        assert_eq!(f["note"], "two words");
        let (op, args, rest) = split("eval \"document.querySelector('a').href\"").unwrap();
        assert_eq!((op.as_str(), args.len()), ("eval", 1));
        assert_eq!(tokens(&rest).unwrap()[0], "document.querySelector('a').href");
        assert_eq!(split("# remember the total").unwrap().0, "#");
        assert!(split("   ").is_none());
    }

    #[test]
    fn partial_input() {
        assert_eq!(partial_commands(r#"{"action": "act", "commands": "click 1\ntype \"A\" \"x\u00e9"#).unwrap(), "click 1\ntype \"A\" \"xé");
        assert_eq!(partial_commands(r#"{"action":"act","commands":"look"}"#).unwrap(), "look");
        assert!(partial_commands(r#"{"action": "goto", "url": "x"}"#).is_none());
        assert!(partial_commands(r#"{"action": "act", "comm"#).is_none());
        assert_eq!(partial_commands(r#"{"action":"act","commands":"a\"#).unwrap(), "a");
        assert_eq!(partial_commands(r#"{"action":"act","commands":"\ud83d\ude00!"#).unwrap(), "😀!");
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(iso("date", "3/14/2026"), "2026-03-14");
        assert_eq!(iso("time", "2:30 pm"), "14:30");
        assert_eq!(iso("time", "12:05 am"), "00:05");
        assert_eq!(iso("date", "2026-03-14"), "2026-03-14");
    }

    /// A real browser (when there is one) runs plans: targets by label and
    /// row, typing, a drop-down and a date, find, an error ending a plan, a
    /// dialog answered beforehand, ids kept through a re-render, and a plan
    /// running line by line as its input streams in.
    #[test]
    #[ignore = "launches real Chromium"]
    fn runs_plans_on_a_real_page() {
        if find_browser().is_none() {
            eprintln!("no browser: skipped");
            return;
        }
        const PAGE: &str = r#"<title>Fast</title><h1>Contacts</h1>
<table><tr><th>Name</th><th>Action</th></tr>
<tr><td>Ana Lee</td><td><button onclick="edit('Ana Lee')">Edit</button></td></tr>
<tr><td>Theo Patel</td><td><button onclick="edit('Theo Patel')">Edit</button></td></tr></table>
<div id="form" hidden><label>Phone <input id="phone"></label> <label>Notes <textarea id="notes"></textarea></label>
<label>Kind <select id="kind"><option>Home</option><option>Work</option></select></label>
<input type="date" id="day" aria-label="Day"> <button onclick="save()">Save</button></div>
<p id="out"></p><button onclick="if (confirm('Sure?')) out.textContent = 'confirmed'">Delete all</button>
<script>function edit(n) { form.hidden = false; form.dataset.who = n; }
function save() { out.textContent = [form.dataset.who, phone.value, notes.value, kind.value, day.value].join(':'); }</script>"#;
        let dir = crate::temp_dir().join(format!("oak-fast-test-{}", std::process::id()));
        let ctx = egui::Context::default();
        let conv = format!("fast-test-{}", std::process::id());
        let inst = open_with(&conv, &ctx, dir.join("profile"), None, Default::default()).unwrap();
        inst.ready().unwrap();
        let folder = dir.clone();
        let act = |id: &str, commands: &str| -> String {
            let r = run(&conv, id, &json!({"commands": commands}), &folder).unwrap();
            let text = r[0]["text"].as_str().unwrap().to_string();
            println!("== {commands}\n{text}");
            text
        };
        let out = |inst: &Instance| inst.eval(&inst.ready().unwrap(), "out.textContent", CALL_TIMEOUT).unwrap().as_str().unwrap_or("").to_string();
        let encoded: String = PAGE.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let r = act("a", &format!("goto data:text/html,{encoded}\nlook"));
        assert!(r.contains("Ran 2 lines") && r.contains("\"Theo Patel\""), "{r}");
        assert!(r.contains("button \"Edit\"") && r.contains("(in: \"Theo Patel"), "identical controls say whose: {r}");

        let r = act("b", "click \"Edit\" near \"Theo Patel\"\ntype \"Phone\" \"+1 555 0100\"\ntype \"Notes\" \"a\\nb\"\nselect \"Kind\" \"work\"\ntype \"Day\" \"3/14/2026\"\nclick \"Save\"\nfind \"Theo Patel:\"");
        assert!(r.contains("Ran 7 lines") && r.contains("found: …"), "{r}");
        assert_eq!(out(&inst), "Theo Patel:+1 555 0100:a\nb:Work:2026-03-14");
        assert!(r.contains("select \"Kind\" options="), "a label without its options: {r}");

        let r = act("c", "click \"Nothing like this\"\nclick \"Save\"");
        assert!(r.contains("ERROR: no element matching") && r.contains("Not run (1 line): click \"Save\""), "{r}");

        let r = act("d", "dialog accept\nclick \"Delete all\"");
        assert!(r.contains("accepted the page's confirm dialog"), "{r}");
        assert_eq!(out(&inst), "confirmed");

        // The Save button's id, kept when the form is drawn again.
        let save = r.lines().find(|l| l.contains("button \"Save\"")).and_then(|l| l.trim().strip_prefix('[')).and_then(|l| l.split(']').next()).unwrap().to_string();
        act("e", "eval \"form.innerHTML = form.innerHTML; 1\"");
        act("f", &format!("click {save}"));
        assert!(out(&inst).starts_with("Theo Patel:"), "the redrawn Save kept id {save}");

        // Streaming: the first lines run while the rest is being written.
        let partial = r#"{"action": "act", "commands": "click \"Edit\" near \"Ana Lee\"\ntype \"Pho"#;
        feed_now(&conv, "s", partial, &folder);
        let t = Instant::now();
        while inst.eval(&inst.ready().unwrap(), "form.dataset.who", CALL_TIMEOUT).unwrap() != "Ana Lee" {
            assert!(t.elapsed() < Duration::from_secs(10), "the first line ran before the call was complete");
            std::thread::sleep(Duration::from_millis(50));
        }
        feed_now(&conv, "s", &(partial.to_string() + r#"ne\" \"42\"\nclick \"Sa"#), &folder);
        let r = act("s", "click \"Edit\" near \"Ana Lee\"\ntype \"Phone\" \"42\"\nclick \"Save\"");
        assert!(r.contains("Ran 3 lines"), "{r}");
        assert!(out(&inst).starts_with("Ana Lee:42:"), "{}", out(&inst));
        close(&conv);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn streaming_needs_its_own_call_first() {
        let call = |name: &str, partial: &str| json!({"type": "tool_call", "id": name, "name": name, "_oak_partial": partial});
        let blocks = vec![json!({"type": "text", "text": "x"}), call("NOTE", ""), call("BROWSER", "{\"action\":\"act\"")];
        assert!(streamable_for(&blocks, 2, "BROWSER").is_some());
        let blocks = vec![call("WRITE", ""), call("BROWSER", "{")];
        assert!(streamable_for(&blocks, 1, "BROWSER").is_none());
    }
}
