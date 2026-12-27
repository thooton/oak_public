//! Other computers: the Oaks on the same command center (its connection is
//! the command-center plugin's, as `remote.rs`'s), and the ones connected to
//! this one. Two computers connect when one asks and the person at the other
//! accepts; each may then start agents on the other and work them. The
//! command center keeps who accepted whom and passes calls only between
//! those; a computer is known there by a key only it has (`peers.json`).
//!
//! An agent on another computer runs in that computer's Oak, with its
//! accounts, models, prompt and tools. Here it is a conversation that
//! mirrors it (`Conversation::peer`), there one that says who started it
//! (`Conversation::from`); `agent::peer` has both ends. This file has the
//! stream, the calls, and what is known of each computer.

use crate::api;
use crate::store::{self, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

/// The command center itself, among the computers: sessions run there
/// (`crate::center_move`), but none of its own are to be asked for anything.
pub(crate) const CENTER: &str = "command-center";

const KEY_HEADER: &str = "X-Oak-Computer-Key";
/// Nothing heard for this long (pings come every 15 seconds): the stream is
/// dead.
const SILENCE: Duration = Duration::from_secs(40);
/// A call's whole time: longer than the command center waits for its answer.
const CALL: Duration = Duration::from_secs(75);

static ON: AtomicBool = AtomicBool::new(false);
/// Goes up whenever a computer comes, goes or changes.
static CHANGES: AtomicU64 = AtomicU64::new(0);
static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);
static OUT: LazyLock<Mutex<Option<mpsc::Sender<String>>>> = LazyLock::new(Mutex::default);
static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(|| Mutex::new(store::read_json(&file()).unwrap_or_default()));

/// How things stand between this computer and another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Link {
    #[default]
    #[serde(rename = "")]
    None,
    /// This one asked; the other hasn't answered.
    Asked,
    /// The other one asks.
    Asks,
    Linked,
}

/// Another computer on the command center.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub(crate) struct Computer {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) os: String,
    #[serde(default)]
    pub(crate) online: bool,
    #[serde(default)]
    pub(crate) link: Link,
}

#[derive(Default)]
struct State {
    on: bool,
    /// Why it isn't connected, when it failed.
    error: Option<String>,
    computers: Vec<Computer>,
    /// The computers asked something of now (connect, accept, disconnect).
    busy: Vec<String>,
}

/// A model another computer can run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PeerModel {
    pub(crate) id: String,
    pub(crate) name: String,
    /// `providers::Kind::id`.
    pub(crate) provider: String,
    #[serde(default)]
    pub(crate) efforts: Vec<String>,
}

/// What a connected computer says of itself: where it works and on what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct About {
    pub(crate) name: String,
    pub(crate) os: String,
    /// The folder, model and effort its own New screen has.
    pub(crate) folder: String,
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) effort: String,
    /// The folders its conversations used lately.
    pub(crate) folders: Vec<String>,
    pub(crate) models: Vec<PeerModel>,
}

/// `peers.json`: this computer's key, and what the connected ones said last
/// (so agents' tools don't change each time one goes off).
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    key: String,
    known: BTreeMap<String, About>,
}

/// Why a call failed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fail {
    /// It didn't get there (either computer is off, or not connected): worth
    /// trying again.
    Away(String),
    /// The other Oak refused it.
    No(String),
}

impl Fail {
    pub(crate) fn text(self) -> String {
        match self {
            Fail::Away(s) | Fail::No(s) => s,
        }
    }
}

fn file() -> std::path::PathBuf {
    store::dir().join("peers.json")
}

fn key() -> String {
    let mut kept = KEPT.lock().unwrap();
    if kept.key.is_empty() {
        kept.key = format!("{:032x}{:032x}", rand::random::<u128>(), rand::random::<u128>());
        let _ = store::write_private_json(&file(), &*kept);
    }
    kept.key.clone()
}

