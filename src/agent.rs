// One worker thread per conversation runs the agent loop: send the
// transcript, stream the reply, run the tools it asks for, repeat.
//
// The UI only pushes onto `Live::queued` and sets `interrupt` or `paused`.
// Queued messages, task notifications and other sessions' messages go with
// the next request, even mid-turn (after the tool results). An interrupt
// abandons what is in flight (a running EXECUTE becomes a task) and sends
// them at once. A pause holds the next request; a streaming reply is dropped
// and its request sent again on resume. A request that hits the plan's usage
// limit goes again through the account with the most usage left, and waits
// for the first reset when all are used up. The model is told about neither.

/// Waiting past a usage limit's reset by this much, so it really is over.
const LIMIT_SLACK_MS: i64 = 15_000;

/// Whether to stop waiting for a usage limit: its reset (plus slack) is
/// `left` ms away, or since the wait began an account was signed in or
/// came free early (its limit was reset: `api::accounts_freed`), so the
/// request may go through. Still limited, it waits again.
fn limit_over(left: i64, freed_then: u64, freed_now: u64) -> bool {
    left <= 0 || freed_now != freed_then
}

use crate::api;
use crate::changes;
use crate::instructions;
use crate::oak;
use crate::rolling::{self, Measure, Plan, Summary};
use crate::store::{self, Conversation, Heartbeat, Mark, MarkKind, Memory, Note};
use crate::tasks::{self, Proc, Tasks, fmt_duration};
use crate::tools::Head;
use crate::tools::{self, MAX_OUTPUT, TASK_WAIT_MAX};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

pub(crate) mod agy;
mod alerts;
mod memory;
pub(crate) mod mini_swe;
pub(crate) mod prompt;
pub(crate) mod pulse;
pub(crate) mod repl;
mod reply;
mod rewrite;
pub(crate) mod advisor;
mod subagents;
pub(crate) mod peer;
pub(crate) use subagents::on_model;
pub(crate) mod swarm;
pub(crate) mod title;
mod external;
pub(crate) use external::external_policy;
mod tool_calls;
use memory::memory_tool;
pub use memory::{
    DEFAULT_NOTES_LIMIT, NOTES_LIMITS, notes_alert_on, notes_alert_tokens, notes_limit,
    notes_tokens, set_notes_alert, set_notes_limit, with_commas,
};
pub(crate) use prompt::SCRATCH_ROOT;
pub(crate) use prompt::scratchpad;
use title::title_for;
use tool_calls::Batch;
pub(crate) use tool_calls::CUT_SHORT;

pub const NOTE_TAG: &str = "<task-notification>";
/// A heartbeat the model started, arriving.
pub const BEAT_TAG: &str = "<heartbeat>";
/// A scheduled message arriving (`schedule`), whoever set it.
pub const SCHEDULE_TAG: &str = "<schedule>";
/// A usage alert from Oak (`alerts`), shown like a task notification.
pub const ALERT_TAG: &str = "<usage-alert>";
/// Starts the message that gives the model a /goal.
pub const GOAL_TAG: &str = "<goal>";
/// Starts it for an endless goal (one the model can't justify or finish).
pub const ENDLESS_GOAL_TAG: &str = "<goal mode=\"endless\">";
/// Starts a message from another session: a subagent, or for a subagent
/// the main session or another agent. `<agent-message from="...">`, with
/// `type="final reply"` for what a subagent said as it ended its turn.
pub const AGENT_TAG: &str = "<agent-message";
/// Starts the message that brings the model the user's answers to the
/// questions it asked with ASK while a goal was active (or says they were
/// skipped), questions and answers together.
pub const ANSWERS_TAG: &str = "<ask-answers>";
/// Starts the message an older Oak sent about a REQUEST_ASK (accepted or
/// declined); conversations keep showing it as they did.
pub const ASK_TAG: &str = "<ask-request>";

/// The message telling the model that REQUEST_ASK (about `about`) is
/// gone, for a conversation an older Oak left with one waiting for the
/// user: the user was never asked, and ASK asks them now.
fn request_ask_retired(about: &str) -> String {
    let about = about.trim();
    let what = if about.is_empty() {
        String::new()
    } else {
        format!(" (about: {about})")
    };
    format!(
        "{ANSWERS_TAG}Oak was updated: REQUEST_ASK is gone, and your request{what} was never answered. To ask the user, call ASK: while a goal is active it returns at once and their answers come later in a message.</ask-answers>"
    )
}

/// How subagents and their messages name the session that started them.
pub const MAIN_LABEL: &str = "main session";

/// How messages name subagent `id`: `agent 2 (Explore the parser)`.
pub fn agent_label(id: u64, name: &str) -> String {
    format!("agent {id} ({})", name.replace('"', "'"))
}

/// A message from `from` for another session's model.
pub(crate) fn agent_message(from: &str, final_reply: bool, body: &str) -> String {
    let kind = if final_reply {
        " type=\"final reply\""
    } else {
        ""
    };
    format!(
        "{AGENT_TAG} from=\"{from}\"{kind}>\n{}\n</agent-message>",
        body.trim()
    )
}

/// An agent message's sender, whether it is a final reply, and its text.
pub fn parse_agent_message(text: &str) -> Option<(&str, bool, &str)> {
    let rest = text.strip_prefix(AGENT_TAG)?.strip_prefix(" from=\"")?;
    let (from, rest) = rest.split_once('"')?;
    let (attrs, body) = rest.split_once('>')?;
    let body = body.trim().trim_end_matches("</agent-message>").trim();
    Some((from, attrs.contains("final reply"), body))
}

/// Every session OAK runs, by conversation id, so that sessions can send
/// each other messages.
static SESSIONS: std::sync::LazyLock<Mutex<std::collections::HashMap<String, Session>>> =
    std::sync::LazyLock::new(Default::default);
/// Oak is closing at once (`gpu::recover`): every session at work is
/// ultrapaused, its background tasks left running. Their ids.
pub(crate) fn ultrapause_all_keeping_tasks() -> Vec<String> {
    let sessions: Vec<(String, Session)> = SESSIONS
        .lock()
        .unwrap()
        .iter()
        .map(|(id, s)| (id.clone(), s.clone()))
        .collect();
    let mut ids = vec![];
    for (id, s) in sessions {
        if s.active() {
            if !s.pause_settled() {
                s.ultrapause_keeping_tasks();
            }
            ids.push(id);
        }
    }
    ids
}

/// Whether the sessions `ids` have all settled into their pause.
pub(crate) fn all_settled(ids: &[String]) -> bool {
    let sessions = SESSIONS.lock().unwrap();
    ids.iter().all(|id| {
        sessions
            .get(id)
            .is_none_or(|s| s.pause_settled() || !s.pause_on())
    })
}

/// Subagents started since the app last took them (`take_spawned`).
static SPAWNED: std::sync::LazyLock<Mutex<Vec<(String, Session)>>> =
    std::sync::LazyLock::new(Default::default);
/// Conversations AGENT_DELETE removed since the app last took them
/// (`take_deleted`).
static DELETED: std::sync::LazyLock<Mutex<Vec<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Every conversation's scratchpad, for `crate::scratch`.
pub fn scratch_owners() -> Vec<crate::scratch::Owner> {
    let sessions: Vec<Session> = SESSIONS.lock().unwrap().values().cloned().collect();
    sessions
        .iter()
        .filter_map(|s| {
            let busy = s.live.lock().unwrap().busy || s.tasks.running() > 0;
            let c = s.conv.lock().unwrap();
            // (A chat has no folder, so no scratchpad.)
            (!c.deleted && !c.chat).then(|| crate::scratch::Owner {
                id: c.id.clone(),
                folder: c.folder.clone(),
                scratch: c.scratch.clone(),
                last_ms: c.last_message_at,
                in_use: busy,
            })
        })
        .collect()
}

/// The names of the pictures in the messages every conversation holds in
/// memory (saved or not), for `crate::blobs`.
pub(crate) fn pictures_held(mut f: impl FnMut(&str)) {
    let sessions: Vec<Session> = SESSIONS.lock().unwrap().values().cloned().collect();
    for s in sessions {
        let c = s.conv.lock().unwrap_or_else(|e| e.into_inner());
        if !c.deleted {
            c.messages.pictures_held(&mut f);
        }
    }
}

/// The session of conversation `id`, if it runs.
pub(crate) fn find_session(id: &str) -> Option<Session> {
    SESSIONS.lock().unwrap().get(id).cloned()
}

/// A Quick turn also handles some local adapter calls outside the worker.
pub(crate) fn tool_policy_for(id: &str) -> tools::Policy {
    find_session(id).map_or_else(tools::Policy::default, |s| s.conv.lock().unwrap().tool_policy.clone())
}

/// Whether conversation `id` runs with its goal active, so ASK asks
/// asynchronously (`tool_calls::goal_active`): a Quick turn asks its
/// decision cards at once then (`quick::Turn::ask_now`).
pub(crate) fn goal_active_for(id: &str) -> bool {
    let conv = SESSIONS.lock().unwrap().get(id).map(|s| s.conv.clone());
    conv.is_some_and(|c| tool_calls::goal_active(&c.lock().unwrap()))
}

/// Whether conversation `id` may ASK the user (a subagent may not): true
/// for one with no session here.
pub(crate) fn can_ask_for(id: &str) -> bool {
    let conv = SESSIONS.lock().unwrap().get(id).map(|s| s.conv.clone());
    conv.is_none_or(|c| {
        let c = c.lock().unwrap();
        crate::tools::allowed("ASK", c.parent.is_some(), c.spawner)
    })
}

/// The subagents AGENT_NEW started since the last call, with their
/// conversation ids, for the app to list.
pub fn take_spawned() -> Vec<(String, Session)> {
    std::mem::take(&mut *SPAWNED.lock().unwrap())
}

/// The conversations AGENT_DELETE removed since the last call, for the app
/// to drop (their tabs close).
pub fn take_deleted() -> Vec<String> {
    std::mem::take(&mut *DELETED.lock().unwrap())
}

/// The message that gives the model a /goal; `endless`: one it can't
/// justify or finish, which goes on until the user pauses or clears it.
fn goal_prompt(goal: &str, endless: bool) -> String {
    if endless {
        return format!(
            "{ENDLESS_GOAL_TAG}\n{goal}\n</goal>\n\n\
             The user set this goal as endless: GOAL action=justify and action=finish are disabled for it. Keep working \
             on it; whenever you end your turn, Oak asks you to continue. Only the user ends it, by pausing or clearing it."
        );
    }
    format!(
        "{GOAL_TAG}\n{goal}\n</goal>\n\n\
         Continue working until you have completed the user's goal. When you have completed the user's goal, \
         please call GOAL action=justify with a complete justification and explanation of how you have completed \
         the user's goal. When you feel that your justification reflects accurately how you have \
         fulfilled the user's request in its entirety, call GOAL action=finish, which will hand control back to the user \
         after you end your turn."
    )
}

/// Sent when the model ends its turn with the goal not finished.
fn goal_continue(goal: &str, endless: bool) -> String {
    if endless {
        return format!(
            "Automatic message from Oak, not from the user: you ended your turn, but the goal is endless: \"{goal}\" \
             Continue working on it. Justifying and finishing it are disabled; only the user ends it."
        );
    }
    format!(
        "Automatic message from Oak, not from the user: you ended your turn, but the goal isn't finished: \"{goal}\" \
         Continue with what remains. Once all of it is done, call GOAL action=justify with a complete explanation \
         of how you fulfilled it, then GOAL action=finish; control goes back to the user when you end that turn."
    )
}

/// A message about the goal from OAK. Its "_oak_goal" key (dropped before
/// sending) keeps it out of the transcript, where its mark stands instead.
fn goal_block(text: &str) -> Value {
    json!({"type": "text", "text": text, "_oak_goal": true})
}

/// Context from OAK for the model (a subdirectory's instructions, files
/// changed on disk), kept out of the transcript the same way.
fn context_block(text: &str) -> Value {
    json!({"type": "text", "text": text, "_oak_context": true})
}

/// Whether a user-turn block is a message from OAK that the transcript
/// leaves out (goal messages, also the `<oak-goal>` notes of earlier
/// versions, and context). The transcript reads these fields along with
/// the rest of the block (`transcript::UserBlock::hidden`).
#[cfg(test)]
pub fn is_hidden_block(b: &Value) -> bool {
    b.get("_oak_goal").is_some()
        || b.get("_oak_context").is_some()
        || b["text"]
            .as_str()
            .is_some_and(|t| t.starts_with(OLD_GOAL_TAG))
}

/// What goal notes began with before they were marked `_oak_goal`.
pub const OLD_GOAL_TAG: &str = "<oak-goal>";

/// A change the user made in the session box (or with /goal and /swarm in
/// the message box). It reaches the model with the next request, without
/// interrupting what it is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// The session goal (empty clears it), and whether it is endless: the
    /// model can't justify or finish it.
    Goal(String, bool),
    Effort(String),
    /// The provider and model the conversation goes on with (its id).
    Model(api::Provider, String),
    /// /swarm: the conversation coordinates a swarm on this task
    /// (`agent::swarm`).
    Swarm(String),
}

/// Every effort level a model may have, lowest first. Minimal is the
/// lightest (Freebuff's DeepSeek Flash Fast takes it); ultra is the Codex
/// models' only (some of them).
pub const EFFORTS: [&str; 7] = ["minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

/// The levels most models have: all of them but minimal and ultra.
pub const STANDARD_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The effort levels `model` tells apart, lowest first: a Claude model's as
/// the Models API lists them (`api::claude_efforts`; all five standard ones
/// until it has answered, none for one without effort), a Codex model's
/// and an OpenRouter model's from their tables (DeepSeek: low, high, max).
pub fn efforts(model: &str) -> Vec<&'static str> {
    if let Some(m) = crate::openrouter::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::codex::model(model) {
        return m.efforts.to_vec();
    }
    if crate::antigravity::serves(model) {
        return crate::antigravity::efforts(model);
    }
    if let Some(m) = crate::freebuff::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::nodeclub::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::refuseless::model(model) {
        return m.efforts.to_vec();
    }
    if let Some(m) = crate::musecode::model(model) {
        return m.efforts.to_vec();
    }
    // Quick's modes take levels of their own (Fast and Balanced stop at high).
    if let Some(m) = crate::quick::model(model) {
        return m.efforts.to_vec();
    }
    if crate::local::serves(model) {
        return crate::local::EFFORTS.to_vec();
    }
    if crate::provided::serves(model) {
        return crate::provided::model(model)
            .map(|m| m.efforts)
            .unwrap_or_default();
    }
    match api::claude_efforts(model) {
        Some(levels) => EFFORTS
            .iter()
            .copied()
            .filter(|e| levels.iter().any(|l| l == e))
            .collect(),
        None => STANDARD_EFFORTS.to_vec(),
    }
}

/// `effort` as `model` takes it: itself when the model has that level,
/// else the next one up it has (DeepSeek: medium is high, xhigh is max),
/// else its highest (ultra on Claude is max). Empty for a model without
/// effort levels: requests for it then go without one.
pub fn effort_for(model: &str, effort: &str) -> String {
    let levels = efforts(model);
    if levels.contains(&effort) {
        return effort.to_string();
    }
    let rank = |e: &str| EFFORTS.iter().position(|x| *x == e);
    let want = rank(effort).unwrap_or_else(|| rank("medium").unwrap_or(0));
    let up = levels.iter().find(|l| rank(l).is_some_and(|r| r >= want));
    up.or(levels.last())
        .map_or(String::new(), |l| l.to_string())
}

/// Where a revert goes back to: everything from there on is removed.
#[derive(Clone, Debug, PartialEq)]
pub enum RevertTo {
    /// Before block `block` of message `msg`, which must still be that
    /// block (as the user saw it). A user message keeps its earlier blocks
    /// (tool results); a reply keeps its earlier blocks, and the results of
    /// the calls among them.
    Block(usize, usize, Value),
    /// Back to the first `n` messages: before the reply streaming in.
    End(usize),
}

#[derive(Default)]
pub struct Live {
    pub busy: bool,
    pub(crate) external: Option<Arc<crate::external_worker::Run>>,
    /// For a conversation on another computer (`peer`): how it is there.
    peer: peer::Mirrored,
    external_prompt: Option<String>,
    /// The pass (`cumulative_pass_nr`) the transcript was last drawn in: a
    /// delta streaming in while it isn't shown asks for no frame.
    pub drawn: u64,
    /// The viewport that drew it (a side chat has its own pass counter).
    pub drawn_viewport: Option<eframe::egui::ViewportId>,
    /// When the transcript was last drawn, and the first message its view
    /// showed then: what `forget_messages` keeps of it while it is shown.
    pub shown: Option<(Instant, usize)>,
    pub status: String,
    /// The tokens the model wrote this turn: in its replies before, and in
    /// the one streaming in (`Worker::count_tokens`).
    pub(crate) tokens: (u64, u64),
    /// The assistant reply streaming in right now.
    pub blocks: Vec<Value>,
    /// The results of its tool calls that started while it streamed in and
    /// are done (`tool_calls::Batch`): held back from the transcript till
    /// the reply is in it (None when not holding).
    pub early: Option<Vec<Value>>,
    /// User messages waiting for the agent to finish what it is doing.
    pub queued: Vec<Queued>,
    next_queued: u64,
    /// Task notifications waiting to be sent, with the task they are about.
    pub notes: Vec<(u64, String)>,
    /// Tasks whose exit the model has already seen (via TASK_GET_NEW_OUTPUT
    /// or TASK_DELETE), so a notification about it would only be stale.
    pub reported: BTreeSet<u64>,
    pub error: Option<String>,
    /// A smart-context summary is being written in the background.
    pub compacting: bool,
    /// When and at what context size the last summary failed, and how long
    /// to wait before trying again (unless the context grows a tenth meanwhile).
    rolling_failed: Option<(Instant, u64, Duration)>,
    /// Quick compacted the conversation's thread (`quick::compact`): the
    /// next count of it says whether that brought it under the trigger.
    pub quick_compacted: bool,
    /// /goal and /effort commands waiting for the next request.
    pub commands: Vec<Command>,
    /// Questions from ASK, waiting for the user's answers.
    pub ask: Option<Ask>,
    /// A revert the user asked for (see `RevertTo`). The worker applies it
    /// once it has stopped.
    pub revert: Option<RevertTo>,
    /// How many reverts were applied: a summary begun before one is dropped.
    pub reverts: u64,
    /// The goal was resumed while idle: the worker sends the "carry on"
    /// the pause held back, if the model's turn ended with the goal open.
    goal_resume: bool,
    /// The main session stopped this subagent (AGENT_STOP): the turn's end
    /// isn't reported back to it.
    quiet_stop: bool,
    /// A swarm member asked to sleep on the board (SWARM wait): the turn
    /// ends once the calls' results are in (`agent::swarm`).
    park: bool,
    /// A request to the model is under way (sent, its reply not all in).
    pub requesting: bool,
    /// The user paused during a request: the pause starts when the request
    /// ends, so the reply paid for isn't thrown away (`request_pause`).
    pub pause_queued: bool,
    /// Ultrapause: everything stops at once. Running commands are killed,
    /// waits end, and the session is paused until resumed.
    pub ultra: bool,
    /// The ultrapause is Oak closing with the background tasks left
    /// running (`ultrapause_keeping_tasks`): a TASK wait doesn't end, so it
    /// carries on at the next start.
    closing: bool,
    /// Paused, the worker is holding its next request (`hold_while_paused`,
    /// or a usage-limit wait while paused): nothing runs.
    held: bool,
    /// Tool calls running, and how many of them only wait (ASK, TASK_WAIT,
    /// AGENT_WAIT): a paused session sitting in nothing but waits counts as
    /// paused, as it does no work until resumed.
    tools: usize,
    waiting: usize,
    /// Its phase (`pulse`) and since when (ms since 1970).
    phase_at: (&'static str, i64),
    /// Answers to questions asked during a goal (`ANSWERS_TAG` messages in
    /// `Conversation::inbox`) handed to the Quick turn running meanwhile, as
    /// a typed message is (`Worker::steer_quick`): its steer id, the text,
    /// and whether Quick took it in (then it joins the transcript where
    /// Quick read it, `absorb_notices`, and no request sends it again).
    steered_answers: Vec<(u64, String, bool)>,
}

/// Counts a tool call in `Live::tools` while it runs (a wait also in
/// `Live::waiting`, around its waiting).
struct Running<'a> {
    live: &'a Mutex<Live>,
    wait: bool,
}

impl<'a> Running<'a> {
    fn new(live: &'a Mutex<Live>, wait: bool) -> Running<'a> {
        let mut l = live.lock().unwrap();
        if wait {
            l.waiting += 1;
        } else {
            l.tools += 1;
        }
        Running { live, wait }
    }
}

impl Live {
    /// What the session is doing, in a word, for plugins
    /// (`oak_sdk::host::Doing::phase`), and the tool it is on ("" when none).
    pub fn plugin_phase(&self) -> (&'static str, String) {
        // The blocks are Oak's own (`reasoning`, `text`, `tool_call`), not
        // a provider's.
        let last_tool = || {
            self.blocks
                .iter()
                .rev()
                .find(|b| b["type"] == "tool_call")
                .and_then(|b| b["name"].as_str())
                .unwrap_or("")
                .to_string()
        };
        if !self.busy {
            return ("idle", String::new());
        }
        if self.status.starts_with("Waiting for the usage limit") {
            return ("limit", String::new());
        }
        if self.status.starts_with("Retry") {
            return ("retrying", String::new());
        }
        if self.tools > 0 {
            return (
                "tool",
                self.status
                    .strip_prefix("Running ")
                    .unwrap_or(&last_tool())
                    .to_string(),
            );
        }
        if self.waiting > 0 || self.waits_for_answers() {
            return (
                "waiting",
                self.status
                    .strip_prefix("Running ")
                    .unwrap_or("")
                    .to_string(),
            );
        }
        if self.compacting && !self.requesting {
            return ("compacting", String::new());
        }
        match self.blocks.last().and_then(|b| b["type"].as_str()) {
            Some("reasoning") => ("thinking", String::new()),
            Some("text") => ("writing", String::new()),
            Some("tool_call") => ("tool", last_tool()),
            _ => ("requesting", String::new()),
        }
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        let mut l = self.live.lock().unwrap();
        if self.wait {
            l.waiting = l.waiting.saturating_sub(1);
        } else {
            l.tools = l.tools.saturating_sub(1);
        }
    }
}

impl Live {
    /// Whether a pause has taken hold: paused, no pause waiting for a
    /// request, and the worker idle, holding, or only waiting on something.
    pub fn pause_settled(&self, paused: bool) -> bool {
        paused
            && !self.pause_queued
            && (!self.busy || self.held || (self.tools > 0 && self.tools <= self.waiting))
    }

