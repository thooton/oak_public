//! What a model does with the schedule: the TIME kit's `set`, `change`,
//! `stop`, `run` and `list` (`tool`). One thing it sets has a message, when
//! it comes, where it goes, how long it goes on and, with `check`, a command
//! that says whether it comes at all. The kit's earlier actions
//! (`schedule`, `unschedule`) are read as these, for the conversations that
//! learned them.

use crate::schedule::{self, Me, SendIf, Task};
use crate::schedule_when::{ALL_DAYS, Cron, DAYS, MOST_EVERY_MIN, When, offset_at, parse_minute, parse_moment, parse_span};
use crate::*;
use serde_json::json;
use chrono::{Datelike, Local, TimeZone};

/// The most tasks one conversation's model can have set at once, and the
/// least minutes between its new conversations.
const MOST_OWN: usize = 20;
const NEW_EVERY_MIN: u64 = 5;

/// A field that is given: not null, not "".
fn given<'a>(input: &'a Value, k: &str) -> Option<&'a Value> {
    input.get(k).filter(|v| !v.is_null() && v.as_str() != Some(""))
}

/// A field as text, a number written as one too.
fn text(input: &Value, k: &str) -> Option<String> {
    given(input, k).map(|v| v.as_str().map_or_else(|| v.to_string(), |s| s.trim().to_string()))
}

/// When a call's fields say, and the first time when that isn't `When`'s
/// own next; None when they say nothing about it.
pub(crate) fn when_of(input: &Value, now: i64) -> Result<Option<(When, Option<i64>)>, String> {
    // (`time`, `date` and `interval_minutes` are the earlier names.)
    let at = match (text(input, "date"), text(input, "time")) {
        (Some(date), Some(time)) => Some(format!("{date} {time}")),
        (Some(date), None) => return Err(format!("Give the time on {date} too, as `at` \"{date} 09:00\".")),
        (None, time) => text(input, "at").or(time),
    };
    // (At a time of day alone it was every day, before `at`.)
    let daily = given(input, "at").is_none() && given(input, "time").is_some() && given(input, "date").is_none();
    let (within, every, cron, days) = (text(input, "in"), text(input, "every").or_else(|| text(input, "interval_minutes")), text(input, "cron"), given(input, "days"));
    let span = |s: &str, k: &str| parse_span(s).ok_or_else(|| format!("Can't read `{k}` {s:?}: write it like \"90s\", \"20m\", \"1h30m\" or \"2d\"."));
    let moment = |s: &str| parse_moment(s, now).ok_or_else(|| format!("Can't read `at` {s:?}: write it like \"18:30\", \"tomorrow 09:00\" or \"2027-01-31 09:00\"."));
    let ahead = |at: i64| if at > now { Ok(at) } else { Err("That time has passed.".to_string()) };

    if let Some(line) = cron {
        if within.is_some() || at.is_some() || every.is_some() || days.is_some() {
            return Err("`cron` says it all: leave out in, at, every and days.".into());
        }
        let when = Cron::read(&line)?;
        when.next(now).ok_or("That cron line never comes.")?;
        return Ok(Some((when, None)));
    }
    if within.is_some() && at.is_some() {
        return Err("Give either `in` or `at`, not both.".into());
    }
    if let Some(days) = days {
        if every.is_some() || within.is_some() {
            return Err("`days` goes with `at`. For every so often on some days, use `cron`.".into());
        }
        let minute = at.as_deref().and_then(parse_minute).ok_or("Give the time of day for `days` as `at`, e.g. \"09:00\".")?;
        let mut bits = 0u8;
        let list = days.as_array().cloned().unwrap_or_else(|| days.as_str().unwrap_or("").split(',').map(|d| json!(d.trim())).collect());
        for d in &list {
            let name = d.as_str().unwrap_or("").to_lowercase();
            let i = DAYS.iter().position(|x| name.starts_with(&x.to_lowercase())).ok_or_else(|| format!("Unknown day {name:?}: use mon, tue, wed, thu, fri, sat or sun."))?;
            bits |= 1 << i;
        }
        return Ok(Some((When::Days { days: if bits == 0 { ALL_DAYS } else { bits }, minute }, None)));
    }
    if let Some(every) = every {
        let secs = span(&every, "every")?;
        let min = secs / 60;
        if !(1..=MOST_EVERY_MIN).contains(&min) || secs % 60 != 0 {
            return Err("`every` is in whole minutes, from 1m to 365d.".into());
        }
        let first = match (within, at) {
            (Some(s), _) => Some(now + span(&s, "in")? as i64 * 1000),
            (_, Some(s)) => {
                let (at, day) = moment(&s)?;
                // Every day or week at a time of day keeps to it when the
                // clocks change.
                if let Some(minute) = parse_minute(&s).filter(|_| !day && min == 1440) {
                    return Ok(Some((When::Days { days: ALL_DAYS, minute }, None)));
                }
                if min == 10_080
                    && let Some(t) = Local.timestamp_millis_opt(ahead(at)?).single()
                {
                    use chrono::Timelike;
                    return Ok(Some((When::Days { days: 1 << t.weekday().num_days_from_monday(), minute: (t.hour() * 60 + t.minute()) as u16 }, None)));
                }
                Some(ahead(at)?)
            }
            _ => None,
        };
        return Ok(Some((When::Every(min), first)));
    }
    if let Some(s) = within {
        return Ok(Some((When::Once(now + span(&s, "in")? as i64 * 1000), None)));
    }
    let Some(at) = at else { return Ok(None) };
    if let Some(minute) = parse_minute(&at).filter(|_| daily) {
        return Ok(Some((When::Days { days: ALL_DAYS, minute }, None)));
    }
    Ok(Some((When::Once(ahead(moment(&at)?.0)?), None)))
}