/// This computer's name, as other computers and phones see it.
pub(crate) fn computer_name() -> String {
    static NAME: LazyLock<String> = LazyLock::new(|| {
        let env = |k: &str| std::env::var(k).ok();
        let file = |p: &str| std::fs::read_to_string(p).ok();
        let run = || {
            // (A Mac has neither the variables nor the files.)
            if !cfg!(target_os = "macos") {
                return None;
            }
            std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        [env("COMPUTERNAME"), env("HOSTNAME"), file("/proc/sys/kernel/hostname"), file("/etc/hostname"), run()]
            .into_iter()
            .flatten()
            .map(|s| s.trim().trim_end_matches(".local").to_string())
            .find(|s| !s.is_empty())
            .unwrap_or_else(|| "Computer".into())
    });
    NAME.clone()
}

fn repaint() {
    if let Some(ctx) = crate::plugins::context() {
        ctx.request_repaint();
    }
}

fn changed() {
    CHANGES.fetch_add(1, Ordering::SeqCst);
    repaint();
}

pub(crate) fn changes() -> u64 {
    CHANGES.load(Ordering::SeqCst)
}

// -------------------------------------------------------- what is known

/// Whether Oak is on a command center with other computers to show.
pub(crate) fn connected() -> bool {
    STATE.lock().unwrap().on
}

pub(crate) fn error() -> Option<String> {
    STATE.lock().unwrap().error.clone()
}

/// The other computers: those asking first, then the connected ones.
pub(crate) fn computers() -> Vec<Computer> {
    let mut all = STATE.lock().unwrap().computers.clone();
    all.sort_by_key(|c| match c.link {
        Link::Asks => 0,
        Link::Linked if c.online => 1,
        Link::Linked => 2,
        Link::Asked => 3,
        Link::None => 4,
    });
    all
}

pub(crate) fn computer(id: &str) -> Option<Computer> {
    STATE.lock().unwrap().computers.iter().find(|c| c.id == id).cloned()
}

pub(crate) fn linked() -> Vec<Computer> {
    computers().into_iter().filter(|c| c.link == Link::Linked).collect()
}

pub(crate) fn is_linked(id: &str) -> bool {
    computer(id).is_some_and(|c| c.link == Link::Linked)
}

pub(crate) fn online(id: &str) -> bool {
    computer(id).is_some_and(|c| c.link == Link::Linked && c.online)
}

/// What a connected computer said of itself, last.
pub(crate) fn about(id: &str) -> Option<About> {
    KEPT.lock().unwrap().known.get(id).cloned()
}

/// The connected computers agents can be started on, each with what it said
/// of itself, whether or not it is on now.
pub(crate) fn for_agents() -> Vec<(String, About)> {
    #[cfg(test)]
    if !PRETENDS.get() {
        return vec![]; // (another test's)
    }
    if !ON.load(Ordering::SeqCst) {
        return vec![];
    }
    KEPT.lock().unwrap().known.iter().filter(|(id, _)| *id != CENTER).map(|(id, a)| (id.clone(), a.clone())).collect()
}

/// The connected computer an agent names (its name, or its id).
pub(crate) fn find(word: &str) -> Result<Computer, String> {
    let word = word.trim();
    let all: Vec<Computer> = linked().into_iter().filter(|c| c.id != CENTER).collect();
    let named: Vec<&Computer> = all.iter().filter(|c| c.name.eq_ignore_ascii_case(word) || (word.len() >= 8 && c.id.starts_with(word))).collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] if all.is_empty() => Err("No other computer is connected to this one: the user connects them on Oak's Home.".into()),
        [] => Err(format!("No connected computer is called {word}. Connected: {}.", all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", "))),
        many => Err(format!("Several connected computers are called {word}: give one's id instead: {}.", many.iter().map(|c| c.id.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

/// The models a connected computer has, of providers this Oak knows.
pub(crate) fn models(id: &str) -> Vec<api::Model> {
    let all = about(id).unwrap_or_default().models;
    all.into_iter().filter_map(|m| Some(api::Model { provider: crate::providers::Kind::from_id(&m.provider)?, id: m.id, name: m.name })).collect()
}

/// The name of a model a connected computer has.
pub(crate) fn model_name(id: &str) -> Option<String> {
    KEPT.lock().unwrap().known.values().flat_map(|a| &a.models).find(|m| m.id == id).map(|m| m.name.clone())
}

/// Asks a computer what it can run, off this thread.
pub(crate) fn refresh_about(id: &str) {
    let id = id.to_string();
    std::thread::spawn(move || {
        let Some(a) = call(&id, "about", json!({})).ok().and_then(|v| serde_json::from_value::<About>(v).ok()) else { return };
        let mut kept = KEPT.lock().unwrap();
        if is_linked(&id) && kept.known.get(&id) != Some(&a) {
            kept.known.insert(id, a);
            let _ = store::write_private_json(&file(), &*kept);
            drop(kept);
            changed();
        }
    });
}

pub(crate) fn busy(id: &str) -> bool {
    STATE.lock().unwrap().busy.iter().any(|b| b == id)
}

/// Asks computer `id` to connect, or accepts what it asked (`on`); or ends
/// the connection, declines, or takes the asking back.
pub(crate) fn connect(id: &str, on: bool) {
    let id = id.to_string();
    STATE.lock().unwrap().busy.push(id.clone());
    std::thread::spawn(move || {
        let method = if on { reqwest::Method::POST } else { reqwest::Method::DELETE };
        let done = request(method, &format!("/peers/links/{id}"), None, Duration::from_secs(20));
        STATE.lock().unwrap().busy.retain(|b| *b != id);
        if let Err(e) = done {
            crate::view::toast(crate::view::Tone::Bad, &e.text());
        }
        repaint();
    });
}

// -------------------------------------------------------------- connection

/// Takes up the settings: at the start, and when they change.
pub(crate) fn apply(s: &Settings) {
    ON.store(s.peers, Ordering::SeqCst);
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(connection);
    });
}

fn set_error(e: Option<String>) {
    let mut s = STATE.lock().unwrap();
    if s.error != e {
        s.error = e;
        drop(s);
        repaint();
    }
}

fn connection() {
    let mut wait = Duration::from_secs(1);
    loop {
        let center = crate::remote::center().filter(|_| ON.load(Ordering::SeqCst));
        let Some((url, token)) = center else {
            set_error(None);
            std::thread::sleep(Duration::from_millis(700));
            continue;
        };
        let started = Instant::now();
        let ended = stream(&url, &token);
        *OUT.lock().unwrap() = None;
        {
            let mut s = STATE.lock().unwrap();
            s.on = false;
            for c in &mut s.computers {
                c.online = false;
            }
            // (Only the connected ones are known of while off.)
            s.computers.retain(|c| c.link == Link::Linked);
        }
        changed();
        if started.elapsed() > Duration::from_secs(60) {
            wait = Duration::from_secs(1);
        }
        set_error(ended.err());
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(15));
    }
}