    /// Whether a pause is under way but hasn't taken hold yet.
    pub fn pausing(&self, paused: bool) -> bool {
        (paused || self.pause_queued) && !self.pause_settled(paused)
    }

    /// Takes the queued messages that are ready to send, leaving held ones.
    fn take_queued(&mut self) -> Vec<Queued> {
        let (ready, held): (Vec<Queued>, Vec<Queued>) = std::mem::take(&mut self.queued)
            .into_iter()
            .partition(|q| !q.held);
        self.queued = held;
        ready
    }

    /// Queued messages that will be sent when the agent is free.
    pub fn ready_count(&self) -> usize {
        self.queued.iter().filter(|q| !q.held).count()
    }

    /// The id for a new queued message.
    fn next_queued_id(&mut self) -> u64 {
        self.next_queued += 1;
        self.next_queued
    }

    /// Whether the turn waits for the user's answers to ASK (asked without
    /// an active goal); questions asked during a goal don't hold it.
    pub fn waits_for_answers(&self) -> bool {
        self.ask.as_ref().is_some_and(|a| !a.background)
    }
}

/// The questions of an ASK call and the user's answers so far. The UI fills
/// in `picked` and `other` and sets `sent` (or `skipped`); the worker reads
/// them then. Asked while a goal is active (`background`), no turn waits
/// for them: the questions are kept with the conversation
/// (`Conversation::pending_ask`) and the answers go to the model as a
/// message (`Session::answer_questions`).
pub struct Ask {
    pub questions: Vec<Question>,
    /// Per question, per option: picked or not.
    pub picked: Vec<Vec<bool>>,
    /// Per question: the user's own answer, and whether it is chosen.
    pub other: Vec<(String, bool)>,
    pub sent: bool,
    /// The user skipped the questions without answering.
    pub skipped: bool,
    /// Asked while a goal was active: the model carries on meanwhile.
    pub background: bool,
}

pub struct Question {
    pub text: String,
    pub options: Vec<String>,
    /// Per option, what it means (empty for none): an option may be given
    /// as `{"label", "description"}`, as Quick's decision cards are.
    pub descriptions: Vec<String>,
    pub multiple: bool,
}

impl Ask {
    /// The questions of an ASK input, or why they can't be asked.
    pub fn new(input: &Value) -> Result<Ask, String> {
        let qs = input["questions"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if qs.is_empty() || qs.len() > 6 {
            return Err("Ask 1 to 6 questions.".into());
        }
        let mut questions = vec![];
        for q in qs {
            let text = q["question"].as_str().unwrap_or("").trim().to_string();
            if text.is_empty() {
                return Err("Each question needs a `question` text.".into());
            }
            let (options, descriptions): (Vec<String>, Vec<String>) = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| {
                    let label = o.as_str().or(o["label"].as_str())?.trim().to_string();
                    let about = o["description"].as_str().unwrap_or("").trim().to_string();
                    (!label.is_empty()).then_some((label, about))
                })
                .unzip();
            if options.len() > 10 {
                return Err("At most 10 options per question.".into());
            }
            questions.push(Question {
                text,
                options,
                descriptions,
                multiple: q["multiple"].as_bool().unwrap_or(false),
            });
        }
        Ok(Ask {
            picked: questions
                .iter()
                .map(|q| vec![false; q.options.len()])
                .collect(),
            other: questions.iter().map(|_| (String::new(), false)).collect(),
            questions,
            sent: false,
            skipped: false,
            background: false,
        })
    }

    /// The questions as the model asked them, numbered, one per line.
    pub fn listed(&self) -> String {
        self.questions
            .iter()
            .enumerate()
            .map(|(i, q)| format!("{}. {}\n", i + 1, q.text))
            .collect()
    }

    /// Whether these are the questions of ASK input `input`.
    pub fn same_questions(&self, input: &Value) -> bool {
        Ask::new(input).is_ok_and(|a| {
            a.questions
                .iter()
                .map(|q| &q.text)
                .eq(self.questions.iter().map(|q| &q.text))
        })
    }

    /// The message that brings the model the user's answers to questions
    /// asked during a goal (or says they skipped them), with the questions.
    pub fn answers_message(&self) -> String {
        if self.sent {
            format!(
                "{ANSWERS_TAG}The user answered the questions you asked with ASK:\n{}</ask-answers>",
                self.answers()
            )
        } else {
            format!(
                "{ANSWERS_TAG}The user skipped the questions you asked with ASK, without answering them:\n{}</ask-answers>",
                self.listed()
            )
        }
    }

    /// Whether question `i` has an answer.
    pub fn answered(&self, i: usize) -> bool {
        self.picked[i].iter().any(|&p| p) || (self.other[i].1 && !self.other[i].0.trim().is_empty())
    }

    pub fn ready(&self) -> bool {
        (0..self.questions.len()).all(|i| self.answered(i))
    }

    /// Picks option `o` of question `i` (or the Other answer, for `None`).
    /// A single-choice question keeps only that one.
    pub fn pick(&mut self, i: usize, o: Option<usize>) {
        let multiple = self.questions[i].multiple;
        let now = match o {
            Some(o) => !self.picked[i][o],
            None => !self.other[i].1,
        };
        if !multiple && now {
            self.picked[i].iter_mut().for_each(|p| *p = false);
            self.other[i].1 = false;
        }
        match o {
            Some(o) => self.picked[i][o] = now,
            None => self.other[i].1 = now,
        }
    }

    /// The answers, for the model.
    pub fn answers(&self) -> String {
        let mut out = String::new();
        for (i, q) in self.questions.iter().enumerate() {
            let mut picks: Vec<String> = q
                .options
                .iter()
                .zip(&self.picked[i])
                .filter(|(_, p)| **p)
                .map(|(o, _)| o.clone())
                .collect();
            let (other, on) = &self.other[i];
            if *on && !other.trim().is_empty() {
                picks.push(format!("Other: {}", other.trim()));
            }
            out += &format!("{}. {}\n   Answer: {}\n", i + 1, q.text, picks.join("; "));
        }
        out
    }
}

#[derive(Clone)]
pub struct Session {
    pub conv: Arc<store::Shared>,
    pub live: Arc<Mutex<Live>>,
    interrupt: Arc<AtomicBool>,
    /// Mirrors `Conversation::paused`, for the worker to check cheaply.
    paused: Arc<AtomicBool>,
    /// Deleted (AGENT_DELETE): everything the worker does stops, and it ends.
    deleted: Arc<AtomicBool>,
    /// The last turn is to be answered: the worker takes up a transcript
    /// that ends in the user's message (a conversation just opened, or one
    /// a plugin asks to resume).
    resume: Arc<AtomicBool>,
    wake: Sender<()>,
    /// The session's background tasks, shared with its worker (the UI
    /// lists them).
    pub tasks: Arc<Tasks>,
    /// Starts the worker thread the first time the session has something
    /// to do (`ensure_worker`). None once it was started (or when a test
    /// runs the `Worker` itself).
    start: Arc<Mutex<Option<Starter>>>,
}

/// How a session's worker thread starts: `Worker::run` captured in a
/// closure until the session first wakes.
type Starter = Box<dyn FnOnce() + Send>;

/// A queued user message. A held one is being edited in the UI, so it
/// stays in the queue (in its place) and is not sent until released.
#[derive(Clone)]
pub struct Queued {
    pub id: u64,
    pub text: String,
    /// Attached images, as content blocks.
    pub images: Vec<Value>,
    pub held: bool,
    /// Handed to the Quick turn running meanwhile (`mid_turn`), which takes
    /// it in at its next step; still queued until Quick says it did, then
    /// it joins the transcript where Quick read it, marked so that no request
    /// sends it again (`quick::STEERED_KEY`).
    pub steered: bool,
}

impl Queued {
    /// The message's content blocks: images first, as the API suggests.
    fn content(self) -> Vec<Value> {
        // (Each image with the note of where its copy is.)
        let mut c = crate::images::with_copies(self.images);
        if self.steered {
            for n in c.iter_mut().filter(|b| crate::images::is_copy_note(b)) {
                n[crate::quick::STEERED_KEY] = json!(true);
            }
        }
        if !self.text.trim().is_empty() {
            let mut b = oak::text(&self.text);
            if self.steered {
                b[crate::quick::STEERED_KEY] = json!(true);
            }
            c.push(b);
        }
        c
    }

    fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.images.is_empty()
    }
}

/// A pause that was waiting for a request when OAK closed holds: the
/// conversation starts paused. True when it changed.
fn hold_queued_pause(conv: &mut Conversation) -> bool {
    let queued = std::mem::take(&mut conv.pause_queued);
    conv.paused |= queued;
    queued
}

/// A REQUEST_ASK an older Oak left waiting for the user: it is gone, and
/// the model is told so (and to ASK instead) with its next request. (One
/// the user accepted needs nothing: the model was told it may ASK, and it
/// can.) True when it changed.
fn retire_request_ask(conv: &mut Conversation) -> bool {
    let about = std::mem::take(&mut conv.ask_request);
    let granted = std::mem::take(&mut conv.ask_granted);
    if !about.is_empty() {
        conv.inbox.push(request_ask_retired(&about));
    }
    !about.is_empty() || granted
}

impl Session {
    pub fn start(conv: Conversation, ctx: eframe::egui::Context) -> Session {
        let tasks = Tasks::open(&conv.id);
        Session::start_with(conv, ctx, tasks)
    }

    /// `start`, with the conversation's tasks already read (`Tasks::open`:
    /// at Oak's start, for every conversation at once, on every core).
    pub fn start_with(
        mut conv: Conversation,
        ctx: eframe::egui::Context,
        tasks: Arc<Tasks>,
    ) -> Session {
        // One on another computer: nothing of it runs here.
        if conv.peer.is_some() {
            return Session::start_mirror(conv, ctx, tasks);
        }
        let hosted = conv.from.is_some();
        // Closed while a tool ran: its call has no result, which the API
        // refuses, so it gets one saying so. But a TASK wait on a task Oak
        // still knows carries on (`Worker::carry_on_waits`): its result
        // comes when it ends, as it would have without the restart.
        let mut recovered_external = false;
        if let Some(meta) = &mut conv.external
            && meta.last == crate::external_worker::Status::Running
        {
            meta.last = crate::external_worker::Status::Cancelled;
            conv.limit_wait = None;
            conv.inbox.clear();
            conv.paused = false;
            conv.pause_queued = false;
            tasks.kill_all();
            recovered_external = true;
        }
        let (mut changed, waits) =
            answer_lost_calls_but(&mut conv, |call| !recovered_external && waits_on_known_task(call, &tasks));
        changed |= carry_waits(&mut conv, &waits, tasks.closed_ms(), api::now_ms());
        changed |= hold_queued_pause(&mut conv);
        changed |= retire_request_ask(&mut conv);
        // Paused when OAK closed, with the transcript ending in a user turn
        // (tool results or a message the model hasn't answered): the turn
        // carries on once the session is resumed, as it would have without
        // the restart.
        let has_waits = !waits.is_empty();
        let resume = conv.paused && !recovered_external;
        if changed || recovered_external {
            conv.save();
        }
        // (A copy of a running session's conversation gets watchers of its own.)
        conv.meters.iter_mut().for_each(|m| m.watched = false);
        // Questions asked during a goal wait for the user again.
        let pending = Ask::new(&conv.pending_ask).ok().map(|a| Ask {
            background: true,
            ..a
        });
        let (s, w) = Session::with_worker(conv, ctx, resume, tasks);
        s.live.lock().unwrap().ask = pending;
        *w.open_waits.lock().unwrap() = waits;
        // Rewrites left unfinished when OAK closed carry on; progress meters
        // run again, each when it is next due.
        crate::rewrites::start(&s.conv, &w.ctx);
        crate::progress::watch(&s.conv, &w.ctx);
        // Tasks left running when OAK closed report their end again.
        let revived = w.watch_revived();
        // Start its worker now only when it has something to do; an idle
        // conversation's thread starts when it is first woken (`wake`).
        // (Paused conversations wait to be unpaused, which wakes it.)
        let (inbox, beats, limit) = {
            let c = s.conv.lock().unwrap();
            (!c.inbox.is_empty(), !c.heartbeats.is_empty(), c.limit_wait.is_some())
        };
        let start_now = has_waits || revived || inbox || beats || limit;
        let id = s.conv.lock().unwrap().id.clone();
        if start_now {
            std::thread::spawn(move || w.run());
        } else {
            *s.start.lock().unwrap() = Some(Box::new(move || w.run()));
        }
        SESSIONS.lock().unwrap().insert(id, s.clone());
        if hosted {
            peer::host(&s);
        }
        s
    }

    /// A session for `conv` and the worker sharing its state, not running yet.
    fn with_worker(
        conv: Conversation,
        ctx: eframe::egui::Context,
        resume: bool,
        tasks: Arc<Tasks>,
    ) -> (Session, Worker) {
        // A compaction Quick made before Oak restarted: the thread's next
        // message still opens with Oak's briefing.
        if let Some(t) = &conv.rolling.quick_rebrief {
            crate::quick::rebrief(t);
        }
        let (wake, wake_rx) = channel();
        let s = Session {
            paused: Arc::new(AtomicBool::new(conv.paused)),
            conv: Arc::new(store::Shared::new(conv)),
            live: Arc::default(),
            interrupt: Arc::default(),
            deleted: Arc::default(),
            resume: Arc::new(AtomicBool::new(resume)),
            wake: wake.clone(),
            tasks,
            start: Arc::new(Mutex::new(None)),
        };
        let w = Worker {
            conv: s.conv.clone(),
            live: s.live.clone(),
            interrupt: s.interrupt.clone(),
            paused: s.paused.clone(),
            deleted: s.deleted.clone(),
            resume: s.resume.clone(),
            wake_rx: Mutex::new(wake_rx),
            wake,
            tasks: s.tasks.clone(),
            ctx,
            last_request: Mutex::new(None),
            thread: Mutex::new(None),
            warm: Mutex::new(None),
            marks: Mutex::default(),
            files: Mutex::default(),
            open_waits: Mutex::default(),
            newest_task: Mutex::default(),
        };
        (s, w)
    }

    /// Starts the worker thread if it hasn't been started yet.
    fn ensure_worker(&self) {
        let starter = self.start.lock().unwrap().take();
        if let Some(start) = starter {
            std::thread::spawn(start);
        }
    }

    /// Wakes the worker, to look at what changed (starting it if needed).
    fn wake(&self) {
        self.ensure_worker();
        let _ = self.wake.send(());
    }

    /// A message from another session (`agent_message`): it goes with this
    /// session's next request, even in the middle of a turn, and wakes it
    /// if it is idle.
    pub(crate) fn deliver(&self, text: String) {
        let mut c = self.conv.lock().unwrap();
        c.inbox.push(text);
        c.save();
        drop(c);
        self.live.lock().unwrap().error = None;
        self.wake();
    }

    /// The user sent (or skipped) the answers to questions the model asked
    /// during a goal (`Ask::background`, taken out of `Live::ask`): the
    /// model gets the questions and answers together with its next request
    /// (even in the middle of a turn), and an idle session wakes for them.
    /// Questions a newer ASK replaced meanwhile are dropped.
    pub fn answer_questions(&self, a: Ask) {
        if self.answer_there(&a) {
            return;
        }
        let mut c = self.conv.lock().unwrap();
        if !a.same_questions(&c.pending_ask) {
            return;
        }
        c.pending_ask = Value::Null;
        drop(c);
        self.deliver(a.answers_message());
    }

    /// Deletes the session (AGENT_DELETE, or Delete conversation on Home):
    /// whatever it is doing stops without a report back, its background
    /// tasks are killed, its worker ends, and its conversation file is
    /// removed. The app drops it (`take_deleted`).
    pub(crate) fn delete(&self) {
        self.interrupt_external();
        let id = {
            let mut c = self.conv.lock().unwrap();
            c.deleted = true;
            c.id.clone()
        };
        self.unlink_peer();
        self.live.lock().unwrap().quiet_stop = true;
        self.deleted.store(true, Ordering::SeqCst);
        // This path is also used by AGENT_DELETE, without the GUI's
        // delete_transcript hook: stop pending/private Blender here too.
        crate::approval::end(&id);
        crate::skydive::deactivate(&id);
        crate::mcp::blender_run::end(&id);
        #[cfg(any(windows, target_os = "linux"))]
        crate::window_tool::end(&id);
        self.tasks.kill_all();
        self.tasks.forget();
        self.wake();
        SESSIONS.lock().unwrap().remove(&id);
        crate::store::remove_conversation(&id);
        DELETED.lock().unwrap().push(id);
    }

    /// What the session is doing, for AGENT_LIST: working, idle or paused.
    fn state(&self) -> String {
        if self.paused.load(Ordering::SeqCst) {
            return "paused".into();
        }
        let waiting = !self.conv.lock().unwrap().inbox.is_empty();
        let l = self.live.lock().unwrap();
        if l.busy {
            if l.status.is_empty() {
                "working".into()
            } else {
                format!("working ({})", l.status.to_lowercase())
            }
        } else if waiting || l.ready_count() > 0 {
            "starting on new messages".into()
        } else if l.error.is_some() {
            "idle (its last turn ended with an error)".into()
        } else {
            "idle".into()
        }
    }

    /// Reverts the conversation to before block `block` of message `msg`
    /// (`was` is that block, as the user saw it): it and everything after it
    /// are removed. Only the conversation goes back; files stay as they are.
    /// Whatever OAK is doing stops first.
    pub fn revert(&self, msg: usize, block: usize, was: Value) {
        self.rewind(RevertTo::Block(msg, block, was));
    }

    /// Reverts the conversation to `to`, mid-turn too: what OAK is doing
    /// stops first, then everything from that point on is removed. Only
    /// the conversation goes back; files stay as they are.
    pub fn rewind(&self, to: RevertTo) {
        self.interrupt_external();
        self.live.lock().unwrap().revert = Some(to);
        self.interrupt.store(true, Ordering::SeqCst);
        self.wake();
    }

    pub fn send(&self, text: String, images: Vec<Value>) {
        self.send_queued(text, images);
    }

    /// `send`, giving the message's id in the queue.
    fn send_queued(&self, text: String, images: Vec<Value>) -> u64 {
        let mut l = self.live.lock().unwrap();
        let id = l.next_queued_id();
        l.queued.push(Queued {
            id,
            text,
            images,
            held: false,
            steered: false,
        });
        l.error = None;
        drop(l);
        self.wake();
        id
    }

    /// Takes a message out of the queue unsent (or cancels a Quick steer
    /// that hasn't been ingested yet).
    pub fn unqueue(&self, id: u64) {
        self.live
            .lock()
            .unwrap()
            .queued
            .retain(|q| q.id != id || (q.steered && !crate::quick::turn::cancel_steer(id)));
    }

    /// Holds a queued message for editing. False if it was already ingested.
    pub fn hold(&self, id: u64) -> bool {
        let mut l = self.live.lock().unwrap();
        let Some(q) = l.queued.iter_mut().find(|q| q.id == id) else {
            return false;
        };
        if q.steered && !crate::quick::turn::cancel_steer(id) {
            return false;
        }
        q.steered = false;
        q.held = true;
        true
    }

    /// Releases a held message, with new text if it was edited (empty text
    /// removes it).
    pub fn release(&self, id: u64, text: Option<String>) {
        let mut l = self.live.lock().unwrap();
        if let Some(q) = l.queued.iter_mut().find(|q| q.id == id) {
            q.held = false;
            if let Some(t) = text {
                q.text = t;
            }
        }
        l.queued.retain(|q| !q.is_empty());
        drop(l);
        self.wake();
    }

    /// Says the conversation's last turn is to be answered: the worker
    /// takes up a transcript that ends in the user's message (a
    /// conversation just opened, or one whose turn a plugin wants run).
    pub fn resume_next(&self) {
        self.resume.store(true, Ordering::SeqCst);
        self.wake();
    }

    pub fn interrupt(&self) {
        if !self.interrupt_external() {
            self.interrupt.store(true, Ordering::SeqCst);
            self.wake();
        }
    }

    /// Pauses or resumes the session. Paused, nothing is sent: a reply
    /// streaming in is dropped (its request goes again on resume, so the
    /// model sees no trace of the pause), a running tool finishes, and
    /// messages, notifications and heartbeats wait. Either way a queued
    /// pause (`request_pause`) is done with.
    pub fn set_paused(&self, on: bool) {
        {
            let mut l = self.live.lock().unwrap();
            l.pause_queued = false;
            if !on {
                l.ultra = false;
                l.closing = false;
            }
        }
        self.paused.store(on, Ordering::SeqCst);
        let mut c = self.conv.lock().unwrap();
        c.paused = on;
        c.pause_queued = false;
        c.save();
        drop(c);
        self.wake();
    }

