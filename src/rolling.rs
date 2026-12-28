// Smart context: once a conversation passes a trigger size, the older part
// is summarized in the background while the agent keeps working, and requests
// from then on send that summary followed by the newest part of the transcript
// verbatim. Each later summary folds in the previous one, so the model always
// has one running timeline plus a verbatim tail.
//
// Input: the summary request holds only what the summary replaces, as the
// model last saw it (the earlier summary and the messages before the cut,
// `agent::summary_messages`), then the instruction: never the part kept
// verbatim, nor what the transcript holds that requests leave out (tool
// output already cleared, other providers' reasoning, transcript lines,
// what a revert took back). Its system prompt and tools are the chat
// request's, read from the cache; the messages before the cut are read
// from it only where a chat request's entry ending there is still alive.
//
// The transcript on disk is never rewritten; only what is sent changes.

use crate::api::{self, Sse};
use crate::oak::{Event, Request};
use crate::providers::Kind;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// Summarize once the context is bigger than this (tokens).
    pub trigger: u64,
    /// About this much of the newest context stays verbatim (tokens).
    pub keep: u64,
}

pub const DEFAULT: Config = Config { trigger: 120_000, keep: 40_000 };
static CONFIG: Mutex<Config> = Mutex::new(DEFAULT);

pub fn config() -> Config {
    *CONFIG.lock().unwrap()
}

pub fn set_config(c: Config) {
    let trigger = c.trigger.clamp(MIN_TRIGGER, MAX_TRIGGER);
    *CONFIG.lock().unwrap() = Config { trigger, keep: c.keep.clamp(5_000, trigger * 3 / 4) };
}

const MIN_TRIGGER: u64 = 20_000;
const MAX_TRIGGER: u64 = 2_000_000;

/// The highest trigger a model with a `window`-token context allows: 90%
/// of the window (to the 5k below), leaving room for the context to grow
/// while a summary is written. Unknown windows aren't capped. A window too
/// short for the settings' least trigger (a plugin's model, Duck.ai's about
/// 20k) gets 90% of it to the 1k below: a trigger past the window would
/// never fire.
pub fn max_trigger(window: Option<u64>) -> u64 {
    match window {
        None => MAX_TRIGGER,
        Some(w) if w * 9 / 10 < MIN_TRIGGER => (w * 9 / 10 / 1_000 * 1_000).max(1_000),
        Some(w) => (w * 9 / 10 / 5_000 * 5_000).clamp(MIN_TRIGGER, MAX_TRIGGER),
    }
}

/// The least a summary must take out (tokens before its cut) on `model` to
/// be worth making: 10k, or for a basic model (`local::basic`) a quarter of
/// its trigger when that is less, since its turns are few and big next to
/// its window.
pub fn least_for(model: &str) -> u64 {
    if crate::local::basic(model) { (config_for(model).trigger / 4).min(10_000) } else { 10_000 }
}

/// The size of a request of `n` messages, in tokens, when nothing said it:
/// the last measured request on this summary's messages, and an estimate
/// of what came after it (`context` when nothing was measured).
pub fn size_of(messages: &[Value], base: usize, measured: &[Measure], context: u64) -> u64 {
    match measured.iter().filter(|m| m.base == base && m.n <= messages.len()).max_by_key(|m| m.n) {
        Some(m) => m.prompt + estimate(messages[m.n..].iter().map(chars).sum()),
        None => context,
    }
}

/// `c` within the cap: the trigger at most `max`, the keep at most three
/// quarters of the trigger.
pub fn capped(c: Config, max: u64) -> Config {
    let trigger = c.trigger.min(max);
    Config { trigger, keep: c.keep.min(trigger * 3 / 4) }
}

/// Whether smart context applies to conversations `provider` serves: all
/// of them. Quick keeps the conversation on its own thread, so a summary
/// moves it to a fresh one that holds the summary and the part kept
/// (`agent::install_summary`); its trigger is Quick's own count of its
/// thread (`agent::quick_view_size` places the cut).
pub fn applies(provider: crate::api::Provider) -> bool {
    let _ = provider;
    true
}

/// The sizes as they apply to a conversation on `model`: the settings,
/// capped by its context window.
///
/// A model on the user's own server (a short window, and slow to reread)
/// summarizes at the cap, keeping at most a quarter of it verbatim, so a
/// summary leaves room for real work.
///
/// Normal compaction (`normal`) waits for the cap, whatever the sizes set,
/// and keeps only the latest exchange or so. A window not known (yet) has no
/// cap to wait for: the trigger set stands, or it would never compact.
pub fn config_for(model: &str) -> Config {
    let window = crate::api::context_window(model);
    let max = max_trigger(window);
    let c = if normal() { capped(normal_config(window, config()), max) } else { capped(config(), max) };
    if crate::local::basic(model) {
        return Config { trigger: c.trigger, keep: c.keep.min(c.trigger / 4).max(2_000) };
    }
    c
}

/// The sizes for conversation `c`: Oak's own (`crate::overseer`) stays
/// small whatever the settings say.
pub fn config_of(c: &crate::store::Conversation) -> Config {
    if crate::overseer::is(&c.id) {
        return capped(crate::overseer::SIZES, max_trigger(crate::api::context_window(&c.model)));
    }
    config_for(&c.model)
}

/// What normal compaction keeps word for word.
const NORMAL_KEEP: u64 = 20_000;

/// Normal compaction's sizes for a model with a `window`-token context.
fn normal_config(window: Option<u64>, set: Config) -> Config {
    Config { trigger: window.map_or(set.trigger, |w| max_trigger(Some(w))), keep: NORMAL_KEEP }
}

static NORMAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Conversations are compacted the ordinary way: once, when the context is
/// nearly full. Else by the trigger and keep sizes (smart context).
pub fn normal() -> bool {
    NORMAL.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_normal(on: bool) {
    NORMAL.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Who writes a local model's summaries (a setting).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Summarizer {
    /// The model itself, thinking off: free and private; the session waits.
    Local,
    /// DeepSeek through the OpenRouter key.
    DeepSeek,
    /// Particle-1 (free) through the OpenRouter key.
    Particle,
    /// Nemotron 3.5 Super VL (free) through the OpenRouter key.
    Nemotron,
    /// The newest Haiku, through a Claude account.
    Haiku,
}

impl Summarizer {
    pub const ALL: [Summarizer; 5] =
        [Summarizer::Local, Summarizer::DeepSeek, Summarizer::Particle, Summarizer::Nemotron, Summarizer::Haiku];

    /// The settings id and the label shown for it.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Summarizer::Local => ("local", "Local model"),
            Summarizer::DeepSeek => ("deepseek", "DeepSeek"),
            Summarizer::Particle => ("particle", "Particle-1 (free)"),
            Summarizer::Nemotron => ("nemotron", "Nemotron (free)"),
            Summarizer::Haiku => ("haiku", "Haiku"),
        }
    }

    pub fn id(self) -> &'static str {
        self.names().0
    }

    pub fn label(self) -> &'static str {
        self.names().1
    }

    pub fn from_id(id: &str) -> Summarizer {
        Summarizer::ALL.into_iter().find(|s| s.id() == id).unwrap_or(Summarizer::Local)
    }
}

static SUMMARIZER: Mutex<Summarizer> = Mutex::new(Summarizer::Local);

pub fn summarizer() -> Summarizer {
    *SUMMARIZER.lock().unwrap()
}

pub fn set_summarizer(s: Summarizer) {
    *SUMMARIZER.lock().unwrap() = s;
}

/// A local model's summary request as the cloud model picked in Settings
/// takes it (`summarizer`), when it is that and the model can be reached:
/// the provider and model swapped (the local model's reasoning stays out:
/// it is another provider's) and the cloud model's thinking off.
fn cloud_summary(req: &Request) -> Option<Request> {
    if req.provider != Kind::Local {
        return None;
    }
    let (provider, model) = match summarizer() {
        Summarizer::Local => return None,
        Summarizer::DeepSeek => (Kind::OpenRouter, crate::openrouter::on().then(|| crate::openrouter::MODELS[0].id.to_string())?),
        Summarizer::Particle => (Kind::OpenRouter, crate::openrouter::on().then(|| "particle-ai/particle-1:free".to_string())?),
        Summarizer::Nemotron => (Kind::OpenRouter, crate::openrouter::on().then(|| "nvidia/nemotron-3.5-super-vl:free".to_string())?),
        Summarizer::Haiku => (Kind::Claude, crate::agent::title::haiku()?),
    };
    let mut req = req.clone();
    req.provider = provider;
    req.model = model;
    if provider == Kind::OpenRouter {
        req.effort = Some("low".into());
    } else {
        req.effort = None;
        req.thinking = false;
    }
    Some(req)
}

/// A size as typed into the settings: thousands, "120" or "1.5".
pub fn fmt_thousands(n: u64) -> String {
    let k = n as f64 / 1000.0;
    if k.fract() == 0.0 { format!("{k:.0}") } else { format!("{}", (k * 10.0).round() / 10.0) }
}

// ---------------------------------------------------------------- choosing the sizes
//
// What the two sizes do to usage, in units of one fresh input token, at the
// conversation's model's API prices (`Rates`): a cache read costs r of one
// (0.1 on most models, 0.05 on Opus and Sonnet 5.5), a cache write w (1.25
// at the five-minute TTL, 2 at the one-hour one, `cache_ttl`), an output
// token o (5). Usage limits follow cost.
//
// Between summaries every request rereads the whole context from the cache,
// so each costs r of the context. A summary costs its own output, one read
// of the context, and writing the new view (summary plus kept part) to the
// cache again on the next request. With D the growth between two summaries
// and g what a request adds, per token the conversation grows by:
//
//   r · (leftover + D/2) / g  +  ((w + r) · (summary + keep) + r · overhead + o · summary output) / D
//
// The two terms balance at D = sqrt(2 · g · ((w + r) · (summary + keep) +
// r · overhead + o · summary output) / r), which is the best trigger for a
// keep. A smaller keep is always cheaper; too low a trigger costs more than
// as much too high. The sizes below were measured over OAK's conversations.
/// What a request adds to the context on average (tokens; the median is
/// about 1000, big tool results pull the mean up).
const GROWTH: f64 = 1_500.0;
/// A summary, as it sits in the context.
const SUMMARY: f64 = 3_600.0;
/// What writing a summary generates (thinking included).
const SUMMARY_OUT: f64 = 6_000.0;
/// The system prompt and tools.
const OVERHEAD: f64 = 5_000.0;

/// A model's prices relative to a fresh input token: a cache read, a cache
/// write (at the TTL in use) and an output token; and whether summaries clear
/// old tool output, which shrinks what they leave in the context.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    pub read: f64,
    pub write: f64,
    pub out: f64,
    pub clear: bool,
}

/// `model`'s rates, from its API list prices (models without a Claude price,
/// such as OpenRouter's, are priced as the newest Opus).
pub fn rates(model: &str) -> Rates {
    let p = crate::usage::price_of(model, 0);
    let write = if crate::api::cache_1h() { p.w1h } else { p.w5m };
    Rates { read: p.read / p.input, write: write / p.input, out: p.out / p.input, clear: true }
}

/// What a summary costs apart from the rereading it saves (see above).
fn rollover(keep: f64, r: Rates) -> f64 {
    (r.write + r.read) * (SUMMARY + in_context(keep, r.clear)) + r.read * OVERHEAD + r.out * SUMMARY_OUT
}

/// The usage a pair of sizes costs per token of growth, apart from what
/// every pair pays alike (writing the new tokens, the replies).
pub fn cost(c: Config, r: Rates) -> f64 {
    let floor = OVERHEAD + SUMMARY + in_context(c.keep as f64, r.clear);
    let d = c.trigger as f64 - floor;
    if d <= 0.0 {
        return f64::INFINITY;
    }
    r.read * (floor + d / 2.0) / GROWTH + rollover(c.keep as f64, r) / d
}

fn best_trigger_exact(keep: f64, r: Rates) -> f64 {
    OVERHEAD + SUMMARY + in_context(keep, r.clear) + (2.0 * GROWTH * rollover(keep, r) / r.read).sqrt()
}

/// To the nearest 5k.
fn round5k(n: f64) -> u64 {
    ((n / 5_000.0).round() as u64 * 5_000).max(5_000)
}

