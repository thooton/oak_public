//! The session box, top left of a conversation (title, folder, model, effort,
//! goal, progress meters, agents, heartbeats), the model-switch dialog, and the Notes and Tasks
//! boxes under it.

use super::*;
use crate::composer::GAP;
pub(crate) use crate::look::{corner_area, corner_width, panel_box};
use crate::theme::mix;
use crate::tools::one_line;
use crate::widgets::{
    chevron_v, clip_width, enter_pressed, inset, is_open, left_with, paint_pause, sending_edit,
    paint_prompt, set_open, state_dot,
};

/// What the session box shows: the open conversation, or before one
/// starts, what a new one will use. A goal or effort the user set that
/// hasn't gone out with a request yet shows already.
pub(crate) struct SessionInfo {
    pub(crate) title: String,
    pub(crate) folder: String,
    /// The working folder, when there is one (`folder` reads "no folder
    /// chosen" otherwise): the folder row opens it and copies its path.
    pub(crate) folder_path: Option<std::path::PathBuf>,
    /// The model's name, and its id.
    pub(crate) model: String,
    pub(crate) model_id: String,
    /// Who serves the model.
    pub(crate) provider: api::Provider,
    /// The models it can switch to (the model picker's).
    pub(crate) models: Vec<api::Model>,
    /// Where its requests go when its model fails, in order, each with
    /// its model's name (`Conversation::fallbacks`).
    pub(crate) fallbacks: Vec<(store::Fallback, String)>,
    /// Its checker with the model's name, and how it stands with it
    /// (`crate::checker_view`).
    pub(crate) checker: store::Checker,
    pub(crate) checker_model: String,
    /// The checks it made, oldest first.
    pub(crate) checks: Arc<Vec<agent::checker::Record>>,
    pub(crate) checked: store::Checked,
    /// As the model takes it (`agent::effort_for`), and its levels.
    pub(crate) effort: String,
    pub(crate) efforts: Vec<&'static str>,
    pub(crate) new: bool,
    pub(crate) goal: String,
    /// The goal is endless: the model can't justify or finish it.
    pub(crate) goal_endless: bool,
    /// The goal's auto-continue is paused.
    pub(crate) goal_paused: bool,
    pub(crate) heartbeats: Vec<store::Heartbeat>,
    pub(crate) meters: Vec<store::Meter>,
    pub(crate) notes: SessionNotes,
    /// The subagents it started: number, name, conversation, state.
    pub(crate) agents: Vec<(u64, String, String, AgentState)>,
    advisor_child: Option<u64>,
    /// Some(nudges) once Advisor is loaded in the session.
    advisor: Option<bool>,
    /// For a subagent: its number, and the session that started it
    /// (conversation and title).
    pub(crate) parent: Option<(u64, String, String)>,
    /// In a swarm (/swarm): its row's text, its tip, and the conversation a
    /// click opens (a member's coordinator).
    pub(crate) swarm: Option<(String, String, Option<String>)>,
    /// Draws the separate agent and system prompt note (cloud sessions).
    pub(crate) note_separate_system: bool,
    pub(crate) freebuff_native: bool,
    pub(crate) external: bool,
    /// It runs on another computer: its fallbacks, prompt and tools are
    /// that one's Oak's.
    pub(crate) elsewhere: bool,
    /// A chat (`Conversation::chat`): no folder, no goal, no Freebuff.
    pub(crate) chat: bool,
    /// In Code Mode (`Conversation::code_mode`): no Freebuff.
    pub(crate) code_mode: bool,
    pub(crate) mini_swe: bool,
    /// A named prompt to show in the conversation info, and its live tool choices.
    pub(crate) prompt_name: Option<String>,
    pub(crate) tool_mode: Option<crate::agent_options::ToolMode>,
    pub(crate) tool_policy: tools::Policy,
}

/// A conversation's notes as the session box knows them: the count and
/// size (read under the conversation's lock, cheap) and the conversation
/// to load the notes themselves from, only while the Notes box is open.
#[derive(Default)]
pub(crate) struct SessionNotes {
    count: usize,
    tokens: u64,
    conv: Option<Arc<store::Shared>>,
}

impl SessionInfo {
    pub(crate) fn has_advisor(&self) -> bool {
        self.advisor.is_some()
    }
}

impl SessionNotes {
    pub(crate) fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn load(&self) -> Vec<store::Note> {
        self.conv
            .as_ref()
            .map(|c| c.lock().unwrap().notes.clone())
            .unwrap_or_default()
    }
}

/// A swarm's row in the session box (`SessionInfo::swarm`): for the
/// coordinator its title and how many members work, for a member its name
/// and the swarm's (a click opens the coordinator).
fn swarm_row(seat: &store::Seat) -> (String, String, Option<String>) {
    let sw = crate::swarm::get(&seat.swarm);
    let s = sw.lock().unwrap();
    let title = if s.roster.title.is_empty() { "untitled".to_string() } else { s.roster.title.clone() };
    let posts = s.posts.len();
    if seat.name == crate::swarm::COORDINATOR {
        let live: Vec<&crate::swarm::Member> = s.roster.members.iter().filter(|m| !m.killed && m.name != seat.name).collect();
        let working = live.iter().filter(|m| agent::swarm::state_of(m).0 == agent::swarm::MemberState::Working).count();
        let text = format!("{title}, {working} of {} working", live.len());
        let tip = format!("This conversation coordinates the swarm \"{title}\": {} member{}, {posts} post{} on its board. Its tabs show the board, members and graph.", live.len(), plural(live.len()), plural(posts));
        (text, tip, None)
    } else {
        let killed = if seat.killed { ", removed" } else { "" };
        let text = format!("@{} in {title}{killed}", seat.name);
        let tip = format!("A member of the swarm \"{title}\", talking on its board ({posts} post{}). Click to open its coordinator.", plural(posts));
        (text, tip, Some(seat.swarm.clone()))
    }
}

/// What a subagent in the session box is doing.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum AgentState {
    Idle,
    /// In a turn (a dot, or a prompt when its `tasks` run too).
    Working { tasks: bool },
    /// Its turn is over and background tasks run (a prompt).
    Tasks,
    /// A pause is under way (a spinner).
    Pausing,
    /// Paused (an empty circle).
    Paused,
    /// Stopped by Stop (no sign).
    Stopped,
}

impl AgentState {
    pub(crate) fn of(s: &Session) -> AgentState {
        if s.pausing() {
            AgentState::Pausing
        } else if s.pause_on() {
            if s.conv.lock().unwrap().stopped { AgentState::Stopped } else { AgentState::Paused }
        } else {
            let tasks = s.tasks.running() > 0;
            match s.live.lock().unwrap().busy {
                true => AgentState::Working { tasks },
                false if tasks => AgentState::Tasks,
                false => AgentState::Idle,
            }
        }
    }
}