    /// The pause button: with a request under way, the pause waits for it
    /// to end (pausing mid-reply throws away tokens already paid for), so
    /// the session pauses before its next request; otherwise it pauses
    /// now. True when the pause was queued.
    pub fn request_pause(&self) -> bool {
        let mut l = self.live.lock().unwrap();
        if l.requesting {
            l.pause_queued = true;
            drop(l);
            // (Saved, so that it outlasts OAK closing before it takes hold.)
            let mut c = self.conv.lock().unwrap();
            c.pause_queued = self.live.lock().unwrap().pause_queued;
            c.save();
            return true;
        }
        drop(l);
        self.set_paused(true);
        false
    }

    /// The ultrapause button: everything stops now. The reply streaming in
    /// is dropped (its request goes again on resume), running commands
    /// and the session's background tasks are killed, and tools waiting
    /// on something (a search, a fetch, a question, a task) give up. The
    /// model learns what was killed from those tools' results once the
    /// session is resumed.
    pub fn ultrapause(&self) {
        self.interrupt_external();
        self.live.lock().unwrap().ultra = true;
        self.tasks.kill_all();
        self.set_paused(true);
    }

    /// Ultrapause for closing OAK with the background tasks left running:
    /// all else stops at once, but a TASK wait, which carries on at the
    /// next start (its task keeps running meanwhile).
    pub fn ultrapause_keeping_tasks(&self) {
        if self.interrupt_external() {
            self.tasks.kill_all();
        }
        {
            let mut l = self.live.lock().unwrap();
            l.ultra = true;
            l.closing = true;
        }
        self.set_paused(true);
    }

    /// A pause waits for the request under way to end.
    pub fn pause_queued(&self) -> bool {
        self.live.lock().unwrap().pause_queued
    }

    /// Paused, or a pause queued: what the pause button shows as on.
    pub fn pause_on(&self) -> bool {
        self.paused.load(Ordering::SeqCst) || self.pause_queued()
    }

    /// The pause has taken hold (`Live::pause_settled`).
    pub fn pause_settled(&self) -> bool {
        let paused = self.paused.load(Ordering::SeqCst);
        self.live.lock().unwrap().pause_settled(paused)
    }

    /// A pause is under way but hasn't taken hold yet.
    pub fn pausing(&self) -> bool {
        let paused = self.paused.load(Ordering::SeqCst);
        self.live.lock().unwrap().pausing(paused)
    }

    /// Doing something the user would lose by closing OAK: working (or
    /// pausing), or messages waiting to go. Settled pauses and idle
    /// sessions aren't, nor is one on another computer, which carries on.
    pub fn active(&self) -> bool {
        if self.conv.lock().unwrap().peer.is_some() {
            return false;
        }
        let paused = self.paused.load(Ordering::SeqCst);
        let waiting = !paused && !self.conv.lock().unwrap().inbox.is_empty();
        let l = self.live.lock().unwrap();
        if paused || l.pause_queued {
            return !l.pause_settled(paused);
        }
        l.busy || waiting || l.ready_count() > 0
    }

    /// The conversation ids of the subagents this session started.
    pub fn agent_convs(&self) -> Vec<String> {
        self.conv
            .lock()
            .unwrap()
            .agents
            .iter()
            .map(|a| a.conv.clone())
            .collect()
    }

    /// Whether this session is a subagent.
    pub fn is_agent(&self) -> bool {
        self.conv.lock().unwrap().parent.is_some()
    }

    /// Pauses or resumes the goal's auto-continue. The goal stays in the
    /// model's context either way, and the model isn't told. Resumed while
    /// OAK is idle after a reply, the "carry on" the pause held back is
    /// sent now.
    pub fn set_goal_paused(&self, on: bool) {
        let mut c = self.conv.lock().unwrap();
        if c.goal_paused == on {
            return;
        }
        c.goal_paused = on;
        c.save();
        drop(c);
        let mut l = self.live.lock().unwrap();
        l.goal_resume = !on && !l.busy;
        drop(l);
        self.wake();
    }

    /// Queues a /goal, /effort or model change for the next request.
    /// Replaces the conversation's fallbacks (the session box's list), saved
    /// at once. The next failure reads them; nothing is sent.
    pub fn set_fallbacks(&self, list: Vec<store::Fallback>) {
        let mut c = self.conv.lock().unwrap();
        if c.external.is_none() && c.peer.is_none() && c.fallbacks != list {
            c.fallbacks = list;
            c.save();
        }
    }

    pub fn command(&self, cmd: Command) {
        if !matches!(cmd, Command::Effort(_)) && self.conv.lock().unwrap().external.is_some() {
            return;
        }
        let mut l = self.live.lock().unwrap();
        l.commands.push(cmd);
        if l.external.is_none() {
            l.error = None;
        }
        drop(l);
        self.wake();
    }

    /// The user stopped one of the model's heartbeats.
    pub fn stop_heartbeat(&self, id: u64) {
        self.forget(
            |c| {
                let before = c.heartbeats.len();
                c.heartbeats.retain(|h| h.id != id);
                c.heartbeats.len() != before
            },
            format!("heartbeat {id} stopped"),
        );
    }

    /// The user removed one of the model's progress meters.
    pub fn remove_meter(&self, id: u64) {
        self.forget(
            |c| {
                let before = c.meters.len();
                c.meters.retain(|m| m.id != id);
                c.meters.len() != before
            },
            format!("progress meter {id} removed"),
        );
    }

    /// Drops something the model set up (`remove` says whether it was
    /// there), and puts a line in the transcript if it was.
    fn forget(&self, remove: impl FnOnce(&mut Conversation) -> bool, text: String) {
        let mut c = self.conv.lock().unwrap();
        if !remove(&mut c) {
            return;
        }
        add_mark(
            &mut c,
            MarkKind::Heartbeat,
            text,
            String::new(),
            api::now_ms(),
        );
        c.save();
    }
}

struct Worker {
    conv: Arc<store::Shared>,
    live: Arc<Mutex<Live>>,
    interrupt: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    deleted: Arc<AtomicBool>,
    /// (In a Mutex so tools can run on several threads at once.)
    wake_rx: Mutex<Receiver<()>>,
    wake: Sender<()>,
    tasks: Arc<Tasks>,
    ctx: eframe::egui::Context,
    /// The last chat request sent: its body, how many transcript messages it
    /// carried, and the summary cut it was built on.
    last_request: Mutex<Option<(oak::Request, usize, usize, i64)>>,
    /// Where the server's copy of the conversation stands, with server-side
    /// threads on (`api::threads`): set after each complete reply.
    thread: Mutex<Option<api::Thread>>,
    /// The last main request, while its five-minute cache may be kept warm
    /// (`keep_warm`); and whether keep-alive gave up on it (a ping missed
    /// the cache or failed).
    warm: Mutex<Option<(oak::Request, bool)>>,
    /// Command lines for the transcript, added once a reply shows the
    /// request carrying them got through.
    marks: Mutex<Vec<(MarkKind, String, String)>>,
    /// The files the model read, wrote or edited, as it last saw them.
    files: Mutex<changes::Tracked>,
    /// The last turn is to be answered (see `Session::resume`).
    resume: Arc<AtomicBool>,
    /// TASK calls whose wait Oak closed on: they run again first thing, for
    /// what was left of their timeout (`carry_on_waits`).
    open_waits: Mutex<Vec<Value>>,
    /// The task started last in the reply whose calls run now (`Batch`):
    /// the one TASK wait and output mean without an `id`, which a call made
    /// in the same reply as the TASK new can't know.
    newest_task: Mutex<Option<u64>>,
}

enum Reply {
    Done(Vec<Value>, String, Usage),
    Interrupted,
    /// Dropped for a pause: send the same request again on resume.
    Paused,
    /// The usage limit was reached; it resets then (ms since 1970).
    Limited(i64),
    Failed(String),
}

/// Token counts the API reported for one request.
#[derive(Clone, Copy, Default)]
struct Usage {
    /// The whole prompt: fresh, cache-written and cache-read input.
    prompt: u64,
    output: u64,
    input: u64,
    cache_read: u64,
    write: u64,
}

impl Usage {
    fn read(&mut self, u: &oak::Usage) {
        self.prompt = self.prompt.max(u.prompt());
        self.output = self.output.max(u.output);
        self.input = self.input.max(u.input);
        self.cache_read = self.cache_read.max(u.cache_read);
        self.write = self.write.max(u.write);
    }
}

/// Adds `s` to block `b`'s string at `key`.
fn append(b: &mut Value, key: &str, s: &str) {
    match b.get_mut(key) {
        Some(Value::String(old)) => old.push_str(s),
        _ => b[key] = json!(s),
    }
}

/// How long after its transcript was last drawn a conversation keeps the
/// messages its view had read (`forget_messages`).
const SHOWN_HOLD: Duration = Duration::from_secs(600);

/// Lets go of the messages a conversation holds that nothing needs (they
/// are read from its file again when they are): all of them once its
/// transcript hasn't been shown for a while, else those well above its
/// view, keeping the last ones. Not while it works (its requests send
/// them), nor what isn't on disk as it is yet.
pub(crate) fn forget_messages(conv: &store::Shared, live: &Mutex<Live>) {
    let Ok(l) = live.try_lock() else { return };
    if l.busy {
        return;
    }
    let shown = l
        .shown
        .filter(|(at, _)| at.elapsed() < SHOWN_HOLD)
        .map(|(_, m)| m);
    drop(l);
    let Some(mut c) = conv.try_lock() else { return };
    match shown {
        None => {
            if c.messages.unloadable() {
                c.messages.unload();
            }
        }
        Some(first) => {
            let k = first
                .saturating_sub(2 * store::WINDOW_MIN)
                .min(c.messages.tail_start());
            // (Only enough to be worth reading again.)
            if c.messages
                .forgettable(k)
                .is_some_and(|k| k >= c.messages.base() + store::WINDOW_MIN)
            {
                c.messages.forget_before(k);
            }
        }
    }
}

/// Whether the transcript ends in a message of `role`.
fn last_is(c: &Conversation, role: &str) -> bool {
    c.messages.last().is_some_and(|m| m["role"] == role)
}