/// The trigger that costs least with `keep` kept (on Opus 5.5, keep 40k:
/// 120k, 100k: 210k; on models whose cache reads cost 0.1 of input, 100k
/// and 180k).
pub fn best_trigger(keep: u64, r: Rates) -> u64 {
    // Never below the least trigger that allows `keep` (it is at most three
    // quarters of the trigger, `capped`): with clearing, the unconstrained
    // best can be lower, and capping it would change the keep too.
    let least = (keep * 4).div_ceil(3).div_ceil(5_000) * 5_000;
    round5k(best_trigger_exact(keep as f64, r)).max(least).clamp(MIN_TRIGGER, MAX_TRIGGER)
}

/// The keep `trigger` costs least with: the most a summary can leave
/// verbatim for that trigger to still pay off.
pub fn best_keep(trigger: u64, r: Rates) -> u64 {
    let (mut lo, mut hi) = (0.0, trigger as f64);
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if best_trigger_exact(mid, r) < trigger as f64 { lo = mid } else { hi = mid }
    }
    round5k(lo).clamp(5_000, trigger * 3 / 4)
}

/// Which size was changed last; the suggestion is for the other one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Trigger,
    Keep,
}

/// The trigger costs at most 5% more than the best one for the keep.
fn near_best(c: Config, r: Rates) -> bool {
    cost(c, r) <= 1.05 * cost(Config { trigger: best_trigger(c.keep, r), ..c }, r)
}

/// The pair that suits the side `changed`: the other side moved to cost
/// least with it (`c` itself when it already does).
pub fn paired(c: Config, changed: Side, r: Rates) -> Config {
    let keep = Config { keep: best_keep(c.trigger, r), ..c };
    // A trigger too small for any keep is raised instead.
    if changed == Side::Trigger && cost(keep, r).is_finite() && (keep != c || near_best(c, r)) {
        return keep;
    }
    Config { trigger: best_trigger(c.keep, r), ..c }
}

/// When the sizes don't suit each other (the trigger costs over 5% more
/// than the best one for the keep), the pair to suggest instead: the
/// side that wasn't `changed` moved to suit the one that was.
pub fn suggestion(c: Config, changed: Side, r: Rates) -> Option<Config> {
    if near_best(c, r) { None } else { Some(paired(c, changed, r)) }
}

/// A prompt size the API reported: the request sent messages `..n` of the
/// transcript on top of the summary that ended at `base`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Measure {
    pub base: usize,
    pub n: usize,
    pub prompt: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Summary {
    /// Transcript messages before this index are replaced by the summary.
    pub cut: usize,
    pub text: String,
    pub made_at: i64,
    /// Old tool output in messages `cut..clear` is cleared (see `view`).
    pub clear: usize,
}

/// A conversation's smart-context state, saved with it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Turned off for this conversation: no new summaries. The summary in
    /// use stays in use: only a summary changes what was sent
    /// (`crate::prefix`), so turning it off or on changes nothing sent.
    pub off: bool,
    pub summary: Option<Summary>,
    /// Prompt sizes measured on the current summary (cleared when it changes).
    pub measured: Vec<Measure>,
    /// The context after the latest reply (its prompt plus the reply), in tokens.
    pub context: u64,
    pub compressions: u32,
    /// Tokens taken out of the context by all compressions, estimated.
    pub saved: u64,
    /// What the latest summary request cost.
    pub last_cost: Option<Cost>,
    /// Why the latest summary failed, if it did (cleared by the next one that works).
    pub last_error: Option<String>,
    /// Old tool output an older Oak cleared while the cache was cold, between
    /// summaries (`Clearing`): kept as it was sent until the next summary.
    pub cold: Clearing,
    /// On Quick: its count of a fresh thread a summary opened, once it read
    /// the conversation back, per token of Oak's copy it was sent
    /// (`agent::note_quick_start`), which sizes the next summary's kept part
    /// (`agent::quick_keep`); and that count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_ratio: Option<f64>,
    #[serde(skip_serializing_if = "is_zero")]
    pub quick_start: u64,
    /// On Quick: the thread Quick compacted whose next message is still to
    /// open with Oak's briefing again (`quick::rebrief`), kept so a restart
    /// in between doesn't lose it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_rebrief: Option<String>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Tool output an older Oak cleared at a moment the prompt cache was cold
/// (it expired, or the conversation moved to another account or model).
/// Oak no longer does (only a summary changes what was sent), but a state
/// saved with one sends it as it did. For the view after the summary ending
/// at `base` only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clearing {
    pub base: usize,
    /// Old tool output in messages `base..to` is cleared, as a summary
    /// clears it.
    pub to: usize,
    /// A READ's output in messages `base..sup` is cleared when the same
    /// READ (same file and lines) came again later, before `sup`.
    pub sup: usize,
}

impl State {
    /// The summary requests use, smart context on or off.
    pub fn active(&self) -> Option<&Summary> {
        self.summary.as_ref()
    }

    pub fn base(&self) -> usize {
        self.active().map_or(0, |s| s.cut)
    }

    /// The cold-moment clearing in force: the one made on the view in use.
    pub fn cold_clearing(&self) -> Option<&Clearing> {
        Some(&self.cold).filter(|c| c.base == self.base() && (c.to > c.base || c.sup > c.base))
    }

    /// Messages before this index have their old tool output cleared (by the
    /// summary in use or at a cold moment).
    pub fn cleared_to(&self) -> usize {
        let by_summary = self.active().map_or(0, |s| s.clear);
        by_summary.max(self.cold_clearing().map_or(0, |c| c.to))
    }

    /// Where old tool output in `messages` stops being cleared, as the
    /// transcript shows it: the first message whose tool calls' results
    /// requests still send (the calls are shown with their results), when
    /// old output before it is cleared. READs superseded later are cleared
    /// past it too (`Clearing::sup`).
    pub fn cleared_until(&self, messages: &[Value]) -> Option<usize> {
        let Bounds { cut, to, .. } = bounds(messages, self.active(), self.cold_clearing());
        if to <= cut {
            return None;
        }
        // Results at `to` answer the calls just before it, which aren't cleared.
        let answers = |k: usize| messages[k]["role"] == "user" && has_tool_result(&messages[k]);
        Some(if to < messages.len() && to > cut && answers(to) && messages[to - 1]["role"] == "assistant" { to - 1 } else { to })
    }

    /// `messages` (the transcript) as requests send them (`view`).
    pub fn view(&self, messages: &[Value]) -> Vec<Value> {
        view_with(messages, self.active(), self.cold_clearing())
    }

    /// The tool calls whose output requests send as `CLEARED`.
    pub fn cleared_calls<'a>(&self, messages: &'a [Value]) -> Ids<'a> {
        cleared_set(messages, self.active(), self.cold_clearing())
    }

    /// Clears old tool output in `messages` as an older Oak did at a cold
    /// moment (all but the newest `recent()` tokens', and READ output a later
    /// identical READ superseded), for tests of a state saved with that.
    /// Returns whether anything more is cleared than was.
    #[cfg(test)]
    pub fn clear_cold(&mut self, messages: &[Value]) -> bool {
        let (base, n) = (self.base(), messages.len());
        if n < base + 3 {
            return false;
        }
        let now = cleared_set(messages, self.active(), self.cold_clearing()).len();
        let mut back = 0;
        let mut to = base;
        for k in (base..n).rev() {
            back += chars(&messages[k]);
            if estimate(back) >= recent() {
                to = k;
                break;
            }
        }
        let old = self.cold_clearing().copied().unwrap_or(Clearing { base, to: base, sup: base });
        let next = Clearing { base, to: old.to.max(to), sup: old.sup.max(n) };
        if cleared_set(messages, self.active(), Some(&next)).len() <= now {
            return false;
        }
        self.cold = next;
        // The sizes measured were of the view before.
        self.measured.clear();
        true
    }

    pub fn record(&mut self, m: Measure, output: u64) {
        self.context = m.prompt + output;
        if m.base != self.base() {
            return; // measured on a summary that has since been replaced
        }
        self.measured.retain(|x| x.n != m.n);
        self.measured.push(m);
    }

    /// Installs a new summary; the measurements were for the old view.
    pub fn apply(&mut self, summary: Summary, saved: u64, cost: Cost) {
        self.summary = Some(summary);
        self.last_cost = Some(cost);
        self.last_error = None;
        self.measured.clear();
        self.compressions += 1;
        self.saved += saved;
        // Until the next request measures it.
        self.context = self.context.saturating_sub(saved);
    }
}

// ---------------------------------------------------------------- the view

const SUMMARY_OPEN: &str = "[Summary of the earlier part of this conversation]";
const SUMMARY_CLOSE: &str = "[End of summary]";
const ACK: &str = "Understood. I have the earlier context from the summary and will continue from where we left off.";

fn summary_message(text: &str) -> Value {
    let text = format!(
        "{SUMMARY_OPEN}\n{text}\n{SUMMARY_CLOSE}\n\nThe earlier messages of this conversation were condensed into the summary above to save context; \
         everything after it is verbatim. Continue from where we left off."
    );
    json!({"role": "user", "content": [{"type": "text", "text": text}]})
}

// ---------------------------------------------------------------- clearing old tool output
//
// Tool output is most of a conversation (about 65% of OAK's, mostly files
// read and command output) and the least needed once it is old: the model's
// reasoning and its calls stay, so it knows what it saw and can look again.
// So when a summary is made, tool results in the verbatim part are cleared
// too, all but those in its newest `recent()` tokens. Only then: a summary is
// the one moment what was sent may change (`crate::prefix`). (An older Oak
// cleared them, with READ output a later identical READ superseded, at
// cold-cache moments as well: `Clearing`, still sent as it was.)
//
// The default was checked by replaying OAK's conversations (Nov 2026, 200k/125k,
// clearing at cold moments): 10k saves 1.7% but leaves 2 points fewer of the
// addresses the model went back to still in view; 40k costs 4.4% more for
// no gain in that measure; 20k is the knee.

/// Tool output in about this many of the newest tokens is never cleared,
/// by default (Settings → Tool output kept changes it: `set_recent`).
pub const DEFAULT_RECENT: u64 = 20_000;
/// The most the setting takes (tokens).
pub const MAX_RECENT: u64 = 1_000_000;
static RECENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(DEFAULT_RECENT);

/// Tool output in about this many of the newest tokens is never cleared
/// (when a summary is made; one already made keeps what it cleared).
pub fn recent() -> u64 {
    RECENT.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_recent(n: u64) {
    RECENT.store(n.min(MAX_RECENT), std::sync::atomic::Ordering::Relaxed);
}

/// A Quick conversation's compaction trigger (tokens of Quick's own count of
/// its thread): past it Oak has Quick compact the thread, as its app's
/// /compact does (`quick::compact`). The Compaction box sets it.
static QUICK_TRIGGER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(DEFAULT.trigger);

pub fn quick_trigger() -> u64 {
    QUICK_TRIGGER.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_quick_trigger(n: u64) {
    QUICK_TRIGGER.store(n.clamp(MIN_TRIGGER, MAX_TRIGGER), std::sync::atomic::Ordering::Relaxed);
}

/// The compaction trigger on Quick model `model`: the setting, within 90%
/// of its window (`max_trigger`).
pub fn quick_trigger_for(model: &str) -> u64 {
    quick_trigger().min(max_trigger(crate::api::context_window(model)))
}
/// The share of a stretch of conversation left once its tool output is
/// cleared (measured over OAK's own conversations).
const LEFT: f64 = 0.35;
/// Results this short stay (characters): they cost little and say a lot
/// ("exit code 1").
const SMALL: usize = 600;
pub const CLEARED: &str = "[Old tool output, cleared to save context. Run the tool again if you need it.]";
/// Tools whose output running them again wouldn't bring back: the user's
/// answers, other agents' messages, a task's output already read, a kit's
/// instructions (LOAD's result: the kit joins the system prompt only once a
/// summary covers its LOAD, `crate::prefix`).
const KEPT_TOOLS: &[&str] = &["LOAD", "ASK", "AGENT_NEW", "AGENT_SEND", "AGENT_WAIT", "TASK_WAIT", "TASK_CONTINUE", "TASK_GET_NEW_OUTPUT"];


/// Which tool each call id in `messages` went to.
fn tool_names(messages: &[Value]) -> Names<'_> {
    let mut names = Names::default();
    for b in messages.iter().filter_map(|m| m["content"].as_array()).flatten() {
        if b["type"] == "tool_call"
            && let (Some(id), Some(name)) = (b["id"].as_str(), b["name"].as_str())
        {
            // A family's call (`TASK` with an action) as its action's tool.
            names.insert(id, crate::tools::canonical_name(name, &b["input"]));
        }
    }
    names
}

/// Whether tool result `b`, of `chars` characters, would be cleared.
fn clearable(b: &Value, chars: usize, names: &Names) -> bool {
    b["type"] == "tool_result"
        && chars > SMALL
        && !b["call_id"].as_str().and_then(|id| names.get(id)).is_some_and(|n| KEPT_TOOLS.contains(n))
}

/// The characters of message `m` (`chars`), and the characters clearing
/// takes out of it, in one pass over its blocks.
fn chars_and_cleared(m: &Value, names: &Names) -> (usize, usize) {
    let (mut all, mut gone) = (0, 0);
    for b in m["content"].as_array().into_iter().flatten() {
        let n = block_chars(b);
        all += n;
        if clearable(b, n, names) {
            gone += n - CLEARED.len();
        }
    }
    (all, gone)
}

/// The summary `view` sends, if it covers any of `messages`.
fn in_use<'a>(messages: &[Value], summary: Option<&'a Summary>) -> Option<&'a Summary> {
    summary.filter(|s| s.cut > 0 && s.cut < messages.len())
}

