//! The schedule: messages Oak sends by itself at a set time (`Task`), each to
//! a new conversation, to one of its own or to one that is there, and what
//! became of the latest (`Run`), which Home shows as its Activity. The user
//! makes tasks on the pages of `workbench_schedule.rs`, and a model with the
//! TIME kit makes them for itself or for the user (`schedule_tool.rs`).
//! `schedule_when.rs` has when they run.
//!
//! It is one for the app (`book`, `change`), kept in `schedule.json` in
//! Oak's folder. The window looks at it
//! about once a second (`App::run_schedule`), minimized too, so tasks run
//! only while Oak does: one that came due while Oak was closed runs once
//! when Oak starts, however many times it was missed. A task whose last run
//! is still at work is skipped until its next time. One with a `check` runs
//! that command first, on a thread of its own, and sends its message only
//! when it says so.
//!
//! What a model set for itself (`Task::quiet`) is no business of the
//! user's: it waits until its conversation is idle, makes no Activity and is
//! gone once it is over.

use super::*;
pub(crate) use crate::schedule_when::{ALL_DAYS, DAYS, WEEKDAYS, When, at_minute, minute_words, parse_minute};
use oak_sdk::host::NewConversation;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Instant;

/// The runs kept, the latest first.
const RUNS_KEPT: usize = 40;
/// After Oak starts, the schedule waits this long: the accounts and the
/// vault are loading.
const SETTLE: Duration = Duration::from_secs(12);
/// A run isn't called finished sooner than this after its message went.
const RUN_MIN_MS: i64 = 4_000;
/// How long a check may take, and how much of what it printed is kept.
const CHECK_TIMEOUT: Duration = Duration::from_secs(60);
const SAID: usize = 2_000;

/// What a check has to say for the message to come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SendIf {
    /// It succeeds (exit code 0).
    #[default]
    Ok,
    Fails,
    /// It prints something else than the last time.
    Changes,
}

/// What a check came to.
pub(crate) struct Seen {
    /// None when it didn't end in time or didn't start.
    pub(crate) code: Option<i32>,
    /// The end of what it printed.
    pub(crate) said: String,
}

impl Seen {
    pub(crate) fn words(&self) -> String {
        let how = match self.code {
            Some(0) => "it succeeded".to_string(),
            Some(n) => format!("it failed with exit code {n}"),
            None => format!("it didn't finish (it has {}s)", CHECK_TIMEOUT.as_secs()),
        };
        if self.said.is_empty() { format!("{how} and printed nothing.") } else { format!("{how} and printed:\n{}", self.said) }
    }
}

/// Runs `task`'s check once, in its folder (bash, as EXECUTE does).
pub(crate) fn look(task: &Task) -> Seen {
    let folder = if task.folder.is_empty() { crate::temp_dir() } else { instructions::expand_home(&task.folder, &instructions::user_home()) };
    let p = match crate::tasks::spawn(&task.check, &folder) {
        Ok(p) => p,
        Err(e) => return Seen { code: None, said: e },
    };
    let code = p.wait_exit(CHECK_TIMEOUT);
    if code.is_none() {
        p.kill();
    }
    let all = p.take_new(usize::MAX).0;
    let all = all.trim();
    Seen { code, said: all[all.ceil_char_boundary(all.len().saturating_sub(SAID))..].to_string() }
}

/// Something Oak does by itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Task {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// The message sent.
    pub(crate) prompt: String,
    /// The conversation whose model set it; empty when the user did.
    pub(crate) by: String,
    pub(crate) when: When,
    /// The conversation it goes to; empty for a new one each time, in
    /// `folder` with `model` and `effort`.
    pub(crate) conv: String,
    /// It goes to one new conversation, made the first time (`conv` then).
    pub(crate) own: bool,
    pub(crate) folder: String,
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) off: bool,
    /// When it is next due (0: never).
    pub(crate) next_at: i64,
    /// How many more times its message comes, and the time after which it
    /// doesn't (0: no end).
    pub(crate) left: u32,
    pub(crate) until: i64,
    /// A command run at each time ("" for none), what it has to say for the
    /// message to come, and what it printed last.
    pub(crate) check: String,
    pub(crate) send_if: SendIf,
    pub(crate) last: String,
    /// How often its message came.
    pub(crate) came: u32,
    /// A model's reminder to itself (see the top).
    pub(crate) quiet: bool,
}

