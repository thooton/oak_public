//! How long a conversation's prompt cache should live: five minutes or an
//! hour, decided before each request (Claude).
//!
//! A one-hour write costs 2× fresh input against 1.25× for five minutes,
//! and a request whose newest breakpoint is the one-hour kind reads only
//! one-hour entries. So an hour pays when a pause between five minutes and
//! an hour is likely soon, which would otherwise write the whole context
//! again. The bet, per request: over the r requests the conversation is
//! expected to make before it ends, pauses for longer or rolls its context
//! over, an hour saves λ · 1.2 · C a request (λ the chance of such a pause,
//! C the context) and costs 0.75 · N more (N what a request adds); it is
//! taken when that beats what switching costs now.
//!
//! Measured over 7022 requests: 10% cheaper on input than five minutes
//! always, against 5% for an hour always.
//!
//! While five minutes is in use after an hour was, the last one-hour entry
//! keeps a breakpoint (the anchor), so it stays warm for the next pause.

use crate::oak::Ttl;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// The prices relative to a fresh input token.
const READ: f64 = 0.05;
const WRITE_5M: f64 = 1.25;
const WRITE_1H: f64 = 2.0;

/// A pause between five minutes and an hour, before any are seen: the
/// rate over Oak's conversations, worth this many pauses.
const PRIOR_RATE: f64 = 0.031;
const PRIOR_WEIGHT: f64 = 5.0;
/// The chance a request is the conversation's last for over an hour.
const END_RATE: f64 = 0.012;
/// Pauses and growths kept.
const KEPT_GAPS: usize = 100;
const KEPT_GROWTH: usize = 20;

/// A cache entry: how much of the context it holds (tokens), when it was
/// last used, and (for the anchor) at which request message it ends, in the
/// view after which summary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub tokens: u64,
    pub at: i64,
    pub messages: usize,
    pub base: usize,
}

/// What a conversation's requests showed about its pauses and growth.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// The pauses between requests (seconds), newest last.
    #[serde(default)]
    pub gaps: VecDeque<u32>,
    /// What each request added to the context (tokens), newest last.
    #[serde(default)]
    pub growth: VecDeque<u32>,
    /// The last request: its entry and its lifetime.
    #[serde(default)]
    pub last: Option<Entry>,
    #[serde(default)]
    pub last_ttl: Ttl,
    /// The last one-hour entry.
    #[serde(default)]
    pub hour: Option<Entry>,
    /// Made cold (`cold`) since the last request: what goes before the
    /// conversation may be brought up to date at no extra cost.
    #[serde(default)]
    pub cold: bool,
    /// When the last request was made (keep-alive requests leave it, so
    /// pauses are the user's).
    #[serde(default)]
    pub asked: i64,
}

/// The choice for one request: the lifetime, and the one-hour entry to keep
/// warm with a breakpoint (a request message index).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice {
    pub ttl: Ttl,
    pub anchor: Option<usize>,
}

impl State {
    /// How long the cache the last request wrote lives.
    pub fn ttl_ms(&self) -> i64 {
        match self.last_ttl {
            Ttl::Off => Ttl::FiveMinutes.ms(),
            t => t.ms(),
        }
    }

    /// The chance of a pause between five minutes and an hour after a
    /// request, from what was seen (with the prior).
    fn pause_rate(&self) -> f64 {
        let mid = self.gaps.iter().filter(|&&g| g > 300 && g <= 3600).count() as f64;
        (mid + PRIOR_RATE * PRIOR_WEIGHT) / (self.gaps.len() as f64 + PRIOR_WEIGHT)
    }

    /// What a request adds (median, tokens).
    fn growth(&self) -> f64 {
        let mut g: Vec<u32> = self.growth.iter().copied().collect();
        if g.is_empty() {
            return 3000.0;
        }
        g.sort_unstable();
        g[g.len() / 2].max(500) as f64
    }