/// The tool calls whose output the model sees as `CLEARED` (see `view`).
#[cfg(test)]
pub fn cleared_calls<'a>(messages: &'a [Value], summary: Option<&Summary>) -> Ids<'a> {
    cleared_set(messages, summary, None)
}

/// Tool call ids, borrowed from the transcript (hashed quickly: the
/// transcript works out which are cleared every frame).
pub type Ids<'a> = std::collections::HashSet<&'a str, crate::QuickState>;

/// Each tool call's tool, by call id (`tool_names`).
type Names<'a> = HashMap<&'a str, &'a str, crate::QuickState>;

/// What a READ call reads (its file, lines and all), the same for calls
/// that read the same thing.
fn read_key(input: &Value) -> String {
    let path = input["path"].as_str().unwrap_or("").replace('\\', "/").to_lowercase();
    format!("{path}|{}|{}", input["offset"], input["limit"])
}

/// Where the view clears old tool output (`cleared_set`), in messages of
/// the transcript it is for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    /// Where the verbatim part starts (0 without a summary in use).
    cut: usize,
    /// Old output in messages `cut..to` is cleared.
    to: usize,
    /// READs a later identical one superseded in `cut..sup` are cleared.
    sup: usize,
}

/// `Bounds` of `messages` with `summary` and `cold` (as `State` keeps
/// them, perhaps from before a revert made the transcript shorter).
fn bounds(messages: &[Value], summary: Option<&Summary>, cold: Option<&Clearing>) -> Bounds {
    let n = messages.len();
    let s = in_use(messages, summary);
    let cut = s.map_or(0, |s| s.cut);
    let cold = cold.filter(|c| c.base == cut);
    let to = s.map_or(cut, |s| s.clear).max(cold.map_or(0, |c| c.to)).min(n).max(cut);
    let sup = cold.map_or(cut, |c| c.sup.min(n).max(cut));
    Bounds { cut, to, sup }
}

/// The tool calls whose output the view clears: old output in the part a
/// summary or a cold moment cleared (`Summary::clear`, `Clearing::to`), and
/// READs a later identical READ superseded (`Clearing::sup`).
/// Borrowed from `messages`, in one pass over them: the transcript takes it
/// every frame.
fn cleared_set<'a>(messages: &'a [Value], summary: Option<&Summary>, cold: Option<&Clearing>) -> Ids<'a> {
    let Bounds { cut, to, sup } = bounds(messages, summary, cold);
    // Nothing cleared: no calls to name.
    if to == cut && sup == cut {
        return Default::default();
    }
    // Every call's tool from the cut on (`tool_names`), the READs up to
    // `sup` with what each reads, and the results up to `to` or `sup` big
    // enough to clear (with the message each is in).
    let mut names = Names::default();
    let mut reads: Vec<(&str, String)> = vec![];
    let mut big: Vec<(usize, &str)> = vec![];
    for (k, m) in messages.iter().enumerate().skip(cut) {
        for b in m["content"].as_array().into_iter().flatten() {
            match b["type"].as_str() {
                Some("tool_call") => {
                    let id = b["id"].as_str();
                    if let (Some(id), Some(name)) = (id, b["name"].as_str()) {
                        names.insert(id, crate::tools::canonical_name(name, &b["input"]));
                    }
                    if k < sup && b["name"] == "READ"
                        && let Some(id) = id
                    {
                        reads.push((id, read_key(&b["input"])));
                    }
                }
                Some("tool_result") if k < to.max(sup) && block_chars(b) > SMALL => big.extend(b["call_id"].as_str().map(|id| (k, id))),
                _ => {}
            }
        }
    }
    let kept = |id: &str| names.get(id).is_some_and(|n| KEPT_TOOLS.contains(n));
    let mut set: Ids = big.iter().filter(|(k, id)| *k < to && !kept(id)).map(|(_, id)| *id).collect();
    // The READs a later one reading the same thing superseded.
    let mut seen = std::collections::HashSet::new();
    let old: Ids = reads.into_iter().rev().filter_map(|(id, key)| (!seen.insert(key)).then_some(id)).collect();
    if !old.is_empty() {
        set.extend(big.iter().filter(|(k, id)| *k < sup && !kept(id) && old.contains(id)).map(|(_, id)| *id));
    }
    set
}

/// What `keep` tokens of conversation take in the context once the summary
/// that keeps them has cleared their old tool output.
fn in_context(keep: f64, clear: bool) -> f64 {
    let recent = recent() as f64;
    if clear && keep > recent { recent + (keep - recent) * LEFT } else { keep }
}

/// The messages to send: the summary, then the transcript from the cut on
/// (old tool output cleared). A cut at a user message gets an
/// acknowledgement in between so the roles still alternate; a cut at an
/// assistant message follows the summary directly (the tool results before
/// it answered calls that were summarized).
#[cfg(test)]
pub fn view(messages: &[Value], summary: Option<&Summary>) -> Vec<Value> {
    view_with(messages, summary, None)
}

/// Whether `m` has Oak's own keys to drop or a BASH call to rename.
fn needs_cleaning(m: &Value) -> bool {
    m.as_object().is_some_and(|o| {
        o.keys().any(|k| k.starts_with("_oak_")) || o.get("content").and_then(Value::as_array).is_some_and(|a| blocks_need_cleaning(a))
    })
}

/// Whether any block of `blocks` (or inside a result's content) does.
fn blocks_need_cleaning(blocks: &[Value]) -> bool {
    blocks.iter().any(|b| {
        b.as_object().is_some_and(|o| {
            o.keys().any(|k| k.starts_with("_oak_"))
                || (o.get("type").is_some_and(|t| t == "tool_call") && o.get("name").is_some_and(|n| n == "BASH"))
                || o.get("content").and_then(Value::as_array).is_some_and(|a| blocks_need_cleaning(a))
        })
    })
}

/// A message copied as sent: Oak's own keys left out (`oak::clean`), its
/// blocks by `sent_block`; copied as it is when it has neither.
fn sent_message(m: &Value) -> Value {
    if !needs_cleaning(m) {
        return m.clone();
    }
    let Some(o) = m.as_object() else { return m.clone() };
    let mut out = serde_json::Map::new();
    for (k, v) in o {
        if k.starts_with("_oak_") {
            continue;
        }
        let v = match (k.as_str(), v) {
            ("content", Value::Array(a)) => Value::Array(a.iter().map(|b| sent_block(b, true)).collect()),
            _ => v.clone(),
        };
        out.insert(k.clone(), v);
    }
    Value::Object(out)
}

/// A block copied as sent: Oak's own keys left out (inside tool results
/// too), and with `top` (a message's own block) a BASH call as EXECUTE.
fn sent_block(b: &Value, top: bool) -> Value {
    let Some(o) = b.as_object() else { return b.clone() };
    let mut out = serde_json::Map::new();
    for (k, v) in o {
        if k.starts_with("_oak_") {
            continue;
        }
        let v = match (k.as_str(), v) {
            ("content", Value::Array(a)) => Value::Array(a.iter().map(|b| sent_block(b, false)).collect()),
            _ => v.clone(),
        };
        out.insert(k.clone(), v);
    }
    if top {
        rename_bash(&mut out);
    }
    Value::Object(out)
}

/// Calls from before the BASH rename go as EXECUTE (`strip_oak`).
fn rename_bash(o: &mut serde_json::Map<String, Value>) {
    if o.get("type").is_some_and(|t| t == "tool_call") && o.get("name").is_some_and(|n| n == "BASH") {
        o.insert("name".into(), json!("EXECUTE"));
    }
}

/// `view`, with what a cold moment cleared (`Clearing`) cleared too.
pub fn view_with(messages: &[Value], summary: Option<&Summary>, cold: Option<&Clearing>) -> Vec<Value> {
    let cleared = cleared_set(messages, summary, cold);
    // A copy of each message as sent, with its cleared tool output as
    // `CLEARED` (never copied first: in a long conversation that is most of it).
    let copy = |m: &Value| -> Value {
        let Some(blocks) = m["content"].as_array().filter(|_| !cleared.is_empty()) else { return sent_message(m) };
        let is_cleared = |b: &Value| b["type"] == "tool_result" && b["call_id"].as_str().is_some_and(|id| cleared.contains(id));
        if !blocks.iter().any(is_cleared) {
            return sent_message(m);
        }
        // `o` without its content or Oak's keys, which `content` then is.
        let with = |o: &Value, content: Value| {
            let mut out = serde_json::Map::new();
            for (k, v) in o.as_object().into_iter().flatten() {
                if k != "content" && !k.starts_with("_oak_") {
                    out.insert(k.clone(), v.clone());
                }
            }
            out.insert("content".into(), content);
            Value::Object(out)
        };
        let content = blocks.iter().map(|b| if is_cleared(b) { with(b, json!(CLEARED)) } else { sent_block(b, true) }).collect();
        with(m, Value::Array(content))
    };
    match in_use(messages, summary) {
        None => messages.iter().map(copy).collect(),
        Some(s) => {
            let mut v = vec![summary_message(&s.text)];
            if messages[s.cut]["role"] == "user" {
                v.push(json!({"role": "assistant", "content": [{"type": "text", "text": ACK}]}));
            }
            let at = v.len();
            v.extend(messages[s.cut..].iter().map(copy));
            detach_results(&mut v[at]);
            if let Some(blocks) = v[at]["content"].as_array_mut() {
                for o in blocks.iter_mut().filter_map(Value::as_object_mut) {
                    rename_bash(o);
                }
            }
            v
        }
    }
}

/// Says before a tool result whose call a summary took in (`detach_results`).
const DETACHED: &str = "(The result of a call made before the summary above:)";

/// A cut at a tool result (`plan_within`) leaves results whose calls are in
/// the summary: in the first kept message `m` they go as text, so every
/// provider takes the request (a result must answer a call just before it).
pub fn detach_results(m: &mut Value) {
    let Some(blocks) = m["content"].as_array().filter(|b| b.iter().any(|b| b["type"] == "tool_result")) else { return };
    let mut out = vec![];
    for b in blocks {
        if b["type"] != "tool_result" {
            out.push(b.clone());
            continue;
        }
        out.push(json!({"type": "text", "text": DETACHED}));
        match &b["content"] {
            Value::Array(a) => out.extend(a.iter().cloned()),
            Value::String(s) if !s.trim().is_empty() => out.push(json!({"type": "text", "text": s})),
            Value::Null | Value::String(_) => {}
            other => out.push(json!({"type": "text", "text": other.to_string()})),
        }
    }
    m["content"] = Value::Array(out);
}

/// The placeholder result a summary request gives a call whose result the
/// part kept verbatim holds (a cut at a tool result: `answer_kept_calls`).
const KEPT_RESULT: &str = "(Its result comes after this part of the conversation, kept verbatim.)";

/// A summary's part ending with calls whose results are past the cut (it
/// cut at a tool result) gets each a placeholder result, so the request is
/// valid on every provider.
pub fn answer_kept_calls(view: &mut Vec<Value>) {
    let Some(last) = view.last().filter(|m| m["role"] == "assistant") else { return };
    let ids: Vec<Value> = last["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_call").map(|b| b["id"].clone()).collect();
    if ids.is_empty() {
        return;
    }
    let results: Vec<Value> = ids.iter().map(|id| crate::oak::tool_result(id, json!(KEPT_RESULT), false)).collect();
    view.push(json!({"role": "user", "content": results}));
}