/// Puts a call's other fields in `task`: its words, how long it goes on, its
/// check and where it goes.
fn fill(task: &mut Task, me: &Me, input: &Value, now: i64) -> Result<(), String> {
    let mut words = false;
    if let Some(s) = text(input, "name") {
        task.name = crate::look::one_line(&s).head(60).to_string();
    }
    if let Some(s) = text(input, "message") {
        (task.prompt, words) = (s, true);
    }
    // (0 takes a limit away.)
    if let Some(n) = given(input, "times") {
        task.left = n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or("`times` is a number.")?;
    }
    if let Some(s) = given(input, "until").map(|_| text(input, "until").unwrap_or_default()) {
        task.until = match parse_moment(&s, now).filter(|_| parse_span(&s).is_none()) {
            _ if s == "0" || s == "none" => 0,
            Some((at, _)) if at > now => at,
            Some(_) => return Err("`until` has passed.".into()),
            None => now + parse_span(&s).ok_or_else(|| format!("Can't read `until` {s:?}: write it like \"18:00\", \"2027-01-31 18:00\" or \"2h\"."))? as i64 * 1000,
        };
    }
    if input.get("check").is_some_and(|v| v.is_string()) {
        let s = text(input, "check").unwrap_or_default();
        if !s.is_empty() && !me.runs {
            return Err("Commands are disabled for this conversation, so it can't have a `check`.".into());
        }
        words |= s != task.check;
        (task.check, task.last) = (s, String::new());
    }
    if let Some(s) = text(input, "send_if") {
        task.send_if = match s.as_str() {
            "ok" => SendIf::Ok,
            "fails" => SendIf::Fails,
            "changes" => SendIf::Changes,
            _ => return Err("`send_if` is ok, fails or changes.".into()),
        };
    }
    if let Some(to) = text(input, "to").or_else(|| text(input, "where")) {
        if me.sub && to != "here" {
            return Err("A subagent's reminders come to itself: `to` is \"here\".".into());
        }
        match to.as_str() {
            "here" => (task.conv, task.own) = (me.id.clone(), false),
            "new" => (task.conv, task.own) = (String::new(), false),
            "own" if task.own => {}
            "own" => (task.conv, task.own) = (String::new(), true),
            _ => return Err("`to` is here, new or own.".into()),
        }
        task.quiet &= to == "here";
    }
    for (k, v) in [("model", &mut task.model), ("effort", &mut task.effort)] {
        if let Some(s) = text(input, k) {
            *v = s;
        }
    }
    if text(input, "model").is_some_and(|m| m != me.model) {
        task.provider = api::Provider::of(&task.model).id().to_string();
    }
    if let Some(s) = text(input, "folder") {
        let dir = std::path::Path::new(&me.folder).join(instructions::expand_home(&s, &instructions::user_home()));
        if !dir.is_dir() {
            return Err(format!("Folder not found: {}", dir.display()));
        }
        task.folder = dir.display().to_string();
    }
    if let Some(on) = given(input, "on") {
        task.off = !on.as_bool().ok_or("`on` is true or false.")?;
    }
    if words {
        // What it says or runs is this model's now, not the user's.
        task.by = me.id.clone();
    }
    if task.conv.is_empty() && task.when.closest(now) < NEW_EVERY_MIN {
        return Err(format!("A new conversation at most every {NEW_EVERY_MIN} minutes."));
    }
    Ok(())
}