/// One stream: until it breaks, the switch goes off, or the command center
/// changes.
fn stream(url: &str, token: &str) -> Result<(), String> {
    let r = api::default_http()
        .get(format!("{url}/peers/stream"))
        .query(&[("name", computer_name().as_str()), ("os", std::env::consts::OS), ("sessions", "1")])
        .bearer_auth(token)
        .header(KEY_HEADER, key())
        .send()
        .map_err(|_| "The command center can't be reached.".to_string())?;
    match r.status().as_u16() {
        200 => {}
        404 => return Err("The command center is too old to connect computers; update it.".into()),
        401 | 403 => return Err("The command center doesn't take this computer's token.".into()),
        n => return Err(format!("The command center answered {n}.")),
    }
    let (lines, heard) = mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(r).lines() {
            let Ok(l) = l else { break };
            if lines.send(l).is_err() {
                break; // (given up on)
            }
        }
    });
    let (out, queue) = mpsc::channel::<String>();
    *OUT.lock().unwrap() = Some(out);
    std::thread::spawn(move || send_out(queue));
    let mut last = Instant::now();
    loop {
        if !ON.load(Ordering::SeqCst) || crate::remote::center().is_none_or(|c| c.0 != url || c.1 != token) {
            return Ok(());
        }
        match heard.recv_timeout(Duration::from_millis(300)) {
            Ok(l) => {
                last = Instant::now();
                take(&l);
            }
            Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() < SILENCE => {}
            Err(_) => return Ok(()),
        }
    }
}

/// Sends the answers of `queue`, those waiting together in one request.
fn send_out(queue: mpsc::Receiver<String>) {
    while let Ok(first) = queue.recv() {
        let mut body = first;
        while body.len() < 4 << 20 {
            let Ok(l) = queue.try_recv() else { break };
            body.push('\n');
            body += &l;
        }
        for attempt in 0..3u64 {
            match request(reqwest::Method::POST, "/peers/push", Some(body.clone()), Duration::from_secs(60)) {
                Err(Fail::Away(_)) => std::thread::sleep(Duration::from_millis(200 << attempt)),
                _ => break,
            }
        }
    }
}

/// A line from the command center.
fn take(line: &str) {
    let Ok(mut v) = serde_json::from_str::<Value>(line) else { return };
    match v["t"].as_str() {
        Some("peers") => {
            if let Ok(list) = serde_json::from_value::<Vec<Computer>>(v["peers"].take()) {
                set_computers(list);
            }
        }
        Some("call") => {
            let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
            let (id, from, name) = (s("id"), s("from"), s("m"));
            let with = v["p"].take();
            std::thread::spawn(move || {
                let said = match computer(&from).filter(|c| c.link == Link::Linked) {
                    Some(c) => std::panic::catch_unwind(|| crate::agent::peer::asked(&c, &name, with)).unwrap_or_else(|_| Err("Oak couldn't do that.".into())),
                    None => Err("The computers aren't connected to each other.".into()),
                };
                let line = match said {
                    Ok(v) => json!({"answer": id, "ok": v}),
                    Err(e) => json!({"answer": id, "error": e}),
                };
                if let Some(out) = &*OUT.lock().unwrap() {
                    let _ = out.send(line.to_string());
                }
            });
        }
        _ => {}
    }
}

