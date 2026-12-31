//! What conversations and settings hold on disk.
//!
//! In a file of their own for rebuild times: `docs/development/build-and-test.md`,
//! "Types and rebuild times".

use super::*;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub folder: PathBuf,
    /// Who serves the conversation; `model` is one of its models. Unset
    /// (made in code), the model's (`Conversation::provider`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<crate::providers::Kind>,
    pub model: String,
    pub effort: String,
    /// Where its requests go when its model fails, in order of priority
    /// (`agent::pick_fallback`): a provider and one of its models each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallbacks: Vec<Fallback>,
    /// The model that checks its agent every so often (`agent::checker`),
    /// and how that stands.
    #[serde(default, skip_serializing_if = "is_default")]
    pub checker: Checker,
    #[serde(default, skip_serializing_if = "is_default")]
    pub checked: Checked,
    /// The fresh server thread after a Quick usage-limit handoff. Oak's own id is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_session: Option<crate::quick::recovery::Session>,
    /// The system prompt it was started with: an id in
    /// `agent::prompt::ROLES` (empty, from before roles: the default).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// A copy of a user preset at creation, so editing it affects only new conversations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_prompt: Option<crate::agent::prompt::CustomPrompt>,
    /// Tool choices for this conversation, independent of the New screen defaults.
    #[serde(default, skip_serializing_if = "crate::tools::Policy::is_empty")]
    pub tool_policy: crate::tools::Policy,
    /// Freebuff uses only its own tools, without Oak’s briefing or tool snippets.
    #[serde(default, skip_serializing_if = "is_default")]
    pub freebuff_native_tools: bool,
    /// External CLI ownership and last-run metadata; absent for ordinary conversations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<crate::external_worker::External>,
    /// It runs on another computer, and this mirrors it (`agent::peer`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<crate::agent::peer::Peer>,
    /// Another computer started it here, and works it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<crate::agent::peer::From>,
    /// A chat: conversation only, no project. It has no working folder,
    /// its own system prompt (`agent::prompt::CHAT`) and only the tools
    /// in `tools::CHAT_TOOLS` (web search and fetch, ASK, notes): no file,
    /// command, browser or subagent tool, refused at run time too
    /// (`tool_calls::run_call`). Unset, a coding conversation.
    #[serde(default, skip_serializing_if = "is_default")]
    pub chat: bool,
    /// Started on a phone (`crate::remote`): listed apart, when Settings says so.
    #[serde(default, skip_serializing_if = "is_default")]
    pub phone: bool,
    /// Code Mode (experimental, `crate::code_mode`): a coding conversation
    /// whose one tool is REPL, JavaScript in a persistent context that
    /// calls the other tools as functions. Other calls are refused at run
    /// time (`tool_calls::run_call`); its subagents are ordinary ones.
    #[serde(default, skip_serializing_if = "is_default")]
    pub code_mode: bool,
    /// Mini SWE: the mini-SWE-agent-style prompt and native bash tool.
    #[serde(default, skip_serializing_if = "is_default")]
    pub mini_swe: bool,
    /// Skydive mode (`crate::skydive`): live desktop control with monitor 0
    /// pre-attached, floating top-of-screen status pill, voice dictation, and
    /// on-screen bubbles/highlights.
    #[serde(default, skip_serializing_if = "is_default")]
    pub skydive: bool,
    /// Mix (`crate::mix`): a coding conversation on two models, a planner
    /// and an executor, that hand it to each other with SWITCH; `model` is
    /// the one it is on now. Unset, one model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix: Option<Mix>,
    /// The transcript, in the Oak format (`crate::oak`): only ever
    /// appended to.
    pub messages: Messages,
    /// The format `messages` is in: a file without one is from before the
    /// Oak format, in the Anthropic Messages format (`Conversation::upgrade`).
    #[serde(default = "Format::old")]
    pub format: Format,
    pub last_message_at: i64,
    /// Its last progress (`agent::pulse`): when its model's last reply or
    /// tool result went in (ms since 1970; 0 none yet), and what it was.
    #[serde(default, skip_serializing_if = "is_default")]
    pub progress_at: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub progress: String,
    pub next_task_id: u64,
    #[serde(default)]
    pub rolling: crate::rolling::State,
    /// What its requests showed about its pauses, for the cache's lifetime.
    #[serde(default)]
    pub cache: crate::cache_ttl::State,
    /// What goes before its messages, held while its cache lives, and the
    /// mid-conversation system messages that tell what changed since
    /// (Claude: `crate::prefix`).
    #[serde(default, skip_serializing_if = "is_default")]
    pub prefix: Lazy<crate::prefix::State>,
    /// The session's scratchpad folder under `.oak/tmp` in the working
    /// folder ("temp0", "temp1", ...); empty until it is made.
    #[serde(default)]
    pub scratch: String,
    /// The session has its real title (from the title side request, or
    /// SET_TITLE in older sessions); until then it is the first line of its
    /// first message.
    #[serde(default)]
    pub titled: bool,
    /// Set with /goal; empty when there is none.
    #[serde(default)]
    pub goal: String,
    /// How the model says it completed the goal (GOAL_JUSTIFICATION).
    #[serde(default)]
    pub goal_justification: String,
    /// The model called GOAL_FINISH: the goal ends, and control goes back
    /// to the user, when it ends its turn.
    #[serde(default)]
    pub goal_finished: bool,
    /// The user made the goal endless: GOAL_JUSTIFICATION and GOAL_FINISH
    /// are refused, and the goal lasts until the user pauses or clears it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub goal_endless: bool,
    /// The user paused the goal: it stays (and the model still has it), but
    /// OAK doesn't ask the model to carry on with it when it ends its turn.
    /// Only OAK knows; nothing about it is sent.
    #[serde(default)]
    pub goal_paused: bool,
    /// Questions the model asked with ASK while a goal was active, waiting
    /// for the user's answers (the ASK's input; null when none). The model
    /// carried on meanwhile; the answers reach it as a message
    /// (`agent::Session::answer_questions`). A newer ASK replaces them.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub pending_ask: Value,
    /// An older Oak's REQUEST_ASK waiting for the user (what the model
    /// wanted to ask about), and whether the user accepted one. Read only,
    /// to tell the model it is gone (`agent::retire_request_ask`).
    #[serde(default, skip_serializing)]
    pub ask_request: String,
    #[serde(default, skip_serializing)]
    pub ask_granted: bool,
    /// The model's session memory (NOTE new, update, edit, append, delete).
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub next_note_id: u64,
    #[serde(default)]
    pub heartbeats: Vec<Heartbeat>,
    #[serde(default)]
    pub next_heartbeat_id: u64,
    /// The progress meters the model set up (PROGRESS_SET), shown under
    /// the goal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meters: Vec<Meter>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub next_meter_id: u64,
    /// Lines in the transcript that are for the user only, never sent.
    #[serde(default)]
    pub marks: Lazy<Vec<Mark>>,
    /// The goal, notes and heartbeats as last put in the system prompt.
    #[serde(default)]
    pub memory: Option<Memory>,
    /// What requests went with before each summary in force acted, the
    /// latest last (`agent::install_summary`): a revert to before a
    /// summary's cut puts back what was sent before it, exactly.
    #[serde(default, skip_serializing_if = "is_default")]
    pub earlier: Lazy<Vec<Earlier>>,
    /// Stopped by a usage limit: when it resets (ms since 1970).
    #[serde(default)]
    pub limit_wait: Option<i64>,
    /// Dollars this session spent through OpenRouter: its replies and
    /// context summaries, as OpenRouter priced them.
    #[serde(default)]
    pub spent: f64,
    /// Tokens this session's replies used, as the providers reported them
    /// (any provider: on a subscription this is the only measure of cost).
    #[serde(default)]
    pub tokens: Tokens,
    /// What the agents this session deleted used (their `tokens` and
    /// `spent`), kept when their conversations are removed.
    #[serde(default)]
    pub agent_tokens: Tokens,
    /// Through OpenRouter: the provider that served the last reply.
    #[serde(default)]
    pub served_by: String,
    /// Paused by the user: nothing is sent until resumed.
    #[serde(default)]
    pub paused: bool,
    /// The pause is Stop's (`Session::ultrapause`): lists show nothing for
    /// it, where a pause has its ring. Means nothing while not `paused`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
    /// A pause waiting for the request under way to end
    /// (`Session::request_pause`): if OAK closes first, the conversation
    /// starts paused, as it would have been.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pause_queued: bool,
    /// For a subagent: the conversation that started it (AGENT_NEW), and
    /// its number there. None for a session the user started.
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub agent_id: u64,
    /// A retained fork shown in a side-chat window, not a subagent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_chat_of: Option<String>,
    /// A subagent the main session let start agents of its own (AGENT_NEW
    /// `can_spawn`): a sub-orchestrator. One level only: its agents can't.
    #[serde(default)]
    pub spawner: bool,
    /// In a swarm (/swarm): its coordinator, or one of its members (a
    /// subagent of the coordinator). Members' turns end without a final
    /// reply: they talk on the board (`crate::swarm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm: Option<Seat>,
    /// The subagents this session started, by number.
    #[serde(default)]
    pub agents: Vec<AgentRef>,
    #[serde(default, skip_serializing_if = "crate::agent::advisor::State::is_empty")]
    pub advisor: crate::agent::advisor::State,
    #[serde(default, skip_serializing_if = "is_default")]
    pub is_advisor: bool,
    #[serde(default)]
    pub next_agent_id: u64,
    /// Messages from other sessions (subagents, or for a subagent the main
    /// session and other agents), waiting for the next request.
    #[serde(default)]
    pub inbox: Vec<String>,
    /// Notes for the model that wait for the next request without causing
    /// one: that the goal was cleared.
    #[serde(default)]
    pub held: Vec<String>,
    /// The ends of tasks the user stopped, with the tasks' ids: they too
    /// wait for the next request without causing one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quiet: Vec<(u64, String)>,
    /// The TASK waits under way, by call: a wait Oak closed on carries on
    /// at the next start, for what was left of its timeout.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_waits: Vec<TaskWait>,
    /// On a Gemini model through Antigravity: what agy's harness keeps
    /// (`antigravity::agy`).
    #[serde(default, skip_serializing_if = "is_default")]
    pub agy: crate::antigravity::agy::State,
    /// The conversation was deleted (AGENT_DELETE): saving it does nothing,
    /// so its file isn't written again by a worker still winding down.
    #[serde(skip)]
    pub deleted: bool,
}

