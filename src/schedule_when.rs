//! When a task of the schedule runs (`When`), and reading what people and
//! models write for it: a time of day, a date, a stretch of time ("1h30m"),
//! a cron line. All in local time.

use super::*;
use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Every day, as `When::Days` keeps them (Monday the first bit).
pub(crate) const ALL_DAYS: u8 = 0b111_1111;
pub(crate) const WEEKDAYS: u8 = 0b001_1111;
pub(crate) const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
/// The longest `When::Every`: a year.
pub(crate) const MOST_EVERY_MIN: u64 = 525_600;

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
    /// By a cron line that is none of the above.
    Cron(Cron),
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
            When::Cron(c) => c.next(now),
        }
    }

    /// "Every day at 9:00 AM".
    pub(crate) fn words(self) -> String {
        match self {
            When::Once(at) => format!("Once, {} at {}", crate::time::month_day(at), crate::time::clock12(at, offset_at(at))),
            When::Every(min) => format!("Every {}", agent::every(min)),
            When::Days { days, minute } => format!("{} at {}", days_words(days), minute_words(minute)),
            When::Cron(c) => c.words(),
        }
    }

    /// The least time between two of its runs, in minutes, by the next few.
    pub(crate) fn closest(self, now: i64) -> u64 {
        match self {
            When::Every(min) => min,
            When::Cron(_) => {
                let mut at = now;
                let times: Vec<i64> = std::iter::from_fn(|| {
                    at = self.next(at)?;
                    Some(at)
                })
                .take(64)
                .collect();
                times.windows(2).map(|w| (w[1] - w[0]) as u64 / 60_000).min().unwrap_or(u64::MAX)
            }
            _ => u64::MAX,
        }
    }
}

/// "Every day", "Weekdays", "Mon, Fri".
fn days_words(days: u8) -> String {
    match days {
        ALL_DAYS => "Every day".to_string(),
        WEEKDAYS => "Weekdays".to_string(),
        _ => names(&DAYS, days.into()),
    }
}

/// The names whose bits are set.
fn names(all: &[&str], bits: u64) -> String {
    all.iter().enumerate().filter(|(i, _)| bits >> i & 1 == 1).map(|(_, d)| *d).collect::<Vec<_>>().join(", ")
}

/// How far local time is ahead of UTC at `at`, which daylight saving may
/// make another than now's.
pub(crate) fn offset_at(at: i64) -> i64 {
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

/// A stretch of time as people write one, in seconds: "90s", "20 min",
/// "1h30m", "2 days", "1w". A bare number is minutes.
pub(crate) fn parse_span(s: &str) -> Option<u64> {
    let mut rest = s.trim().to_lowercase();
    if let Ok(min) = rest.parse::<f64>() {
        return (min > 0.0 && min < 1e9).then_some((min * 60.0) as u64);
    }
    let mut total = 0.0;
    while !rest.is_empty() {
        let n = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        let value: f64 = rest[..n].parse().ok()?;
        let tail = rest[n..].trim_start();
        let u = tail.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(tail.len());
        total += value
            * match &tail[..u] {
                "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
                "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
                "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
                "d" | "day" | "days" => 86_400.0,
                "w" | "week" | "weeks" => 604_800.0,
                _ => return None,
            };
        rest = tail[u..].trim_start_matches([' ', ',']).to_string();
    }
    (total > 0.0 && total < 1e10).then_some(total as u64)
}

/// A moment as people write one: "18:30" (the next one), "tomorrow 9am",
/// "2027-01-31 09:00". Gives whether a day was named, too.
pub(crate) fn parse_moment(s: &str, now: i64) -> Option<(i64, bool)> {
    let s = s.trim().to_lowercase();
    let today = Local.timestamp_millis_opt(now).single()?.date_naive();
    let on = |date: NaiveDate, time: &str| at_minute(date, parse_minute(time.trim().trim_start_matches("at "))?).map(|at| (at, true));
    if let Some(time) = s.strip_prefix("today") {
        return on(today, time);
    }
    if let Some(time) = s.strip_prefix("tomorrow") {
        return on(today.succ_opt()?, time);
    }
    if let Some((date, time)) = s.split_at_checked(10)
        && let Ok(date) = NaiveDate::parse_from_str(date, "%Y-%m-%d")
    {
        // (Seconds, as in "09:00:00", go.)
        let time = time.trim_start_matches(['t', ' ']);
        let time = if time.matches(':').count() == 2 { time.rsplit_once(':')?.0 } else { time };
        return on(date, time);
    }
    let minute = parse_minute(&s)?;
    When::Days { days: ALL_DAYS, minute }.next(now).map(|at| (at, false))
}

/// A cron line's five fields, a bit for each value they allow: the minutes,
/// the hours, the days of the month, the months (both from bit 1) and the
/// days of the week (Monday first).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cron {
    minutes: u64,
    hours: u64,
    dates: u64,
    months: u64,
    days: u8,
}

