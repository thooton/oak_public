//! Moving a conversation to the command center, where it goes on while this
//! computer is off, and back (the private repository's command/sessions.go
//! has the other end).
//!
//! There it is a session like an agent on another computer (`agent::peer`),
//! so once moved, the conversation here mirrors it. It takes its messages,
//! what its model sees of them, its goal and its reminders; of the files,
//! only those the user ticks: nothing is ticked at first, and a ticked
//! folder goes with all that is in it. They keep their paths there.
//!
//! It stops here before anything is sent, and becomes a mirror only once the
//! command center has it all: the two never work at once, and a move that
//! fails or is cancelled leaves it here as it was. Back, the files changed
//! there since come too; one also changed here meanwhile is kept, and the
//! other is put beside it.

use super::*;
use crate::agent::peer::Peer;
use crate::peers::{self, CENTER, Fail};
use crate::schedule::{self, SendIf, Task, When};
use crate::store::Conversation;
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How much of the files one request takes.
const PIECE: usize = 8 << 20;
/// About how much of the messages one takes.
const PART: usize = 3 << 20;
/// How long a lost connection is waited for.
const PATIENCE: Duration = Duration::from_secs(20 * 60);
/// Beside a file changed on both sides, the other one's name ends with this.
const OTHER: &str = ".from-command-center";
const DELETED: &str = ".oak-session/deleted.json";

/// The dialog, and the move it started.
pub(crate) struct Moving {
    id: String,
    back: bool,
    tree: Tree,
    work: Option<Arc<Work>>,
    error: Option<String>,
}

/// A move under way, on a thread of its own.
#[derive(Default)]
struct Work {
    stop: AtomicBool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    says: String,
    done: Option<Result<Conversation, String>>,
}

impl Work {
    fn say(&self, s: impl Into<String>) {
        self.state.lock().unwrap().says = s.into();
        if let Some(ctx) = crate::plugins::context() {
            ctx.request_repaint();
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.stop.load(Ordering::SeqCst) { Err(CANCELLED.into()) } else { Ok(()) }
    }
}

const CANCELLED: &str = "Cancelled.";

// ------------------------------------------------------------ the files

/// The files to pick from: some places, whose folders open.
#[derive(Default)]
struct Tree {
    places: Vec<(String, PathBuf)>,
    open: BTreeSet<PathBuf>,
    /// What is ticked: a folder stands for all in it.
    picked: BTreeSet<PathBuf>,
    listed: HashMap<PathBuf, Vec<(PathBuf, bool)>>,
    /// The sizes of what is ticked, as they are found.
    sizes: Arc<Mutex<HashMap<PathBuf, u64>>>,
}

impl Tree {
    fn new(places: Vec<(String, PathBuf)>) -> Tree {
        Tree { places, ..Default::default() }
    }

    /// Ticked, itself or with a folder it is in.
    fn has(&self, p: &Path) -> bool {
        p.ancestors().any(|a| self.picked.contains(a))
    }

    /// Something in it is ticked.
    fn partly(&self, p: &Path) -> bool {
        self.picked.iter().any(|x| x != p && x.starts_with(p))
    }

    fn list(&mut self, dir: &Path) -> Vec<(PathBuf, bool)> {
        self.listed
            .entry(dir.to_path_buf())
            .or_insert_with(|| {
                let mut all: Vec<(PathBuf, bool)> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| (e.path(), e.file_type().is_ok_and(|t| t.is_dir()))).collect();
                all.sort_by_key(|(p, d)| (!d, p.file_name().map(|n| n.to_string_lossy().to_lowercase())));
                all
            })
            .clone()
    }

