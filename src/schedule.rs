//! The schedule: messages Oak sends by itself at a set time, each to a new
//! conversation or to one that is there (`Task`), and what became of the
//! latest (`Run`), which Home shows as its Activity. The user makes tasks on
//! the pages of `workbench_schedule.rs`, and a model with the TIME kit makes
//! them with its `schedule` action (`tool`), beside its heartbeats and
//! timers, which are the conversation's own (`store::Heartbeat`).
//!
//! It is one for the app (`book`, `change`), kept in `schedule.json` in
//! Oak's folder. The window looks at it
//! about once a second (`App::run_schedule`), minimized too, so tasks run
//! only while Oak does: one that came due while Oak was closed runs once
//! when Oak starts, however many times it was missed. A task whose last run
//! is still at work is skipped until its next time.

use super::*;
use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeZone};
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
/// Every day, as `When::Days` keeps them (Monday the first bit).
pub(crate) const ALL_DAYS: u8 = 0b111_1111;
pub(crate) const WEEKDAYS: u8 = 0b001_1111;

/// When a task runs, in local time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum When {
    /// Once, at this time (ms since 1970).
    Once(i64),
    /// Every so many minutes.
    Every(u64),
    /// On these days of the week (a bit each, Monday first), at `minute` of
    /// the day.
    Days { days: u8, minute: u16 },
}

impl When {
    /// The next time after `now`; None when there is none.
    pub(crate) fn next(self, now: i64) -> Option<i64> {
        match self {
            When::Once(at) => (at > now).then_some(at),
            When::Every(min) => Some(now + min.max(1) as i64 * 60_000),
            When::Days { days, minute } => {
                let today = Local.timestamp_millis_opt(now).single()?.date_naive();
                (0..=7).filter_map(|d| today.checked_add_days(chrono::Days::new(d))).filter(|d| days >> d.weekday().num_days_from_monday() & 1 == 1).find_map(|d| at_minute(d, minute).filter(|at| *at > now))
            }
        }
    }

    /// "Every day at 9:00 AM".
    pub(crate) fn words(self) -> String {
        match self {
            When::Once(at) => format!("Once, {} at {}", crate::time::month_day(at), crate::time::clock12(at, offset_at(at))),
            When::Every(min) => format!("Every {}", agent::every(min)),
            When::Days { days, minute } => {
                let day = match days {
                    ALL_DAYS => "Every day".to_string(),
                    WEEKDAYS => "Weekdays".to_string(),
                    _ => DAYS.iter().enumerate().filter(|(i, _)| days >> i & 1 == 1).map(|(_, d)| *d).collect::<Vec<_>>().join(", "),
                };
                format!("{day} at {}", minute_words(minute))
            }
        }
    }
}

pub(crate) const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// How far local time is ahead of UTC at `at`, which daylight saving may
/// make another than now's.
fn offset_at(at: i64) -> i64 {
    use chrono::Offset;
    Local.timestamp_millis_opt(at).single().map_or(0, |t| i64::from(t.offset().fix().local_minus_utc()) * 1000)
}

/// `minute` of the day `date`, as ms since 1970. A time the clocks skip is
/// an hour later; one they repeat is the first.
pub(crate) fn at_minute(date: NaiveDate, minute: u16) -> Option<i64> {
    let time = NaiveTime::from_hms_opt(u32::from(minute) / 60, u32::from(minute) % 60, 0)?;
    let at = date.and_time(time);
    Local.from_local_datetime(&at).earliest().or_else(|| Local.from_local_datetime(&(at + chrono::Duration::hours(1))).earliest()).map(|t| t.timestamp_millis())
}

/// "9:00 AM".
pub(crate) fn minute_words(minute: u16) -> String {
    crate::time::clock12(i64::from(minute) * 60_000, 0)
}

