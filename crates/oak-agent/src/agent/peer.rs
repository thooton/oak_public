//! Agents on another computer (`crate::peers`), both ends.
//!
//! Where one runs, it is an ordinary session of that Oak's (`Conversation::
//! from` says who started it). Where it was started, a conversation mirrors
//! it (`Conversation::peer`): what is shown is what the other end has, and
//! what the user or a parent agent does with it (messages, pauses, stops,
//! reverts, a model) goes there. The rest of Oak treats a mirror as any
//! conversation, so the transcript and the AGENT tools need no other way
//! to work one.
//!
//! - Out: the mirror's worker (`Worker::run_peer`) sends what was done, one
//!   thing at a time, and again after a lost connection; a message has an
//!   id, so one that did arrive isn't taken twice.
//! - In: for each connected computer that is on, a thread (`follow`) asks
//!   for what changed of all its mirrors at once and waits up to `WAIT` for
//!   something to. It says what it has as the other end named it (`have`),
//!   so either Oak may restart: only what differs is sent.
//!
//! An agent's messages to its parent (its final replies too) wait in
//! `From::out` until the parent's computer says it has them.

use super::*;
use crate::peers::{self, About, Computer, Fail, PeerModel};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::LazyLock;

/// How long a look waits for something to change.
const WAIT: Duration = Duration::from_secs(20);
/// How often it checks meanwhile.
const TICK: Duration = Duration::from_millis(100);
/// About the most of messages one look brings; the rest comes with the next.
const PART: usize = 4 << 20;
/// How many messages' ids are kept to know one sent again.
const SEEN: usize = 100;
/// How the parent of an agent started from another computer begins: no
/// conversation here has such an id.
const ELSEWHERE: &str = "peer:";
const DELETED_THERE: &str = "That conversation was deleted there.";

/// A mirror's side (`Conversation::peer`): where the conversation runs.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Peer {
    pub computer: String,
    /// The computer's name, as it was last.
    pub name: String,
    /// What to start there, until it was.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub start: Value,
    /// Why there is nothing there any more: it was deleted, or the computers
    /// were disconnected.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub gone: String,
    /// What it has of the messages and of the rest, as the other end named it.
    have: String,
    parts: BTreeMap<String, String>,
    /// When it was moved to the command center (`center_move`; 0: started
    /// there), in ms since 1970.
    #[serde(skip_serializing_if = "is_zero")]
    pub moved: i64,
    /// The last message to its parent it took, and how many it sent.
    got: u64,
    sent: u64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl Peer {
    /// Conversation messages up to `have` are there: it was moved.
    pub fn moved(to: &Computer, have: String) -> Peer {
        Peer { computer: to.id.clone(), name: to.name.clone(), have, moved: api::now_ms(), ..Default::default() }
    }

    /// What it has of the messages, as the other end named it.
    pub fn have(&self) -> &str {
        &self.have
    }
}

/// The running side (`Conversation::from`): who started it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct From {
    pub computer: String,
    pub name: String,
    /// The mirror's id there.
    key: String,
    seen: Vec<String>,
    /// Messages for its parent, numbered, until its computer has them.
    out: Vec<(u64, String)>,
    last: u64,
}

impl From {
    /// A message for the session that started it.
    pub(super) fn tell(&mut self, text: String) {
        self.last += 1;
        self.out.push((self.last, text));
    }
}

/// What a mirror's `Live` keeps apart: how the other end is, to tell what
/// was changed here from what was changed there.
#[derive(Default)]
pub(super) struct Mirrored {
    paused: bool,
    goal_paused: bool,
    /// The other end's `Live` (`live_of`), and its name for it.
    text: String,
    name: String,
    /// Messages of ours still in its queue.
    queue: Vec<String>,
    /// Answers to questions asked during a goal, to send.
    answer: Option<Value>,
}

/// The conversations here that run on another computer, and those running
/// here for another: by its id and the mirror's.
static MIRRORS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static HOSTED: LazyLock<Mutex<BTreeMap<(String, String), Hosted>>> = LazyLock::new(Mutex::default);
/// Mirrors about to be made (`Worker::agent_new_on`).
static PENDING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);
static FOLLOWING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn hash(x: impl Hash) -> u64 {
    // (The same from one run to the next, unlike a HashMap's.)
    #[allow(clippy::default_constructed_unit_structs)]
    let mut h = std::collections::hash_map::DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

/// This run of Oak, in the ids of the messages it sends.
fn run_id() -> &'static str {
    static ID: LazyLock<String> = LazyLock::new(|| format!("{:016x}", rand::random::<u64>()));
    &ID
}

// ------------------------------------------------------------- the mirror

/// A conversation that is to run on computer `to`. `start` is what it asks
/// for there: {"folder", "provider", "model", "effort"} (empty: that Oak's
/// own), "strict" when the model was named.
pub fn mirror(id: String, to: &Computer, start: Value) -> Conversation {
    let provider = crate::providers::Kind::from_id(start["provider"].as_str().unwrap_or(""));
    Conversation {
        id,
        folder: PathBuf::from(text(&start, "folder")),
        provider,
        model: text(&start, "model"),
        effort: text(&start, "effort"),
        last_message_at: api::now_ms(),
        // (Its context is the other Oak's to look after.)
        rolling: rolling::State { off: true, ..Default::default() },
        peer: Some(Peer { computer: to.id.clone(), name: to.name.clone(), start, ..Default::default() }),
        ..Default::default()
    }
}

/// Why conversation `c` can't have a fork or a side chat: its files, tools
/// and accounts are the other computer's.
pub fn no_copy(c: &Conversation) -> Option<String> {
    c.peer.as_ref().map(|p| format!("It runs on {}: fork it there.", p.name))
}

impl Session {
    pub(super) fn start_mirror(conv: Conversation, ctx: eframe::egui::Context, tasks: Arc<Tasks>) -> Session {
        let id = conv.id.clone();
        let waiting = !conv.inbox.is_empty();
        let known = Mirrored { paused: conv.paused, goal_paused: conv.goal_paused, ..Default::default() };
        let pending = Ask::new(&conv.pending_ask).ok().map(|a| Ask { background: true, ..a });
        let (s, w) = Session::with_worker(conv, ctx, false, tasks);
        {
            let mut l = s.live.lock().unwrap();
            l.peer = known;
            l.ask = pending;
        }
        *s.start.lock().unwrap() = Some(Box::new(move || w.run()));
        SESSIONS.lock().unwrap().insert(id.clone(), s.clone());
        MIRRORS.lock().unwrap().insert(id, s.clone());
        if waiting {
            s.wake();
        }
        s
    }