/// A conversation's fallback: a model, and the provider that serves it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fallback {
    pub provider: crate::providers::Kind,
    pub model: String,
}

/// A conversation's checker (`agent::checker`), or the New tab's choice of
/// one: whether it is on, its model, and how often it looks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checker {
    pub on: bool,
    /// Unset, the model's.
    pub provider: Option<crate::providers::Kind>,
    pub model: String,
    pub every_s: u64,
}

impl Default for Checker {
    fn default() -> Self {
        Checker { on: false, provider: None, model: String::new(), every_s: 120 }
    }
}

/// How a conversation stands with its checker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checked {
    /// How many of its messages the last check read.
    pub seen: usize,
    /// The last accepted verdict found it non-compliant. Only a later clean
    /// verdict clears this flag.
    pub violation: Option<Violation>,
    /// Why the last check gave no verdict; empty when it did.
    pub error: String,
}

/// What a check found (`agent::checker`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Violation {
    pub at: i64,
    /// The model that found it.
    pub model: String,
    /// Why the agent is non-compliant, in the checker's words.
    pub reason: String,
    /// What the agent was sent about it.
    pub message: String,
}

/// One of a Mix's two models (`crate::mix`): the provider that serves it,
/// and the effort it goes with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixModel {
    pub provider: crate::providers::Kind,
    pub model: String,
    #[serde(default)]
    pub effort: String,
}

