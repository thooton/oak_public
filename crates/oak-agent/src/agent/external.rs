//! The worker-side lease for a CLI-owned turn, and the headless tool profile.

use super::*;
use crate::external_worker::{Run, Status};

const HEADLESS_DISABLED: &[&str] = &[
    "ASK",
    "LOAD",
    "UNLOAD",
    "HEARTBEAT",
    "HEARTBEAT_START",
    "HEARTBEAT_STOP",
    "TIME",
    "TIMER_START",
    "SCHEDULE_ADD",
    "SCHEDULE_REMOVE",
    "TIME_SET",
    "TIME_CHANGE",
    "TIME_STOP",
    "TIME_RUN",
    "TIME_LIST",
    "PROGRESS",
    "PROGRESS_SET",
    "PROGRESS_REMOVE",
    "AGENT",
    "AGENT_NEW",
    "AGENT_SEND",
    "AGENT_SET",
    "AGENT_PAUSE",
    "AGENT_RESUME",
    "AGENT_STOP",
    "AGENT_DELETE",
    "AGENT_LIST",
    "AGENT_WAIT",
    "MONITOR",
    "WINDOW",
    "BROWSER",
    "SWARM",
    "ADVISOR",
    "GOAL",
    "REQUEST_ASK",
    "CD",
    // Antigravity's own, which its Gemini models get in place of Oak's.
    "schedule",
    "send_message",
    "invoke_subagent",
    "define_subagent",
    "manage_subagents",
    "run_workflow",
    "swarm",
];

/// How long a Gemini model's command (Antigravity's `run_command`) runs in
/// the foreground of an External conversation. Its prompt tells it to end its
/// turn and be woken when a background command exits, but the end of an
/// External turn kills those: the command is waited for instead.
pub(super) const COMMAND_WAIT: Duration = Duration::from_secs(600);

pub fn external_policy(mut policy: tools::Policy) -> tools::Policy {
    for name in HEADLESS_DISABLED {
        policy.set(name, false);
    }
    policy
}

fn file_and_shell(name: &str) -> bool {
    matches!(
        name,
        "READ"
            | "WRITE"
            | "EDIT"
            | "EXECUTE"
            | "SEARCH"
            | "FETCH"
            | "DISPLAY"
            | "FIND"
            | "NOTE"
            | "NOTE_NEW"
            | "NOTE_UPDATE"
            | "NOTE_EDIT"
            | "NOTE_APPEND"
            | "NOTE_DELETE"
            | "NOTE_LIST"
            | "TASK"
            | "TASK_NEW"
            | "TASK_GET_NEW_OUTPUT"
            | "TASK_WAIT"
            | "TASK_LIST"
            | "TASK_DELETE"
            | "TASK_STOP"
            | "TASK_CONTINUE"
            | "manage_task"
            | "update_steps"
    )
}

#[oak_macros::by_module]
impl Session {
    pub fn start_external_turn(
        &self,
        run: Arc<Run>,
        name: String,
        prompt: String,
        effort: Option<String>,
    ) -> Result<String, String> {
        let mut c = self.conv.lock().unwrap();
        let mut l = self.live.lock().unwrap();
        if l.external.is_some()
            || l.busy
            || l.revert.is_some()
            || !l.queued.is_empty()
            || !l.commands.is_empty()
        {
            return Err("That External session is already working or has queued input.".into());
        }
        let meta = c
            .external
            .as_mut()
            .expect("only External sessions are leased");
        meta.turns += 1;
        meta.last = Status::Running;
        meta.elapsed = 0;
        meta.last_tool.clear();
        c.title = name;
        c.titled = true;
        c.paused = false;
        c.pause_queued = false;
        c.limit_wait = None;
        c.last_message_at = api::now_ms();
        self.paused.store(false, Ordering::SeqCst);
        self.resume.store(false, Ordering::SeqCst);
        self.interrupt.store(false, Ordering::SeqCst);
        l.busy = true;
        l.error = None;
        l.ultra = false;
        l.closing = false;
        l.pause_queued = false;
        l.commands.extend(effort.filter(|e| *e != c.effort).map(Command::Effort));
        l.external = Some(run);
        l.external_prompt = Some(prompt);
        c.save();
        let id = c.id.clone();
        drop(l);
        drop(c);
        self.wake();
        Ok(id)
    }

    /// A UI interrupt applies to the current lease only, never its successor.
    pub(super) fn interrupt_external(&self) -> bool {
        let run = self.live.lock().unwrap().external.clone();
        if let Some(run) = run {
            run.cancel(Status::Cancelled);
            self.wake();
            true
        } else {
            false
        }
    }

    pub fn wake_external(&self) {
        self.wake();
    }
}

#[oak_macros::by_module]
impl Worker {
    pub(super) fn external_cancelled(&self) -> bool {
        self.live
            .lock()
            .unwrap()
            .external
            .as_ref()
            .is_some_and(|r| r.cancelled())
    }

    /// `turn` is scoped: its foreground tool threads have stopped before it
    /// returns. Then kill any of its background commands before publishing.
    pub(super) fn run_external(&self) -> bool {
        let (run, prompt) = {
            let mut l = self.live.lock().unwrap();
            let Some(prompt) = l.external_prompt.take() else {
                return false;
            };
            (l.external.as_ref().unwrap().clone(), prompt)
        };
        let started = !run.cancelled();
        if started {
            self.turn_starts();
            let queued = Queued {
                id: 0,
                text: prompt,
                images: vec![],
                held: false,
                steered: false,
                later: false,
                due: false,
            };
            self.push("user", queued.content());
            self.turn();
        }
        self.finish_external(&run, started);
        true
    }

    fn finish_external(&self, run: &Run, started: bool) {
        self.tasks.kill_all();
        let mut c = self.conv.lock().unwrap();
        let mut l = self.live.lock().unwrap();
        let text = if started {
            run.latest_text()
        } else {
            String::new()
        };
        let error = l.error.clone().or_else(|| {
            (!run.cancelled() && text.trim().is_empty())
                .then(|| "Oak ended the turn without a final response.".into())
        });
        // No notification from a command killed above should start another turn.
        l.notes.clear();
        c.inbox.clear();
        c.limit_wait = None;
        if run.cancelled() {
            l.queued.clear();
            l.error = None;
        }
        l.external = None;
        l.busy = false;
        l.status.clear();
        l.mark_phase();
        run.finish(c.external.as_mut().unwrap(), text, error);
        c.save();
        drop(l);
        drop(c);
        self.ctx.request_repaint();
    }

    /// Also runs when the conversation was resumed manually from the app.
    pub(super) fn external_refuses(&self, name: &str) -> Option<String> {
        self.conv.lock().unwrap().external.as_ref()?;
        let run = self.live.lock().unwrap().external.clone();
        if let Some(run) = run {
            if run.cancelled() {
                return Some("Not run: this External turn was cancelled.".into());
            }
            run.tool(name);
        }
        (!file_and_shell(name)).then(|| format!("{name} is not available in External conversations. Use the non-interactive file, shell and web tools."))
    }

    pub(super) fn retry_external_freebuff(&self, error: &str) -> bool {
        if !(error.starts_with("Network error:") || error.starts_with("Freebuff transient HTTP ")) {
            return false;
        }
        let leased = self.live.lock().unwrap().external.is_some();
        leased && self.conv.lock().unwrap().provider() == api::Provider::Freebuff
    }
}