    /// The name of the computer it runs on, when that isn't this one.
    pub fn runs_on(&self) -> Option<String> {
        self.conv.lock().unwrap().peer.as_ref().map(|p| p.name.clone())
    }

    /// The answers to questions a mirrored agent asked during a goal go to
    /// it. False when this isn't a mirror.
    pub(super) fn answer_there(&self, a: &Ask) -> bool {
        if self.conv.lock().unwrap().peer.is_none() {
            return false;
        }
        self.live.lock().unwrap().peer.answer = Some(answer_json(a));
        self.wake();
        true
    }

    /// This session's place is taken by one of the same conversation, which
    /// goes on elsewhere (`center_move`): its worker ends, and what is on
    /// disk stays.
    pub fn step_aside(&self) -> Conversation {
        let mut c = self.conv.lock().unwrap();
        let was = c.clone();
        c.deleted = true;
        MIRRORS.lock().unwrap().remove(&c.id);
        drop(c);
        self.live.lock().unwrap().quiet_stop = true;
        self.deleted.store(true, Ordering::SeqCst);
        self.wake();
        was
    }

    /// The user renamed it here: there too.
    pub fn rename_there(&self, name: &str) {
        let (id, peer) = {
            let c = self.conv.lock().unwrap();
            (c.id.clone(), c.peer.clone())
        };
        if let Some(p) = peer.filter(|p| p.gone.is_empty()) {
            let name = name.to_string();
            std::thread::spawn(move || peers::call(&p.computer, "rename", json!({"key": id, "title": name})));
        }
    }

    /// It is being deleted: a mirror's agent goes with it, and one running
    /// for another computer is known there to be gone.
    pub(super) fn unlink_peer(&self) {
        let c = self.conv.lock().unwrap();
        if let Some(p) = c.peer.clone() {
            let id = c.id.clone();
            drop(c);
            MIRRORS.lock().unwrap().remove(&id);
            if p.gone.is_empty() && p.start.is_null() {
                // (Not there now: `follow` lets go of it when it is.)
                std::thread::spawn(move || peers::call(&p.computer, "delete", json!({"key": id})));
            }
        } else if let Some(f) = &c.from {
            HOSTED.lock().unwrap().remove(&(f.computer.clone(), f.key.clone()));
        }
    }

    /// The mirror's agent is no more, for `why`: it keeps what it has, and
    /// a parent waiting for it hears.
    fn lost(&self, why: &str) {
        let (parent, from) = {
            let mut c = self.conv.lock().unwrap();
            let Some(p) = c.peer.as_mut().filter(|p| p.gone.is_empty()) else { return };
            p.gone = why.to_string();
            c.paused = false;
            c.inbox.clear();
            c.pending_ask = Value::Null;
            c.save();
            (c.parent.clone(), agent_label(c.agent_id, &c.title))
        };
        self.paused.store(false, Ordering::SeqCst);
        let was_busy = {
            let mut l = self.live.lock().unwrap();
            l.blocks.clear();
            l.early = None;
            l.queued.clear();
            l.commands.clear();
            l.ask = None;
            l.status.clear();
            l.error = Some(why.to_string());
            let was = std::mem::take(&mut l.busy);
            l.mark_phase();
            was
        };
        if was_busy && let Some(s) = parent.and_then(|p| find_session(&p)) {
            s.deliver(agent_message(&from, true, &format!("(The agent was lost: {why})")));
        }
    }
}

/// The answers given to `a`, for the other end.
fn answer_json(a: &Ask) -> Value {
    json!({"questions": a.listed(), "picked": a.picked, "other": a.other, "skipped": a.skipped})
}

/// The images of a message about to go to another computer hold their data.
fn with_data(files: Vec<Value>) -> Value {
    let mut m = [json!({"content": files})];
    crate::blobs::inline(&mut m);
    m[0]["content"].take()
}