/// A time of day as people type one: "9", "9:30", "21:30", "9:30 pm".
pub(crate) fn parse_minute(s: &str) -> Option<u16> {
    let s = s.trim().to_lowercase().replace(['.', ' '], "");
    let (s, half) = match () {
        _ if s.ends_with("am") => (&s[..s.len() - 2], Some(0)),
        _ if s.ends_with("pm") => (&s[..s.len() - 2], Some(12)),
        _ => (s.as_str(), None),
    };
    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
    let (h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    let h = match half {
        Some(add) if (1..=12).contains(&h) => h % 12 + add,
        Some(_) => return None,
        None => h,
    };
    (h < 24 && m < 60).then_some(h * 60 + m)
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
    pub(crate) folder: String,
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) off: bool,
    /// When it is next due (0: never).
    pub(crate) next_at: i64,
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
            off: false,
            next_at: 0,
        }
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
        task.next_at = if task.off { 0 } else { task.when.next(now).unwrap_or(0) };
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

    /// The tasks due at `now`, each then due at its next time (one that
    /// runs once is off).
    fn take_due(&mut self, now: i64) -> Vec<Task> {
        let mut due = vec![];
        for t in self.tasks.iter_mut().filter(|t| !t.off && t.next_at > 0 && t.next_at <= now) {
            due.push(t.clone());
            t.next_at = t.when.next(now).unwrap_or(0);
            t.off = t.next_at == 0;
        }
        due
    }

    fn add_run(&mut self, run: Run) {
        self.runs.insert(0, run);
        self.runs.truncate(RUNS_KEPT);
    }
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
pub(crate) struct Me {
    id: String,
    folder: String,
    provider: String,
    model: String,
    effort: String,
    beats: Vec<store::Heartbeat>,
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
        }
    }
}

/// The most tasks one conversation's model can have set at once, and the
/// least minutes between its new conversations.
const MOST_OWN: usize = 20;
const NEW_EVERY_MIN: u64 = 5;

/// `s` with its first letter small, for the middle of a sentence.
pub(crate) fn lower(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect())
}

/// When a `schedule` call's fields say.
pub(crate) fn when_of(input: &Value) -> Result<When, String> {
    let given = |k: &str| input.get(k).filter(|v| !v.is_null() && v.as_str() != Some(""));
    if let Some(min) = given("interval_minutes") {
        if given("time").is_some() || given("date").is_some() || given("days").is_some() {
            return Err("Give either interval_minutes, or a time of day (with days or a date).".into());
        }
        return min.as_u64().filter(|m| (1..=40_320).contains(m)).map(When::Every).ok_or_else(|| "interval_minutes must be from 1 to 40320 (four weeks).".into());
    }
    let time = given("time").and_then(Value::as_str).ok_or("Give the `time` of day, e.g. \"09:00\", or interval_minutes.")?;
    let minute = parse_minute(time).ok_or_else(|| format!("Can't read the time {time:?}: write it like \"09:00\"."))?;
    if let Some(date) = given("date") {
        let date = date.as_str().and_then(|d| NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok()).ok_or("Write `date` like 2027-01-31.")?;
        return at_minute(date, minute).map(When::Once).ok_or_else(|| "There is no such time.".into());
    }
    let mut days = 0u8;
    for d in given("days").and_then(Value::as_array).into_iter().flatten() {
        let name = d.as_str().unwrap_or("").to_lowercase();
        let i = DAYS.iter().position(|x| name.starts_with(&x.to_lowercase())).ok_or_else(|| format!("Unknown day {name:?}: use mon, tue, wed, thu, fri, sat or sun."))?;
        days |= 1 << i;
    }
    Ok(When::Days { days: if days == 0 { ALL_DAYS } else { days }, minute })
}

/// The TIME kit's `schedule`, `unschedule` and `list`.
pub(crate) fn tool(me: &Me, name: &str, input: &Value, now: i64) -> Result<String, String> {
    let text = |k: &str| input[k].as_str().unwrap_or("").trim().to_string();
    match name {
        "SCHEDULE_ADD" => {
            let (label, prompt) = (crate::look::one_line(&text("name")), text("message"));
            if label.is_empty() || prompt.is_empty() {
                return Err("Give it a `name` and the `message` to send.".into());
            }
            let when = when_of(input)?;
            let new = text("where") == "new";
            if new && matches!(when, When::Every(m) if m < NEW_EVERY_MIN) {
                return Err(format!("A new conversation at most every {NEW_EVERY_MIN} minutes."));
            }
            let next = when.next(now).ok_or("That time has passed.")?;
            let task = Task {
                name: label.head(60),
                prompt,
                by: me.id.clone(),
                when,
                conv: if new { String::new() } else { me.id.clone() },
                folder: me.folder.clone(),
                provider: me.provider.clone(),
                model: me.model.clone(),
                effort: me.effort.clone(),
                ..Default::default()
            };
            let id = change(|b| {
                let own = b.tasks.iter().filter(|t| t.by == me.id && !t.off).count();
                (own < MOST_OWN).then(|| b.put(task, now))
            })
            .ok_or_else(|| format!("This conversation has {MOST_OWN} schedules already: remove one first."))?;
            Ok(format!(
                "Scheduled {id}: {}, next {}. It goes to {}, while Oak is open. The user sees it on Home and can change it. Remove it with {} id {id}.",
                lower(&when.words()),
                crate::time::full_time(next, offset_at(next)),
                if new { "a new conversation each time" } else { "this conversation" },
                crate::tools::call_name("SCHEDULE_REMOVE"),
            ))
        }
        "SCHEDULE_REMOVE" => {
            let id = input["id"].as_u64().unwrap_or(0);
            change(|b| match b.tasks.iter().position(|t| t.id == id) {
                Some(i) if b.tasks[i].by == me.id => Ok(format!("Removed schedule {id} ({}).", b.tasks.remove(i).name)),
                Some(_) => Err(format!("Schedule {id} isn't this conversation's: the user can remove it on Home.")),
                None => Err(format!("No schedule {id}.")),
            })
        }
        "TIME_LIST" => {
            let mut s = format!("It is {}.", crate::time::full_time(now, offset_at(now)));
            for h in &me.beats {
                s += &format!("\n{} {} ({}), next in {}: {}", if h.once { "Timer" } else { "Heartbeat" }, h.id, h.words(), crate::time::until(h.next_at), h.message);
            }
            for t in lock().tasks.iter().filter(|t| t.by == me.id || t.conv == me.id) {
                let next = if t.off || t.next_at == 0 { "off".to_string() } else { format!("next in {}", crate::time::until(t.next_at)) };
                let whose = if t.by == me.id { "" } else { ", set by the user" };
                s += &format!("\nSchedule {} \"{}\" ({}{whose}), {next}, to {}: {}", t.id, t.name, lower(&t.when.words()), if t.conv.is_empty() { "a new conversation" } else { "this conversation" }, t.prompt);
            }
            Ok(s)
        }
        _ => Err(format!("Unknown tool {name}")),
    }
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
}