/// Saves `task`, first due at `first` when that is given, and gives it as it
/// is then.
fn keep(task: Task, first: Option<i64>, now: i64) -> Result<Task, String> {
    schedule::change(|b| {
        let own = b.tasks.iter().filter(|t| t.by == task.by && !t.off).count();
        if task.id == 0 && own >= MOST_OWN {
            return Err(format!("This conversation has {MOST_OWN} set already: stop one first."));
        }
        let mut task = task;
        if !task.off && task.until > 0 && first.or_else(|| task.when.next(now)).is_some_and(|at| at > task.until) && task.check.is_empty() {
            return Err("`until` is before the first time.".into());
        }
        let id = b.put(std::mem::take(&mut task), now);
        let kept = b.tasks.iter_mut().find(|t| t.id == id).ok_or("It is gone.")?;
        if let Some(at) = first.filter(|_| !kept.off) {
            kept.next_at = at;
        }
        Ok(kept.clone())
    })
}

/// "Jan 18, 2027, 9:00 AM (in 3 days)" for the next few times.
fn next_times(task: &Task, now: i64) -> String {
    let mut s = vec![];
    let mut at = task.next_at;
    let most = if task.left > 0 { task.left.min(3) } else { 3 };
    while at > 0 && s.len() < most as usize {
        s.push(crate::time::full_time(at, offset_at(at)));
        at = task.after(at);
    }
    match s.len() {
        0 => "never".into(),
        1 => format!("next {} (in {})", s[0], crate::time::until(task.next_at.max(now))),
        _ => format!("next {}", s.join("; then ")),
    }
}

/// Where it goes.
fn goes_to(task: &Task, me: &str) -> &'static str {
    match () {
        _ if task.own => "a conversation of its own",
        _ if task.conv.is_empty() => "a new conversation each time",
        _ if task.conv == me => "this conversation",
        _ => "another conversation",
    }
}

/// What a check says now, for the model to see that it does what it meant.
fn first_look(task: &mut Task) -> String {
    if task.check.is_empty() || task.off {
        return String::new();
    }
    let seen = schedule::look(task);
    let comes = task.send_if != SendIf::Changes && task.comes(&seen);
    task.last = seen.said.clone();
    format!("\nIts check now: {}{}", seen.words(), if comes { "\nThat already holds, so the message comes at the first time." } else { "" })
}