impl SessionInfo {
    pub(crate) fn new(
        session: Option<&Session>,
        settings: &Settings,
        models: Vec<api::Model>,
        model_name: impl Fn(&str) -> String,
    ) -> SessionInfo {
        // What follows from the model: as a new conversation has it.
        let with = |title: String,
                    folder: String,
                    provider: api::Provider,
                    model: String,
                    effort: &str| SessionInfo {
            title,
            folder_path: (!folder.is_empty() && folder != NO_FOLDER)
                .then(|| std::path::PathBuf::from(&folder)),
            folder,
            model: model_name(&model),
            provider,
            models,
            fallbacks: vec![],
            checker: Default::default(),
            checker_model: String::new(),
            checks: Default::default(),
            checked: Default::default(),
            effort: agent::effort_for(&model, effort),
            efforts: agent::efforts(&model),
            model_id: model,
            new: true,
            goal: String::new(),
            goal_endless: false,
            goal_paused: false,
            heartbeats: vec![],
            meters: vec![],
            notes: SessionNotes::default(),
            agents: vec![],
            advisor_child: None,
            advisor: None,
            parent: None,
            swarm: None,
            note_separate_system: false,
            freebuff_native: provider == api::Provider::Freebuff && settings.freebuff_native_tools,
            external: false,
            elsewhere: false,
            chat: false,
            code_mode: false,
            mini_swe: false,
            prompt_name: None,
            tool_mode: None,
            tool_policy: Default::default(),
        };
        let Some(s) = session else {
            let folder = settings.folder.trim();
            let folder = if folder.is_empty() {
                NO_FOLDER.into()
            } else {
                folder.to_string()
            };
            let provider = settings
                .provider
                .unwrap_or_else(|| api::Provider::of(&settings.model));
            return with(
                "New conversation".into(),
                folder,
                provider,
                settings.model.clone(),
                &settings.effort,
            );
        };
        let pending = s.live.lock().unwrap().commands.clone();
        let c = s.conv.lock().unwrap();
        let (mut effort, mut goal, mut model, mut provider) = (
            c.effort.clone(),
            c.goal.clone(),
            c.model.clone(),
            c.provider(),
        );
        let mut goal_endless = c.goal_endless;
        for cmd in pending {
            match cmd {
                Command::Goal(g, endless) => (goal, goal_endless) = (g, endless),
                Command::Effort(e) => effort = e,
                Command::Model(p, m) => (provider, model) = (p, m),
                Command::Swarm(_) => {}
            }
        }
        let title = if c.title.is_empty() {
            "Untitled".into()
        } else {
            c.title.clone()
        };
        let chat = c.chat;
        let folder = if chat {
            CHAT_FOLDER.to_string()
        } else {
            c.folder.display().to_string()
        };
        let freebuff_native = provider == api::Provider::Freebuff && c.freebuff_native_tools;
        let mut info = SessionInfo {
            freebuff_native,
            external: c.external.is_some(),
            elsewhere: c.peer.is_some(),
            prompt_name: (c.mini_swe || (!c.chat && !freebuff_native && !agent::agy::on(&c) && c.provider() != api::Provider::Quick))
                .then(|| agent::prompt::name(&c).to_owned()),
            tool_mode: Some(crate::agent_options::ToolMode {
                chat: c.chat,
                code: c.code_mode,
                mini_swe: c.mini_swe,
                basic: crate::local::basic_tools(&c.model),
                agy: agent::agy::on(&c).then(|| c.agy.role.clone()),
                mix: c.mix.is_some(),
            }),
            tool_policy: c.tool_policy.clone(),
            new: false,
            // (A new goal waiting to go out starts unpaused.)
            goal_paused: c.goal_paused
                && !goal.is_empty()
                && goal == c.goal
                && goal_endless == c.goal_endless,
            goal_endless: goal_endless && !goal.is_empty(),
            goal,
            heartbeats: c.heartbeats.clone(),
            meters: c.meters.clone(),
            notes: SessionNotes {
                count: c.notes.len(),
                tokens: agent::notes_tokens(&c.notes),
                conv: Some(s.conv.clone()),
            },
            agents: c
                .agents
                .iter()
                .map(|a| (a.id, a.name.clone(), a.conv.clone(), AgentState::Idle))
                .collect(),
            advisor_child: c.advisor.child,
            advisor: agent::advisor::loaded(&c).then_some(c.advisor.nudges),
            parent: c.parent.clone().map(|p| (c.agent_id, p, String::new())),
            swarm: c.swarm.as_ref().map(swarm_row),
            note_separate_system: crate::cloud::is_key(&c.id),
            chat,
            code_mode: c.code_mode,
            mini_swe: c.mini_swe,
            fallbacks: c
                .fallbacks
                .iter()
                .map(|f| (f.clone(), model_name(&f.model)))
                .collect(),
            checker: c.checker.clone(),
            checker_model: model_name(&c.checker.model),
            checks: agent::checker::records(&c.id),
            checked: c.checked.clone(),
            ..with(title, folder, provider, model, &effort)
        };
        if let Some(p) = &c.peer {
            info.models = crate::peers::models(&p.computer);
            info.folder_path = None;
            info.folder = if c.folder.as_os_str().is_empty() { format!("On {}", p.name) } else { format!("{} on {}", c.folder.display(), p.name) };
            (info.prompt_name, info.tool_mode) = (None, None);
        } else if let Some(f) = &c.from {
            info.folder = format!("{}, for {}", info.folder, f.name);
        }
        if info.code_mode {
            info.models
                .retain(|m| agent::code_mode_refuses_provider(true, m.provider).is_none());
        }
        if info.mini_swe {
            info.models.retain(|m| agent::mini_swe::refuses_provider(m.provider).is_none());
        }
        // An agent Oak's harness started can't go on agy's.
        info.models
            .retain(|m| agent::agy::refuses_model(&c, m.provider, &m.id).is_none());
        if crate::workbench_new::is_own_folder(&c.folder) {
            info.folder = "No folder".into();
        }
        if chat {
            // It switches to none of what it can't use.
            info.folder_path = None;
            info.models
                .retain(|m| agent::chat_refuses_provider(true, m.provider).is_none());
        }
        info
    }
}

/// The goal command for a goal set (or cleared, `goal` empty) in the
/// session box, if it changes anything: a new text, or a new mode for the
/// same goal (sent again, so the model learns it). A cleared goal is never
/// endless.
fn goal_change(info: &SessionInfo, goal: String, endless: bool) -> Option<(String, bool)> {
    let endless = endless && !goal.is_empty();
    (goal != info.goal || endless != info.goal_endless).then_some((goal, endless))
}

/// What the folder row reads before a conversation without a folder.
const NO_FOLDER: &str = "no folder chosen";

/// What the folder row reads in a chat (it has none).
const CHAT_FOLDER: &str = "Chat, no files or commands";

/// The session box's folder row: a click opens the folder in the system's
/// file manager (Explorer, or the desktop's through xdg-open); the
/// right-click menu opens it or copies its path. Without a folder the row
/// is plain text, and a folder that no longer exists can't be opened.
pub(crate) fn folder_row(ui: &mut Ui, info: &SessionInfo, text: RichText) {
    let Some(path) = &info.folder_path else {
        ui.add(egui::Label::new(text).truncate())
            .on_hover_text(&info.folder);
        return;
    };
    let resp = ui.add(
        egui::Label::new(text)
            .truncate()
            .show_tooltip_when_elided(false)
            .sense(Sense::click()),
    );
    // (Checked only when used, not every frame: the folder may be on a
    // slow drive.)
    let exists = || path.is_dir();
    let resp = if resp.hovered() && !exists() {
        resp.on_hover_text(format!(
            "{}\nFolder not found. Right-click to copy the path.",
            info.folder
        ))
    } else {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{}\nClick to open. Right-click to copy the path.",
                info.folder
            ))
    };
    if resp.clicked() && exists() {
        open_folder(path);
    }
    resp.context_menu(|ui| {
        if ui
            .add_enabled(exists(), egui::Button::new("Open folder"))
            .on_disabled_hover_text("Folder not found")
            .clicked()
        {
            open_folder(path);
            ui.close();
        }
        if ui.button("Copy path").clicked() {
            ui.ctx().copy_text(info.folder.clone());
            ui.close();
        }
    });
}

/// Opens `path` in the system's file manager, without waiting for it.
fn open_folder(path: &std::path::Path) {
    let _ = oak_sys::desk::open(path);
}

/// What the user did in the session box.
#[derive(Default)]
pub(crate) struct BoxActions {
    effort: Option<String>,
    /// A model to switch to: its provider and id.
    model: Option<(api::Provider, String)>,
    /// A goal to set (empty clears it), and whether it is endless.
    goal: Option<(String, bool)>,
    /// Pause (true) or resume the goal's auto-continue.
    goal_pause: Option<bool>,
    pub(crate) stop_beat: Option<u64>,
    remove_meter: Option<u64>,
    /// A subagent (or a subagent's main session) to open in its tab.
    open: Option<String>,
    pub(crate) edit_start: bool,
    edit_end: bool,
    /// Rename the conversation (`rename.rs`).
    pub(crate) rename: bool,
    /// Open the fallbacks dialog (`fallback_dialog`).
    pub(crate) fallbacks: bool,
    /// The checker, as changed.
    pub(crate) checker: Option<store::Checker>,
    /// Open the checks dialog (`checks_dialog`).
    pub(crate) checks: Option<crate::checker_view::See>,
    pub(crate) tool_policy: Option<tools::Policy>,
    advisor_nudges: Option<bool>,
}

impl BoxActions {
    /// The model and effort picked.
    pub(crate) fn picks(self) -> (Option<(api::Provider, String)>, Option<String>) {
        (self.model, self.effort)
    }
}

#[oak_macros::by_module]
impl App {
    /// The session box, in the chat's top right corner: title, folder,
    /// model, the effort (a click opens the levels), the goal (a click
    /// edits it) and the model's heartbeats. Hidden when the window is too
    /// narrow for it beside the transcript.
    pub(crate) fn session_box(&mut self, ctx: &egui::Context, t: &Theme, area: Rect) {
        // Max already placed the card or inspector before laying out the chat.
        if crate::workbench::is(t) && self.settings.navigation() == store::Navigation::TopBarMax && self.bench.info.docked {
            return;
        }
        self.session_boxes.clear();
        // A conversation's only, in the top left corner, clear of the transcript.
        let Screen::Chat(id) = &self.screen else {
            return;
        };
        let id = id.clone();
        // A plugin's tab: its own box, if it has one.
        if let Some(kind) = crate::plugins::tab_kind(&id) {
            return kind.corner(ctx, self, &id, area);
        }
        if cloud::is_key(&id) {
            return self.cloud_box(ctx, t, area, &id);
        }
        let Some(w) = corner_width(area) else { return };
        let key = self.draft_key.clone();
        // A super agent on this computer, and its subagents: as the
        // command center's look (`super_local`).
        let kind = self.sessions.get(&key).map(|s| {
            let c = s.conv.lock().unwrap();
            (
                crate::super_local::is_super(&c),
                crate::super_local::is_super_agent(&c),
            )
        });
        match kind {
            Some((true, _)) => return self.local_super_box(ctx, t, area, &key),
            Some((_, true)) => return self.local_agent_box(ctx, t, area, &key),
            // (Workbench: pulled out at the right, `App::bench_info`, and
            // in the corner when there is no sidebar.)
            _ if self.has_bench_box() => return self.bench_box(ctx, t, area, &key),
            _ if crate::workbench::is(t) => return,
            _ => {}
        }
        let info = self.session_info(&key, ctx);
        let mut act = BoxActions::default();
        let editing = self.goal_edit.as_mut().filter(|g| g.key == key);
        let tasks = self.sessions.get(&key).map(|s| s.tasks.clone());
        let bottom = area.bottom() - GAP;
        // Their rects: a plugin drawing over the transcript (`chat_scene`)
        // has them as solids.
        self.session_boxes = crate::look::panel_boxes(|| {
            corner_area(ctx, "session-box", area, |ui| {
                panel_box(ui, t, w, 10, 8.0, |ui| {
                    crate::checker_view::banner(ui, t, &key, &info);
                    session_rows(ui, t, &info, editing, &mut act);
                });
                if let Some(tasks) = tasks {
                    side_boxes(ui, t, w, bottom, &key, &info, &tasks);
                }
            });
        });
        self.box_actions(ctx, t, &key, &info, act);
    }