    /// The entries alive at `now` for a request in the view after summary
    /// `base`: the one any lookup can read (tokens), and the one-hour one.
    fn alive(&self, now: i64, base: usize) -> (u64, u64) {
        let live = |e: &Option<Entry>, ms: i64| e.filter(|e| e.base == base && now - e.at < ms).map_or(0, |e| e.tokens);
        let hour = live(&self.hour, Ttl::OneHour.ms());
        let last = live(&self.last, self.ttl_ms());
        (last.max(hour), hour)
    }

    /// The lifetime for a request of about `context` tokens at `now`, in the
    /// view after summary `base`, the context rolling over at `limit`.
    pub fn choose(&self, now: i64, context: u64, base: usize, limit: u64) -> Choice {
        let (any, hour) = self.alive(now, base);
        let n = self.growth();
        let c = (context as f64).max(n);
        let lam = self.pause_rate();
        let runs = (1.0 / (lam + END_RATE)).min((limit.saturating_sub(context) as f64 / n).max(0.0));
        let (a, a1) = (any as f64, hour as f64);
        let cost_5m = READ * a + WRITE_5M * (c - a).max(0.0);
        let cost_1h = READ * a1 + WRITE_1H * (c - a1).max(0.0);
        let gain = runs * (lam * 1.2 * c - 0.75 * n);
        if gain > cost_1h - cost_5m {
            return Choice { ttl: Ttl::OneHour, anchor: None };
        }
        // Five minutes: the last one-hour entry stays warm, while it lives.
        let anchor = self.hour.filter(|e| e.base == base && now - e.at < Ttl::OneHour.ms() && e.messages > 0).map(|e| e.messages - 1);
        Choice { ttl: Ttl::FiveMinutes, anchor }
    }

    /// A request made at `at` with `choice`, its context `tokens` in all
    /// over `messages` request messages after summary `base`, was answered.
    pub fn record(&mut self, at: i64, choice: Choice, tokens: u64, messages: usize, base: usize) {
        if let Some(last) = self.last {
            let from = if self.asked > 0 { self.asked } else { last.at };
            let gap = ((at - from) / 1000).clamp(0, u32::MAX as i64) as u32;
            push(&mut self.gaps, gap, KEPT_GAPS);
            if last.base == base && tokens > last.tokens {
                push(&mut self.growth, (tokens - last.tokens).min(u32::MAX as u64) as u32, KEPT_GROWTH);
            }
        }
        let entry = Entry { tokens, at, messages, base };
        self.last = Some(entry);
        self.cold = false;
        self.asked = at;
        self.last_ttl = choice.ttl;
        match choice.ttl {
            Ttl::OneHour => self.hour = Some(entry),
            // The anchor read (and so refreshed) the one-hour entry.
            _ if choice.anchor.is_some() => {
                if let Some(h) = self.hour.as_mut() {
                    h.at = at;
                }
            }
            _ => {}
        }
    }

    /// The conversation moved to another account, whose cache it doesn't
    /// have.
    pub fn cold(&mut self) {
        self.last = None;
        self.hour = None;
        self.cold = true;
    }

    /// When the last request's entry dies, if it lives (ms since 1970).
    pub fn expires_at(&self) -> Option<i64> {
        self.last.map(|e| e.at + self.ttl_ms())
    }

    /// A keep-alive request (`api::keep_warm`) at `at` read the last
    /// request's entry: it lives on from then (and the one-hour one, which
    /// the anchor reads, if it was there).
    pub fn warm(&mut self, at: i64, anchor: bool) {
        if let Some(e) = self.last.as_mut() {
            e.at = at;
        }
        if anchor && let Some(h) = self.hour.as_mut() {
            h.at = at;
        }
    }
}

fn push(q: &mut VecDeque<u32>, v: u32, max: usize) {
    q.push_back(v);
    while q.len() > max {
        q.pop_front();
    }
}