    fn set(&mut self, p: &Path, on: bool) {
        if on {
            self.picked.retain(|x| !x.starts_with(p));
            self.picked.insert(p.to_path_buf());
            self.measure(p);
            return;
        }
        if self.picked.remove(p) {
            return;
        }
        // In a ticked folder: the rest of that stays ticked.
        let Some(top) = p.ancestors().find(|a| self.picked.contains(*a)).map(Path::to_path_buf) else { return };
        self.picked.remove(&top);
        let mut at = top;
        while at != p {
            let Some(next) = p.ancestors().find(|a| a.parent() == Some(at.as_path())).map(Path::to_path_buf) else { return };
            for (x, _) in self.list(&at) {
                if x != next {
                    self.measure(&x);
                    self.picked.insert(x);
                }
            }
            at = next;
        }
    }

    fn measure(&self, p: &Path) {
        let (sizes, p) = (self.sizes.clone(), p.to_path_buf());
        if sizes.lock().unwrap().contains_key(&p) {
            return;
        }
        std::thread::spawn(move || {
            let mut n = 0;
            let _ = walk(&p, &mut |_, m| {
                n += m.len();
                Ok(())
            });
            sizes.lock().unwrap().insert(p, n);
            if let Some(ctx) = crate::plugins::context() {
                ctx.request_repaint();
            }
        });
    }

    /// The size of all that is ticked; None while it is being found.
    fn size(&self) -> Option<u64> {
        let sizes = self.sizes.lock().unwrap();
        self.picked.iter().map(|p| sizes.get(p).copied()).sum()
    }

    fn show(&mut self, ui: &mut Ui, t: &Theme) {
        for (name, dir) in self.places.clone() {
            self.row(ui, t, &dir, true, &name, 0);
        }
    }

    fn row(&mut self, ui: &mut Ui, t: &Theme, p: &Path, dir: bool, name: &str, depth: usize) {
        let open = self.open.contains(p);
        ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 18.0);
            let (r, resp) = ui.allocate_exact_size(vec2(14.0, 18.0), if dir { Sense::click() } else { Sense::hover() });
            if dir {
                let icon = if open { crate::workbench::glyph::FOLDER_OPEN } else { crate::workbench::glyph::FOLDER };
                crate::workbench::icon(ui.painter(), r.center(), icon, 13.0, t.ink3);
            }
            let mut on = self.has(p);
            let part = !on && self.partly(p);
            if ui.add(egui::Checkbox::without_text(&mut on).indeterminate(part)).changed() {
                self.set(p, on);
            }
            let label = ui.add(egui::Label::new(RichText::new(name).color(t.ink)).truncate().sense(Sense::click()));
            if dir && (resp.clicked() || label.clicked()) {
                if open {
                    self.open.remove(p);
                } else {
                    self.open.insert(p.to_path_buf());
                }
            } else if label.clicked() {
                let on = !self.has(p);
                self.set(p, on);
            }
        });
        if dir && open {
            for (x, d) in self.list(p) {
                let name = x.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.row(ui, t, &x, d, &name, depth + 1);
            }
        }
    }
}

/// Every file and link in `p` (or it itself), without following links.
fn walk(p: &Path, f: &mut dyn FnMut(&Path, &std::fs::Metadata) -> Result<(), String>) -> Result<(), String> {
    // (Gone meanwhile, or not to be read: left out.)
    let Ok(m) = std::fs::symlink_metadata(p) else { return Ok(()) };
    if !m.is_dir() {
        return if m.is_file() || m.is_symlink() { f(p, &m) } else { Ok(()) };
    }
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        walk(&e.path(), f)?;
    }
    Ok(())
}

/// A path as it is on the command center's computers (Linux): the same, or
/// `/c/Users/sam` for `C:\Users\sam`.
fn there(p: &Path) -> String {
    let mut out = String::new();
    for c in p.components() {
        match c {
            Component::Prefix(x) => {
                out.push('/');
                out += x.as_os_str().to_string_lossy().trim_end_matches(':').to_lowercase().trim_start_matches(['\\', '/']).replace('\\', "/").as_str();
            }
            Component::Normal(x) => {
                out.push('/');
                out += &x.to_string_lossy();
            }
            _ => {}
        }
    }
    if out.is_empty() { "/".into() } else { out }
}