/// The text of the model's last reply, if the transcript ends in one.
pub(crate) fn reply_text(c: &Conversation) -> Option<String> {
    let m = c.messages.last().filter(|m| m["role"] == "assistant")?;
    let texts: Vec<&str> = m["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    Some(texts.join("\n\n"))
}

/// A benchmark timeline event for conversation `conv` (`OAK_BENCH_LOG`).
fn bench(conv: &store::Shared, ev: &str, extra: Value) {
    if crate::bench::on() {
        let id = conv.lock().unwrap().id.clone();
        crate::bench::log(&id, ev, extra);
    }
}

/// Milliseconds since `t`, for the benchmark timeline.
fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Puts a line at the transcript's end: `text` for the user, `sent` what
/// the model was sent with it (empty for none).
fn add_mark(
    c: &mut Conversation,
    kind: MarkKind,
    text: String,
    sent: String,
    time: i64,
) -> &mut Mark {
    let at = c.messages.len();
    c.marks.push(Mark {
        sent,
        ..Mark::new(at, kind, text, time)
    });
    c.marks.last_mut().unwrap()
}

impl Worker {
    fn run(self) {
        if self.conv.lock().unwrap().peer.is_some() {
            return self.run_peer();
        }
        self.carry_on_waits();
        loop {
            // Deleted: the turn under way has stopped. Commands it left
            // running as tasks are killed too.
            if self.deleted.load(Ordering::SeqCst) {
                self.run_external(); // publish cancellation even if its prompt had not started
                self.tasks.kill_all();
                self.idle();
                return;
            }
            // A revert the user asked for: whatever was running has stopped.
            let revert = self.live.lock().unwrap().revert.take();
            if let Some(to) = revert {
                self.apply_revert(&to);
            }
            if self.run_external() {
                continue;
            }
            if self.retry_limited() {
                continue;
            }
            if self.paused.load(Ordering::SeqCst) {
                self.idle();
                if self.wake_rx.lock().unwrap().recv().is_err() {
                    return;
                }
                continue;
            }
            let (users, notes, goal_resume) = {
                let mut l = self.live.lock().unwrap();
                if l.external.is_some() {
                    continue;
                }
                let users = l.take_queued();
                if !users.is_empty() {
                    l.busy = true;
                }
                (
                    users,
                    std::mem::take(&mut l.notes),
                    std::mem::take(&mut l.goal_resume),
                )
            };
            // (Saved: the push below saves them in the transcript instead.)
            let inbox = std::mem::take(&mut self.conv.lock().unwrap().inbox);
            // A swarm member that was killed does nothing more: what comes
            // for it is dropped.
            if self.killed() {
                if !self.sleep_idle() {
                    return;
                }
                continue;
            }
            let beats = due_beats(&mut self.conv.lock().unwrap(), api::now_ms());
            let goal = self.take_commands();
            // The goal resumed after the model's turn ended while it was
            // paused: the carry-on it would have got then. (Not when the
            // user writes: their message leads.)
            let carry_on = (goal_resume && users.is_empty() && goal.is_empty())
                .then(|| self.goal_carry_on())
                .flatten();
            // A turn cut off by closing OAK while paused, now resumed.
            let resume = self.resume.swap(false, Ordering::SeqCst)
                && last_is(&self.conv.lock().unwrap(), "user");
            if users.is_empty()
                && notes.is_empty()
                && inbox.is_empty()
                && beats.is_empty()
                && goal.is_empty()
                && !resume
                && carry_on.is_none()
            {
                // An /effort (or a model) while idle needs no request: it
                // is set now. A goal's line waits for a reply that shows
                // the model got it.
                self.add_marks(false);
                if !self.sleep_idle() {
                    return;
                }
                continue;
            }
            self.set(|l| (l.busy, l.tokens) = (true, (0, 0)));
            self.turn_starts();
            if let Some(first) = users.first() {
                self.first_title(first);
            }
            self.name_session(users.first().map(|u| u.text.as_str()));
            let texts = notes.into_iter().map(|(_, t)| t).chain(beats).chain(inbox);
            let mut content: Vec<Value> = texts.map(|t| oak::text(&t)).collect();
            content.extend(self.take_held());
            content.extend(goal);
            content.extend(carry_on);
            content.extend(users.into_iter().flat_map(Queued::content));
            if !content.is_empty() {
                self.push("user", content);
            }
            self.turn();
        }
    }

    /// Stopped by a usage limit before a restart: tries the same request
    /// again at once (the account may have changed, and a refused request
    /// costs nothing); if it's still limited, OAK waits for the reset then.
    /// True when it ran the turn.
    fn retry_limited(&self) -> bool {
        let (limited, resumable) = {
            let mut c = self.conv.lock().unwrap();
            let limited = c.limit_wait.take().is_some();
            if limited {
                c.save();
            }
            // (Only then: it reads the messages.)
            (limited, limited && last_is(&c, "user"))
        };
        if !limited {
            return false;
        }
        if !resumable {
            self.finish_limit("stopped");
            return false;
        }
        self.resume.store(false, Ordering::SeqCst);
        self.set(|l| l.busy = true);
        self.turn();
        true
    }

    /// The carry-on the goal would have got when the model's turn ended,
    /// had it not been paused then.
    fn goal_carry_on(&self) -> Option<Value> {
        let mut c = self.conv.lock().unwrap();
        let block = if last_is(&c, "assistant") && !c.goal.is_empty() {
            after_turn(&mut c, false, api::now_ms())
        } else {
            None
        };
        if block.is_some() {
            c.save();
        }
        block
    }

    /// Idle: keeps the cache warm (a ping due now goes now) and sleeps
    /// until woken, or the next heartbeat or keep-alive is due. False when
    /// the session is gone.
    fn sleep_idle(&self) -> bool {
        self.idle();
        forget_messages(&self.conv, &self.live);
        let mut ping = self.keep_alive_due();
        if ping.is_some_and(|at| at <= api::now_ms()) {
            self.keep_warm();
            ping = self.keep_alive_due();
        }
        let beat = self
            .conv
            .lock()
            .unwrap()
            .heartbeats
            .iter()
            .map(|h| h.next_at)
            .min();
        let next = [beat, ping].into_iter().flatten().min();
        let woke = match next {
            Some(at) => self
                .wake_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_millis(
                    (at - api::now_ms()).clamp(0, 60_000) as u64
                )),
            None => self
                .wake_rx
                .lock()
                .unwrap()
                .recv()
                .map_err(|_| RecvTimeoutError::Disconnected),
        };
        woke != Err(RecvTimeoutError::Disconnected)
    }

    /// An untitled conversation's first title: the first line of the
    /// user's first message, or its image's name.
    fn first_title(&self, first: &Queued) {
        let mut c = self.conv.lock().unwrap();
        if c.title.is_empty() {
            let line = first.text.lines().next().unwrap_or("").head(60);
            c.title = match first.images.first() {
                Some(b) if line.trim().is_empty() => b["_oak_file"]
                    .as_str()
                    .map_or("Image".into(), |n| n.to_string()),
                _ => line,
            };
        }
    }

    /// Names a new main session from its first message (or its goal) with a
    /// side request to a small model (`title_for`), so its own first request
    /// goes straight to the work. The first line of the message stays the
    /// title if that fails, or if the user renamed the session meanwhile.
    fn name_session(&self, text: Option<&str>) {
        let c = self.conv.lock().unwrap();
        if !c.messages.is_empty() || c.titled || c.parent.is_some() {
            return;
        }
        let text = match text.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => t.to_string(),
            None if !c.goal.trim().is_empty() => c.goal.clone(),
            None => return,
        };
        let (before, model) = (c.title.clone(), c.model.clone());
        drop(c);
        let (conv, ctx) = (self.conv.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let (title, usd) = title_for(&text, &model);
            let mut c = conv.lock().unwrap();
            c.spent += usd; // through OpenRouter, the title is the session's too
            let Some(title) = title else { return c.save() };
            if c.titled || c.title != before {
                return;
            }
            c.title = title;
            c.titled = true;
            c.save();
            drop(c);
            ctx.request_repaint();
        });
    }

    /// Reverts the conversation (see `Session::revert`) and clears what
    /// was under way.
    fn apply_revert(&self, to: &RevertTo) {
        let mut c = self.conv.lock().unwrap();
        let from = match to {
            RevertTo::Block(msg, ..) => *msg,
            RevertTo::End(n) => *n,
        };
        let quick_had = quick_holds(&mut c, from);
        // (Read before the revert takes the message out.)
        let edit = if quick_had { quick_edit_target(&mut c, to) } else { None };
        let done = match to {
            RevertTo::Block(msg, block, was) => revert_to(&mut c, *msg, *block, was),
            RevertTo::End(n) => revert_to_end(&mut c, *n),
        };
        if done && quick_had {
            match edit {
                Some(original) => quick_thread_edited(&mut c, original),
                None => quick_thread_reverted(&mut c),
            }
        } else if done {
            // A thread a revert opened starts no later than what is left.
            let n = c.messages.len();
            if let Some(f) = c.quick_session.as_mut().and_then(|q| q.from.as_mut()) {
                *f = (*f).min(n);
            }
        }
        // Questions asked during a goal go too (with `Live::ask`).
        let asked = !std::mem::take(&mut c.pending_ask).is_null();
        if done || asked {
            c.save();
        }
        drop(c);
        self.resume.store(false, Ordering::SeqCst);
        self.marks.lock().unwrap().clear();
        *self.last_request.lock().unwrap() = None;
        self.set(|l| {
            l.reverts += 1;
            l.blocks.clear();
            l.ask = None;
            l.error = None;
            l.status.clear();
        });
    }

    /// Waits until woken or `d` passes. False when OAK is closing.
    fn nap(&self, d: Duration) -> bool {
        self.wake_rx.lock().unwrap().recv_timeout(d) != Err(RecvTimeoutError::Disconnected)
    }

    /// A revert is waiting: the turn stops.
    fn reverting(&self) -> bool {
        self.live.lock().unwrap().revert.is_some()
    }

    fn set(&self, f: impl FnOnce(&mut Live)) {
        let mut l = self.live.lock().unwrap();
        f(&mut l);
        l.mark_phase();
        drop(l);
        self.ctx.request_repaint();
    }

    /// Nothing under way: not busy, no status.
    fn idle(&self) {
        self.set(|l| {
            if l.external.is_none() {
                l.busy = false;
            }
            l.status.clear();
        });
    }

    /// Saves the conversation, lets it go and repaints.
    #[track_caller]
    fn save(&self, c: store::SharedGuard) {
        c.save();
        drop(c);
        self.ctx.request_repaint();
    }

    /// A benchmark timeline event for this conversation (`OAK_BENCH_LOG`).
    fn bench(&self, ev: &str, extra: Value) {
        bench(&self.conv, ev, extra);
    }

    /// Appends a message, merging into the last one when it has the same
    /// role (after an abandoned reply, the transcript still ends in a user turn).
    /// Each block gets `_oak_at`, when it went in (ms since 1970; dropped
    /// before sending), for the time the transcript shows.
    fn push(&self, role: &str, mut content: Vec<Value>) {
        let now = api::now_ms();
        for b in &mut content {
            if let Some(o) = b.as_object_mut() {
                o.entry("_oak_at").or_insert(json!(now));
            }
        }
        let mut c = self.conv.lock().unwrap();
        // Its last progress (`pulse`): a reply, or a result of a call in the
        // last reply.
        let names: Vec<(String, String)> = match role {
            "user" => c
                .messages
                .iter()
                .rev()
                .find(|m| m["role"] == "assistant")
                .and_then(|m| m["content"].as_array())
                .into_iter()
                .flatten()
                .filter(|b| oak::is_call(b))
                .map(|b| {
                    (
                        b["id"].as_str().unwrap_or_default().to_string(),
                        b["name"].as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect(),
            _ => vec![],
        };
        if let Some(what) = pulse::progress_of(role, &content, &names) {
            (c.progress_at, c.progress) = (now, what);
        }
        // (Looked at first: changing the last message redoes its saved JSON.)
        match c.messages.last().filter(|last| last["role"] == role) {
            Some(_) => c.messages.last_mut().unwrap()["content"]
                .as_array_mut()
                .unwrap()
                .append(&mut content),
            None => c.messages.push(json!({"role": role, "content": content})),
        }
        c.last_message_at = now;
        self.save(c);
    }

    /// Sends the queued user messages after an interrupt. False if there
    /// were none, or a revert is waiting (the messages then wait for it).
    fn absorb_queued(&self) -> bool {
        let users = {
            let mut l = self.live.lock().unwrap();
            if l.revert.is_some() || l.external.as_ref().is_some_and(|r| r.cancelled()) {
                return false;
            }
            l.take_queued()
        };
        if users.is_empty() {
            return false;
        }
        // A Mix's executor may call for help again (`crate::mix`).
        if let Some(mix) = self.conv.lock().unwrap().mix.as_mut() {
            mix.helps = 0;
        }
        self.push(
            "user",
            users.into_iter().flat_map(Queued::content).collect(),
        );
        true
    }

    /// A call of a Quick snippet ran (its id `<call>_oakN`, `quick::turn`):
    /// Quick's turn gets its result at once, as the snippet's answer, but
    /// what came in meanwhile (messages from other sessions and board
    /// posts, task notifications) would wait for the turn to end
    /// (`absorb_notices` runs between requests, and a Quick turn is one), so
    /// a wait ended by it ("a message arrived (it follows)") showed nothing,
    /// and every wait after it in that turn ended at once. It goes in the
    /// result instead, after its text, where the model reads it now. (Not
    /// the answers to questions asked during a goal: `steer_quick` hands
    /// those to the turn.)
    fn with_arrivals(&self, mut r: Value) -> Value {
        let of_quick = r["call_id"]
            .as_str()
            .and_then(|id| id.rsplit_once("_oak"))
            .is_some_and(|(_, k)| !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()));
        if !of_quick || self.reverting() {
            return r;
        }
        let inbox: Vec<String> = {
            let mut c = self.conv.lock().unwrap();
            let (answers, rest): (Vec<String>, Vec<String>) = std::mem::take(&mut c.inbox).into_iter().partition(|t| t.starts_with(ANSWERS_TAG));
            c.inbox = answers;
            if !rest.is_empty() {
                c.save();
            }
            rest
        };
        let notes = std::mem::take(&mut self.live.lock().unwrap().notes);
        let came: Vec<String> = notes.into_iter().map(|(_, t)| t).chain(inbox).collect();
        if came.is_empty() {
            return r;
        }
        // Said to be no part of the result: after a file's text, a board
        // post read as one slipped into the file (`quick::turn` moves it
        // after all of the snippet's results).
        let came = format!("{}\n{}", crate::quick::ARRIVED, came.join("\n\n"));
        match &mut r["content"] {
            Value::String(s) => {
                s.push_str(if s.ends_with('\n') { "\n" } else { "\n\n" });
                s.push_str(&came);
            }
            Value::Array(a) => a.push(oak::text(&came)),
            other => *other = json!(came),
        }
        r
    }

    /// Puts the notifications of tasks that finished since the last request,
    /// and messages from other sessions, into the user turn it carries (after
    /// the tool results), so the model hears of them mid-turn, where they
    /// happened, rather than all at once when its turn ends. Not while a
    /// revert waits.
    fn absorb_notices(&self) {
        if self.reverting() {
            return;
        }
        let inbox = std::mem::take(&mut self.conv.lock().unwrap().inbox);
        let (notes, taken) = {
            let mut l = self.live.lock().unwrap();
            let (taken, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut l.steered_answers)
                .into_iter()
                .partition(|(_, _, taken)| *taken);
            l.steered_answers = rest;
            let taken: Vec<String> = taken.into_iter().map(|(_, t, _)| t).collect();
            (std::mem::take(&mut l.notes), taken)
        };
        let mut content: Vec<Value> = notes.iter().map(|(_, t)| oak::text(t)).collect();
        content.extend(inbox.iter().map(|t| oak::text(t)));
        // Answers Quick's turn took in mid-turn: where it read them.
        content.extend(taken.iter().map(|t| {
            let mut b = oak::text(t);
            b[crate::quick::STEERED_KEY] = json!(true);
            b
        }));
        if !content.is_empty() {
            self.push("user", content);
        }
    }

    /// A subagent's turn ended: its final reply (or why it stopped) goes to
    /// the session that started it, unless that session stopped it.
    fn report_to_parent(&self) {
        let mut c = self.conv.lock().unwrap();
        // agy's transcript has the turn's last reply too.
        if agy::on(&c) {
            agy::log_transcript(&mut c);
        }
        // A swarm's members (and its coordinator) talk on the board: their
        // turns end without a report, and Oak's monitor looks for a stall.
        if let Some(seat) = c.swarm.clone() {
            drop(c);
            self.live.lock().unwrap().quiet_stop = false;
            // (agy's swarm has no monitor of Oak's.)
            if !seat.killed && !self.deleted.load(Ordering::SeqCst) && !agy::on(&self.conv.lock().unwrap()) {
                swarm::after_turn(&seat.swarm, &self.ctx);
            }
            return;
        }
        let Some(parent) = c.parent.clone() else {
            return;
        };
        // An agy subagent's parent hears it went idle, as agy tells it; a
        // workflow's agent's run is over (its workflow reads its result).
        if matches!(c.agy.role, crate::antigravity::agy::Role::Workflow { .. }) {
            drop(c);
            let mut c = self.conv.lock().unwrap();
            c.agy.ended += 1;
            c.save();
            return;
        }
        if !c.is_advisor && matches!(c.agy.role, crate::antigravity::agy::Role::Subagent { .. }) {
            drop(c);
            let quiet = std::mem::take(&mut self.live.lock().unwrap().quiet_stop);
            let mut c = self.conv.lock().unwrap();
            let note = agy::report_idle(&mut c);
            c.save();
            drop(c);
            if !quiet && !self.reverting() && !self.deleted.load(Ordering::SeqCst)
                && let Some((parent, text)) = note
                && let Some(s) = find_session(&parent)
            {
                s.deliver(text);
            }
            return;
        }
        let advisor = c.is_advisor;
        let from = if advisor { agy::conv_id(&c) } else { agent_label(c.agent_id, &c.title) };
        let reply = reply_text(&c);
        drop(c);
        let (error, quiet) = {
            let mut l = self.live.lock().unwrap();
            (l.error.clone(), std::mem::take(&mut l.quiet_stop))
        };
        if quiet || self.reverting() || self.deleted.load(Ordering::SeqCst) {
            return;
        }
        // A turn that ended with a reply succeeded (an error shown from an
        // earlier turn may still be set); without one, it failed or was cut short.
        let body = match (reply, error) {
            (Some(t), Some(e)) if crate::quick::recovery::limit_notice(t.lines().last().unwrap_or("")) => {
                format!("(The agent stopped with an error: {e})")
            }
            (Some(t), _) if !t.trim().is_empty() => t,
            (Some(_), _) => "(The agent ended its turn without a final message.)".into(),
            (None, Some(e)) => format!("(The agent stopped with an error: {e})"),
            (None, None) => "(The agent was stopped before it finished its turn.)".into(),
        };
        // Started from another computer: it is told there.
        {
            let mut c = self.conv.lock().unwrap();
            if let Some(f) = &mut c.from {
                f.tell(agent_message(&from, true, &body));
                c.save();
            }
        }
        if let Some(s) = find_session(&parent) {
            if advisor { advisor::reply(&s, &from, true, &body); }
            else { s.deliver(agent_message(&from, true, &body)); }
        }
    }

    /// Applies the queued commands. Returns the blocks that tell the model
    /// about a new goal, for the next user turn.
    fn take_commands(&self) -> Vec<Value> {
        let cmds = std::mem::take(&mut self.live.lock().unwrap().commands);
        if cmds.is_empty() {
            return vec![];
        }
        let mut c = self.conv.lock().unwrap();
        let mut blocks = vec![];
        for cmd in cmds {
            // A chat has no goals and no Freebuff (whatever sent them).
            let refused = match &cmd {
                Command::Goal(g, _) => c.chat || c.mini_swe || (!g.is_empty() && c.freebuff_native()),
                Command::Swarm(_) => swarm::refuses(&c).is_some(),
                Command::Model(p, m) => chat_refuses_provider(c.chat, *p)
                    .or_else(|| code_mode_refuses_provider(c.code_mode, *p))
                    .or_else(|| c.mini_swe.then(|| mini_swe::refuses_provider(*p)).flatten())
                    .or_else(|| mix_refuses_provider(c.mix.is_some(), *p))
                    .or_else(|| agy::refuses_model(&c, *p, m))
                    .is_some(),
                Command::Effort(_) => false,
            };
            if refused || (c.external.is_some() && !matches!(cmd, Command::Effort(_))) {
                continue;
            }
            let (block, mark) = apply_command(&mut c, cmd);
            let sent = block
                .as_ref()
                .and_then(|b| b["text"].as_str())
                .map(String::from)
                .or_else(|| c.held.last().cloned())
                .unwrap_or_default();
            blocks.extend(block);
            if let Some(mark) = mark {
                self.marks.lock().unwrap().push((mark.0, mark.1, sent));
            }
        }
        self.save(c);
        blocks
    }

    /// The notes that waited for a request (the goal was cleared), as blocks.
    fn take_held(&self) -> Vec<Value> {
        let mut c = self.conv.lock().unwrap();
        if c.held.is_empty() {
            return vec![];
        }
        let held = std::mem::take(&mut c.held);
        held.iter().map(|t| goal_block(t)).collect()
    }

    /// Puts the pending command lines in the transcript, before the next
    /// message: all of them once a reply came, else only the efforts (they
    /// take effect without the model being told).
    fn add_marks(&self, replied: bool) {
        let (marks, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut *self.marks.lock().unwrap())
            .into_iter()
            .partition(|(kind, _, _)| replied || matches!(kind, MarkKind::Effort));
        *self.marks.lock().unwrap() = wait;
        if marks.is_empty() {
            return;
        }
        let mut c = self.conv.lock().unwrap();
        for (kind, text, sent) in marks {
            add_mark(&mut c, kind, text, sent, api::now_ms());
        }
        self.save(c);
    }

    /// The user interrupted, or the session was deleted (which every wait
    /// and tool sees, for good).
    fn interrupted(&self) -> bool {
        self.deleted.load(Ordering::SeqCst) || self.interrupt.swap(false, Ordering::SeqCst)
            || self.external_cancelled()
    }

    /// Whether a running tool should stop: the user interrupted, or
    /// ultrapaused (which every running tool sees, until resumed).
    fn stopping(&self) -> bool {
        self.ultra() || self.interrupted()
    }

    fn ultra(&self) -> bool {
        self.live.lock().unwrap().ultra
    }

    /// Sleeps `ms` unless something for the worker comes in (a wake, or a
    /// message from another session). Tools that wait on something use it,
    /// so a pause, an interrupt or a new message ends their wait at once.
    fn wait_a_bit(&self, ms: u64) {
        let _ = self
            .wake_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_millis(ms));
    }

    /// Notes that the usage limit was reached: a line in the transcript
    /// (or the waiting one, with the new reset time) and the time to wait for.
    /// When only the model's own quota (Fable's weekly allowance) is used
    /// up, the line names it, so room on the plan doesn't read as a mistake.
    fn record_limit(&self, at: i64) {
        let mut c = self.conv.lock().unwrap();
        c.limit_wait = Some(at);
        let scope = if c.provider() == api::Provider::Claude {
            api::limit_scope(&c.id, &c.model).unwrap_or_default()
        } else {
            ""
        };
        match c
            .marks
            .iter_mut()
            .rev()
            .find(|m| m.kind == MarkKind::Limit && m.text.is_empty())
        {
            Some(m) => {
                m.time = at;
                m.scope = scope.into();
            }
            None => {
                add_mark(&mut c, MarkKind::Limit, String::new(), String::new(), at).scope =
                    scope.into();
            }
        }
        self.save(c);
    }

    /// The model ended its turn. With a goal set and not finished, asks it
    /// to carry on and returns true; with the goal finished, ends the goal
    /// (control goes back to the user). An interrupt ends the turn as usual.
    fn goal_step(&self) -> bool {
        let mut c = self.conv.lock().unwrap();
        // (Paused, it carries on once resumed.)
        let step = after_turn(&mut c, self.interrupted(), api::now_ms());
        self.save(c);
        match step {
            Some(block) => {
                self.push("user", vec![block]);
                self.set(|l| l.status = "Continuing the goal".into());
                true
            }
            None => false,
        }
    }

    /// The model failed (`why`: its error after the retries, or every
    /// account at its limit): the conversation moves to the first of its
    /// fallbacks that can take the request now (`pick_fallback`), and the
    /// request goes again there, with a line in the transcript. A model the
    /// user picked meanwhile goes first. False when no fallback can.
    fn fall_back(&self, why: &str, tried: &mut Vec<(api::Provider, String)>) -> bool {
        self.fall_back_if(why, tried, |conv, p, m| p.ready(conv, m))
    }

    /// `fall_back`, with `ready` saying whether a provider could take the
    /// conversation's (`conv`) request on a model now.
    fn fall_back_if(
        &self,
        why: &str,
        tried: &mut Vec<(api::Provider, String)>,
        ready: impl Fn(&str, api::Provider, &str) -> bool,
    ) -> bool {
        if self.queued_model().is_some() {
            return false;
        }
        let mut c = self.conv.lock().unwrap();
        if c.external.is_some() || c.fallbacks.is_empty() {
            return false;
        }
        let current = (c.provider(), c.model.clone());
        if !tried.contains(&current) {
            tried.push(current);
        }
        let id = c.id.clone();
        let Some(next) = pick_fallback(&c, tried, |p, m| ready(&id, p, m)) else {
            return false;
        };
        tried.push((next.provider, next.model.clone()));
        // As a switch in the session box: the effort stays, the cache is cold.
        apply_command(&mut c, Command::Model(next.provider, next.model.clone()));
        // A wait for the old provider's limit is over.
        c.limit_wait = None;
        let to = format!(
            "{} on {}",
            api::Provider::model_name(&next.model),
            next.provider.name()
        );
        add_mark(
            &mut c,
            MarkKind::FellBack,
            format!("{to}, after: {}", fallback_reason(why)),
            String::new(),
            api::now_ms(),
        );
        self.save(c);
        self.set(|l| l.status = format!("Falling back to {to}"));
        true
    }

    /// The account rotated: a line in the transcript (never sent).
    fn note_rotation(&self, label: String) {
        let mut c = self.conv.lock().unwrap();
        add_mark(
            &mut c,
            MarkKind::Rotated,
            label,
            String::new(),
            api::now_ms(),
        );
        c.save();
        drop(c);
        self.set(|l| l.status = "Waiting for the model".into());
    }

    /// Marks the waiting limit line "continued" or "stopped".
    fn finish_limit(&self, how: &str) {
        let mut c = self.conv.lock().unwrap();
        let now = api::now_ms();
        let mut changed = false;
        for m in c
            .marks
            .iter_mut()
            .filter(|m| m.kind == MarkKind::Limit && m.text.is_empty())
        {
            m.text = how.into();
            m.done = now;
            changed = true;
        }
        if changed {
            self.save(c);
        }
    }

    /// Whether a queued model change goes to another provider than the
    /// conversation's: what waits on this one (a retry, Quick's recovery)
    /// gives way to it.
    fn switching_away(&self) -> bool {
        let now = self.conv.lock().unwrap().provider();
        self.queued_model().is_some_and(|(p, _)| p != now)
    }

    /// The model the last queued model change picks, if one is queued.
    fn queued_model(&self) -> Option<(api::Provider, String)> {
        self.live
            .lock()
            .unwrap()
            .commands
            .iter()
            .rev()
            .find_map(|cmd| match cmd {
                Command::Model(p, m) => Some((*p, m.clone())),
                _ => None,
            })
    }

    /// Waits until a usage limit resets, if one was hit. False if the user
    /// interrupted meanwhile (then OAK stops waiting).
    fn wait_for_limit(&self, tried: &mut Vec<(api::Provider, String)>) -> bool {
        self.wait_for_limit_if(tried, |conv, p, m| p.ready(conv, m))
    }

    /// `wait_for_limit`, with `can_take` saying whether a provider could take
    /// a fallback's request now (`fall_back_if`).
    fn wait_for_limit_if(
        &self,
        tried: &mut Vec<(api::Provider, String)>,
        can_take: impl Fn(&str, api::Provider, &str) -> bool,
    ) -> bool {
        let Some(at) = self.conv.lock().unwrap().limit_wait else {
            return true;
        };
        self.set(|l| {
            l.blocks.clear();
            l.status = "Waiting for the usage limit to reset".into();
        });
        let since = api::accounts_freed();
        let waiting_on = {
            let c = self.conv.lock().unwrap();
            (c.provider(), c.model.clone())
        };
        let cleared = loop {
            if self.interrupted() {
                break false;
            }
            let left = at + LIMIT_SLACK_MS - api::now_ms();
            // Done at the reset, or at once when the user signed in with
            // another account or one came free early.
            // A model picked meanwhile is only queued (`command`): it takes
            // effect in `gather_input`, after the wait, so it ends the wait too.
            let switched = self.queued_model().is_some_and(|m| m != waiting_on);
            let ready = switched || {
                let c = self.conv.lock().unwrap();
                (c.provider(), c.model.clone()) != waiting_on
                    || (c.provider() == api::Provider::Claude && api::room_for(&c.id, &c.model))
            };
            if ready || limit_over(left, since, api::accounts_freed()) {
                break true;
            }
            // A fallback that was added or came free meanwhile can take
            // the request, but not one that already failed this turn.
            if self.fall_back_if("usage limit reached", tried, &can_take) {
                break true;
            }
            // (Paused meanwhile, nothing runs: the pause has taken hold.)
            self.live.lock().unwrap().held = self.paused.load(Ordering::SeqCst);
            if !self.nap(Duration::from_millis(left.min(1000) as u64)) {
                return false;
            }
        };
        self.live.lock().unwrap().held = false;
        let mut c = self.conv.lock().unwrap();
        c.limit_wait = None;
        c.save();
        drop(c);
        if cleared {
            self.set(|l| l.status = "Waiting for the model".into());
        }
        cleared
    }

    /// Waits while the session is paused. False if the user interrupted
    /// meanwhile (the turn ends there).
    fn hold_while_paused(&self) -> bool {
        if !self.paused.load(Ordering::SeqCst) {
            return true;
        }
        let id = self.conv.lock().unwrap().id.clone();
        crate::quick::turn::drop_parked(&id, true);
        self.set(|l| {
            l.blocks.clear();
            l.status = "Paused".into();
            l.held = true;
        });
        let resumed = loop {
            if !self.paused.load(Ordering::SeqCst) {
                break true;
            }
            if self.interrupted() {
                break false;
            }
            if !self.nap(Duration::from_millis(200)) {
                break false;
            }
        };
        self.set(|l| l.held = false);
        resumed
    }

    /// Waits `d` before a retry. False if the user interrupted meanwhile;
    /// a pause ends the wait early (the turn loop then holds until resume).
    fn retry_sleep(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        loop {
            if self.interrupted() {
                return false;
            }
            let left = end.saturating_duration_since(Instant::now());
            // (A model switched to meanwhile takes the retry at once.)
            if left.is_zero() || self.paused.load(Ordering::SeqCst) || self.switching_away() {
                return true;
            }
            if !self.nap(left.min(Duration::from_millis(200))) {
                return false;
            }
        }
    }

    fn turn(&self) {
        // The tool calls run on threads of this scope (they may start while
        // their reply still streams in).
        std::thread::scope(|s| self.turn_loop(s));
        // A limit line still waiting means OAK gave up on it (interrupted,
        // or a different error after the reset).
        self.finish_limit("stopped");
        if crate::bench::on() {
            let c = self.conv.lock().unwrap();
            let (id, parent, text) = (
                c.id.clone(),
                c.parent.clone(),
                reply_text(&c).unwrap_or_default(),
            );
            drop(c);
            let error = self.live.lock().unwrap().error.clone();
            crate::bench::log(
                &id,
                "turn_end",
                json!({"parent": parent, "text": text, "error": error}),
            );
        }
        self.report_to_parent();
    }

    /// A Quick recovery is part of the same turn: neither the user nor a
    /// parent agent gets a premature final reply. Back off without a cap on
    /// attempts, but keep pause, interrupt and model changes working.
    /// Waits for a summary being written in the background (`after_reply`)
    /// to land, unless the turn is interrupted or paused meanwhile.
    fn wait_for_summary(&self) {
        while self.live.lock().unwrap().compacting {
            if self.interrupted() || self.paused.load(Ordering::SeqCst) {
                return;
            }
            self.set(|l| l.status = "Waiting for the context summary".into());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn retry_quick(&self, attempts: &mut u32, why: &str) -> bool {
        *attempts = attempts.saturating_add(1);
        let wait = api::retry_wait(*attempts);
        self.set(|l| l.status = format!("Retry {} in {wait}s after: {why}", *attempts));
        self.retry_sleep(Duration::from_secs(wait)) || self.absorb_queued()
    }

    /// Go on in a fresh Quick thread on another account, keeping the
    /// conversation's model and id: the thread is sent the whole
    /// conversation (`move_quick_thread`), not a summary of it.
    /// `why`: a rate limit, not out of usage, finds no other account false
    /// and sets no error (the turn waits and retries on this one); a content
    /// filter, which some accounts' is stricter than others' (it stops a
    /// fresh thread's catch-up however harmless the conversation), tries each
    /// other account once, then says so.
    fn handoff_quick(&self, exhausted: &mut std::collections::HashSet<String>, why: QuickMove) -> bool {
        use crate::quick::recovery;
        let id = self.conv.lock().unwrap().id.clone();
        if let Some(account) = crate::rotation::seat(api::Provider::Quick, &id) {
            match why {
                QuickMove::Limit => recovery::note_limit(&account),
                QuickMove::Rate => recovery::note_rate_limit(&account),
                QuickMove::Filter => recovery::note_filtered(&account),
            }
            exhausted.insert(account);
        }
        let Some(mut next) = recovery::next_session(&id, exhausted) else {
            match why {
                QuickMove::Limit => self.set(|l| l.error = Some("AWS Quick reached its usage limit and no other Quick account is available. Try again when usage resets or sign in to another account.".into())),
                QuickMove::Filter => self.set(|l| l.error = Some("AWS Quick's content filter stopped the reply on every Quick account Oak could try. Try again later or on another model.".into())),
                QuickMove::Rate => {}
            }
            return false;
        };
        if !self.hold_while_paused() { return false; }
        let (mark, text, said) = match why {
            QuickMove::Limit => (QUICK_LIMIT_MARK, recovery::LIMIT_FRESH, "on another account, after a usage limit"),
            QuickMove::Rate => (QUICK_RATE_MARK, recovery::RATE_FRESH, "on another account, after a rate limit"),
            QuickMove::Filter => (QUICK_FILTER_MARK, recovery::FILTER_FRESH, "on another account, after its content filter"),
        };
        next.why = Some(said.into());
        self.move_quick_thread(next, mark.into(), text);
        true
    }

    /// Go on in `next`, a fresh Quick thread, opened by `text` (marked
    /// `recovery::FRESH_KEY`), with a mark saying so (`label`). Until Quick
    /// replies on it, each request sends it the whole conversation
    /// (`unseen_by`), and Oak's briefing with it (once per thread).
    fn move_quick_thread(&self, next: crate::quick::recovery::Session, label: String, text: &str) {
        let now = api::now_ms();
        let mut c = self.conv.lock().unwrap();
        c.cache.cold();
        crate::rotation::used(api::Provider::Quick, &c.id, &next.account, 0, now);
        let mut block = context_block(text);
        block["_oak_at"] = json!(now);
        block[crate::quick::recovery::FRESH_KEY] = json!(next.thread);
        c.quick_session = Some(next);
        add_mark(&mut c, MarkKind::QuickHandoff, label, text.into(), now);
        if let Some(last) = c.messages.last_mut().filter(|m| m["role"] == "user") {
            last["content"].as_array_mut().unwrap().push(block);
        } else {
            c.messages.push(json!({"role": "user", "content": [block]}));
        }
        self.save(c);
    }

    fn turn_loop<'scope, 'env>(&'env self, scope: &'scope std::thread::Scope<'scope, 'env>) {
        self.turn_loop_with(scope, |batch| self.ask(batch), |attempts, why| {
            self.retry_quick(attempts, why)
        });
    }

    fn turn_loop_with<'scope, 'env>(
        &'env self,
        scope: &'scope std::thread::Scope<'scope, 'env>,
        mut ask: impl FnMut(&mut Batch<'scope, 'env>) -> Reply,
        mut retry_quick: impl FnMut(&mut u32, &str) -> bool,
    ) {
        use crate::quick::recovery;
        self.interrupt.store(false, Ordering::SeqCst);
        let mut failures = 0u32;
        let mut quick_failures = 0;
        let mut missing_device = 0;
        let mut exhausted = std::collections::HashSet::new();
        let mut quick_retry = None;
        let mut refusals = 0;
        let mini = self.conv.lock().unwrap().mini_swe;
        let mut mini_errors = 0;
        // The summary cut a refusal as too long was summarized on, so a
        // refusal after the summary (a conversation another model left past
        // this one's window takes more than one) summarizes again, and one
        // that made no headway doesn't.
        let mut overflowed: Option<usize> = None;
        // The models that failed this turn (`fall_back`), till one replies.
        let mut tried: Vec<(api::Provider, String)> = vec![];
        loop {
            if self.reverting() {
                let id = self.conv.lock().unwrap().id.clone();
                crate::quick::turn::drop_parked(&id, false);
                return;
            }
            if self.interrupted() {
                let id = self.conv.lock().unwrap().id.clone();
                crate::quick::turn::drop_parked(&id, false);
                if !self.absorb_queued() {
                    return;
                }
            }
            if !self.wait_for_limit(&mut tried) && !self.absorb_queued() {
                return;
            }
            if !self.hold_while_paused() {
                return; // interrupted while paused: what's queued waits for resume
            }
            self.gather_input();
            if let Some(text) = quick_retry.take() {
                // Quick is asked to go on; a model switched to meanwhile
                // reads a plain carry-on after the reply Quick cut short
                // (its request may not end with that reply).
                let (quick, open) = {
                    let c = self.conv.lock().unwrap();
                    (c.provider() == api::Provider::Quick, last_is(&c, "assistant"))
                };
                if quick {
                    self.push("user", vec![context_block(text)]);
                } else if open {
                    self.push("user", vec![context_block(CARRY_ON)]);
                }
            }
            let mut batch = Batch::new(self, scope);
            let (blocks, stop) = match ask(&mut batch) {
                Reply::Done(b, s, usage) => {
                    tried.clear();
                    self.finish_limit("continued");
                    self.add_marks(true);
                    self.after_reply(usage);
                    (b, s)
                }
                Reply::Interrupted => {
                    if self.absorb_queued() {
                        continue;
                    }
                    return;
                }
                Reply::Paused => continue,
                Reply::Limited(at) => {
                    // A fallback with room takes the request; else Oak
                    // waits for the reset.
                    if !self.fall_back("usage limit reached", &mut tried) {
                        self.record_limit(at);
                    }
                    continue;
                }
                Reply::Failed(e)
                    if e.contains("prompt is too long")
                        && overflowed != Some(self.conv.lock().unwrap().rolling.base()) =>
                {
                    // Outgrew the model's context before a summary landed:
                    // summarize now (blocking) and send again.
                    overflowed = Some(self.conv.lock().unwrap().rolling.base());
                    match self.summarize_now(&e) {
                        Ok(()) => continue,
                        Err(why) => {
                            return self.set(|l| {
                                l.error =
                                    Some(format!("{e}\n(Couldn't make room by summarizing: {why})"))
                            });
                        }
                    }
                }
                Reply::Failed(e) if self.retry_external_freebuff(&e) => {
                    failures = failures.saturating_add(1);
                    let wait = api::retry_wait(failures);
                    self.set(|l| l.status = format!("Retry {failures} in {wait}s after: {e}"));
                    if !self.retry_sleep(Duration::from_secs(wait)) { return; }
                    continue;
                }
                Reply::Failed(e) => {
                    // Overloaded and dropped streams are worth another go.
                    failures += 1;
                    if failures < 4 && (e.contains("verloaded") || e.starts_with("Stream")) {
                        self.set(|l| l.status = format!("Retrying after: {e}"));
                        if !self.retry_sleep(Duration::from_secs(3 * u64::from(failures))) { return; }
                        continue;
                    }
                    if self.fall_back(&e, &mut tried) {
                        failures = 0;
                        continue;
                    }
                    return self.set(|l| l.error = Some(e));
                }
            };
            failures = 0;
            if let Some(detail) = stop.strip_prefix("refusal") {
                refusals += 1;
                if !self.wait_after_refusal(refusals, detail) {
                    return;
                }
                continue;
            }
            refusals = 0;
            let partial = !blocks.is_empty();
            let calls = self.keep_reply(blocks);
            let (reason, detail) = stop.split_once('\n').unwrap_or((&stop, ""));
            // Oak ended Quick's reply after a tool result, grown past its
            // share of the context (`reply::quick_should_yield`): once the
            // summary that made room for is in, Quick goes on.
            if reason == recovery::YIELD {
                if batch.finish(&[], oak::stop::COMPLETE) { return; }
                quick_retry = Some(recovery::YIELD_RETRY);
                self.wait_for_summary();
                continue;
            }
            // A rate limit that came as a session error (`recovery::rate_limited`).
            let reason = if reason == recovery::ERROR && recovery::rate_limited(detail) { recovery::RATE } else { reason };
            // The account's content filter (`recovery::content_filtered`).
            let reason = if reason == recovery::ERROR && recovery::content_filtered(detail) { recovery::FILTER } else { reason };
            if matches!(reason, recovery::LIMIT | recovery::RATE | recovery::FILTER | recovery::DEVICE | recovery::ERROR) {
                // Only Oak calls that were actually issued are in the batch.
                // Finish them and store their results before retrying or handing off.
                if batch.finish(&[], oak::stop::COMPLETE) { return; }
                // The user switched to another provider's model meanwhile:
                // the turn goes on there, not in Quick's thread (no retry,
                // no handoff to another Quick account).
                if self.switching_away() {
                    quick_retry = Some(recovery::ERROR_RETRY);
                    continue;
                }
                if reason == recovery::LIMIT || reason == recovery::FILTER {
                    let why = if reason == recovery::LIMIT { QuickMove::Limit } else { QuickMove::Filter };
                    if self.handoff_quick(&mut exhausted, why) { continue; }
                    if self.interrupt.load(Ordering::SeqCst) { continue; }
                    return;
                }
                // Rate-limited: another account if there is one, else wait
                // and retry on this one, as after a session error.
                if reason == recovery::RATE {
                    if self.handoff_quick(&mut exhausted, QuickMove::Rate) { continue; }
                    if self.interrupt.load(Ordering::SeqCst) { continue; }
                }
                let (attempts, why, prompt) = if reason == recovery::DEVICE {
                    quick_failures = 0;
                    (&mut missing_device, "AWS Quick could not access this device", Some(recovery::DEVICE_RETRY))
                } else {
                    let fallback = if reason == recovery::RATE { "AWS Quick rate limit" } else { "AWS Quick session error" };
                    (&mut quick_failures, if detail.is_empty() { fallback } else { detail }, partial.then_some(recovery::ERROR_RETRY))
                };
                if !retry_quick(attempts, why) { return; }
                if self.switching_away() {
                    quick_retry = Some(recovery::ERROR_RETRY);
                    continue;
                }
                // A thread that still can't reach this device once asked
                // again goes on in a fresh one on the same account (a cold
                // start's first thread often never gets it): misses alternate
                // asking again and moving on.
                if reason == recovery::DEVICE && *attempts % 2 == 0 {
                    let id = self.conv.lock().unwrap().id.clone();
                    if let Some(mut next) = recovery::fresh_session(&id) {
                        next.why = Some("on a fresh thread, as the last couldn't reach this device".into());
                        self.move_quick_thread(next, QUICK_DEVICE_MARK.into(), recovery::DEVICE_FRESH);
                        continue;
                    }
                }
                quick_retry = prompt;
                continue;
            }
            quick_failures = 0;
            if reason != oak::stop::STEERED { missing_device = 0; }
            // A turn whose provider already did its work (Quick runs its own
            // agent loop and Oak ran its tools as they were asked for): the
            // calls are in the transcript as what happened, and nothing is
            // left for Oak's loop to run.
            let done = stop == oak::stop::COMPLETE;
            // Quick took in a message typed meanwhile and carries on
            // (`stop::STEERED`): the reply so far and its calls (run and
            // answered) are in, the message joins the transcript after their
            // results (`gather_input`), and the next request reads on.
            if stop == oak::stop::STEERED {
                continue;
            }
            if !done && calls.is_empty() {
                if self.paused.load(Ordering::SeqCst)
                    || (stop == tool_calls::CUT_SHORT && self.absorb_queued())
                {
                    continue;
                }
                if stop == tool_calls::CUT_SHORT {
                    return;
                }
                if mini && stop != oak::stop::CONTEXT {
                    mini_errors += 1;
                    if mini_errors >= mini_swe::MAX_FORMAT_ERRORS {
                        return self.set(|l| l.error = Some("Mini SWE stopped after three replies without valid bash calls.".into()));
                    }
                    self.push("user", vec![context_block(mini_swe::FORMAT_ERROR)]);
                    continue;
                }
                // A goal that isn't finished keeps the model going.
                if self.goal_step() {
                    continue;
                }
                let error = match stop.as_str() {
                    oak::stop::MAX_TOKENS => "The reply hit the output token limit.",
                    oak::stop::CONTEXT => "The reply filled the model's context window.",
                    _ => return,
                };
                return self.set(|l| l.error = Some(error.into()));
            }
            if !done {
                let stopped = batch.finish(&calls, &stop);
                // Stopped by an ultrapause, the turn holds (paused) and carries
                // on from the killed calls' results once resumed.
                if stopped && !self.paused.load(Ordering::SeqCst) && !self.absorb_queued() {
                    return;
                }
                if mini {
                    if stopped {
                        mini_errors = 0;
                    } else if mini_swe::submitted(&self.conv.lock().unwrap(), &calls) {
                        return;
                    } else if mini_swe::malformed(&calls) || stop == oak::stop::MAX_TOKENS {
                        mini_errors += 1;
                        if mini_errors >= mini_swe::MAX_FORMAT_ERRORS {
                            return self.set(|l| l.error = Some("Mini SWE stopped after three replies without valid bash calls.".into()));
                        }
                    } else {
                        mini_errors = 0;
                    }
                }
                // A swarm member went to sleep on the board (SWARM wait),
                // with nothing come in meanwhile.
                if self.parked() {
                    return;
                }
                continue;
            }
            // Files OAK's own commands changed aren't news to the model
            // (`Batch::finish` does this for the turns Oak runs itself).
            self.absorb_own_changes(&calls);
            // A done turn is the turn: its reply is written, its work (if the
            // provider ran any) is in the transcript, and Oak asks for
            // nothing more, unless a goal isn't finished: that keeps Quick
            // going as it keeps any model (`a_done_turn_carries_a_goal_on`).
            if done {
                // A card Quick asked mid-turn (an ASK alongside its calls)
                // gets its result in before the turn goes on or ends.
                if batch.asks_unsettled() {
                    batch.finish(&[], &stop);
                }
                if self.goal_step() {
                    continue;
                }
                return;
            }
        }
    }

    /// Messages and commands typed meanwhile ride along with the next
    /// request (the transcript ends in a user turn here, after the tool
    /// results, so they join it), and so do messages from other sessions.
    fn gather_input(&self) {
        self.absorb_notices();
        self.absorb_queued();
        let mut goal = self.take_commands();
        goal.extend(self.take_held());
        if !goal.is_empty() {
            self.push("user", goal);
        }
        let advisor_note = advisor::notice(&mut self.conv.lock().unwrap(), api::now_ms());
        if let Some(note) = advisor_note {
            self.push("user", vec![oak::text(&note)]);
        }
        self.report_changes();
    }

    /// The reply was declined by a safety classifier (the partial reply is
    /// dropped): it is retried on the same schedule as failed requests,
    /// then every minute and a half until it goes through or the user
    /// interrupts. Messages typed meanwhile go with the next try. False
    /// when the turn ends instead.
    fn wait_after_refusal(&self, refusals: u32, detail: &str) -> bool {
        let why = detail.trim();
        let why = if why.is_empty() {
            String::new()
        } else {
            format!(" ({why})")
        };
        let wait = api::retry_wait(refusals);
        let of = if refusals <= api::RETRIES {
            format!("{refusals}/{}", api::RETRIES)
        } else {
            refusals.to_string()
        };
        self.set(|l| {
            l.status = format!(
                "Retry {of} in {wait}s after: a safety classifier declined the request{why}"
            )
        });
        self.retry_sleep(Duration::from_secs(wait)) || self.absorb_queued()
    }

    /// Adds a complete reply to the transcript; returns its tool calls.
    /// Unslop: the transcript shows the text rewritten; the model's own
    /// text stays as it is, and is what gets sent.
    fn keep_reply(&self, mut blocks: Vec<Value>) -> Vec<Value> {
        if let Some(run) = &self.live.lock().unwrap().external {
            run.reply(&blocks);
        }
        let calls: Vec<Value> = blocks.iter().filter(|b| oak::is_call(b)).cloned().collect();
        for b in &mut blocks {
            b.as_object_mut().unwrap().remove("_oak_raw");
        }
        if !blocks.is_empty() {
            let unslop = crate::rewrites::applies(&self.conv.lock().unwrap())
                && crate::rewrites::mark(&mut blocks);
            let rewrote = blocks
                .iter()
                .any(|b| b.get(crate::rewrites::key()).is_some());
            self.push("assistant", blocks);
            if unslop {
                crate::rewrites::start(&self.conv, &self.ctx);
            } else if rewrote {
                // Thinking rewritten while the reply streamed in.
                crate::rewrites::settle(&self.conv);
            }
        }
        calls
    }
}

/// A tool call's result block.
fn result_block(call: &Value, content: Value, is_error: bool) -> Value {
    oak::tool_result(&call["id"], content, is_error)
}

/// Reverts the conversation to before block `block` of message `msg`,
/// which must still be `was`: that block and everything after it go, and
/// so do the transcript lines after it and a summary that covered any of
/// it. Files aren't touched. False if the conversation no longer matches.
///
/// In a user message the earlier blocks (tool results) stay. In a reply
/// the earlier blocks stay too, unless only thinking is left (thinking at
/// the end of a reply goes with what it led to); a call among them keeps
/// its result, and the results of the calls cut go with them. The
/// conversation then ends where it can take a new message from the user.
/// (A fork goes back this far too: `crate::fork`.)
pub(crate) fn revert_to(c: &mut Conversation, msg: usize, block: usize, was: &Value) -> bool {
    let Some(m) = c.messages.get_mut(msg) else {
        return false;
    };
    let user = m["role"] == "user";
    let Some(content) = m["content"].as_array_mut() else {
        return false;
    };
    let matches = match content.get(block) {
        Some(b) if user => b == was,
        Some(b) => same_block(b, was),
        None => false,
    };
    if !matches {
        return false;
    }
    content.truncate(block);
    if !user {
        while content.last().is_some_and(oak::is_reasoning) {
            content.pop();
        }
    }
    let calls: Vec<Value> = content
        .iter()
        .filter(|b| oak::is_call(b))
        .cloned()
        .collect();
    let keep = !content.is_empty();
    // The kept calls' results, from the user turn after the reply (a call
    // whose result never came gets the one a stopped call gets).
    let results: Vec<Value> = if user || calls.is_empty() {
        vec![]
    } else {
        let next: Vec<Value> = c
            .messages
            .get(msg + 1)
            .filter(|m| m["role"] == "user")
            .and_then(|m| m["content"].as_array())
            .cloned()
            .unwrap_or_default();
        calls
            .iter()
            .map(|call| {
                next.iter()
                    .find(|r| oak::is_result(r) && r["call_id"] == call["id"])
                    .cloned()
                    .unwrap_or_else(|| result_block(call, json!(STOPPED_RESULT), true))
            })
            .collect()
    };
    cut_messages(c, if keep { msg + 1 } else { msg }, msg);
    if !results.is_empty() {
        c.messages.push(json!({"role": "user", "content": results}));
    }
    true
}

/// Reverts the conversation to its first `n` messages (before a reply that
/// was streaming in): what came after them goes. False if it has fewer.
pub(crate) fn revert_to_end(c: &mut Conversation, n: usize) -> bool {
    if c.messages.len() < n {
        return false;
    }
    cut_messages(c, n, n);
    true
}

/// How many summaries back a revert can restore what was sent
/// (`Conversation::earlier`).
const EARLIER_KEPT: usize = 8;

/// Puts a summary in force, keeping what requests went with until then for
/// a revert to before its cut (`cut_messages`).
pub(crate) fn install_summary(
    c: &mut Conversation,
    summary: Summary,
    saved: u64,
    cost: rolling::Cost,
) {
    let earlier = store::Earlier {
        summary: c.rolling.summary.clone(),
        cold: c.rolling.cold,
        measured: c.rolling.measured.clone(),
        prefix: (*c.prefix).clone(),
        memory: c.memory.clone(),
    };
    c.earlier.push(earlier);
    if c.earlier.len() > EARLIER_KEPT {
        c.earlier.remove(0);
    }
    c.rolling.apply(summary, saved, cost);
    // Quick's thread holds what the summary replaced, and Quick's agent
    // reads its thread: the conversation goes on in a fresh one, which the
    // next request to Quick sends the summary and all after it
    // (`open_compacted_thread`), whichever model the summary was made for.
    if let Some(next) = crate::quick::recovery::compacted_session(&c.id, c.quick_session.as_ref()) {
        c.quick_session = Some(next);
    }
}

/// A Quick thread a summary opened (`recovery::Session::compacted`) starts
/// where the conversation is now: its first request sends it all (the
/// summary and after it), as a revert's fresh thread is sent. Done when the
/// request is made, not when the summary lands, so a turn that ran on the
/// old thread meanwhile isn't taken as the new one's.
pub(crate) fn open_compacted_thread(c: &mut Conversation) {
    if !c.quick_session.as_ref().is_some_and(|q| q.compacted) {
        return;
    }
    let n = c.messages.len();
    // What it is sent, in Oak's units, for Quick's count of it
    // (`note_quick_start`).
    let base = c.rolling.base();
    let sent = quick_view_size(c, n, base);
    if let Some(q) = c.quick_session.as_mut() {
        q.compacted = false;
        q.from = Some(n);
        q.sent = Some(sent);
    }
}

/// Quick counted `start` tokens of the thread a summary opened, once it read
/// the conversation back (`quick::take_start`): how that compares with what
/// it was sent (`Session::sent`) sizes the next summary's kept part
/// (`quick_keep`). Its own prompt and Oak's briefing are in the count, and
/// the reads' results are its tokens, not Oak's estimate, so the thread
/// starts well above what Oak's copy says.
pub(crate) fn note_quick_start(c: &mut Conversation, start: u64) {
    let Some(sent) = c.quick_session.as_mut().and_then(|q| q.sent.take()).filter(|&s| s > 0) else {
        return;
    };
    let ratio = (start as f64 / sent as f64).clamp(0.5, 10.0);
    // (Steadied over summaries: one start can be off, its turn's work in it.)
    c.rolling.quick_ratio = Some(c.rolling.quick_ratio.map_or(ratio, |r| (r + ratio) / 2.0));
    c.rolling.quick_start = start;
}

/// Keeps the first `n` messages, `changed` being the first one that is no
/// longer as it was: the transcript lines after it go, and so does a
/// summary that covered it. What requests went with before that summary
/// comes back as it was sent (the summary before it, the system prompt,
/// tools, session memory and system messages), so they send what they did
/// then, and its prompt cache, if it still lives, is read again. Only where
/// that wasn't kept (an older Oak's summary, or more than `EARLIER_KEPT`
/// back) is it rebuilt.
fn cut_messages(c: &mut Conversation, n: usize, changed: usize) {
    c.messages.truncate(n);
    c.marks.retain(|m| m.at <= changed);
    if c.rolling.summary.as_ref().is_some_and(|s| s.cut > changed) {
        c.rolling.summary = None;
        c.rolling.measured.clear();
        while let Some(e) = c.earlier.pop() {
            if e.summary.as_ref().is_none_or(|s| s.cut <= changed) {
                c.rolling.summary = e.summary;
                c.rolling.cold = e.cold;
                c.rolling.measured = e.measured;
                *c.prefix = e.prefix;
                c.memory = e.memory;
                break;
            }
        }
    }
    c.prefix.reverted(&c.messages);
    c.rolling.measured.retain(|m| m.n <= changed);
    c.limit_wait = None;
}

/// Whether a reply's block is still `was`, the one the user saw: OAK adds
/// its own fields to a reply's blocks after the fact (a rewrite, token
/// counts), so only what the model sent counts.
fn same_block(b: &Value, was: &Value) -> bool {
    ["type", "id", "text", "sig", "data", "input"]
        .iter()
        .all(|k| b.get(k) == was.get(k))
}

/// The result of a call that a revert keeps but whose result never came.
const STOPPED_RESULT: &str = "No result: the user stopped this call before it finished. Check its effects before relying on them.";

/// The result given to a tool call whose own result never made it into
/// the transcript (OAK closed or crashed while it ran).
const LOST_RESULT: &str = "No result: Oak closed while this call was running, so it may not have finished. Check its effects before relying on them, and run it again if needed.";

/// The first message (index) with a call that has no result, in messages
/// as JSON, as `answer_lost_calls` would find; `Some(None)` when there is
/// none, None when they don't read as it expects.
fn lost_calls_in(messages: &[&[u8]]) -> Option<Option<usize>> {
    #[derive(serde::Deserialize)]
    struct Message<'a> {
        #[serde(default)]
        role: Value,
        #[serde(default, borrow)]
        content: Option<&'a serde_json::value::RawValue>,
    }
    #[derive(serde::Deserialize)]
    struct Block {
        #[serde(default, rename = "type")]
        kind: Value,
        #[serde(default)]
        id: Value,
        #[serde(default)]
        call_id: Value,
    }
    // Each message's role and its blocks' kinds and ids, nothing else.
    let read = |m: &[u8]| -> Option<(Value, Vec<Block>)> {
        let m: Message = serde_json::from_slice(m).ok()?;
        let blocks = match m.content {
            Some(c) if c.get().trim_start().starts_with('[') => {
                serde_json::from_str(c.get()).ok()?
            }
            _ => vec![],
        };
        Some((m.role, blocks))
    };
    // From the end, with the message after each.
    let mut next: Option<(Value, Vec<Block>)> = None;
    let mut first = None;
    for (i, m) in messages.iter().enumerate().rev() {
        let (role, blocks) = read(m)?;
        let mut calls = blocks.iter().filter(|b| b.kind == "tool_call").peekable();
        if role == "assistant" && calls.peek().is_some() {
            let answered: Option<Vec<&Value>> = match &next {
                Some((role, next)) if *role == "user" => Some(
                    next.iter()
                        .filter(|b| b.kind == "tool_result")
                        .map(|b| &b.call_id)
                        .collect(),
                ),
                Some(_) => None, // two replies in a row: not something it mends
                None => Some(vec![]),
            };
            if let Some(answered) = answered
                && calls.any(|call| !answered.contains(&&call.id))
            {
                first = Some(i);
            }
        }
        next = Some((role, blocks));
    }
    Some(first)
}

/// Looks for calls without a result in a conversation as it is read from
/// its file (`raw`, its messages' JSON), as `answer_lost_calls` will: it
/// then reads only from the first.
pub(crate) fn look_for_lost_calls(c: &mut Conversation, raw: &[&[u8]]) {
    c.messages.lost_from = lost_calls_in(raw).unwrap_or(Some(0));
}

/// Gives every tool call without a result one (`LOST_RESULT`), so the
/// transcript is valid again: the APIs refuse a call not answered by a
/// result in the next message. Calls are saved before they run and
/// their results after, so closing OAK meanwhile leaves them unanswered.
/// The results go first in the next user message (where the API wants
/// them), or in a new one at the end. True if anything changed.
pub(crate) fn answer_lost_calls(c: &mut Conversation) -> bool {
    answer_lost_calls_but(c, |_| false).0
}

/// `answer_lost_calls`, except for the calls of the turn under way (the
/// last reply, with at most its results after it) that `carry_on` picks:
/// they stay unanswered, to run again, and are returned.
pub(crate) fn answer_lost_calls_but(
    c: &mut Conversation,
    carry_on: impl Fn(&Value) -> bool,
) -> (bool, Vec<Value>) {
    // Not yet read from its file, and none found there (every conversation
    // is looked at, at every start): nothing is read. Otherwise, what is
    // held is looked at, and the messages on disk from the first found.
    if !c.messages.loaded() && c.messages.lost_from.is_none() {
        return (false, vec![]);
    }
    if let Some(i) = c.messages.lost_from.take() {
        c.messages.load_from(i);
    }
    let n = c.messages.len();
    let role = |i: usize| c.messages[i]["role"].clone();
    let under_way = match n {
        0 => None,
        _ if role(n - 1) == "assistant" => Some(n - 1),
        _ if n >= 2 && role(n - 1) == "user" && role(n - 2) == "assistant" => Some(n - 2),
        _ => None,
    };
    let mut kept = vec![];
    let mut changed = false;
    for i in c.messages.base()..n {
        // (Looked at in place: nearly every call has its result.)
        let m = &c.messages[i];
        if m["role"] != "assistant" {
            continue;
        }
        let calls = || {
            m["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| oak::is_call(b))
        };
        if calls().next().is_none() {
            continue;
        }
        let answered: Vec<&Value> = match c.messages.get(i + 1) {
            Some(next) if next["role"] == "user" => next["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| oak::is_result(b))
                .map(|b| &b["call_id"])
                .collect(),
            Some(_) => continue, // two replies in a row: not something this can mend
            None => vec![],
        };
        let (carried, lost): (Vec<&Value>, Vec<&Value>) = calls()
            .filter(|call| !answered.contains(&&call["id"]))
            .partition(|call| under_way == Some(i) && carry_on(call));
        kept.extend(carried.into_iter().cloned());
        let lost: Vec<Value> = lost
            .into_iter()
            .map(|call| result_block(call, json!(LOST_RESULT), true))
            .collect();
        if lost.is_empty() {
            continue;
        }
        changed = true;
        match c.messages.get_mut(i + 1) {
            Some(next) => {
                let rest = match next["content"].take() {
                    Value::Array(a) => a,
                    Value::String(s) if !s.is_empty() => vec![oak::text(&s)],
                    _ => vec![],
                };
                next["content"] = Value::Array(lost.into_iter().chain(rest).collect());
            }
            None => c.messages.push(json!({"role": "user", "content": lost})),
        }
    }
    (changed, kept)
}

/// Whether `call` is a TASK wait on one of `tasks` (one Oak closed on can
/// carry on: the task is still there, running or not).
fn waits_on_known_task(call: &Value, tasks: &Tasks) -> bool {
    matches!(
        tools::canonical(call["name"].as_str().unwrap_or(""), &call["input"]),
        Ok((name, input))
            if (matches!(name.as_str(), "TASK_WAIT" | "TASK_CONTINUE")
                || (tools::LEAN
                    && name == "EXECUTE"
                    && input["action"]
                        .as_str()
                        .is_some_and(|a| a.trim().eq_ignore_ascii_case("continue"))))
                && input["id"].as_u64().is_some_and(|id| tasks.get(id).is_some())
    )
}

/// At start: the records of the TASK waits Oak closed on (`waits`, their
/// calls) carry on from `now`, keeping the time waited until Oak closed
/// (`closed_ms`, when its task records were saved last) and adding the
/// time it was closed. The records of other waits go. True if they changed.
fn carry_waits(c: &mut Conversation, waits: &[Value], closed_ms: Option<i64>, now: i64) -> bool {
    let mut carried = vec![];
    for call in waits {
        let id = call["id"].as_str().unwrap_or("");
        let was = c.task_waits.iter().find(|w| w.call == id).cloned();
        // (Without a record: since the call came in.)
        let was = was.unwrap_or_else(|| store::TaskWait {
            call: id.into(),
            since: call["_oak_at"].as_i64().unwrap_or(now).min(now),
            ..Default::default()
        });
        // (After a crash the records may predate the wait: then none of it
        // counts as waited.)
        let closed = closed_ms.unwrap_or(was.since).clamp(was.since, now);
        carried.push(store::TaskWait {
            call: was.call,
            since: now,
            waited_ms: was.waited_ms + (closed - was.since),
            closed_ms: was.closed_ms + (now - closed),
        });
    }
    let changed = carried != c.task_waits;
    c.task_waits = carried;
    changed
}

/// Applies a command to the conversation: the block telling the model
/// (for a goal) and the line for the transcript.
/// Why a chat (`chat`) can't be served by `provider`: Freebuff's own
/// agent works on a project (its prompt and tools, a snapshot of the
/// folder), and a plugin's models (`crate::provided`) don't serve chats.
/// None for every other provider, and for every conversation that isn't a
/// chat.
/// The fallback `c` moves to when its model fails: the first of its
/// fallbacks, in order, that is not its model now nor one `tried` this turn,
/// that a chat or Code Mode can use, and that `ready` says can take a
/// request now (`providers::Kind::ready`).
pub(crate) fn pick_fallback(
    c: &Conversation,
    tried: &[(api::Provider, String)],
    ready: impl Fn(api::Provider, &str) -> bool,
) -> Option<store::Fallback> {
    let now = (c.provider(), c.model.as_str());
    c.fallbacks
        .iter()
        .find(|f| {
            (f.provider, f.model.as_str()) != now
                && !tried.iter().any(|(p, m)| *p == f.provider && *m == f.model)
                && chat_refuses_provider(c.chat, f.provider).is_none()
                && code_mode_refuses_provider(c.code_mode, f.provider).is_none()
                && (!c.mini_swe || mini_swe::refuses_provider(f.provider).is_none())
                && mix_refuses_provider(c.mix.is_some(), f.provider).is_none()
                && ready(f.provider, &f.model)
        })
        .cloned()
}

/// Why a model failed, as a fallback's transcript line has it: one line,
/// clipped.
fn fallback_reason(why: &str) -> String {
    let line = tools::one_line(why);
    if line.chars().count() <= 200 {
        line
    } else {
        format!("{}…", line.head(199))
    }
}

pub(crate) const FREEBUFF_NATIVE_GOAL: &str = "Oak goals require extra Oak tools. Turn off ‘Use only Freebuff’s tools’ for a new conversation to use goals.";

pub(crate) fn chat_refuses_provider(chat: bool, provider: api::Provider) -> Option<String> {
    match provider {
        _ if !chat => None,
        api::Provider::Freebuff => Some(
            "Freebuff can't serve a chat: its agent works on a project. Switch to another model."
                .to_string(),
        ),
        api::Provider::Plugin => Some(format!(
            "{} can't serve a chat. Switch to another model.",
            crate::provided::name()
        )),
        _ => None,
    }
}

/// Why a Code Mode conversation can't be served by `provider`: Freebuff
/// sends its own agent's tools, not REPL, and a plugin's models don't serve
/// Code Mode.
pub(crate) fn code_mode_refuses_provider(
    code_mode: bool,
    provider: api::Provider,
) -> Option<String> {
    match provider {
        _ if !code_mode => None,
        api::Provider::Freebuff => Some(
            "Freebuff can't serve Code Mode: its agent has its own tools. Switch to another model."
                .to_string(),
        ),
        api::Provider::Plugin => Some(format!(
            "{} can't serve Code Mode. Switch to another model.",
            crate::provided::name()
        )),
        _ => None,
    }
}

/// Why a Mix conversation (`crate::mix`) can't be served by `provider`:
/// Freebuff sends its own agent's tools, without SWITCH, and a plugin's
/// models don't serve a Mix.
pub(crate) fn mix_refuses_provider(mix: bool, provider: api::Provider) -> Option<String> {
    match provider {
        _ if !mix => None,
        api::Provider::Freebuff => Some(
            "Freebuff can't serve a Mix: its agent has its own tools. Switch to another model."
                .to_string(),
        ),
        api::Provider::Plugin => Some(format!(
            "{} can't serve a Mix. Switch to another model.",
            crate::provided::name()
        )),
        _ => None,
    }
}

/// Does `cmd` to `c`: the block telling the model about a new goal, if any,
/// and the transcript line to show for it, if any.
fn apply_command(
    c: &mut Conversation,
    cmd: Command,
) -> (Option<Value>, Option<(MarkKind, String)>) {
    match cmd {
        Command::Goal(goal, endless) => {
            let cleared = goal.is_empty();
            // On agy's harness: the goal as agy's /goal command (`agy`).
            let on_agy = agy::on(c);
            let note = if cleared {
                if on_agy { String::new() } else { "The user cleared the goal: you no longer need to call GOAL.".to_string() }
            } else if on_agy {
                c.agy.goal = Some(crate::antigravity::agy::Goal { text: goal.clone(), start_ms: api::now_ms(), continuations: 0 });
                format!("/goal {goal}")
            } else {
                goal_prompt(&goal, endless)
            };
            if cleared {
                c.agy.goal = None;
            }
            // A cleared goal gives the model nothing to do: its note waits
            // for the next request. A new goal supersedes a waiting one.
            c.held.clear();
            if cleared && !note.is_empty() {
                c.held.push(note.clone());
            }
            // A plugin's model has the goal's tools only while there is one
            // (it can't reach a tool missing from its list): they come and
            // go at once, so its prefix is renewed. Every other model always
            // has them, so a goal changes nothing before the conversation.
            if crate::local::basic_tools(&c.model) && c.goal.is_empty() != cleared {
                c.cache.cold();
            }
            c.goal = goal.clone();
            c.goal_endless = endless && !cleared;
            c.goal_justification.clear();
            c.goal_finished = false;
            c.goal_paused = false;
            (
                (!cleared).then(|| goal_block(&note)),
                Some((MarkKind::Goal, goal)),
            )
        }
        Command::Effort(e) => {
            // Claude's effort is part of its cache key: the next request
            // writes it all, which makes it a moment to bring the prefix up
            // to date. Unless it can change per message (`crate::prefix`).
            let per_message = crate::prefix::mode(c.provider(), &c.model)
                == Some(crate::prefix::Mode::Claude)
                && crate::prefix::supports_effort(&c.model);
            if e != c.effort && c.provider() == api::Provider::Claude && !per_message {
                c.cache.cold();
            }
            c.effort = e.clone();
            (None, Some((MarkKind::Effort, e)))
        }
        // The model isn't told, and the transcript gets no line for it: the
        // switch is seamless (the session box's model row shows it). The
        // effort stays as set, and goes as the new model takes it
        // (`effort_for`).
        Command::Model(p, m) => {
            if m != c.model || Some(p) != c.provider {
                let left = (c.provider(), std::mem::take(&mut c.model));
                c.model = m.clone();
                switch_cache(c, left, p);
                // Another model may be served elsewhere on OpenRouter.
                c.served_by.clear();
            }
            // In a Mix, the model picked (in the session box, or a fallback)
            // takes the place of the one it is on, planner or executor.
            if let Some(mix) = c.mix.as_mut() {
                let now = mix.current_mut();
                (now.provider, now.model) = (p, m.clone());
            }
            c.provider = Some(p);
            (None, None)
        }
        // On agy's harness, /swarm goes as typed: agy's prompt has the
        // skill, and the swarm starts with its first worker (`agy`).
        Command::Swarm(task) if agy::on(c) => {
            let text = format!("/swarm {}", task.trim());
            (Some(goal_block(&text)), Some((MarkKind::Swarm, task)))
        }
        Command::Swarm(task) => {
            let text = swarm::start(c, &task);
            (Some(goal_block(&text)), Some((MarkKind::Swarm, task)))
        }
    }
}

/// What Claude's prompt cache held for a conversation (by id) when it moved
/// off the Claude model that wrote it (`switch_cache`): the model, the
/// effort (part of the cache's key where it can't change per message), and
/// the cache's state then.
static CLAUDE_CACHES: std::sync::LazyLock<Mutex<ClaudeCaches>> = std::sync::LazyLock::new(Default::default);

/// By conversation id: the Claude model, the effort and the cache's state.
type ClaudeCaches = std::collections::HashMap<String, (String, String, crate::cache_ttl::State)>;

/// The prompt cache across a switch from `left` (provider, model) to
/// `c.model` on `to`. The new model has none of the conversation cached:
/// cold. But what a Claude model cached lives on at Anthropic, for its
/// lifetime, while the conversation is elsewhere (Quick, another model):
/// back on that model, the state as it left it comes back, so its entries
/// still alive are read (an hour's kept warm by its anchor) rather than
/// written again (`cache_choice`). Entries since past their lifetime, or
/// in another summary's view, count as dead there as always.
fn switch_cache(c: &mut Conversation, left: (api::Provider, String), to: api::Provider) {
    // (A conversation without an id, a test's, keeps nothing.)
    if c.id.is_empty() {
        return c.cache.cold();
    }
    let mut kept = CLAUDE_CACHES.lock().unwrap();
    // (An effort set meanwhile is another cache, unless it goes per message.)
    let same_key = |model: &str, effort: &str| {
        model == c.model && (effort == c.effort || crate::prefix::supports_effort(model))
    };
    let back = match kept.get(&c.id) {
        Some((model, effort, _)) if to == api::Provider::Claude && same_key(model, effort) => {
            kept.remove(&c.id).map(|(.., state)| state)
        }
        _ => None,
    };
    if left.0 == api::Provider::Claude && !left.1.is_empty() {
        kept.insert(c.id.clone(), (left.1, c.effort.clone(), c.cache.clone()));
    }
    drop(kept);
    match back {
        Some(state) => c.cache = state,
        None => c.cache.cold(),
    }
}

/// How long the cache of `c`'s next request (`messages` long) should live:
/// the setting's, or with it on auto the conversation's own pick
/// (`cache_ttl`). Only Claude has the choice.
fn cache_choice(
    c: &Conversation,
    provider: api::Provider,
    messages: usize,
    now: i64,
) -> crate::cache_ttl::Choice {
    let five = crate::cache_ttl::Choice {
        ttl: oak::Ttl::FiveMinutes,
        anchor: None,
    };
    if provider != api::Provider::Claude {
        return five;
    }
    if let Some(ttl) = api::cache_fixed() {
        return crate::cache_ttl::Choice { ttl, anchor: None };
    }
    // Kept warm while idle, five minutes beats an hour (replayed: the
    // hour's double write price buys nothing pings don't).
    if api::keep_alive() {
        return five;
    }
    // The context rolls over at the trigger, or else fills the window.
    let window = api::context_window(&c.model).unwrap_or(200_000);
    let limit = if c.rolling.off {
        window
    } else {
        rolling::config_of(c).trigger.min(window)
    };
    let choice = c
        .cache
        .choose(now, c.rolling.context, c.rolling.base(), limit);
    // An anchor past the messages (they changed) is no anchor.
    crate::cache_ttl::Choice {
        anchor: choice.anchor.filter(|&i| i + 1 < messages),
        ..choice
    }
}

/// The provider that wrote a reply's block (`Kind::id`), as the transcript
/// keeps it: never sent (an `_oak_` key). A provider that keeps the
/// conversation itself (Quick) is sent what it didn't write since it last
/// replied (`unseen_by`).
pub(crate) const BY_KEY: &str = "_oak_by";

/// The transcript's marks for a conversation that went on in a fresh Quick
/// thread (`Worker::move_quick_thread`).
const QUICK_LIMIT_MARK: &str = "Continued in a fresh AWS Quick thread on another account (usage limit), with the whole conversation";
const QUICK_RATE_MARK: &str = "Continued in a fresh AWS Quick thread on another account (rate limit), with the whole conversation";
const QUICK_FILTER_MARK: &str = "Continued in a fresh AWS Quick thread on another account (its content filter stopped the replies), with the whole conversation";

/// Why a Quick conversation goes on on another account (`Worker::handoff_quick`).
#[derive(Clone, Copy, PartialEq)]
enum QuickMove {
    /// The account reached its usage limit.
    Limit,
    /// It was rate-limited.
    Rate,
    /// Its content filter stopped the reply (`recovery::content_filtered`).
    Filter,
}
const QUICK_DEVICE_MARK: &str = "Continued in a fresh AWS Quick thread (the last one couldn't reach this device), with the whole conversation";

/// Whether message `m` opens a fresh Quick thread (`recovery::FRESH_KEY`).
fn opens_quick_thread(m: &Value) -> bool {
    m["content"]
        .as_array()
        .is_some_and(|c| c.iter().any(|b| b.get(crate::quick::recovery::FRESH_KEY).is_some()))
}

/// Where the newest fresh Quick thread opened in `messages`: the message
/// and the block marked `recovery::FRESH_KEY`.
fn fresh_thread_at(messages: &[Value]) -> Option<(usize, usize)> {
    messages.iter().enumerate().rev().find_map(|(k, m)| {
        let blocks = m["content"].as_array()?;
        let i = blocks.iter().rposition(|b| b.get(crate::quick::recovery::FRESH_KEY).is_some())?;
        Some((k, i))
    })
}

/// What another provider's model reads where Oak told Quick to get its
/// thread going again (`is_quick_recovery`): the turn before was cut short.
pub(crate) const CARRY_ON: &str = "[Oak] The previous reply was cut short. Continue the existing task from where it left off, respecting its constraints. Check the results and current state before repeating any work.";

/// Whether user-turn block `b` is one of Oak's messages to Quick about its
/// own thread (`quick::recovery`): asking it to look for this device again,
/// to go on after a service error, or opening a fresh thread. Only Quick
/// has the tools and threads they speak of.
fn is_quick_recovery(b: &Value) -> bool {
    use crate::quick::recovery;
    b["_oak_context"] == true
        && (b.get(recovery::FRESH_KEY).is_some()
            || b["text"].as_str().is_some_and(|t| {
                [recovery::DEVICE_RETRY, recovery::ERROR_RETRY, recovery::YIELD_RETRY, recovery::LIMIT_FRESH, recovery::RATE_FRESH, recovery::FILTER_FRESH, recovery::DEVICE_FRESH].contains(&t)
            }))
}

/// What a reply Quick wrote on another conversation's thread is marked as
/// written by (`BY_KEY`) in a fork of it: not this conversation's Quick,
/// whose thread is a new one (`quick_replies_elsewhere`).
const QUICK_ELSEWHERE: &str = "quick-other-thread";

/// For a fork (`crate::fork`), which goes on in a Quick thread of its own,
/// a new one: the replies Quick wrote are on the source's thread, so they
/// count as another model's (`unseen_by` sends them, with the rest of the
/// conversation, to the fork's thread) and Quick hears it all, Oak's
/// briefing too, from its first request (`quick::moved_out`).
pub(crate) fn quick_replies_elsewhere(c: &mut Conversation) {
    let quick = api::Provider::Quick.id();
    c.messages.load_all();
    // The messages Quick took in mid-turn (`quick::STEERED_KEY`) are in the
    // old thread only: the new one is sent them with the rest.
    let steered = |m: &Value| {
        m["role"] == "user"
            && m["content"].as_array().is_some_and(|b| b.iter().any(|b| b.get(crate::quick::STEERED_KEY).is_some()))
    };
    let by_quick = |m: &Value| {
        m["role"] == "assistant" && m["content"].as_array().is_some_and(|b| b.iter().any(|b| b[BY_KEY] == quick))
    };
    // Read first, then change them all in one pass, and only when there is
    // something to change: each `messages[k]` taken to change re-reads every
    // message after the last one changed (`Messages::changed`), which made a
    // revert or fork of a long conversation quadratic, and it ran under the
    // conversation's lock, so the window froze.
    let (mut any_steered, mut any) = (false, false);
    for k in 0..c.messages.len() {
        let m = &c.messages[k];
        any_steered |= steered(m);
        any |= by_quick(m);
    }
    if any_steered || any {
        for m in c.messages.iter_mut() {
            let (s, q) = (steered(m), by_quick(m));
            if !(s || q) {
                continue;
            }
            for b in m["content"].as_array_mut().into_iter().flatten() {
                if s && let Some(o) = b.as_object_mut() {
                    o.remove(crate::quick::STEERED_KEY);
                }
                if q && b[BY_KEY] == quick {
                    b[BY_KEY] = json!(QUICK_ELSEWHERE);
                }
            }
        }
    }
    if any {
        crate::quick::moved_out(&c.id, "for the fork");
    }
}

/// Whether Quick's thread holds any of conversation `c` from message `from`
/// on, which a revert there takes out: a reply Quick wrote there, or anything
/// at all while the conversation is on Quick (its newest message, and the
/// start of a reply, may be in the thread before the reply is back).
fn quick_holds(c: &mut Conversation, from: usize) -> bool {
    if c.provider() == api::Provider::Quick {
        return true;
    }
    let quick = api::Provider::Quick.id();
    // (Only what the revert takes out is read.)
    c.messages.load_from(from.min(c.messages.len()));
    (from..c.messages.len()).any(|k| written_by(&c.messages[k]) == Some(quick))
}

/// A revert took out what conversation `c`'s Quick thread holds. Quick's
/// service can't take messages out of a thread, and the thread's history is
/// what Quick's agent reads, so it would go on from what was reverted: the
/// conversation goes on in a fresh thread on the same account instead, sent
/// the whole conversation as it is now, with Oak's briefing, until Quick
/// replies there (`unseen_by`, `for_provider`). The thread says where it
/// starts (`Session::from`, the messages there are now) rather than marking
/// Quick's earlier replies, so a revert changes no message and costs the same
/// however long the conversation (`reverting_a_long_saved_quick_conversation_is_quick`).
/// Nothing is done for a conversation that never had a Quick thread (no seat).
pub(crate) fn quick_thread_reverted(c: &mut Conversation) {
    let Some(mut next) = crate::quick::recovery::fresh_session(&c.id) else {
        return;
    };
    next.from = Some(c.messages.len());
    next.why = Some(crate::quick::recovery::WHY_REVERT.into());
    c.quick_session = Some(next);
}

/// On a user message Oak sent Quick as a thread's next message: the thread,
/// the account and the `message_id` it went as (`quick::turn::Sent`), so a
/// revert to before it can go on as Quick's own edit of it.
pub(crate) const QUICK_MSG_KEY: &str = "_oak_quick_msg";

/// The `message_id` of the user message Quick's own edit would take conversation
/// `c`'s thread back to for a revert to `to`, as its app's edit of a message
/// does: the first message after the newest reply the revert keeps whole,
/// when Oak sent it as a message on the thread the conversation is on now,
/// on its account (`QUICK_MSG_KEY`). Quick's thread then holds what the
/// conversation keeps before it; the user turns kept from it on go with the
/// next message, the edit (`quick::new_user_text`). None when the revert
/// keeps part of a reply (Quick has no edit for that), or that message
/// wasn't sent on this thread (another provider's turn, a thread since left,
/// a message from before Oak kept them): a fresh thread then.
fn quick_edit_target(c: &mut Conversation, to: &RevertTo) -> Option<String> {
    let kept = match to {
        RevertTo::Block(msg, block, _) => {
            c.messages.load_from(*msg);
            let m = c.messages.get(*msg)?;
            if *block == 0 {
                *msg
            } else if m["role"] == "assistant" {
                // (Only thinking left goes too: `revert_to`.)
                let left = m["content"].as_array()?.iter().take(*block).any(|b| !oak::is_reasoning(b));
                if left {
                    return None;
                }
                *msg
            } else {
                *msg + 1
            }
        }
        RevertTo::End(n) => *n,
    };
    // The newest reply before `kept`, reading back only as far as it.
    let mut at = kept.min(c.messages.len());
    while at > 0 {
        if at <= c.messages.base() {
            c.messages.load_from(at.saturating_sub(64));
        }
        if c.messages[at - 1]["role"] == "assistant" {
            break;
        }
        at -= 1;
    }
    let sent = &c.messages.get(at)?[QUICK_MSG_KEY];
    let thread = c.quick_session.as_ref().map_or_else(|| c.id.clone(), |q| q.thread.clone());
    let account = c
        .quick_session
        .as_ref()
        .map(|q| q.account.clone())
        .or_else(|| crate::rotation::seat(api::Provider::Quick, &c.id))?;
    (sent["thread"] == thread.as_str() && sent["account"] == account.as_str())
        .then(|| sent["id"].as_str().map(String::from))
        .flatten()
}

/// A revert took conversation `c`'s Quick thread back to before the user
/// message Oak sent there as `original` (`quick_edit_target`): it goes on in
/// the same thread, its next message going as Quick's edit of that one
/// (`recovery::Session::edit`), which takes it and all after it out of the
/// thread, as when the user edits a message in Quick's app. Not a fresh
/// thread sent the whole conversation again (`quick_thread_reverted`).
pub(crate) fn quick_thread_edited(c: &mut Conversation, original: String) {
    let n = c.messages.len();
    match c.quick_session.as_mut() {
        Some(q) => {
            q.edit = Some(original);
            if let Some(f) = q.from.as_mut() {
                *f = (*f).min(n);
            }
        }
        // The conversation's own thread (named for it) on its seat.
        None => match crate::rotation::seat(api::Provider::Quick, &c.id) {
            Some(account) => {
                c.quick_session = Some(crate::quick::recovery::Session {
                    account,
                    thread: c.id.clone(),
                    edit: Some(original),
                    ..Default::default()
                })
            }
            None => return quick_thread_reverted(c),
        },
    }
    // A turn parked on the thread would read on past the edit.
    crate::quick::turn::drop_parked(&c.id, false);
}

/// Where the user turn a request with conversation `c`'s first `n` messages
/// sent Quick begins: the first message after the newest reply among them,
/// which Quick's thread takes as its message. None when they end in a reply,
/// or it isn't among the messages held.
pub(crate) fn quick_turn_start(c: &Conversation, n: usize) -> Option<usize> {
    let n = n.min(c.messages.len());
    let base = c.messages.base();
    let mut at = n;
    while at > base && c.messages[at - 1]["role"] != "assistant" {
        at -= 1;
    }
    let reply_before = at > 0 && c.messages[at - 1]["role"] == "assistant";
    (at < n && (reply_before || at == 0)).then_some(at)
}

/// Keeps what a request with conversation `c`'s first `n` messages sent Quick
/// (`quick::turn::take_sent`) on the user message it was (`QUICK_MSG_KEY`),
/// for a revert to edit, and clears an edit that went (`Session::edit`). The
/// first message a user turn went as stays (Quick's thread has it from
/// there, a resend after it), unless an edit replaced it. True when the
/// conversation changed.
pub(crate) fn note_quick_sent(c: &mut Conversation, n: usize, sent: Vec<crate::quick::turn::Sent>) -> bool {
    let mut changed = false;
    for s in sent {
        if let Some(q) = c.quick_session.as_mut().filter(|q| q.thread == s.thread && q.edit.is_some()) {
            q.edit = None;
            changed = true;
        }
        let Some(at) = quick_turn_start(c, n) else { continue };
        let had = &c.messages[at][QUICK_MSG_KEY];
        if !s.edit && had["thread"] == s.thread.as_str() && had["account"] == s.account.as_str() {
            continue;
        }
        if let Some(m) = c.messages.get_mut(at) {
            m[QUICK_MSG_KEY] = json!({"thread": s.thread, "account": s.account, "id": s.id});
            changed = true;
        }
    }
    changed
}

/// A Quick request with conversation `c`'s first `n` messages is over, its
/// user turn having gone as `sent` (`quick::turn::take_sent`). When Quick
/// `replied`, its thread has the message: it is kept for a revert to edit
/// (`note_quick_sent`). When it didn't (an error, a refusal, a stop before
/// any reply) and the message was an edit, Quick may not have taken out
/// what the revert did, and its thread can't be trusted to lack it: the
/// conversation goes on in a fresh thread instead, sent all of it
/// (`quick_edit_failed`), so a failed edit costs a resend, never a thread
/// that still holds what was reverted. True when the conversation changed.
pub(crate) fn quick_request_over(
    c: &mut Conversation,
    n: usize,
    sent: Vec<crate::quick::turn::Sent>,
    replied: bool,
) -> bool {
    if replied {
        return note_quick_sent(c, n, sent);
    }
    let edited = sent.iter().any(|s| {
        s.edit && c.quick_session.as_ref().is_some_and(|q| q.thread == s.thread && q.edit.is_some())
    });
    if edited {
        quick_edit_failed(c);
    }
    edited
}

/// The edit a revert left Quick's thread to make (`Session::edit`) didn't
/// go through: the conversation goes on in a fresh thread on the same
/// account, as a revert Quick can't edit does (`quick_thread_reverted`).
fn quick_edit_failed(c: &mut Conversation) {
    let account = c.quick_session.as_ref().map(|q| q.account.clone()).unwrap_or_default();
    quick_thread_reverted(c);
    if let Some(q) = c.quick_session.as_mut().filter(|q| q.edit.is_some()) {
        // (No seat to open it on: the session's own account.)
        *q = crate::quick::recovery::Session {
            account,
            thread: crate::quick::hex_uuid(),
            from: Some(c.messages.len()),
            why: Some(crate::quick::recovery::WHY_REVERT.into()),
            ..Default::default()
        };
    }
}

/// Where conversation `c`'s Quick thread starts, when a revert opened it
/// (`recovery::Session::from`): none of the messages before it are in it.
fn quick_opened(c: &Conversation) -> Option<usize> {
    c.quick_session.as_ref().and_then(|q| q.from)
}

/// Marks each of a reply's blocks as written by `by`'s model.
fn mark_by(blocks: &mut [Value], by: Option<api::Provider>) {
    let Some(by) = by else { return };
    for b in blocks.iter_mut() {
        if let Some(o) = b.as_object_mut() {
            o.entry(BY_KEY).or_insert(json!(by.id()));
        }
    }
}

/// Which provider wrote assistant message `m`, as far as it says: its
/// blocks' `BY_KEY`, else (a reply from before Oak kept that) the provider
/// whose reasoning it has.
fn written_by(m: &Value) -> Option<&str> {
    let blocks = m["content"].as_array()?;
    blocks
        .iter()
        .find_map(|b| b[BY_KEY].as_str())
        .or_else(|| blocks.iter().filter(|b| oak::is_reasoning(b)).find_map(|b| b["by"].as_str()))
}

/// What of the conversation a provider that keeps its own copy of it
/// (Quick: a thread on its server, which a request only adds the newest
/// user turn to) hasn't seen, so a switch to it loses nothing: in the form
/// a request sends messages (`messages`: `request_messages` of the
/// `transcript`, whose summary cut is `cut`), what came after its own last
/// reply, once another provider's model replied since; or all of it (the
/// summary first) when another provider's model wrote some and it none, or
/// when its thread is a fresh one it hasn't replied on yet (the message that
/// opened it is marked `recovery::FRESH_KEY`: its replies before that are on
/// another thread).
/// Left out: the newest user turns' text and pictures (the request sends
/// them), and the results of its own calls (it has those). Empty when it has
/// seen everything, or nothing says otherwise (replies from before Oak
/// marked them, with no reasoning to tell).
#[cfg(test)]
fn unseen_by(transcript: &[Value], messages: &[Value], provider: api::Provider, cut: usize) -> Vec<Value> {
    unseen_since(transcript, messages, provider, cut, None)
}

/// `unseen_by`, for a thread a revert opened before transcript message
/// `opened` (`quick_opened`): Quick's replies before it are another thread's.
fn unseen_since(
    transcript: &[Value],
    messages: &[Value],
    provider: api::Provider,
    cut: usize,
    opened: Option<usize>,
) -> Vec<Value> {
    let n = transcript.len();
    let me = provider.id();
    let assistant = |k: &usize| transcript[*k]["role"] == "assistant";
    let marked = (cut..n).rev().find(|&k| opens_quick_thread(&transcript[k]));
    // The newer of the two: the message that opened it, or where a revert did.
    let fresh = match (marked, opened.map(|b| b.min(n)).filter(|&b| b >= cut)) {
        (Some(f), Some(b)) => Some(f.max(b)),
        (f, b) => f.or(b),
    };
    let mine = (fresh.unwrap_or(cut)..n)
        .rev()
        .filter(assistant)
        .find(|&k| written_by(&transcript[k]) == Some(me));
    let others = |from: usize| {
        (from..n)
            .filter(assistant)
            .any(|k| written_by(&transcript[k]).is_some_and(|by| by != me))
    };
    // Where the unseen part starts, in `messages` (whose last `n - cut`
    // are the transcript's from the cut on).
    let offset = messages.len().saturating_sub(n - cut);
    let from = match mine {
        Some(k) if others(k + 1) => offset + (k - cut) + 1,
        // Its own replies are all before the summary's cut, or there are
        // none: the summary and all after it.
        None if fresh.is_some() || others(cut) => 0,
        _ => return vec![],
    };
    let mut out: Vec<Value> = messages[from.min(messages.len())..].to_vec();
    // The newest user turns' text and pictures go as the message itself.
    let last = out.iter().rposition(|m| m["role"] == "assistant").map_or(0, |i| i + 1);
    for m in &mut out[last..] {
        if let Some(c) = m["content"].as_array_mut() {
            c.retain(|b| !oak::is(b, "text") && !oak::is(b, "image"));
        }
    }
    // Results of calls made before (its own model's).
    let calls: std::collections::HashSet<String> = out
        .iter()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|b| oak::is_call(b))
        .filter_map(|b| b["id"].as_str().map(String::from))
        .collect();
    for m in &mut out {
        if let Some(c) = m["content"].as_array_mut() {
            // (A decision card's answers are the user's: Quick's thread
            // has the card, not what was answered, `quick::ASK_CALL`.)
            c.retain(|b| {
                !oak::is_result(b)
                    || b["call_id"]
                        .as_str()
                        .is_some_and(|id| calls.contains(id) || id.starts_with(crate::quick::ASK_CALL))
            });
        }
    }
    out.retain(|m| m["content"].as_array().is_none_or(|c| !c.is_empty()));
    out
}

/// The transcript as `provider` can take it, so a conversation moves
/// between providers seamlessly:
/// - reasoning another provider wrote is left out, as its signature means
///   nothing to this one (Claude refuses a thinking block it didn't sign;
///   Codex's reasoning rides in the signature). Within a provider it stays:
///   Claude models read each other's, as Codex models do;
/// - a Quick snippet's own call (`quick::QUIET_KEY`) and its result are left
///   out for any other provider: the Oak calls it ran are in the transcript
///   on their own, with their results, and the snippet's tool is Quick's;
/// - the Freebuff call an Oak call was made from (`freebuff_tools::KEY`, in
///   its input) goes to Freebuff alone, and the Antigravity one
///   (`antigravity::NATIVE_KEY`) to Antigravity alone;
/// - Quick's reading back of the conversation on a fresh thread
///   (`quick::is_boot`) and its result go to no one, Quick included.
///
/// A message left with nothing says so in a line, so the turn still has
/// content. Borrowed as it is when nothing is left out.
#[cfg(test)]
fn for_provider(messages: &[Value], provider: api::Provider) -> std::borrow::Cow<'_, [Value]> {
    for_provider_since(messages, provider, None)
}

/// `for_provider`, for a Quick thread a revert opened before transcript
/// message `opened` (`quick_opened`): it has none of the messages Quick took
/// in mid-turn before that, so they go to it as any others.
fn for_provider_since(messages: &[Value], provider: api::Provider, opened: Option<usize>) -> std::borrow::Cow<'_, [Value]> {
    let quick = provider == api::Provider::Quick;
    let freebuff = provider == api::Provider::Freebuff;
    let antigravity = provider == api::Provider::Antigravity;
    let foreign =
        |b: &Value| oak::is_reasoning(b) && b["by"].as_str().is_some_and(|by| by != provider.id());
    let quiet = |b: &Value| !quick && oak::is_call(b) && b[crate::quick::QUIET_KEY] == true;
    let wrapped = |b: &Value| {
        oak::is_call(b)
            && ((!freebuff && b["input"].get(crate::freebuff_tools::KEY).is_some())
                || (!antigravity && b["input"].get(crate::antigravity::NATIVE_KEY).is_some()))
    };
    // Quick has the messages its agent took in mid-turn already. The mark
    // saying so (`quick::STEERED_KEY`) is one of Oak's own keys, which the
    // request drops, so the message would look new and go to Quick again.
    // Only the thread they were steered into has them: a fresh one opened
    // since (`recovery::FRESH_KEY`, after them) gets them with the rest of
    // the conversation (`unseen_by`).
    let fresh = if quick { fresh_thread_at(messages) } else { None };
    let steered = |k: usize, i: usize, b: &Value| {
        quick
            && b.get(crate::quick::STEERED_KEY).is_some()
            && fresh.is_none_or(|f| (k, i) > f)
            && opened.is_none_or(|o| k >= o)
    };
    // What Oak tells Quick to get its own thread going again (ask for the
    // device, a fresh thread) means nothing to another provider's model,
    // which has no such tools or threads: it reads a plain carry-on.
    let recovery = |b: &Value| !quick && is_quick_recovery(b);
    // Quick catching up on a fresh thread by reading back the conversation
    // (`quick::is_boot`): every provider has the conversation itself.
    let boot = |b: &Value| crate::quick::is_boot(b);
    let touched = |b: &Value| foreign(b) || quiet(b) || wrapped(b) || boot(b);
    let has = |(k, m): (usize, &Value)| {
        let blocks = m["content"].as_array().map_or(&[][..], Vec::as_slice);
        (m["role"] == "assistant" && blocks.iter().any(touched))
            || (m["role"] == "user"
                && blocks.iter().enumerate().any(|(i, b)| steered(k, i, b) || recovery(b)))
    };
    if !messages.iter().enumerate().any(has) {
        return std::borrow::Cow::Borrowed(messages);
    }
    // The snippets' calls, whose results go with them.
    let snippets: std::collections::HashSet<&str> = messages
        .iter()
        .filter(|m| m["role"] == "assistant")
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|b| quiet(b) || boot(b))
        .filter_map(|b| b["id"].as_str())
        .collect();
    let snippet_result =
        |b: &Value| oak::is_result(b) && b["call_id"].as_str().is_some_and(|id| snippets.contains(id));
    let mut out = messages.to_vec();
    for (k, m) in out.iter_mut().enumerate() {
        let assistant = m["role"] == "assistant";
        let Some(content) = m["content"].as_array_mut() else {
            continue;
        };
        let before = content.len();
        if assistant {
            // What Quick said just before its catch-up reads is about them
            // ("reading the conversation first"): it goes where they do.
            let mut narration = std::collections::HashSet::new();
            let mut run = vec![];
            for (i, b) in content.iter().enumerate() {
                if oak::is(b, "text") {
                    run.push(i);
                } else if boot(b) {
                    narration.extend(run.drain(..));
                } else if !oak::is_reasoning(b) {
                    run.clear();
                }
            }
            let mut i = 0;
            content.retain(|b| {
                let at = i;
                i += 1;
                !narration.contains(&at) && !foreign(b) && !quiet(b) && !boot(b)
            });
            for b in content.iter_mut().filter(|b| wrapped(b)) {
                if let Some(o) = b["input"].as_object_mut() {
                    if !freebuff {
                        o.remove(crate::freebuff_tools::KEY);
                    }
                    if !antigravity {
                        o.remove(crate::antigravity::NATIVE_KEY);
                    }
                }
            }
        } else {
            let mut i = 0;
            let mut told = false;
            content.retain_mut(|b| {
                let at = i;
                i += 1;
                if recovery(b) {
                    // One carry-on for the turn, where the first was.
                    if told {
                        return false;
                    }
                    told = true;
                    *b = oak::text(CARRY_ON);
                    return true;
                }
                !steered(k, at, b) && (snippets.is_empty() || !snippet_result(b))
            });
        }
        if content.is_empty() && before > 0 {
            // A user turn of only a steered message stays empty for Quick,
            // which has it: "(empty)" would read as a new message.
            if !assistant && quick {
                continue;
            }
            content.push(oak::text(if assistant {
                "(No reply text.)"
            } else {
                "(empty)"
            }));
        }
    }
    std::borrow::Cow::Owned(out)
}