    /// What there is to show about conversation `key`, or the new one.
    pub(crate) fn session_info(&self, key: &str, ctx: &egui::Context) -> SessionInfo {
        let models = match &*self.models.lock().unwrap() {
            Some(Ok(list)) => list.clone(),
            _ => vec![],
        };
        if !tools::LEAN
            && let Some(s) = self.sessions.get(key)
            && rewrites::notes_on()
        {
            // Rewrite notes (Unslop): new and changed notes go to be rewritten.
            rewrites::start_notes(&s.conv, ctx);
        }
        let mut info = SessionInfo::new(self.sessions.get(key), &self.settings, models, |m| {
            self.model_name(m)
        });
        for a in &mut info.agents {
            a.3 = self
                .sessions
                .get(&a.2)
                .map_or(AgentState::Idle, AgentState::of);
        }
        if let Some((_, conv, title)) = &mut info.parent {
            *title = self
                .sessions
                .get(conv.as_str())
                .map(|s| s.conv.lock().unwrap().title.clone())
                .unwrap_or_default();
        }
        info
    }

    /// Does what the session box of conversation `key` (or of the new
    /// screen) asked for; `info` is what it showed.
    pub(crate) fn box_actions(
        &mut self,
        ctx: &egui::Context,
        t: &Theme,
        key: &str,
        info: &SessionInfo,
        act: BoxActions,
    ) {
        if let Some(policy) = act.tool_policy
            && let Some(s) = self.sessions.get(key)
        {
            let mut c = s.conv.lock().unwrap();
            c.tool_policy = if c.external.is_some() { agent::external_policy(policy) } else { policy };
            c.cache.cold();
            c.save();
        }
        if let Some(s) = self.sessions.get(key)
            && let Some(on) = act.advisor_nudges
        {
            agent::advisor::set_nudges(&mut s.conv.lock().unwrap(), on);
        }
        if act.edit_start {
            self.goal_edit = Some(GoalEdit {
                key: key.to_string(),
                text: info.goal.clone(),
                focus: true,
                endless: info.goal_endless,
            });
        }
        if act.edit_end {
            self.goal_edit = None;
        }
        if act.rename {
            self.start_rename(key);
        }
        if let Some((p, m)) = act
            .model
            .filter(|(p, m)| *m != info.model_id || *p != info.provider)
        {
            if self.sessions.contains_key(key) {
                // A conversation's switch asks first (`model_switch_dialog`).
                self.model_switch = Some((key.to_string(), p, m));
            } else {
                self.settings.provider = Some(p);
                self.settings.model = m;
                store::save_settings(&self.settings);
            }
        }
        if let (Some(k), Some(s)) = (act.checker, self.sessions.get(key)) {
            s.set_checker(k, ctx);
        }
        if let Some(see) = act.checks {
            self.checks = Some(crate::checker_view::Checks::new(key, see));
        }
        if act.fallbacks && self.sessions.contains_key(key) {
            self.fallback_edit = Some(key.to_string());
        }
        // Once a pass: the Workbench look shows a conversation's choices in
        // several places, and a click in a dialog drawn twice counts twice.
        let drawn = (ctx.cumulative_pass_nr(), key.to_string());
        if self.bench.dialogs != drawn {
            self.bench.dialogs = drawn;
            // (Another conversation in view beside this one keeps its own.)
            if !self.model_switch.as_ref().is_some_and(|m| self.asked_beside(&m.0, key)) {
                self.model_switch_dialog(ctx, t, key);
            }
            if !self.fallback_edit.as_ref().is_some_and(|conv| self.asked_beside(conv, key)) {
                self.fallback_dialog(ctx, t, key, info);
            }
            if !self.checks.as_ref().is_some_and(|c| self.asked_beside(c.conv(), key)) {
                self.checks_dialog(ctx, t, key);
            }
        } else if self.model_switch.is_some() || self.fallback_edit.is_some() || self.checks.is_some() {
            ctx.request_repaint();
        }
        if let Some(e) = act.effort.filter(|e| *e != info.effort) {
            match self.sessions.get(key) {
                Some(s) => s.command(Command::Effort(e)),
                None => {
                    self.settings.effort = e;
                    store::save_settings(&self.settings);
                }
            }
        }
        if let Some((g, endless)) = act.goal.and_then(|(g, e)| goal_change(info, g, e)) {
            if info.freebuff_native && !g.is_empty() {
                self.hint = Some(agent::FREEBUFF_NATIVE_GOAL.into());
            } else {
                match self.sessions.get(key) {
                    Some(s) => s.command(Command::Goal(g, endless)),
                    // Before a conversation, a goal starts one (with the
                    // message being written, if any).
                    None if !g.is_empty() => self.send_input(|app, text, images| {
                        app.start_conversation(text, images, Some(Command::Goal(g, endless)), ctx)
                }),
                None => {}
                }
            }
        }
        if let (Some(beat), Some(s)) = (act.stop_beat, self.sessions.get(key)) {
            s.stop_heartbeat(beat);
        }
        if let (Some(meter), Some(s)) = (act.remove_meter, self.sessions.get(key)) {
            s.remove_meter(meter);
        }
        if let (Some(on), Some(s)) = (act.goal_pause, self.sessions.get(key)) {
            s.set_goal_paused(on);
        }
        if let Some(id) = act.open.filter(|id| self.sessions.contains_key(id)) {
            self.open(id);
        }
    }
}

#[oak_macros::by_module]
impl App {
    /// Conversation `conv`, whose dialog is open, isn't `key` but is in view
    /// with it: a pane of split view, or a side chat and its source.
    fn asked_beside(&self, conv: &str, key: &str) -> bool {
        conv != key && (self.bench.pane || self.side_chat.as_deref() == Some(conv) || self.shown_view().is_some_and(|v| v.has(conv)))
    }

    /// Asks before switching conversation `key` to another model: the new
    /// model has none of the conversation in its prompt cache, so its first
    /// request reads all of it again, at the full input price. Switch sends
    /// the change (`Command::Model`); Cancel, Esc or a click outside drops it.
    /// A switch asked for in another tab is dropped when this one shows.
    pub(crate) fn model_switch_dialog(&mut self, ctx: &egui::Context, t: &Theme, key: &str) {
        let Some((conv, provider, model)) = self.model_switch.clone() else {
            return;
        };
        let Some(s) = self.sessions.get(&conv).filter(|_| conv == key) else {
            self.model_switch = None;
            return;
        };
        let context = s.conv.lock().unwrap().rolling.context;
        let name = self.model_name(&model);
        let mut choice = None;
        let modal = egui::Modal::new(Id::unique("model-switch"))
            .frame(egui::Frame::new().fill(t.panel).stroke(Stroke::new(1.0, t.line)).inner_margin(Margin::same(18)))
            .show(ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new(format!("Switch to {name}?")).strong().color(t.ink));
                ui.add_space(8.0);
                let size = if context > 0 { format!(" (about {}k tokens)", rolling::fmt_thousands(context)) } else { String::new() };
                let text = format!(
                    "The next request rereads the context{size} at full input price and may take longer. Conversation history is preserved."
                );
                ui.label(RichText::new(text).color(t.ink2));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.add(Button::new(RichText::new("Switch").color(t.accent))).clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        choice = Some(false);
                    }
                });
            });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        if let Some(switch) = choice {
            if switch {
                s.command(Command::Model(provider, model));
            }
            self.model_switch = None;
        }
    }
}

#[oak_macros::by_module]
impl App {
    /// The fallbacks of conversation `key`, opened from its session box:
    /// the list in order of priority (each moved up or down, or removed)
    /// and Add, the models by provider as the provider row lists them.
    /// Changes are saved as they are made (`Session::set_fallbacks`); Done,
    /// Esc or a click outside closes it. One asked for in another tab is
    /// dropped when this one shows.
    pub(crate) fn fallback_dialog(
        &mut self,
        ctx: &egui::Context,
        t: &Theme,
        key: &str,
        info: &SessionInfo,
    ) {
        let Some(conv) = self.fallback_edit.clone() else {
            return;
        };
        let Some(s) = self.sessions.get(&conv).filter(|_| conv == key).cloned() else {
            self.fallback_edit = None;
            return;
        };
        let list = s.conv.lock().unwrap().fallbacks.clone();
        let names: Vec<String> = list.iter().map(|f| self.model_name(&f.model)).collect();
        let (mut change, mut add, mut done) = (None, None, false);
        let modal = crate::widgets::dialog("fallbacks", t).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new("Fallbacks").size(16.0).color(t.ink));
            ui.add_space(6.0);
            let about = "When a request fails, or every account is at its usage limit, the conversation moves to the first fallback that can take it. The new model rereads the context at full input price.";
            ui.add(egui::Label::new(RichText::new(about).small().color(t.ink2)).wrap());
            ui.add_space(10.0);
            for (i, (f, name)) in list.iter().zip(&names).enumerate() {
                if let Some(op) = fallback_row(ui, t, i, list.len(), f, name) {
                    change = Some((i, op));
                }
            }
            if list.is_empty() {
                caption(ui, "No fallbacks", t.ink3);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let resp = ui.button("Add…");
                egui::Popup::menu(&resp).width(160.0).show(|ui| {
                    let mut any = false;
                    for provider in api::Provider::ALL {
                        // Not the model it has now, nor one listed already.
                        let free = |m: &&api::Model| !(provider == info.provider && m.id == info.model_id) && !list.iter().any(|f| f.provider == provider && f.model == m.id);
                        let group: Vec<&api::Model> = info.models.iter().filter(|m| m.provider == provider).filter(free).collect();
                        if group.is_empty() {
                            continue;
                        }
                        any = true;
                        ui.menu_image_text_button(crate::providers_view::logo_image(ui.ctx(), provider, 14.0), RichText::new(provider.name()).color(t.ink), |ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                            for m in group {
                                if model_choice(ui, t, false, m) {
                                    add = Some(store::Fallback { provider, model: m.id.clone() });
                                }
                            }
                        });
                    }
                    if !any {
                        let text = if info.models.is_empty() { "Loading models…" } else { "No other models: add an account on Home" };
                        caption(ui, text, t.ink3);
                    }
                });
                done = ui.button("Done").clicked();
            });
        });
        let mut next = list.clone();
        match change {
            Some((i, FallbackOp::Up)) if i > 0 => next.swap(i, i - 1),
            Some((i, FallbackOp::Down)) if i + 1 < next.len() => next.swap(i, i + 1),
            Some((i, FallbackOp::Remove)) => drop(next.remove(i)),
            _ => {}
        }
        next.extend(add);
        if next != list {
            s.set_fallbacks(next);
        }
        if done || modal.should_close() {
            self.fallback_edit = None;
        }
    }
}