/// A Mix conversation's models (`Conversation::mix`, `crate::mix`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mix {
    /// Reads the code, makes the plan, and helps when the executor is stuck.
    pub planner: MixModel,
    /// Carries out the plan.
    pub executor: MixModel,
    /// On the executor now (else the planner, where a Mix starts).
    #[serde(default, skip_serializing_if = "is_default")]
    pub executing: bool,
    /// How often the executor may switch back for help per message from the
    /// user; 0: no limit.
    #[serde(default)]
    pub max_help: u32,
    /// How often it has since the user's last message.
    #[serde(default, skip_serializing_if = "is_default")]
    pub helps: u32,
}

/// Token totals over many requests: see `Conversation::tokens`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    #[serde(default)]
    pub requests: u64,
    /// Prompt tokens neither read from nor written to a cache.
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub cache_read: u64,
    #[serde(default)]
    pub cache_write: u64,
    #[serde(default)]
    pub output: u64,
    /// Dollars through OpenRouter (only in `agent_tokens`, where the
    /// agents' `spent` goes).
    #[serde(default)]
    pub usd: f64,
}

/// A TASK wait under way (`Conversation::task_waits`). Its time counts only
/// while Oak runs: one Oak closed on goes on at the next start for the rest
/// of its timeout.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskWait {
    /// The TASK call's id.
    pub call: String,
    /// When the wait began, or carried on after a restart (ms since 1970).
    pub since: i64,
    /// How long it had waited before `since`.
    pub waited_ms: i64,
    /// How long Oak was closed during it, all told.
    pub closed_ms: i64,
}