/// Takes OAK's own keys out of `v` (`oak::clean`: say, how long a thinking
/// block took). BASH calls from before the tool was renamed go as EXECUTE,
/// the tool there is now. (The reference the view is tested against.)
#[cfg(test)]
fn strip_oak(v: Vec<Value>) -> Vec<Value> {
    let mut v = crate::oak::clean(v);
    for o in v.iter_mut().flat_map(|m| m["content"].as_array_mut().into_iter().flatten()).filter_map(Value::as_object_mut) {
        if o.get("type").is_some_and(|t| t == "tool_call") && o.get("name").is_some_and(|n| n == "BASH") {
            o.insert("name".into(), json!("EXECUTE"));
        }
    }
    v
}

// ---------------------------------------------------------------- the cut

fn has_tool_result(m: &Value) -> bool {
    m["content"].as_array().is_some_and(|c| c.iter().any(|b| b["type"] == "tool_result"))
}

/// What an image costs, in the characters `chars` counts: images of the
/// size OAK sends come to about 1600 tokens.
const IMAGE_CHARS: usize = 5600;

/// The bytes `serde_json::to_string` writes for `v` (a call's input or a
/// result's content is counted this way), without building the string.
fn json_len(v: &Value) -> usize {
    match v {
        Value::Null => 4,
        Value::Bool(b) => if *b { 4 } else { 5 },
        Value::Number(n) => {
            struct Count(usize);
            impl std::fmt::Write for Count {
                fn write_str(&mut self, s: &str) -> std::fmt::Result {
                    self.0 += s.len();
                    Ok(())
                }
            }
            let mut c = Count(0);
            let _ = std::fmt::Write::write_fmt(&mut c, format_args!("{n}"));
            c.0
        }
        Value::String(s) => string_len(s),
        Value::Array(a) => 2 + a.len().saturating_sub(1) + a.iter().map(json_len).sum::<usize>(),
        Value::Object(o) => 2 + o.len().saturating_sub(1) + o.iter().map(|(k, v)| string_len(k) + 1 + json_len(v)).sum::<usize>(),
    }
}

/// The bytes `serde_json` writes for `s` as a JSON string (quotes included).
fn string_len(s: &str) -> usize {
    2 + s
        .bytes()
        .map(|b| match b {
            b'"' | b'\\' | 0x08 | 0x09 | 0x0a | 0x0c | 0x0d => 2,
            0x00..=0x1f => 6,
            _ => 1,
        })
        .sum::<usize>()
}

fn block_chars(b: &Value) -> usize {
    20 + match b["type"].as_str().unwrap_or("") {
        "text" => b["text"].as_str().map_or(0, str::len),
        "reasoning" => b["text"].as_str().map_or(0, str::len),
        "tool_call" => json_len(&b["input"]),
        "image" => IMAGE_CHARS,
        // A text document is its text; a PDF, very roughly, a third of its
        // base64 (pages are read as text and as pictures).
        "document" => match b["media_type"].as_str() {
            Some("text/plain") => b["data"].as_str().map_or(0, str::len),
            _ => b["data"].as_str().map_or(0, |d| d.len() / 3),
        },
        "tool_result" => match &b["content"] {
            Value::String(s) => s.len(),
            Value::Array(blocks) => blocks.iter().map(block_chars).sum(),
            other => json_len(other),
        },
        _ => 0,
    }
}

/// Characters of a message that become tokens (signatures don't, and an
/// image's base64 data isn't counted as text).
pub fn chars(m: &Value) -> usize {
    m["content"].as_array().into_iter().flatten().map(block_chars).sum()
}

pub fn estimate(chars: usize) -> u64 {
    (chars as f64 / 3.5) as u64
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Where the verbatim part will start.
    pub cut: usize,
    /// Tokens of the request before the cut (system, tools and old summary included).
    pub before: u64,
    /// Old tool output in messages `cut..clear` is cleared.
    pub clear: usize,
    /// Tokens that clearing takes out of the part kept, beyond what was cleared already.
    pub cleared: u64,
}

/// Picks where to cut `messages` (the transcript a request of `total` prompt
/// tokens sent, on top of the summary ending at `base`) so that about `keep`
/// tokens stay verbatim. Sizes come from the API's own counts where a
/// request ended at the boundary, and from character counts otherwise.
///
/// A boundary is a user message that isn't tool results (a new turn) or an
/// assistant message (whose tool calls and their results then stay together
/// in the kept part); the latter is the only kind inside a long tool loop.
///
/// `keep` counts the conversation as it was, before any clearing: messages
/// `base..cleared` had their old tool output cleared by the summary at `base`.
/// With `clear`, the new one clears tool output older than the newest
/// `recent()` tokens.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn plan(messages: &[Value], base: usize, cleared: usize, total: u64, measured: &[Measure], keep: u64, least: u64, clear: bool) -> Option<Plan> {
    plan_within(messages, base, cleared, total, measured, keep, least, clear, u64::MAX)
}

/// The most a summary request on `model` holds before its cut (system,
/// tools, the summary in use and the messages it replaces): three quarters
/// of its window, the rest left for the instruction and the summary it
/// writes. Unknown windows aren't capped.
pub fn summary_cap(model: &str) -> u64 {
    crate::api::context_window(model).map_or(u64::MAX, |w| w * 3 / 4)
}

/// `plan`, with the part before the cut at most `cap` tokens
/// (`summary_cap`): a conversation bigger than the model's window (one
/// another model with a bigger window, or Quick, which has no summaries,
/// worked on) is summarized as much as one request can take, at the latest
/// boundary that fits, and the next summary takes on from there.
#[allow(clippy::too_many_arguments)]
pub fn plan_within(messages: &[Value], base: usize, cleared: usize, total: u64, measured: &[Measure], keep: u64, least: u64, clear: bool, cap: u64) -> Option<Plan> {
    let n = messages.len();
    if n < base + 3 {
        return None;
    }
    let at = |k: usize| measured.iter().find(|m| m.base == base && m.n == k).map(|m| m.prompt);
    // Each message as `total` counted it (with what the last summary cleared
    // taken out), and what clearing would take out of it now.
    let names = tool_names(&messages[base..]);
    let (mut removed, mut sent) = (vec![0usize; n], vec![0usize; n]);
    for k in 0..n {
        let (all, gone) = chars_and_cleared(&messages[k], &names);
        removed[k] = gone;
        sent[k] = all - if k < cleared { gone } else { 0 };
    }
    let all: usize = sent[base..].iter().sum::<usize>().max(1);
    // The same tails as the conversation was, before clearing, and what
    // clearing would take out of each now.
    let (mut tail_chars, mut back, mut more) = (0, 0, 0);
    let (mut tails, mut full, mut gone) = (vec![0u64; n], vec![0u64; n], vec![0u64; n]);
    for k in (base + 1..n).rev() {
        tail_chars += sent[k];
        if k < cleared { back += removed[k] } else { more += removed[k] }
        let measured_before = match messages[k]["role"].as_str() {
            Some("assistant") => at(k),
            _ => at(k + 1).map(|p| p.saturating_sub(estimate(sent[k]))),
        };
        tails[k] = match measured_before {
            Some(before) if before <= total => total - before,
            _ => (total as f64 * tail_chars as f64 / all as f64) as u64,
        };
        full[k] = tails[k] + estimate(back);
        gone[k] = estimate(more);
    }
    // Any message is a boundary, tool results too (their calls go in the
    // summary, and the view sends the results as text: `detach_results`),
    // so one huge call or result right after the last cut never leaves no
    // cut that keeps enough.
    let candidates: Vec<usize> = (base + 1..n).rev().filter(|&k| full[k] >= keep).collect();
    // The start of a turn reads best, if one keeps no more than half again as much.
    let turn = |k: usize| messages[k]["role"] == "user" && !has_tool_result(&messages[k]);
    let cut = candidates.iter().copied().find(|&k| turn(k) && full[k] <= keep * 3 / 2).or(candidates.first().copied())?;
    // Too much before it for one summary request: the latest boundary
    // before it that fits.
    let cut = if total - tails[cut] > cap {
        (base + 1..cut).rev().find(|&k| total - tails[k] <= cap)?
    } else {
        cut
    };
    let before = total - tails[cut];
    // Tool output in the newest `recent()` tokens stays.
    let clear = if clear { (cut..n).rev().find(|&k| full[k] >= recent()).unwrap_or(cut) } else { cut };
    let cleared = if clear > cut { gone[cut].saturating_sub(gone[clear]) } else { 0 };
    // Not worth a summary for less than `least` (`least_for`).
    (before >= least).then_some(Plan { cut, before, clear, cleared })
}

// ---------------------------------------------------------------- the summary request

const RULES: &str = "\
RULES:
- Structure it as a TIMELINE: numbered steps showing what happened, in order
- Keep ALL file paths and function, type and variable names exactly as written
- Keep ALL technical decisions and why they were made
- Keep ALL code changes: which file, what changed, what the new code does
- Keep ALL errors hit and how they were resolved
- Keep ALL user requests and instructions: what they asked for, their constraints, what to do or NOT do
- Keep the user's preferences and recurring patterns (\"always use X\", \"never do Y\")
- Include short key code snippets where they are central
- No commentary; be as dense as possible, every sentence should carry information

FORMAT:
## Active Goal
- What the user is currently asking for, and the constraints they gave (a goal set with the goal tool: just name it, it is kept as written)
## Previous Goals
- Earlier goals, finished or set aside (brief)
## Timeline
1. ...
## Current State
- What is done, what is in progress, what is next
## Key Details
- Paths, settings and decisions that must not be forgotten";