/// What a fallback's row in the fallbacks dialog asked for.
#[derive(Clone, Copy)]
enum FallbackOp {
    Up,
    Down,
    Remove,
}

/// A fallback's row in the fallbacks dialog: its place, its provider's logo,
/// its model and provider (and whether it is signed in), then move up, move
/// down and remove.
fn fallback_row(
    ui: &mut Ui,
    t: &Theme,
    i: usize,
    n: usize,
    f: &store::Fallback,
    name: &str,
) -> Option<FallbackOp> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let p = ui.painter();
    p.text(
        egui::pos2(r.left(), r.center().y),
        Align2::LEFT_CENTER,
        format!("{}", i + 1),
        font.clone(),
        t.ink3,
    );
    let logo = Rect::from_center_size(egui::pos2(r.left() + 24.0, r.center().y), vec2(14.0, 14.0));
    crate::providers_view::paint_logo(ui, f.provider, logo);
    let button = 20.0;
    let buttons = r.right() - 3.0 * (button + 4.0);
    let mut job = egui::text::LayoutJob::default();
    let fmt = |font: FontId, color| egui::TextFormat {
        font_id: font,
        color,
        ..Default::default()
    };
    job.append(name, 0.0, fmt(font.clone(), t.ink));
    let small = egui::TextStyle::Small.resolve(ui.style());
    let about = if f.provider.on() {
        format!("  ({})", f.provider.name())
    } else {
        format!("  ({}, not signed in)", f.provider.name())
    };
    job.append(&about, 0.0, fmt(small, t.ink3));
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((buttons - logo.right() - 14.0).max(0.0));
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let at = egui::pos2(logo.right() + 8.0, r.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, t.ink);
    let rect = |k: f32| {
        Rect::from_min_size(
            egui::pos2(buttons + k * (button + 4.0), r.center().y - button / 2.0),
            vec2(button, button),
        )
    };
    let id = ui.scope_id().with(("fallback", i));
    let mut op = None;
    if i > 0
        && crate::widgets::icon_button(ui, t, rect(0.0), id.with("up"), "Move up", |p, r, c| {
            chevron_v(p, r.center(), true, c)
        })
    {
        op = Some(FallbackOp::Up);
    }
    if i + 1 < n
        && crate::widgets::icon_button(ui, t, rect(1.0), id.with("down"), "Move down", |p, r, c| {
            chevron_v(p, r.center(), false, c)
        })
    {
        op = Some(FallbackOp::Down);
    }
    if crate::widgets::icon_button(
        ui,
        t,
        rect(2.0),
        id.with("remove"),
        "Remove",
        crate::widgets::draw_x,
    ) {
        op = Some(FallbackOp::Remove);
    }
    op
}

/// Notes and tasks under the session box, for a conversation: each a
/// drop-down. Open ones share the height left down to `bottom`.
pub(crate) fn side_boxes(
    ui: &mut Ui,
    t: &Theme,
    w: f32,
    bottom: f32,
    key: &str,
    info: &SessionInfo,
    tasks: &tasks::Tasks,
) {
    let show_notes = !tools::LEAN;
    let notes_open = show_notes && side_open(ui, "notes") && !info.notes.is_empty();
    let summary = tasks.summary();
    let tasks_open = side_open(ui, "tasks") && summary.total > 0;
    let boxes = if show_notes { 2.0 } else { 1.0 };
    let left = bottom - ui.min_rect().bottom() - boxes * (SIDE_HEAD + 8.0 + 16.0);
    let list_h = (left / (notes_open as u8 + tasks_open as u8).max(1) as f32).max(80.0);
    // The lean toolset has no NOTE.
    if show_notes {
        notes_box(ui, t, w, info, list_h);
    }
    tasks_box(ui, t, w, key, tasks, summary, list_h);
}

/// Under the goal: pause or resume its auto-continue. Paused, the goal
/// stays (the model still has it) but OAK doesn't ask the model to carry
/// on when it ends its turn; the model isn't told.
fn goal_pause_row(ui: &mut Ui, t: &Theme, paused: bool, act: &mut BoxActions) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click());
    let lit = resp.hovered();
    let p = ui.painter();
    let icon = Rect::from_center_size(egui::pos2(r.left() + 6.0, r.center().y), vec2(12.0, 12.0));
    let color = if paused {
        t.accent
    } else if lit {
        t.ink
    } else {
        t.ink3
    };
    if paused {
        let c = icon.center();
        p.add(egui::Shape::convex_polygon(
            vec![
                c + vec2(-3.0, -4.5),
                c + vec2(4.5, 0.0),
                c + vec2(-3.0, 4.5),
            ],
            color,
            Stroke::NONE,
        ));
    } else {
        paint_pause(p, icon, color);
    }
    let (text, text_color) = if paused {
        ("goal paused, resume", if lit { t.ink } else { t.ink2 })
    } else {
        ("pause goal", color)
    };
    p.text(
        egui::pos2(r.left() + 18.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        font,
        text_color,
    );
    let tip = if paused {
        "Resume automatic goal continuation"
    } else {
        "Pause automatic goal continuation; current work continues."
    };
    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
    {
        act.goal_pause = Some(!paused);
    }
}

/// A session box row that opens a menu: `key` (if any) faint, then `value`
/// and a chevron. Returns the row and whether its menu is open.
fn dropdown_row(ui: &mut Ui, t: &Theme, key: Option<&str>, value: &str) -> (egui::Response, bool) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let (r, resp) = row_rect(ui);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let lit = resp.hovered() || open;
    let x = match key {
        Some(k) => {
            let key = ui.painter().text(
                egui::pos2(r.left(), r.center().y),
                Align2::LEFT_CENTER,
                k,
                font.clone(),
                t.ink3,
            );
            (r.left() + 44.0).max(key.right() + 8.0)
        }
        None => r.left(),
    };
    let shown = clip_width(ui, value, &font, (r.right() - x - 18.0).max(0.0));
    let p = ui.painter();
    let g = p.text(
        egui::pos2(x, r.center().y),
        Align2::LEFT_CENTER,
        shown,
        font,
        if lit { t.ink } else { t.ink2 },
    );
    chevron_v(
        p,
        egui::pos2(g.right() + 9.0, r.center().y),
        false,
        if lit { t.ink } else { t.ink3 },
    );
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), open)
}

/// A choice in a session box menu, the one `on` in the accent. True when clicked.
fn choice(ui: &mut Ui, t: &Theme, on: bool, label: &str) -> bool {
    ui.selectable_label(
        on,
        RichText::new(label).color(if on { t.accent } else { t.ink }),
    )
    .clicked()
}

/// A session box row's rect and response: as wide as the box, 18 tall.
fn row_rect(ui: &mut Ui) -> (Rect, egui::Response) {
    ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click())
}

/// A row of the session box (`key` faint, then `value` in `color`) that
/// opens `conv` when clicked, `tip` on hover.
fn open_row(
    ui: &mut Ui,
    t: &Theme,
    font: &FontId,
    key: &str,
    value: &str,
    color: Color32,
    tip: String,
) -> bool {
    let resp = ui.add(
        egui::Label::new(labeled(t, font, key, value, color))
            .truncate()
            .sense(Sense::click()),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

/// `key` in the accent then `value` in `color`, both in `font`.
fn labeled(
    t: &Theme,
    font: &FontId,
    key: &str,
    value: &str,
    color: Color32,
) -> egui::text::LayoutJob {
    let fmt = |color| egui::TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    let mut job = egui::text::LayoutJob::default();
    job.append(key, 0.0, fmt(t.accent));
    job.append(value, 0.0, fmt(color));
    job
}

/// How a model reads in the pickers: Freebuff's say when they aren't on
/// the account's plan, a Claude Fable one until when a limited-time offer
/// includes it (`api::fable_offer`).
pub(crate) fn model_label(m: &api::Model) -> String {
    if m.provider == api::Provider::Claude {
        return match api::fable_offer(&m.id, &api::accounts(), api::now_ms()) {
            Some((note, _)) if !note.is_empty() => format!("{} · {note}", m.name),
            _ => m.name.clone(),
        };
    }
    if m.provider != api::Provider::Freebuff {
        return m.name.clone();
    }
    let plan = if crate::freebuff::premium(&m.id) {
        ", paid plan"
    } else if crate::freebuff::opens_at(&m.id).is_some() {
        ", coming soon"
    } else if !crate::freebuff::in_catalog(&m.id) {
        ", not on this plan"
    } else {
        ""
    };
    format!("{}{plan}", m.name)
}

/// What a model's entry in the pickers says on hover: how the Claude
/// accounts' plans pay for a Fable model.
pub(crate) fn model_tip(m: &api::Model) -> Option<String> {
    (m.provider == api::Provider::Claude)
        .then(|| api::fable_offer(&m.id, &api::accounts(), api::now_ms()))?
        .map(|(_, tip)| tip)
}

/// A picker entry for model `m` (`choice`, with its `model_tip`).
pub(crate) fn model_choice(ui: &mut Ui, t: &Theme, on: bool, m: &api::Model) -> bool {
    let resp = ui.selectable_label(
        on,
        RichText::new(model_label(m)).color(if on { t.accent } else { t.ink }),
    );
    match model_tip(m) {
        Some(tip) => resp.on_hover_text(tip).clicked(),
        None => resp.clicked(),
    }
}

/// The session box's provider row: its logo and name, and the chevron.
fn provider_row(ui: &mut Ui, t: &Theme, p: api::Provider) -> (egui::Response, bool) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let (r, resp) = row_rect(ui);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let lit = resp.hovered() || open;
    // The logo centered on the name's letters (not on the row, whose
    // text sits a little low).
    let painter = ui.painter();
    let galley =
        painter.layout_no_wrap(p.name().to_string(), font, if lit { t.ink } else { t.ink2 });
    let text =
        Align2::LEFT_CENTER.anchor_size(egui::pos2(r.left() + 18.0, r.center().y), galley.size());
    let logo = Rect::from_center_size(
        egui::pos2(r.left() + 6.0, text.center().y),
        vec2(12.0, 12.0),
    );
    crate::providers_view::paint_logo(ui, p, logo);
    painter.galley(text.min, galley, t.ink2);
    chevron_v(
        painter,
        egui::pos2(text.right() + 9.0, r.center().y),
        false,
        if lit { t.ink } else { t.ink3 },
    );
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), open)
}