impl Default for Task {
    fn default() -> Self {
        Task {
            id: 0,
            name: String::new(),
            prompt: String::new(),
            by: String::new(),
            when: When::Days { days: ALL_DAYS, minute: 9 * 60 },
            conv: String::new(),
            folder: String::new(),
            provider: String::new(),
            model: String::new(),
            effort: String::new(),
            own: false,
            off: false,
            next_at: 0,
            left: 0,
            until: 0,
            check: String::new(),
            send_if: SendIf::Ok,
            last: String::new(),
            came: 0,
            quiet: false,
        }
    }
}

impl Task {
    fn due(&self, now: i64) -> bool {
        !self.off && self.next_at > 0 && self.next_at <= now
    }

    /// When it runs after `now`, by its last time and its end (0: never). A
    /// check has its last look at the end itself.
    pub(crate) fn after(&self, now: i64) -> i64 {
        let next = match self.when {
            When::Every(_) if self.next_at > now => self.next_at,
            // (By whole steps from when it was due, so it doesn't drift.)
            When::Every(min) if self.next_at > 0 => {
                let step = min.max(1) as i64 * 60_000;
                self.next_at + ((now - self.next_at) / step + 1) * step
            }
            when => when.next(now).unwrap_or(0),
        };
        match () {
            _ if self.until == 0 || next <= self.until => next,
            _ if !self.check.is_empty() && self.until > now => self.until,
            _ => 0,
        }
    }

    /// Whether its message comes after its check came to `seen`.
    pub(crate) fn comes(&self, seen: &Seen) -> bool {
        match self.send_if {
            SendIf::Ok => seen.code == Some(0),
            SendIf::Fails => seen.code != Some(0),
            SendIf::Changes => seen.said != self.last,
        }
    }

    /// What it is called where its message is given: not by the start of
    /// that message, as one without a name of its own is.
    fn called(&self) -> &str {
        if self.name.is_empty() || crate::look::one_line(&self.prompt).starts_with(&self.name) { "Reminder" } else { &self.name }
    }

    /// When it runs, on what condition and until when.
    pub(crate) fn words(&self) -> String {
        let mut s = self.when.words();
        if !self.check.is_empty() {
            s += match self.send_if {
                SendIf::Ok => ", if its check succeeds",
                SendIf::Fails => ", if its check fails",
                SendIf::Changes => ", if what its check prints changed",
            };
        }
        if self.left > 0 && !matches!(self.when, When::Once(_)) {
            let more = if self.came == 0 { "" } else { " more" };
            s += &if self.left == 1 { format!(", once{more}") } else { format!(", {}{more} times", self.left) };
        }
        if self.until > 0 {
            s += &format!(", until {} at {}", crate::time::month_day(self.until), crate::time::clock12(self.until, crate::schedule_when::offset_at(self.until)));
        }
        s
    }
}

/// A time a task ran.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Run {
    pub(crate) task: u64,
    pub(crate) name: String,
    /// The conversation it went to ("" when it couldn't start).
    pub(crate) conv: String,
    pub(crate) at: i64,
    /// When it was done (0: not yet).
    pub(crate) done_at: i64,
    /// Why it failed.
    pub(crate) error: String,
}

/// What `schedule.json` holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Book {
    pub(crate) next_id: u64,
    pub(crate) tasks: Vec<Task>,
    /// The latest first.
    pub(crate) runs: Vec<Run>,
}

impl Book {
    fn path() -> std::path::PathBuf {
        store::dir().join("schedule.json")
    }