impl Worker {
    /// A mirror's worker: sends what is done here, until it is deleted.
    pub(super) fn run_peer(&self) {
        let mut away = false;
        loop {
            if self.deleted.load(Ordering::SeqCst) {
                return;
            }
            let changes = peers::changes();
            match self.send_there() {
                Ok(sent) => {
                    if std::mem::take(&mut away) {
                        self.set(|l| l.error = None);
                    }
                    if sent {
                        continue;
                    }
                    // (Answers are given in the window, which wakes no one.)
                    if self.live.lock().unwrap().ask.as_ref().is_some_and(|a| !a.background) {
                        self.wait_a_bit(150);
                    } else if self.wake_rx.lock().unwrap().recv().is_err() {
                        return;
                    }
                }
                Err(why) => {
                    if !std::mem::replace(&mut away, true) {
                        self.set(|l| l.error = Some(format!("{why} Oak tries again when it can.")));
                    }
                    // Until it is back, or a while: whichever is first.
                    let t = Instant::now();
                    while t.elapsed() < Duration::from_secs(10) && peers::changes() == changes && !self.deleted.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            }
        }
    }

    /// Sends the next thing done here. False: there is none. Err: it can't
    /// get there now, and stays.
    fn send_there(&self) -> Result<bool, String> {
        let (id, peer, paused, goal_paused) = {
            let c = self.conv.lock().unwrap();
            let Some(p) = c.peer.clone() else { return Ok(false) };
            (c.id.clone(), p, self.paused.load(Ordering::SeqCst), c.goal_paused)
        };
        if !peer.gone.is_empty() {
            let mut l = self.live.lock().unwrap();
            let any = !l.queued.is_empty() || !l.commands.is_empty();
            l.queued.clear();
            l.commands.clear();
            if any {
                l.error = Some(peer.gone);
            }
            drop(l);
            self.ctx.request_repaint();
            return Ok(false);
        }
        // Its answer, or that it didn't get there. What the other Oak
        // refuses is said, and not sent again.
        let ask = |m: &str, mut p: Value| -> Result<Option<Value>, String> {
            p["key"] = json!(id);
            match peers::call(&peer.computer, m, p) {
                Ok(v) => Ok(Some(v)),
                Err(Fail::Away(e)) => Err(e),
                Err(Fail::No(e)) => {
                    self.set(|l| l.error = Some(format!("{}: {e}", peer.name)));
                    Ok(None)
                }
            }
        };
        if !peer.start.is_null() {
            let any = !self.conv.lock().unwrap().inbox.is_empty() || {
                let l = self.live.lock().unwrap();
                l.ready_count() > 0 || !l.commands.is_empty()
            };
            if !any {
                return Ok(false);
            }
            self.set(|l| {
                l.busy = true;
                l.status = format!("Starting on {}", peer.name);
                l.error = None;
            });
            let mut with = peer.start.clone();
            with["auto_approve"] = json!(crate::approval::auto_approve());
            let made = ask("new", with);
            if !matches!(made, Ok(Some(_))) {
                self.set(|l| {
                    l.busy = false;
                    l.status.clear();
                });
                return made.map(|_| false);
            }
            let mut c = self.conv.lock().unwrap();
            if let Some(p) = &mut c.peer {
                p.start = Value::Null;
            }
            self.save(c);
            return Ok(true);
        }
        if self.interrupt.swap(false, Ordering::SeqCst) {
            let (revert, quiet) = {
                let mut l = self.live.lock().unwrap();
                (l.revert.take(), std::mem::take(&mut l.quiet_stop))
            };
            let sent = match &revert {
                Some(RevertTo::Block(msg, block, was)) => ask("revert", json!({"msg": msg, "block": block, "was": was})),
                Some(RevertTo::End(n)) => ask("revert", json!({"end": n})),
                None => ask("stop", json!({"quiet": quiet})),
            };
            if let Err(e) = sent {
                // (A revert is of what was seen then: not later.)
                self.interrupt.store(revert.is_none(), Ordering::SeqCst);
                self.live.lock().unwrap().quiet_stop = quiet;
                return Err(e);
            }
            return Ok(true);
        }
        let (was_paused, was_goal, ultra) = {
            let l = self.live.lock().unwrap();
            (l.peer.paused, l.peer.goal_paused, l.ultra)
        };
        if paused != was_paused {
            ask("pause", json!({"on": paused, "ultra": ultra}))?;
            self.live.lock().unwrap().peer.paused = paused;
            return Ok(true);
        }
        if goal_paused != was_goal {
            ask("goal_pause", json!({"on": goal_paused}))?;
            self.live.lock().unwrap().peer.goal_paused = goal_paused;
            return Ok(true);
        }
        let command = self.live.lock().unwrap().commands.first().cloned();
        if let Some(cmd) = command {
            let with = match &cmd {
                Command::Goal(g, endless) => json!({"goal": g, "endless": endless}),
                Command::Effort(e) => json!({"effort": e}),
                Command::Model(p, m) => json!({"provider": p.id(), "model": m}),
                Command::Swarm(_) => Value::Null,
            };
            if !with.is_null() {
                ask("command", with)?;
            }
            let mut l = self.live.lock().unwrap();
            if l.commands.first() == Some(&cmd) {
                l.commands.remove(0);
            }
            return Ok(true);
        }
        let first = self.conv.lock().unwrap().inbox.first().cloned();
        if let Some(t) = first {
            ask("deliver", json!({"id": format!("i{}", peer.sent), "text": t}))?;
            let mut c = self.conv.lock().unwrap();
            c.inbox.remove(0);
            if let Some(p) = &mut c.peer {
                p.sent += 1;
            }
            self.save(c);
            return Ok(true);
        }
        let next = self.live.lock().unwrap().queued.iter().find(|q| !q.held && !q.steered).cloned();
        if let Some(q) = next {
            let mid = message_id(q.id);
            let took = ask("send", json!({"id": mid, "text": q.text, "files": with_data(q.images), "later": q.later}))?;
            self.set(|l| {
                match took {
                    // Handed over: shown as waiting while it does there.
                    Some(v) if v["queued"] == true => {
                        l.peer.queue.push(mid);
                        l.queued.iter_mut().filter(|x| x.id == q.id).for_each(|x| x.steered = true);
                    }
                    _ => l.queued.retain(|x| x.id != q.id),
                }
            });
            return Ok(true);
        }
        let answer = {
            let mut l = self.live.lock().unwrap();
            l.peer.answer.take().or_else(|| l.ask.as_ref().filter(|a| !a.background && (a.sent || a.skipped)).map(answer_json))
        };
        if let Some(a) = answer {
            if let Err(e) = ask("answer", a.clone()) {
                let mut l = self.live.lock().unwrap();
                if l.ask.is_none() {
                    l.peer.answer = Some(a);
                }
                return Err(e);
            }
            self.live.lock().unwrap().ask.take_if(|x| x.sent || x.skipped);
            return Ok(true);
        }
        Ok(false)
    }

    /// AGENT_NEW with a `computer`: the agent runs there, in that Oak, and a
    /// mirror here is this session's subagent.
    pub(super) fn agent_new_on(&self, to: &Computer, name: String, prompt: &str, input: &Value) -> Result<String, String> {
        if !to.online {
            return Err(format!("{} isn't on now.", to.name));
        }
        let given = |k: &str| input[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let (id, n, start) = {
            let mut c = self.conv.lock().unwrap();
            c.next_agent_id += 1;
            let n = c.next_agent_id;
            let model = given("model");
            let start = json!({
                "title": name,
                "folder": given("folder").unwrap_or_default(),
                "strict": model.is_some(),
                "provider": if model.is_none() { c.provider().id() } else { "" },
                "model": model.unwrap_or_else(|| c.model.clone()),
                "effort": given("effort").unwrap_or_else(|| c.effort.clone()),
                "agent": n,
                "can_spawn": input["can_spawn"].as_bool().unwrap_or(false) && c.parent.is_none(),
            });
            (format!("{}-agent{n}", c.id), n, start)
        };
        self.set(|l| l.status = format!("Starting an agent on {}", to.name));
        PENDING.lock().unwrap().insert(id.clone());
        let mut with = start;
        with["key"] = json!(id);
        with["auto_approve"] = json!(crate::approval::auto_approve());
        let made = peers::call(&to.id, "new", with).map_err(|e| format!("{}: {}", to.name, e.text()));
        let made = match made {
            Ok(v) => v,
            Err(e) => {
                // (If it started after all, `follow` lets go of it.)
                PENDING.lock().unwrap().remove(&id);
                return Err(e);
            }
        };
        let mut c = self.conv.lock().unwrap();
        let mut conv = mirror(id.clone(), to, made.clone());
        if let Some(p) = &mut conv.peer {
            p.start = Value::Null;
        }
        (conv.title, conv.titled, conv.parent, conv.agent_id) = (name.clone(), true, Some(c.id.clone()), n);
        c.agents.push(crate::store::AgentRef { id: n, conv: id.clone(), name: name.clone() });
        c.save();
        drop(c);
        conv.save();
        let s = Session::start(conv, self.ctx.clone());
        PENDING.lock().unwrap().remove(&id);
        s.live.lock().unwrap().busy = true;
        s.deliver(if made["provider"] == api::Provider::Freebuff.id() { prompt.to_string() } else { agent_message(MAIN_LABEL, false, prompt) });
        SPAWNED.lock().unwrap().push((id, s));
        self.ctx.request_repaint();
        Ok(format!(
            "Started agent {n} ({name}) on {} in {}, on {} at {} effort. It works in the background on that computer, with its files, not yours; its messages come to you as \
             <agent-message> blocks with your next request, and so does its final reply when it ends its turn. AGENT action=send id {n} sends it a message.",
            to.name, text(&made, "folder"), text(&made, "model"), text(&made, "effort")
        ))
    }
}

fn message_id(queued: u64) -> String {
    format!("{}-{queued}", run_id())
}

/// AGENT_SET's model on a mirror: one the other computer has.
pub(super) fn model_there(computer: &str, model: &str) -> Result<PeerModel, String> {
    let models = peers::about(computer).unwrap_or_default().models;
    models.iter().find(|m| m.id == model).cloned().ok_or_else(|| format!("That computer has no model {model}. Pick one of: {}.", models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(", ")))
}

/// Keeps the mirrors of computer `id` up to date while it is on.
pub fn follow(id: &str) {
    if !FOLLOWING.lock().unwrap().insert(id.to_string()) {
        return;
    }
    let id = id.to_string();
    std::thread::spawn(move || {
        let mut first = true;
        loop {
            {
                let mut all = FOLLOWING.lock().unwrap();
                if !peers::online(&id) {
                    all.remove(&id);
                    return;
                }
            }
            let have = have_of(&id);
            // (The first look finds what is there of ones deleted here.)
            if have.is_empty() && !std::mem::take(&mut first) {
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
            let with = json!({"have": have, "wait": if have.is_empty() { 0 } else { WAIT.as_secs() }, "auto_approve": crate::approval::auto_approve()});
            match peers::call(&id, "look", with) {
                Ok(mut v) => {
                    for e in v.as_array_mut().into_iter().flatten() {
                        take_entry(&id, e.take());
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_secs(1)),
            }
        }
    });
}

/// What the mirrors of a computer have, by id.
fn have_of(computer: &str) -> serde_json::Map<String, Value> {
    let all: Vec<(String, Session)> = MIRRORS.lock().unwrap().iter().map(|(k, s)| (k.clone(), s.clone())).collect();
    all.into_iter()
        .filter_map(|(id, s)| {
            let c = s.conv.lock().unwrap();
            let p = c.peer.as_ref().filter(|p| p.computer == computer && p.gone.is_empty() && p.start.is_null())?;
            let live = s.live.lock().unwrap().peer.name.clone();
            Some((id, json!({"v": p.have, "parts": p.parts, "live": live, "got": p.got})))
        })
        .collect()
}

/// What changed of one conversation on `computer` (`Hosted::look`).
fn take_entry(computer: &str, e: Value) {
    let key = text(&e, "key");
    let mirror = MIRRORS.lock().unwrap().get(&key).cloned();
    let Some(s) = mirror.filter(|s| s.conv.lock().unwrap().peer.as_ref().is_some_and(|p| p.computer == computer)) else {
        if PENDING.lock().unwrap().contains(&key) {
            std::thread::sleep(TICK);
        } else if e["gone"] != true {
            // Deleted here while that computer was off.
            let _ = peers::call(computer, "release", json!({"key": key}));
        }
        return;
    };
    if e["gone"] == true {
        let name = s.runs_on().unwrap_or_default();
        return s.lost(&format!("It was deleted on {name}."));
    }
    // (Those here already stay until its messages name them.)
    let pictures = crate::blobs::hold();
    fetch_pictures(computer, &e);
    s.take_change(e);
    drop(pictures);
    if let Some(ctx) = crate::plugins::context() {
        ctx.request_repaint();
    }
}

/// Gets the pictures its new messages name that aren't here (`blobs`).
fn fetch_pictures(computer: &str, e: &Value) {
    use base64::Engine;
    let blocks = e["messages"].as_array().into_iter().flatten().flat_map(|m| m["content"].as_array().into_iter().flatten());
    let names: BTreeSet<&str> = blocks.flat_map(|b| std::iter::once(b).chain(b["content"].as_array().into_iter().flatten())).filter_map(|b| b["blob"].as_str()).collect();
    for name in names {
        let Some(path) = crate::blobs::path(name).filter(|p| !p.exists()) else { continue };
        let Ok(v) = peers::call(computer, "picture", json!({"name": name})) else { continue };
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(v.as_str().unwrap_or("")) else { continue };
        let sum = api::hex(&<sha2::Sha256 as sha2::Digest>::digest(&bytes)[..]);
        if name.starts_with(&sum) {
            let _ = store::write_atomic_unsynced(&path, &bytes);
        }
    }
}

/// `was` with a change (`diff`) made to it; None when it isn't of it.
fn patched(was: &str, d: &Value) -> Option<String> {
    if let Some(all) = d["all"].as_str() {
        return Some(all.to_string());
    }
    let (at, end) = (d["at"].as_u64()? as usize, d["end"].as_u64()? as usize);
    let tail = was.len().checked_sub(end)?;
    (at <= tail).then_some(())?;
    Some(format!("{}{}{}", was.get(..at)?, d["put"].as_str()?, was.get(tail..)?))
}

/// What turns `was` into `now`: the bytes they share at the start and at the
/// end, and what goes between.
fn diff(was: &str, now: &str) -> Value {
    let mut at = was.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count();
    while !was.is_char_boundary(at) || !now.is_char_boundary(at) {
        at -= 1;
    }
    let most = was.len().min(now.len()) - at;
    let mut end = was.bytes().rev().zip(now.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
    while !was.is_char_boundary(was.len() - end) || !now.is_char_boundary(now.len() - end) {
        end -= 1;
    }
    json!({"at": at, "end": end, "put": &now[at..now.len() - end]})
}

impl Session {
    /// Takes in what changed there.
    fn take_change(&self, mut e: Value) {
        let mut told = vec![];
        let (parent, computer);
        {
            let mut c = self.conv.lock().unwrap();
            if c.deleted || c.peer.as_ref().is_none_or(|p| !p.gone.is_empty()) {
                return;
            }
            let mut l = self.live.lock().unwrap();
            let c = &mut *c;
            let mut changed = false;
            if e["v"].is_string() {
                c.messages.truncate(e["cut"].as_u64().unwrap_or(0) as usize);
                for m in e["messages"].as_array_mut().into_iter().flatten() {
                    let mut m = m.take();
                    crate::blobs::externalize(&mut m);
                    c.messages.push(m);
                }
                changed = true;
            }
            for (part, v) in e["parts"].as_object_mut().into_iter().flatten() {
                let known = match part.as_str() {
                    "about" => serde_json::from_value::<Shown>(v["is"].take()).map(|x| {
                        // (Paused or resumed here meanwhile: that goes there first.)
                        let mine = (c.goal_paused != l.peer.goal_paused).then_some(c.goal_paused);
                        l.peer.goal_paused = x.goal_paused;
                        x.put(c);
                        c.goal_paused = mine.unwrap_or(c.goal_paused);
                    }).is_ok(),
                    "marks" => serde_json::from_value::<Vec<Mark>>(v["is"].take()).map(|x| c.marks = x.into()).is_ok(),
                    "rolling" => serde_json::from_value::<rolling::State>(v["is"].take()).map(|x| c.rolling = x).is_ok(),
                    _ => true,
                };
                if !known {
                    startup_note(part);
                }
                if let Some(p) = &mut c.peer {
                    p.parts.insert(part.clone(), text(v, "name"));
                }
                changed = true;
            }
            if let Some(d) = e.get("live").filter(|d| d.is_object()) {
                let now = patched(&l.peer.text, d);
                l.peer.name = if now.is_some() { text(d, "name") } else { String::new() };
                if let Some(now) = now {
                    if let Ok(v) = serde_json::from_str::<Value>(&now) {
                        self.take_live(&mut l, c, v);
                    }
                    l.peer.text = now;
                }
            }
            let queue = std::mem::take(&mut l.peer.queue);
            l.queued.retain(|q| !q.steered || queue.contains(&message_id(q.id)));
            l.peer.queue = queue;
            let p = c.peer.as_mut().expect("checked above");
            if e["v"].is_string() {
                p.have = text(&e, "v");
            }
            if !p.start.is_null() {
                (p.start, changed) = (Value::Null, true);
            }
            for x in e["out"].as_array().into_iter().flatten() {
                let n = x[0].as_u64().unwrap_or(0);
                if n > p.got {
                    p.got = n;
                    told.push(x[1].as_str().unwrap_or("").to_string());
                    changed = true;
                }
            }
            l.mark_phase();
            (parent, computer) = (c.parent.clone(), p.computer.clone());
            if let Some(now) = peers::computer(&computer).filter(|x| x.name != p.name) {
                p.name = now.name;
            }
            if changed {
                c.save();
            }
        }
        // (Its worker looks out for the answers to what it asks.)
        if self.live.lock().unwrap().ask.as_ref().is_some_and(|a| !a.background) {
            self.wake();
        }
        if let Some(s) = parent.filter(|_| !told.is_empty()).and_then(|p| find_session(&p)) {
            told.into_iter().for_each(|t| s.deliver(t));
        }
    }

    /// The other end's `Live` (`live_of`).
    fn take_live(&self, l: &mut Live, c: &mut Conversation, mut v: Value) {
        l.busy = v["busy"] == true;
        l.status = text(&v, "status");
        l.tokens = (v["tokens"][0].as_u64().unwrap_or(0), v["tokens"][1].as_u64().unwrap_or(0));
        l.error = v["error"].as_str().map(str::to_string);
        l.compacting = v["compacting"] == true;
        l.early = v["early"].as_array_mut().map(std::mem::take);
        l.blocks = v["blocks"].as_array_mut().map(std::mem::take).unwrap_or_default();
        l.peer.queue = v["queue"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
        let paused = v["paused"] == true;
        if self.paused.load(Ordering::SeqCst) == l.peer.paused {
            self.paused.store(paused, Ordering::SeqCst);
            c.paused = paused;
            // (An older Oak doesn't say.)
            if let Some(stopped) = v["stopped"].as_bool() {
                c.stopped = stopped;
            }
            l.peer.paused = paused;
        }
        match Ask::new(&v["ask"]) {
            // (What is picked so far stays.)
            Ok(_) if l.ask.as_ref().is_some_and(|a| a.same_questions(&v["ask"])) => {}
            Ok(a) => l.ask = Some(Ask { background: v["ask"]["background"] == true, ..a }),
            Err(_) => l.ask = None,
        }
    }
}

fn startup_note(part: &str) {
    crate::startup::note(format!("Another computer's Oak sent a conversation's {part} in a form this one doesn't know."));
}

/// The parts of a conversation a mirror shows, its messages aside.
#[derive(Serialize, Deserialize)]
struct Shown {
    title: String,
    titled: bool,
    folder: PathBuf,
    provider: String,
    model: String,
    effort: String,
    chat: bool,
    goal: String,
    goal_endless: bool,
    goal_paused: bool,
    goal_finished: bool,
    goal_justification: String,
    pending_ask: Value,
    limit_wait: Option<i64>,
    spent: f64,
    tokens: crate::store::Tokens,
    agent_tokens: crate::store::Tokens,
    served_by: String,
    progress: String,
    progress_at: i64,
    last_message_at: i64,
}

impl Shown {
    fn of(c: &Conversation) -> Shown {
        Shown {
            title: c.title.clone(),
            titled: c.titled,
            // (One Oak made for it: nothing of the user's to name.)
            folder: if crate::workbench_new::is_own_folder(&c.folder) { PathBuf::new() } else { c.folder.clone() },
            provider: c.provider().id().to_string(),
            model: c.model.clone(),
            effort: c.effort.clone(),
            chat: c.chat,
            goal: c.goal.clone(),
            goal_endless: c.goal_endless,
            goal_paused: c.goal_paused,
            goal_finished: c.goal_finished,
            goal_justification: c.goal_justification.clone(),
            pending_ask: c.pending_ask.clone(),
            limit_wait: c.limit_wait,
            spent: c.spent,
            tokens: c.tokens,
            agent_tokens: c.agent_tokens,
            served_by: c.served_by.clone(),
            progress: c.progress.clone(),
            progress_at: c.progress_at,
            last_message_at: c.last_message_at,
        }
    }

    fn put(self, c: &mut Conversation) {
        // (A subagent's name is what its parent knows it by.)
        if c.parent.is_none() && (self.titled || !c.titled) {
            (c.title, c.titled) = (self.title, self.titled);
        }
        c.folder = self.folder;
        if let Some(p) = crate::providers::Kind::from_id(&self.provider) {
            c.provider = Some(p);
        }
        (c.model, c.effort, c.chat) = (self.model, self.effort, self.chat);
        (c.goal, c.goal_endless, c.goal_finished, c.goal_justification) = (self.goal, self.goal_endless, self.goal_finished, self.goal_justification);
        c.goal_paused = self.goal_paused;
        (c.pending_ask, c.limit_wait, c.served_by) = (self.pending_ask, self.limit_wait, self.served_by);
        (c.spent, c.tokens, c.agent_tokens) = (self.spent, self.tokens, self.agent_tokens);
        (c.progress, c.progress_at, c.last_message_at) = (self.progress, self.progress_at, self.last_message_at);
    }
}

// -------------------------------------------------- where the agent runs

/// A conversation here that another computer started.
#[derive(Clone)]
struct Hosted {
    session: Session,
    sent: Arc<Mutex<Sent>>,
}

/// What a conversation is now, as last worked out, and what of it was sent.
#[derive(Default)]
struct Sent {
    rev: u64,
    /// After each message, the name of all up to it.
    chain: Vec<u64>,
    /// The same as last sent, to find where a revert parted from it.
    was: Vec<u64>,
    parts: Vec<(&'static str, String, Value)>,
    live: String,
    live_name: u64,
    /// The messages in its queue: their ids there and here.
    queue: Vec<(String, u64)>,
}

/// `conv` is now a session: found by the computer that started it.
pub(super) fn host(s: &Session) {
    let c = s.conv.lock().unwrap();
    if let Some(f) = &c.from {
        HOSTED.lock().unwrap().insert((f.computer.clone(), f.key.clone()), Hosted { session: s.clone(), sent: Arc::default() });
    }
}

fn hosted(computer: &str, key: &str) -> Option<Hosted> {
    HOSTED.lock().unwrap().get(&(computer.to_string(), key.to_string())).cloned()
}

/// What the other end is told of `Live`.
fn live_of(s: &Session, sent: &mut Sent) -> String {
    let paused = s.pause_on();
    let l = s.live.lock().unwrap();
    sent.queue.retain(|(_, q)| l.queued.iter().any(|x| x.id == *q));
    let ask = l.ask.as_ref().map(|a| {
        let questions: Vec<Value> = a.questions.iter().map(|q| {
            let options: Vec<Value> = q.options.iter().zip(&q.descriptions).map(|(o, d)| json!({"label": o, "description": d})).collect();
            json!({"question": q.text, "options": options, "multiple": q.multiple})
        }).collect();
        json!({"questions": questions, "background": a.background})
    });
    json!({
        "busy": l.busy,
        "status": l.status,
        "tokens": [l.tokens.0, l.tokens.1],
        "error": l.error,
        "compacting": l.compacting,
        "paused": paused,
        "stopped": paused && l.ultra,
        "ask": ask,
        "queue": sent.queue.iter().map(|(id, _)| id).collect::<Vec<_>>(),
        "early": l.early,
        // (Last, so what is added to it is all that changes.)
        "text": Value::Null,
        "blocks": l.blocks,
    })
    .to_string()
}

impl Hosted {
    /// What differs from what the mirror has (None: nothing).
    fn look(&self, key: &str, have: &Value) -> Option<Value> {
        let mut out = json!({"key": key});
        let mut sent = self.sent.lock().unwrap();
        let sent = &mut *sent;
        let got = have["got"].as_u64().unwrap_or(0);
        {
            let mut c = self.session.conv.lock().unwrap();
            if c.from.as_ref().is_some_and(|f| f.out.iter().any(|o| o.0 <= got)) {
                c.from.as_mut().expect("checked").out.retain(|o| o.0 > got);
                c.save();
            }
            if c.rev() != sent.rev {
                sent.work_out(&c);
                sent.rev = c.rev();
            }
            let waiting = c.from.as_ref().map(|f| &f.out).filter(|o| !o.is_empty());
            if let Some(o) = waiting {
                out["out"] = json!(o);
            }
            // The messages it has are named "<how many>:<name>".
            let (n, name) = have["v"].as_str().and_then(|v| v.split_once(':')).and_then(|(n, h)| Some((n.parse::<usize>().ok()?, u64::from_str_radix(h, 16).ok()?))).unwrap_or((0, 0));
            let of = |chain: &[u64]| n > 0 && chain.get(n - 1) == Some(&name);
            let cut = if of(&sent.chain) {
                n
            } else if of(&sent.was) {
                sent.was.iter().take(n).zip(&sent.chain).take_while(|(a, b)| a == b).count()
            } else {
                0
            };
            let len = sent.chain.len();
            if cut < len || n > len || (n > 0 && cut < n) {
                let (mut messages, mut size, mut at) = (vec![], 0, cut);
                while at < len && size < PART {
                    let to = (at + 20).min(len);
                    for mut m in c.messages.read_range(at, to) {
                        crate::blobs::externalize(&mut m);
                        size += m.to_string().len();
                        messages.push(m);
                    }
                    at = to;
                }
                sent.was = sent.chain[..at].to_vec();
                out["cut"] = json!(cut);
                out["messages"] = json!(messages);
                out["v"] = json!(format!("{at}:{:x}", at.checked_sub(1).map_or(0, |i| sent.chain[i])));
            }
            for (part, name, value) in &sent.parts {
                if have["parts"][*part].as_str() != Some(name) {
                    out["parts"][*part] = json!({"name": name, "is": value});
                }
            }
        }
        let live = live_of(&self.session, sent);
        let has = have["live"].as_str().and_then(|h| u64::from_str_radix(h, 16).ok());
        if live != sent.live || has != Some(sent.live_name) || sent.live_name == 0 {
            let mut d = if has == Some(sent.live_name) && sent.live_name != 0 { diff(&sent.live, &live) } else { json!({"all": live}) };
            sent.live_name = hash((&live, sent.live_name)).max(1);
            d["name"] = json!(format!("{:x}", sent.live_name));
            sent.live = live;
            out["live"] = d;
        }
        (out.as_object().is_some_and(|o| o.len() > 1)).then_some(out)
    }
}

impl Sent {
    fn work_out(&mut self, c: &Conversation) {
        let len = c.messages.len();
        // Those on disk only are as they were.
        let mut keep = c.messages.base().min(self.chain.len()).min(len);
        self.chain.truncate(keep);
        while keep < len {
            let to = (keep + 200).min(len);
            for mut m in c.messages.read_range(keep, to) {
                if crate::blobs::has_inline(&m) {
                    crate::blobs::externalize(&mut m);
                }
                self.chain.push(hash((self.chain.last(), m.to_string())));
            }
            keep = to;
        }
        let parts = [("about", json!(Shown::of(c))), ("marks", json!(*c.marks)), ("rolling", json!(c.rolling))];
        self.parts = parts.into_iter().map(|(n, v)| (n, format!("{:x}", hash(v.to_string())), v)).collect();
    }
}

/// Answers what connected computer `from` asks (`peers::call`).
pub fn asked(from: &Computer, m: &str, p: Value) -> Result<Value, String> {
    let key = text(&p, "key");
    match m {
        "about" => return Ok(json!(about())),
        "look" => return Ok(look(&from.id, &p)),
        "new" => return new(from, &key, &p),
        "picture" => {
            use base64::Engine;
            let bytes = crate::blobs::path(&text(&p, "name")).and_then(|f| std::fs::read(f).ok()).ok_or("That picture isn't there any more.")?;
            return Ok(json!(base64::engine::general_purpose::STANDARD.encode(bytes)));
        }
        _ => {}
    }
    // Only what it started here is its to work.
    let h = hosted(&from.id, &key).ok_or(DELETED_THERE)?;
    let s = &h.session;
    let on = p["on"] == true;
    match m {
        "send" => {
            if !once(s, &text(&p, "id")) {
                return Ok(json!({"queued": false}));
            }
            let files = p["files"].as_array().cloned().unwrap_or_default();
            // (Held, so a look between the two doesn't miss that it waits.)
            let mut sent = h.sent.lock().unwrap();
            let q = s.send_queued(text(&p, "text"), files, p["later"] == true);
            sent.queue.push((text(&p, "id"), q));
            return Ok(json!({"queued": true}));
        }
        "deliver" => {
            if once(s, &text(&p, "id")) {
                s.deliver(text(&p, "text"));
            }
        }
        "stop" => {
            let mut l = s.live.lock().unwrap();
            if l.busy {
                l.quiet_stop = p["quiet"] == true;
                drop(l);
                s.interrupt();
            }
        }
        "pause" if on && p["ultra"] == true => s.ultrapause(),
        "pause" if on => {
            s.request_pause();
        }
        "pause" => s.set_paused(false),
        "goal_pause" => s.set_goal_paused(on),
        "command" => s.command(if let Some(g) = p["goal"].as_str() {
            Command::Goal(g.to_string(), p["endless"] == true)
        } else if let Some(e) = p["effort"].as_str() {
            Command::Effort(e.to_string())
        } else {
            let provider = crate::providers::Kind::from_id(&text(&p, "provider")).ok_or("This Oak doesn't know that provider.")?;
            Command::Model(provider, text(&p, "model"))
        }),
        "revert" => s.rewind(match p["end"].as_u64() {
            Some(n) => RevertTo::End(n as usize),
            None => RevertTo::Block(p["msg"].as_u64().ok_or("Revert to where?")? as usize, p["block"].as_u64().unwrap_or(0) as usize, p["was"].clone()),
        }),
        "answer" => answer(s, &p)?,
        "rename" => {
            let mut c = s.conv.lock().unwrap();
            if crate::rename::apply_rename(&mut c, &text(&p, "title")) {
                c.save();
            }
        }
        "delete" => {
            let agents = s.agent_convs();
            agents.iter().filter_map(|id| find_session(id)).for_each(|a| a.delete());
            s.delete();
        }
        "release" => release(s),
        _ => return Err(format!("This Oak doesn't know \"{m}\": update it.")),
    }
    Ok(json!(true))
}

/// Whether message `id` is new to `s` (sent again when its answer was lost).
fn once(s: &Session, id: &str) -> bool {
    let mut c = s.conv.lock().unwrap();
    let Some(f) = &mut c.from else { return true };
    if f.seen.iter().any(|x| x == id) {
        return false;
    }
    f.seen.push(id.to_string());
    let over = f.seen.len().saturating_sub(SEEN);
    f.seen.drain(..over);
    c.save();
    true
}

/// Whether the computer that started `s` auto-approves attachments: then they
/// are for `s` and its subagents here too, as no one there sees the card.
fn auto_approve(s: &Session, on: bool) {
    let id = s.conv.lock().unwrap().id.clone();
    crate::approval::allow_from_peer(&id, on);
    s.agent_convs().iter().filter_map(|a| find_session(a)).for_each(|a| auto_approve(&a, on));
}

/// The computer that started it has no more to do with it: it pauses, and
/// is a conversation like the others here.
fn release(s: &Session) {
    auto_approve(s, false);
    let work = {
        let l = s.live.lock().unwrap();
        l.busy || l.ready_count() > 0
    };
    let mut c = s.conv.lock().unwrap();
    let Some(f) = c.from.take() else { return };
    HOSTED.lock().unwrap().remove(&(f.computer, f.key));
    if c.parent.as_deref().is_some_and(|p| p.starts_with(ELSEWHERE)) {
        c.parent = None;
    }
    let work = work || !c.inbox.is_empty();
    c.save();
    drop(c);
    if work {
        s.set_paused(true);
    }
}

/// Only the computers `ids` are connected now: what others started here is
/// let go, and mirrors of what runs on others end.
pub fn only_linked(ids: &[String]) {
    let kept = |id: &String| ids.contains(id);
    let theirs: Vec<Session> = HOSTED.lock().unwrap().iter().filter(|((c, _), _)| !kept(c)).map(|(_, h)| h.session.clone()).collect();
    theirs.iter().for_each(release);
    let ours: Vec<Session> = MIRRORS.lock().unwrap().values().cloned().collect();
    for s in ours {
        let end = {
            let c = s.conv.lock().unwrap();
            c.peer.as_ref().filter(|p| p.gone.is_empty() && !kept(&p.computer)).map(|p| p.name.clone())
        };
        if let Some(name) = end {
            s.lost(&format!("{name} isn't connected to this computer any more."));
        }
    }
}

fn answer(s: &Session, p: &Value) -> Result<(), String> {
    let mut l = s.live.lock().unwrap();
    // (Answered here meanwhile, or asked something else: too late.)
    let Some(a) = l.ask.as_mut().filter(|a| json!(a.listed()) == p["questions"]) else { return Ok(()) };
    if p["skipped"] == true {
        a.skipped = true;
    } else {
        let picked: Vec<Vec<bool>> = serde_json::from_value(p["picked"].clone()).map_err(|e| e.to_string())?;
        let other: Vec<(String, bool)> = serde_json::from_value(p["other"].clone()).map_err(|e| e.to_string())?;
        if picked.len() != a.picked.len() || other.len() != a.other.len() || picked.iter().zip(&a.picked).any(|(x, y)| x.len() != y.len()) {
            return Err("Those aren't its questions.".into());
        }
        (a.picked, a.other, a.sent) = (picked, other, true);
    }
    let apart = l.ask.take_if(|a| a.background);
    drop(l);
    if let Some(a) = apart {
        s.answer_questions(a);
    }
    Ok(())
}

/// Waits until something `computer` started here differs from what it has.
fn look(computer: &str, p: &Value) -> Value {
    let until = Instant::now() + Duration::from_secs(p["wait"].as_u64().unwrap_or(0)).min(WAIT);
    let empty = serde_json::Map::new();
    let have = p["have"].as_object().unwrap_or(&empty);
    loop {
        let here: Vec<(String, Hosted)> = HOSTED.lock().unwrap().iter().filter(|((c, _), _)| c == computer).map(|((_, k), h)| (k.clone(), h.clone())).collect();
        let mut out: Vec<Value> = have.keys().filter(|k| !here.iter().any(|(x, _)| x == *k)).map(|k| json!({"key": k, "gone": true})).collect();
        let mut size = 0;
        here.iter().for_each(|(_, h)| auto_approve(&h.session, p["auto_approve"] == true));
        for (key, h) in &here {
            if size > PART {
                break; // (The rest with the next.)
            }
            if let Some(e) = h.look(key, have.get(key).unwrap_or(&Value::Null)) {
                size += e.to_string().len();
                out.push(e);
            }
        }
        if !out.is_empty() || Instant::now() >= until || !peers::is_linked(computer) {
            return json!(out);
        }
        std::thread::sleep(TICK);
    }
}

/// What this computer can run, for the ones connected to it.
fn about() -> About {
    let s = store::load_settings();
    let mut used: Vec<(i64, String)> = SESSIONS
        .lock()
        .unwrap()
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .iter()
        .filter_map(|s| {
            let c = s.conv.lock().unwrap();
            let own = c.chat || c.peer.is_some() || crate::workbench_new::is_own_folder(&c.folder) || c.folder.as_os_str().is_empty();
            (!own).then(|| (c.last_message_at, c.folder.display().to_string()))
        })
        .collect();
    used.sort_by(|a, b| b.cmp(a));
    let mut folders: Vec<String> = vec![];
    for (_, f) in used {
        if folders.len() < 12 && !folders.contains(&f) {
            folders.push(f);
        }
    }
    let models = api::known_models().into_iter().map(|m| PeerModel { efforts: efforts(&m.id).into_iter().map(str::to_string).collect(), provider: m.provider.id().to_string(), id: m.id, name: m.name }).collect();
    About {
        name: peers::computer_name(),
        os: std::env::consts::OS.to_string(),
        provider: s.provider.unwrap_or_else(|| api::Provider::of(&s.model)).id().to_string(),
        folder: s.folder,
        model: s.model,
        effort: s.effort,
        folders,
        models,
    }
}

/// Starts what `from` asks for ("new"): a session of this Oak's, with its
/// prompt and tools. Asked again (its answer was lost), the one there is.
fn new(from: &Computer, key: &str, p: &Value) -> Result<Value, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if key.is_empty() {
        return Err("Which conversation?".into());
    }
    let said = |c: &Conversation| json!({"folder": c.folder.display().to_string(), "provider": c.provider().id(), "model": c.model, "effort": c.effort});
    if let Some(h) = hosted(&from.id, key) {
        return Ok(said(&h.session.conv.lock().unwrap()));
    }
    let ctx = crate::plugins::context().ok_or("Oak's window isn't up there yet.")?;
    let settings = store::load_settings();
    let models = api::known_models();
    let wanted = text(p, "model");
    let agent = p["agent"].as_u64();
    // (The user's own server takes one request at a time: not an agent's.)
    let has = |id: &str, provider: &str| models.iter().find(|m| m.id == id && (provider.is_empty() || m.provider.id() == provider) && (agent.is_none() || m.provider != api::Provider::Local)).cloned();
    let model = match has(&wanted, &text(p, "provider")).or_else(|| has(&wanted, "")) {
        Some(m) => m,
        None if p["strict"] == true && !wanted.is_empty() => {
            return Err(format!("It has no model {wanted}. Pick one of: {}.", models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>().join(", ")));
        }
        None => has(&settings.model, "").or_else(|| models.first().cloned()).ok_or("It has no models: add an account there.")?,
    };
    let now = api::now_ms();
    let id = (now..).map(|n| n.to_string()).find(|id| find_session(id).is_none()).unwrap_or_default();
    let given = text(p, "folder");
    let typed = if given.trim().is_empty() { settings.folder.trim() } else { given.trim() };
    let folder = if typed.is_empty() {
        let f = crate::workbench_new::work_folder(&id);
        std::fs::create_dir_all(&f).map_err(|e| format!("Couldn't make a folder for it: {e}"))?;
        f
    } else {
        let f = instructions::expand_home(typed, &instructions::user_home());
        if !f.is_dir() {
            return Err(format!("Folder not found there: {}", f.display()));
        }
        f
    };
    let effort = Some(text(p, "effort")).filter(|e| !e.is_empty()).unwrap_or(settings.effort);
    let custom_prompt = settings.custom_prompts.iter().find(|x| x.id == settings.role).cloned();
    let conv = Conversation {
        id: id.clone(),
        title: text(p, "title").head(60).to_string(),
        titled: !text(p, "title").is_empty(),
        folder,
        provider: Some(model.provider),
        effort: effort_for(&model.id, &effort),
        model: model.id,
        role: custom_prompt.as_ref().map_or_else(|| prompt::role(&settings.role).id.to_string(), |c| c.id.clone()),
        custom_prompt,
        tool_policy: settings.tool_policy,
        last_message_at: now,
        rolling: rolling::State { off: !settings.rolling, ..Default::default() },
        parent: agent.map(|_| format!("{ELSEWHERE}{}:{key}", from.id)),
        agent_id: agent.unwrap_or(0),
        spawner: agent.is_some() && p["can_spawn"] == true,
        from: Some(From { computer: from.id.clone(), name: from.name.clone(), key: key.to_string(), ..Default::default() }),
        ..Default::default()
    };
    if let Some(why) = agy::refuses_model(&conv, model.provider, &conv.model) {
        return Err(why);
    }
    let out = said(&conv);
    conv.save();
    crate::approval::allow_from_peer(&id, p["auto_approve"] == true);
    let s = Session::start(conv, ctx.clone());
    SPAWNED.lock().unwrap().push((id, s));
    ctx.request_repaint();
    Ok(out)
}
