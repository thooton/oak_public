//! Claude's shared plan windows, model-only quotas and request refusals.
//! A refusal with no scope is evidence about the requested model, not every
//! model on the account. Old account-wide refusals still reconcile against a
//! newer complete shared-usage report (including resets used elsewhere).

use super::{Limit, Stored};
use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

#[derive(Clone, Serialize, Deserialize)]
pub struct ModelRefusal {
    model: String,
    until: i64,
    at: i64,
}

fn family(model: &str) -> &str {
    for f in ["opus", "sonnet", "haiku", "fable", "mythos"] {
        if model == f || model.starts_with(&format!("claude-{f}-")) {
            return if f == "mythos" { "fable" } else { f };
        }
    }
    model
}

/// The model family's name as users see it ("Fable"), None for an unknown model.
pub(super) fn family_name(model: &str) -> Option<&'static str> {
    Some(match family(model) {
        "opus" => "Opus",
        "sonnet" => "Sonnet",
        "haiku" => "Haiku",
        "fable" => "Fable",
        _ => return None,
    })
}

fn scope(label: &str) -> Option<&str> {
    match label {
        "5h" | "Week" => Some(""),
        "Opus wk" => Some("opus"),
        "Sonnet wk" => Some("sonnet"),
        "Haiku wk" => Some("haiku"),
        "Fable wk" => Some("fable"),
        _ => None,
    }
}

impl Limit {
    /// A quota of one model family's ("Fable wk"), not one of the plan's
    /// shared windows that hold every model ("5h", "Week").
    pub fn model_scoped(&self) -> bool {
        scope(self.label).is_some_and(|s| !s.is_empty())
    }
}

/// `limits` as they hold at `now`: while the plan's shared weekly limit is
/// used up nothing goes through, whatever the 5-hour window reads, so that
/// one counts as used up too, until the week resets (a 5-hour reset before
/// then frees nothing). What users see per account and summed, Claude's and
/// Codex's alike; the readings themselves stay as the provider sent them.
/// A model's own quota (Fable's week) holds only its family and changes
/// nothing here, and a plan without a 5-hour window (a verified Ultra) is
/// given none.
pub fn effective_limits(limits: &[Limit], now: i64) -> Vec<Limit> {
    let week = limits.iter().find(|l| l.label == "Week" && l.percent >= 100.0 && l.resets_at.is_none_or(|r| r > now));
    limits
        .iter()
        .map(|l| match week {
            Some(w) if l.label == "5h" => Limit {
                percent: l.percent.max(100.0),
                // The later of the two: a 5-hour window used up past the
                // week's reset holds until its own.
                resets_at: match (l.resets_at.filter(|&r| r > now && l.percent >= 100.0), w.resets_at) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (_, b) => b,
                },
                ..l.clone()
            },
            _ => l.clone(),
        })
        .collect()
}

/// Whether the 5-hour limit of `limits` reads used up only because the
/// weekly one is (`effective_limits`).
pub fn five_hour_held_by_week(limits: &[Limit], now: i64) -> bool {
    let raw = limits.iter().find(|l| l.label == "5h").map(|l| l.percent);
    let held = effective_limits(limits, now).iter().find(|l| l.label == "5h").map(|l| l.percent);
    raw.is_some_and(|r| r < 100.0) && held.is_some_and(|h| h >= 100.0)
}

/// Whether a plan (as accounts keep it) can go without a 5-hour limit:
/// Ultra ("Max 20x") accounts Anthropic has verified have only weekly ones
/// (claude.com/pricing and the Help Center's "What is the Ultra plan?", since
/// October 30, 2026), and their usage reports and replies carry no 5-hour
/// window. Every other plan's complete reading has both.
pub(super) fn may_lack_five_hour(plan: &str) -> bool {
    plan == "Max 20x"
}

/// The lowest shared usage percentages registered by the running plugins.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct UsageCutoff {
    five_hour: f32,
    weekly: f32,
}