/// What there is to know about how a conversation runs, a sentence each.
pub(crate) fn about(info: &SessionInfo) -> impl Iterator<Item = &'static str> {
    [
        // Freebuff (and the cloud sessions) run their own agent and system
        // prompt: Oak is only the pipe to them.
        info.freebuff_native.then_some("Uses only Freebuff’s prompt and tools; no Oak setup briefing"),
        ((info.provider == api::Provider::Freebuff && !info.freebuff_native) || info.note_separate_system).then_some("Uses its own agent and system prompt"),
        info.code_mode.then_some("Code Mode (experimental): the model runs JavaScript in a Node.js REPL, with Oak's tools as functions"),
    ]
    .into_iter()
    .flatten()
}

/// Whether it can have a goal. (A chat has none: `tools::CHAT_TOOLS`.)
pub(crate) fn takes_goal(info: &SessionInfo) -> bool {
    !info.external && !info.chat && !info.mini_swe && (!info.freebuff_native || !info.goal.is_empty())
}

/// The session box's rows.
pub(crate) fn session_rows(
    ui: &mut Ui,
    t: &Theme,
    info: &SessionInfo,
    editing: Option<&mut GoalEdit>,
    act: &mut BoxActions,
) {
    ui.spacing_mut().item_spacing.y = 3.0;
    title_row(ui, t, info, act);
    folder_row(ui, info, RichText::new(&info.folder).small().color(t.ink3));
    let font = egui::TextStyle::Small.resolve(ui.style());
    // (Workbench: under the message box.)
    if !crate::workbench::is(t) {
        model_rows(ui, t, info, act);
    }
    for note in about(info) {
        ui.add_space(3.0);
        ui.add(egui::Label::new(RichText::new(note).small().color(t.ink3)).wrap());
    }
    ui.add_space(4.0);
    if takes_goal(info) {
        goal_rows(ui, t, info, &font, false, editing, act);
    }
    if !info.meters.is_empty() {
        ui.add_space(4.0);
        meter_rows(ui, t, &info.meters, act);
    }
    if let Some(name) = &info.prompt_name {
        ui.add(egui::Label::new(RichText::new(format!("System prompt: {name}")).small().color(t.ink2)).truncate())
            .on_hover_text(name);
    }
    if let Some(mode) = &info.tool_mode {
        let mut policy = info.tool_policy.clone();
        if crate::agent_options::allowed_tools(ui, "session-tools", mode, &mut policy, crate::agent_options::ToolsLayout::Sidebar).changed {
            act.tool_policy = Some(policy);
        }
    }
    link_rows(ui, t, info, &font, act);
}

/// The session box's title. A conversation's own (not a subagent's): a
/// double-click or the right-click menu renames it.
fn title_row(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
    let title = RichText::new(&info.title)
        .color(if info.new { t.ink2 } else { t.ink })
        .strong();
    if info.new || info.parent.is_some() || info.note_separate_system {
        ui.add(egui::Label::new(title).truncate())
            .on_hover_text(&info.title);
    } else {
        let resp = ui
            .add(
                egui::Label::new(title)
                    .truncate()
                    .selectable(false)
                    .sense(Sense::click()),
            )
            .on_hover_text(format!("{}\nDouble-click to rename", info.title));
        if resp.double_clicked() {
            act.rename = true;
        }
        resp.context_menu(|ui| {
            if ui.button("Rename…").clicked() {
                act.rename = true;
                ui.close();
            }
        });
    }
}

/// The session box's provider, model and effort, each a drop-down.
fn model_rows(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
    if info.external {
        caption(ui, &format!("{} · {}", info.provider.name(), info.model), t.ink2);
    } else {
        model_picker(ui, t, info, act);
    }
    effort_and_fallbacks(ui, t, info, act);
}

fn model_picker(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
    // The provider: a click opens the providers, each with its models to
    // the right (a provider is chosen with one of its models).
    let (resp, open) = provider_row(ui, t, info.provider);
    let resp = if open || info.new || info.models.is_empty() {
        resp
    } else {
        resp.on_hover_text("Switching provider resets the prompt cache")
    };
    egui::Popup::menu(&resp).width(160.0).show(|ui| provider_menu(ui, t, info, act));

    // The model: a click opens the provider's models.
    let model = if info.model.is_empty() {
        "no model"
    } else {
        info.model.as_str()
    };
    let (resp, open) = dropdown_row(ui, t, None, model);
    let resp = if open || info.new || info.models.is_empty() {
        resp
    } else {
        resp.on_hover_text("Switching model resets the prompt cache")
    };
    egui::Popup::menu(&resp).width(200.0).show(|ui| {
        // A label with a note ("· Included until …") widens the menu.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let group: Vec<&api::Model> = info
            .models
            .iter()
            .filter(|m| m.provider == info.provider)
            .collect();
        for m in &group {
            if model_choice(ui, t, info.model_id == m.id, m) {
                act.model = Some((info.provider, m.id.clone()));
            }
        }
        if group.is_empty() {
            let text = if info.models.is_empty() {
                "Loading models…".to_string()
            } else {
                format!("No {} models: add an account on Home", info.provider.name())
            };
            caption(ui, &text, t.ink3);
        }
    });

}

/// The providers, each with its models to the right.
pub(crate) fn provider_menu(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
    for provider in api::Provider::ALL {
        let group: Vec<&api::Model> = info
            .models
            .iter()
            .filter(|m| m.provider == provider)
            .collect();
        if group.is_empty() {
            continue;
        }
        let label = RichText::new(provider.name()).color(if provider == info.provider {
            t.accent
        } else {
            t.ink
        });
        ui.menu_image_text_button(
            crate::providers_view::logo_image(ui.ctx(), provider, 14.0),
            label,
            |ui| {
                for m in group {
                    if model_choice(
                        ui,
                        t,
                        info.provider == provider && info.model_id == m.id,
                        m,
                    ) {
                        act.model = Some((provider, m.id.clone()));
                    }
                }
            },
        );
    }
    if info.models.is_empty() {
        caption(ui, "Loading models…", t.ink3);
    }
}

/// The model's effort levels.
pub(crate) fn effort_menu(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
    for &e in &info.efforts {
        if choice(ui, t, info.effort == e, e) {
            act.effort = Some(e.to_string());
        }
    }
    if info.efforts.is_empty() {
        caption(ui, "Not supported by this model", t.ink3);
    }
}

/// The fallbacks' item of a model menu: opens their dialog.
pub(crate) fn fallback_item(ui: &mut Ui, info: &SessionInfo, act: &mut BoxActions) {
    let shown = match info.fallbacks.as_slice() {
        [] => "Fallbacks…".to_string(),
        list => format!("Fallbacks ({})…", list.len()),
    };
    if ui.button(shown).on_hover_text("Models to move to when this one fails").clicked() {
        act.fallbacks = true;
        ui.close();
    }
}