const ALL_MINUTES: u64 = (1 << 60) - 1;
const ALL_HOURS: u64 = (1 << 24) - 1;
const ALL_DATES: u64 = ((1 << 31) - 1) << 1;
const ALL_MONTHS: u64 = ((1 << 12) - 1) << 1;

/// One field: `*`, `5`, `1-5`, `*/10`, `0-30/5`, or some of them with commas.
fn field(s: &str, what: &str, low: u32, high: u32, named: &[&str]) -> Result<u64, String> {
    let bad = || format!("Can't read {s:?} as the {what} of a cron line.");
    let value = |v: &str| -> Result<u32, String> {
        let n = match named.iter().position(|n| n.eq_ignore_ascii_case(v)) {
            Some(i) => i as u32 + if what == "month" { 1 } else { 0 },
            None => v.parse().map_err(|_| bad())?,
        };
        if (low..=high).contains(&n) { Ok(n) } else { Err(format!("{v} is no {what}: {low} to {high}.")) }
    };
    let mut bits = 0;
    for part in s.split(',') {
        let (range, step) = part.split_once('/').map_or((part, None), |(r, n)| (r, Some(n)));
        let step = step.map_or(Ok(1), |n| n.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(bad))?;
        let (from, to) = match range.split_once('-') {
            _ if range == "*" => (low, high),
            Some((a, b)) => (value(a)?, value(b)?),
            None if part.contains('/') => (value(range)?, high),
            None => (value(range)?, value(range)?),
        };
        if from > to {
            return Err(bad());
        }
        for n in (from..=to).step_by(step) {
            bits |= 1 << n;
        }
    }
    Ok(bits)
}

/// The values of `bits`, as a cron field writes them.
fn text(bits: u64, low: u32, all: u64) -> String {
    if bits == all {
        return "*".into();
    }
    if let Some(n) = step_of(bits, all) {
        return format!("*/{n}");
    }
    let on = |n: u32| n < 64 && bits >> n & 1 == 1;
    let mut parts = vec![];
    let mut n = low;
    while n < 64 {
        if on(n) {
            let from = n;
            while on(n + 1) {
                n += 1;
            }
            match n - from {
                0 => parts.push(from.to_string()),
                1 => parts.extend([from.to_string(), n.to_string()]),
                _ => parts.push(format!("{from}-{n}")),
            }
        }
        n += 1;
    }
    parts.join(",")
}

/// The step when `bits` are every nth of `all`, from its first.
fn step_of(bits: u64, all: u64) -> Option<u32> {
    let low = all.trailing_zeros();
    let every = |n: u32| (low..64 - all.leading_zeros()).step_by(n as usize).fold(0, |b, i| b | 1 << i);
    (2..=30).find(|n| bits.count_ones() > 1 && every(*n) == bits)
}

impl Cron {
    /// Reads a line, as the simplest `When` that says it.
    pub(crate) fn read(line: &str) -> Result<When, String> {
        let line = match line.trim().to_lowercase().as_str() {
            "@hourly" => "0 * * * *".to_string(),
            "@daily" | "@midnight" => "0 0 * * *".into(),
            "@weekly" => "0 0 * * 0".into(),
            "@monthly" => "0 0 1 * *".into(),
            "@yearly" | "@annually" => "0 0 1 1 *".into(),
            l => l.to_string(),
        };
        let f: Vec<&str> = line.split_whitespace().collect();
        let [minutes, hours, dates, months, days] = f[..] else {
            return Err("A cron line has five fields: minute, hour, day of the month, month, day of the week.".into());
        };
        // (Sunday is 0 and 7 there; here it is the last day.)
        let d = field(days, "day of the week", 0, 7, &["sun", "mon", "tue", "wed", "thu", "fri", "sat"])?;
        let c = Cron {
            minutes: field(minutes, "minute", 0, 59, &[])?,
            hours: field(hours, "hour", 0, 23, &[])?,
            dates: field(dates, "day of the month", 1, 31, &[])?,
            months: field(months, "month", 1, 12, &MONTHS)?,
            days: (d >> 1 & 0x3f) as u8 | if d & 0x81 != 0 { 1 << 6 } else { 0 },
        };
        if c.dates == ALL_DATES && c.months == ALL_MONTHS && c.minutes.count_ones() == 1 && c.hours.count_ones() == 1 {
            return Ok(When::Days { days: c.days, minute: (c.hours.trailing_zeros() * 60 + c.minutes.trailing_zeros()) as u16 });
        }
        Ok(When::Cron(c))
    }