/// Strengthened compaction rules (`tools::LEAN`), where there is no
/// NOTE tool and the summary carries all durable session state across cuts.
const LEAN_RULES: &str = "\
RULES:
- This summary is the ONLY durable record of earlier work (there is no separate notes tool), so preserve every concrete fact needed to continue without re-reading or repeating work
- Structure it as a TIMELINE: numbered steps showing what happened, in order
- Keep ALL exact file paths, line ranges where relevant, symbol names (functions, types, variables, flags), and exact working commands (build, test, run, env vars)
- Keep ALL technical decisions, their rationale, AND rejected approaches or dead ends (and why they failed) so they are not tried again
- Keep ALL code changes: which file, what changed, what the new code does, and whether it is committed or still uncommitted
- Keep ALL verification results: which checks/tests ran, what passed, what failed, exact error messages, and how errors were resolved
- Keep ALL user requests, constraints, preferences (\"always use X\", \"never do Y\"), and unresolved questions
- Summarize ALL user messages from this context window (if any) — every request, correction, clarification, pivot, or feedback the user typed — merging them chronologically with any user-message summaries from an earlier summary
- Keep ANY running or relevant background tasks (task ID, command, log file path) and loaded kits
- Include short key code snippets or schemas where they are central
- No commentary or filler; be as dense and concrete as possible

FORMAT:
## Active Goal
- What the user is currently asking for and every constraint they gave (a goal set with /goal is kept verbatim in Session memory, so just name it and note progress)
## Previous Goals
- Earlier goals, finished or set aside (brief)
## Timeline
1. ... (include concise summaries of all user messages from this window in order, merged with earlier user-message summaries)
## Current State
- What is done, what is verified vs unverified, what is in progress (including active background tasks and modified files), and the exact next steps
## Key Details
- Exact paths, working commands, decisions + rationale, rejected dead ends, user preferences, and pitfalls that must not be forgotten";

/// The summary instruction. Phrased as the user's own housekeeping request
/// (as the plugin found, a "you are a context compressor" framing gets
/// refused by some models). The request holds only the part it replaces,
/// so everything above it is summarized.
#[cfg(test)]
pub fn prompt() -> String {
    prompt_for("")
}

/// `prompt` for a conversation on `model`: a model on the user's own
/// server has no notes or heartbeats, and a short context, so its summary
/// is kept short.
/// Whether `text` is this file's summary instruction (the block appended to
/// a request to ask for a rolling summary). A summary is a step of the turn
/// it belongs to, not a user prompt.
pub fn is_housekeeping(text: &str) -> bool {
    text.starts_with("This is a housekeeping request from me, not part of the work:")
}

/// Whether `text` is the opening of a smart-context summary message
/// (`summary_message`), which stands in for older messages and is not a
/// prompt the user typed.
pub fn is_summary(text: &str) -> bool {
    text.starts_with(SUMMARY_OPEN)
}

pub fn prompt_for(model: &str) -> String {
    let local = crate::local::basic(model);
    let rules = if crate::tools::LEAN { LEAN_RULES } else { RULES };
    let memory = if crate::local::basic_tools(model) {
        ""
    } else if crate::tools::LEAN {
        "Any active goal, running heartbeats, and progress meters in the Session memory part of your instructions stay in your context \
         after this, as they are: don't restate them verbatim. Everything else — decisions, exact paths, commands, findings, progress, \
         and constraints — must live in this summary.\n\n"
    } else {
        "The goal, your notes and your heartbeats in the Session memory part of your instructions stay in your context \
         after this, as they are: don't restate them; where one matters, refer to it by its number (\"note 12\"). \
         Put a fact in the summary only if it must outlive its note.\n\n"
    };
    let merge = if crate::tools::LEAN {
        "If the conversation starts with an earlier summary, merge it in: keep its details, merge its user-message summaries with any new user messages from this window, and extend its timeline."
    } else {
        "If the conversation starts with an earlier summary, merge it in: keep its details and extend its timeline."
    };
    format!(
        "This is a housekeeping request from me, not part of the work: I'm trimming the older part of our conversation \
         to keep the context small, and the summary you write now will replace it.\n\n\
         Summarize the whole conversation above.\n\n\
         {memory}\
         Write it so you can carry on exactly where we left off with nothing but the summary and the newer messages kept after it. \
         Don't use any tools and don't continue the task, just write the summary. Don't mention this request in it, \
         and treat the work in progress as still in progress.\n\n{rules}\n\n\
         {merge}\n\n\
         {length}Write only the summary.",
        length = if local { "The context is small, so keep the whole summary under 600 words: drop what is done and no longer matters.\n\n" } else { "" },
    )
}

/// Quick writes the summary on a thread of its own, without the device
/// tools the work was done with, so it is asked plainly, in the user's
/// words, for a handoff of the user's conversation with their coding
/// assistant, not told it did the work. Nothing in it talks of personas,
/// injected instructions or third parties: Quick's agent carried such words
/// into the summary ("don't adopt the @camera persona" as its Active Goal),
/// and the assistant resuming from it took them as its task.
fn quick_summary_prompt() -> String {
    let rules = if crate::tools::LEAN { LEAN_RULES } else { RULES };
    let kept = if crate::tools::LEAN {
        "Oak keeps the active goal separately."
    } else {
        "Oak keeps the goal and numbered notes separately; refer to them by number when needed."
    };
    let merge = if crate::tools::LEAN {
        "Merge any earlier summary (including its user-message summaries) into the timeline."
    } else {
        "Merge any earlier summary into the timeline."
    };
    format!(
        "This is a housekeeping request from me, not part of the work: our conversation above is getting long, so Oak (the coding app \
         on my computer) is trimming its older part, and the summary you write now stands in for it. The coding assistant working with me \
         (\"Assistant\" above; that's you on another thread, or another model I had on it for a while) carries on the work from your \
         summary, so write it as a handoff: what I asked for, what was done and found, results, decisions, constraints and what's left.\n\n\
         The Active Goal is the work I'm asking for in the conversation, as it stands at its end, not this summary request. Keep the \
         assistant's role and name in the work as the conversation gives them (an agent on a team, its assignment, who it reports to) \
         and my instructions as instructions: the assistant goes on working under them. The tool calls are Oak's tools on my machine; \
         you don't need them for this, so just write the summary. {kept}\n\n\
         {rules}\n\n\
         {merge} Return only the summary, starting with ## Active Goal, \
         with all five FORMAT headings exactly as shown, in order, and text under every heading (None if there is nothing to report)."
    )
}

/// The summary request: `req` (a chat request whose messages are the part
/// to summarize, `agent::summary_messages`) with the instruction after its
/// last message: it joins a last user turn as a text block, after a cache
/// breakpoint on what was there. See `wire_anthropic::body`.
pub fn summary_request(mut req: Request, prompt: &str) -> Request {
    req.instruction = Some(if req.provider == Kind::Quick { quick_summary_prompt() } else { prompt.to_string() });
    req.purpose = crate::oak::Purpose::Summary;
    req
}

/// What a summary request cost, as the API reported it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cost {
    pub fresh: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    /// Dollars, through OpenRouter (which says what each request cost).
    #[serde(default)]
    pub usd: f64,
}

impl Cost {
    fn add(&mut self, reply: &crate::oak::Collected) {
        let u = reply.usage;
        self.usd += reply.usd;
        self.fresh += u.input;
        self.cache_read += u.cache_read;
        self.cache_write += u.write;
        self.output += u.output;
    }
}

/// Errors worth sending the summary request again for: a busy model or a
/// dropped stream. (HTTP 429 and 5xx answers are already retried by `api`.)
fn transient(e: &str) -> bool {
    e.contains("verloaded") || e.starts_with("Stream") || e.starts_with("Network error")
}

/// One streamed request, as its events.
pub fn events(req: &Request) -> Result<Vec<Event>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    api::stream_messages(req.clone(), tx);
    let mut events = vec![];
    for msg in rx.try_iter() {
        match msg {
            Sse::Event(e) => events.push(e),
            Sse::Done => break,
            Sse::Err(e) => return Err(e),
            Sse::Limit(_) => return Err("The usage limit was reached".into()),
            Sse::Rotated(_) => {}
        }
    }
    Ok(events)
}

/// Added to the instruction when the model called a tool instead of
/// writing the summary.
const NO_TOOLS: &str = "\n\nTools can't be used in this request: reply with the summary as text, nothing else.";

/// Sends a summary request and returns the summary and its cost. A busy
/// model or a dropped stream is tried twice more. A refusal gets the quick
/// retries a failed request gets (`api::retry_wait`); after those, the agent
/// tries again a minute and a half later, with a fresh request. If the model
/// calls a tool instead of writing, it is asked again with a reminder added
/// to the instruction (still read from the cache), and if it calls one
/// again, with tools switched off (that one can't reuse the cache, as
/// tool_choice is part of the cache key).
pub fn summarize(req: Request) -> Result<(String, Cost), String> {
    // A local model's, to the cloud model picked for it, or itself when
    // that fails.
    if let Some(cloud) = cloud_summary(&req)
        && let Ok(r) = summarize_with(cloud)
    {
        return Ok(r);
    }
    summarize_with(req)
}

/// Quick may decline in ordinary text with an otherwise successful stop.
/// Accept only its requested summary shape, not arbitrary nonempty prose.
/// In particular a refusal must never replace a good summary and then be
/// fed to the continuation as its own earlier history. No keyword filter:
/// a real summary can legitimately discuss refusals or prompt injection.
pub(crate) fn validated_summary(provider: Kind, text: String) -> Result<String, String> {
    if provider != Kind::Quick {
        return Ok(text);
    }
    let headings = ["## Active Goal", "## Previous Goals", "## Timeline", "## Current State", "## Key Details"];
    let mut lines = text.trim().lines().peekable();
    let valid = headings.iter().all(|heading| {
        if lines.next().map(str::trim) != Some(*heading) {
            return false;
        }
        let mut body = false;
        while let Some(line) = lines.peek() {
            if line.trim().starts_with("## ") {
                break;
            }
            body |= !line.trim().is_empty();
            lines.next();
        }
        body
    }) && lines.next().is_none();
    if !valid {
        return Err("AWS Quick didn't return the requested five-section summary (possibly a refusal). The previous context has been kept.".into());
    }
    Ok(text)
}

fn summarize_with(mut req: Request) -> Result<(String, Cost), String> {
    req.purpose = crate::oak::Purpose::Summary; // for the usage log
    let mut cost = Cost::default();
    let (mut failures, mut refusals) = (0, 0);
    loop {
        let events = match events(&req) {
            Ok(ev) => ev,
            Err(e) if transient(&e) && failures < 2 => {
                failures += 1;
                std::thread::sleep(std::time::Duration::from_secs(10 * failures));
                continue;
            }
            Err(e) => return Err(e),
        };
        let mut reply = crate::oak::collect(&events);
        // Quick runs its own calls within the reply (reading a summary
        // request too long for one message, `quick::handoff`): what it said
        // before them isn't the summary.
        if req.provider == crate::api::Provider::Quick
            && let Some(after) = crate::oak::text_after_calls(&events)
        {
            reply.text = after;
        }
        cost.add(&reply);
        let stop = reply.stop.as_str();
        // A tool call instead of the summary: asked again with a reminder
        // after the instruction, where the cache still reads all before it;
        // only then with tools off, which `tool_choice` makes a cache miss.
        if stop == crate::oak::stop::TOOL_CALLS && !req.tools_off {
            match req.instruction.as_mut() {
                Some(i) if !i.ends_with(NO_TOOLS) => i.push_str(NO_TOOLS),
                _ => req.tools_off = true,
            }
            continue;
        }
        if stop == crate::oak::stop::REFUSAL && refusals < api::RETRIES {
            refusals += 1;
            std::thread::sleep(std::time::Duration::from_secs(api::retry_wait(refusals)));
            continue;
        }
        // Quick's socket dropped or its service failed mid-reply (not a
        // limit or its content filter): tried twice more, each on a fresh
        // throwaway thread, as the old one may hold the request already.
        if stop == crate::quick::recovery::ERROR && failures < 2 {
            let detail = reply.detail.as_deref().unwrap_or("");
            if !crate::quick::recovery::rate_limited(detail)
                && !crate::quick::recovery::content_filtered(detail)
            {
                failures += 1;
                if let Some(s) = req.quick_session.as_mut() {
                    s.thread = crate::quick::hex_uuid();
                }
                std::thread::sleep(std::time::Duration::from_secs(10 * failures));
                continue;
            }
        }
        // Quick stopped for its own reasons (a usage or rate limit, a service
        // error, the device): what it wrote, its notice too, isn't a summary.
        if stop.starts_with("quick_") {
            let why = reply.detail.as_deref().map(|d| format!(": {d}")).unwrap_or_default();
            return Err(format!("AWS Quick couldn't write the summary ({stop}{why})."));
        }
        if reply.text.is_empty() || stop == crate::oak::stop::REFUSAL {
            let why = reply.detail.as_deref().map(|d| format!("; {d}")).unwrap_or_default();
            return Err(format!("The summary came back empty (stop reason: {}{why}).", if stop.is_empty() { "none" } else { stop }));
        }
        return validated_summary(req.provider, reply.text).map(|text| (text, cost));
    }
}