/// A transcript format (`crate::oak::FORMAT`); a new conversation's is the
/// current one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Format(pub u32);

/// A subagent a session started: its number there, its conversation and
/// the name the model gave it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AgentRef {
    pub id: u64,
    pub conv: String,
    pub name: String,
}

/// A conversation's place in a swarm (/swarm, `crate::swarm`): the
/// coordinator's conversation the swarm belongs to, and its name on the
/// board (without the @; "coordinator" for the coordinator).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Seat {
    pub swarm: String,
    pub name: String,
    /// Killed (SWARM action=kill): for good, it does nothing more.
    #[serde(default, skip_serializing_if = "is_default")]
    pub killed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub id: u64,
    pub text: String,
    /// Rewrite notes: the note rewritten for the notes box (`crate::rewrites`),
    /// dropped when it changes. Never sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewrite: Option<Rewrite>,
}

/// A note's rewrite: under way, done (`text`) or failed (`error`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rewrite {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The rewriter's epoch when it was made (`Rewriter::epoch`): one from
    /// an earlier epoch is dropped and made again (`rewrites::start_notes`).
    #[serde(default, skip_serializing_if = "is_default")]
    pub epoch: u32,
}

/// A message the model asked to get every `every_min` minutes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heartbeat {
    pub id: u64,
    pub message: String,
    pub every_min: u64,
    /// When it is next due (ms since 1970).
    pub next_at: i64,
    /// A timer: it comes once, `every_min` minutes after it was set.
    #[serde(default, skip_serializing_if = "is_default")]
    pub once: bool,
}

/// A progress meter: OAK runs `command` every `every_min` minutes (and
/// when it is set up) and shows the value it prints (`crate::progress`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Meter {
    pub id: u64,
    pub label: String,
    pub command: String,
    pub every_min: u64,
    /// The last good reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<crate::progress::Reading>,
    /// Why the last run gave no value; empty when it gave one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// When the last run ended, and when the next is due (ms since 1970).
    #[serde(default)]
    pub ran_at: i64,
    #[serde(default)]
    pub next_at: i64,
    /// Bumped when PROGRESS_SET gives it a new command: a run of the old
    /// one is killed and its result dropped.
    #[serde(skip)]
    pub generation: u64,
    /// A watcher thread runs it (`progress::watch`).
    #[serde(skip)]
    pub watched: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    Goal,
    Effort,
    /// A usage limit stopped the conversation; `time` is when it resets.
    Limit,
    /// The user stopped a heartbeat, or removed a progress meter.
    Heartbeat,
    /// The account hit its usage limit and requests went to another;
    /// `text` names it.
    Rotated,
    /// The model ended its turn without finishing the goal, so OAK asked
    /// it to carry on.
    GoalContinued,
    /// The model finished the goal; `text` is its justification.
    GoalFinished,
    /// Instruction files were loaded; `text` lists them.
    Instructions,
    /// Files the model had seen changed on disk, not by OAK; `text` lists them.
    FilesChanged,
    /// Smart context summarized the conversation: put where the
    /// transcript stood when the summary was made. `text` is the summary
    /// and `done` the cut (the model sees the summary in place of the
    /// messages before it).
    Summarized,
    /// At the start of a session (Claude models): the billing header and
    /// the Claude Code identity sent before the system prompt.
    Identity,
    /// At the start of a session: the tool definitions sent with every
    /// request; `text` says how many.
    Tools,
    /// The user switched the conversation to another model; `text` is its
    /// id. An older Oak's line: a switch adds none now (the session box's
    /// model row shows it), and one saved back then still shows.
    Model,
    /// A historical mark from Oak's old Freebuff hour timer.
    FreebuffHour,
    /// A historical mark from Oak's old Freebuff grace timer.
    FreebuffGrace,
    /// A turn failed or was stopped, where it happened (an Oak agent's tab);
    /// `text` says why.
    Failed,
    /// The model failed and the conversation moved to one of its
    /// fallbacks; `text` names the model, its provider and the failure.
    FellBack,
    /// A Mix conversation went to its other model (SWITCH, `crate::mix`);
    /// `text` names it, `sent` is the note it was handed.
    Switched,
    /// The user started a swarm with /swarm (`crate::swarm`); `text` is
    /// its task.
    Swarm,
    /// A Quick account reached its limit; `sent` holds the continuation context.
    QuickHandoff,
    /// Quick compacted the conversation's thread on its server, as its
    /// app's /compact does (`quick::compact`); `text` says so.
    Compacted,
}