fn effort_and_fallbacks(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
    // The effort: a click opens the levels.
    let shown = if info.efforts.is_empty() {
        "none"
    } else {
        info.effort.as_str()
    };
    let (resp, open) = dropdown_row(ui, t, Some("effort"), shown);
    let resp = if !open && info.efforts.is_empty() {
        resp.on_hover_text("Not supported by this model")
    } else {
        resp
    };
    egui::Popup::menu(&resp).width(120.0).show(|ui| effort_menu(ui, t, info, act));

    // The fallbacks: a click opens their dialog (`fallback_dialog`).
    if !info.new && !info.external && !info.elsewhere {
        let shown = match info.fallbacks.as_slice() {
            [] => "none".to_string(),
            [(_, name)] => name.clone(),
            [(_, name), rest @ ..] => format!("{name}, +{}", rest.len()),
        };
        let (resp, _) = dropdown_row(ui, t, Some("fallback"), &shown);
        let tip = if info.fallbacks.is_empty() {
            "Models to move to when this one fails".to_string()
        } else {
            info.fallbacks
                .iter()
                .enumerate()
                .map(|(i, (f, name))| format!("{}. {name} ({})", i + 1, f.provider.name()))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if resp.on_hover_text(tip).clicked() {
            act.fallbacks = true;
        }
    }
    let size = egui::TextStyle::Small.resolve(ui.style()).size;
    crate::checker_view::row(ui, t, info, act, size);
}

/// The session box's links: the parent, the subagents and the heartbeats.
fn link_rows(ui: &mut Ui, t: &Theme, info: &SessionInfo, font: &FontId, act: &mut BoxActions) {
    agent_links(ui, t, info, font, act);
    beat_rows(ui, t, info, font, act);
}

/// Its swarm, the session that started it, the agents it started, and
/// Advisor's nudges.
pub(crate) fn agent_links(ui: &mut Ui, t: &Theme, info: &SessionInfo, font: &FontId, act: &mut BoxActions) {
    // In a swarm: the coordinator's swarm, or the member's seat (a click
    // opens its coordinator, which its parent row would too).
    if let Some((text, tip, open)) = &info.swarm {
        match open {
            Some(conv) => {
                if open_row(ui, t, font, "swarm  ", text, t.ink2, tip.clone()) {
                    act.open = Some(conv.clone());
                }
            }
            None => {
                ui.add(egui::Label::new(labeled(t, font, "swarm  ", text, t.ink2)).truncate()).on_hover_text(tip);
            }
        }
    }
    // A subagent: the session that started it; a click opens it.
    if let Some((n, conv, title)) = info.parent.as_ref().filter(|_| info.swarm.as_ref().is_none_or(|s| s.2.is_none())) {
        let title = if title.is_empty() { "Untitled" } else { title };
        let tip = format!("Parent session: {title}");
        if open_row(
            ui,
            t,
            font,
            "agent  ",
            &format!("{n} of {title}"),
            t.ink2,
            tip,
        ) {
            act.open = Some(conv.clone());
        }
    }
    // The subagents it started: a dot while one works, a prompt while its
    // tasks run, a spinner while it pauses, an empty circle once paused; a
    // click opens it.
    for (n, name, conv, state) in &info.agents {
        let advisor = Some(*n) == info.advisor_child;
        if agent_row(ui, t, font, (!advisor).then_some(*n), name, *state) {
            act.open = Some(conv.clone());
        }
    }
    if let Some(nudges) = info.advisor {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Advisor Nudges").small());
            if crate::widgets::switch(ui, t, nudges, vec2(26.0, 14.0))
                .on_hover_text("Remind this agent when it hasn't consulted Advisor. Set the interval in Plugins → Advisor.")
                .clicked()
            {
                act.advisor_nudges = Some(!nudges);
            }
        });
    }
}

fn beat_rows(ui: &mut Ui, t: &Theme, info: &SessionInfo, font: &FontId, act: &mut BoxActions) {
    for h in &info.heartbeats {
        let text = format!(
            "{}, {}",
            h.words(),
            one_line(&h.message)
        );
        let resp = ui.add(
            egui::Label::new(labeled(t, font, "beat  ", &text, t.ink3))
                .truncate()
                .sense(Sense::click()),
        );
        let tip = format!(
            "{} {}: {}\nNext in {}\nRight-click to stop it",
            if h.once { "Timer" } else { "Heartbeat" },
            h.id,
            h.message,
            until(h.next_at)
        );
        resp.on_hover_text(tip).context_menu(|ui| {
            if ui.button(if h.once { "Stop timer" } else { "Stop heartbeat" }).clicked() {
                act.stop_beat = Some(h.id);
                ui.close();
            }
        });
    }
}

/// The goal being edited in the session box.
pub(crate) struct GoalEdit {
    /// The conversation (or the new screen's draft key).
    pub(crate) key: String,
    pub(crate) text: String,
    /// The field is to take focus.
    pub(crate) focus: bool,
    /// Endless: the model can't justify or finish the goal.
    pub(crate) endless: bool,
}

/// The session box's goal: a click edits it (`editing`); under it,
/// pausing it.
/// (`headed`: under a heading that says it is the goal.)
pub(crate) fn goal_rows(
    ui: &mut Ui,
    t: &Theme,
    info: &SessionInfo,
    font: &FontId,
    headed: bool,
    editing: Option<&mut GoalEdit>,
    act: &mut BoxActions,
) {
    let job = |key: &str, value: &str, color: Color32| labeled(t, font, key, value, color);
    match editing {
        Some(GoalEdit {
            text,
            focus,
            endless,
            ..
        }) => {
            if !headed {
                caption(ui, "goal", t.accent);
            }
            let id = Id::unique("goal-edit");
            let enter = enter_pressed(ui, id);
            let edit = crate::text_menu::add(
                ui,
                sending_edit(text, id)
                    .font(egui::TextStyle::Small)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(6, 4))
                    .hint_text("Goal"),
            );
            if std::mem::take(focus) {
                edit.request_focus();
            }
            let esc = left_with(ui, &edit, Key::Escape);
            ui.add_space(2.0);
            // (In the narrowest box they don't all fit.)
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().button_padding = vec2(8.0, 1.0);
                ui.spacing_mut().item_spacing.x = 6.0;
                let set = ui.button(RichText::new(if info.new { "Start" } else { "Set" }).small().color(t.accent)).clicked();
                if set || enter {
                    act.goal = Some((text.trim().to_string(), *endless));
                    act.edit_end = true;
                }
                if ui.button(RichText::new("Cancel").small()).clicked() || esc {
                    act.edit_end = true;
                }
                if !info.goal.is_empty() && ui.button(RichText::new("Clear").small()).clicked() {
                    act.goal = Some((String::new(), false));
                    act.edit_end = true;
                }
                ui.checkbox(endless, RichText::new("Endless").small())
                    .on_hover_text("Disables GOAL justify and finish: the model continues until you pause or clear the goal.");
            });
        }
        None => {
            let label = if info.goal.trim().is_empty() {
                egui::Label::new(job("goal  ", "none", t.ink3))
            } else {
                egui::Label::new(job(
                    match (info.goal_endless, headed) {
                        (true, true) => "endless  ",
                        (true, false) => "endless goal  ",
                        (false, true) => "",
                        (false, false) => "goal  ",
                    },
                    info.goal.trim(),
                    t.ink2,
                ))
                .wrap()
            };
            let resp = ScrollArea::vertical()
                .id_salt("session-goal")
                .max_height(110.0)
                .show(ui, |ui| ui.add(label.sense(Sense::click())))
                .inner;
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            if resp.on_hover_text("Edit goal").clicked() {
                act.edit_start = true;
            }
            if !info.new && !info.goal.trim().is_empty() {
                goal_pause_row(ui, t, info.goal_paused, act);
            }
        }
    }
}

const ADVISOR_PURPLE: Color32 = Color32::from_rgb(171, 124, 240);

/// A subagent's row. Advisor (no number shown) uses purple.
fn agent_row(ui: &mut Ui, t: &Theme, font: &FontId, n: Option<u64>, name: &str, state: AgentState) -> bool {
    let label = if n.is_some() { "agent" } else { "Advisor" };
    let accent = if n.is_some() { t.accent } else { ADVISOR_PURPLE };
    let (r, resp) = row_rect(ui);
    let lit = resp.hovered();
    let p = ui.painter();
    let g = p.text(
        egui::pos2(r.left(), r.center().y),
        Align2::LEFT_CENTER,
        label,
        font.clone(),
        accent,
    );
    let mut x = g.right() + 8.0;
    let prompt = matches!(state, AgentState::Tasks | AgentState::Working { tasks: true });
    let dot = egui::pos2(x + if prompt { 4.5 } else { 3.0 }, r.center().y);
    match state {
        AgentState::Idle | AgentState::Stopped => {}
        AgentState::Working { tasks: false } => { p.circle_filled(dot, 3.0, accent); },
        AgentState::Working { tasks: true } => paint_prompt(p, dot, accent),
        AgentState::Tasks => paint_prompt(p, dot, t.ink2),
        AgentState::Pausing => {
            egui::Spinner::new()
                .size(9.0)
                .color(t.ink3)
                .paint_at(ui, Rect::from_center_size(dot, vec2(9.0, 9.0)));
        }
        AgentState::Paused => state_dot(p, t, dot, true),
    }
    if !matches!(state, AgentState::Idle | AgentState::Stopped) {
        x += if prompt { 16.0 } else { 12.0 };
    }
    let title = n.map_or_else(String::new, |n| format!("{n}, {name}"));
    let label = clip_width(ui, &title, font, r.right() - x);
    ui.painter().text(
        egui::pos2(x, r.center().y),
        Align2::LEFT_CENTER,
        label,
        font.clone(),
        if lit { t.ink } else { t.ink2 },
    );
    let state = match state {
        AgentState::Idle => "idle",
        AgentState::Working { .. } => "working",
        AgentState::Tasks => "tasks running",
        AgentState::Pausing => "pausing",
        AgentState::Paused => "paused",
        AgentState::Stopped => "stopped",
    };
    let tip = n.map_or_else(|| format!("Advisor ({state})"), |n| format!("Agent {n}: {name} ({state})"));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tip)
        .clicked()
}