/// The model ended its turn: with the goal finished, the goal ends (its
/// line holds the justification); with it not finished, returns the
/// message asking the model to carry on (and marks it), unless the user
/// interrupted or paused the goal (then nothing is sent or marked: the
/// model never learns of the pause).
fn after_turn(c: &mut Conversation, interrupted: bool, now: i64) -> Option<Value> {
    if c.goal.is_empty() || c.freebuff_native() {
        return None;
    }
    if agy::on(c) {
        return agy::after_turn(c, interrupted, now);
    }
    if c.goal_finished {
        let text = std::mem::take(&mut c.goal_justification);
        add_mark(c, MarkKind::GoalFinished, text, String::new(), now);
        c.goal.clear();
        c.goal_endless = false;
        c.goal_finished = false;
        return None;
    }
    if interrupted || c.goal_paused {
        return None;
    }
    let text = goal_continue(&c.goal, c.goal_endless);
    add_mark(c, MarkKind::GoalContinued, String::new(), text.clone(), now);
    Some(goal_block(&text))
}

/// Heartbeats that are due, as messages for the model; each is next due one
/// interval from now (beats missed while busy are skipped, not queued), and
/// a timer is gone.
fn due_beats(c: &mut Conversation, now: i64) -> Vec<String> {
    let mut out = vec![];
    for h in c.heartbeats.iter_mut().filter(|h| h.next_at <= now) {
        if h.once {
            out.push(format!("{BEAT_TAG}Timer {}, set {} ago: {}</heartbeat>", h.id, every(h.every_min), h.message));
            continue;
        }
        out.push(format!(
            "{BEAT_TAG}Heartbeat {} (every {}): {}\nStop it with {} id {} when it is no longer needed.</heartbeat>",
            h.id,
            every(h.every_min),
            h.message,
            tools::call_name("HEARTBEAT_STOP"),
            h.id
        ));
        h.next_at = now + h.every_min as i64 * 60_000;
    }
    // (A timer comes once.)
    c.heartbeats.retain(|h| !h.once || h.next_at > now);
    if !out.is_empty() {
        c.save();
    }
    out
}