/// The path here of one there.
fn here(p: &str) -> PathBuf {
    let p = format!("/{}", p.trim_start_matches('/'));
    if cfg!(windows) {
        let mut parts = p[1..].splitn(2, '/');
        let (drive, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if drive.len() == 1 {
            return PathBuf::from(format!("{}:\\{}", drive.to_uppercase(), rest.replace('/', "\\")));
        }
    }
    PathBuf::from(p)
}

/// Takes the archive as it is written, and sends it a piece at a time.
struct Sender<'a> {
    key: &'a str,
    work: &'a Work,
    buf: Vec<u8>,
    sent: u64,
    total: u64,
    read: Arc<AtomicU64>,
    failed: Option<String>,
}

impl Sender<'_> {
    fn piece(&mut self) -> Result<(), String> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let since = Instant::now();
        loop {
            self.work.check()?;
            let share = (self.read.load(Ordering::Relaxed) as f64 / self.total.max(1) as f64 * 100.0).min(100.0);
            self.work.say(format!("Sending the files ({share:.0}%)"));
            let r = peers::raw_request(reqwest::Method::PUT, &format!("/sessions/{}/pack?at={}", self.key, self.sent), Some(self.buf.clone()), None, Duration::from_secs(600));
            match r {
                Ok(r) if r.status().is_success() => {
                    let have = r.json::<Value>().unwrap_or_default()["size"].as_u64().unwrap_or(0);
                    if have == self.sent + self.buf.len() as u64 {
                        self.sent = have;
                        self.buf.clear();
                        return Ok(());
                    }
                    // (A part of it came: the rest.)
                    if have > self.sent && have < self.sent + self.buf.len() as u64 {
                        self.buf.drain(..(have - self.sent) as usize);
                        self.sent = have;
                        continue;
                    }
                    return Err("The files didn't arrive as they were sent.".into());
                }
                Ok(r) if r.status().as_u16() < 500 => return Err(api::error_text(r)),
                _ if since.elapsed() > PATIENCE => return Err("The command center can't be reached.".into()),
                _ => {
                    self.work.say("Waiting for the connection");
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        }
    }
}

impl Write for Sender<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(b);
        if self.buf.len() >= PIECE
            && let Err(e) = self.piece()
        {
            self.failed = Some(e);
            return Err(std::io::Error::other("not sent"));
        }
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Writes `picked` as an archive to `out`.
fn pack<W: Write>(picked: &BTreeSet<PathBuf>, out: W, read: &AtomicU64) -> Result<W, String> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(out, flate2::Compression::fast()));
    tar.follow_symlinks(false);
    for p in picked {
        walk(p, &mut |f, m| {
            let name = there(f);
            let name = name.trim_start_matches('/');
            let mut h = tar::Header::new_gnu();
            h.set_metadata_in_mode(m, tar::HeaderMode::Complete);
            h.set_uid(0);
            h.set_gid(0);
            let e = if m.is_symlink() {
                let Ok(to) = std::fs::read_link(f) else { return Ok(()) };
                h.set_size(0);
                tar.append_link(&mut h, name, to)
            } else {
                let Ok(file) = std::fs::File::open(f) else { return Ok(()) };
                // (As long as it was, though it may be written to.)
                h.set_size(m.len());
                tar.append_data(&mut h, name, file.chain(std::io::repeat(0)).take(m.len()))
            };
            read.fetch_add(m.len(), Ordering::Relaxed);
            e.map_err(|e| format!("{}: {e}", f.display()))
        })?;
    }
    tar.into_inner().and_then(|z| z.finish()).map_err(|e| e.to_string())
}