/// The progress meters, under the goal: the label on the left, the value
/// on the right (a red "!" before it when the last run failed), and a thin
/// bar under x/y and N% values. Hover one for its note, error and command;
/// right-click to remove it.
pub(crate) fn meter_rows(ui: &mut Ui, t: &Theme, meters: &[store::Meter], act: &mut BoxActions) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    for m in meters {
        let bar = m.value.as_ref().and_then(|v| v.fraction);
        let (r, resp) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                if bar.is_some() { 22.0 } else { 18.0 },
            ),
            Sense::click(),
        );
        let y = r.top() + 9.0;
        let (value, color) = match &m.value {
            Some(v) => (v.value.as_str(), t.ink),
            None if m.error.is_empty() => ("…", t.ink3),
            None => ("–", t.ink3),
        };
        let p = ui.painter();
        let mut right = p
            .text(
                egui::pos2(r.right(), y),
                Align2::RIGHT_CENTER,
                value,
                font.clone(),
                color,
            )
            .left();
        if !m.error.is_empty() {
            right = p
                .text(
                    egui::pos2(right - 5.0, y),
                    Align2::RIGHT_CENTER,
                    "!",
                    font.clone(),
                    t.error,
                )
                .left();
        }
        let label = clip_width(ui, &m.label, &font, (right - 10.0 - r.left()).max(0.0));
        p.text(
            egui::pos2(r.left(), y),
            Align2::LEFT_CENTER,
            label,
            font.clone(),
            t.ink2,
        );
        if let Some(f) = bar {
            let track =
                Rect::from_min_size(egui::pos2(r.left(), r.bottom() - 4.0), vec2(r.width(), 2.0));
            p.rect_filled(track, 1.0, t.line);
            p.rect_filled(
                Rect::from_min_size(track.min, vec2(track.width() * f as f32, 2.0)),
                1.0,
                t.accent,
            );
        }
        let mut tip = m.label.clone();
        if let Some(note) = m
            .value
            .as_ref()
            .map(|v| v.note.as_str())
            .filter(|n| !n.is_empty())
        {
            tip += &format!("\n{note}");
        }
        if !m.error.is_empty() {
            tip += &format!("\n\nLast run failed: {}", m.error);
        }
        let last = if m.ran_at == 0 {
            "first run under way".to_string()
        } else {
            format!("last run {}", ago(m.ran_at))
        };
        tip += &format!(
            "\n\n$ {}\nEvery {}; {last}\nRight-click to remove it",
            m.command,
            agent::every(m.every_min)
        );
        resp.on_hover_text(tip).context_menu(|ui| {
            if ui.button("Remove meter").clicked() {
                act.remove_meter = Some(m.id);
                ui.close();
            }
        });
    }
}

/// The header row of the notes and tasks boxes.
const SIDE_HEAD: f32 = 20.0;
/// The most output lines a task shows when opened in the tasks box.
const TASK_TAIL: usize = 400;

/// Opens the Tasks box under the session box.
pub(crate) fn open_tasks(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(Id::unique(("side-open", "tasks")), true));
}

/// Whether the drop-down box `name` ("notes", "tasks") is open.
fn side_open(ui: &Ui, name: &str) -> bool {
    is_open(ui, Id::unique(("side-open", name)), false)
}

/// A drop-down box's header (`widgets::drop_head`); with nothing in it, it
/// stays closed.
fn side_head(
    ui: &mut Ui,
    t: &Theme,
    name: &str,
    title: &str,
    count: &str,
    right: (&str, Color32),
    enabled: bool,
) -> (bool, egui::Response) {
    crate::widgets::drop_head(
        ui,
        t,
        Id::unique(("side-open", name)),
        SIDE_HEAD,
        title,
        count,
        right,
        enabled,
    )
}

/// The rows of a list with `heights` that `viewport` sees (and a little
/// more): the first row, the end, and where the first starts.
fn visible_rows(heights: &[f32], gap: f32, viewport: Rect) -> Option<(usize, usize, f32)> {
    let near = viewport.expand(80.0);
    let mut y = 0.0;
    let (mut first, mut end) = (None, 0);
    for (i, h) in heights.iter().enumerate() {
        if y + *h >= near.min.y && y <= near.max.y {
            first.get_or_insert(i);
            end = i + 1;
        }
        y += *h + gap;
    }
    let first = first?;
    let y = heights[..first].iter().sum::<f32>() + gap * first as f32;
    Some((first, end, y))
}

/// "640 B", "5.9 KB": the size of the notes.
fn note_size(tokens: u64) -> String {
    format!("{} tokens", crate::rolling::fmt_tokens(tokens))
}

// Row heights of the Notes and Tasks boxes as last laid out, by row
// content and width: their rows vary in height, and only the ones in view
// are laid out.
thread_local! {
    static ROW_HEIGHTS: std::cell::RefCell<std::collections::HashMap<u64, f32>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn row_height(key: u64) -> Option<f32> {
    ROW_HEIGHTS.with(|c| c.borrow().get(&key).copied())
}

fn set_row_height(key: u64, h: f32) {
    ROW_HEIGHTS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= 20_000 {
            c.clear();
        }
        c.insert(key, h);
    });
}

/// The rows of `notes` as the notes box shows them: (number, text, color,
/// rewrite error).
fn note_rows<'a>(notes: &'a [store::Note], own: bool, t: &Theme) -> Vec<(u64, std::borrow::Cow<'a, str>, Color32, Option<&'a str>)> {
    use std::borrow::Cow;
    notes
        .iter()
        .map(|n| {
            let state = rewrites::note_state(n, own);
            match &state {
                None => (n.id, Cow::Borrowed(n.text.trim()), t.ink2, None),
                Some(rewrites::State::Done(s)) => {
                    let s: &'a str = s;
                    (n.id, Cow::Borrowed(s.trim()), t.ink2, None)
                }
                Some(rewrites::State::Streaming(s)) if !s.trim().is_empty() => {
                    (n.id, Cow::Owned(s.trim().to_string()), t.ink2, None)
                }
                Some(rewrites::State::Failed(e)) => {
                    let e: &'a str = e;
                    (n.id, Cow::Borrowed(n.text.trim()), t.ink2, Some(e))
                }
                Some(_) => (n.id, Cow::Borrowed("Rewriting…"), t.ink3, None),
            }
        })
        .collect()
}

/// The model's notes (NOTE action=new), in a drop-down box. Its size turns red
/// once the model is told to tidy them up, or they are over their limit
/// (it was lowered). With Rewrite notes, the notes of the user's `own`
/// session show rewritten (the size stays the model's notes').
pub(crate) fn notes_box(ui: &mut Ui, t: &Theme, w: f32, info: &SessionInfo, max_h: f32) {
    let (count, tokens) = (info.notes.count, info.notes.tokens);
    let limit = agent::notes_limit();
    let over_limit = tokens > limit;
    let over = over_limit || (tokens > agent::notes_alert_tokens() && agent::notes_alert_on());
    panel_box(ui, t, w, 6, 3.0, |ui| {
        let shown = if count == 0 {
            "none".to_string()
        } else {
            count.to_string()
        };
        let size = if count == 0 {
            String::new()
        } else {
            note_size(tokens)
        };
        let (open, resp) = side_head(
            ui,
            t,
            "notes",
            "Notes",
            &shown,
            (&size, if over { t.error } else { t.ink3 }),
            count > 0,
        );
        let tip = if count == 0 {
            "No session notes".to_string()
        } else if over_limit {
            format!(
                "About {} of notes, over the limit of {}: the model must shorten or delete notes before adding any",
                note_size(tokens),
                note_size(limit)
            )
        } else if over {
            format!(
                "About {} of notes; limit {}",
                note_size(tokens),
                note_size(limit)
            )
        } else {
            format!(
                "Session notes, included in every request; limit {}",
                note_size(limit)
            )
        };
        resp.on_hover_text(tip);
        if !open {
            return;
        }
        ui.add_space(2.0);
        let notes = info.notes.load();
        notes_list(ui, t, &notes, info.parent.is_none(), max_h);
        ui.add_space(2.0);
    });
}

/// The notes in a scrollable list; only the rows in view are laid out (their
/// heights are kept as they are measured, with an estimate until then).
pub(crate) fn notes_list(ui: &mut Ui, t: &Theme, notes: &[store::Note], own: bool, max_h: f32) {
    const GAP: f32 = 6.0;
    ScrollArea::vertical()
        .id_salt("side-notes")
        .max_height(max_h)
        .min_scrolled_height(max_h)
        .auto_shrink([false, true])
        .show_viewport(ui, |ui, viewport| {
            let font = egui::TextStyle::Small.resolve(ui.style());
            let line_h = ui.text_style_height(&egui::TextStyle::Small);
            let width = ui.available_width().max(1.0);
            let ppp = ui.ctx().pixels_per_point();
            let rows = note_rows(notes, own, t);
            let sample = ui.fonts_mut(|f| {
                f.layout_no_wrap("abcdefghijklmnopqrstuvwxyz".into(), font.clone(), t.ink2)
                    .size()
                    .x
            });
            let avg = (sample / 26.0).max(1.0);
            let keys: Vec<u64> = rows
                .iter()
                .map(|(id, text, _, failed)| {
                    crate::hash_of(&(
                        id,
                        text.as_ref(),
                        failed.is_some(),
                        width.to_bits(),
                        ppp.to_bits(),
                    ))
                })
                .collect();
            let heights: Vec<f32> = rows
                .iter()
                .zip(&keys)
                .map(|((id, text, _, _), key)| {
                    row_height(*key).unwrap_or_else(|| {
                        let chars = text.chars().count() + id.to_string().len() + 2;
                        let lines = (chars as f32 * avg / width).ceil().max(1.0);
                        lines * line_h
                    })
                })
                .collect();
            let total: f32 = heights.iter().sum::<f32>() + GAP * rows.len().saturating_sub(1) as f32;
            ui.set_height(total);
            let rect = ui.max_rect();
            let (left, right) = (rect.left(), rect.right());
            let Some((first, end, mut y)) = visible_rows(&heights, GAP, viewport) else { return };
            let top = rect.top();
            let ink = |color| egui::TextFormat {
                font_id: font.clone(),
                color,
                ..Default::default()
            };
            for i in first..end {
                let (id, text, color, failed) = &rows[i];
                let (id, text, color, failed) = (*id, text.as_ref(), *color, *failed);
                let h = heights[i];
                let rect = Rect::from_min_max(
                    egui::pos2(left, top + y),
                    egui::pos2(right, top + y + h.max(400.0)),
                );
                let mut row_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .id_salt(("side-note", id)),
                );
                row_ui.set_width(width);
                let mut job = egui::text::LayoutJob::default();
                job.append(&format!("{id}  "), 0.0, ink(t.accent));
                job.append(text, 0.0, ink(color));
                let r = row_ui.add(egui::Label::new(job).wrap());
                let actual = r.rect.height();
                if let Some(e) = failed {
                    r.on_hover_text(format!("Rewrite failed: {e}"));
                }
                if (actual - h).abs() > 0.5 {
                    set_row_height(keys[i], actual);
                    ui.ctx().request_repaint();
                }
                y += actual + GAP;
            }
        });
}

