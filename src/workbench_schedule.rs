//! The Workbench look's Schedule (`workbench.rs`): Home's box of what is
//! due and the Activity under it, and the page under Home where tasks are
//! made and changed (`schedule.rs` runs them).

use super::*;
use crate::schedule::{self, ALL_DAYS, DAYS, Run, Stand, Task, When, WEEKDAYS};
use crate::workbench::{self as wb, Place, Seen};
use chrono::{Local, NaiveDate, TimeZone};

const LINE_H: f32 = 46.0;
/// The rows Home shows of each.
const HOME_DUE: usize = 6;
const HOME_RUNS: usize = 4;
/// How long a run that is done stays on Home.
const HOME_RUN_MS: i64 = 2 * 86_400_000;

/// How often, as the form's choices.
#[derive(Clone, Copy, PartialEq)]
enum Often {
    Once,
    Daily,
    Weekdays,
    Days,
    Every,
    /// By a cron line, which only an agent writes.
    Cron,
}

/// The task being made or changed: what the form's fields hold.
pub(crate) struct Draft {
    task: Task,
    often: Often,
    days: u8,
    time: String,
    date: String,
    every: String,
    /// Minutes in the unit picked for `every`: 1, 60.
    unit: u64,
    error: Option<String>,
    focus: bool,
}

fn today() -> NaiveDate {
    Local::now().date_naive()
}

impl Draft {
    pub(crate) fn of(task: Task) -> Draft {
        let mut d = Draft {
            often: Often::Daily,
            days: WEEKDAYS,
            time: "9:00 AM".into(),
            date: (today() + chrono::Duration::days(1)).to_string(),
            every: "1".into(),
            unit: 60,
            error: None,
            focus: task.id == 0,
            task,
        };
        match d.task.when {
            When::Once(at) => {
                d.often = Often::Once;
                if let Some(t) = Local.timestamp_millis_opt(at).single() {
                    use chrono::Timelike;
                    d.date = t.date_naive().to_string();
                    d.time = schedule::minute_words((t.hour() * 60 + t.minute()) as u16);
                }
            }
            When::Every(min) => {
                d.often = Often::Every;
                d.unit = if min % 60 == 0 { 60 } else { 1 };
                d.every = (min / d.unit).to_string();
            }
            When::Days { days, minute } => {
                d.often = match days {
                    ALL_DAYS => Often::Daily,
                    WEEKDAYS => Often::Weekdays,
                    _ => Often::Days,
                };
                d.days = if days == ALL_DAYS { WEEKDAYS } else { days };
                d.time = schedule::minute_words(minute);
            }
            When::Cron(_) => d.often = Often::Cron,
        }
        d
    }

    /// The time the fields say, or what is wrong with them.
    fn when(&self, now: i64) -> Result<When, &'static str> {
        let minute = || schedule::parse_minute(&self.time).ok_or("Write the time like 9:00 AM or 21:30");
        Ok(match self.often {
            Often::Every => {
                let n: u64 = self.every.trim().parse().ok().filter(|n| *n > 0).ok_or("Write how often as a number")?;
                let min = n.saturating_mul(self.unit);
                if min > crate::schedule_when::MOST_EVERY_MIN {
                    return Err("At most once a year");
                }
                When::Every(min)
            }
            Often::Cron => self.task.when,
            Often::Once => {
                let date = NaiveDate::parse_from_str(self.date.trim(), "%Y-%m-%d").map_err(|_| "Write the date like 2027-01-31")?;
                let at = schedule::at_minute(date, minute()?).filter(|at| *at > now).ok_or("That time has passed")?;
                When::Once(at)
            }
            Often::Daily => When::Days { days: ALL_DAYS, minute: minute()? },
            Often::Weekdays => When::Days { days: WEEKDAYS, minute: minute()? },
            Often::Days if self.days == 0 => return Err("Pick a day"),
            Often::Days => When::Days { days: self.days, minute: minute()? },
        })
    }
}

/// When something due at `at` comes: "in 4m", "in 2h", else in days.
pub(crate) fn due_in(at: i64) -> String {
    let s = (at - api::now_ms()) / 1000;
    match s {
        ..60 => "now".into(),
        60..3600 => format!("in {}m", s / 60),
        3600..172_800 => format!("in {}h", s / 3600),
        _ => format!("in {}d", s / 86_400),
    }
}