impl App {
    /// Sends what is due and sees what became of the runs: every frame's
    /// `logic`, which comes with the window minimized too.
    pub(crate) fn run_schedule(&mut self, ctx: &egui::Context) {
        let started = *self.schedule.started.get_or_insert_with(Instant::now);
        // (A model may add the first one at any time.)
        if cfg!(test) || self.schedule.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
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
        let due = if before.tasks.iter().any(|t| !t.off && t.next_at > 0 && t.next_at <= now) { change(|b| b.take_due(now)) } else { vec![] };
        for task in due {
            let last = before.runs.iter().find(|r| r.task == task.id);
            if last.is_some_and(|r| r.done_at == 0 && self.stand(r) == Stand::Working) {
                continue;
            }
            self.run_task(&task, now, ctx);
        }
        self.end_runs(now);
        // Back in time for the next one, or soon while one is at work.
        let after = book();
        let next = after.tasks.iter().filter(|t| !t.off && t.next_at > 0).map(|t| t.next_at).min();
        let running = after.runs.iter().any(|r| r.done_at == 0);
        let wait = next.map_or(60_000, |at| (at - now).clamp(500, 60_000)).min(if running { 2_000 } else { 60_000 });
        ctx.request_repaint_after(Duration::from_millis(wait as u64));
    }