/// The session's background tasks in a drop-down box: running ones first
/// (newest first), then finished ones, greyed out. A click on a task shows
/// its command and output.
fn tasks_box(
    ui: &mut Ui,
    t: &Theme,
    w: f32,
    conv: &str,
    tasks: &tasks::Tasks,
    summary: tasks::Summary,
    max_h: f32,
) {
    let (total, running) = (summary.total, summary.running);
    panel_box(ui, t, w, 6, 3.0, |ui| {
        let count = if total == 0 {
            "none".to_string()
        } else {
            total.to_string()
        };
        let right = if running > 0 {
            format!("{running} running")
        } else {
            String::new()
        };
        let (open, resp) = side_head(
            ui,
            t,
            "tasks",
            "Tasks",
            &count,
            (&right, t.accent),
            total > 0,
        );
        resp.on_hover_text(if total == 0 {
            "No background tasks"
        } else {
            "Background tasks, commands and output"
        });
        if !open {
            return;
        }
        if running > 0 {
            // Running times and output keep moving.
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        ui.add_space(2.0);
        let list = tasks.infos();
        tasks_list(ui, t, conv, tasks, &list, max_h);
        ui.add_space(2.0);
    });
}

/// The tasks in a scrollable list; only the rows in view are laid out. Closed
/// rows are 20 points tall, open ones vary with their command and output.
pub(crate) fn tasks_list(
    ui: &mut Ui,
    t: &Theme,
    conv: &str,
    tasks: &tasks::Tasks,
    list: &[tasks::TaskInfo],
    max_h: f32,
) {
    const GAP: f32 = 2.0;
    const ROW: f32 = 20.0;
    ScrollArea::vertical()
        .id_salt("side-tasks")
        .max_height(max_h)
        .min_scrolled_height(max_h)
        .auto_shrink([false, true])
        .show_viewport(ui, |ui, viewport| {
            ui.spacing_mut().item_spacing.y = GAP;
            let width = ui.available_width().max(1.0);
            let ppp = ui.ctx().pixels_per_point();
            let rows: Vec<(bool, u64)> = list
                .iter()
                .map(|i| {
                    let open = is_open(ui, Id::unique(("side-task", conv, i.id)), false);
                    let key = crate::hash_of(&(
                        conv,
                        i.id,
                        width.to_bits(),
                        ppp.to_bits(),
                        &i.status,
                        i.ended.is_some(),
                        i.removed,
                        i.exit,
                        &i.command,
                        &i.summary,
                    ));
                    (open, key)
                })
                .collect();
            let heights: Vec<f32> = rows
                .iter()
                .map(|(open, key)| row_height(*key).unwrap_or(if *open { 320.0 } else { ROW }))
                .collect();
            let total: f32 = heights.iter().sum::<f32>() + GAP * list.len().saturating_sub(1) as f32;
            ui.set_height(total);
            let rect = ui.max_rect();
            let (left, right) = (rect.left(), rect.right());
            let Some((first, end, mut y)) = visible_rows(&heights, GAP, viewport) else { return };
            let top = rect.top();
            for i in first..end {
                let item = &list[i];
                let (open, key) = rows[i];
                let h = heights[i];
                let min_h = if open { 600.0 } else { ROW };
                let rect = Rect::from_min_max(
                    egui::pos2(left, top + y),
                    egui::pos2(right, top + y + h.max(min_h)),
                );
                let mut row_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .id_salt(("side-task-row", conv, item.id)),
                );
                row_ui.set_width(width);
                task_row(&mut row_ui, t, conv, tasks, item);
                let actual = row_ui.min_rect().height();
                if (actual - h).abs() > 0.5 {
                    set_row_height(key, actual);
                    ui.ctx().request_repaint();
                }
                y += actual.max(ROW) + GAP;
            }
        });
}

/// A task in the tasks box; open, its command and output under it.
fn task_row(ui: &mut Ui, t: &Theme, conv: &str, tasks: &tasks::Tasks, i: &tasks::TaskInfo) {
    let id = Id::unique(("side-task", conv, i.id));
    let mut open = is_open(ui, id, false);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
    let done = i.ended.is_some();
    let failed = i.exit.is_some_and(|c| c != 0) && !i.removed && !i.stopped_by_user();
    // Its stop button, at the right end while it runs.
    let stop = (!done && !i.stopping).then(|| {
        let r = Rect::from_min_max(egui::pos2(r.right() - 20.0, r.top()), r.max);
        ui.interact(r, id.with("stop"), Sense::click())
    });
    let stopped = stop.as_ref().is_some_and(|s| s.clicked());
    if stopped {
        tasks.user_stop(i.id);
    }
    let status = if i.stopping {
        "stopping"
    } else if i.stopped_by_user() {
        "stopped by you"
    } else {
        &i.status
    };
    let removed = i.removed && !i.stopped_by_user();
    let lit = resp.hovered() || stop.as_ref().is_some_and(|s| s.hovered());
    if resp.clicked() && !stopped {
        open = !open;
        set_open(ui, id, open);
    }
    let p = ui.painter();
    if lit {
        p.rect_filled(r, 0.0, t.panel2);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let y = r.center().y;
    let dot = egui::pos2(r.left() + 6.0, y);
    match (done, failed) {
        (false, _) => {
            p.circle_filled(dot, 3.0, if i.stopping { t.ink4 } else { t.accent });
        }
        (true, true) => {
            let c = mix(t.panel, t.error, 0.8);
            p.line_segment(
                [dot + vec2(-3.0, -3.0), dot + vec2(3.0, 3.0)],
                Stroke::new(1.4, c),
            );
            p.line_segment(
                [dot + vec2(-3.0, 3.0), dot + vec2(3.0, -3.0)],
                Stroke::new(1.4, c),
            );
        }
        (true, false) => {
            p.circle_stroke(dot, 3.0, Stroke::new(1.2, t.ink4));
        }
    };
    let small = egui::TextStyle::Small.resolve(ui.style());
    let mut right = r.right() - 4.0;
    if let Some(s) = stop {
        let square = Rect::from_center_size(egui::pos2(r.right() - 9.0, y), vec2(8.0, 8.0));
        p.rect_filled(square, 1.0, if s.hovered() { t.ink } else if lit { t.ink3 } else { t.ink4 });
        s.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Stop this task");
        right = r.right() - 20.0;
    }
    let time = crate::widgets::ink_centered(
        p,
        egui::pos2(right, y),
        egui::Align::Max,
        if i.stopping { "Stopping".into() } else { tasks::fmt_duration(i.elapsed) },
        small.clone(),
        if done { t.ink4 } else { t.ink3 },
    );
    let label = if i.summary.is_empty() {
        i.command
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
    } else {
        &i.summary
    };
    let x = r.left() + 16.0;
    let text = clip_width(
        ui,
        &format!("{}, {label}", i.id),
        &small,
        time.left() - 8.0 - x,
    );
    crate::widgets::ink_centered(
        p,
        egui::pos2(x, y),
        egui::Align::Min,
        text,
        small,
        if done {
            t.ink3
        } else if lit {
            t.ink
        } else {
            t.ink2
        },
    );
    let state = if removed { format!("{status}; removed") } else { status.to_string() };
    resp.on_hover_text(format!("Task {}: {state}\n{label}", i.id));
    if !open {
        return;
    }
    ui.horizontal_top(|ui| {
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let code = markdown::code_font(11.5);
            let ink = if done { t.ink3 } else { t.ink2 };
            let state = if removed { format!("{status}, removed by the model") } else { status.to_string() };
            ui.label(
                RichText::new(state)
                    .small()
                    .color(if failed { t.error } else { t.ink3 }),
            );
            inset(ui, t, t.bg, 6, |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("$ {}", i.command.trim_end()))
                            .font(code.clone())
                            .color(ink),
                    )
                    .wrap(),
                )
            });
            let (lines, total) = tasks.output(i.id, TASK_TAIL).unwrap_or_default();
            if lines.is_empty() {
                caption(ui, "no output", t.ink3);
            } else {
                inset(ui, t, t.bg, 6, |ui| {
                    ScrollArea::vertical()
                        .id_salt(("task-output", conv, i.id))
                        .max_height(220.0)
                        .min_scrolled_height(220.0)
                        .stick_to_bottom(true)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(lines.join("\n"))
                                        .font(code.clone())
                                        .color(ink),
                                )
                                .wrap(),
                            );
                        });
                });
                if total > lines.len() {
                    caption(
                        ui,
                        &format!("Last {} of {total} lines", lines.len()),
                        t.ink3,
                    );
                }
            }
        });
    });
    ui.add_space(4.0);
}