pub fn every(min: u64) -> String {
    match min {
        1 => "minute".into(),
        m if m % 60 == 0 && m >= 120 => format!("{} hours", m / 60),
        60 => "hour".into(),
        m => format!("{m} minutes"),
    }
}

/// The transcript line for instruction files loaded, with paths in the
/// working folder relative to it and the home folder as ~.
fn loaded_line(paths: &[String], skipped: &[PathBuf], folder: &Path) -> String {
    let home = instructions::home();
    let short = |p: &String| {
        let path = Path::new(p);
        match (path.strip_prefix(folder), path.strip_prefix(&home)) {
            (Ok(rel), _) => rel.display().to_string(),
            (_, Ok(rel)) => format!("~{}{}", std::path::MAIN_SEPARATOR, rel.display()),
            _ => p.clone(),
        }
    };
    let list: Vec<String> = paths.iter().map(short).collect();
    let mut s = if paths.is_empty() {
        "no instruction files any more".to_string()
    } else {
        format!("instructions loaded: {}", list.join(", "))
    };
    if !skipped.is_empty() {
        let list: Vec<String> = skipped.iter().map(|p| p.display().to_string()).collect();
        s += &format!(
            " (left out imports outside the folder: {})",
            list.join(", ")
        );
    }
    s
}

