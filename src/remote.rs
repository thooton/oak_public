//! Remote control: Oak on a phone. While the switch in Settings is on, Oak
//! keeps a stream open to the command center (its connection is the
//! command-center plugin's, shared under "command-center"), which hands it
//! what the phones ask and passes on what they are told; the web app is the
//! command center's (`/app/`). Everything runs here: a phone only shows it.
//!
//! What a phone asks is a call by name (`call`), answered on a thread of its
//! own, or on the window's when it needs the app (`App::run_remote`, as the
//! OAK kit's `run_asked`). A conversation it has open is watched (`watch`):
//! what changed of its rows goes out as it changes, streaming text as what
//! was added to it.
//!
//! Who may reach this computer is the command center's to check: each
//! phone's token is made here (Settings) and is for this computer only
//! (`Settings::remote_id`).
//!
//! A phone on the same network is talked to directly once the command center
//! has introduced it (`direct`).
//!
//! Notifications on the phones are sent by a command of their own, which
//! needs no running Oak (`notify`).

mod direct;
pub(crate) mod notify;

use super::*;
use crate::peers::computer_name;
use crate::transcript::phone::{self, Key};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, OnceLock, mpsc};

/// The connection the command-center plugin shares.
pub(crate) const SHARED: &str = "command-center";
/// What plugins read of this (the music plugin): {"computer", "on"}.
pub(crate) const SHARED_REMOTE: &str = "remote-control";
/// Nothing heard for this long (pings come every 15 seconds): the stream is
/// dead.
const SILENCE: Duration = Duration::from_secs(40);
/// How often an open conversation is looked at.
const LOOK: Duration = Duration::from_millis(70);
/// Messages sent at a time, as a conversation opens and scrolling back.
const PAGE: usize = 60;
/// The longest side of a picture sent to a phone.
const EDGE: u32 = 1600;

static ON: AtomicBool = AtomicBool::new(false);
static ID: Mutex<String> = Mutex::new(String::new());
static STATE: Mutex<State> = Mutex::new(State::Off);
static OUT: LazyLock<Mutex<Option<mpsc::Sender<String>>>> = LazyLock::new(Mutex::default);
static ASKED: Mutex<Vec<Asked>> = Mutex::new(vec![]);
/// The phones that are on, each with the conversation it has open.
static PHONES: LazyLock<Mutex<HashMap<String, Option<Open>>>> = LazyLock::new(Mutex::default);
/// When a phone last had each conversation open: a phone that locks or loses
/// its connection is gone from PHONES, and is often back a moment later.
static OPENED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
/// A conversation worked in from a phone or another computer counts as still
/// in use for this long after it last was.
pub(crate) const LATELY: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, PartialEq)]
pub(crate) enum State {
    Off,
    /// The command-center plugin has no connection to share.
    Unpaired,
    Connecting,
    On,
    Failed(String),
}

struct Asked {
    name: String,
    with: Value,
    answer: mpsc::Sender<Result<Value, String>>,
}

/// A conversation a phone has open: `view` tells one opening from the next.
struct Open {
    conv: String,
    view: String,
    from: usize,
    n: u64,
    sent: BTreeMap<Key, Value>,
    state: Value,
    rev: u64,
}

// -------------------------------------------------------------- connection

pub(crate) fn center() -> Option<(String, String)> {
    let v = plugins::shared(SHARED)?;
    Some((v["url"].as_str()?.trim_end_matches('/').to_string(), v["token"].as_str()?.to_string()))
}

/// The web app's address.
pub(crate) fn address() -> Option<String> {
    let url = center()?.0;
    Some(format!("{}/app/", url.strip_suffix("/command").unwrap_or(&url)))
}

pub(crate) fn state() -> State {
    STATE.lock().unwrap().clone()
}

fn set_state(s: State) {
    let mut now = STATE.lock().unwrap();
    if *now != s {
        *now = s;
        if let Some(ctx) = plugins::context() {
            ctx.request_repaint();
        }
    }
}

/// Takes up the settings: at the start, and when they change.
pub(crate) fn apply(s: &Settings) {
    *ID.lock().unwrap() = s.remote_id.clone();
    ON.store(s.remote && !s.remote_id.is_empty(), Ordering::SeqCst);
    plugins::share_value(SHARED_REMOTE, (!s.remote_id.is_empty()).then(|| json!({"computer": s.remote_id, "on": s.remote})));
    if s.remote {
        static STARTED: std::sync::Once = std::sync::Once::new();
        STARTED.call_once(|| {
            std::thread::spawn(connect);
            std::thread::spawn(watch);
        });
    }
}