    /// The schedule on disk. A file that doesn't read is put aside, not
    /// written over.
    fn read() -> Book {
        let path = Self::path();
        let Ok(raw) = std::fs::read(&path) else { return Book::default() };
        serde_json::from_slice(&raw).unwrap_or_else(|e| {
            crate::log_crash(&format!("schedule.json can't be read ({e}): kept as schedule.json.bad"));
            let _ = std::fs::rename(&path, path.with_extension("json.bad"));
            Book::default()
        })
    }

    fn save(&self) {
        // (Under test the folder is the user's own.)
        if cfg!(test) {
            return;
        }
        if let Ok(s) = serde_json::to_vec_pretty(self) {
            let _ = store::write_atomic(&Self::path(), s);
        }
    }

    /// Adds `task`, or replaces the one with its id, due next from `now`.
    pub(crate) fn put(&mut self, mut task: Task, now: i64) -> u64 {
        // (Due anew, not by its last time.)
        task.next_at = 0;
        task.next_at = if task.off { 0 } else { task.after(now) };
        if task.id == 0 {
            self.next_id += 1;
            task.id = self.next_id;
        }
        let id = task.id;
        match self.tasks.iter_mut().find(|t| t.id == id) {
            Some(t) => *t = task,
            None => self.tasks.push(task),
        }
        id
    }

    /// The tasks due at `now`, but for those `held`, each then due at its
    /// next time (one that has none is off).
    pub(crate) fn take_due(&mut self, now: i64, held: &[u64]) -> Vec<Task> {
        let mut due = vec![];
        for t in self.tasks.iter_mut().filter(|t| t.due(now) && !held.contains(&t.id)) {
            due.push(t.clone());
            t.next_at = t.after(now);
            t.off = t.next_at == 0;
        }
        due
    }

    /// The message of task `id` went: one time less is left.
    pub(crate) fn sent(&mut self, id: u64) {
        let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) else { return };
        t.came += 1;
        if t.left > 0 {
            t.left -= 1;
            if t.left == 0 {
                (t.off, t.next_at) = (true, 0);
            }
        }
    }

    /// A quiet task that is over goes.
    pub(crate) fn end(&mut self, id: u64) {
        self.tasks.retain(|t| t.id != id || !t.quiet || !t.off);
    }

    fn add_run(&mut self, run: Run) {
        self.runs.insert(0, run);
        self.runs.truncate(RUNS_KEPT);
    }
}

/// The checks that came to something, by task, for the window to act on.
static LOOKED: Mutex<Vec<(u64, Seen)>> = Mutex::new(vec![]);
/// The tasks a model asked to run now.
static ASKED: Mutex<Vec<u64>> = Mutex::new(vec![]);

/// Has the window run task `id` now.
pub(crate) fn ask_now(id: u64) {
    ASKED.lock().unwrap_or_else(|e| e.into_inner()).push(id);
}

fn take<T>(of: &Mutex<Vec<T>>) -> Vec<T> {
    std::mem::take(&mut *of.lock().unwrap_or_else(|e| e.into_inner()))
}

static BOOK: Mutex<Book> = Mutex::new(Book { next_id: 0, tasks: vec![], runs: vec![] });

fn lock() -> std::sync::MutexGuard<'static, Book> {
    BOOK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads the schedule from disk, as Oak starts.
pub(crate) fn load() {
    *lock() = Book::read();
}

/// The schedule as it is now.
pub(crate) fn book() -> Book {
    lock().clone()
}

/// Changes the schedule and saves it. `f` takes no other lock: a model's
/// thread changes it too.
pub(crate) fn change<R>(f: impl FnOnce(&mut Book) -> R) -> R {
    let mut b = lock();
    let r = f(&mut b);
    b.save();
    r
}

/// The conversation a model's TIME call comes from.
#[derive(Clone)]
pub(crate) struct Me {
    pub(crate) id: String,
    pub(crate) folder: String,
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) beats: Vec<store::Heartbeat>,
    /// A subagent, whose reminders are only its own.
    pub(crate) sub: bool,
    /// Whether it may run commands.
    pub(crate) runs: bool,
}