/// The first request of a session (and one after a switch of provider,
/// `at` the message it comes before): lines at the top of the transcript for
/// what the model is given besides the conversation, each opening to it
/// word for word, as the model's provider sends it. For Claude models, the
/// billing header and identity that come before the system prompt; then the
/// instructions (the role's system prompt, plus the instruction files' line that
/// `memory_for_request` just put in at `from`, folded into this one); then
/// the tool definitions.
fn start_marks(c: &mut Conversation, from: usize, p: &api::Preamble, context: &str, at: usize) {
    let end = c.marks.len();
    let files = c.marks.drain(from.min(end)..).find(|m| m.kind == MarkKind::Instructions);
    let now = api::now_ms();
    let mark = |kind, text: String, sent: String| Mark {
        sent,
        ..Mark::new(at, kind, text, now)
    };
    if let Some([billing, identity]) = &p.identity {
        let sent = store::sent_parts(&[("billing header", billing), ("identity", identity)]);
        c.marks.push(mark(
            MarkKind::Identity,
            "Claude Code identity and billing header".into(),
            sent,
        ));
    }
    let listed = files
        .as_ref()
        .and_then(|m| m.text.strip_prefix("instructions loaded: "))
        .map(|rest| format!(", {rest}"))
        .unwrap_or_default();
    let mut parts = vec![("system prompt", p.system.as_str())];
    if !context.is_empty() {
        parts.push(("start of the first message", context));
    }
    // How much of the context each takes, roughly.
    let tokens = |chars: usize| {
        format!(
            "{} tokens",
            crate::rolling::fmt_tokens(crate::rolling::estimate(chars))
        )
    };
    let instructions = tokens(parts.iter().map(|(_, t)| t.len()).sum());
    let label = if crate::freebuff::serves(&c.model) {
        format!("instructions loaded: Freebuff system prompt{listed} ({instructions})")
    } else {
        let name = prompt::name(c);
        let code = if c.code_mode && !c.chat {
            " with Code Mode"
        } else if c.mix.is_some() && !c.chat {
            " with Mix"
        } else {
            ""
        };
        format!("instructions loaded: {name} system prompt{code}{listed} ({instructions})")
    };
    c.marks.push(mark(
        MarkKind::Instructions,
        label,
        store::sent_parts(&parts),
    ));
    let tool_chars = p.tools.iter().map(|t| t.to_string().len()).sum();
    c.marks.push(mark(
        MarkKind::Tools,
        format!(
            "tools loaded: {} tools ({})",
            p.tools.len(),
            tokens(tool_chars)
        ),
        tools_sent(p),
    ));
}