    /// Runs `task` now and notes it. The tabs stay as they are.
    pub(crate) fn run_task(&mut self, task: &Task, now: i64, ctx: &egui::Context) {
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
        let text = format!("{}{} ({}, {whose}): {}</schedule>", crate::agent::SCHEDULE_TAG, task.name, lower(&task.when.words()), task.prompt);
        let sent = if task.conv.is_empty() {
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
        let mut run = Run { task: task.id, name: task.name.clone(), at: now, ..Default::default() };
        match sent {
            Ok(conv) => run.conv = conv,
            Err(e) => {
                crate::view::toast(crate::view::Tone::Bad, &format!("{} couldn't start: {e}", task.name));
                run.done_at = now;
                run.error = e;
            }
        }
        let gone = !task.conv.is_empty() && run.conv.is_empty();
        change(|b| {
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
    use serde_json::json;

    fn local(y: i32, mo: u32, d: u32, minute: u16) -> i64 {
        at_minute(NaiveDate::from_ymd_opt(y, mo, d).unwrap(), minute).unwrap()
    }

    #[test]
    fn times_are_read_as_typed() {
        for (s, want) in [
            ("9", Some(540)),
            ("9:30", Some(570)),
            ("21:30", Some(1290)),
            ("9:30 PM", Some(1290)),
            ("12am", Some(0)),
            ("12 p.m.", Some(720)),
            ("24:00", None),
            ("13pm", None),
            ("soon", None),
            ("", None),
        ] {
            assert_eq!(parse_minute(s), want, "{s:?}");
        }
        assert_eq!(minute_words(570), "9:30 AM");
        assert_eq!(parse_minute(&minute_words(1290)), Some(1290));
    }

    /// The next day that is asked for, today's while its time is ahead.
    #[test]
    fn the_next_time_is_the_first_day_asked_for() {
        // Friday 2027-01-15.
        let (before, after) = (local(2027, 1, 15, 8 * 60), local(2027, 1, 15, 10 * 60));
        let daily = When::Days { days: ALL_DAYS, minute: 540 };
        assert_eq!(daily.next(before), Some(local(2027, 1, 15, 540)));
        assert_eq!(daily.next(after), Some(local(2027, 1, 16, 540)));
        let weekdays = When::Days { days: WEEKDAYS, minute: 540 };
        assert_eq!(weekdays.next(after), Some(local(2027, 1, 18, 540)), "over the weekend");
        let fridays = When::Days { days: 1 << 4, minute: 540 };
        assert_eq!(fridays.next(after), Some(local(2027, 1, 22, 540)), "a week on");
        assert_eq!(When::Days { days: 0, minute: 540 }.next(before), None);
        assert_eq!(When::Once(before).next(after), None);
        assert_eq!((weekdays.words(), fridays.words()), ("Weekdays at 9:00 AM".into(), "Fri at 9:00 AM".into()));
    }

    /// A task missed many times runs once, one that runs once is off after
    /// it, and one that is off never runs.
    #[test]
    fn due_tasks_are_taken_once() {
        let now = local(2027, 1, 15, 600);
        let mut b = Book::default();
        let task = |when| Task { name: "Check".into(), when, ..Default::default() };
        let hourly = b.put(task(When::Every(60)), now);
        let once = b.put(task(When::Once(now + 60_000)), now);
        b.put(Task { off: true, ..task(When::Every(1)) }, now);
        assert!(b.take_due(now).is_empty());
        let later = now + 5 * 3_600_000;
        let due: Vec<u64> = b.take_due(later).iter().map(|t| t.id).collect();
        assert_eq!(due, [hourly, once]);
        assert!(b.take_due(later).is_empty());
        assert_eq!(b.tasks[0].next_at, later + 3_600_000);
        assert!(b.tasks[1].off && !b.tasks[0].off);
        let back: Book = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
    }

    /// A model schedules, lists and removes its own, and not the user's.
    #[test]
    fn a_model_keeps_its_own_schedules() {
        let me = Me::of(&Conversation { id: "unit-schedule-me".into(), folder: "C:/x".into(), model: "claude-sonnet-5-6".into(), ..Default::default() });
        let now = local(2027, 1, 15, 600);
        let call = |name: &str, input: Value| tool(&me, name, &input, now);
        let said = call("SCHEDULE_ADD", json!({"name": "Builds", "message": "Look at the builds", "time": "09:00", "days": ["mon", "fri"], "where": "new"})).unwrap();
        assert!(said.contains("mon, Fri at 9:00 AM, next Jan 18, 2027, 9:00 AM"), "{said}");
        let mine = book().tasks.into_iter().find(|t| t.by == me.id).unwrap();
        assert!(mine.conv.is_empty() && mine.folder == "C:/x" && mine.next_at == local(2027, 1, 18, 540));
        let users = change(|b| b.put(Task { name: "Theirs".into(), conv: me.id.clone(), when: When::Every(60), ..Default::default() }, now));
        let list = call("TIME_LIST", json!({})).unwrap();
        assert!(list.starts_with("It is Jan 15, 2027, 10:00 AM.") && list.contains("Builds") && list.contains("set by the user"), "{list}");
        assert!(call("SCHEDULE_REMOVE", json!({"id": users})).unwrap_err().contains("isn't this conversation's"));
        assert!(call("SCHEDULE_REMOVE", json!({"id": mine.id})).is_ok());
        for (bad, why) in [
            (json!({"name": "x", "message": "y"}), "time"),
            (json!({"name": "x", "message": "y", "time": "soon"}), "Can't read"),
            (json!({"name": "x", "message": "y", "time": "9:00", "interval_minutes": 5}), "either"),
            (json!({"name": "x", "message": "y", "time": "9:00", "date": "2020-01-01"}), "passed"),
            (json!({"name": "x", "message": "y", "interval_minutes": 1, "where": "new"}), "at most"),
            (json!({"message": "y", "time": "9:00"}), "name"),
        ] {
            assert!(call("SCHEDULE_ADD", bad.clone()).unwrap_err().contains(why), "{bad}");
        }
        change(|b| b.tasks.retain(|t| t.id != users));
        assert!(!book().tasks.iter().any(|t| t.by == me.id));
    }
}