/// Puts what was changed there where it was here; `since` is when it moved.
/// The files that were changed here too are given, and kept.
fn unpack(from: impl Read, since: i64, own: Option<(&str, &Path)>) -> Result<Vec<PathBuf>, String> {
    let mut both = vec![];
    let place = |name: &str| {
        let name = format!("/{}", name.trim_start_matches('/'));
        match own {
            // (Started there: its folder is one of this computer's now.)
            Some((folder, to)) => name.strip_prefix(folder).map(|rest| to.join(rest.trim_start_matches('/'))),
            None => Some(here(&name)),
        }
    };
    let changed = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|t| t.as_millis() as i64 > since));
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(from));
    for e in tar.entries().map_err(|e| e.to_string())? {
        let mut e = e.map_err(|e| e.to_string())?;
        let name = e.path().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
        if name == DELETED {
            let gone: Vec<String> = serde_json::from_reader(&mut e).map_err(|e| e.to_string())?;
            for p in gone.iter().filter_map(|g| place(g)).filter(|p| !changed(p)) {
                let _ = std::fs::remove_file(p);
            }
            continue;
        }
        let Some(mut p) = place(&name) else { continue };
        if since > 0 && changed(&p) {
            both.push(p.clone());
            p = PathBuf::from(format!("{}{OTHER}", p.display()));
        }
        let say = |e: std::io::Error| format!("{}: {e}", p.display());
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(say)?;
        }
        e.set_preserve_permissions(true);
        e.unpack(&p).map_err(say)?;
    }
    Ok(both)
}

// --------------------------------------------------------- the reminders

fn timer(t: &Task, now: i64) -> Value {
    let at = |ms: i64| chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339();
    let mut v = json!({
        "id": t.id, "name": t.name, "message": t.prompt, "next": at(t.next_at.max(now)), "check": t.check, "last": t.last, "left": t.left,
        "send_if": match t.send_if { SendIf::Ok => "ok", SendIf::Fails => "fails", SendIf::Changes => "changes" },
    });
    if t.until > 0 {
        v["until"] = json!(at(t.until));
    }
    match t.when {
        When::Once(_) => {}
        When::Every(min) => v["every"] = json!(min),
        When::Days { days, minute } => (v["days"], v["minute"]) = (json!(days), json!(minute)),
        // (There it is the times the line comes to.)
        When::Cron(_) => {
            let mut t0 = now;
            let times: Vec<String> = std::iter::from_fn(|| {
                t0 = t.when.next(t0)?;
                Some(at(t0))
            })
            .take(500)
            .collect();
            v["times"] = json!(times);
        }
    }
    v
}

fn task(v: &Value, conv: &str, folder: &Path) -> Option<Task> {
    let ms = |k: &str| v[k].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map_or(0, |t| t.timestamp_millis());
    let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let next = ms("next");
    let when = match () {
        _ if v["every"].as_u64().is_some_and(|n| n > 0) => When::Every(v["every"].as_u64()?),
        _ if v["days"].as_u64().is_some_and(|n| n > 0) => When::Days { days: v["days"].as_u64()? as u8, minute: v["minute"].as_u64().unwrap_or(0) as u16 },
        _ => When::Once(next.max(api::now_ms() + 5_000)),
    };
    Some(Task {
        name: text("name"),
        prompt: text("message"),
        by: conv.into(),
        conv: conv.into(),
        when,
        folder: folder.display().to_string(),
        left: v["left"].as_u64().unwrap_or(0) as u32,
        until: ms("until"),
        check: text("check"),
        send_if: match v["send_if"].as_str() {
            Some("fails") => SendIf::Fails,
            Some("changes") => SendIf::Changes,
            _ => SendIf::Ok,
        },
        last: text("last"),
        quiet: true,
        ..Default::default()
    })
}

// -------------------------------------------------------------- the moves

/// Asks the command center, again for a while after a lost connection.
fn ask(work: Option<&Work>, m: &str, p: Value) -> Result<Value, String> {
    let since = Instant::now();
    loop {
        if let Some(w) = work {
            w.check()?;
        }
        match peers::call(CENTER, m, p.clone()) {
            Ok(v) => return Ok(v),
            Err(Fail::No(e)) => return Err(e),
            Err(Fail::Away(e)) if since.elapsed() > PATIENCE => return Err(e),
            Err(Fail::Away(_)) => {
                if let Some(w) = work {
                    w.say("Waiting for the connection");
                }
                std::thread::sleep(Duration::from_secs(3));
            }
        }
    }
}