/// A row of a joined box: an icon, a title over a line about it, and a time
/// at the right.
#[allow(clippy::too_many_arguments)]
fn two_lines(ui: &Ui, t: &Theme, r: Rect, icon: &str, color: Color32, title: &str, sub: &str, time: &str) {
    let y = r.center().y;
    wb::icon(ui.painter(), egui::pos2(r.left() + 22.0, y), icon, 13.0, color);
    let right = wb::text_right(ui, egui::pos2(r.right() - 14.0, y - 8.0), time, 12.5, t.ink3);
    let x = r.left() + 42.0;
    wb::text(ui, egui::pos2(x, y - 8.0), title, 14.0, right.left() - 10.0 - x, t.ink);
    wb::text(ui, egui::pos2(x, y + 10.0), sub, 12.5, r.right() - 14.0 - x, t.ink3);
}

/// The `i`th row of `n` in the joined box `r`.
fn nth(r: Rect, i: usize) -> Rect {
    Rect::from_x_y_ranges(r.x_range(), r.top() + i as f32 * LINE_H..=r.top() + (i + 1) as f32 * LINE_H)
}

/// Something due: a task (its place in the book) or a conversation's own
/// check-in (its place in `Seen::due`).
enum Next {
    Task(usize),
    Beat(usize),
}

impl App {
    /// Opens the form for a new task; `conv`, one that writes to it.
    pub(crate) fn new_task(&mut self, conv: Option<&str>) {
        let s = &self.settings;
        let provider = s.provider.unwrap_or_else(|| api::Provider::of(&s.model));
        let task = Task {
            conv: conv.unwrap_or_default().to_string(),
            folder: s.folder.trim().to_string(),
            provider: provider.id().to_string(),
            model: s.model.clone(),
            effort: s.effort.clone(),
            ..Default::default()
        };
        self.bench.draft = Some(Draft::of(task));
        self.go(Place::Schedule);
    }