/// A transcript line shown before message `at`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub at: usize,
    pub kind: MarkKind,
    pub text: String,
    #[serde(default)]
    pub time: i64,
    /// For a limit: when OAK continued or stopped waiting (0 while waiting).
    /// Its `text` is then "continued" or "stopped" (empty while waiting).
    #[serde(default)]
    pub done: i64,
    /// What the model was sent along with the line, word for word (the
    /// transcript shows it when the line is opened, as the "model view");
    /// empty for lines the model isn't told about. See `sent_parts`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sent: String,
    /// For a limit: the model whose own quota it is ("Fable") when the
    /// accounts still had room for other models; empty for a plan-wide limit.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
}

/// The session memory block in the system prompt. It changes only when the
/// prompt cache is being rebuilt anyway (a summary was applied, or the cache
/// went cold), so notes don't cost a rewrite of the whole context.
/// What a conversation's requests went with up to a summary: the summary
/// before it, the prefix and the session memory as sent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Earlier {
    pub summary: Option<crate::rolling::Summary>,
    pub cold: crate::rolling::Clearing,
    pub measured: Vec<crate::rolling::Measure>,
    pub prefix: crate::prefix::State,
    pub memory: Option<Memory>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub text: String,
    /// The instruction files (CLAUDE.md or AGENTS.md) and the project
    /// memory index, for the start of the conversation.
    #[serde(default)]
    pub context: String,
    /// The instruction files it holds.
    #[serde(default)]
    pub files: Vec<String>,
    /// The summary cut it was made at.
    pub base: usize,
    /// When a request last used it.
    pub used_at: i64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The theme's id: "oak" (jet black, white, oak green), or a plugin's
    /// (`oak_sdk::ThemeDef`; Oak's shows while that plugin isn't loaded).
    /// Empty only as read from a file from before themes had ids
    /// (`load_settings` then takes it from `oak`).
    #[serde(default = "String::new")]
    pub theme: String,
    /// From before themes had ids: the Oak theme instead of Claude's.
    #[serde(default, skip_serializing)]
    pub(super) oak: Option<bool>,
    /// The interface font's id: "plex" (IBM Plex Sans), or a plugin's
    /// (`oak_sdk::FontDef`).
    pub font: String,
    pub folder: String,
    /// Who serves new conversations (unset: the model's, from before this
    /// was kept); `model` is one of its models.
    pub provider: Option<crate::providers::Kind>,
    pub model: String,
    pub effort: String,
    /// The system prompt for new conversations (an id in
    /// `agent::prompt::ROLES`; empty or unknown: the default).
    pub role: String,
    /// User-created system prompt presets, in display order.
    pub custom_prompts: Vec<crate::agent::prompt::CustomPrompt>,
    /// The user's own words at the end of every conversation's system
    /// prompt, and whether they go there (`agent::prompt::with_extra`).
    pub extra_instructions: String,
    pub extra_instructions_on: bool,
    /// Load project instruction files (`CLAUDE.md` / `AGENTS.md`) from the
    /// working folder at session start. Off by default.
    pub load_instructions: bool,
    /// The checker of new conversations.
    pub checker: Checker,
    /// Default tool choices for new folder conversations.
    pub tool_policy: crate::tools::Policy,
    /// Default for new Freebuff conversations: do not add Oak’s prompt and tools.
    pub freebuff_native_tools: bool,
    /// Smart context for new conversations.
    pub rolling: bool,
    /// Summarize past this many tokens of context...
    pub roll_trigger: u64,
    /// ...keeping about this many of the newest verbatim.
    pub roll_keep: u64,
    /// When a summary is made, tool output in about this many of the
    /// newest tokens stays; older output is cleared (`rolling::recent`).
    pub roll_recent: u64,
    /// A Quick conversation's compaction trigger (`rolling::quick_trigger`);
    /// 0, from before it had its own: the smart context trigger.
    pub quick_trigger: u64,
    /// Who writes a local model's summaries: "local" (the model itself,
    /// thinking off), "deepseek", "particle" or "nemotron" (through OpenRouter) or "haiku" (a Claude
    /// account); see `rolling::Summarizer`.
    pub local_summarizer: String,
    /// The prompt cache's lifetime: "auto" (per conversation, see
    /// `cache_ttl`), "5m" or "1h".
    pub cache: String,
    /// Server-side threads: a request continues the server's copy of the
    /// conversation instead of sending all of it again.
    pub threads: bool,
    /// Keep-alive: while a conversation is idle, its five-minute prompt
    /// cache is read again before it expires (for up to half an hour), so
    /// a short pause doesn't write the whole context again.
    pub keep_alive: bool,
    /// Cache diagnostics: the API says why a request missed the cache, in
    /// the usage log.
    pub cache_diagnostics: bool,
    /// Automatically approve WINDOW (windows and desktop monitors) and BROWSER
    /// tab attachment requests without asking each time.
    pub auto_approve_attachments: bool,
    /// Account rotation: a used-up account's requests go to another.
    pub rotation: bool,
    /// The whole interface's zoom (egui's zoom factor, 1 = 100%), changed
    /// with Ctrl+Plus, Ctrl+Minus and Ctrl+0 or in Settings.
    pub zoom: f32,
    /// The image viewer zooms a set step per click (and back out) instead
    /// of with the wheel.
    pub click_zoom: bool,
    /// Linux: how many times further a touchpad scrolls than the pixels it
    /// reports (Wayland passes them on 1:1 with the fingers, which is slow).
    pub touchpad_speed: f32,
    /// The conversations open as tabs, in order.
    pub tabs: Vec<String>,
    /// The model is told to tidy up its notes once they pass
    /// `agent::notes_alert_tokens`.
    pub notes_alert: bool,
    /// The hard limit on a session's notes, in tokens (`agent::notes_limit`).
    pub notes_limit: u64,
    /// The OpenRouter model that names sessions (an id in
    /// `crate::openrouter::TITLE_CHOICES`).
    pub title_model: String,
    /// How OpenRouter requests pick a provider (an id of
    /// `crate::openrouter::Routing`).
    pub or_routing: String,
    /// The way model requests leave the machine (`crate::route`): "" for
    /// the system's default route, "mullvad", or "if:" and an interface.
    pub model_route: String,
    /// OpenRouter models added to the picker, after
    /// `crate::openrouter::MODELS` (`crate::openrouter::set_added`).
    pub or_models: Vec<crate::openrouter::Added>,
    /// The conversations paused (or ultrapaused) by closing Oak while they
    /// worked: the next start offers to resume them, once.
    pub paused_on_close: Vec<String>,
    /// Scratchpads idle this long (seconds) are emptied (`crate::scratch`);
    /// 0: never.
    pub scratch_clear: u64,
    /// How Home lists this machine's conversations: "" for the latest
    /// first, "folder" by working folder path, "scratchpad" for the biggest
    /// scratchpad first (`crate::home::ChatSort`). A string so an unknown
    /// value doesn't make the whole file unreadable.
    pub chat_sort: String,
    /// Home's wallpaper: "" for Oak's forest, else a file's name in the
    /// `wallpapers` folder (`crate::wallpaper`).
    pub wallpaper: String,
    /// A new Mix's executor (`crate::mix`; the planner is `provider` and
    /// `model`), its effort, and how often it may call for help per message
    /// (0: no limit).
    pub mix_provider: Option<crate::providers::Kind>,
    pub mix_model: String,
    pub mix_effort: String,
    pub mix_max_help: u32,
    /// The Workbench look this file has been moved to (`Settings::take_look`):
    /// 0 from before there was one.
    pub look: u32,
    /// The conversations pinned in Home's six slots.
    pub pins: crate::workbench_home::HomePins,
    /// The conversations shown side by side (`crate::workbench_split`).
    pub split_views: Vec<SplitView>,
    /// The pixel icons picked for conversations, by id
    /// (`crate::workbench_icons`); one without has its title's.
    pub chat_icons: std::collections::BTreeMap<String, String>,
    /// Those picked for plugins, by plugin id; one without has its own or
    /// its name's (`crate::workbench_icons::of_plugin`).
    pub plugin_icons: std::collections::BTreeMap<String, String>,
    /// The sidebar's width, whether it is shut, and whether it shows the
    /// user's folders (`chat_folders`, `crate::workbench_side`).
    pub side_width: f32,
    pub side_shut: bool,
    pub side_folders: bool,
    /// The Workbench look has no sidebar, but icons in the title bar and a
    /// session box (`crate::workbench_top`).
    pub top_bar: bool,
    /// Use the right-hand session summary instead of the top-left box.
    /// Kept separately so old `top_bar: true` settings still mean Top bar.
    pub top_bar_max: bool,
    /// Trial: where the title bar's widget sits ("right", "center" or
    /// "grove").
    pub title_spot: String,
    /// Dictation: Hex's model and language (empty: the one it has, in
    /// English), and whether "um" is left out (`crate::dictation`).
    pub dictation_model: String,
    pub dictation_language: String,
    pub dictation_no_fillers: bool,
    /// What spins while a conversation works in the Workbench look: "" for
    /// the normal spinner, "pi" or "oak" (`crate::workbench_work::Spinner`).
    pub spinner: String,
    /// Whether it snows on the Workbench look's New tabs
    /// (`crate::workbench_snow`).
    pub snow: bool,
    /// Whether the Workbench look's pages are decorated in the holidays
    /// (`crate::workbench_festive`).
    pub festive: bool,
    /// The folders the user made in the sidebar, in order.
    pub chat_folders: Vec<ChatFolder>,
    /// The conversations that go when their tab closes
    /// (`crate::workbench_new`).
    pub temporary: Vec<String>,
    /// Session info is pulled out beside a conversation.
    pub session_info: bool,
    /// How wide it is (`crate::workbench_info`).
    pub info_width: f32,
    /// Compaction waits until the context is nearly full
    /// (`crate::rolling::normal`), instead of smart context's sizes.
    pub normal_compaction: bool,
    /// Remote control is on (`crate::remote`); the id the command center
    /// knows this computer by, made the first time; and whether the
    /// conversations started on a phone are listed apart.
    pub remote: bool,
    pub remote_id: String,
    pub remote_apart: bool,
    /// Other computers on the command center see this one, and it them
    /// (`crate::peers`).
    pub peers: bool,
}

/// Conversations shown side by side: columns of panes, each with its share
/// (0 to 1) of the page's width, or of its column's height. A conversation
/// is in one split at most, and has a tab.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitView {
    pub columns: Vec<SplitColumn>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitColumn {
    pub share: f32,
    pub panes: Vec<SplitPane>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitPane {
    pub conv: String,
    pub share: f32,
}

/// A folder of conversations the user made in the sidebar: only a list,
/// the conversations stay where they work.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatFolder {
    pub name: String,
    /// Its conversations, by id, in the order they were added.
    pub chats: Vec<String>,
    /// Closed in the sidebar.
    pub shut: bool,
}