/// Keeps the stream open while Remote control is on.
fn connect() {
    let mut wait = Duration::from_secs(1);
    loop {
        if !ON.load(Ordering::SeqCst) {
            set_state(State::Off);
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        let Some((url, token)) = center() else {
            set_state(State::Unpaired);
            std::thread::sleep(Duration::from_secs(1));
            continue;
        };
        if state() != State::On && !matches!(state(), State::Failed(_)) {
            set_state(State::Connecting);
        }
        let started = Instant::now();
        let ended = stream(&url, &token);
        *OUT.lock().unwrap() = None;
        PHONES.lock().unwrap().clear();
        if !ON.load(Ordering::SeqCst) {
            continue;
        }
        if started.elapsed() > Duration::from_secs(60) {
            wait = Duration::from_secs(1);
        }
        match ended {
            Ok(()) => set_state(State::Connecting),
            Err(e) => set_state(State::Failed(e)),
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(Duration::from_secs(15));
    }
}

/// One stream: until it breaks, the switch goes off, or the connection
/// changes.
fn stream(url: &str, token: &str) -> Result<(), String> {
    let id = ID.lock().unwrap().clone();
    let r = api::default_http()
        .get(format!("{url}/remote/host"))
        .query(&[("computer", id.as_str()), ("name", &computer_name())])
        .bearer_auth(token)
        .send()
        .map_err(|_| "The command center can't be reached.".to_string())?;
    match r.status().as_u16() {
        200 => {}
        404 => return Err("The command center is too old for Remote control; update it.".into()),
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
    let post = format!("{url}/remote/host?computer={id}");
    let key = token.to_string();
    std::thread::spawn(move || send_out(&post, &key, queue));
    set_state(State::On);
    {
        let (url, token) = (url.to_string(), token.to_string());
        std::thread::spawn(move || notify::keep(&url, &token, &id));
    }
    let mut last = Instant::now();
    loop {
        if !ON.load(Ordering::SeqCst) || center().is_none_or(|c| c.0 != url || c.1 != token) {
            tell(json!({"bye": true}));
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

/// Sends the lines of `queue`, those waiting together in one request.
fn send_out(url: &str, token: &str, queue: mpsc::Receiver<String>) {
    while let Ok(first) = queue.recv() {
        let mut body = first;
        while body.len() < 4 << 20 {
            let Ok(l) = queue.try_recv() else { break };
            body.push('\n');
            body += &l;
        }
        for attempt in 0..3u64 {
            let sent = api::default_http().post(url).bearer_auth(token).body(body.clone()).timeout(Duration::from_secs(60)).send();
            if sent.is_ok_and(|r| r.status().is_success()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200 << attempt));
        }
    }
}

fn tell(line: Value) {
    if let Some(out) = &*OUT.lock().unwrap() {
        let _ = out.send(line.to_string());
    }
}

/// A line from the command center.
fn take(line: &str) {
    let Ok(mut v) = serde_json::from_str::<Value>(line) else { return };
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let client = s("client");
    match v["t"].as_str() {
        Some("gone") => {
            PHONES.lock().unwrap().remove(&client);
        }
        Some("call") => {
            let (id, name) = (s("id"), s("m"));
            let with = v["p"].take();
            std::thread::spawn(move || {
                let mut said = answered(&client, &name, with);
                said["answer"] = json!(id);
                tell(said);
            });
        }
        _ => {}
    }
}

/// Tells one phone something, by the shortest way there is.
fn tell_phone(client: &str, event: Value) {
    if !direct::say(client, &json!({"event": event})) {
        tell(json!({"to": client, "event": event}));
    }
}

// ------------------------------------------------------------------- calls

type Said = Result<Value, String>;

/// What a call comes to: {"ok"} or {"error"}. One with a key ("_k") that
/// comes again, as the phone does when it lost the direct way before the
/// answer, isn't done again: it gets the same answer.
fn answered(client: &str, name: &str, with: Value) -> Value {
    const KEEP: Duration = Duration::from_secs(60);
    static DONE: LazyLock<Mutex<HashMap<String, (Instant, Arc<OnceLock<Said>>)>>> = LazyLock::new(Mutex::default);
    let key = with["_k"].as_str().map(|k| format!("{client} {k}"));
    let work = || std::panic::catch_unwind(|| call(client, name, with)).unwrap_or_else(|_| Err("Oak couldn't do that.".into()));
    let said = match key {
        Some(key) => {
            let once = {
                let mut done = DONE.lock().unwrap();
                done.retain(|_, (at, _)| at.elapsed() < KEEP);
                done.entry(key).or_insert_with(|| (Instant::now(), Arc::default())).1.clone()
            };
            once.get_or_init(work).clone()
        }
        None => work(),
    };
    match said {
        Ok(v) => json!({"ok": v}),
        Err(e) => json!({"error": e}),
    }
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn session(with: &Value) -> Result<Session, String> {
    agent::find_session(with["id"].as_str().unwrap_or("")).ok_or_else(|| "That conversation is gone.".to_string())
}

fn key(v: &Value) -> Result<Key, String> {
    match (v[0].as_u64(), v[1].as_u64()) {
        (Some(a), Some(b)) => Ok((a as usize, b as usize)),
        _ => Err("Which one?".into()),
    }
}

/// What a phone attached, as the message box would hold it.
fn attachments(with: &Value) -> Result<Vec<Value>, String> {
    use base64::Engine;
    let mut out = vec![];
    for f in with["files"].as_array().into_iter().flatten() {
        let name: String = text(f, "name").chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
        let name = if name.trim_matches(['.', ' ']).is_empty() { "file".into() } else { name };
        let bytes = base64::engine::general_purpose::STANDARD.decode(text(f, "data")).map_err(|_| format!("{name} came broken."))?;
        // Kept, as the agent may want the file itself.
        let folder = store::dir().join("phone-files").join(api::now_ms().to_string());
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let path = folder.join(&name);
        std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
        out.push(transcript::file_block(&path, &bytes)?);
    }
    Ok(out)
}

/// Sends what was written, or does it when it is a command (/goal, /swarm).
fn send(s: &Session, words: String, files: Vec<Value>, later: bool) -> Result<(), String> {
    use crate::composer::{Slash, slash};
    let Some((cmd, rest)) = slash(&words) else {
        if later { s.send_later(words, files) } else { s.send(words, files) }
        return Ok(());
    };
    if rest.is_empty() {
        return Err(match cmd {
            Slash::Goal => "Write the goal after /goal".into(),
            Slash::Swarm => "Write the task after /swarm".into(),
        });
    }
    let refused = {
        let c = s.conv.lock().unwrap();
        match cmd {
            Slash::Goal if c.freebuff_native() => Some(agent::FREEBUFF_NATIVE_GOAL.to_string()),
            Slash::Goal if c.mini_swe => Some("Mini SWE doesn't use goals".into()),
            Slash::Goal => c.chat.then(|| "A chat has no goals".to_string()),
            Slash::Swarm => agent::swarm::refuses(&c),
        }
    };
    if let Some(why) = refused {
        return Err(why);
    }
    s.command(match cmd {
        Slash::Goal => Command::Goal(rest.to_string(), false),
        Slash::Swarm => Command::Swarm(rest.to_string()),
    });
    if !files.is_empty() {
        s.send(String::new(), files);
    }
    Ok(())
}

fn data(kind: &str, bytes: &[u8]) -> Value {
    use base64::Engine;
    json!({"type": kind, "data": base64::engine::general_purpose::STANDARD.encode(bytes)})
}

/// Answers a phone's call.
fn call(client: &str, name: &str, with: Value) -> Result<Value, String> {
    let done = Ok(json!(true));
    match name {
        "direct" if with["off"] == true => {
            direct::close(client);
            done
        }
        "direct" => direct::answer(client, &text(&with, "sdp")).map(Value::String),
        "chat.open" => {
            let s = session(&with)?;
            let mut o = Open { conv: text(&with, "id"), view: text(&with, "view"), from: usize::MAX, n: 0, sent: BTreeMap::new(), state: Value::Null, rev: 0 };
            let first = look(&s, &mut o, true).unwrap_or_default();
            let mut phones = PHONES.lock().unwrap();
            phones.insert(client.to_string(), Some(o));
            Ok(first)
        }
        "chat.close" => {
            if let Some(o) = PHONES.lock().unwrap().get_mut(client) {
                *o = None;
            }
            done
        }
        "chat.earlier" => {
            let s = session(&with)?;
            let mut phones = PHONES.lock().unwrap();
            let o = phones.get_mut(client).and_then(Option::as_mut).filter(|o| o.view == text(&with, "view")).ok_or("It isn't open any more.")?;
            let to = o.from;
            o.from = to.saturating_sub(PAGE);
            let mut c = s.conv.lock().unwrap();
            if c.messages.base() > o.from {
                c.messages.load_from(o.from);
            }
            let l = s.live.lock().unwrap();
            let rows: Vec<(Key, Value)> = phone::items(&c, &l, o.from).into_iter().filter(|(k, _)| k.0 < to).collect();
            let out = json!({"set": rows.iter().map(|(k, v)| json!([k.0, k.1, v])).collect::<Vec<_>>(), "more": o.from > 0});
            o.sent.extend(rows);
            Ok(out)
        }
        "chat.step" => {
            let s = session(&with)?;
            let key = key(&with["k"])?;
            let mut c = s.conv.lock().unwrap();
            if key.0 < c.messages.base() {
                c.messages.load_from(key.0);
            }
            let l = s.live.lock().unwrap();
            phone::step(&c, &l, key)
        }
        "chat.image" => {
            let s = session(&with)?;
            let found = {
                let c = s.conv.lock().unwrap();
                let l = s.live.lock().unwrap();
                phone::image(&c, &l, &text(&with, "p"), EDGE)
            };
            let (kind, bytes) = found.ok_or("The picture isn't there any more.")?;
            Ok(data(&kind, &bytes))
        }
        // A file a reply links to or shows, or one that file needs.
        "chat.file" => {
            let folder = session(&with)?.conv.lock().unwrap().folder.clone();
            let (path, kind, bytes) = phone::file(&folder, &text(&with, "by"), &text(&with, "path"), with["part"] == true)?;
            let mut out = data(kind, &bytes);
            out["path"] = json!(path.display().to_string());
            out["name"] = json!(path.file_name().map(|n| n.to_string_lossy().into_owned()));
            Ok(out)
        }
        "chat.send" => {
            let s = session(&with)?;
            send(&s, text(&with, "text").trim().to_string(), attachments(&with)?, with["later"] == true)?;
            done
        }
        "chat.pause" => {
            let s = session(&with)?;
            if with["on"] == true {
                s.request_pause();
            } else {
                s.set_paused(false);
            }
            done
        }
        "chat.stop" => {
            session(&with)?.ultrapause();
            done
        }
        "chat.unqueue" => {
            session(&with)?.unqueue(with["q"].as_u64().unwrap_or(0));
            done
        }
        "chat.effort" => {
            session(&with)?.command(Command::Effort(text(&with, "effort")));
            done
        }
        "chat.model" => {
            let provider = providers::Kind::from_id(&text(&with, "provider")).ok_or("Oak doesn't know that provider.")?;
            session(&with)?.command(Command::Model(provider, text(&with, "model")));
            done
        }
        "chat.goal" => {
            let s = session(&with)?;
            match with["paused"].as_bool() {
                Some(on) => s.set_goal_paused(on),
                None => s.command(Command::Goal(text(&with, "goal"), with["endless"] == true)),
            }
            done
        }
        "chat.revert" => {
            let s = session(&with)?;
            let (m, b) = key(&with["r"])?;
            let was = s.conv.lock().unwrap().messages.read_range(m, m + 1).first().map(|m| m["content"][b].clone()).filter(|b| !b.is_null()).ok_or("That message isn't there any more.")?;
            s.revert(m, b, was);
            done
        }
        "chat.answer" => {
            answer(&session(&with)?, &with)?;
            done
        }
        "chat.approve" => {
            let choice = with["choice"].as_u64().map(|i| i as usize);
            if !crate::approval::answer(&text(&with, "id"), choice, with["always"] == true) {
                return Err("That was answered already.".into());
            }
            done
        }
        // What a phone hears, answered with the words so far.
        "dictate.hear" => {
            use base64::Engine;
            let sound = base64::engine::general_purpose::STANDARD.decode(text(&with, "data")).map_err(|_| "The sound came broken.")?;
            let (live, ended) = crate::dictation::phone::hear(&text(&with, "d"), with["at"].as_u64().unwrap_or(0) as usize, &sound, with["last"] == true)?;
            Ok(json!({"words": live.words(), "note": live.note, "end": ended, "error": live.end.and_then(Result::err)}))
        }
        "dictate.drop" => {
            crate::dictation::phone::drop_it(&text(&with, "d"));
            done
        }
        "wallpaper" => {
            let file = text(&with, "file");
            let w = crate::wallpaper::list().into_iter().find(|w| w.file == file).ok_or("No such wallpaper.")?;
            let bytes = std::fs::read(crate::wallpaper::folder().join(&w.file)).map_err(|e| e.to_string())?;
            let (kind, bytes) = phone::shrink(bytes, EDGE).ok_or("It can't be read.")?;
            Ok(data(&kind, &bytes))
        }
        // A video's own link, for the music on the phone (`remote_music.go`).
        "music.link" => {
            let hook = plugins::parts().hooks.iter().find(|h| h.of.0 == "music").ok_or("The music plugin isn't here.")?;
            hook.act("link", &with).map(Value::String)
        }
        _ => {
            if name == "hello" {
                PHONES.lock().unwrap().entry(client.to_string()).or_default();
            }
            let (answer, said) = mpsc::channel();
            ASKED.lock().unwrap().push(Asked { name: name.into(), with, answer });
            wake();
            said.recv_timeout(Duration::from_secs(25)).unwrap_or_else(|_| Err("Oak's window didn't answer.".into()))
        }
    }
}

fn wake() {
    if let Some(ctx) = plugins::context() {
        ctx.request_repaint();
    }
}

/// The user's answers to the questions a conversation asks (or that they
/// skipped them).
fn answer(s: &Session, with: &Value) -> Result<(), String> {
    let mut l = s.live.lock().unwrap();
    let a = l.ask.as_mut().ok_or("Those questions were answered already.")?;
    if a.questions.first().map(|q| q.text.as_str()) != with["first"].as_str() {
        return Err("Oak asks something else now.".into());
    }
    if with["skip"] == true {
        a.skipped = true;
    } else {
        for i in 0..a.questions.len() {
            let given = &with["answers"][i];
            for o in 0..a.picked[i].len() {
                a.picked[i][o] = given["picked"].as_array().is_some_and(|p| p.iter().any(|x| x.as_u64() == Some(o as u64)));
            }
            let other = text(given, "other");
            a.other[i] = (other.clone(), !other.trim().is_empty());
        }
        if !a.ready() {
            return Err("Some questions have no answer yet.".into());
        }
        a.sent = true;
    }
    let apart = l.ask.take_if(|a| a.background);
    drop(l);
    if let Some(a) = apart {
        s.answer_questions(a);
    }
    wake();
    Ok(())
}

// ---------------------------------------------------- an open conversation

/// Whether a phone has conversation `id` open, or had it open lately.
pub(crate) fn opened_lately(id: &str) -> bool {
    OPENED.lock().unwrap().get(id).is_some_and(|at| at.elapsed() < LATELY)
}

/// Looks at the conversations phones have open, and tells them what changed.
fn watch() {
    loop {
        std::thread::sleep(LOOK);
        let mut phones = PHONES.lock().unwrap();
        if phones.is_empty() {
            drop(phones);
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        for (client, open) in phones.iter_mut() {
            let Some(o) = open else { continue };
            match agent::find_session(&o.conv) {
                Some(s) => {
                    OPENED.lock().unwrap().insert(o.conv.clone(), Instant::now());
                    if let Some(news) = look(&s, o, false) {
                        tell_phone(client, news);
                    }
                }
                None => {
                    tell_phone(client, json!({"chat": o.conv, "view": o.view, "gone": true}));
                    *open = None;
                }
            }
        }
        drop(phones);
        // The list is the window's to make: it is asked once a second.
        static LISTED: Mutex<Option<Instant>> = Mutex::new(None);
        let mut listed = LISTED.lock().unwrap();
        if listed.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            *listed = Some(Instant::now());
            wake();
        }
    }
}

/// What changed of `o` since it was last looked at (all of it the `first`
/// time); None for nothing.
fn look(s: &Session, o: &mut Open, first: bool) -> Option<Value> {
    let mut c = s.conv.lock().unwrap();
    let mut l = s.live.lock().unwrap();
    let rev = c.rev();
    let state = state_of(&c, &l);
    let same = rev == o.rev && !l.busy;
    if !first && same && state == o.state {
        return None;
    }
    let mut out = json!({"chat": o.conv, "view": o.view});
    if first || !same {
        if first {
            o.from = c.messages.len().saturating_sub(PAGE);
        }
        if o.from > c.messages.len() {
            o.from = 0; // reverted to before what was shown
        }
        // (Let go of while no window shows it.)
        if c.messages.base() > o.from {
            c.messages.load_from(o.from);
        }
        if l.shown.is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(2)) {
            l.shown = Some((Instant::now(), o.from));
        }
        let now: BTreeMap<Key, Value> = phone::items(&c, &l, o.from).into_iter().collect();
        let (mut set, mut add) = (vec![], vec![]);
        for (k, v) in &now {
            match o.sent.get(k) {
                Some(was) if was == v => {}
                Some(was) if v["t"] == "a" && was["t"] == "a" && added(was, v).is_some() => add.push(json!([k.0, k.1, added(was, v)])),
                _ => set.push(json!([k.0, k.1, v])),
            }
        }
        let del: Vec<Value> = o.sent.keys().filter(|k| !now.contains_key(k)).map(|k| json!([k.0, k.1])).collect();
        for (k, v) in [("set", set), ("add", add), ("del", del)] {
            if !v.is_empty() {
                out[k] = json!(v);
            }
        }
        o.sent = now;
        o.rev = c.rev();
    }
    if state != o.state {
        out["state"] = state.clone();
        o.state = state;
    }
    if first {
        out["more"] = json!(o.from > 0);
    } else if out.as_object().is_some_and(|m| m.len() == 2) {
        return None;
    }
    o.n += 1;
    out["n"] = json!(o.n);
    Some(out)
}

/// What a reply's text grew by, when nothing else of it changed.
fn added(was: &Value, now: &Value) -> Option<String> {
    let more = now["x"].as_str()?.strip_prefix(was["x"].as_str()?)?;
    (was["at"] == now["at"] && was["tps"] == now["tps"] && was["end"] == now["end"]).then(|| more.to_string())
}

/// What stands around a conversation's rows: its title, what Oak is doing,
/// the questions, the queue, and the row under the message box.
fn state_of(c: &Conversation, l: &agent::Live) -> Value {
    let paused = l.pause_settled(c.paused);
    let m = crate::workbench_composer::Meter::of_conv(c);
    let status = if !l.busy && !c.paused && !l.pause_queued {
        Value::Null
    } else if paused {
        json!(if l.ultra || c.stopped { "Stopped" } else { "Paused" })
    } else if l.status.is_empty() || l.status == "Paused" {
        json!("Pausing")
    } else {
        json!(crate::workbench_work::words(&l.status))
    };
    json!({
        "title": if c.title.is_empty() { "Untitled" } else { &c.title },
        "busy": l.busy, "paused": paused, "pausing": l.pause_queued && !paused, "status": status,
        "tokens": l.tokens.0 + l.tokens.1,
        "error": l.error,
        "queued": l.queued.iter().map(|q| json!({"q": q.id, "x": q.text, "files": q.images.len(), "steered": q.steered, "later": q.later})).collect::<Vec<_>>(),
        "ask": l.ask.as_ref().filter(|a| !a.sent && !a.skipped).map(|a| json!({
            "background": a.background,
            "questions": a.questions.iter().map(|q| json!({"x": q.text, "options": q.options, "about": q.descriptions, "multiple": q.multiple})).collect::<Vec<_>>(),
        })),
        "approve": crate::approval::pending(&c.id),
        "model": api::model_name(&c.model), "model_id": c.model, "provider": c.provider().id(),
        "effort": c.effort, "efforts": agent::efforts(&c.model),
        "used": m.used, "of": m.of, "cached": m.cached, "spent": (m.spent > 0.0).then(|| openrouter::dollars(m.spent)),
        "goal": c.goal, "goal_paused": c.goal_paused, "goal_endless": c.goal_endless,
        "limit": c.limit_wait,
        "folder": if c.chat { "Chat".into() } else if crate::workbench_new::is_own_folder(&c.folder) { "No folder".into() } else { c.folder.display().to_string() },
        "phone": c.phone, "chat": c.chat,
        "meters": serde_json::to_value(&c.meters).unwrap_or_default(),
        "sub": c.parent.is_some(),
    })
}

// ---------------------------------------------------------------- the app's

/// The list as the phones last had it, and how many changes ago.
#[derive(Default)]
pub(crate) struct Listed {
    n: u64,
    rows: BTreeMap<String, Value>,
    look: Value,
    at: Option<Instant>,
}

fn css(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

#[oak_macros::by_module]
impl App {
    /// What phones asked that needs the app, and what changed of the list.
    /// Runs every frame, shown or not.
    pub(crate) fn run_remote(&mut self, ctx: &egui::Context) {
        let asked = std::mem::take(&mut *ASKED.lock().unwrap());
        for a in asked {
            let _ = a.answer.send(self.remote_call(ctx, &a.name, &a.with));
        }
        if self.remote_list.at.is_none_or(|t| t.elapsed() > Duration::from_millis(700)) && !PHONES.lock().unwrap().is_empty() {
            self.remote_news();
        }
    }

    /// Tells the phones what changed of the list and the look.
    fn remote_news(&mut self) {
        let rows = self.remote_rows();
        let look = self.remote_look();
        let l = &mut self.remote_list;
        l.at = Some(Instant::now());
        let set: Vec<&Value> = rows.iter().filter(|(id, v)| l.rows.get(*id) != Some(v)).map(|(_, v)| v).collect();
        let del: Vec<&String> = l.rows.keys().filter(|id| !rows.contains_key(*id)).collect();
        if set.is_empty() && del.is_empty() && look == l.look {
            return;
        }
        l.n += 1;
        let mut news = json!({"list": l.n, "set": set, "del": del});
        if look != l.look {
            news["look"] = look.clone();
        }
        tell(json!({"to": "", "event": news}));
        (l.rows, l.look) = (rows, look);
    }

    fn remote_rows(&self) -> BTreeMap<String, Value> {
        let rows = self.chat_rows_in(false);
        rows.into_iter()
            .map(|r| {
                let sprite = crate::workbench_icons::of(&r.id, &r.title, r.icon.as_deref());
                let asks = crate::approval::waiting(&r.id) || self.sessions.get(&r.id).is_some_and(|s| s.live.lock().unwrap().ask.as_ref().is_some_and(|a| !a.sent && !a.skipped));
                let v = json!({
                    "id": r.id, "title": r.title, "folder": r.folder, "path": r.folder_path, "model": r.model, "at": r.at,
                    "busy": r.busy, "paused": r.paused, "asks": asks, "sub": !r.renamable, "phone": r.phone,
                    "icon": sprite.name, "pinned": self.settings.pins.contains(&r.id),
                });
                (r.id, v)
            })
            .collect()
    }

    /// The colors, the folders of the sidebar, and what a new conversation
    /// starts with.
    fn remote_look(&self) -> Value {
        let s = &self.settings;
        let t = theme::theme(&s.theme);
        let bench = workbench::is(&t);
        json!({
            "colors": {
                "bg": css(t.bg), "panel": css(t.panel), "panel2": css(t.panel2), "ink": css(t.ink), "ink2": css(t.ink2), "ink3": css(t.ink3), "ink4": css(t.ink4),
                "accent": css(t.accent), "line": css(t.line), "error": css(t.error), "tool": css(t.tool_bg),
                "band": css(if bench { workbench::band() } else { t.bg }),
                "hover": css(if bench { workbench::hover() } else { t.panel }),
                "selected": css(if bench { workbench::selected() } else { t.panel2 }),
            },
            "wallpaper": s.wallpaper, "snow": s.snow, "spinner": s.spinner,
            "folders": s.chat_folders.iter().map(|f| json!({"name": f.name, "chats": f.chats})).collect::<Vec<_>>(),
            "model": s.model, "provider": s.provider.unwrap_or_else(|| api::Provider::of(&s.model)).id(), "effort": s.effort,
            "folder": s.folder, "apart": s.remote_apart,
        })
    }

    /// Who writes down what a phone hears until its user picks: what is
    /// picked here, else Claude, else Hex; None when neither can.
    fn phone_writer(&self) -> Option<&'static str> {
        let hex = crate::dictation::hex::exe().is_some();
        let picked = &self.settings.dictation_model;
        let local = !picked.is_empty() && picked != crate::dictation::claude::ID;
        if api::has_voice_login() && !(local && hex) { Some("claude") } else { hex.then_some("hex") }
    }

    fn remote_call(&mut self, ctx: &egui::Context, name: &str, with: &Value) -> Result<Value, String> {
        let done = Ok(json!(true));
        let id = text(with, "id");
        let known = |app: &App| if app.sessions.contains_key(&id) { Ok(()) } else { Err("That conversation is gone.".to_string()) };
        match name {
            "hello" => {
                self.remote_news();
                let mut places: Vec<(String, String)> = vec![];
                for r in self.chat_rows_in(false) {
                    if !["Chat", "No folder", ""].contains(&r.folder_path.as_str()) && !places.iter().any(|p| p.0 == r.folder_path) && std::path::Path::new(&r.folder_path).is_dir() {
                        let last = std::path::Path::new(&r.folder_path).file_name().map_or(r.folder_path.clone(), |n| n.to_string_lossy().into_owned());
                        places.push((r.folder_path, last));
                    }
                    if places.len() == 14 {
                        break;
                    }
                }
                Ok(json!({
                    "list": self.remote_list.n, "set": self.remote_list.rows.values().collect::<Vec<_>>(), "look": self.remote_list.look,
                    "computer": computer_name(), "version": crate::update::version(), "places": places,
                    "dictation": self.phone_writer(), "direct": true, "later": true,
                    "music": plugins::parts().hooks.iter().any(|h| h.of.0 == "music"),
                }))
            }
            "models" => Ok(api::known_models()
                .into_iter()
                .map(|m| json!({"id": m.id, "name": m.name, "provider": m.provider.id(), "by": m.provider.name(), "efforts": agent::efforts(&m.id)}))
                .collect()),
            "usage" => Ok(api::accounts()
                .into_iter()
                .map(|a| json!({
                    "by": a.provider.name(), "name": a.name, "plan": a.plan, "current": a.current, "error": a.error, "api_key": a.api_key,
                    "limits": a.limits.iter().map(|l| json!({"label": l.label, "percent": l.percent, "resets": l.resets_at})).collect::<Vec<_>>(),
                }))
                .collect()),
            "new" => {
                let words = text(with, "text").trim().to_string();
                let files = attachments(with)?;
                let command = crate::composer::slash(&words).is_some();
                if words.is_empty() && files.is_empty() {
                    return Err("Write a message first.".into());
                }
                let folder = text(with, "folder");
                let new = oak_sdk::host::NewConversation {
                    text: if command { String::new() } else { words.clone() },
                    files: if command { vec![] } else { files.clone() },
                    folder: folder.clone(),
                    model: text(with, "model"),
                    provider: text(with, "provider"),
                    effort: text(with, "effort"),
                    chat: with["chat"] == true,
                    ..Default::default()
                };
                // ("No folder" is one of its own, not the last one used.)
                let used = std::mem::take(&mut self.settings.folder);
                let made = self.make_conversation(new, self.settings.role.clone(), ctx);
                self.settings.folder = used;
                let id = made?;
                let s = &self.sessions[&id];
                if with["phone"] == true {
                    let mut c = s.conv.lock().unwrap();
                    c.phone = true;
                    c.save();
                }
                if command && let Err(e) = send(s, words, files, false) {
                    self.delete_conversation(&id);
                    return Err(e);
                }
                self.remote_news();
                Ok(json!(id))
            }
            "dictate.start" => {
                let s = &self.settings;
                let by = with["by"].as_str().or(self.phone_writer()).ok_or("Sign in to Claude in Oak, or install Hex there, to dictate through it.")?;
                let claude = crate::dictation::claude::ID;
                let model = match by {
                    "claude" => claude.to_string(),
                    _ => Some(s.dictation_model.clone()).filter(|m| m != claude).unwrap_or_default(),
                };
                let how = crate::dictation::How { model, language: s.dictation_language.clone(), no_fillers: s.dictation_no_fillers };
                crate::dictation::phone::start(&text(with, "d"), how, ctx);
                done
            }
            "rename" => {
                known(self)?;
                let mut c = self.sessions[&id].conv.lock().unwrap();
                if crate::rename::apply_rename(&mut c, &text(with, "title")) {
                    c.save();
                }
                done
            }
            "delete" => {
                known(self)?;
                self.delete_conversation(&id);
                self.remote_news();
                done
            }
            "pin" => {
                known(self)?;
                self.set_pinned(&id, with["on"] == true);
                done
            }
            "phone" => {
                known(self)?;
                self.set_phone(&id, with["on"] == true);
                done
            }
            "folder" => {
                known(self)?;
                self.put_in_folder(&id, with["to"].as_u64().map(|i| i as usize));
                done
            }
            "settings" => {
                let s = &self.settings;
                let on = |b: bool| if b { "on" } else { "off" }.to_string();
                let row = |k: &str, label: &str, group: &str, now: String| {
                    let choices = if ["snow", "festive", "normal_compaction"].contains(&k) { vec![("off".to_string(), "Off".to_string()), ("on".to_string(), "On".to_string())] } else { App::choices(k) };
                    json!({"k": k, "label": label, "group": group, "now": now, "choices": choices})
                };
                Ok(json!([
                    row("theme", "Theme", "Look", s.theme.clone()),
                    row("wallpaper", "Wallpaper", "Look", s.wallpaper.clone()),
                    row("spinner", "While working", "Look", s.spinner.clone()),
                    row("snow", "Snow", "Look", on(s.snow)),
                    row("festive", "Festive", "Look", on(s.festive)),
                    row("normal_compaction", "Wait until the context is nearly full to compact", "Conversations", on(s.normal_compaction)),
                    json!({"k": "remote_apart", "label": "Phone conversations", "group": "Conversations", "now": on(s.remote_apart), "choices": [["on", "Listed apart"], ["off", "With the others"]]}),
                ]))
            }
            "set" => {
                let (k, v) = (text(with, "k"), text(with, "v"));
                if k == "remote_apart" {
                    self.settings.remote_apart = v == "on";
                    store::save_settings(&self.settings);
                    self.bench.forget_seen();
                } else {
                    self.oak_set(ctx, &k, &v)?;
                }
                self.remote_news();
                done
            }
            _ => Err(format!("This Oak doesn't know \"{name}\"; update it.")),
        }
    }
}

// ----------------------------------------------------------------- tokens

/// The phones' tokens as Settings shows them.
#[derive(Default, Clone)]
struct Tokens {
    /// (id, name, last used) each; None until they are fetched.
    list: Option<Vec<(String, String, i64)>>,
    phones: u64,
    /// The one just made: shown once.
    made: String,
    error: String,
    busy: bool,
    at: Option<Instant>,
}

static TOKENS: LazyLock<Mutex<Tokens>> = LazyLock::new(Mutex::default);

fn tokens_call(method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value, String> {
    let (url, token) = center().ok_or("Oak isn't connected to a command center (Plugins, Command center).")?;
    let mut r = api::default_http().request(method, format!("{url}/remote/tokens{path}")).bearer_auth(token).timeout(Duration::from_secs(15));
    if let Some(b) = body {
        r = r.json(&b);
    }
    let r = r.send().map_err(|_| "The command center can't be reached.".to_string())?;
    let status = r.status();
    let v: Value = r.json().unwrap_or_default();
    match status.is_success() {
        true => Ok(v),
        false if status.as_u16() == 404 && v.is_null() => Err("The command center is too old for Remote control; update it.".into()),
        false => Err(v["error"].as_str().map_or_else(|| format!("The command center answered {}.", status.as_u16()), String::from)),
    }
}

/// Does `job` with the command center, then reads the tokens again.
fn tokens_job(ctx: &egui::Context, job: impl FnOnce(&str) -> Result<Option<String>, String> + Send + 'static) {
    {
        let mut t = TOKENS.lock().unwrap();
        if t.busy {
            return;
        }
        t.busy = true;
    }
    let (ctx, id) = (ctx.clone(), ID.lock().unwrap().clone());
    std::thread::spawn(move || {
        let made = job(&id);
        let listed = tokens_call(reqwest::Method::GET, &format!("?computer={id}"), None);
        let mut t = TOKENS.lock().unwrap();
        (t.busy, t.at) = (false, Some(Instant::now()));
        t.error.clear();
        match made {
            Ok(Some(m)) => t.made = m,
            Ok(None) => {}
            Err(e) => t.error = e,
        }
        match listed {
            Ok(v) => {
                t.phones = v["phones"].as_u64().unwrap_or(0);
                t.list = Some(v["tokens"].as_array().into_iter().flatten().map(|x| (text(x, "id"), text(x, "name"), chrono::DateTime::parse_from_rfc3339(&text(x, "used")).map_or(0, |t| t.timestamp_millis()))).collect());
            }
            Err(e) => t.error = e,
        }
        drop(t);
        ctx.request_repaint();
    });
}

#[oak_macros::by_module]
impl App {
    /// Settings' Remote control rows.
    pub(crate) fn remote_settings(&mut self, ui: &mut Ui, t: &Theme) {
        let new = self.settings.remote_id.is_empty();
        if new {
            // (Kept once the switch goes on, or a token is made.)
            self.settings.remote_id = format!("{:032x}", rand::random::<u128>());
            *ID.lock().unwrap() = self.settings.remote_id.clone();
        }
        let before = self.settings.remote;
        self.on_off_row(ui, t, "Remote control", |s| &mut s.remote, |_| {}, "Oak on your phone: its web page shows this computer's conversations and works them, while Oak is open here.");
        if before != self.settings.remote || new {
            apply(&self.settings);
        }
        if self.settings.remote {
            caption(ui, "", t.ink3);
            let (words, color) = match state() {
                State::On => ("Connected".to_string(), t.accent),
                State::Off | State::Connecting => ("Connecting…".into(), t.ink3),
                State::Unpaired => ("Needs a command center: connect one under Plugins, Command center".into(), t.error),
                State::Failed(e) => (e, t.error),
            };
            ui.label(RichText::new(words).color(color));
            ui.end_row();
        }
        if self.settings.remote {
            self.remote_tokens_ui(ui, t);
        }
        let before = self.settings.remote_apart;
        caption(ui, "Phone conversations", t.ink3);
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.settings.remote_apart, true, "Listed apart");
            ui.selectable_value(&mut self.settings.remote_apart, false, "With the others");
            ui.add_space(8.0);
            if ui.button("Show them").on_hover_text("The conversations started on the phone").clicked() {
                self.go_phone_conversations();
            }
        })
        .response
        .on_hover_text("Conversations started on the phone run here too. Listed apart, they are only shown from this button.");
        ui.end_row();
        if before != self.settings.remote_apart {
            self.bench.forget_seen();
            store::save_settings(&self.settings);
        }
    }

    fn remote_tokens_ui(&mut self, ui: &mut Ui, t: &Theme) {
        let now = TOKENS.lock().unwrap().clone();
        if !now.busy && now.at.is_none_or(|a| a.elapsed() > Duration::from_secs(20)) && center().is_some() {
            tokens_job(ui.ctx(), |_| Ok(None));
        }
        ui.ctx().request_repaint_after(Duration::from_secs(5));
        caption(ui, "Phones", t.ink3);
        ui.vertical(|ui| {
            for (id, name, used) in now.list.iter().flatten() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).color(t.ink));
                    let words = if *used > 0 { format!("last used {}", crate::time::ago(*used)) } else { "not used yet".into() };
                    caption(ui, &words, t.ink3);
                    if ui.button("Remove").on_hover_text("Its token stops working at once").clicked() {
                        let id = id.clone();
                        tokens_job(ui.ctx(), move |pc| tokens_call(reqwest::Method::DELETE, &format!("/{id}?computer={pc}"), None).map(|_| None));
                    }
                });
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!now.busy, egui::Button::new("New token")).on_hover_text("Lets one phone reach this computer").clicked() {
                    let n = now.list.as_ref().map_or(0, Vec::len) + 1;
                    tokens_job(ui.ctx(), move |pc| {
                        let v = tokens_call(reqwest::Method::POST, "", Some(json!({"computer": pc, "computer_name": computer_name(), "name": format!("Phone {n}")})))?;
                        Ok(Some(text(&v, "token")))
                    });
                }
                if now.busy {
                    ui.spinner();
                }
            });
            if !now.made.is_empty() {
                ui.add_space(4.0);
                egui::Frame::new().fill(t.panel).stroke(Stroke::new(1.0, t.accent)).inner_margin(Margin::same(12)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&now.made).font(markdown::code_font(16.0)).color(t.ink));
                        if ui.button("Copy").clicked() {
                            ui.ctx().copy_text(now.made.clone());
                        }
                        if ui.button("Done").clicked() {
                            TOKENS.lock().unwrap().made.clear();
                        }
                    });
                    caption(ui, "Shown once. On the phone, open the address below in Safari, add it to the Home Screen, open it there and type this token.", t.ink3);
                });
            }
            if let Some(a) = address() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&a).font(markdown::code_font(12.5)).color(t.ink2));
                    if ui.button("Copy address").clicked() {
                        ui.ctx().copy_text(a.clone());
                    }
                });
            }
            if !now.error.is_empty() {
                ui.label(RichText::new(&now.error).color(t.error));
            }
        });
        ui.end_row();
    }
}