    /// Whether it runs on `date`: on either kind of day, when it names both.
    fn on(&self, date: NaiveDate) -> bool {
        let of_month = self.dates >> date.day() & 1 == 1;
        let of_week = self.days >> date.weekday().num_days_from_monday() & 1 == 1;
        self.months >> date.month() & 1 == 1
            && match (self.dates == ALL_DATES, self.days == ALL_DAYS) {
                (false, false) => of_month || of_week,
                _ => of_month && of_week,
            }
    }

    fn next(&self, now: i64) -> Option<i64> {
        let today = Local.timestamp_millis_opt(now).single()?.date_naive();
        // (Nine years: February 29 can be eight away.)
        (0..366 * 9).filter_map(|d| today.checked_add_days(chrono::Days::new(d))).filter(|d| self.on(*d)).find_map(|d| {
            let minutes = (0..24u16).filter(|h| self.hours >> h & 1 == 1).flat_map(|h| (0..60u16).filter(|m| self.minutes >> m & 1 == 1).map(move |m| h * 60 + m));
            minutes.filter_map(|m| at_minute(d, m)).find(|at| *at > now)
        })
    }

    /// "Every 10 minutes from 9:00 AM until 6:00 PM, weekdays".
    fn words(&self) -> String {
        let hours: Vec<u16> = (0..24).filter(|h| self.hours >> h & 1 == 1).collect();
        let minutes: Vec<u16> = (0..60).filter(|m| self.minutes >> m & 1 == 1).collect();
        let (first, last) = (hours.first().copied().unwrap_or(0), hours.last().copied().unwrap_or(0));
        let one_stretch = usize::from(last - first) + 1 == hours.len();
        let often = match step_of(self.minutes, ALL_MINUTES) {
            _ if self.minutes == ALL_MINUTES => Some("Every minute".to_string()),
            Some(n) if 60 % n == 0 => Some(format!("Every {n} minutes")),
            _ if minutes.len() == 1 && hours.len() > 4 => Some(match minutes[0] {
                0 => "Every hour".into(),
                m => format!("Every hour at {m} past"),
            }),
            _ => None,
        };
        let mut s = match often {
            Some(often) if self.hours == ALL_HOURS => often,
            Some(often) if one_stretch && minutes.len() == 1 => format!("{often}, {} to {}", minute_words(first * 60 + minutes[0]), minute_words(last * 60 + minutes[0])),
            Some(often) if one_stretch => format!("{often} from {} until {}", minute_words(first * 60), minute_words((last + 1) % 24 * 60)),
            None if hours.len() * minutes.len() <= 4 => {
                format!("At {}", hours.iter().flat_map(|h| minutes.iter().map(move |m| minute_words(h * 60 + m))).collect::<Vec<_>>().join(", "))
            }
            _ => return format!("By the cron line {self}"),
        };
        let dates = (1..=31u32).filter(|d| self.dates >> d & 1 == 1).map(ordinal).collect::<Vec<_>>().join(", ");
        let days = if self.days == WEEKDAYS { "weekdays".to_string() } else { days_words(self.days) };
        match (self.dates == ALL_DATES, self.days == ALL_DAYS) {
            (true, true) => {}
            (true, false) => s += &format!(", {days}"),
            (false, true) => s += &format!(", on the {dates}"),
            (false, false) => s += &format!(", on the {dates} and {days}"),
        }
        if self.months != ALL_MONTHS {
            s += &format!(", in {}", names(&MONTHS, self.months >> 1));
        }
        s
    }
}