    /// The due list and Activity on Home, across `x` from `y`; gives where
    /// they end.
    pub(crate) fn home_schedule(&mut self, ui: &mut Ui, t: &Theme, x: Rangef, y: f32, seen: &Seen) -> f32 {
        let mut y = y;
        wb::bold(ui, egui::pos2(x.min, y + 10.0), "Schedule", 17.0, x.span() - 60.0, t.ink);
        if wb::link(ui, t, egui::pos2(x.max, y + 10.0), "Open") {
            self.bench.draft = None;
            self.go(Place::Schedule);
        }
        y += 30.0;
        let book = schedule::book();
        let tasks = &book.tasks;
        let mut next: Vec<(i64, Next)> = tasks.iter().enumerate().filter(|(_, k)| !k.off && k.next_at > 0 && !k.quiet).map(|(i, k)| (k.next_at, Next::Task(i))).collect();
        next.extend(seen.due.iter().enumerate().map(|(i, d)| (d.at, Next::Beat(i))));
        next.sort_by_key(|n| n.0);
        next.truncate(HOME_DUE);
        // The last row makes a new one.
        let n = next.len() + 1;
        let r = Rect::from_x_y_ranges(x, y..=y + LINE_H * next.len() as f32 + 38.0);
        wb::frame(ui.painter(), t, r);
        let (mut open, mut edit) = (None, None);
        for (i, (at, what)) in next.iter().enumerate() {
            let row = nth(r, i);
            let resp = wb::joined_row(ui, t, Id::unique(("bench-due", i)), row, i == 0, false);
            match what {
                Next::Task(k) => {
                    let k = &tasks[*k];
                    two_lines(ui, t, row, wb::glyph::EVENT, t.accent, &k.name, &k.words(), &due_in(*at));
                    if resp.on_hover_text(&k.prompt).clicked() {
                        edit = Some(k.clone());
                    }
                }
                Next::Beat(d) => {
                    let d = &seen.due[*d];
                    two_lines(ui, t, row, wb::glyph::SCHEDULE, t.ink3, &d.what, &format!("{}, {}", d.title, d.often), &due_in(*at));
                    if resp.on_hover_text(format!("{}\nThis conversation set it for itself", d.what)).clicked() {
                        open = Some(d.conv.clone());
                    }
                }
            }
        }
        let row = Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 38.0), r.max);
        let resp = wb::joined_row(ui, t, Id::unique("bench-new-task"), row, n == 1, true);
        let ink = if resp.hovered() { t.ink } else { t.ink3 };
        wb::icon(ui.painter(), egui::pos2(row.left() + 22.0, row.center().y), wb::glyph::ADD, 13.0, ink);
        wb::text(ui, egui::pos2(row.left() + 42.0, row.center().y), "Schedule something", 13.5, row.width() - 56.0, ink);
        if resp.clicked() {
            self.new_task(None);
        }
        y = r.bottom();

        // What became of the latest, only while there is something to say.
        let now = api::now_ms();
        let runs: Vec<Run> = book.runs.iter().filter(|k| k.done_at == 0 || now - k.done_at < HOME_RUN_MS).take(HOME_RUNS).cloned().collect();
        if !runs.is_empty() {
            y += 26.0;
            wb::bold(ui, egui::pos2(x.min, y + 10.0), "Activity", 17.0, x.span() - 60.0, t.ink);
            if wb::link(ui, t, egui::pos2(x.max, y + 10.0), "Clear") {
                self.clear_runs();
                return y;
            }
            y += 30.0;
            let (bottom, clicked) = self.run_rows(ui, t, x, y, &runs);
            y = bottom;
            open = open.or(clicked);
        }
        if let Some(task) = edit {
            self.bench.draft = Some(Draft::of(task));
            self.go(Place::Schedule);
        }
        if let Some(id) = open {
            self.open(id);
        }
        y
    }

    /// Forgets the runs that are done.
    fn clear_runs(&mut self) {
        schedule::change(|b| b.runs.retain(|r| r.done_at == 0));
    }

    /// `runs` in a joined box. Gives its foot, and the conversation clicked.
    fn run_rows(&mut self, ui: &mut Ui, t: &Theme, x: Rangef, y: f32, runs: &[Run]) -> (f32, Option<String>) {
        let r = Rect::from_x_y_ranges(x, y..=y + LINE_H * runs.len() as f32);
        wb::frame(ui.painter(), t, r);
        let mut open = None;
        for (i, k) in runs.iter().enumerate() {
            let row = nth(r, i);
            let resp = wb::joined_row(ui, t, Id::unique(("bench-run", i, y as i32)), row, i == 0, i + 1 == runs.len());
            let (icon, color, word) = match self.stand(k) {
                Stand::Asking => (wb::glyph::HELP, t.accent, "Needs an answer".to_string()),
                Stand::Working => (wb::glyph::PROGRESS_ACTIVITY, t.accent, "Working".into()),
                Stand::Limit => (wb::glyph::HOURGLASS_EMPTY, t.ink3, "Waiting for its usage limit".into()),
                Stand::Paused => (wb::glyph::PAUSE, t.ink3, "Paused".into()),
                Stand::Done => (wb::glyph::CHECK, t.ink3, "Finished".into()),
                Stand::Failed => (wb::glyph::WARNING, t.error, format!("Failed: {}", k.error)),
            };
            two_lines(ui, t, row, icon, color, &k.name, &word, &wb::short_ago(k.done_at.max(k.at)));
            let tip = if k.error.is_empty() { "Open its conversation".to_string() } else { k.error.clone() };
            if resp.on_hover_text(tip).clicked() && self.sessions.contains_key(&k.conv) {
                open = Some(k.conv.clone());
            }
        }
        (r.bottom(), open)
    }

    /// Home / Schedule: the tasks, what conversations set for themselves
    /// and the runs; or the form of one task.
    pub(crate) fn bench_schedule(&mut self, ui: &mut Ui, t: &Theme) {
        if self.bench.draft.is_some() {
            return self.task_form(ui, t);
        }
        let seen = self.seen(ui.ctx());
        let area = ui.max_rect();
        let (body, back) = wb::page_head(ui, t, area, 760.0, Some("Home"), "Schedule");
        if back {
            self.bench.place = Place::Home;
        }
        let new = Rect::from_min_max(egui::pos2(body.right() - 130.0, body.top() - 41.0), egui::pos2(body.right(), body.top() - 11.0));
        if ui.put(new, Button::new("New schedule")).clicked() {
            return self.new_task(None);
        }
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical().id_salt("bench-schedule").auto_shrink([false, false]).show(ui, |ui| {
                let x = Rangef::new(body.left(), body.right());
                let top = ui.max_rect().top();
                let mut y = top + 8.0;
                caption_at(ui, t, x, &mut y, "Runs while Oak is open. What came due while it was closed runs once when Oak starts.");
                let schedule::Book { mut tasks, runs, .. } = schedule::book();
                // (What models set for themselves is below; off, only here.)
                tasks.retain(|k| !k.quiet || k.off);
                let r = Rect::from_x_y_ranges(x, y..=y + LINE_H * tasks.len().max(1) as f32);
                wb::frame(ui.painter(), t, r);
                if tasks.is_empty() {
                    wb::text(ui, egui::pos2(r.left() + 14.0, r.center().y), "Nothing scheduled yet", 13.5, r.width() - 28.0, t.ink3);
                }
                for (i, k) in tasks.iter().enumerate() {
                    let row = nth(r, i);
                    let resp = wb::joined_row(ui, t, Id::unique(("bench-task", k.id)), row, i == 0, i + 1 == tasks.len());
                    let place = self.task_place(k);
                    let time = if k.off || k.next_at == 0 { "Off".to_string() } else { due_in(k.next_at) };
                    two_lines(ui, t, row, wb::glyph::EVENT, if k.off { t.ink4 } else { t.accent }, &k.name, &format!("{}, {place}", k.words()), &time);
                    resp.context_menu(|ui| self.task_menu(ui, k));
                    if resp.on_hover_text(&k.prompt).clicked() {
                        self.bench.draft = Some(Draft::of(k.clone()));
                    }
                }
                y = r.bottom();
                let mut open = None;
                if !seen.due.is_empty() {
                    y += 28.0;
                    wb::bold(ui, egui::pos2(x.min, y + 8.0), "Reminders conversations set for themselves", 15.0, x.span(), t.ink);
                    y += 26.0;
                    let r = Rect::from_x_y_ranges(x, y..=y + LINE_H * seen.due.len() as f32);
                    wb::frame(ui.painter(), t, r);
                    for (i, d) in seen.due.iter().enumerate() {
                        let row = nth(r, i);
                        let resp = wb::joined_row(ui, t, Id::unique(("bench-beat", i)), row, i == 0, i + 1 == seen.due.len());
                        two_lines(ui, t, row, wb::glyph::SCHEDULE, t.ink3, &d.what, &format!("{}, {}", d.title, d.often), &due_in(d.at));
                        if resp.on_hover_text(&d.what).clicked() {
                            open = Some(d.conv.clone());
                        }
                    }
                    y = r.bottom();
                }
                if !runs.is_empty() {
                    y += 28.0;
                    wb::bold(ui, egui::pos2(x.min, y + 8.0), "Activity", 15.0, x.span() - 60.0, t.ink);
                    if wb::link(ui, t, egui::pos2(x.max, y + 8.0), "Clear") {
                        self.clear_runs();
                    }
                    y += 26.0;
                    let (bottom, clicked) = self.run_rows(ui, t, x, y, &runs);
                    y = bottom;
                    open = open.or(clicked);
                }
                ui.set_min_height(y + 24.0 - top);
                if let Some(id) = open {
                    self.open(id);
                }
            });
        });
    }

    /// Where `k` runs, in a few words.
    fn task_place(&self, k: &Task) -> String {
        let by = if k.by.is_empty() { "" } else { ", set by an agent" };
        if !k.conv.is_empty() {
            return match self.sessions.get(&k.conv) {
                Some(s) => format!("in {}{by}", s.conv.lock().unwrap().title),
                None => "its conversation was deleted".into(),
            };
        }
        let folder = std::path::Path::new(&k.folder).file_name().map_or(k.folder.clone(), |n| n.to_string_lossy().into_owned());
        let folder = if folder.is_empty() { "No folder".to_string() } else { folder };
        format!("{folder}, {}{by}", self.model_name(&k.model))
    }

    fn task_menu(&mut self, ui: &mut Ui, k: &Task) {
        let mut done = true;
        if ui.button("Run now").clicked() {
            let ctx = ui.ctx().clone();
            self.run_task(k, api::now_ms(), "", &ctx);
        } else if ui.button(if k.off { "Turn on" } else { "Turn off" }).clicked() {
            schedule::change(|b| b.put(Task { off: !k.off, ..k.clone() }, api::now_ms()));
        } else if ui.button("Delete").clicked() {
            self.delete_task(k.id);
        } else {
            done = false;
        }
        if done {
            ui.close();
        }
    }

    fn delete_task(&mut self, id: u64) {
        schedule::change(|b| b.tasks.retain(|k| k.id != id));
    }

    fn task_form(&mut self, ui: &mut Ui, t: &Theme) {
        let Some(mut d) = self.bench.draft.take() else { return };
        let area = ui.max_rect();
        let new = d.task.id == 0;
        let (body, back) = wb::page_head(ui, t, area, 640.0, Some("Schedule"), if new { "New schedule" } else { "Change schedule" });
        let mut keep = !back;
        let now = api::now_ms();
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical().id_salt("bench-task-form").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(body.width() - 12.0);
                ui.add_space(8.0);
                let w = ui.available_width();
                caption(ui, "Name", t.ink3);
                let name = crate::text_menu::add(ui, TextEdit::singleline(&mut d.task.name).desired_width(w).char_limit(60).hint_text("Morning check"));
                if std::mem::take(&mut d.focus) {
                    name.request_focus();
                }
                ui.add_space(12.0);
                caption(ui, "Message", t.ink3);
                crate::text_menu::add(ui, TextEdit::multiline(&mut d.task.prompt).desired_width(w).desired_rows(4).hint_text("What Oak should do, as you would write it to a conversation"));
                ui.add_space(12.0);

                caption(ui, "When", t.ink3);
                ui.horizontal_wrapped(|ui| {
                    for (o, label) in [(Often::Once, "Once"), (Often::Daily, "Every day"), (Often::Weekdays, "Weekdays"), (Often::Days, "Some days"), (Often::Every, "Every so often")] {
                        ui.selectable_value(&mut d.often, o, label);
                    }
                    if let When::Cron(line) = d.task.when {
                        ui.selectable_value(&mut d.often, Often::Cron, "As set").on_hover_text(line.to_string());
                    }
                });
                ui.add_space(4.0);
                if d.often == Often::Days {
                    ui.horizontal_wrapped(|ui| {
                        for (i, day) in DAYS.iter().enumerate() {
                            if ui.selectable_label(d.days >> i & 1 == 1, *day).clicked() {
                                d.days ^= 1 << i;
                            }
                        }
                    });
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| match d.often {
                    Often::Cron => {
                        ui.label(d.task.when.words());
                    }
                    Often::Every => {
                        crate::text_menu::add(ui, TextEdit::singleline(&mut d.every).desired_width(60.0));
                        ui.selectable_value(&mut d.unit, 1, "minutes");
                        ui.selectable_value(&mut d.unit, 60, "hours");
                    }
                    _ => {
                        if d.often == Often::Once {
                            crate::text_menu::add(ui, TextEdit::singleline(&mut d.date).desired_width(110.0).hint_text("2027-01-31"));
                            for (label, days) in [("Today", 0), ("Tomorrow", 1)] {
                                let date = (today() + chrono::Duration::days(days)).to_string();
                                if ui.selectable_label(d.date == date, label).clicked() {
                                    d.date = date;
                                }
                            }
                            ui.label(RichText::new("at").color(t.ink3));
                        }
                        crate::text_menu::add(ui, TextEdit::singleline(&mut d.time).desired_width(90.0).hint_text("9:00 AM"));
                    }
                });
                ui.add_space(12.0);

                // An agent's extras: what it checks first, and when it ends.
                if !d.task.check.is_empty() {
                    let when = match d.task.send_if {
                        schedule::SendIf::Ok => "Only if this command succeeds",
                        schedule::SendIf::Fails => "Only if this command fails",
                        schedule::SendIf::Changes => "Only if this command prints something new",
                    };
                    caption(ui, when, t.ink3);
                    crate::text_menu::add(ui, TextEdit::multiline(&mut d.task.check).font(egui::TextStyle::Monospace).desired_width(w).desired_rows(1));
                    ui.add_space(12.0);
                }
                if d.task.left > 0 || d.task.until > 0 {
                    let plain = Task { check: String::new(), ..d.task.clone() }.words();
                    let ends = plain.strip_prefix(&d.task.when.words()).unwrap_or("").trim_start_matches(", ").to_string();
                    caption(ui, "Ends", t.ink3);
                    ui.horizontal(|ui| {
                        ui.label(ends);
                        if ui.button("No end").clicked() {
                            (d.task.left, d.task.until) = (0, 0);
                        }
                    });
                    ui.add_space(12.0);
                }

                caption(ui, "Where", t.ink3);
                self.task_where(ui, t, &mut d);
                ui.add_space(18.0);
                if let Some(e) = &d.error {
                    ui.label(RichText::new(e).color(t.error));
                    ui.add_space(6.0);
                }
                ui.horizontal(|ui| {
                    if ui.button(if new { "Schedule it" } else { "Save" }).clicked() {
                        match self.ready(&d, now) {
                            Ok(task) => {
                                schedule::change(|b| b.put(task, now));
                                keep = false;
                            }
                            Err(e) => d.error = Some(e),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                    if !new {
                        if ui.button("Run now").on_hover_text("As it was last saved").clicked()
                            && let Some(k) = schedule::book().tasks.into_iter().find(|k| k.id == d.task.id)
                        {
                            let ctx = ui.ctx().clone();
                            self.run_task(&k, now, "", &ctx);
                            keep = false;
                        }
                        if ui.button("Delete").clicked() {
                            self.delete_task(d.task.id);
                            keep = false;
                        }
                    }
                });
                ui.add_space(24.0);
            });
        });
        if keep {
            self.bench.draft = Some(d);
        }
    }

    /// Whether the message goes to a new conversation (its folder, model
    /// and effort) or to one there is.
    fn task_where(&mut self, ui: &mut Ui, t: &Theme, d: &mut Draft) {
        let k = &mut d.task;
        let title = self.sessions.get(&k.conv).map(|s| s.conv.lock().unwrap().title.clone());
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(k.conv.is_empty() && !k.own, "A new conversation each time").clicked() {
                (k.conv, k.own) = (String::new(), false);
            }
            if ui.selectable_label(k.conv.is_empty() && k.own, "One new conversation").on_hover_text("Made the first time, and used every time").clicked() {
                (k.conv, k.own) = (String::new(), true);
            }
            let label = match (&title, k.conv.is_empty()) {
                (Some(title), _) => format!("In {}", title.chars().take(40).collect::<String>()),
                (None, false) => "In a deleted conversation".to_string(),
                (None, true) => "In a conversation…".to_string(),
            };
            let resp = ui.selectable_label(!k.conv.is_empty(), label);
            let seen = self.seen(ui.ctx());
            egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                if let Some(id) = wb::pick_chat(ui, t, "schedule", &seen.rows, &k.conv, "") {
                    (k.conv, k.own) = (id, false);
                }
            });
        });
        if !k.conv.is_empty() {
            return;
        }
        ui.add_space(8.0);
        caption(ui, "Folder", t.ink3);
        ui.horizontal(|ui| {
            let w = ui.available_width() - 85.0;
            crate::text_menu::add(ui, TextEdit::singleline(&mut k.folder).desired_width(w).hint_text("No folder"));
            if ui.button("Choose…").clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                k.folder = dir.display().to_string();
            }
        });
        ui.add_space(8.0);
        caption(ui, "Model and effort", t.ink3);
        let models = match &*self.models.lock().unwrap() {
            Some(Ok(list)) => list.clone(),
            _ => vec![],
        };
        let name = if k.model.is_empty() { "Pick a model".to_string() } else { self.model_name(&k.model) };
        ui.horizontal(|ui| {
            ui.menu_button(name, |ui| {
                for p in api::Provider::ALL {
                    let group: Vec<&api::Model> = models.iter().filter(|m| m.provider == p).collect();
                    if group.is_empty() {
                        continue;
                    }
                    ui.menu_image_text_button(crate::providers_view::logo_image(ui.ctx(), p, 14.0), p.name(), |ui| {
                        for m in group {
                            if crate::session_box::model_choice(ui, t, k.model == m.id && k.provider == p.id(), m) {
                                k.model = m.id.clone();
                                k.provider = p.id().to_string();
                            }
                        }
                    });
                }
                if models.is_empty() {
                    caption(ui, "Loading models…", t.ink3);
                }
            });
            let efforts = agent::efforts(&k.model);
            if !efforts.is_empty() {
                let shown = agent::effort_for(&k.model, &k.effort);
                ui.menu_button(&shown, |ui| {
                    for e in efforts {
                        if ui.selectable_label(shown == e, e).clicked() {
                            k.effort = e.to_string();
                        }
                    }
                });
            }
        });
    }

    /// The task the form's fields make, or what is missing.
    fn ready(&self, d: &Draft, now: i64) -> Result<Task, String> {
        let mut k = d.task.clone();
        k.prompt = k.prompt.trim().to_string();
        if k.prompt.is_empty() {
            return Err("Write the message to send".into());
        }
        k.when = d.when(now)?;
        k.name = crate::look::one_line(k.name.trim());
        if k.name.is_empty() {
            k.name = k.prompt.lines().next().unwrap_or("").chars().take(40).collect();
        }
        if k.conv.is_empty() {
            k.folder = k.folder.trim().to_string();
            // (Without one, each run gets a folder of its own.)
            if !k.folder.is_empty() && !instructions::expand_home(&k.folder, &instructions::user_home()).is_dir() {
                return Err(format!("Folder not found: {}", k.folder));
            }
            if k.model.is_empty() {
                return Err("Pick a model".into());
            }
        } else if !k.own && !self.sessions.contains_key(&k.conv) {
            return Err("Pick a conversation: this one was deleted".into());
        }
        k.off = false;
        // (Saved by the user, it is theirs, whoever set it.)
        k.by.clear();
        k.quiet = false;
        Ok(k)
    }
}