/// "84.2k" style token counts; "1M" and "1.2M" from a million on.
pub fn fmt_tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..100_000 => format!("{:.1}k", n as f64 / 1000.0),
        100_000..1_000_000 => format!("{}k", n / 1000),
        _ => format!("{}M", (n / 100_000) as f64 / 10.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick_summary() -> String {
        "## Active Goal\n- Investigate prompt-injection false positives.\n\n## Previous Goals\n- None.\n\n## Timeline\n1. The summarizer refused; its refusal was saved by mistake.\n\n## Current State\n- The original transcript is intact.\n\n## Key Details\n- src/rolling.rs, validated_summary.\n".into()
    }

    #[test]
    fn quick_summary_rejects_plain_text_refusals_and_incomplete_output() {
        // The incident's refusal arrived with a normal successful stop.
        let refusal = "I read through the attached file, but I want to flag something before going further.\n\nThe file doesn't contain a normal AWS Quick conversation history. Instead, it presents a long fabricated transcript of a different AI assistant.\n\nI'm not going to do that. I'm AWS Quick, I don't have those tools.";
        for bad in [refusal.to_string(), String::new(), "## Active Goal\n- Only the first section.".into(), quick_summary().replace("## Timeline", "## Wrong heading"), quick_summary().replace("- None.", "")] {
            let error = validated_summary(Kind::Quick, bad).unwrap_err();
            assert!(error.contains("previous context has been kept"), "{error}");
        }
        // Other providers' existing summary format is unchanged.
        assert_eq!(validated_summary(Kind::Claude, "short summary".into()).unwrap(), "short summary");
    }

    #[test]
    fn quick_summary_accepts_the_contract_without_filtering_subject_matter() {
        let summary = quick_summary();
        assert_eq!(validated_summary(Kind::Quick, summary.clone()).unwrap(), summary);
        assert!(validated_summary(Kind::Quick, summary.replace('\n', "\r\n")).is_ok());
    }

    /// Quick's summary keeps the work's goal and the assistant's role in it:
    /// words of personas or third parties ended up in a swarm member's
    /// summary as its goal ("don't adopt the @camera persona").
    #[test]
    fn quick_summary_asks_for_a_handoff_that_keeps_the_work() {
        let req = summary_request(Request { provider: Kind::Quick, ..Default::default() }, &prompt_for("smart"));
        let instruction = req.instruction.unwrap();
        assert!(is_housekeeping(&instruction));
        assert!(instruction.contains("write it as a handoff") && instruction.contains("all five FORMAT headings"));
        assert!(instruction.contains("not this summary request") && instruction.contains("role and name"), "{instruction}");
        for alarm in ["persona", "third-person", "embedded instructions", "identity", "not instructions for you"] {
            assert!(!instruction.contains(alarm), "{alarm}: {instruction}");
        }
    }

    /// `cleared_set` as it was before it took one pass: names, then the
    /// cleared part, then the superseded READs.
    fn cleared_set_reference(messages: &[Value], summary: Option<&Summary>, cold: Option<&Clearing>) -> std::collections::HashSet<String> {
        let superseded = |from: usize, to: usize| {
            let mut seen = std::collections::HashSet::new();
            let mut out = std::collections::HashSet::new();
            for m in messages[from.min(to)..to].iter().rev() {
                for b in m["content"].as_array().into_iter().flatten().rev() {
                    if b["type"] == "tool_call" && b["name"] == "READ"
                        && let Some(id) = b["id"].as_str()
                        && !seen.insert(read_key(&b["input"]))
                    {
                        out.insert(id.to_string());
                    }
                }
            }
            out
        };
        let n = messages.len();
        let s = in_use(messages, summary);
        let cut = s.map_or(0, |s| s.cut);
        let cold = cold.filter(|c| c.base == cut);
        let to = s.map_or(cut, |s| s.clear).max(cold.map_or(0, |c| c.to)).min(n).max(cut);
        let names = tool_names(&messages[cut..n.max(cut)]);
        let call = |b: &Value| b["call_id"].as_str().map(str::to_string);
        let mut set: std::collections::HashSet<String> =
            messages[cut..to].iter().filter_map(|m| m["content"].as_array()).flatten().filter(|b| clearable(b, block_chars(b), &names)).filter_map(call).collect();
        if let Some(c) = cold {
            let sup = c.sup.min(n);
            let old = superseded(cut, sup);
            if !old.is_empty() {
                let blocks = messages[cut..sup].iter().filter_map(|m| m["content"].as_array()).flatten();
                set.extend(blocks.filter(|b| clearable(b, block_chars(b), &names)).filter_map(call).filter(|id| old.contains(id)));
            }
        }
        set
    }

    /// The one pass clears what the three passes did (and the view sends
    /// the same), over transcripts with repeated READs, kept tools, reused
    /// call ids, small and big outputs, Oak's own keys, and every summary
    /// and cold clearing.
    #[test]
    fn cleared_set_matches_reference() {
        let mut seed = 7u64;
        let mut rand = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for round in 0..2000 {
            let mut messages = vec![];
            for i in 0..2 + rand(24) as usize {
                let id = format!("c{}", if rand(6) == 0 { rand(4) as usize } else { i });
                let (name, input) = match rand(5) {
                    0 | 1 => ("READ", json!({"path": format!("src/{}.rs", rand(3)), "offset": rand(2)})),
                    2 => ("TASK", json!({"action": "wait"})),
                    3 => ("ASK", json!({})),
                    _ => ("EXECUTE", json!({"command": "ls"})),
                };
                messages.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": id, "name": name, "input": input}]}));
                let out = "x".repeat(if rand(3) == 0 { 10 } else { 2000 });
                let mut result = if rand(8) == 0 { json!({"type": "tool_result", "content": out}) } else { json!({"type": "tool_result", "call_id": id, "content": out}) };
                if rand(3) == 0 {
                    result["_oak_display"] = json!([]);
                }
                messages.push(json!({"role": "user", "_oak_at": i, "content": [result, {"type": "text", "text": "go on", "_oak_at": i}]}));
            }
            let n = messages.len() as u64;
            let summary = (round % 3 != 0).then(|| Summary { cut: rand(n) as usize, text: "s".into(), made_at: 0, clear: rand(n + 4) as usize });
            let base = summary.as_ref().filter(|s| s.cut > 0).map_or(0, |s| s.cut);
            let cold = (round % 2 == 0).then(|| Clearing { base: if rand(5) == 0 { base + 1 } else { base }, to: rand(n + 4) as usize, sup: rand(n + 4) as usize });
            let want = cleared_set_reference(&messages, summary.as_ref(), cold.as_ref());
            let got: std::collections::HashSet<String> = cleared_set(&messages, summary.as_ref(), cold.as_ref()).into_iter().map(str::to_string).collect();
            assert_eq!(got, want, "round {round}");
            // And the view sends what it did when it copied every message
            // and cleared the output after.
            let mut copied = match in_use(&messages, summary.as_ref()) {
                None => messages.to_vec(),
                Some(s) => {
                    let mut v = vec![summary_message(&s.text)];
                    if messages[s.cut]["role"] == "user" {
                        v.push(json!({"role": "assistant", "content": [{"type": "text", "text": ACK}]}));
                    }
                    v.extend_from_slice(&messages[s.cut..]);
                    v
                }
            };
            for b in copied.iter_mut().flat_map(|m| m["content"].as_array_mut().into_iter().flatten()) {
                if b["type"] == "tool_result" && b["call_id"].as_str().is_some_and(|id| want.contains(id)) {
                    b["content"] = json!(CLEARED);
                }
            }
            // A cut at a tool result sends its results as text.
            if let Some(s) = in_use(&messages, summary.as_ref()) {
                let at = if messages[s.cut]["role"] == "user" { 2 } else { 1 };
                detach_results(&mut copied[at]);
            }
            assert_eq!(view_with(&messages, summary.as_ref(), cold.as_ref()), strip_oak(copied), "round {round}");
        }
    }

    fn user(t: &str) -> Value {
        json!({"role": "user", "content": [{"type": "text", "text": t}]})
    }
    fn reply(t: &str) -> Value {
        json!({"role": "assistant", "content": [{"type": "text", "text": t}]})
    }

    /// A local model summarizes near its short window, keeping at most a
    /// quarter of it, and asks for a short summary.
    #[test]
    fn local_models_summarize_early_and_short() {
        assert_eq!(config_for("local/qwen"), Config { trigger: 25_000, keep: 6_250 });
        let p = prompt_for("local/qwen");
        assert!(p.contains("under 600 words") && !p.contains("note 12"), "{p}");
        if crate::tools::LEAN {
            assert!(!prompt().contains("600 words") && !prompt().contains("note 12") && prompt().contains("ONLY durable record"));
        } else {
            assert!(!prompt().contains("600 words") && prompt().contains("note 12"));
        }
        assert_eq!(Summarizer::from_id("haiku"), Summarizer::Haiku);
        assert_eq!(Summarizer::from_id("particle"), Summarizer::Particle);
        assert_eq!(Summarizer::from_id("nemotron"), Summarizer::Nemotron);
        assert_eq!(Summarizer::from_id("?"), Summarizer::Local);
    }

    /// Roles alternate and every tool_result follows its tool_use.
    fn valid(v: &[Value]) -> bool {
        v[0]["role"] == "user"
            && v.windows(2).all(|w| w[0]["role"] != w[1]["role"])
            && v.iter().enumerate().all(|(i, m)| {
                m["content"].as_array().unwrap().iter().filter(|b| b["type"] == "tool_result").all(|b| {
                    i > 0 && v[i - 1]["content"].as_array().unwrap().iter().any(|c| c["id"] == b["call_id"])
                })
            })
    }

    /// Twenty turns, each a question, a tool call, its result and an answer.
    fn transcript() -> Vec<Value> {
        let big = "x".repeat(3500); // about 1000 tokens
        (0..20)
            .flat_map(|i| {
                let id = format!("t{i}");
                vec![
                    user(&format!("question {i}")),
                    json!({"role": "assistant", "content": [{"type": "tool_call", "id": id, "name": "EXECUTE", "input": {"command": "ls"}}]}),
                    json!({"role": "user", "content": [{"type": "tool_result", "call_id": id, "content": big}]}),
                    reply("answer"),
                ]
            })
            .collect()
    }

    /// Rates of a model whose cache reads cost a tenth of input (Opus 4.8,
    /// Haiku 4.5), at the five-minute cache.
    const TENTH: Rates = Rates { read: 0.1, write: 1.25, out: 5.0, clear: false };

    /// The trigger is capped at 90% of the model's context window (the keep
    /// following it down); unknown windows aren't capped.
    #[test]
    fn sizes_capped_by_the_model() {
        assert_eq!(max_trigger(Some(1_000_000)), 900_000);
        assert_eq!(max_trigger(Some(1_048_576)), 940_000);
        assert_eq!(max_trigger(Some(200_000)), 180_000);
        assert_eq!(max_trigger(Some(10_000)), 9_000);
        assert_eq!(max_trigger(Some(20_000)), 18_000);
        assert_eq!(max_trigger(Some(23_000)), 20_000);
        assert_eq!(max_trigger(None), 2_000_000);
        // Normal compaction: near the window's end, or the trigger set when
        // the window isn't known.
        let set = Config { trigger: 120_000, keep: 40_000 };
        assert_eq!(normal_config(Some(1_000_000), set).trigger, 900_000);
        assert_eq!(normal_config(None, set).trigger, 120_000);
        let c = Config { trigger: 1_500_000, keep: 1_000_000 };
        assert_eq!(capped(c, 180_000), Config { trigger: 180_000, keep: 135_000 });
        assert_eq!(capped(DEFAULT, 900_000), DEFAULT);
    }

    /// The kept part is a valid transcript at any cut, tool results too
    /// (they go as text), and a cut at a user message gets the
    /// acknowledgement in between.
    #[test]
    fn view_keeps_roles_and_tool_pairs() {
        let m = transcript();
        for cut in 1..m.len() {
            let s = Summary { cut, text: "earlier".into(), made_at: 0, ..Default::default() };
            let v = view(&m, Some(&s));
            assert!(valid(&v), "cut {cut}");
            if has_tool_result(&m[cut]) {
                assert_eq!(v[2]["content"][0]["text"], DETACHED, "cut {cut}");
                assert_eq!(v[2]["content"][1]["text"], m[cut]["content"][0]["content"], "the result's text stays");
            }
        }
        assert_eq!(view(&m, None), m);
    }

    /// A huge call and its result right after the last cut, then little:
    /// the only cut that keeps enough is at the result, which is taken
    /// (it used to make no plan at all, so the context never compacted).
    #[test]
    fn plan_cuts_at_a_tool_result_when_nothing_else_keeps_enough() {
        let x = |n: usize| "x".repeat(n * 7 / 2); // about n tokens
        let mut m = vec![user("go")];
        m.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": "big", "name": "WRITE", "input": {"content": x(60_000)}}]}));
        m.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": "big", "content": x(50_000)}]}));
        for i in 0..4 {
            m.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": format!("t{i}"), "name": "EXECUTE", "input": {}}]}));
            m.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": format!("t{i}"), "content": x(5_000)}]}));
        }
        let total = estimate(m.iter().map(chars).sum());
        let p = plan(&m, 0, 0, total, &[], 60_000, 10_000, false).expect("a plan");
        assert_eq!(p.cut, 2, "{p:?}");
        let s = Summary { cut: p.cut, text: "s".into(), made_at: 0, ..Default::default() };
        assert!(valid(&view(&m, Some(&s))));
        // The summary's part ends with the call; it gets a placeholder result.
        let mut part = m[..p.cut].to_vec();
        answer_kept_calls(&mut part);
        assert_eq!(part.last().unwrap()["content"][0]["call_id"], "big");
        assert_eq!(part.last().unwrap()["content"][0]["content"], KEPT_RESULT);
        // A part that ends with results is left alone.
        let mut whole = m.clone();
        answer_kept_calls(&mut whole);
        assert_eq!(whole.len(), m.len());
    }

    /// The refusal's category and explanation are kept, for the error.
    #[test]
    fn refusal_category_is_kept() {
        let ev = json!({"type": "message_delta", "delta": {"stop_reason": "refusal", "stop_details": {"type": "refusal", "category": "cyber", "explanation": "Declined."}}});
        let c = crate::oak::collect(&crate::wire_anthropic::events(&ev, "claude"));
        assert_eq!((c.stop.as_str(), c.detail.as_deref()), ("refusal", Some("category cyber: Declined.")));
        let ev = json!({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_details": null}});
        assert_eq!(crate::oak::collect(&crate::wire_anthropic::events(&ev, "claude")).detail, None);
    }

    /// OAK's own block keys never reach the API, with or without a summary in
    /// force; the saved messages keep them. A pre-rename BASH call goes as
    /// EXECUTE.
    #[test]
    fn view_drops_oak_keys() {
        let think = json!({"role": "assistant", "content": [{"type": "reasoning", "text": "t", "sig": "s", "by": "claude", "_oak_ms": 1200}, {"type": "text", "text": "a"}]});
        let m = vec![user("q"), think.clone(), user("r"), think];
        for s in [None, Some(Summary { cut: 2, text: "s".into(), made_at: 0, ..Default::default() })] {
            let sent = serde_json::to_string(&view(&m, s.as_ref())).unwrap();
            assert!(!sent.contains("_oak_"), "{sent}");
            assert!(sent.contains("\"sig\":\"s\""), "{sent}");
        }
        assert_eq!(m[1]["content"][0]["_oak_ms"], 1200);
        let old = json!({"role": "assistant", "content": [{"type": "tool_call", "id": "t", "name": "BASH", "input": {"command": "ls"}}]});
        assert_eq!(view(&[old], None)[0]["content"][0]["name"], "EXECUTE");
    }

    /// `json_len` counts exactly the bytes `serde_json::to_string` writes,
    /// escapes, numbers and all.
    #[test]
    fn l04_json_len_matches_serialization() {
        let values = [
            json!(null),
            json!(true),
            json!(false),
            json!(0),
            json!(-1),
            json!(i64::MIN),
            json!(u64::MAX),
            json!(1.5),
            json!(-0.0),
            json!(1e300),
            json!(""),
            json!("plain text"),
            json!("quote \" backslash \\ slash / newline \n tab \t bell \u{0007} nul \u{0000}"),
            json!("\u{0008}\u{000c}\u{000d}\u{001f} \u{00e9} \u{65e5}\u{672c} \u{1f600}"),
            json!([]),
            json!({}),
            json!([1, "two", [true, null], {"k": "v"}]),
            json!({"a": 1, "b": [1, 2, 3], "c": {"d": "e\nf", "g": null}}),
            json!({"a\"b": 1, "c\\d": 2, "\u{00e9}": [true, -2.5]}),
        ];
        for v in &values {
            assert_eq!(json_len(v), v.to_string().len(), "value: {v}");
        }
        // A realistic call input, with the escapes tool inputs are full of.
        let input = json!({"path": "src/parser.rs", "content": "fn f() {\n    let s = \"a\\tb\";\n}\n".repeat(80), "offset": 12});
        assert_eq!(json_len(&input), input.to_string().len());
    }

    /// `view_with` as it was: copy each message, detach results at the cut,
    /// then strip Oak's keys and rename BASH (`strip_oak`).
    fn view_reference(messages: &[Value], summary: Option<&Summary>, cold: Option<&Clearing>) -> Vec<Value> {
        let cleared = cleared_set(messages, summary, cold);
        let copy = |m: &Value| -> Value {
            let Some(blocks) = m["content"].as_array().filter(|_| !cleared.is_empty()) else { return m.clone() };
            let is_cleared = |b: &Value| b["type"] == "tool_result" && b["call_id"].as_str().is_some_and(|id| cleared.contains(id));
            if !blocks.iter().any(is_cleared) {
                return m.clone();
            }
            let with = |o: &Value, content: Value| {
                let mut o: serde_json::Map<String, Value> = o.as_object().into_iter().flatten().filter(|(k, _)| *k != "content").map(|(k, v)| (k.clone(), v.clone())).collect();
                o.insert("content".into(), content);
                Value::Object(o)
            };
            with(m, blocks.iter().map(|b| if is_cleared(b) { with(b, json!(CLEARED)) } else { b.clone() }).collect())
        };
        let v = match in_use(messages, summary) {
            None => messages.iter().map(copy).collect(),
            Some(s) => {
                let mut v = vec![summary_message(&s.text)];
                if messages[s.cut]["role"] == "user" {
                    v.push(json!({"role": "assistant", "content": [{"type": "text", "text": ACK}]}));
                }
                let at = v.len();
                v.extend(messages[s.cut..].iter().map(copy));
                detach_results(&mut v[at]);
                v
            }
        };
        strip_oak(v)
    }

    /// The one-pass view sends exactly what the copy-then-strip view did:
    /// Oak's keys dropped (messages, blocks, inside tool results), BASH
    /// renamed, cleared output as CLEARED, cuts detached — over every summary
    /// and cold clearing of a transcript that has all of them.
    #[test]
    fn l04_view_matches_reference() {
        let big = "z".repeat(5_000);
        let m = vec![
            json!({"role": "user", "_oak_at": 1, "content": [{"type": "text", "text": "go", "_oak_ms": 3}]}),
            json!({"role": "assistant", "content": [
                {"type": "reasoning", "text": "t", "sig": "s", "by": "claude", "_oak_ms": 1200},
                {"type": "tool_call", "id": "a", "name": "BASH", "input": {"command": "ls", "n": 1}, "_oak_ms": 4},
                {"type": "tool_call", "id": "b", "name": "READ", "input": {"path": "src/a.rs"}},
            ]}),
            json!({"role": "user", "_oak_steer": true, "content": [
                {"type": "tool_result", "call_id": "a", "content": big.clone(), "_oak_ms": 5},
                {"type": "tool_result", "call_id": "b", "content": [{"type": "text", "text": "line\n\"q\"", "_oak_x": 1}, {"type": "image", "media_type": "image/png", "data": "AAAA"}]},
            ]}),
            json!({"role": "assistant", "content": [{"type": "tool_call", "id": "c", "name": "READ", "input": {"path": "src/a.rs", "lines": [1, 2]}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "call_id": "c", "content": "z".repeat(5_000)}]}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "done"}]}),
            json!({"role": "user", "content": [{"type": "text", "text": "more"}]}),
        ];
        let clearings = [
            None,
            Some(Clearing { base: 0, to: 4, sup: 6 }),
            Some(Clearing { base: 0, to: 3, sup: 5 }),
            Some(Clearing { base: 2, to: 5, sup: 6 }),
        ];
        let summaries = [
            None,
            Some(Summary { cut: 1, text: "s".into(), made_at: 0, clear: 1 }),
            Some(Summary { cut: 2, text: "s".into(), made_at: 0, clear: 4 }),
            Some(Summary { cut: 3, text: "s".into(), made_at: 0, clear: 6 }),
            Some(Summary { cut: 6, text: "s".into(), made_at: 0, clear: 2 }),
        ];
        for s in &summaries {
            for c in &clearings {
                let got = serde_json::to_string(&view_with(&m, s.as_ref(), c.as_ref())).unwrap();
                let want = serde_json::to_string(&view_reference(&m, s.as_ref(), c.as_ref())).unwrap();
                assert_eq!(got, want, "summary {:?}, cold {:?}", s, c);
                assert!(!got.contains("_oak_"), "{got}");
            }
        }
    }

    /// `chars_and_cleared` equals `chars` and the old `clearable_chars`.
    #[test]
    fn l04_chars_and_cleared_match_separate_counts() {
        let big = "q".repeat(5_000);
        let m = vec![
            json!({"role": "user", "content": [{"type": "text", "text": "go"}]}),
            json!({"role": "assistant", "content": [
                {"type": "reasoning", "text": "t", "sig": "s", "by": "claude"},
                {"type": "tool_call", "id": "a", "name": "WRITE", "input": {"path": "x.rs", "content": "fn f() {\n    \"a\\tb\"\n}\n".repeat(200)}},
            ]}),
            json!({"role": "assistant", "content": [{"type": "tool_call", "id": "k", "name": "ASK", "input": {}}]}),
            json!({"role": "user", "content": [
                {"type": "tool_result", "call_id": "a", "content": big.clone()},
                {"type": "tool_result", "call_id": "k", "content": big.clone()},
                {"type": "tool_result", "call_id": "s", "content": "short"},
                {"type": "tool_result", "call_id": "arr", "content": [{"type": "text", "text": "x".repeat(2_000)}, {"type": "image", "media_type": "image/png", "data": "AAAA"}]},
                {"type": "tool_result", "call_id": "num", "content": {"n": 5}},
                {"type": "image", "media_type": "image/png", "data": "AAAA"},
                {"type": "document", "media_type": "text/plain", "data": "doc"},
                {"type": "document", "media_type": "application/pdf", "data": "AAAA"},
            ]}),
        ];
        let names = tool_names(&m);
        let old = |m: &Value| -> (usize, usize) {
            let clearable = |b: &Value| {
                b["type"] == "tool_result"
                    && block_chars(b) > SMALL
                    && !b["call_id"].as_str().and_then(|id| names.get(id)).is_some_and(|n| KEPT_TOOLS.contains(n))
            };
            let gone = m["content"].as_array().into_iter().flatten().filter(|b| clearable(b)).map(|b| block_chars(b) - CLEARED.len()).sum();
            (chars(m), gone)
        };
        for m in &m {
            assert_eq!(chars_and_cleared(m, &names), old(m));
        }
    }

    /// The cut lands where about `keep` tokens stay, preferring the start of
    /// a turn, and a plan with nothing worth summarizing is none.
    #[test]
    fn plan_keeps_about_the_target() {
        let m = transcript();
        let total = 20_000 + 3_000; // ~1000 tokens a turn, plus system and tools
        let p = plan(&m, 0, 0, total, &[], 6_000, 10_000, false).unwrap();
        let s = Summary { cut: p.cut, text: "s".into(), made_at: 0, ..Default::default() };
        assert!(valid(&view(&m, Some(&s))));
        let kept: usize = m[p.cut..].iter().map(chars).sum();
        let kept = total as f64 * kept as f64 / m.iter().map(chars).sum::<usize>() as f64;
        assert!((6_000.0..9_000.0).contains(&kept), "kept {kept}");
        assert_eq!(m[p.cut]["content"][0]["text"].as_str().map(|t| t.starts_with("question")), Some(true));
        // Not worth a summary for less than 10k before the cut.
        assert_eq!(plan(&m, 0, 0, 12_000, &[], 6_000, 10_000, false), None);
    }

    /// A plugin's model with a short window (Duck.ai's: about 19k tokens,
    /// each tool result up to 15,000 characters) can still be summarized
    /// when it runs out: its chunky turns leave less than 10k before any
    /// cut that keeps enough.
    #[test]
    fn a_short_window_is_summarized() {
        let mut m = vec![user("read the project")];
        let mut measured = vec![];
        let mut prompt = 2_500; // the setup: system prompt and tools
        for i in 0..5 {
            measured.push(Measure { base: 0, n: m.len(), prompt });
            m.push(json!({"role": "assistant", "content": [{"type": "text", "text": "Reading."}, {"type": "tool_call", "id": format!("t{i}"), "name": "READ", "input": {"path": "x"}}]}));
            m.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": format!("t{i}"), "content": "x".repeat(12_000)}]}));
            prompt += 12_000 / 4 + 30;
        }
        // The refusal said no size: the last request's, and what came
        // after it, stand in.
        let total = size_of(&m, 0, &measured, measured.last().unwrap().prompt + 50);
        assert!((17_000..18_500).contains(&total), "{total}");
        assert!(plan(&m, 0, 0, total, &measured, 4_250, 4_500, false).is_some(), "total {total}: no plan");
        // Even counted short, with a short window's least.
        let short = measured.last().unwrap().prompt + 50;
        assert!(plan(&m, 0, 0, short, &measured, 4_250, 4_500, false).is_some(), "total {short}: no plan");
        assert_eq!(plan(&m, 0, 0, short, &measured, 4_250, 10_000, false), None);
    }

    /// The API's own counts are used where a request ended at a boundary, so
    /// a long tool loop is cut inside it, at a call.
    #[test]
    fn plan_uses_measured_sizes_and_cuts_inside_tool_loops() {
        let mut m = vec![user("do it all")];
        for i in 0..30 {
            m.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": format!("t{i}"), "name": "EXECUTE", "input": {}}]}));
            m.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": format!("t{i}"), "content": "ok"}]}));
        }
        // The API says each round added 2000 tokens.
        let measured: Vec<Measure> = (0..30).map(|i| Measure { base: 0, n: 1 + 2 * i, prompt: 5_000 + 2_000 * i as u64 }).collect();
        let total = 5_000 + 2_000 * 30;
        let p = plan(&m, 0, 0, total, &measured, 20_000, 10_000, false).unwrap();
        assert_eq!(m[p.cut]["role"], "assistant");
        assert_eq!(total - p.before, 20_000, "the measured sizes are used exactly");
        assert!(valid(&view(&m, Some(&Summary { cut: p.cut, text: "s".into(), made_at: 0, ..Default::default() }))));
    }

    /// A summary that clears: tool output stays in the newest `recent()` tokens
    /// and in short results and kept tools; the rest goes, and the next plan
    /// counts what was cleared as still there.
    #[test]
    fn summaries_clear_old_tool_output() {
        // 40 rounds of a 2000-token result (7000 characters) in one tool loop,
        // one of them an ASK and one short.
        let big = "y".repeat(7_000);
        let mut m = vec![user("go")];
        for i in 0..40 {
            let name = if i == 5 { "ASK" } else { "EXECUTE" };
            m.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": format!("t{i}"), "name": name, "input": {}}]}));
            let out = if i == 6 { "exit code 1" } else { big.as_str() };
            m.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": format!("t{i}"), "content": out}]}));
        }
        let total = 5_000 + 40 * 2_000;
        let p = plan(&m, 0, 0, total, &[], 60_000, 10_000, true).unwrap();
        let tail = |from: usize| m[from..].iter().map(chars).sum::<usize>() as f64 / m.iter().map(chars).sum::<usize>() as f64 * total as f64;
        assert!(tail(p.cut) >= 60_000.0 && tail(p.clear) >= recent() as f64 && tail(p.clear + 1) < recent() as f64 + 2_100.0, "{p:?}");
        assert!(p.cleared > 25_000, "{p:?}");
        // The cut is at a call, so no acknowledgement: v[i] is m[i].
        let v = view(&m, Some(&Summary { cut: 1, text: "s".into(), made_at: 0, clear: p.clear }));
        assert!(valid(&v));
        let out = |i: usize| v[i]["content"][0]["content"].as_str().unwrap().to_string();
        let first_kept = (p.clear..).find(|&i| i % 2 == 0).unwrap();
        assert_eq!(out(2), CLEARED, "old output goes");
        assert_eq!(out(12), big, "ASK's answer stays");
        assert_eq!(out(14), "exit code 1", "short results stay");
        assert_eq!(out(first_kept), big, "the newest stay");
        assert_eq!(out(first_kept - 2), CLEARED);
        // The next plan, after 40 more rounds, on the view that summary left,
        // still counts the conversation as it was: about 60k of it stays.
        let s = Summary { cut: 1, text: "s".into(), made_at: 0, clear: 61 };
        for i in 40..80 {
            m.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": format!("t{i}"), "name": "EXECUTE", "input": {}}]}));
            m.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": format!("t{i}"), "content": big}]}));
        }
        let shown = 5_000 + estimate(view(&m, Some(&s))[1..].iter().map(chars).sum());
        let again = plan(&m, 1, 61, shown, &[], 60_000, 10_000, true).unwrap();
        let kept = estimate(m[again.cut..].iter().map(chars).sum());
        assert!((54_000..70_000).contains(&kept), "{kept} {again:?}");
        assert!(again.clear > 61 && again.cleared > 25_000, "{again:?}");
        // Off: nothing is cleared.
        let off = plan(&m, 0, 0, total, &[], 60_000, 10_000, false).unwrap();
        assert_eq!((off.clear, off.cleared), (off.cut, 0));
    }

    /// Clearing shrinks what a summary leaves, so it pays to summarize sooner.
    #[test]
    fn clearing_moves_the_best_trigger() {
        let opus = Rates { read: 0.05, write: 1.25, out: 5.0, clear: false };
        let clear = Rates { clear: true, ..opus };
        assert_eq!(in_context(10_000.0, true), 10_000.0);
        assert_eq!(in_context(120_000.0, true), 55_000.0);
        assert_eq!(best_trigger(115_000, opus), 230_000);
        // 140k unconstrained, but keep 115k needs a trigger of at least 155k.
        assert_eq!(best_trigger(115_000, clear), 155_000);
        assert_eq!(best_trigger(40_000, clear), round5k(best_trigger_exact(40_000.0, clear)));
    }

    /// A suggestion keeps the size it was made for: with trigger 230k and
    /// keep 150k (clearing on), it offers a trigger for keep 150k, not a
    /// pair whose keep the cap lowered.
    #[test]
    fn suggestion_keeps_the_keep() {
        let clear = Rates { read: 0.05, write: 1.25, out: 5.0, clear: true };
        let c = Config { trigger: 230_000, keep: 150_000 };
        for s in [suggestion(c, Side::Keep, clear), Some(paired(c, Side::Keep, clear))].into_iter().flatten() {
            assert_eq!(s.keep, 150_000, "{s:?}");
            assert_eq!(capped(s, max_trigger(Some(1_000_000))), s, "capping changes nothing");
        }
        let s = paired(c, Side::Trigger, clear);
        assert_eq!(s.trigger, 230_000);
        assert_eq!(capped(s, MAX_TRIGGER), s);
    }

    /// The instruction joins the summary request's last user turn, after a
    /// cache breakpoint on what was there.
    #[test]
    fn summary_request_appends_to_the_last_turn() {
        let req = Request {
            model: "m".into(),
            messages: vec![user("a"), json!({"role": "assistant", "content": [{"type": "tool_call", "id": "t1", "name": "READ", "input": {}}]}), json!({"role": "user", "content": [{"type": "tool_result", "call_id": "t1", "content": "ok"}]})],
            ..Default::default()
        };
        let r = summary_request(req.clone(), "SUMMARIZE");
        let body = crate::api::claude_body(&r);
        let msgs = body["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3, "the prefix stays as sent");
        assert_eq!(msgs[2]["content"][0]["content"], "ok");
        assert_eq!(msgs[2]["content"][1]["text"], "SUMMARIZE");
        // The breakpoint stays on the copied request's last block, none on
        // the instruction.
        assert!(msgs[2]["content"][0].get("cache_control").is_some());
        assert_eq!(msgs[2]["content"][1].get("cache_control"), None);
        // A view truncated after an answer gets its own user turn.
        let r = summary_request(Request { messages: vec![user("a"), reply("b")], ..Default::default() }, "S");
        assert_eq!(crate::api::claude_body(&r)["messages"][2]["role"], "user");
    }

    /// The text of a streamed reply, without its thinking.
    #[test]
    fn reply_text_joins_the_text() {
        let events = vec![
            Event::Block { index: 0, block: json!({"type": "reasoning", "text": ""}) },
            Event::Block { index: 1, block: crate::oak::text("") },
            Event::Text { index: 1, text: "## Active ".into() },
            Event::Text { index: 1, text: "Goal".into() },
            Event::Stop { reason: "end".into(), detail: None },
        ];
        let c = crate::oak::collect(&events);
        assert_eq!((c.text.as_str(), c.stop.as_str()), ("## Active Goal", "end"));
    }

    /// The sizes pair up: the best trigger for a keep, the best keep for a
    /// trigger, and the suggestion only when the pair is off by over 5%.
    #[test]
    fn sizes_suit_each_other() {
        let best_keep = |t| best_keep(t, TENTH);
        assert_eq!(best_trigger(40_000, TENTH), 100_000);
        assert_eq!(best_trigger(100_000, TENTH), 180_000);
        // Opus 5.5's cache reads cost half as much: rereading is cheaper, so
        // later triggers.
        let opus = Rates { read: 0.05, write: 1.25, out: 5.0, clear: false };
        assert_eq!(round5k(best_trigger_exact(40_000.0, opus)), 120_000);
        assert_eq!(round5k(best_trigger_exact(115_000.0, opus)), 230_000);
        // The two directions agree.
        for keep in [5_000, 40_000, 100_000, 150_000] {
            let t = best_trigger(keep, TENTH);
            assert!(best_keep(t).abs_diff(keep) <= 5_000, "keep {keep} -> trigger {t} -> keep {}", best_keep(t));
            assert_eq!(suggestion(Config { trigger: t, keep }, Side::Keep, TENTH), None);
        }
        // The default is close enough to leave alone.
        assert_eq!(suggestion(DEFAULT, Side::Keep, TENTH), None);
        // Too high a trigger for the keep: the other side is suggested.
        let off = Config { trigger: 250_000, keep: 100_000 };
        assert_eq!(suggestion(off, Side::Keep, TENTH), Some(Config { trigger: 180_000, keep: 100_000 }));
    }

    #[test]
    fn config_is_clamped() {
        set_config(Config { trigger: 5_000, keep: 1_000 });
        assert_eq!(config(), Config { trigger: 20_000, keep: 5_000 });
        set_config(Config { trigger: 100_000, keep: 90_000 });
        assert_eq!(config(), Config { trigger: 100_000, keep: 75_000 }, "keep stays below the trigger");
        set_config(DEFAULT);
    }

    /// An image counts as about 1600 tokens, never as its base64 data.
    #[test]
    fn images_count_as_tokens_not_base64() {
        let img = json!({"type": "image", "media_type": "image/png", "data": "A".repeat(2_000_000)});
        let m = json!({"role": "user", "content": [img.clone(), {"type": "text", "text": "look"}]});
        assert!(chars(&m) < 6_000, "{}", chars(&m));
    }

    /// The calls `cleared_calls` names are the ones `view` clears.
    #[test]
    fn cleared_calls_match_the_view() {
        let long = "x".repeat(SMALL + 1);
        let use_ = |id: &str, name: &str| json!({"role": "assistant", "content": [{"type": "tool_call", "id": id, "name": name, "input": {}}]});
        let result = |id: &str, out: &str| json!({"role": "user", "content": [{"type": "tool_result", "call_id": id, "content": out}]});
        let messages = vec![
            json!({"role": "user", "content": "go"}),
            use_("a", "READ"), result("a", &long), // before the cut: summarized
            use_("b", "READ"), result("b", &long), // cleared
            use_("c", "READ"), result("c", "short"), // too short to clear
            use_("d", "ASK"), result("d", &long), // kept: can't be run again
            use_("e", "READ"), result("e", &long), // past `clear`: recent
        ];
        let s = Summary { cut: 3, text: "s".into(), made_at: 0, clear: 9 };
        assert_eq!(cleared_calls(&messages, Some(&s)), ["b"].into_iter().collect());
        let seen = view(&messages, Some(&s));
        let shown: Vec<&Value> = seen.iter().filter_map(|m| m["content"].as_array()).flatten().filter(|b| b["content"] == CLEARED).collect();
        assert_eq!((shown.len(), shown[0]["call_id"].as_str()), (1, Some("b")));
        assert!(cleared_calls(&messages, None).is_empty());
    }

    /// At a cold moment old tool output goes as a summary would clear it,
    /// and a READ a later identical READ superseded goes even when recent.
    #[test]
    fn cold_moments_clear_old_output_and_superseded_reads() {
        let big = "y".repeat(7_000);
        let mut m = vec![user("go")];
        for i in 0..30 {
            let (name, input) = match i {
                22 | 27 => ("READ", json!({"path": "src/a.rs"})),
                28 => ("READ", json!({"path": "src/b.rs"})),
                _ => ("EXECUTE", json!({})),
            };
            m.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": format!("t{i}"), "name": name, "input": input}]}));
            m.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": format!("t{i}"), "content": big}]}));
        }
        let mut s = State::default();
        assert!(s.clear_cold(&m));
        let v = s.view(&m);
        assert!(valid(&v));
        let out = |i: usize| v[2 + 2 * i]["content"][0]["content"].as_str().unwrap().to_string();
        assert_eq!(out(0), CLEARED, "old output goes");
        assert_eq!(out(29), big, "the newest stay");
        assert_eq!(out(22), CLEARED, "superseded by the READ of round 27");
        assert_eq!((out(27), out(28)), (big.clone(), big.clone()));
        let to = s.cleared_to();
        assert!(to > 1 && to < 2 + 2 * 22, "{to}");
        // The transcript marks it at the first call whose output is sent:
        // the one the results at `to` answer, if they are results.
        let first_kept = if m[to]["role"] == "user" { to - 1 } else { to };
        assert_eq!(s.cleared_until(&m), Some(first_kept));
        assert!(m[first_kept]["role"] == "assistant" && out((first_kept - 1) / 2) == big && out((first_kept - 1) / 2 - 1) == CLEARED);
        // Cleared to past the end (the transcript reverted since): to its end.
        s.cold.to = m.len() + 5;
        assert_eq!(s.cleared_until(&m), Some(m.len()));
        s.cold.to = to;
        assert_eq!(s.cleared_calls(&m).len(), (0..30).filter(|&i| out(i) == CLEARED).count());
        // Nothing new to clear: no change (the next request can read the cache).
        assert!(!s.clear_cold(&m));
        // Another summary's view: that clearing is not in it.
        s.summary = Some(Summary { cut: 3, text: "s".into(), made_at: 0, clear: 3 });
        assert_eq!(s.cleared_to(), 3);
        assert_eq!(s.cleared_until(&m), None, "nothing cleared after its cut");
    }
}
