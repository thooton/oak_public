//! Which account a conversation's requests go through, for every provider
//! with more than one.
//!
//! A conversation keeps its account (its seat) for as long as it can: the
//! prompt cache lives on the account, so moving a conversation whose cache
//! is warm writes it all again. It moves at a usage limit, or, when its cache
//! has gone cold anyway, when its account runs low and another has much
//! more left. A conversation without a seat takes the account with the most
//! left after what the conversations already on it will use, so parallel
//! sessions start on separate accounts and the accounts fill evenly.

use crate::providers::Kind;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

/// An account a request could go through, as rotation weighs it.
#[derive(Clone, Debug)]
pub struct Candidate {
    /// Its id within its provider.
    pub id: String,
    /// How much it has left: percent of its tightest limit for a
    /// subscription, dollars for credits; equal for every account of a free
    /// provider.
    pub left: f64,
    /// It can make requests now.
    pub usable: bool,
    /// When its tightest limit resets (ms since 1970); `i64::MAX` when it
    /// has none. Between equals, the one that resets first goes first: what
    /// it has left would be lost at the reset.
    pub resets_at: i64,
    /// Another account is used only when none of these can make requests
    /// (logins on this machine, once the vault has accounts).
    pub preferred: bool,
}

/// A seat: the account a conversation is on, and when its cache was last
/// written or read.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Seat {
    account: String,
    used_at: i64,
    /// How long its cache lives after `used_at` (ms).
    ttl_ms: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct Seats {
    /// By provider id, then conversation id.
    by: HashMap<String, HashMap<String, Seat>>,
}

static SEATS: Mutex<Option<Seats>> = Mutex::new(None);

fn path() -> std::path::PathBuf {
    crate::store::dir().join("seats.json")
}

fn with<T>(f: impl FnOnce(&mut Seats) -> T) -> T {
    let mut s = SEATS.lock().unwrap();
    let seats = s.get_or_insert_with(|| if oak_sys::under_test() { Seats::default() } else { crate::store::read_json(&path()).unwrap_or_default() });
    f(seats)
}

fn save(s: &Seats) {
    if !oak_sys::under_test() {
        let _ = crate::store::write_json(&path(), s);
    }
}

/// An account below this much left (percent) moves its conversations, when
/// their cache is cold, to one with `MOVE_GAIN` more.
const LOW: f64 = 15.0;
const MOVE_GAIN: f64 = 20.0;

/// What one conversation on an account is expected to use of it before
/// the next pick (percent), for spreading conversations out.
const LOAD: f64 = 8.0;

/// What an active conversation of the same family (`family`: a swarm's
/// lead and agents, a session and its subagents) on an account weighs
/// against it, on top of `LOAD`. A family's conversations run at the same
/// moments (a swarm's agents wake on one board post), and several sockets
/// opened at once on one Quick account get dropped mid-reply, so they go to
/// separate accounts unless the others have far less left.
const SIBLING: f64 = 50.0;

/// A conversation counts as active on its account for this long after its
/// last request, whatever its cache's lifetime.
const ACTIVE_MS: i64 = 10 * 60 * 1000;

/// The family conversation `conv` belongs to: its id without a `#...` part
/// (a request made on its behalf, such as its summary) or a trailing
/// `-agent<N>` (a subagent's or swarm agent's), so a swarm's lead and its
/// agents share one.
pub fn family(conv: &str) -> &str {
    let conv = conv.split('#').next().unwrap_or(conv);
    match conv.rfind("-agent") {
        Some(i) if i > 0 && conv[i + 6..].chars().all(|c| c.is_ascii_digit()) && conv.len() > i + 6 => &conv[..i],
        _ => conv,
    }
}

/// The account conversation `conv` goes through now: its seat's, or a new
/// one (taken as its seat). None when no account can make requests. `fixed`
/// (rotation off): a conversation with a seat keeps it even when it can't
/// make requests (the request waits for its limit to reset).
pub fn pick(kind: Kind, conv: &str, cands: &[Candidate], now: i64, fixed: bool) -> Option<String> {
    with(|s| {
        let seats = s.by.entry(kind.id().to_string()).or_default();
        let picked = choose(seats, conv, cands, now, fixed)?;
        if !conv.is_empty() && seats.get(conv).is_none_or(|seat| seat.account != picked) {
            // It counts on its account from now: a conversation picking
            // before this one's first reply is back goes elsewhere.
            seats.insert(conv.to_string(), Seat { account: picked.clone(), used_at: now, ttl_ms: 0 });
            save(s);
        }
        Some(picked)
    })
}