impl Me {
    pub(crate) fn of(c: &Conversation) -> Me {
        Me {
            id: c.id.clone(),
            folder: c.folder.display().to_string(),
            provider: c.provider().id().to_string(),
            model: c.model.clone(),
            effort: c.effort.clone(),
            beats: c.heartbeats.clone(),
            sub: c.parent.is_some(),
            runs: !c.chat && c.tool_policy.allows("EXECUTE"),
        }
    }
}

/// `s` with its first letter small, for the middle of a sentence.
pub(crate) fn lower(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect())
}

/// Where a run stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Stand {
    Working,
    Asking,
    Paused,
    /// Waiting for its account's usage limit.
    Limit,
    Done,
    Failed,
}

#[derive(Default)]
pub(crate) struct State {
    started: Option<Instant>,
    looked: Option<Instant>,
    /// The tasks whose check is running.
    checking: std::collections::HashSet<u64>,
}

impl App {
    /// Sends what is due and sees what became of the runs: every frame's
    /// `logic`, which comes with the window minimized too.
    pub(crate) fn run_schedule(&mut self, ctx: &egui::Context) {
        let started = *self.schedule.started.get_or_insert_with(Instant::now);
        // (A model may add the first one at any time.)
        let waiting = !LOOKED.lock().unwrap_or_else(|e| e.into_inner()).is_empty() || !ASKED.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
        if cfg!(test) || (!waiting && self.schedule.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(1))) {
            return;
        }
        if started.elapsed() < SETTLE {
            ctx.request_repaint_after(SETTLE - started.elapsed());
            return;
        }
        self.schedule.looked = Some(Instant::now());
        let now = api::now_ms();
        let before = book();
        if before.tasks.is_empty() && before.runs.is_empty() {
            return;
        }
        let held: Vec<u64> = before.tasks.iter().filter(|t| t.due(now) && self.holds(t)).map(|t| t.id).collect();
        let due = if before.tasks.iter().any(|t| t.due(now) && !held.contains(&t.id)) { change(|b| b.take_due(now, &held)) } else { vec![] };
        for task in due {
            if task.check.is_empty() {
                self.send_due(&task, now, "", ctx);
            } else if self.schedule.checking.insert(task.id) {
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let seen = look(&task);
                    LOOKED.lock().unwrap_or_else(|e| e.into_inner()).push((task.id, seen));
                    ctx.request_repaint();
                });
            }
        }
        for (id, seen) in take(&LOOKED) {
            self.schedule.checking.remove(&id);
            // (One stopped meanwhile is gone.)
            let Some(task) = book().tasks.into_iter().find(|t| t.id == id) else { continue };
            change(|b| {
                if let Some(t) = b.tasks.iter_mut().find(|t| t.id == id) {
                    t.last = seen.said.clone();
                }
            });
            let note = format!("\nIts check, `{}`: {}", crate::look::one_line(&task.check), seen.words());
            if task.comes(&seen) {
                self.send_due(&task, now, &note, ctx);
            } else if task.off && task.came == 0 {
                // Whoever waits for it hears that it never came.
                self.send_due(&task, now, &format!("\nThis is over without what it waited for.{note}"), ctx);
            } else {
                change(|b| b.end(id));
            }
        }
        for id in take(&ASKED) {
            if let Some(task) = book().tasks.into_iter().find(|t| t.id == id) {
                self.run_task(&task, now, "", ctx);
            }
        }
        self.end_runs(now);
        // Back in time for the next one, or soon while one is at work.
        let after = book();
        let next = after.tasks.iter().filter(|t| !t.off && t.next_at > 0).map(|t| if held.contains(&t.id) { now + 2_000 } else { t.next_at }).min();
        let running = after.runs.iter().any(|r| r.done_at == 0);
        let wait = next.map_or(60_000, |at| (at - now).clamp(500, 60_000)).min(if running { 2_000 } else { 60_000 });
        ctx.request_repaint_after(Duration::from_millis(wait as u64));
    }

    /// Whether a due task waits: a model's reminder to itself, until its
    /// conversation is idle. (With a check it is about something that just
    /// happened, so it doesn't.)
    fn holds(&self, task: &Task) -> bool {
        task.quiet && task.check.is_empty() && self.sessions.contains_key(&task.conv) && self.stand(&Run { conv: task.conv.clone(), ..Default::default() }) != Stand::Done
    }

    /// Runs `task`, which is due, unless its last time is still at work or
    /// its last message still unread; `note` goes with its message.
    fn send_due(&mut self, task: &Task, now: i64, note: &str, ctx: &egui::Context) {
        let busy = book().runs.iter().find(|r| r.task == task.id).is_some_and(|r| r.done_at == 0 && self.stand(r) == Stand::Working);
        let head = format!("{}{} (", crate::agent::SCHEDULE_TAG, task.called());
        let unread = self.sessions.get(&task.conv).is_some_and(|s| s.conv.lock().unwrap().inbox.iter().any(|m| m.starts_with(&head) && m.contains(&task.prompt)));
        if (busy || unread) && !matches!(task.when, When::Once(_)) {
            return;
        }
        self.run_task(task, now, note, ctx);
        change(|b| {
            b.sent(task.id);
            b.end(task.id);
        });
    }

    /// Runs `task` now and notes it, `note` after its message. The tabs stay
    /// as they are.
    pub(crate) fn run_task(&mut self, task: &Task, now: i64, note: &str, ctx: &egui::Context) {
        // It comes from the schedule, not as a message the user typed now;
        // and what a model wrote isn't the user's word, so it says so.
        let whose = if task.by.is_empty() {
            "set by the user".to_string()
        } else if task.by == task.conv {
            "set by you in this conversation, not by the user".to_string()
        } else {
            let title = self.sessions.get(&task.by).map(|s| s.conv.lock().unwrap().title.clone()).unwrap_or_default();
            format!("set by the agent of another conversation, not by the user: {title}")
        };
        // (By a model: how to end it, while there is more of it to come.)
        let more = book().tasks.iter().any(|t| t.id == task.id && t.next_at > 0 && task.left != 1);
        let foot = if task.by.is_empty() || !more { String::new() } else { format!("\n{} id {} ends it when it is no longer needed.", crate::tools::call_name("TIME_STOP"), task.id) };
        let text = format!("{}{} ({}, {whose}): {}{note}{foot}</schedule>", crate::agent::SCHEDULE_TAG, task.called(), lower(&task.when.words()), task.prompt);
        let own = task.own && !self.sessions.contains_key(&task.conv);
        let sent = if task.conv.is_empty() || own {
            // (One without a folder works in one of its own, not in the
            // New tab's.)
            let folder = if task.folder.is_empty() {
                let own = crate::workbench_new::work_folder(&format!("{now}-{}", task.id));
                let _ = std::fs::create_dir_all(&own);
                own.display().to_string()
            } else {
                task.folder.clone()
            };
            let new = NewConversation {
                title: task.name.clone(),
                folder,
                provider: task.provider.clone(),
                model: task.model.clone(),
                effort: task.effort.clone(),
                ..Default::default()
            };
            let role = self.settings.role.clone();
            self.make_conversation(new, role, ctx)
        } else if self.sessions.contains_key(&task.conv) {
            Ok(task.conv.clone())
        } else {
            Err("Its conversation was deleted".to_string())
        };
        if let Some(s) = sent.as_ref().ok().and_then(|id| self.sessions.get(id)) {
            s.deliver(text);
        }
        if task.quiet {
            // (Its conversation was deleted: so is what it set.)
            if sent.is_err() {
                change(|b| b.tasks.retain(|t| t.id != task.id));
            }
            return;
        }
        let mut run = Run { task: task.id, name: task.name.clone(), at: now, ..Default::default() };
        match sent {
            Ok(conv) => run.conv = conv,
            Err(e) => {
                crate::view::toast(crate::view::Tone::Bad, &format!("{} couldn't start: {e}", task.name));
                run.done_at = now;
                run.error = e;
            }
        }
        let gone = !task.conv.is_empty() && !own && run.conv.is_empty();
        change(|b| {
            if let Some(t) = b.tasks.iter_mut().find(|t| own && t.id == task.id) {
                t.conv = run.conv.clone();
            }
            b.add_run(run);
            // Its conversation won't come back: it says so once.
            if let Some(t) = b.tasks.iter_mut().find(|t| gone && t.id == task.id) {
                (t.off, t.next_at) = (true, 0);
            }
        });
        self.bench.forget_seen();
    }

    /// Where `run` stands, by its conversation unless it is done.
    pub(crate) fn stand(&self, run: &Run) -> Stand {
        if run.done_at > 0 {
            return if run.error.is_empty() { Stand::Done } else { Stand::Failed };
        }
        let Some(s) = self.sessions.get(&run.conv) else { return Stand::Done };
        // (Never both locks at once.)
        let (busy, asks) = {
            let l = s.live.lock().unwrap();
            (l.busy || !l.queued.is_empty(), l.waits_for_answers())
        };
        let c = s.conv.lock().unwrap();
        match () {
            _ if asks || !c.pending_ask.is_null() => Stand::Asking,
            _ if c.paused => Stand::Paused,
            _ if c.limit_wait.is_some() => Stand::Limit,
            _ if busy || !c.inbox.is_empty() => Stand::Working,
            _ => Stand::Done,
        }
    }

    /// Marks the runs that are done, saying so.
    fn end_runs(&mut self, now: i64) {
        let mut ended = vec![];
        for r in book().runs {
            if r.done_at == 0 && now - r.at >= RUN_MIN_MS && self.stand(&r) == Stand::Done {
                let error = match self.sessions.get(&r.conv) {
                    Some(s) => s.live.lock().unwrap().error.clone().unwrap_or_default(),
                    None => "Its conversation was deleted".into(),
                };
                ended.push(Run { done_at: now, error: crate::look::one_line(&error), ..r });
            }
        }
        if ended.is_empty() {
            return;
        }
        for r in &ended {
            let (tone, text) = if r.error.is_empty() { (crate::view::Tone::Good, format!("{} finished", r.name)) } else { (crate::view::Tone::Bad, format!("{} failed", r.name)) };
            crate::view::toast(tone, &text);
        }
        change(|b| {
            for r in ended {
                if let Some(was) = b.runs.iter_mut().find(|x| (x.task, x.at) == (r.task, r.at)) {
                    *was = r;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(d: u32, minute: u16) -> i64 {
        at_minute(chrono::NaiveDate::from_ymd_opt(2027, 1, d).unwrap(), minute).unwrap()
    }

    /// A task missed many times runs once, one that runs once is off after
    /// it, and one that is off never runs.
    #[test]
    fn due_tasks_are_taken_once() {
        let now = local(15, 600);
        let mut b = Book::default();
        let task = |when| Task { name: "Check".into(), when, ..Default::default() };
        let hourly = b.put(task(When::Every(60)), now);
        let once = b.put(task(When::Once(now + 60_000)), now);
        b.put(Task { off: true, ..task(When::Every(1)) }, now);
        assert!(b.take_due(now, &[]).is_empty());
        let later = now + 5 * 3_600_000;
        let due: Vec<u64> = b.take_due(later, &[]).iter().map(|t| t.id).collect();
        assert_eq!(due, [hourly, once]);
        assert!(b.take_due(later, &[]).is_empty());
        assert_eq!(b.tasks[0].next_at, later + 3_600_000);
        assert!(b.tasks[1].off && !b.tasks[0].off);
        let back: Book = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
    }
}