/// The TIME kit's actions.
pub(crate) fn tool(me: &Me, name: &str, input: &Value, now: i64) -> Result<String, String> {
    let id = given(input, "id").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()));
    // Its own, and for the user's own session anyone's: what it may do to
    // those is in the kit's words.
    let find = || {
        let id = id.ok_or("Give the `id`: `list` has them.")?;
        let t = schedule::book().tasks.into_iter().find(|t| t.id == id).ok_or_else(|| format!("Nothing with id {id}."))?;
        if me.sub && t.by != me.id { Err(format!("{id} isn't yours.")) } else { Ok(t) }
    };
    let ends = |id: u64| format!("{} id {id}", crate::tools::call_name("TIME_STOP"));
    match name {
        "TIME_SET" | "SCHEDULE_ADD" => {
            if text(input, "message").is_none() {
                return Err("Give the `message` to send.".into());
            }
            let (when, first) = when_of(input, now)?.ok_or("Say when: `in`, `at` (with `days`), `every` or `cron`.")?;
            let mut task = Task {
                when,
                conv: me.id.clone(),
                folder: me.folder.clone(),
                provider: me.provider.clone(),
                model: me.model.clone(),
                effort: me.effort.clone(),
                // A reminder to itself, which the user needn't hear of.
                quiet: name == "TIME_SET" && (given(input, "in").is_some() || given(input, "every").is_some()),
                ..Default::default()
            };
            fill(&mut task, me, input, now)?;
            if task.name.is_empty() {
                task.name = crate::look::one_line(&task.prompt).head(60).to_string();
            }
            let look = first_look(&mut task);
            let task = keep(task, first, now)?;
            Ok(format!(
                "Set {}: {}, {}. It goes to {}, while Oak is open. End it with {}.{look}",
                task.id,
                schedule::lower(&task.words()),
                next_times(&task, now),
                goes_to(&task, &me.id),
                ends(task.id)
            ))
        }
        "TIME_CHANGE" => {
            let mut task = find()?;
            let when = when_of(input, now)?;
            if let Some((when, _)) = when {
                task.when = when;
            }
            let (check, was_off) = (task.check.clone(), task.off);
            if when.is_some() {
                task.off = false;
            }
            fill(&mut task, me, input, now)?;
            let look = if task.check != check { first_look(&mut task) } else { String::new() };
            // (What is still to come stays due when it was.)
            let first = when.map_or((!was_off && task.next_at > now && (task.until == 0 || task.next_at <= task.until)).then_some(task.next_at), |(_, first)| first);
            let task = keep(task, first, now)?;
            if task.off {
                return Ok(format!("Changed {}: it is off.", task.id));
            }
            if task.next_at == 0 {
                return Err(format!("Changed {}, but it has no time to come any more: give it a new one.", task.id));
            }
            Ok(format!("Changed {}: {}, {}, to {}.{look}", task.id, schedule::lower(&task.words()), next_times(&task, now), goes_to(&task, &me.id)))
        }
        "TIME_STOP" | "SCHEDULE_REMOVE" => {
            let t = find()?;
            schedule::change(|b| b.tasks.retain(|k| k.id != t.id));
            Ok(format!("Stopped {} ({}).", t.id, t.name))
        }
        "TIME_RUN" => {
            let t = find()?;
            schedule::ask_now(t.id);
            Ok(format!("{} ({}) goes to {} now. Its times stay as they are.", t.id, t.name, goes_to(&t, &me.id)))
        }
        "TIME_LIST" => {
            let mut s = format!("It is {}.", crate::time::full_time(now, offset_at(now)));
            for h in &me.beats {
                s += &format!("\n{} {} ({}), next in {}: {}", if h.once { "Timer" } else { "Heartbeat" }, h.id, h.words(), crate::time::until(h.next_at), h.message);
            }
            let all = !me.sub && input["all"].as_bool().unwrap_or(false);
            let book = schedule::book();
            let (mine, others): (Vec<&Task>, Vec<&Task>) = book.tasks.iter().partition(|t| t.by == me.id || t.conv == me.id);
            for t in mine.iter().chain(others.iter().filter(|_| all)) {
                let next = if t.off || t.next_at == 0 { "off".to_string() } else { format!("next in {}", crate::time::until(t.next_at)) };
                let whose = match () {
                    _ if t.by.is_empty() => ", set by the user",
                    _ if t.by != me.id => ", set by another conversation's agent",
                    _ => "",
                };
                s += &format!("\n{} \"{}\" ({}{whose}), {next}, to {}: {}", t.id, t.name, schedule::lower(&t.words()), goes_to(t, &me.id), t.prompt);
                if !t.check.is_empty() {
                    s += &format!("\n  check: {}", t.check);
                    if !t.last.is_empty() {
                        s += &format!("\n  it last said: {}", crate::look::one_line(&t.last).head(200));
                    }
                }
                if let Some(r) = book.runs.iter().find(|r| r.task == t.id) {
                    let how = match () {
                        _ if !r.error.is_empty() => format!("failed: {}", r.error),
                        _ if r.done_at == 0 => "at work".into(),
                        _ => "finished".into(),
                    };
                    s += &format!("\n  last run {}: {how}", crate::time::full_time(r.at, offset_at(r.at)));
                }
            }
            if !all && !me.sub && !others.is_empty() {
                s += &format!("\n{} more elsewhere in Oak: `all` true lists them.", others.len());
            }
            Ok(s)
        }
        _ => Err(format!("Unknown tool {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::{Book, book, change};
    use crate::schedule_when::{WEEKDAYS, at_minute};
    use chrono::NaiveDate;

    fn local(d: u32, minute: u16) -> i64 {
        at_minute(NaiveDate::from_ymd_opt(2027, 1, d).unwrap(), minute).unwrap()
    }

    fn me(id: &str) -> Me {
        Me::of(&Conversation { id: id.into(), folder: crate::temp_dir(), model: "claude-sonnet-5-6".into(), ..Default::default() })
    }

    /// The fields for when, alone and together (Friday 2027-01-15, 10:00).
    #[test]
    fn when_is_read_from_the_fields() {
        let now = local(15, 600);
        let hour = 3_600_000;
        for (input, want) in [
            (json!({"in": "90s"}), (When::Once(now + 90_000), None)),
            (json!({"in": 20}), (When::Once(now + 1_200_000), None)),
            (json!({"at": "18:30"}), (When::Once(local(15, 1110)), None)),
            (json!({"at": "9am"}), (When::Once(local(16, 540)), None)),
            (json!({"every": "45m"}), (When::Every(45), None)),
            (json!({"every": "2h", "in": "1h"}), (When::Every(120), Some(now + hour))),
            (json!({"every": "3d", "at": "09:00"}), (When::Every(4320), Some(local(16, 540)))),
            (json!({"every": "1d", "at": "09:00"}), (When::Days { days: ALL_DAYS, minute: 540 }, None)),
            (json!({"every": "1w", "at": "2027-01-20 09:00"}), (When::Days { days: 1 << 2, minute: 540 }, None)),
            (json!({"days": ["mon", "friday"], "at": "9:00"}), (When::Days { days: 0b1_0001, minute: 540 }, None)),
            (json!({"cron": "0 9 * * 1-5"}), (When::Days { days: WEEKDAYS, minute: 540 }, None)),
            // As the kit's earlier fields said it.
            (json!({"time": "09:00"}), (When::Days { days: ALL_DAYS, minute: 540 }, None)),
            (json!({"time": "09:00", "date": "2027-01-31"}), (When::Once(local(31, 540)), None)),
            (json!({"interval_minutes": 30}), (When::Every(30), None)),
        ] {
            assert_eq!(when_of(&input, now), Ok(Some(want)), "{input}");
        }
        assert_eq!(when_of(&json!({"message": "x"}), now), Ok(None));
        for (bad, why) in [
            (json!({"in": "soon"}), "Can't read `in`"),
            (json!({"at": "soon"}), "Can't read `at`"),
            (json!({"at": "2020-01-01 09:00"}), "passed"),
            (json!({"in": "5m", "at": "9:00"}), "either"),
            (json!({"every": "30s"}), "whole minutes"),
            (json!({"days": ["mon"]}), "time of day"),
            (json!({"days": ["mon"], "every": "5m"}), "cron"),
            (json!({"cron": "0 0 30 2 *"}), "never"),
            (json!({"cron": "* * * * *", "every": "5m"}), "leave out"),
        ] {
            assert!(when_of(&bad, now).unwrap_err().contains(why), "{bad}");
        }
    }

    /// A model sets things, changes them, lists and stops them; a subagent
    /// only its own, to itself.
    #[test]
    fn a_model_runs_its_own_time() {
        let now = local(15, 600);
        let me = me("unit-time-me");
        let call = |name: &str, input: Value| tool(&me, name, &input, now);
        let mine = || book().tasks.into_iter().filter(|t| t.by == "unit-time-me").collect::<Vec<Task>>();
        let said = call("TIME_SET", json!({"message": "Look at the builds", "name": "Builds", "days": ["mon", "fri"], "at": "09:00", "to": "new"})).unwrap();
        assert!(said.contains("mon, Fri at 9:00 AM, next Jan 18, 2027, 9:00 AM; then Jan 22, 2027, 9:00 AM; then Jan 25"), "{said}");
        let id = mine()[0].id;
        assert!(mine()[0].conv.is_empty() && !mine()[0].quiet && mine()[0].next_at == local(18, 540));
        // Only what is given changes, and what was due stays due.
        call("TIME_CHANGE", json!({"id": id, "message": "Look again", "times": 2, "to": "own", "effort": "high"})).unwrap();
        let t = &mine()[0];
        assert_eq!((t.prompt.as_str(), t.name.as_str(), t.left, t.own, t.effort.as_str(), t.next_at), ("Look again", "Builds", 2, true, "high", local(18, 540)));
        assert!(call("TIME_CHANGE", json!({"id": id, "on": false})).unwrap().contains("off"));
        assert!(mine()[0].off && mine()[0].next_at == 0);
        assert!(call("TIME_CHANGE", json!({"id": id, "every": "2h", "until": "1d"})).unwrap().contains("every 2 hours"));
        let t = &mine()[0];
        assert!(!t.off && t.next_at == now + 7_200_000 && t.until == now + 86_400_000);
        // A reminder to itself is quiet.
        call("TIME_SET", json!({"message": "Is it done?", "in": "10m"})).unwrap();
        let t = mine().pop().unwrap();
        assert!(t.quiet && t.conv == me.id && t.name == "Is it done?");
        // The user's, and another agent's, are there too.
        let users = change(|b| b.put(Task { name: "Theirs".into(), prompt: "Hello".into(), conv: me.id.clone(), when: When::Every(60), ..Default::default() }, now));
        let list = call("TIME_LIST", json!({})).unwrap();
        assert!(list.starts_with("It is Jan 15, 2027, 10:00 AM.") && list.contains("Builds") && list.contains("\"Theirs\" (every hour, set by the user)"), "{list}");
        call("TIME_CHANGE", json!({"id": users, "every": "2h"})).unwrap();
        let of = |id: u64| book().tasks.into_iter().find(|t| t.id == id).unwrap();
        assert!(of(users).by.is_empty(), "still the user's words");
        call("TIME_CHANGE", json!({"id": users, "message": "Bye"})).unwrap();
        assert_eq!(of(users).by, me.id, "its words now");
        let sub = Me { id: "unit-time-sub".into(), sub: true, ..me.clone() };
        assert!(tool(&sub, "TIME_STOP", &json!({"id": id}), now).unwrap_err().contains("isn't yours"));
        assert!(tool(&sub, "TIME_SET", &json!({"message": "x", "in": "5m", "to": "new"}), now).unwrap_err().contains("here"));
        for (bad, why) in [
            (json!({"in": "5m"}), "message"),
            (json!({"message": "y"}), "Say when"),
            (json!({"message": "y", "every": "1m", "to": "new"}), "at most"),
            (json!({"message": "y", "cron": "* * * * *", "to": "own"}), "at most"),
            (json!({"message": "y", "every": "1h", "until": "5m"}), "before the first"),
            (json!({"message": "y", "in": "5m", "send_if": "maybe"}), "send_if"),
            (json!({"message": "y", "in": "5m", "folder": "no/such/folder"}), "not found"),
        ] {
            assert!(call("TIME_SET", bad.clone()).unwrap_err().contains(why), "{bad}");
        }
        let still = Me { runs: false, ..me.clone() };
        assert!(tool(&still, "TIME_SET", &json!({"message": "y", "every": "5m", "check": "true"}), now).unwrap_err().contains("disabled"));
        for t in mine() {
            call("TIME_STOP", json!({"id": t.id})).unwrap();
        }
        assert!(mine().is_empty() && call("TIME_STOP", json!({"id": id})).is_err());
    }

    /// How a task goes on and ends: every so often from its first time, so
    /// many times, until a time, with a last check then.
    #[test]
    fn it_ends_when_it_said() {
        let now = local(15, 600);
        let min = 60_000;
        let mut b = Book::default();
        let task = |t: Task| Task { when: When::Every(10), prompt: "x".into(), ..t };
        let twice = b.put(task(Task { left: 2, quiet: true, ..Default::default() }), now);
        let until = b.put(task(Task { until: now + 25 * min, ..Default::default() }), now);
        let check = b.put(task(Task { until: now + 25 * min, check: "false".into(), ..Default::default() }), now);
        let due = |b: &mut Book, at: i64| b.take_due(at, &[]).iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(due(&mut b, now + 10 * min + 900), [twice, until, check]);
        b.sent(twice);
        assert_eq!(b.tasks[0].next_at, now + 20 * min, "no drift");
        assert!(b.take_due(now + 20 * min, &[twice, until, check]).is_empty(), "held");
        assert_eq!(due(&mut b, now + 20 * min), [twice, until, check]);
        b.sent(twice);
        b.end(twice);
        assert!(!b.tasks.iter().any(|t| t.id == twice), "a quiet one goes");
        let next = |b: &Book, id: u64| b.tasks.iter().find(|t| t.id == id).map(|t| (t.off, t.next_at)).unwrap();
        assert_eq!((next(&b, until), next(&b, check)), ((true, 0), (false, now + 25 * min)));
        assert_eq!(due(&mut b, now + 25 * min), [check]);
        assert_eq!(next(&b, check), (true, 0));
    }

    /// A check says whether the message comes.
    #[test]
    fn a_check_decides() {
        let mut t = Task { check: "echo hello; exit 0".into(), folder: crate::temp_dir().display().to_string(), ..Default::default() };
        let seen = schedule::look(&t);
        assert_eq!((seen.code, seen.said.as_str()), (Some(0), "hello"));
        assert!(t.comes(&seen));
        t.send_if = SendIf::Fails;
        assert!(!t.comes(&seen));
        t.send_if = SendIf::Changes;
        assert!(t.comes(&seen));
        t.last = "hello".into();
        assert!(!t.comes(&seen));
        t.check = "echo no >&2; exit 3".into();
        let seen = schedule::look(&t);
        assert_eq!(seen.code, Some(3));
        assert!(seen.words().contains("exit code 3") && seen.said.contains("no"), "{}", seen.words());
    }
}