fn choose(seats: &HashMap<String, Seat>, conv: &str, cands: &[Candidate], now: i64, fixed: bool) -> Option<String> {
    let seat = seats.get(conv).filter(|_| !conv.is_empty());
    let current = seat.and_then(|seat| cands.iter().find(|c| c.id == seat.account));
    if let (Some(c), Some(seat)) = (current, seat) {
        if fixed {
            return Some(c.id.clone());
        }
        // A preferred account came back while it is on a fallback: it
        // moves, as soon as its cache is cold.
        let warm = now - seat.used_at < seat.ttl_ms;
        if c.usable && (warm || !wants_move(c, cands)) {
            return Some(c.id.clone());
        }
    }
    best(seats, conv, cands, now)
}

/// Whether a cold conversation should leave account `c`: it runs low and
/// another has much more left, or it is a fallback and a preferred account
/// can make requests.
fn wants_move(c: &Candidate, cands: &[Candidate]) -> bool {
    let usable = || cands.iter().filter(|o| o.usable && o.id != c.id);
    (!c.preferred && usable().any(|o| o.preferred)) || (c.left < LOW && usable().any(|o| o.left >= c.left + MOVE_GAIN))
}

/// The account a conversation without a usable seat takes: the most left
/// after the other active conversations' expected use, its own family's
/// weighing far more (`SIBLING`), a preferred one when any can make
/// requests; between equals, the one that resets first.
fn best(seats: &HashMap<String, Seat>, conv: &str, cands: &[Candidate], now: i64) -> Option<String> {
    let preferred = cands.iter().any(|c| c.usable && c.preferred);
    let kin = family(conv);
    // (Other active conversations on account `id`; only its family's, when `kin_only`.)
    let active = |id: &str, kin_only: bool| {
        seats
            .iter()
            .filter(|(k, s)| k.as_str() != conv && s.account == id && now - s.used_at < ACTIVE_MS.max(s.ttl_ms))
            .filter(|(k, _)| !kin_only || family(k) == kin)
            .count() as f64
    };
    let load = |id: &str| active(id, false);
    let siblings = |id: &str| active(id, true);
    let score = |c: &Candidate| c.left - LOAD * load(&c.id) - SIBLING * siblings(&c.id);
    cands
        .iter()
        .filter(|c| c.usable && (c.preferred || !preferred))
        .max_by(|a, b| score(a).total_cmp(&score(b)).then(b.resets_at.cmp(&a.resets_at)))
        .map(|c| c.id.clone())
}

/// Weighs accounts without reserving a seat, e.g. while a handoff is being written.
pub fn preview(kind: Kind, conv: &str, cands: &[Candidate], now: i64) -> Option<String> {
    with(|s| best(s.by.entry(kind.id().to_string()).or_default(), conv, cands, now))
}

/// A request of `conv` went through `account`: its cache there lives
/// `ttl_ms` from now.
pub fn used(kind: Kind, conv: &str, account: &str, ttl_ms: i64, now: i64) {
    if conv.is_empty() {
        return;
    }
    with(|s| {
        let seats = s.by.entry(kind.id().to_string()).or_default();
        let moved = seats.get(conv).is_none_or(|seat| seat.account != account);
        seats.insert(conv.to_string(), Seat { account: account.to_string(), used_at: now, ttl_ms });
        if moved {
            save(s);
        }
    })
}

/// The account `conv` is on, if any.
pub fn seat(kind: Kind, conv: &str) -> Option<String> {
    with(|s| s.by.get(kind.id()).and_then(|m| m.get(conv)).map(|seat| seat.account.clone()))
}

/// The conversations active on each account of `kind`, by account id.
pub fn active(kind: Kind, now: i64) -> HashMap<String, usize> {
    with(|s| {
        let mut out = HashMap::new();
        for seat in s.by.get(kind.id()).into_iter().flat_map(|m| m.values()) {
            if now - seat.used_at < ACTIVE_MS.max(seat.ttl_ms) {
                *out.entry(seat.account.clone()).or_default() += 1;
            }
        }
        out
    })
}

/// How many other conversations of `conv`'s family (`family`) are active on
/// `account`, besides `conv` and requests made on its behalf.
pub fn kin_on(kind: Kind, conv: &str, account: &str, now: i64) -> usize {
    let kin = family(conv);
    with(|s| {
        s.by.get(kind.id()).map_or(0, |m| {
            m.iter()
                .filter(|(k, seat)| {
                    k.split('#').next() != Some(conv)
                        && family(k) == kin
                        && seat.account == account
                        && now - seat.used_at < ACTIVE_MS.max(seat.ttl_ms)
                })
                .count()
        })
    })
}

/// Forgets the seats on an account that was removed.
pub fn forget_account(kind: Kind, account: &str) {
    with(|s| {
        if let Some(m) = s.by.get_mut(kind.id()) {
            m.retain(|_, seat| seat.account != account);
        }
        save(s);
    })
}