impl UsageCutoff {
    pub(crate) fn new(five_hour: f32, weekly: f32) -> Option<Self> {
        [five_hour, weekly].into_iter().all(|p| p > 0.0 && p <= 100.0).then_some(Self { five_hour, weekly })
    }

    pub(crate) fn tighten(self, other: Self) -> Self {
        Self { five_hour: self.five_hour.min(other.five_hour), weekly: self.weekly.min(other.weekly) }
    }

    fn reached(self, l: &Limit) -> bool {
        match l.label {
            "5h" => l.percent >= self.five_hour,
            "Week" => l.percent >= self.weekly,
            _ => false,
        }
    }
}

pub(super) fn cutoff() -> Option<UsageCutoff> {
    crate::plugins::parts().claude_usage_cutoff
}

/// Keep shared readings across restarts; the model-specific readings (not
/// part of the conservation cutoff) still come from the next usage poll.
pub(super) mod saved_shared {
    use super::*;
    use serde::{Deserializer, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Window {
        label: String,
        percent: f32,
        resets_at: Option<i64>,
    }

    pub fn serialize<S: Serializer>(limits: &[Limit], s: S) -> Result<S::Ok, S::Error> {
        limits.iter().filter(|l| scope(l.label) == Some("") && l.percent.is_finite()).map(|l| Window {
            label: l.label.into(), percent: l.percent, resets_at: l.resets_at,
        }).collect::<Vec<_>>().serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Limit>, D::Error> {
        Ok(Vec::<Window>::deserialize(d)?.into_iter().filter_map(|w| {
            let label = match w.label.as_str() { "5h" => "5h", "Week" => "Week", _ => return None };
            Some(Limit { label, percent: w.percent, resets_at: w.resets_at })
        }).collect())
    }
}

impl Stored {
    /// Each shared window holds independently until it resets or fresh
    /// usage proves it has room. Do not apply this to pay-as-you-go keys.
    pub(super) fn cutoff_windows(&self, now: i64, cutoff: Option<UsageCutoff>) -> [i64; 2] {
        let mut windows = [0, 0];
        if let Some(cutoff) = cutoff.filter(|_| !self.api_key()) {
            for l in self.main_limits().filter(|l| cutoff.reached(l)) {
                let i = usize::from(l.label == "Week");
                let reset = l.resets_at.unwrap_or(now + 60_000);
                if reset > now {
                    windows[i] = windows[i].max(reset);
                }
            }
        }
        windows
    }

    pub(super) fn cutoff_until(&self, now: i64) -> i64 {
        let [five, week] = self.cutoff_windows(now, cutoff());
        five.max(week)
    }

    /// A partial reading, or one already in flight when we learned of a
    /// cutoff, must not reopen the account. A fresh reading may do so.
    pub(super) fn preserve_cutoffs(&self, new: &mut Vec<Limit>, asked_at: i64, now: i64, cutoff: Option<UsageCutoff>) {
        let Some(cutoff) = cutoff.filter(|_| !self.api_key()) else { return };
        for old in self.main_limits().filter(|l| cutoff.reached(l) && l.resets_at.is_none_or(|at| at > now)) {
            match new.iter_mut().find(|l| l.label == old.label) {
                None => new.push(old.clone()),
                Some(l) if asked_at <= self.usage_at && (!cutoff.reached(l) || l.resets_at < old.resets_at) => *l = old.clone(),
                _ => {}
            }
        }
    }
    pub(super) fn main_limits(&self) -> impl Iterator<Item = &Limit> {
        self.limits_for("")
    }

    fn limits_for<'a>(&'a self, model: &'a str) -> impl Iterator<Item = &'a Limit> {
        self.limits.iter().filter(move |l| scope(l.label).is_some_and(|s| s.is_empty() || (!model.is_empty() && s == family(model))))
    }

    pub(super) fn blocked_until(&self, now: i64) -> i64 {
        self.blocked_for("", now)
    }

    pub(super) fn blocked_for(&self, model: &str, now: i64) -> i64 {
        let used_up = self.limits_for(model)
            .filter(|l| l.percent >= 100.0)
            .map(|l| l.resets_at.unwrap_or(now + 60_000))
            .filter(|&at| at > now).max().unwrap_or(0);
        let refused = self.model_refusals.iter().filter(|r| !model.is_empty() && r.model == family(model)).map(|r| r.until).max().unwrap_or(0);
        let at = used_up.max(self.limited_until).max(refused).max(self.unreachable_until).max(self.cutoff_until(now));
        if at > now { at } else { 0 }
    }

    /// A known shared claim holds all models. An absent or unknown claim
    /// holds only the requested family; fresh shared windows still apply.
    pub(super) fn refuse(&mut self, model: &str, claim: &str, until: i64, now: i64) {
        if matches!(claim, "five_hour" | "seven_day" | "5h" | "7d" | "session" | "weekly_all") {
            self.limited_until = self.limited_until.max(until);
            self.limited_at = now;
            return;
        }
        let model = family(model).to_string();
        if let Some(r) = self.model_refusals.iter_mut().find(|r| r.model == model) {
            r.until = r.until.max(until);
            r.at = now;
        } else {
            self.model_refusals.push(ModelRefusal { model, until, at: now });
        }
    }

    pub(super) fn take_limits(&mut self, mut limits: Vec<Limit>, asked_at: i64, now: i64) -> (bool, bool) {
        let models = ["", "opus", "sonnet", "haiku", "fable"];
        let before = models.map(|m| self.blocked_for(m, now) > 0);
        // Room takes a complete *new* reading of the shared windows: the
        // weekly one, and the 5-hour one unless the plan may have none.
        let has = |label: &str| limits.iter().any(|l| l.label == label);
        let complete = has("Week") && (has("5h") || may_lack_five_hour(&self.plan));
        let room = complete && limits.iter().filter(|l| scope(l.label) == Some("")).all(|l| l.percent < 100.0);
        self.preserve_cutoffs(&mut limits, asked_at, now, cutoff());
        self.limits = limits;
        let mut cleared = self.limited_until > now && asked_at > self.limited_at && room;
        if cleared {
            self.limited_until = 0;
        }
        if room && asked_at > self.cloud_limited_at && self.cloud_limited_until > now {
            self.cloud_limited_until = 0;
            cleared = true;
        }
        // Shared room alone cannot clear a Fable refusal. Require a newer
        // reading of that family's own quota as well as both shared windows.
        let limits = &self.limits;
        self.model_refusals.retain(|r| {
            let own: Vec<_> = limits.iter().filter(|l| scope(l.label) == Some(r.model.as_str())).collect();
            let reset = asked_at > r.at && room && !own.is_empty() && own.iter().all(|l| l.percent < 100.0);
            cleared |= reset;
            !reset && r.until > now
        });
        let freed = models.iter().enumerate().any(|(i, m)| before[i] && self.blocked_for(m, now) == 0);
        (cleared, freed)
    }

    pub(super) fn headroom(&self, now: i64) -> f32 {
        self.headroom_for("", now)
    }

    pub(super) fn headroom_for(&self, model: &str, now: i64) -> f32 {
        if self.api_key() { return -1.0; }
        self.limits_for(model)
            .map(|l| if l.resets_at.is_some_and(|at| at <= now) { 100.0 } else { 100.0 - l.percent })
            .reduce(f32::min).unwrap_or(0.0)
    }

    pub(super) fn near_limit(&self, now: i64) -> bool {
        self.main_limits().any(|l| l.resets_at.is_none_or(|at| at > now) && l.percent >= if l.label == "5h" { super::SOON_5H } else { super::SOON_WEEK })
    }
}