/// `all` in parts of about `PART`, each with where it starts.
fn parts(all: Vec<Value>) -> Vec<(usize, Vec<Value>)> {
    let (mut out, mut size): (Vec<(usize, Vec<Value>)>, usize) = (vec![(0, vec![])], 0);
    for (i, m) in all.into_iter().enumerate() {
        let n = m.to_string().len();
        if size > 0 && size + n > PART {
            out.push((i, vec![]));
            size = 0;
        }
        size += n;
        out.last_mut().expect("one at least").1.push(m);
    }
    out
}

/// Stops the conversation here, sends it and its files, and gives the mirror
/// that is to take its place.
fn send(s: &Session, picked: &BTreeSet<PathBuf>, work: &Work) -> Result<Conversation, String> {
    work.say("Stopping it here");
    let tasks = s.tasks.list();
    let busy = s.active();
    s.ultrapause();
    let since = Instant::now();
    while !s.live.lock().unwrap().pause_settled(true) {
        work.check()?;
        if since.elapsed() > Duration::from_secs(90) {
            return Err("It didn't stop here in time.".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut c = s.conv.lock().unwrap().clone();
    let id = c.id.clone();
    let scratch = agent::scratchpad(&mut c);
    let home = instructions::user_home();
    let now = api::now_ms();
    let timers: Vec<Value> = schedule::book().tasks.iter().filter(|t| t.conv == id && !t.off && t.next_at > 0).map(|t| timer(t, now)).collect();
    // The files in a ticked place that is a file count by its folder.
    let roots: Vec<String> = picked.iter().map(|p| there(p)).collect();
    work.say("Sending the conversation");
    let made = ask(Some(work), "import", json!({
        "key": id, "title": c.title, "folder": there(&c.folder), "home": there(&home), "scratch": there(&scratch), "roots": roots,
        "zone": crate::schedule_when::offset_at(now) / 60_000, "provider": c.provider().id(), "model": c.model, "effort": c.effort, "timers": timers,
        "goal_is": {"text": c.goal, "endless": c.goal_endless, "paused": c.goal_paused, "finished": c.goal_finished, "why": c.goal_justification},
    }))?;
    let n = c.messages.len();
    let mut at = 0;
    while at < n {
        let to = (at + 50).min(n);
        let mut some = c.messages.read_range(at, to);
        some.iter_mut().for_each(|m| {
            crate::blobs::externalize(m);
        });
        for (k, part) in parts(some) {
            ask(Some(work), "import_messages", json!({"key": id, "at": at + k, "messages": part}))?;
        }
        at = to;
        work.say(format!("Sending the conversation ({}%)", at * 100 / n));
    }
    for (k, part) in parts(agent::messages_to_move(&c)) {
        ask(Some(work), "import_view", json!({"key": id, "at": k, "messages": part}))?;
    }
    let mut size = 0;
    if !picked.is_empty() {
        let mut total = 0;
        for p in picked {
            walk(p, &mut |_, m| {
                total += m.len();
                Ok(())
            })?;
        }
        let read = Arc::new(AtomicU64::new(0));
        let mut out = Sender { key: &id, work, buf: vec![], sent: 0, total, read: read.clone(), failed: None };
        let packed = pack(picked, &mut out, &read).map(|_| ());
        if let Some(e) = out.failed.take() {
            return Err(e);
        }
        packed?;
        out.piece()?;
        size = out.sent;
    }
    work.say("Starting it there");
    let listed = |all: &BTreeSet<PathBuf>| all.iter().map(|p| there(p)).collect::<Vec<_>>().join("\n");
    let mut note = format!(
        "Automatic message from Oak, not from the user: this conversation has moved from the user's computer ({}) to their command center. Your commands now run on a cloud computer, not on that computer. \
         Of its files, only these came along, at the same paths:\n{}\nPrograms installed on that computer are not here unless they are in that list.",
        peers::computer_name(),
        if picked.is_empty() { "(none)".to_string() } else { listed(picked) }
    );
    if tasks != "No tasks." {
        note += &format!("\nThe background tasks that ran there were stopped:\n{tasks}");
    }
    if !timers.is_empty() {
        note += "\nYour reminders came along; TIME action=list shows them.";
    }
    let v = ask(Some(work), "import_go", json!({"key": id, "count": n, "pack": size, "note": note, "work": busy}))?;
    let center = peers::computer(CENTER).unwrap_or(peers::Computer { id: CENTER.into(), name: "Command center".into(), ..Default::default() });
    c.peer = Some(Peer::moved(&center, v["v"].as_str().unwrap_or("").into()));
    (c.paused, c.pause_queued) = (false, false);
    c.inbox.clear();
    c.quiet.clear();
    if let Some(p) = made["provider"].as_str().and_then(providers::Kind::from_id) {
        c.provider = Some(p);
    }
    c.model = made["model"].as_str().unwrap_or(&c.model).to_string();
    c.effort = made["effort"].as_str().unwrap_or(&c.effort).to_string();
    Ok(c)
}

/// Stops the conversation there, takes what was changed, and gives the
/// conversation that is to go on here.
fn fetch(s: &Session, work: &Work) -> Result<Conversation, String> {
    let id = s.conv.lock().unwrap().id.clone();
    work.say("Stopping it there");
    let out = loop {
        let v = ask(Some(work), "export", json!({"key": id}))?;
        if v["ready"] == true {
            break v;
        }
        work.say("Saving its files there");
        std::thread::sleep(Duration::from_secs(1));
    };
    // Its last messages come as they always do (`peer::follow`).
    work.say("Taking its messages");
    let since = Instant::now();
    while s.conv.lock().unwrap().peer.as_ref().is_some_and(|p| p.have() != out["v"].as_str().unwrap_or("")) {
        work.check()?;
        if since.elapsed() > PATIENCE {
            return Err("Its last messages didn't come.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let size = out["work"].as_u64().unwrap_or(0);
    let file = store::dir().join(format!("moving-{id}.tgz"));
    if size > 0 {
        let _ = std::fs::remove_file(&file);
        take(&id, &file, size, work)?;
    }
    work.check()?;
    let mut c = s.conv.lock().unwrap().clone();
    let moved = c.peer.take().map_or(0, |p| p.moved);
    let folder = out["folder"].as_str().unwrap_or("").to_string();
    if moved == 0 {
        c.folder = crate::workbench_new::work_folder(&id);
        std::fs::create_dir_all(&c.folder).map_err(|e| e.to_string())?;
    }
    let mut note = "Automatic message from Oak, not from the user: this conversation has moved from the command center back to the user's computer. Your commands run there again, and the files you changed on the cloud computer are back in their places.".to_string();
    if size > 0 {
        work.say("Putting its files in place");
        let f = std::fs::File::open(&file).map_err(|e| e.to_string())?;
        let own = (moved == 0).then_some((folder.as_str(), c.folder.as_path()));
        let both = unpack(std::io::BufReader::new(f), moved, own)?;
        let _ = std::fs::remove_file(&file);
        if !both.is_empty() {
            note += &format!("\nThese were changed here too meanwhile: they were kept as they are here, and yours are beside them, with {OTHER} after the name:\n{}", both.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
        }
    }
    let warning = out["warning"].as_str().unwrap_or("");
    if !warning.is_empty() {
        note += &format!("\n{warning}");
    }
    let settings = store::load_settings();
    c.rolling.off = !settings.rolling;
    c.rolling.measured.clear();
    let cut = out["cut"].as_u64().unwrap_or(0) as usize;
    if let Some(text) = out["summary"].as_str().filter(|t| !t.is_empty())
        && cut > c.rolling.base()
        && cut < c.messages.len()
    {
        c.rolling.summary = Some(rolling::Summary { cut, text: text.into(), made_at: api::now_ms(), clear: cut });
    }
    (c.paused, c.pending_ask, c.limit_wait) = (false, Value::Null, None);
    c.inbox = vec![note];
    if out["was_busy"] != true && (c.goal.is_empty() || c.goal_paused || c.goal_finished) {
        // (It had nothing to do: it hears of it with what comes next.)
        c.paused = true;
    }
    let tasks: Vec<Task> = out["timers"].as_array().into_iter().flatten().filter_map(|v| task(v, &id, &c.folder)).collect();
    let now = api::now_ms();
    schedule::change(|b| {
        b.tasks.retain(|t| t.conv != id || !t.quiet);
        tasks.into_iter().for_each(|t| {
            b.put(t, now);
        });
    });
    Ok(c)
}

/// Takes the file of its changes, going on where a lost connection stopped.
fn take(id: &str, file: &Path, size: u64, work: &Work) -> Result<(), String> {
    let mut out = std::fs::File::create(file).map_err(|e| e.to_string())?;
    let (mut have, mut since) = (0, Instant::now());
    while have < size {
        work.check()?;
        let r = peers::raw_request(reqwest::Method::GET, &format!("/sessions/{id}/work"), None, Some(have), Duration::from_secs(3600));
        match r {
            Ok(mut r) if r.status().is_success() => {
                let mut buf = vec![0; 256 << 10];
                while let Ok(n @ 1..) = r.read(&mut buf) {
                    out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                    have += n as u64;
                    since = Instant::now();
                    work.check()?;
                    work.say(format!("Taking its files ({}%)", have * 100 / size));
                }
            }
            Ok(r) if r.status().as_u16() < 500 => return Err(api::error_text(r)),
            _ if since.elapsed() > PATIENCE => return Err("The command center can't be reached.".into()),
            _ => std::thread::sleep(Duration::from_secs(3)),
        }
    }
    Ok(())
}

// -------------------------------------------------------------- the window

/// Whether conversation `c` runs on the command center.
fn is_there(c: &Conversation) -> bool {
    c.peer.as_ref().is_some_and(|p| p.computer == CENTER && p.gone.is_empty() && p.start.is_null())
}

#[oak_macros::by_module]
impl App {
    /// In a conversation's menu: moving it to the command center, or back.
    pub(crate) fn move_button(&mut self, ui: &mut Ui, id: &str) -> bool {
        let Some(s) = self.sessions.get(id) else { return false };
        let (back, can) = {
            let c = s.conv.lock().unwrap();
            (is_there(&c), c.peer.is_none() && c.from.is_none() && c.external.is_none() && c.parent.is_none() && !c.chat && c.side_chat_of.is_none())
        };
        if !back && !(can && peers::is_linked(CENTER)) || crate::overseer::is(id) || self.is_temporary(id) {
            return false;
        }
        let (label, tip) = if back { ("Move to this computer…", "It stops there and goes on here, with the files it changed") } else { ("Move to command center…", "It goes on there while your computers are off") };
        let clicked = ui.add_enabled(peers::online(CENTER) && self.moving.is_none(), Button::new(label)).on_hover_text(tip).on_disabled_hover_text("The command center can't be reached now").clicked();
        if clicked {
            let mut places = vec![];
            if !back {
                let mut c = s.conv.lock().unwrap();
                let home = instructions::user_home();
                let folder = c.folder.clone();
                if !folder.as_os_str().is_empty() && folder != home {
                    places.push((format!("Working folder, {}", folder.display()), folder));
                }
                places.push(("Scratchpad".to_string(), agent::scratchpad(&mut c)));
                places.push((format!("Home, {}", home.display()), home));
            }
            self.moving = Some(Moving { id: id.into(), back, tree: Tree::new(places), work: None, error: None });
        }
        clicked
    }

    /// Asks what goes along, and shows how the move goes.
    pub(crate) fn move_dialog(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(m) = &mut self.moving else { return };
        let Some(s) = self.sessions.get(&m.id).cloned() else {
            self.moving = None;
            return;
        };
        let done = m.work.as_ref().and_then(|w| w.state.lock().unwrap().done.take());
        match done {
            Some(Ok(conv)) => {
                let (id, back) = (m.id.clone(), m.back);
                self.moving = None;
                self.moved(&id, back, conv, ctx);
                return;
            }
            Some(Err(e)) => {
                m.work = None;
                m.error = (e != CANCELLED).then_some(e);
            }
            None => {}
        }
        let (mut go, mut close) = (false, false);
        let running = m.work.is_some();
        let modal = crate::widgets::dialog("chat-move", t).show(ctx, |ui| {
            ui.set_width(crate::look::dialog_width(ui.ctx(), if m.back { 340.0 } else { 480.0 }));
            ui.label(RichText::new(if m.back { "Move to this computer" } else { "Move to command center" }).size(16.0).color(t.ink));
            if let Some(w) = &m.work {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(&w.state.lock().unwrap().says).color(t.ink2));
                });
            } else if m.back {
                ui.label(RichText::new("It stops there and goes on here. The files it changed come back to their places. If you changed one here too, yours stays, and its version is put beside it.").color(t.ink2));
            } else {
                ui.label(RichText::new("Pick the files it takes along. It has no others there. Commands it runs on this computer stop.").color(t.ink2));
                ui.add_space(4.0);
                ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| m.tree.show(ui, t));
                let words = match (m.tree.picked.is_empty(), m.tree.size()) {
                    (true, _) => "Nothing picked".to_string(),
                    (_, Some(n)) => crate::look::size_text(n),
                    _ => "Adding up the size…".to_string(),
                };
                ui.label(RichText::new(words).color(t.ink3));
            }
            if let Some(e) = &m.error {
                crate::widgets::error_note(ui, t, e);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                go = ui.add_enabled(!running, Button::new("Move")).clicked();
                close = ui.button("Cancel").clicked();
            });
        });
        if let Some(w) = m.work.as_ref().filter(|_| close) {
            w.stop.store(true, Ordering::SeqCst);
            w.say("Cancelling");
            return;
        }
        if close || modal.should_close() && !running {
            self.moving = None;
            return;
        }
        if go {
            m.error = None;
            let work = Arc::new(Work::default());
            m.work = Some(work.clone());
            let (back, picked) = (m.back, m.tree.picked.clone());
            std::thread::spawn(move || {
                let was = s.pause_on();
                let done = if back { fetch(&s, &work) } else { send(&s, &picked, &work) };
                if done.is_err() {
                    // It stays where it was, and goes on as it did.
                    let id = s.conv.lock().unwrap().id.clone();
                    if back {
                        let _ = peers::call(CENTER, "pause", json!({"key": id, "on": was}));
                    } else {
                        let _ = peers::call(CENTER, "delete", json!({"key": id}));
                        s.set_paused(was);
                    }
                }
                work.state.lock().unwrap().done = Some(done);
                work.say("");
            });
        }
    }

    /// `conv` takes the place of the conversation that has moved.
    fn moved(&mut self, id: &str, back: bool, conv: Conversation, ctx: &egui::Context) {
        let Some(old) = self.sessions.get(id) else { return };
        old.step_aside();
        if !back {
            schedule::change(|b| b.tasks.retain(|t| t.conv != id));
        }
        conv.save();
        let s = Session::start(conv, ctx.clone());
        self.sessions.insert(id.to_string(), s);
        if back {
            let id = id.to_string();
            std::thread::spawn(move || ask(None, "delete", json!({"key": id})));
        }
        crate::view::toast(crate::view::Tone::Good, if back { "It is on this computer again" } else { "It goes on, on the command center" });
    }
}

#[cfg(test)]
#[path = "center_move_tests.rs"]
mod tests;