fn ordinal(n: u32) -> String {
    let end = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

impl std::fmt::Display for Cron {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let days = u64::from(self.days) << 1;
        let days = if self.days == ALL_DAYS { "*".to_string() } else { text(days, 1, 0) };
        write!(f, "{} {} {} {} {days}", text(self.minutes, 0, ALL_MINUTES), text(self.hours, 0, ALL_HOURS), text(self.dates, 1, ALL_DATES), text(self.months, 1, ALL_MONTHS))
    }
}

impl Serialize for Cron {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Cron {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Cron, D::Error> {
        match Cron::read(&String::deserialize(d)?) {
            Ok(When::Cron(c)) => Ok(c),
            Ok(_) => Err(serde::de::Error::custom("not a cron line of its own")),
            Err(e) => Err(serde::de::Error::custom(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn local(y: i32, mo: u32, d: u32, minute: u16) -> i64 {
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
        for (s, want) in [("90s", Some(90)), ("20", Some(1200)), ("20 min", Some(1200)), ("1h30m", Some(5400)), ("1.5 hours", Some(5400)), ("2 days, 1 hour", Some(176_400)), ("1w", Some(604_800)), ("a while", None), ("5 parsecs", None), ("0", None), ("", None)] {
            assert_eq!(parse_span(s), want, "{s:?}");
        }
        // Friday 2027-01-15, 10:00.
        let now = local(2027, 1, 15, 600);
        for (s, want) in [
            ("18:30", Some((local(2027, 1, 15, 1110), false))),
            ("9am", Some((local(2027, 1, 16, 540), false))),
            ("tomorrow 9:00", Some((local(2027, 1, 16, 540), true))),
            ("today at 11", Some((local(2027, 1, 15, 660), true))),
            ("2027-02-01 09:00", Some((local(2027, 2, 1, 540), true))),
            ("2027-02-01T09:00:00", Some((local(2027, 2, 1, 540), true))),
            ("2027-02-01", None),
            ("soon", None),
        ] {
            assert_eq!(parse_moment(s, now), want, "{s:?}");
        }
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

    /// Cron lines: the next time, in words, and back as they were; the plain
    /// ones are days at a time.
    #[test]
    fn cron_lines_are_read() {
        let now = local(2027, 1, 15, 603);
        for (line, next, words) in [
            ("*/10 9-17 * * 1-5", local(2027, 1, 15, 610), "Every 10 minutes from 9:00 AM until 6:00 PM, weekdays"),
            ("*/15 * * * *", local(2027, 1, 15, 615), "Every 15 minutes"),
            ("0 * * * *", local(2027, 1, 15, 660), "Every hour"),
            ("0 9 1,15 * *", local(2027, 2, 1, 540), "At 9:00 AM, on the 1st, 15th"),
            ("0 9,17 * * *", local(2027, 1, 15, 1020), "At 9:00 AM, 5:00 PM"),
            ("0 0 29 feb *", local(2028, 2, 29, 0), "At 12:00 AM, on the 29th, in Feb"),
            ("30 8 1 * mon", local(2027, 1, 18, 510), "At 8:30 AM, on the 1st and Mon"),
        ] {
            let when = Cron::read(line).unwrap();
            assert!(matches!(when, When::Cron(_)), "{line}");
            assert_eq!((when.next(now), when.words().as_str()), (Some(next), words), "{line}");
            let back: When = serde_json::from_str(&serde_json::to_string(&when).unwrap()).unwrap();
            assert_eq!(back, when, "{line}");
        }
        assert_eq!(Cron::read("0 9 * * 1-5"), Ok(When::Days { days: WEEKDAYS, minute: 540 }));
        assert_eq!(Cron::read("30 21 * * 0"), Ok(When::Days { days: 1 << 6, minute: 1290 }));
        assert_eq!(Cron::read("@daily"), Ok(When::Days { days: ALL_DAYS, minute: 0 }));
        assert_eq!(Cron::read("0 0 31 2 *").unwrap().next(now), None);
        assert_eq!(Cron::read("0,2 * * * *").unwrap().closest(now), 2);
        for bad in ["* * * *", "60 * * * *", "x * * * *", "*/0 * * * *", "5-1 * * * *", "* * 0 * *"] {
            assert!(Cron::read(bad).is_err(), "{bad}");
        }
    }
}