/// The tools line's text when opened: each definition, under its name.
fn tools_sent(p: &api::Preamble) -> String {
    let list: Vec<(String, String)> = p
        .tools
        .iter()
        .map(|t| {
            (
                t["name"]
                    .as_str()
                    .or(t["function"]["name"].as_str())
                    .unwrap_or("")
                    .to_string(),
                serde_json::to_string_pretty(t).unwrap_or_default(),
            )
        })
        .collect();
    let parts: Vec<(&str, &str)> = list.iter().map(|(n, d)| (n.as_str(), d.as_str())).collect();
    store::sent_parts(&parts)
}

/// Whether the transcript's last tools and identity lines no longer say
/// what goes with a request (`p`): the model moved to another provider
/// (identity there or not, another tool set). Only the tool names count, not
/// their wording: descriptions change mid-session (the AGENT tool's model
/// list follows the providers that are connected), which is no switch.
fn preamble_changed(c: &Conversation, p: &api::Preamble) -> bool {
    let last = |k| c.marks.iter().rev().find(|m| m.kind == k);
    let Some(t) = last(MarkKind::Tools) else {
        return false;
    };
    let identity = last(MarkKind::Identity).is_some_and(|m| m.at == t.at && m.time == t.time);
    let names = |sent: &str| {
        store::split_sent(sent)
            .into_iter()
            .map(|(n, _)| n.to_string())
            .collect::<Vec<_>>()
    };
    identity != p.identity.is_some() || names(&t.sent) != names(&tools_sent(p))
}

/// The messages to send with the context block (instruction files and
/// memory index) at the start of the first one. It goes there, not in the
/// system prompt, as Claude Code sends it; the first message is the
/// summary once there is one, so the block outlives summaries.
fn with_context(mut messages: Vec<Value>, context: &str) -> Vec<Value> {
    if context.is_empty() {
        return messages;
    }
    if let Some(first) = messages.first_mut().filter(|m| m["role"] == "user") {
        let block = oak::text(context);
        match first["content"].as_array_mut() {
            Some(a) => a.insert(0, block),
            None => {
                let text = first["content"].as_str().unwrap_or("").to_string();
                first["content"] = json!([block, oak::text(&text)]);
            }
        }
    }
    messages
}

/// The context block (instruction files and memory index) requests carry.
fn memory_context(c: &Conversation) -> &str {
    c.memory.as_ref().map_or("", |m| m.context.as_str())
}

/// `messages` (the start of the transcript) as a request sends them: in
/// the rolling view, fit for the model, with the context block.
fn request_messages(c: &Conversation, messages: &[Value]) -> Vec<Value> {
    let mut messages = c.rolling.view(&for_provider_since(messages, c.provider(), quick_opened(c)));
    if c.mini_swe {
        mini_swe::brief(c, &mut messages);
        messages
    } else {
        with_context(messages, memory_context(c))
    }
}

/// What `c`'s model sees of it, as Claude's API takes it, for the command
/// center to go on from (`center_move`).
pub(crate) fn messages_to_move(c: &Conversation) -> Vec<Value> {
    let mut messages = request_messages(c, &c.messages);
    messages.retain(|m| m["role"] != "system");
    crate::blobs::inline(&mut messages);
    let mut out = crate::wire_anthropic::messages(&messages, "claude", true);
    crate::wire_anthropic::pair_calls(&mut out);
    out
}

/// The messages the latest request of `c` sent, rebuilt from its saved
/// state as `request_body` builds them (`oak --transcript --sent`): the
/// rolling view, the context block, the prefix's folds and its messages.
/// Oak's own keys are still on them.
pub(crate) fn sent_messages(c: &Conversation) -> Vec<Value> {
    let (n, cut) = (c.messages.len(), c.rolling.base());
    let mut messages = request_messages(c, &c.messages);
    if let Some(mode) = crate::prefix::mode(c.provider(), &c.model) {
        c.prefix.fold(&mut messages, cut, n);
        messages = c.prefix.inject(mode, messages, cut, n);
    }
    messages
}

/// What a summary of the transcript before `cut` is sent: those messages
/// exactly as the request that sent the first `n` (`n` > `cut`) gave them to
/// the model (the summary in use, tool output cleared as it was there, the
/// context block, the prefix's folds and its system messages up to the cut),
/// and nothing from the cut on. So the summary sees only what the model saw
/// of the part it replaces: not the part kept verbatim, not what the
/// transcript holds that requests leave out.
fn summary_messages(c: &Conversation, provider: api::Provider, n: usize, cut: usize) -> Vec<Value> {
    let (n, base) = (n.min(c.messages.len()), c.rolling.base());
    // The view of all `n`, as the request built it: what it cleared can
    // depend on what came later (a READ a later one superseded).
    let mut view = request_messages(c, &c.messages[..n]);
    let mode = crate::prefix::mode(provider, &c.model);
    if mode.is_some() {
        c.prefix.fold(&mut view, base, n);
    }
    // Transcript message `k` is at `k - base` after the summary's opening.
    view.truncate(view.len() - (n - base) + (cut.clamp(base, n) - base));
    // The prefix's messages before the cut; one at it stands right before
    // the kept part, which it concerns (and the summary renews the prefix).
    if let Some(mode) = mode {
        let mut prefix = c.prefix.clone();
        prefix.sys.retain(|s| s.at < cut);
        view = prefix.inject(mode, view, base, cut);
    }
    // (In Claude's, one with nothing after it to come before.)
    while view.last().is_some_and(|m| m["role"] == "system") {
        view.pop();
    }
    // Cut at a tool result: the calls it answers end the part.
    rolling::answer_kept_calls(&mut view);
    view
}

/// The request that summarizes the transcript before `cut`: `body` (the
/// chat request that sent the first `n` messages: its system prompt, session
/// memory, tools and effort, as the model had them) with only the part the
/// summary replaces (`summary_messages`), then the standard instruction. Its
/// conversation breakpoint is a five-minute one whatever `body` had: an
/// entry a chat request wrote at the cut is read either way, and its own is
/// read only by a retry of it.
fn summary_request_for(
    c: &Conversation,
    body: &oak::Request,
    n: usize,
    cut: usize,
) -> oak::Request {
    if agy::on(c) {
        return agy::summary_request(c, body, cut);
    }
    let mut request = body.clone();
    request.messages = summary_messages(c, body.provider, n, cut);
    request.unseen.clear();
    // Quick writes the summary on a throwaway thread of its own (the
    // conversation's has all of it, the part kept too), sent exactly the
    // part the summary replaces, under its own id so that nothing of the
    // conversation's turn (its controls, a parked turn) is its.
    if body.provider == api::Provider::Quick {
        request.unseen = request.messages.clone();
        request.quick_session = crate::quick::recovery::summary_session(&c.id, c.quick_session.as_ref());
        request.conv = Some(format!("{}-summary", c.id));
    }
    if request.ttl == oak::Ttl::OneHour {
        request.ttl = oak::Ttl::FiveMinutes;
    }
    request.anchor = request.anchor.filter(|&i| i < request.messages.len());
    rolling::summary_request(request, &rolling::prompt_for(&body.model))
}

/// What the first `n` messages come to from the summary cut `base`, as
/// Oak's copy of the conversation holds them (tokens, estimated): Quick's
/// own count is of its thread, its agent's steps and Quick's own prompt
/// included, so a summary's cut is placed by this instead.
pub(crate) fn quick_view_size(c: &mut Conversation, n: usize, base: usize) -> u64 {
    c.messages.load_from(base);
    let n = n.min(c.messages.len());
    let summary = c.rolling.summary.as_ref().map_or(0, |s| s.text.len());
    rolling::estimate(summary + c.messages[base.min(n)..n].iter().map(rolling::chars).sum::<usize>())
}

/// The keep setting `keep` in the units of Oak's copy of a Quick
/// conversation (`quick_view_size`, `view` tokens) when Quick counted its
/// thread at `counted`: Quick's count also has its own prompt and its
/// agent's steps, so the copy can be smaller than the keep while the count
/// is past the trigger, and no cut would ever keep that much. The same
/// share of the copy stays, as the setting asks of Quick's thread.
///
/// Once a summary's fresh thread was counted (`ratio`, `note_quick_start`):
/// what makes the next one start at about `keep` in Quick's count, its
/// summary (about `summary` tokens of Oak's) included. The share alone left
/// it starting near the trigger, so summaries came minutes apart.
pub(crate) fn quick_keep(keep: u64, view: u64, counted: u64, ratio: Option<f64>, summary: u64) -> u64 {
    if let Some(r) = ratio.filter(|r| *r > 0.0) {
        return ((keep as f64 / r) as u64).saturating_sub(summary).clamp(keep / 10, keep);
    }
    if counted > view && view > 0 { (keep as u128 * view as u128 / counted as u128) as u64 } else { keep }
}

/// What to summarize of the first `n` messages of a request built on the
/// summary cut `base`, whose prompt came to `total` tokens, keeping about
/// `keep` verbatim.
fn plan_summary(c: &mut Conversation, n: usize, base: usize, total: u64, keep: u64) -> Option<Plan> {
    let cap = rolling::summary_cap(&c.model);
    // agy's compaction keeps nothing verbatim.
    let keep = if agy::on(c) { 0 } else { keep };
    plan_summary_within(c, n, base, total, keep, cap)
}

/// Why no summary can make room on `model` though one could be made, but
/// none that one summary request on it holds (`rolling::summary_cap`): the
/// oldest part left is bigger than that (a conversation another model with
/// a bigger window, or Quick, took past this one's), and what to do.
fn too_big_to_summarize(model: &str) -> String {
    let window = api::context_window(model).map_or(String::new(), |w| format!(" ({}k-token context window)", w / 1000));
    format!(
        "the oldest part of the conversation left is too big for one summary request on {}{window}. \
         Switch back to a model with a larger context window to go on, or fork or revert the conversation to before its biggest messages",
        api::Provider::model_name(model)
    )
}

/// `plan_summary` with the part before the cut at most `cap` tokens.
fn plan_summary_within(c: &mut Conversation, n: usize, base: usize, total: u64, keep: u64, cap: u64) -> Option<Plan> {
    c.messages.load_from(base);
    let cleared = c.rolling.cleared_to();
    // (What one summary request on this model can hold: after a switch
    // from a model with a bigger window, or from Quick, the conversation
    // may be past it.)
    rolling::plan_within(
        &c.messages[..n.min(c.messages.len())],
        base,
        cleared,
        total,
        &c.rolling.measured,
        keep,
        rolling::least_for(&c.model),
        true,
        cap,
    )
}

/// Writes a summary (`rolling::summarize`), with its benchmark events.
fn summarize(
    conv: &store::Shared,
    request: oak::Request,
    blocking: bool,
) -> Result<(String, rolling::Cost), String> {
    bench(conv, "summary_start", json!({"blocking": blocking}));
    let t = Instant::now();
    let result = rolling::summarize(request);
    bench(
        conv,
        "summary_end",
        json!({"ok": result.is_ok(), "ms": ms_since(t), "blocking": blocking}),
    );
    result
}

/// Tokens of a request that no summary can remove: system prompt, tools
/// and the context block.
fn overhead(req: &oak::Request) -> u64 {
    let first = req.messages.first().map(|m| &m["content"][0]["text"]);
    let context = first
        .and_then(Value::as_str)
        .filter(|t| t.starts_with("<system-reminder>\nAs you answer"))
        .map_or(0, str::len);
    let p = api::preamble(&req.model, &req.system, &Value::Array(req.tools.clone()));
    let identity = p.identity.map_or(0, |[b, i]| b.len() + i.len());
    rolling::estimate(
        identity + p.system.len() + Value::Array(p.tools).to_string().len() + context + 300,
    )
}

/// Installs a finished summary, unless the conversation moved on to another
/// one meanwhile (or was reverted: `reverts` is the count it began at), and
/// records a failure so it isn't retried at once.
fn finish_summary(
    conv: &store::Shared,
    live: &Mutex<Live>,
    base: usize,
    plan: Plan,
    overhead: u64,
    reverts: u64,
    result: Result<(String, rolling::Cost), String>,
) {
    match result {
        Ok((text, cost)) => {
            let mut c = conv.lock().unwrap();
            c.spent += cost.usd; // paid whether or not the summary is used
            let reverted = live.lock().unwrap().reverts != reverts;
            if c.rolling.base() == base && !reverted {
                // Taken out: everything before the cut except system and tools; put in: the summary.
                let added = rolling::estimate(text.len() + 400);
                let saved = plan.before.saturating_sub(overhead + added) + plan.cleared;
                let made_at = api::now_ms();
                // The transcript only grows: the line goes where it stands
                // now, and points back at the cut.
                add_mark(
                    &mut c,
                    MarkKind::Summarized,
                    text.clone(),
                    String::new(),
                    made_at,
                )
                .done = plan.cut as i64;
                install_summary(
                    &mut c,
                    Summary {
                        cut: plan.cut,
                        text,
                        made_at,
                        clear: plan.clear,
                    },
                    saved,
                    cost,
                );
                c.save();
            }
            live.lock().unwrap().rolling_failed = None;
        }
        Err(e) => {
            // A refused summary is tried again after a minute and a half
            // (its quick retries are done), anything else after five.
            let wait = Duration::from_secs(if e.contains("stop reason: refusal") {
                api::retry_wait(api::RETRIES + 1)
            } else {
                300
            });
            let mut c = conv.lock().unwrap();
            c.rolling.last_error = Some(e);
            c.save();
            live.lock().unwrap().rolling_failed = Some((Instant::now(), c.rolling.context, wait));
        }
    }
    live.lock().unwrap().compacting = false;
}

/// Makes a streamed reply fit to send back: empty text blocks are never valid.
fn finish_blocks(blocks: Vec<Value>) -> Vec<Value> {
    blocks
        .into_iter()
        .filter(|b| {
            !(b.is_null() || (b["type"] == "text" && b["text"].as_str().unwrap_or("").is_empty()))
        })
        .collect()
}

/// Puts a reply's output speed (tokens per second, from the provider's
/// count) on its text blocks (`_oak_tps`), for the message bar to show.
fn mark_speed(blocks: &mut [Value], tps: f64) {
    for b in blocks.iter_mut().filter(|b| b["type"] == "text") {
        b["_oak_tps"] = json!((tps * 10.0).round() / 10.0);
    }
}

/// Puts how many tokens a reply took to write on its first step
/// (`_oak_out`), for the line its steps close into to show.
fn mark_written(blocks: &mut [Value], tokens: u64) {
    if let Some(b) = blocks.iter_mut().find(|b| b["type"] == "tool_call" || oak::is_reasoning(b)).filter(|_| tokens > 0) {
        b["_oak_out"] = json!(tokens);
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod switch_tests;

#[cfg(test)]
mod live;

#[cfg(test)]
mod request_bench;

#[cfg(test)]
mod tool_bench;

#[cfg(test)]
mod rolling_capture;