/// The computers there are now: what is new about them is told, and those
/// no longer connected lose what they had running here.
fn set_computers(list: Vec<Computer>) {
    use crate::view::{Tone, toast};
    let was = {
        let mut s = STATE.lock().unwrap();
        s.on = true;
        s.error = None;
        std::mem::replace(&mut s.computers, list.clone())
    };
    let before = |id: &str| was.iter().find(|c| c.id == id);
    for c in &list {
        let old = before(&c.id);
        let link = old.map(|o| o.link).unwrap_or_default();
        if c.link == Link::Asks && link != Link::Asks {
            toast(Tone::Accent, &format!("{} asks to connect. Answer on Home.", c.name));
        }
        if c.link == Link::Linked && link == Link::Asked {
            toast(Tone::Good, &format!("{} accepted: agents can run there now.", c.name));
        }
        if c.link == Link::Linked && c.online && !old.is_some_and(|o| o.online && o.link == Link::Linked) {
            refresh_about(&c.id);
            crate::agent::peer::follow(&c.id);
        }
    }
    let kept = {
        let mut kept = KEPT.lock().unwrap();
        let n = kept.known.len();
        kept.known.retain(|id, _| list.iter().any(|c| c.id == *id && c.link == Link::Linked));
        if kept.known.len() != n {
            let _ = store::write_private_json(&file(), &*kept);
        }
        list.iter().filter(|c| c.link == Link::Linked).map(|c| c.id.clone()).collect::<Vec<_>>()
    };
    crate::agent::peer::only_linked(&kept);
    changed();
}

// ------------------------------------------------------------------- calls

/// A request to the command center about what is this computer's there
/// (`center_move`'s files), with its key.
pub(crate) fn raw_request(method: reqwest::Method, path: &str, body: Option<Vec<u8>>, from: Option<u64>, timeout: Duration) -> Result<reqwest::blocking::Response, Fail> {
    let (url, token) = crate::remote::center().ok_or_else(|| Fail::Away("There is no command center.".into()))?;
    let mut r = api::default_http().request(method, format!("{url}{path}")).bearer_auth(token).header(KEY_HEADER, key()).timeout(timeout);
    if let Some(b) = body {
        r = r.header("Content-Type", "application/octet-stream").body(b);
    }
    if let Some(at) = from {
        r = r.header("Range", format!("bytes={at}-"));
    }
    r.send().map_err(|_| Fail::Away("The command center can't be reached.".to_string()))
}

fn request(method: reqwest::Method, path: &str, body: Option<String>, timeout: Duration) -> Result<Value, Fail> {
    let (url, token) = crate::remote::center().ok_or_else(|| Fail::Away("There is no command center.".into()))?;
    let mut r = api::default_http().request(method, format!("{url}{path}")).bearer_auth(token).header(KEY_HEADER, key()).timeout(timeout);
    if let Some(b) = body {
        r = r.header("Content-Type", "application/json").body(b);
    }
    let away = |_| Fail::Away("The command center can't be reached.".to_string());
    let r = r.send().map_err(away)?;
    let status = r.status().as_u16();
    let v: Value = serde_json::from_slice(&r.bytes().map_err(away)?).unwrap_or_default();
    match status {
        200..=299 => Ok(v),
        _ => {
            let why = v["error"].as_str().map_or_else(|| format!("The command center answered {status}."), str::to_string);
            // (422: the other Oak's own no; 413: it never will take it.)
            Err(if matches!(status, 422 | 413) { Fail::No(why) } else { Fail::Away(why) })
        }
    }
}

/// Asks connected computer `to` for `m`, and waits for its answer: never on
/// the window's thread.
pub(crate) fn call(to: &str, m: &str, p: Value) -> Result<Value, Fail> {
    #[cfg(test)]
    if let Some(r) = crate::agent::peer::tests::called(to, m, &p) {
        return r;
    }
    request(reqwest::Method::POST, "/peers/call", Some(json!({"to": to, "m": m, "p": p}).to_string()), CALL)
}

#[cfg(test)]
thread_local!(static PRETENDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// For tests: `list` as the computers there are.
#[cfg(test)]
pub(crate) fn pretend(list: Vec<Computer>, known: Vec<(String, About)>) {
    PRETENDS.set(true);
    let mut s = STATE.lock().unwrap();
    s.on = true;
    s.computers = list;
    ON.store(true, Ordering::SeqCst);
    KEPT.lock().unwrap().known = known.into_iter().collect();
}

/// For tests: something changed.
#[cfg(test)]
pub(crate) fn bump() {
    CHANGES.fetch_add(1, Ordering::SeqCst);
}