/// A line of small text across `x` at `y`, which moves past it.
fn caption_at(ui: &Ui, t: &Theme, x: Rangef, y: &mut f32, text: &str) {
    wb::text(ui, egui::pos2(x.min, *y + 8.0), text, 13.0, x.span(), t.ink3);
    *y += 28.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The form says what a task says, and its fields make the same task.
    #[test]
    fn the_form_keeps_a_task() {
        let now = api::now_ms();
        for when in [When::Every(90), When::Every(120), When::Days { days: ALL_DAYS, minute: 540 }, When::Days { days: WEEKDAYS, minute: 1290 }, When::Days { days: 0b10_0100, minute: 0 }] {
            let d = Draft::of(Task { id: 1, when, ..Default::default() });
            assert_eq!(d.when(now), Ok(when));
        }
        let d = Draft::of(Task { when: When::Once(now + 86_400_000), ..Default::default() });
        let Ok(When::Once(at)) = d.when(now) else { panic!() };
        assert!((now + 86_400_000 - at).abs() < 60_000, "to the minute");
        assert!(d.when(now + 2 * 86_400_000).is_err(), "passed");
        assert!(Draft { time: "soon".into(), ..Draft::of(Task::default()) }.when(now).is_err());
    }

    /// Typed text goes in the form's fields, and Schedule it adds the task.
    #[test]
    fn a_task_is_made_in_the_form() {
        use crate::app_hover_test::{click, painted, rect_of, run_frame, test_ctx};
        let (ctx, _) = test_ctx(false, true);
        let t = wb::theme();
        let mut app = App::default();
        app.settings.folder = crate::temp_dir().display().to_string();
        app.settings.model = "claude-sonnet-5-6".into();
        app.new_task(None);
        let mut time = 0.0;
        let mut frame = |app: &mut App, events| run_frame(&ctx, vec2(1200.0, 900.0), &mut time, 0.05, events, |ui| app.bench_schedule(ui, &t));
        for _ in 0..3 {
            frame(&mut app, vec![]);
        }
        frame(&mut app, vec![egui::Event::Text("Morning check".into())]);
        let out = frame(&mut app, vec![]);
        let button = rect_of(&painted(&out), "Schedule it").center();
        assert_eq!(app.bench.draft.as_ref().unwrap().task.name, "Morning check");
        // (Without a message it stays open and says what is missing.)
        frame(&mut app, click(button, egui::PointerButton::Primary));
        assert!(app.bench.draft.as_ref().unwrap().error.is_some());
        app.bench.draft.as_mut().unwrap().task.prompt = "Look at the builds".into();
        let ready = app.ready(app.bench.draft.as_ref().unwrap(), api::now_ms()).unwrap();
        assert_eq!((ready.name.as_str(), ready.prompt.as_str(), ready.provider.as_str()), ("Morning check", "Look at the builds", "claude"));
    }
}
