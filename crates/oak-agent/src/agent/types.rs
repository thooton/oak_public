//! The plain types of sessions and what they are told.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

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
    pub external: Option<Arc<crate::external_worker::Run>>,
    /// For a conversation on another computer (`peer`): how it is there.
    pub(super) peer: peer::Mirrored,
    pub(super) external_prompt: Option<String>,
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
    pub tokens: (u64, u64),
    /// The assistant reply streaming in right now.
    pub blocks: Vec<Value>,
    /// The results of its tool calls that started while it streamed in and
    /// are done (`tool_calls::Batch`): held back from the transcript till
    /// the reply is in it (None when not holding).
    pub early: Option<Vec<Value>>,
    /// User messages waiting for the agent to finish what it is doing.
    pub queued: Vec<Queued>,
    pub(super) next_queued: u64,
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
    pub(super) rolling_failed: Option<(Instant, u64, Duration)>,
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
    pub(super) goal_resume: bool,
    /// The main session stopped this subagent (AGENT_STOP): the turn's end
    /// isn't reported back to it.
    pub(super) quiet_stop: bool,
    /// A swarm member asked to sleep on the board (SWARM wait): the turn
    /// ends once the calls' results are in (`agent::swarm`).
    pub(super) park: bool,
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
    pub(super) closing: bool,
    /// Paused, the worker is holding its next request (`hold_while_paused`,
    /// or a usage-limit wait while paused): nothing runs.
    pub(super) held: bool,
    /// Tool calls running, and how many of them only wait (ASK, TASK_WAIT,
    /// AGENT_WAIT): a paused session sitting in nothing but waits counts as
    /// paused, as it does no work until resumed.
    pub(super) tools: usize,
    pub(super) waiting: usize,
    /// Its phase (`pulse`) and since when (ms since 1970).
    pub(super) phase_at: (&'static str, i64),
    /// Answers to questions asked during a goal and checkers' messages
    /// (`ANSWERS_TAG` and `CHECK_TAG` in `Conversation::inbox`) handed to the Quick turn running meanwhile, as
    /// a typed message is (`Worker::steer_quick`): its steer id, the text,
    /// and whether Quick took it in (then it joins the transcript where
    /// Quick read it, `absorb_notices`, and no request sends it again).
    pub(super) steered_answers: Vec<(u64, String, bool)>,
}

#[derive(Clone)]
pub struct Session {
    pub conv: Arc<store::Shared>,
    pub live: Arc<Mutex<Live>>,
    pub(super) interrupt: Arc<AtomicBool>,
    /// Mirrors `Conversation::paused`, for the worker to check cheaply.
    pub(super) paused: Arc<AtomicBool>,
    /// Deleted (AGENT_DELETE): everything the worker does stops, and it ends.
    pub(super) deleted: Arc<AtomicBool>,
    /// The last turn is to be answered: the worker takes up a transcript
    /// that ends in the user's message (a conversation just opened, or one
    /// a plugin asks to resume).
    pub(super) resume: Arc<AtomicBool>,
    pub(super) wake: Sender<()>,
    /// The session's background tasks, shared with its worker (the UI
    /// lists them).
    pub tasks: Arc<Tasks>,
    /// Starts the worker thread the first time the session has something
    /// to do (`ensure_worker`). None once it was started (or when a test
    /// runs the `Worker` itself).
    pub(super) start: Arc<Mutex<Option<Starter>>>,
}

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
    /// For the next turn (Ctrl+Enter): it waits for the model to end this
    /// one, and then says that it was written before that (`LATER`).
    pub later: bool,
    /// Such a one, the model having ended its turn since.
    pub(crate) due: bool,
}

/// What a session is doing, as lists and tabs show it (`Session::glance`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Glance {
    /// In a turn; a stopped one only until the stop has taken hold.
    pub busy: bool,
    /// Paused by the pause button, not by Stop.
    pub paused: bool,
    /// How many background tasks run.
    pub tasks: usize,
    /// Its checker found it non-compliant (`checker`).
    pub flagged: bool,
}

/// Token counts the API reported for one request.
#[derive(Clone, Copy, Default)]
pub(super) struct Usage {
    /// The whole prompt: fresh, cache-written and cache-read input.
    pub(super) prompt: u64,
    pub(super) output: u64,
    pub(super) input: u64,
    pub(super) cache_read: u64,
    pub(super) write: u64,
}

/// Why a Quick conversation goes on on another account (`Worker::handoff_quick`).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum QuickMove {
    /// The account reached its usage limit.
    Limit,
    /// It was rate-limited.
    Rate,
    /// Its content filter stopped the reply (`recovery::content_filtered`).
    Filter,
}
