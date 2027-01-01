//! Running the model's tool calls: the read-only ones together, each as
//! soon as it has streamed in, and every other call (a write, a command,
//! the browser, window, MCP, ASK, CD, REPL and the rest) on its own, in the
//! order the calls were made; each by name, with EXECUTE, the task tools
//! and ASK here; files are tracked for changes on disk.

use super::*;
use crate::tools::Head;

#[oak_macros::by_module]
impl Worker {
    pub(super) fn alloc_task_id(&self) -> u64 {
        let mut c = self.conv.lock().unwrap();
        let id = c.next_task_id;
        c.next_task_id += 1;
        c.save();
        id
    }

    /// Registers a running command as a task that reports when it exits.
    fn adopt(&self, p: &Arc<Proc>, summary: &str) -> u64 {
        let id = self.alloc_task_id();
        self.adopt_with_id(id, p, summary)
    }

    /// Registers a running command under pre-allocated task `id`.
    fn adopt_with_id(&self, id: u64, p: &Arc<Proc>, summary: &str) -> u64 {
        self.tasks.add(id, p.clone(), summary);
        self.tell_exit(id, p, false);
        *self.newest_task.lock().unwrap() = Some(id);
        id
    }

    fn task_list(&self) -> String {
        let log = if tools::LEAN { "log\t" } else { "" };
        format!("id\ttime\tstatus\t{log}command\n{}", self.tasks.list())
    }

    /// Stops task `id` (SIGINT, then SIGKILL after 2s) and removes it.
    fn stop_task(&self, id: u64) -> Result<String, String> {
        match self.tasks.remove(id) {
            None => Err(format!("No task {id}.")),
            Some(p) => {
                self.mark_reported(id);
                let how = p.stop();
                self.tasks.retire(id, &p);
                Ok(format!(
                    "Task {id} {how} after running {} in all, and was removed.",
                    tasks::fmt_took(p.elapsed())
                ))
            }
        }
    }

    /// The tasks left running when Oak last closed: the model is told when
    /// they end, as of its other tasks (at once of those that ended while
    /// Oak was closed).
    pub(super) fn watch_revived(&self) -> bool {
        let revived = self.tasks.take_revived();
        let any = !revived.is_empty();
        for (id, p) in revived {
            self.tell_exit(id, &p, false);
        }
        any
    }

    /// The TASK waits Oak closed on (`open_waits`) run again, first thing,
    /// for what was left of their timeouts: the session is busy with them
    /// as with any call, paused or not, and once they end the turn carries
    /// on (when resumed, if paused), as it would have without the restart.
    pub(super) fn carry_on_waits(&self) {
        let calls = std::mem::take(&mut *self.open_waits.lock().unwrap());
        if calls.is_empty() {
            return;
        }
        self.set(|l| l.busy = true);
        std::thread::scope(|s| Batch::new(self, s).finish(&calls, ""));
        self.resume.store(true, Ordering::SeqCst);
    }

    /// When task `id` exits, the model is told (unless it already knows): at
    /// once, waking it, or with its next request when the user stopped the
    /// task (`Conversation::quiet`). `watched`: a monitor tells of any other
    /// end.
    fn tell_exit(&self, id: u64, p: &Arc<Proc>, watched: bool) {
        let (tasks, proc): (Weak<Tasks>, Weak<Proc>) =
            (Arc::downgrade(&self.tasks), Arc::downgrade(p));
        let (live, wake, ctx) = (self.live.clone(), self.wake.clone(), self.ctx.clone());
        let conv = Arc::downgrade(&self.conv);
        let external = self.conv.lock().unwrap().external.is_some();
        let lease = live.lock().unwrap().external.as_ref().map(Arc::downgrade);
        p.on_exit(Box::new(move || {
            let (Some(tasks), Some(p)) = (tasks.upgrade(), proc.upgrade()) else { return };
            if tasks.get(id).is_none() {
                return; // deleted: the model already knows
            }
            let by_user = p.stopped_by_user();
            if watched && !by_user {
                return;
            }
            let cmd: String = p.command.head(60);
            let note = if tools::LEAN {
                const EXIT_NOTE_MAX: usize = 16_000;
                let (tail, skipped) = p.peek_unread_tail(EXIT_NOTE_MAX);
                let head = format!(
                    "Task {id} (`{}`) {} after running {} in all. Log: {}",
                    cmd.replace('\n', " "),
                    p.status(),
                    tasks::fmt_took(p.elapsed()),
                    p.log_path().display()
                );
                let body = if tail.is_empty() {
                    "(no output)".to_string()
                } else if skipped > 0 {
                    format!(
                        "(... {skipped} earlier lines omitted; use READ on the log path for full output)\n{}",
                        tail.trim_end()
                    )
                } else {
                    tail.trim_end().to_string()
                };
                format!("{NOTE_TAG}{head}\n{body}</task-notification>")
            } else {
                format!(
                    "{NOTE_TAG}Task {id} (`{}`) {} after running {} in all. It has {} unread output lines; read them with TASK action=output.</task-notification>",
                    cmd.replace('\n', " "),
                    p.status(),
                    tasks::fmt_took(p.elapsed()),
                    p.unread()
                )
            };
            let Some(conv) = conv.upgrade() else { return };
            let mut c = conv.lock().unwrap();
            let mut l = live.lock().unwrap();
            let current = !external || lease.as_ref().and_then(Weak::upgrade).is_some_and(|lease| {
                l.external.as_ref().is_some_and(|r| Arc::ptr_eq(r, &lease)) && !lease.cancelled()
            });
            if !current || l.reported.contains(&id) {
                return; // the model already saw it exit
            }
            if by_user {
                c.quiet.push((id, note));
                drop(l);
                c.save();
                drop(c);
                ctx.request_repaint();
                return;
            }
            l.notes.push((id, note));
            drop(l);
            drop(c);
            let _ = wake.send(());
            ctx.request_repaint();
        }));
    }

    /// Where MONITOR's watches send their notifications: the session's
    /// notes, as a task's exit (false once the session is gone).
    fn monitor_deliver(&self) -> crate::monitor::Deliver {
        let (live, wake, ctx) = (Arc::downgrade(&self.live), self.wake.clone(), self.ctx.clone());
        Arc::new(move |text: String| {
            let Some(live) = live.upgrade() else { return false };
            live.lock().unwrap().notes.push((u64::MAX, format!("{NOTE_TAG}{text}</task-notification>")));
            ctx.request_repaint();
            wake.send(()).is_ok()
        })
    }

    /// MONITOR's actions (`crate::monitor`): a watch on a command of its
    /// own (a task the watch stops when it ends; its exit is the watch's
    /// to tell) or on a task the model started.
    fn monitor_tool(&self, name: &str, input: &Value, folder: &Path) -> Result<String, String> {
        let conv = self.tasks.conv().to_string();
        match name {
            "MONITOR_START" => {
                let minutes = crate::monitor::minutes(input)?;
                let summary = input["summary"].as_str().unwrap_or("");
                let filter = input["filter"].as_str().unwrap_or("").trim().to_string();
                let command = input["command"].as_str().filter(|c| !c.trim().is_empty());
                let (task, proc, own) = match (command, input["task"].as_u64()) {
                    (Some(_), Some(_)) => return Err("Give `command` or `task`, not both.".into()),
                    (None, None) => return Err("Give `command` (to run and watch) or `task` (the ID of a task to watch).".into()),
                    (None, Some(id)) => {
                        let p = self.task(id)?;
                        if p.exit().is_some() {
                            return Err(format!("Task {id} has exited already; TASK action=output reads its output."));
                        }
                        (id, p, false)
                    }
                    (Some(cmd), None) => {
                        crate::guard::check(cmd, folder)?;
                        let p = tasks::spawn(cmd, folder)?;
                        let id = self.alloc_task_id();
                        // Not `adopt`: the watch tells of its exit.
                        self.tasks.add(id, p.clone(), summary);
                        self.tell_exit(id, &p, true);
                        (id, p, true)
                    }
                };
                let what = crate::monitor::what(summary, &proc.command);
                let spec = crate::monitor::Spec { task, proc, own, what, filter, minutes };
                let id = crate::monitor::start(&conv, spec, self.monitor_deliver());
                let ends = match minutes {
                    Some(m) => format!("ends in {m} minute{}", if m == 1 { "" } else { "s" }),
                    None => "runs until stopped".into(),
                };
                let on = if own { format!("its command runs as task {task}") } else { format!("watching task {task}") };
                Ok(format!("Started monitor {id} ({on}); it {ends}. New lines come to you as notifications."))
            }
            "MONITOR_STOP" => crate::monitor::stop(&conv, input["id"].as_u64().unwrap_or(0)),
            "MONITOR_LIST" => Ok(crate::monitor::list(&conv)),
            _ => Err(format!("Unknown tool {name}")),
        }
    }

    /// Records that the model has seen task `id` finish (or be removed), and
    /// drops any notification about it that hasn't been sent yet.
    pub(super) fn mark_reported(&self, id: u64) {
        let mut l = self.live.lock().unwrap();
        l.reported.insert(id);
        l.notes.retain(|(n, _)| *n != id);
        drop(l);
        self.told_of(id);
        self.conv.lock().unwrap().quiet.retain(|(n, _)| *n != id);
    }

    /// The model knows that task `id` ended, so EXECUTE without an `id` no
    /// longer means it (`running_task`).
    pub(super) fn told_of(&self, id: u64) {
        let mut waited_for = self.checked_in.lock().unwrap();
        if *waited_for == Some(id) {
            *waited_for = None;
        }
    }

    /// Task `id` as `TASK_GET_NEW_OUTPUT` and `TASK_WAIT` see it, or why
    /// there is none.
    fn task(&self, id: u64) -> Result<Arc<Proc>, String> {
        self.tasks.get(id).ok_or(format!("No task {id}."))
    }

    /// The task a TASK wait or output is about: its `id`, or without one
    /// the task started last in the same reply (never an older one).
    fn task_id(&self, input: &Value) -> Result<u64, String> {
        match input["id"].as_u64() {
            Some(id) => Ok(id),
            None if input.get("id").is_some() => Err(format!("No task {}.", input["id"])),
            None => self.newest_task.lock().unwrap().ok_or(
                "No task was started before this call in the same reply, so give the task's `id` (TASK action=list shows them).".into(),
            ),
        }
    }

    /// The command EXECUTE's `continue` or `stop` (`stop`) means: its `id`,
    /// or without one the only command running. One that was being waited for
    /// and has ended without the model knowing is still the one meant, not
    /// another that happens to be running: a server mustn't be stopped in its
    /// place.
    fn running_task(&self, input: &Value, stop: bool) -> Result<u64, String> {
        if input.get("id").is_some() {
            return self.task_id(input);
        }
        let waited_for = *self.checked_in.lock().unwrap();
        if let Some(id) = waited_for
            && self.task(id).is_ok_and(|p| p.exit().is_some())
        {
            *self.checked_in.lock().unwrap() = None;
            return if stop { Err(format!("Task {id} had already ended, so nothing was stopped.")) } else { Ok(id) };
        }
        match self.tasks.running_ids()[..] {
            [id] => Ok(id),
            [] => Err("No command is running. One that ended in the background is reported to you with its output.".into()),
            _ => Err(format!("Several commands are running, so give the `id` of the one you mean:\n{}", self.tasks.list())),
        }
    }

    /// READ on an image file, SCREENSHOT, or SEARCH for images: calls whose result is an image.
    fn image_tool(&self, name: &str, input: &Value) -> Option<(Result<Vec<Value>, String>, bool)> {
        let folder = self.conv.lock().unwrap().folder.clone();
        match name {
            "READ" => {
                let path = tools::resolve(&folder, input["path"].as_str()?);
                if crate::images::is_image_path(&path) {
                    Some((crate::images::read_for_model(&path), false))
                } else if oak_visuals::video::is_video_path(&path) {
                    let input = input.clone();
                    Some(self.abandonable("Read video", move || tools::media::read_video(&path, &input)))
                } else {
                    None
                }
            }
            "SCREENSHOT" => {
                let save = input["path"].as_str().map(|p| tools::resolve(&folder, p));
                let input = input.clone();
                Some(self.abandonable("Screenshot", move || crate::web::screenshot(&input, save)))
            }
            "SEARCH" if tools::wants_images(input) => {
                // The images' index and those seen in full live in the scratchpad.
                let dir = scratchpad(&mut self.conv.lock().unwrap()).join("images");
                let input = input.clone();
                Some(self.abandonable("The image search", move || tools::images(&input, &dir)))
            }
            _ => None,
        }
    }

    /// Runs `f` on its own thread; the user can interrupt the wait for it.
    /// The bool is true when they did.
    pub(super) fn abandonable<T: Send + 'static>(
        &self,
        what: &str,
        f: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> (Result<T, String>, bool) {
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(f()));
        loop {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(r) => return (r, false),
                Err(RecvTimeoutError::Timeout) if self.stopping() => {
                    return (
                        Err(format!("{what} abandoned: the user sent a message.")),
                        true,
                    );
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return (Err(format!("{what} failed.")), false);
                }
            }
        }
    }

    /// ASK: shows the questions. While a goal is active it returns at once
    /// and the model carries on: the questions wait with the conversation
    /// (`Conversation::pending_ask`) and the answers come as a message
    /// (`Session::answer_questions`). Otherwise it waits for the answers,
    /// or for the user to skip them, and messages written meanwhile stay
    /// queued until then. Either way it replaces questions of an earlier
    /// ASK still unanswered, and says so.
    fn ask_user(&self, input: &Value) -> (Result<String, String>, bool) {
        let ask = match Ask::new(input) {
            Ok(ask) => ask,
            Err(e) => return (Err(e), false),
        };
        let (goal, replaced) = {
            let mut c = self.conv.lock().unwrap();
            let goal = goal_active(&c);
            let replaced = std::mem::take(&mut c.pending_ask);
            if goal {
                c.pending_ask = json!({"questions": input["questions"]});
            }
            if goal || !replaced.is_null() {
                c.save();
            }
            (goal, Ask::new(&replaced).ok())
        };
        let replaced = replaced.map_or(String::new(), |r| {
            format!(
                "\n\nThis ASK replaced your earlier one, which the user hadn't answered (they no longer see it):\n{}If you still want those answered too, call ASK again with the full list of questions you want answered: each ASK replaces the one before.",
                r.listed()
            )
        });
        if goal {
            self.set(|l| {
                l.ask = Some(Ask {
                    background: true,
                    ..ask
                })
            });
            return (Ok(format!("{ASKED_DURING_GOAL}{replaced}")), false);
        }
        self.set(|l| {
            l.ask = Some(ask);
            l.status = "Waiting for your answer".into();
        });
        let _waiting = Running::new(&self.live, true);
        loop {
            if self.stopping() {
                self.set(|l| l.ask = None);
                return (Err("Not answered: the user sent a message.".into()), true);
            }
            {
                let mut l = self.live.lock().unwrap();
                if l.ask.as_ref().is_some_and(|a| a.sent) {
                    let answers = l.ask.take().unwrap().answers();
                    drop(l);
                    self.ctx.request_repaint();
                    return (Ok(format!("{answers}{replaced}")), false);
                }
                // Messages written meanwhile wait in the queue: only
                // answering or skipping ends the wait.
                if l.ask.as_ref().is_some_and(|a| a.skipped) {
                    l.ask = None;
                    let text = if l.ready_count() > 0 {
                        "The user skipped these questions without answering; they wrote a message instead (it follows)."
                    } else {
                        "The user skipped these questions without answering."
                    };
                    drop(l);
                    self.ctx.request_repaint();
                    return (Ok(format!("{text}{replaced}")), false);
                }
            }
            if !self.nap(Duration::from_millis(100)) {
                return (Err("Oak is closing.".into()), true);
            }
        }
    }

    /// Runs the tool calls of a reply (see `Batch`): read-only ones together,
    /// every other call in order. True when the user sent a message.
    #[cfg(test)]
    pub fn run_calls(&self, calls: &[Value], stop: &str) -> bool {
        std::thread::scope(|s| Batch::new(self, s).finish(calls, stop))
    }

    /// Puts a call's result in the transcript, or holds it while its reply
    /// is still streaming in (`Live::early`).
    fn deliver(&self, r: Value) {
        {
            let mut l = self.live.lock().unwrap();
            if let Some(held) = l.early.as_mut() {
                held.push(r);
                drop(l);
                self.ctx.request_repaint();
                return;
            }
        }
        self.push_result(r);
    }

    /// The reply is in the transcript: the results held for it go there too.
    fn release_early(&self) {
        let held = self.live.lock().unwrap().early.take();
        for r in held.into_iter().flatten() {
            self.push_result(r);
        }
    }

    /// The error result for a call that never ran, in the transcript.
    fn not_run(&self, call: &Value, why: &str) -> Value {
        self.push_result(result_block(call, json!(why), true))
    }

    /// Runs one call of a batch (`run_call`), counted as running and timed
    /// for the benchmark. An interrupt sets `stopped`.
    fn run_traced(&self, call: &Value, stop: &str, stopped: &AtomicBool) -> Value {
        let (id, name) = (
            call["id"].as_str().unwrap_or(""),
            call["name"].as_str().unwrap_or(""),
        );
        self.bench("tool_start", json!({"id": id, "name": name}));
        let t = Instant::now();
        let running = Running::new(&self.live, false);
        let (r, interrupted) = self.run_call(call, stop);
        drop(running);
        self.bench(
            "tool_end",
            json!({"id": id, "name": name, "ms": ms_since(t)}),
        );
        if interrupted {
            stopped.store(true, Ordering::SeqCst);
        }
        r
    }

    /// Puts a call's result in the transcript, and returns it.
    fn push_result(&self, r: Value) -> Value {
        self.push("user", vec![r.clone()]);
        r
    }

    /// Before a request: tells the model about files it had seen that
    /// changed on disk since, not by OAK, and puts a line in the transcript.
    pub fn report_changes(&self) {
        if !last_is(&self.conv.lock().unwrap(), "user") {
            return; // nothing to attach it to; it waits for the next one
        }
        let changes = self.files.lock().unwrap().check();
        if changes.is_empty() {
            return;
        }
        let mut c = self.conv.lock().unwrap();
        let folder = c.folder.clone();
        let names: Vec<String> = changes
            .iter()
            .map(|ch| {
                ch.path()
                    .strip_prefix(&folder)
                    .unwrap_or(ch.path())
                    .display()
                    .to_string()
            })
            .collect();
        let message = changes::message(&changes);
        add_mark(
            &mut c,
            MarkKind::FilesChanged,
            names.join(", "),
            message.clone(),
            api::now_ms(),
        );
        drop(c);
        self.push("user", vec![context_block(&message)]);
    }

    /// After `calls` ran: when any ran a command (EXECUTE, TASK new, or a
    /// Code Mode REPL script, which runs code and commands), takes in what
    /// changed on disk without reporting it, so a `sed` or a Python
    /// rewrite the model ran itself isn't told back to it as someone
    /// else's change. A background task's later writes still are.
    pub fn absorb_own_changes(&self, calls: &[Value]) {
        if calls.iter().any(runs_commands) {
            let t = Instant::now();
            self.files.lock().unwrap().refresh();
            self.bench("files_refresh", json!({"ms": ms_since(t)}));
        }
    }

    /// Remembers a file the model just read, wrote or edited, as it is now.
    pub(super) fn track(&self, name: &str, input: &Value) {
        if let ("READ" | "WRITE" | "EDIT", Some(p)) = (name, input["path"].as_str()) {
            let folder = self.conv.lock().unwrap().folder.clone();
            self.files
                .lock()
                .unwrap()
                .record(&tools::resolve(&folder, p));
        }
    }

    /// Why a chat (`Conversation::chat`) won't run tool `name` (as OAK
    /// runs it, or a family's name when its action is invalid): any tool
    /// not in `tools::CHAT_TOOLS`. Checked whatever the model was given, so
    /// no call reaches the user's files or runs anything on the machine.
    fn chat_refuses(&self, name: &str) -> Option<String> {
        let chat = self.conv.lock().unwrap().chat;
        let family_ok = if tools::LEAN { name == "WEB" } else { name == "NOTE" };
        (chat && !tools::chat_allows(name) && !family_ok).then(|| {
            let what = if tools::LEAN {
                "web search, fetch and ASK"
            } else {
                "web search, fetch, ASK and notes"
            };
            format!("{} isn't available in a chat: it has only {what}, no files, commands or other agents.", tools::call_name(name))
        })
    }

    /// Why a Code Mode conversation (`Conversation::code_mode`) won't run a
    /// call made directly, not from a REPL script (`repl::FROM_SCRIPT`).
    fn code_mode_refuses(&self, call: &Value) -> Option<String> {
        let code_mode = self.conv.lock().unwrap().code_mode;
        (code_mode && call.get(super::repl::FROM_SCRIPT).is_none()).then(|| {
            let name = call["name"].as_str().unwrap_or("");
            format!("In Code Mode your one tool is REPL: call {name} from a script there, as `await {name}({{...}})`.")
        })
    }

    /// The user's live tool policy, checked independently of what the model was sent.
    pub(super) fn tool_blocked(&self, name: &str) -> Option<String> {
        self.conv.lock().unwrap().tool_policy.refusal(name)
    }

    /// Runs one tool call and returns its tool_result block, and whether
    /// the user sent a message.
    pub(super) fn run_call(&self, call: &Value, stop: &str) -> (Value, bool) {
        // What a WRITE replaces, for its lines added and removed (`LINES_KEY`).
        let (name, input) = tools::canonical_cow(call["name"].as_str().unwrap_or(""), &call["input"]);
        let written = match (name.as_ref(), input["path"].as_str(), input["content"].as_str()) {
            ("WRITE", Some(path), Some(content)) => {
                let path = tools::resolve(&self.conv.lock().unwrap().folder, path);
                Some((tools::text_of(&path), content))
            }
            _ => None,
        };
        let (mut r, interrupted) = self.run_call_as(call, stop);
        if let Some((old, new)) = written
            && r["is_error"] != true
        {
            r[LINES_KEY] = json!(changes::counts(&old, new));
        }
        (r, interrupted)
    }

    fn run_call_as(&self, call: &Value, stop: &str) -> (Value, bool) {
        if self.conv.lock().unwrap().mini_swe {
            return self.mini_bash(call, stop);
        }
        // A family's call (`TASK` with an action) runs as its action's tool.
        let canon = tools::canonical(call["name"].as_str().unwrap_or(""), &call["input"]);
        let (name, input) = match &canon {
            Ok((n, i)) => (n.as_str(), i),
            Err(_) => (call["name"].as_str().unwrap_or(""), &call["input"]),
        };
        let (out, is_error, interrupted) = if stop == crate::oak::stop::MAX_TOKENS
            || stop == crate::oak::stop::CONTEXT
        {
            (
                format!(
                    "Not run: the reply hit {stop} before this call was complete. Retry with smaller input (e.g. split a large WRITE)."
                ),
                true,
                false,
            )
        } else if let Some(raw) = call.get("_oak_raw") {
            (json!({"INVALID_JSON": raw}).to_string(), true, false)
        } else if let Some(e) = self.chat_refuses(name) {
            // First: a chat runs nothing else, whatever the call is.
            (e, true, false)
        } else if let Some(e) = self.external_refuses(name).or_else(|| self.tool_blocked(name)) {
            if name == "BROWSER_ACT" {
                crate::browser::fast::cancel(call["id"].as_str().unwrap_or(""));
            } else if name == "WINDOW_ACT" {
                #[cfg(any(windows, target_os = "linux"))]
                crate::window_tool::cancel(call["id"].as_str().unwrap_or(""));
            } else if name == "TASK_WAIT"
                || name == "TASK_CONTINUE"
                || (tools::LEAN
                    && name == "EXECUTE"
                    && input["action"]
                        .as_str()
                        .is_some_and(|a| a.trim().eq_ignore_ascii_case("continue")))
            {
                self.end_wait(call["id"].as_str().unwrap_or(""));
            }
            return (result_block(call, json!(e), true), false);
        } else if call["input"].get(crate::antigravity::NATIVE_KEY).is_some() {
            // A call Gemini made with one of Antigravity's tools: run as agy
            // runs it (`agy`).
            return self.agy_call(call);
        } else if call["name"] == "REPL" {
            return self.repl_call(call, stop);
        } else if let Some(e) = self.code_mode_refuses(call) {
            // Code Mode runs the rest from a script only.
            (e, true, false)
        } else if name == "LOAD" {
            return self.load(call, input, stop);
        } else if name == "UNLOAD" {
            return self.unload(call, input);
        } else if let Some(e) = (!(call["input"].get(crate::freebuff_tools::KEY).is_some()
            && crate::freebuff_tools::shows_origin(&call["input"])))
            .then(|| self.unloaded(name))
            .flatten()
        {
            (e, true, false)
        } else if name.starts_with("mcp__") || crate::mcp::split(name).is_some() {
            return self.mcp_call(call, name, input);
        } else if call["name"] == "BROWSER" || name.starts_with("BROWSER_") {
            return self.browser_call(call, canon.as_ref().ok().map(|(n, i)| (n.as_str(), i)));
        } else if tools::WINDOW_TOOL
            && (call["name"] == "WINDOW" || name.starts_with("WINDOW_"))
        {
            return self.window_call(call, canon.as_ref().ok().map(|(n, i)| (n.as_str(), i)));
        } else if name == "REQUEST_ASK" {
            (REQUEST_ASK_GONE.to_string(), true, false)
        } else if name == crate::mix::TOOL {
            match self.mix_switch(input) {
                Ok(s) => (s, false, false),
                Err(e) => (e, true, false),
            }
        } else if let Err(e) = &canon {
            (format!("Invalid input: {e}"), true, false)
        } else if let Err(e) = tools::validate(name, input) {
            (format!("Invalid input: {e}"), true, false)
        } else if name == "DISPLAY" {
            // The files go with the result for the chat to show (never sent).
            let folder = self.conv.lock().unwrap().folder.clone();
            match tools::display(&folder, input) {
                Ok((text, shown)) => {
                    let mut r = result_block(call, json!(text), false);
                    r["_oak_display"] = json!(shown);
                    return (r, false);
                }
                Err(e) => (e, true, false),
            }
        } else if let Some((blocks, interrupted)) = self.image_tool(name, input) {
            // An image file or a screenshot: the result is the image itself.
            match blocks {
                Ok(b) => {
                    self.track(name, input);
                    return (result_block(call, json!(b), false), interrupted);
                }
                Err(e) => (e, true, interrupted),
            }
        } else {
            let (result, interrupted) =
                self.tool_for(call["id"].as_str().unwrap_or(""), name, input);
            match result {
                Ok(s) => (s, false, interrupted),
                Err(s) => (s, true, interrupted),
            }
        };
        if !is_error {
            self.track(name, input);
        }
        let out = if out.is_empty() {
            "(no output)".to_string()
        } else {
            out
        };
        // A command's output too long to send goes to the scratchpad, with a
        // preview: running it again might not give it back. (Other tools'
        // output can be asked for again, or comes in pages.)
        let out = if matches!(name, "EXECUTE" | "TASK_CONTINUE") && tools::too_large(&out) {
            let dir = scratchpad(&mut self.conv.lock().unwrap());
            tools::persist(&out, &dir)
        } else {
            out
        };
        (result_block(call, json!(out), is_error), interrupted)
    }

    /// Why a call of tool `name` can't run yet: its kit isn't loaded.
    pub fn unloaded(&self, name: &str) -> Option<String> {
        if name == advisor::SEND_TOOL {
            return (!advisor::loaded(&self.conv.lock().unwrap())).then(|| "Advisor isn't loaded in this session. Load it with LOAD name=ADVISOR when the user asks.".into());
        }
        // A protocol's tool (BLENDER, BLENDER_SCENE_INFO, or an older Oak's
        // mcp__blender__get_scene_info).
        if name.starts_with("mcp__")
            || crate::mcp::split(name).is_some()
            || crate::mcp::is_family(name)
        {
            let server = crate::mcp::resolve_tool(name)
                .map(|(c, _)| c)
                .or_else(|| crate::mcp::named(name).filter(|c| !c.native()));
            let Some(server) = server else {
                return Some(format!("No protocol has a tool {name}."));
            };
            let c = self.conv.lock().unwrap();
            if c.chat {
                return Some(format!("{} isn't available in a chat.", server.family));
            }
            return (!crate::mcp::loaded_in(&c.prefix.kits, &server)).then(|| {
                format!(
                    "{} needs its kit: call LOAD with name={} first.",
                    tools::call_name(name),
                    server.family
                )
            });
        }
        let c = self.conv.lock().unwrap();
        if c.chat || crate::local::basic_tools(&c.model) {
            return None;
        }
        let agent = c.parent.is_some();
        let kit = tools::kit_of(name, agent).filter(|k| tools::kits_for(agent).contains(k))?;
        (!tools::kit_loaded(&c.prefix.kits, kit) && !(c.skydive && kit == "WINDOW")).then(|| {
            format!(
                "{} needs the {kit} kit: call LOAD with name={kit} first.",
                tools::call_name(name)
            )
        })
    }

    /// LOAD: adds a kit to the session (its tools join the list, at once or
    /// at the next renewal: `crate::prefix`) and returns its instructions.
    /// With `input`, calls the loaded kit's tool through LOAD (where tools
    /// can't be added mid-conversation, until its tool is in the list).
    fn load(&self, call: &Value, input: &Value, stop: &str) -> (Value, bool) {
        let fail = |e: String| (result_block(call, json!(e), true), false);
        if input["name"].as_str().is_some_and(|n| n.trim().eq_ignore_ascii_case(advisor::KIT)) && advisor::installed() {
            return match advisor::load_tool(self, input) {
                Ok(text) => (result_block(call, json!(text), false), false),
                Err(why) => fail(why),
            };
        }
        if let Some(server) = crate::mcp::find(input["name"].as_str().unwrap_or(""))
            .filter(|_| !crate::local::basic_tools(&self.conv.lock().unwrap().model))
        {
            return self.load_server(call, &server, input);
        }
        let kit = input["name"].as_str().unwrap_or("").trim().to_uppercase();
        let (agent, label, mode, loaded, in_swarm, policy) = {
            let c = self.conv.lock().unwrap();
            let agent = c.parent.is_some();
            let label = agent.then(|| super::swarm::self_label(&c));
            (
                agent,
                label,
                crate::prefix::mode(c.provider(), &c.model),
                tools::kit_loaded(&c.prefix.kits, &kit),
                c.swarm.is_some(),
                c.tool_policy.clone(),
            )
        };
        // SWARM is the coordinator's, once the user starts a swarm (/swarm).
        if kit == "SWARM" && !in_swarm {
            return fail("SWARM is for a swarm the user starts with /swarm; there is none here.".into());
        }
        if !policy.kit(&kit) {
            return fail(format!("Blocked: {kit} is disabled in Allowed tools for this conversation."));
        }
        let kits = tools::available_kits(agent, &policy);
        if !kits.contains(&kit.as_str()) {
            let servers: Vec<String> = crate::mcp::kits().into_iter().map(|(n, _)| n).filter(|n| policy.allows(n)).collect();
            let all: Vec<String> = kits.iter().map(|k| k.to_string()).chain(servers).collect();
            return fail(format!(
                "No kit {kit} here: you can load {}.",
                all.join(", ")
            ));
        }
        if let Some(inner) = input.get("input").filter(|v| !v.is_null()) {
            if !loaded {
                return fail(format!("Load {kit} first (LOAD without `input`)."));
            }
            if kit == "WINDOW" && !tools::WINDOW_TOOL {
                return fail("WINDOW is instructions only: it has no tool to call.".into());
            }
            return self.run_call(
                &json!({"id": call["id"], "name": kit, "input": inner}),
                stop,
            );
        }
        if loaded {
            return (
                result_block(call, json!(format!("{kit} is loaded already.")), false),
                false,
            );
        }
        {
            let mut c = self.conv.lock().unwrap();
            c.prefix.kits.push(kit.clone());
            c.save();
        }
        let tool = match mode {
            _ if kit == "WINDOW" && !tools::WINDOW_TOOL => String::new(),
            Some(crate::prefix::Mode::Generic) => format!(
                "Its tool isn't in your tool list: {}, with name={kit} and the tool's input in `input`, e.g. {{\"name\": \"{kit}\", \"input\": {{\"action\": \"...\"}}}}.\n{}",
                crate::prefix::THROUGH_LOAD,
                tools::kit_help_for(&kit, agent, &policy)
            ),
            // Freebuff, whose tools are its CLI's: Oak's go through its
            // run_terminal_command (`freebuff_tools::briefing`).
            None => format!(
                "Its tool isn't in your tool list: call it as Oak's other tools, in a run_terminal_command of Oak calls, as {kit}(action=\"...\").\n{}",
                tools::kit_help_for(&kit, agent, &policy)
            ),
            _ => format!("The {kit} tool is in your tool list now."),
        };
        let text = format!(
            "Loaded {kit}. {tool}\n\n{}",
            super::prompt::kit_prompt(&kit, label.as_deref())
        );
        (result_block(call, json!(text.trim()), false), false)
    }

    /// UNLOAD: takes a kit out of the session. Its tool is refused from then
    /// on (`unloaded`), and it leaves the system prompt and tool list at the
    /// next renewal (a summary): until then what was sent stays as it was
    /// (`crate::prefix`). Oak's browser is closed with it. SWARM stays while
    /// the swarm runs.
    fn unload(&self, call: &Value, input: &Value) -> (Value, bool) {
        let fail = |e: String| (result_block(call, json!(e), true), false);
        let asked = input["name"].as_str().unwrap_or("").trim();
        if asked.is_empty() {
            return fail("Give the kit to unload as `name`.".into());
        }
        if asked.eq_ignore_ascii_case(advisor::KIT) && advisor::installed() {
            return match advisor::unload(self) {
                Ok(text) => (result_block(call, json!(text), false), false),
                Err(why) => fail(why),
            };
        }
        let kit = crate::mcp::kit_named(asked);
        let (loaded, in_swarm) = {
            let c = self.conv.lock().unwrap();
            let loaded: Vec<String> = c.prefix.kits.clone();
            (loaded, c.swarm.is_some())
        };
        let server = crate::mcp::named(asked);
        let matches = |k: &String| *k == kit || server.as_ref().is_some_and(|s| crate::mcp::loaded_in(std::slice::from_ref(k), s));
        if !loaded.iter().any(matches) {
            let now = if loaded.is_empty() { "none is".to_string() } else { format!("loaded now: {}", loaded.join(", ")) };
            return fail(format!("{kit} isn't loaded ({now})."));
        }
        if kit == "SWARM" && in_swarm {
            return fail("SWARM stays loaded while your swarm runs.".into());
        }
        let mut closed = String::new();
        if kit == "BROWSER" {
            let close = json!({"id": call["id"], "name": "BROWSER", "input": {"action": "close"}});
            let (r, _) = self.browser_call(&close, Some(("BROWSER_CLOSE", &json!({}))));
            if r["is_error"] != true {
                closed = " Oak's browser was closed with it.".into();
            }
        }
        {
            let mut c = self.conv.lock().unwrap();
            c.prefix.kits.retain(|k| !matches(k));
            c.save();
        }
        let text = format!(
            "Unloaded {kit}: its tool is off from now on, and it leaves your context (its tool and instructions) at the next \
             summary.{closed} LOAD it again if you need it."
        );
        (result_block(call, json!(text), false), false)
    }

    /// LOAD for an MCP server: connects to it (starting it), adds its kit
    /// (its tool joins the list as Oak's kits' do) and returns its tool and
    /// instructions. With `input` (the tool's: {"action", ...}, or an older
    /// Oak's {"tool", "arguments"}), calls its tool through LOAD, where
    /// tools can't join the list mid-conversation.
    fn load_server(
        &self,
        call: &Value,
        server: &crate::mcp::Config,
        input: &Value,
    ) -> (Value, bool) {
        let fail = |e: String| (result_block(call, json!(e), true), false);
        let kit = crate::mcp::kit_id(server);
        let (mode, loaded, chat, policy) = {
            let c = self.conv.lock().unwrap();
            (
                crate::prefix::mode(c.provider(), &c.model),
                crate::mcp::loaded_in(&c.prefix.kits, server),
                c.chat,
                c.tool_policy.clone(),
            )
        };
        if chat {
            return fail(format!("{kit} isn't available in a chat."));
        }
        if let Some(e) = policy.refusal(&kit) {
            return fail(e);
        }
        if let Some(inner) = input.get("input").filter(|v| !v.is_null()) {
            if !loaded {
                return fail(format!("Load {kit} first (LOAD without `input`)."));
            }
            if let Some(tool) = inner["tool"]
                .as_str()
                .filter(|_| inner.get("action").is_none())
            {
                let tool = tool.rsplit("__").next().unwrap_or(tool);
                let Some(action) = crate::mcp::offer(server)
                    .and_then(|o| {
                        crate::mcp::actions(server, &o)
                            .into_iter()
                            .find(|(_, t)| t["name"] == tool)
                    })
                    .map(|(a, _)| a)
                else {
                    return fail(format!("{kit} has no tool {tool}."));
                };
                let args = inner.get("arguments").cloned().unwrap_or_else(|| json!({}));
                return self.mcp_call(call, &format!("{kit}_{}", action.to_uppercase()), &args);
            }
            return match crate::mcp::canonical(&kit, inner) {
                Some(Ok((name, args))) => self.mcp_call(call, &name, &args),
                Some(Err(e)) => fail(format!("Invalid input: {e}")),
                None => fail(format!("{kit} lists no tools.")),
            };
        }
        let name = server.name.clone();
        let (r, interrupted) = self.abandonable(&format!("Starting {}", server.title), move || {
            crate::mcp::connect(&name)
        });
        if let Err(e) = r {
            return (
                result_block(call, json!(format!("Couldn't load {kit}: {e}")), true),
                interrupted,
            );
        }
        if !loaded {
            let mut c = self.conv.lock().unwrap();
            c.prefix.kits.push(kit.clone());
            c.save();
        }
        let through_load = mode == Some(crate::prefix::Mode::Generic);
        let mut text = crate::mcp::load_text(server, through_load, &policy);
        if matches!(server.transport, crate::mcp::Transport::Builtin("blender")) {
            let caller = self.blender_caller();
            let canceled = caller.cancelled.clone();
            let (r, interrupted) = self.abandonable("Starting your private Blender", move || {
                crate::mcp::blender_run::with_caller(caller, || {
                    crate::mcp::blender_run::use_own(None, None).map(Some)
                })
            });
            if interrupted {
                canceled.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            match r {
                Ok(Some(note)) => text.push_str(&format!("\n\n{note}")),
                Ok(None) => text.push_str("\n\nYour private Blender is ready."),
                Err(e) => {
                    return (
                        result_block(
                            call,
                            json!(format!(
                                "{text}\n\nThe kit is loaded, but its private Blender could not start: {e}\nIf Blender is portable, use BLENDER action=use_own with program pointing to its executable."
                            )),
                            true,
                        ),
                        interrupted,
                    );
                }
            }
        }
        if loaded {
            text = format!("{kit} is loaded already (connected again).\n\n{text}");
        }
        (result_block(call, json!(text), false), false)
    }

    fn blender_caller(&self) -> crate::mcp::blender_run::Caller {
        let mut c = self.conv.lock().unwrap();
        let scratch = scratchpad(&mut c);
        crate::mcp::blender_run::Caller {
            conv: c.id.clone(),
            folder: c.folder.clone(),
            scratch,
            ..Default::default()
        }
    }

    /// A call of a protocol's tool (`name`: BLENDER_SCENE_INFO, or an older
    /// Oak's mcp__blender__get_scene_info): its result as the server gave
    /// it (text, pictures), long text saved to the scratchpad as EXECUTE's
    /// is. The user's message interrupts it.
    fn mcp_call(&self, call: &Value, name: &str, input: &Value) -> (Value, bool) {
        let fail = |e: String| (result_block(call, json!(e), true), false);
        let Some((server, tool)) = crate::mcp::resolve_tool(name) else {
            return fail(format!("No protocol has a tool {name}."));
        };
        if let Some(e) = {
            let c = self.conv.lock().unwrap();
            c.tool_policy.refusal(&server.family).or_else(|| {
                (!c.tool_policy.is_empty()).then(|| crate::mcp::tool_key(&server, &tool)).and_then(|key| c.tool_policy.refusal(&key))
            })
        } {
            return fail(e);
        }
        if !crate::mcp::enabled(&server.name) {
            return fail(format!(
                "The user switched {} off (Home > Protocols).",
                server.family
            ));
        }
        let args = match crate::mcp::arguments(&server, &tool, input) {
            Ok(a) => a,
            Err(e) => return fail(format!("Invalid input: {e}")),
        };
        let caller = self.blender_caller();
        let canceled = caller.cancelled.clone();
        let (r, interrupted) = self.abandonable(
            &format!("{} ({})", tools::shown_name(name), server.title),
            move || {
                crate::mcp::blender_run::with_caller(caller, || {
                    crate::mcp::call(&server, &tool, args)
                })
            },
        );
        if interrupted {
            canceled.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let (blocks, is_error) = match r {
            Ok(r) => r,
            Err(e) => return (result_block(call, json!(e), true), interrupted),
        };
        let only_text = blocks.iter().all(|b| b["type"] == "text");
        let content = if only_text {
            let text: Vec<&str> = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
            let text = text.join("\n");
            let text = if text.is_empty() {
                "(no output)".to_string()
            } else {
                text
            };
            let text = if tools::too_large(&text) {
                let dir = scratchpad(&mut self.conv.lock().unwrap());
                tools::persist(&text, &dir)
            } else {
                text
            };
            json!(text)
        } else {
            json!(blocks)
        };
        (result_block(call, content, is_error), interrupted)
    }

    /// A WINDOW call (`canon`: its action's tool and input). `act` streams
    /// commands as the model writes them; `shot` returns an image + UIA tree.
    fn window_call(&self, call: &Value, canon: Option<(&str, &Value)>) -> (Value, bool) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let (conv, folder, scratch, agent, policy) = {
                let mut c = self.conv.lock().unwrap();
                let scratch = scratchpad(&mut c);
                (c.id.clone(), c.folder.clone(), scratch, c.parent.is_some(), c.tool_policy.clone())
            };
            let Some((name, input)) = canon.filter(|(n, _)| *n != "WINDOW_HELP") else {
                let help = tools::kit_help_for("WINDOW", agent, &policy);
                return match canon {
                    Some(_) => (result_block(call, json!(help), false), false),
                    None => (result_block(call, json!(format!("Give `action`, one of these.\n{help}")), true), false),
                };
            };
            if let Err(e) = tools::validate(name, input) {
                crate::window_tool::cancel(call["id"].as_str().unwrap_or(""));
                return (
                    result_block(call, json!(format!("Invalid input: {e}")), true),
                    false,
                );
            }
            if name == "WINDOW_ACT" {
                let id = call["id"].as_str().unwrap_or("").to_string();
                let (input, run_id) = (input.clone(), id.clone());
                let (r, interrupted) = self.abandonable("The window plan", move || {
                    crate::window_tool::run_act(&conv, &run_id, &input)
                });
                if interrupted {
                    crate::window_tool::cancel(&id);
                }
                return match r {
                    Ok(blocks) if blocks.len() == 1 && blocks[0]["type"] == "text" => {
                        (result_block(call, blocks[0]["text"].clone(), false), interrupted)
                    }
                    Ok(blocks) => (result_block(call, json!(blocks), false), interrupted),
                    Err(e) => (result_block(call, json!(e), true), interrupted),
                };
            }
            let (name, input) = (name.to_string(), input.clone());
            let label = tools::shown_name(&name);
            let conv2 = conv.clone();
            if name == "WINDOW_ATTACH" && !crate::approval::is_auto_approved(&conv) {
                self.set(|l| l.status = "Waiting for your permission".into());
            }
            let (r, interrupted) = self.abandonable(&label, move || {
                crate::window_tool::run(
                    &conv,
                    std::path::Path::new(&folder),
                    &scratch,
                    &name,
                    &input,
                )
            });
            if interrupted {
                crate::approval::cancel(&conv2);
            }
            match r {
                Ok(blocks) if blocks.len() == 1 && blocks[0]["type"] == "text" => (
                    result_block(call, blocks[0]["text"].clone(), false),
                    interrupted,
                ),
                Ok(blocks) => (result_block(call, json!(blocks), false), interrupted),
                Err(e) => (result_block(call, json!(e), true), interrupted),
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = canon;
            (
                result_block(call, json!("WINDOW's tool is for Windows and Linux only."), true),
                false,
            )
        }
    }

    /// A BROWSER call (`canon`: its action's tool and input, if the action
    /// is one). Open starts the conversation's browser and close ends it;
    /// the other actions fail while it is closed. Help (or a call without a
    /// known action) gives the actions.
    fn browser_call(&self, call: &Value, canon: Option<(&str, &Value)>) -> (Value, bool) {
        let (conv, folder, agent) = {
            let c = self.conv.lock().unwrap();
            (c.id.clone(), c.folder.clone(), c.parent.is_some())
        };
        let fail = |e: String| (result_block(call, json!(e), true), false);
        if agent {
            return fail("BROWSER isn't available to a subagent.".into());
        }
        let Some((name, input)) = canon.filter(|(n, _)| *n != "BROWSER_HELP") else {
            let policy = self.conv.lock().unwrap().tool_policy.clone();
            let help = tools::kit_help_for("BROWSER", agent, &policy);
            return match canon {
                Some(_) => (result_block(call, json!(help), false), false),
                None => fail(format!("Give `action`, one of these.\n{help}")),
            };
        };
        if let Err(e) = tools::validate(name, input) {
            crate::browser::fast::cancel(call["id"].as_str().unwrap_or(""));
            return fail(format!("Invalid input: {e}"));
        }
        match name {
            "BROWSER_OPEN" => {
                let (ctx, input) = (self.ctx.clone(), input.clone());
                let (r, interrupted) = self.abandonable("Opening the browser", move || {
                    crate::browser::model_open(&conv, &ctx, &input, &folder)
                });
                return match r {
                    Ok(s) => (result_block(call, json!(s), false), interrupted),
                    Err(e) => (result_block(call, json!(e), true), interrupted),
                };
            }
            "BROWSER_ATTACH" => {
                let (ctx, input, conv2) = (self.ctx.clone(), input.clone(), conv.clone());
                if !crate::approval::is_auto_approved(&conv) {
                    self.set(|l| l.status = "Waiting for your permission".into());
                }
                let (r, interrupted) = self.abandonable("Waiting for your permission", move || {
                    crate::browser::model_attach(&conv, &ctx, &input)
                });
                if interrupted {
                    crate::approval::cancel(&conv2);
                }
                return match r {
                    Ok(s) => (result_block(call, json!(s), false), interrupted),
                    Err(e) => (result_block(call, json!(e), true), interrupted),
                };
            }
            "BROWSER_CLOSE" => {
                return match crate::browser::model_close(&conv) {
                    Ok(s) => (result_block(call, json!(s), false), false),
                    Err(e) => fail(e),
                };
            }
            "BROWSER_PROFILES" => {
                let input = input.clone();
                let (r, interrupted) = self.abandonable("The browser call", move || {
                    crate::browser::model_profiles(&conv, &input)
                });
                return match r {
                    Ok(s) => (result_block(call, json!(s), false), interrupted),
                    Err(e) => (result_block(call, json!(e), true), interrupted),
                };
            }
            _ => {}
        }
        if !crate::browser::is_open(&conv) {
            return fail(crate::browser::CLOSED.into());
        }
        if name == "BROWSER_SCREENSHOT" {
            let (r, interrupted) =
                self.abandonable("Screenshot", move || crate::browser::screenshot(&conv));
            return match r {
                Ok(b) => (result_block(call, json!(b), false), interrupted),
                Err(e) => (result_block(call, json!(e), true), interrupted),
            };
        }
        if name == "BROWSER_ACT" {
            // Fast browsing: its lines may have started as the call streamed in.
            let id = call["id"].as_str().unwrap_or("").to_string();
            let (input, run_id) = (input.clone(), id.clone());
            let (r, interrupted) = self.abandonable("The browser plan", move || {
                crate::browser::fast::run(&conv, &run_id, &input, &folder)
            });
            if interrupted {
                crate::browser::fast::cancel(&id);
            }
            return match r {
                Ok(b) => (result_block(call, json!(b), false), interrupted),
                Err(e) => (result_block(call, json!(e), true), interrupted),
            };
        }
        let (name, input) = (name.to_string(), input.clone());
        let (r, interrupted) = self.abandonable("The browser call", move || {
            crate::browser::tool(&conv, &name, &input, &folder)
        });
        match r {
            Ok(s) => (result_block(call, json!(s), false), interrupted),
            Err(e) => (result_block(call, json!(e), true), interrupted),
        }
    }

    /// SWITCH, in a Mix (`crate::mix`): the conversation goes to its other
    /// model from the next request on, as a switch in the session box does,
    /// with a line in the transcript; the result tells that model its role
    /// and the note it was handed.
    fn mix_switch(&self, input: &Value) -> Result<String, String> {
        let note = input["note"].as_str().unwrap_or("").trim().to_string();
        let mut c = self.conv.lock().unwrap();
        let effort = c.effort.clone();
        let Some(mix) = c.mix.as_mut() else {
            return Err("SWITCH is only for a Mix conversation, and this isn't one.".into());
        };
        let s = crate::mix::switch(mix, &note, &effort)?;
        apply_command(&mut c, Command::Model(s.provider, s.model.clone()));
        c.effort = s.effort;
        // A wait for the old provider's limit is over.
        c.limit_wait = None;
        add_mark(&mut c, MarkKind::Switched, s.mark, note, api::now_ms());
        self.save(c);
        let status = s.status;
        self.set(|l| l.status = status.clone());
        Ok(s.result)
    }

    /// Runs a tool that changes the conversation, then saves it.
    fn edit(
        &self,
        f: impl FnOnce(&mut Conversation) -> Result<String, String>,
    ) -> Result<String, String> {
        let mut c = self.conv.lock().unwrap();
        let r = f(&mut c);
        self.save(c);
        r
    }

    /// Runs a tool. The bool is true when the user sent a message.
    #[cfg(test)]
    pub fn tool(&self, name: &str, input: &Value) -> (Result<String, String>, bool) {
        self.tool_for("", name, input)
    }

    /// Runs a tool for call `call_id` (EXECUTE streams its output to the
    /// call's row). The bool is true when the user sent a message.
    pub(super) fn tool_for(
        &self,
        call_id: &str,
        name: &str,
        input: &Value,
    ) -> (Result<String, String>, bool) {
        let (folder, agent, spawner) = {
            let c = self.conv.lock().unwrap();
            (c.folder.clone(), c.parent.is_some(), c.spawner)
        };
        if !tools::allowed(name, agent, spawner) {
            return (
                Err(format!(
                    "{} isn't available to a subagent.",
                    tools::call_name(name)
                )),
                false,
            );
        }
        if let Some(e) = self.chat_refuses(name) {
            return (Err(e), false);
        }
        let id = input["id"].as_u64().unwrap_or(0);
        let result = match name {
            "READ" => tools::read(&folder, input),
            "WRITE" => tools::write(&folder, input),
            "EDIT" => tools::edit(&folder, input),
            "TASK_LIST" => Ok(self.task_list()),
            "TASK_NEW" => {
                // If it doesn't start, a wait after it mustn't take the
                // task before it for this one.
                *self.newest_task.lock().unwrap() = None;
                crate::guard::check(input["command"].as_str().unwrap(), &folder)
                    .and_then(|_| tasks::spawn(input["command"].as_str().unwrap(), &folder))
                    .map(|p| {
                        format!(
                            "Started task {}.",
                            self.adopt(&p, input["summary"].as_str().unwrap_or(""))
                        )
                    })
            }
            "TASK_GET_NEW_OUTPUT" => self
                .task_id(input)
                .and_then(|id| Ok((id, self.task(id)?)))
                .map(|(id, p)| self.task_output(id, &p, "", "")),
            "TASK_WAIT" => {
                return match self.task_id(input) {
                    Ok(id) => self.task_wait(call_id, id, input),
                    Err(e) => (Err(e), false),
                };
            }
            "TASK_CONTINUE" => return self.task_continue(call_id, id),
            "TASK_DELETE" | "TASK_STOP" => self.stop_task(id),
            "SEARCH" => {
                let input = input.clone();
                return self.abandonable("Search", move || tools::search(&input));
            }
            "FETCH" => {
                let input = input.clone();
                return self.abandonable("Fetch", move || crate::web::fetch(&input));
            }
            "ASK" => return self.ask_user(input),
            "CD" => self.edit(|c| change_folder(c, input, &instructions::home())),
            "NOTE_NEW" | "NOTE_UPDATE" | "NOTE_EDIT" | "NOTE_APPEND" | "NOTE_DELETE" | "NOTE_LIST" | "HEARTBEAT_START" | "HEARTBEAT_STOP" | "TIMER_START"
            | "GOAL_JUSTIFICATION" | "GOAL_FINISH" => {
                self.edit(|c| memory_tool(c, name, input, api::now_ms()))
            }
            "SCHEDULE_ADD" | "SCHEDULE_REMOVE" | "TIME_SET" | "TIME_CHANGE" | "TIME_STOP" | "TIME_RUN" | "TIME_LIST" => {
                // (The schedule isn't touched while the conversation is locked.)
                let me = crate::host::ScheduleMe::of(&self.conv.lock().unwrap());
                let r = crate::host::schedule_tool_run(&me, name, input, api::now_ms());
                // (A heartbeat from before it was part of the schedule.)
                let r = if r.is_err() && name == "TIME_STOP" && me.beats.iter().any(|h| Some(h.id) == input["id"].as_u64()) {
                    self.edit(|c| memory_tool(c, "HEARTBEAT_STOP", input, api::now_ms()))
                } else {
                    r
                };
                self.ctx.request_repaint();
                r
            }
            _ if name.starts_with("OAK_") => {
                // (It waits for the window: nothing may be locked.)
                let has = tools::kit_loaded(&self.conv.lock().unwrap().prefix.kits, crate::overseer::kit::KIT);
                if has { crate::overseer::kit::ask(&self.ctx, name, input) } else { Err("OAK is only for Oak's own conversations.".into()) }
            }
            "PROGRESS_SET" => {
                let r = match self.edit(|c| memory_tool(c, name, input, api::now_ms())) {
                    Ok(r) => r,
                    Err(e) => return (Err(e), false),
                };
                crate::progress::watch(&self.conv, &self.ctx);
                return (Ok(format!("{r}\n{}", self.first_reading(input))), false);
            }
            "PROGRESS_REMOVE" => self.edit(|c| memory_tool(c, name, input, api::now_ms())),
            "EXECUTE" => return self.execute(call_id, input, &folder),
            advisor::SEND_TOOL => self.advisor_send(input["message"].as_str().unwrap_or("")),
            "AGENT_NEW" => self.agent_new(input),
            "AGENT_SEND" => self.agent_send(id, input["message"].as_str().unwrap_or("")),
            "AGENT_LIST" => Ok(self.agent_list()),
            "AGENT_SET" => self.agent_set(id, input),
            "AGENT_PAUSE" | "AGENT_RESUME" if input.get("model").is_some_and(|m| !m.is_null()) => {
                if input.get("id").is_some_and(|i| !i.is_null()) {
                    Err("Give `id` or `model`, not both.".into())
                } else {
                    self.agent_group(name == "AGENT_PAUSE", input["model"].as_str().unwrap_or(""))
                }
            }
            "AGENT_PAUSE" => self.agent_pause(id),
            "AGENT_RESUME" => self.agent_resume(id),
            "ACCOUNTS" => Ok(self.accounts_tool()),
            "AGENT_STOP" => self.agent_stop(id),
            "AGENT_DELETE" => self.agent_delete(id),
            "AGENT_WAIT" => return self.agent_wait(input),
            n if n.starts_with("SWARM_") => self.swarm_tool(n, input),
            n if n.starts_with("TRANSCRIPT_") => self.transcript_tool(n, input),
            n if n.starts_with("MONITOR_") => self.monitor_tool(n, input, &folder),
            _ => Err(format!("Unknown tool {name}")),
        };
        (result, false)
    }

    /// Ephemeral disk-cached transcript reading and searching (`TRANSCRIPT` kit).
    /// Renders `--transcript` into `<oak-data>/transcript-cache/<conv_id>.txt`
    /// (auto-deleted after ~30 minutes) without loading full history into the
    /// live session's RAM, and exposes both the cached text path and raw JSON
    /// path so agents can also `READ` or `rg` directly.
    fn transcript_tool(&self, name: &str, input: &Value) -> Result<String, String> {
        let target = input["id"]
            .as_str()
            .map(str::trim)
            .map(String::from)
            .or_else(|| input["id"].as_u64().map(|n| n.to_string()))
            .filter(|s| !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("self"));

        let conv_id: String = match target {
            None => {
                let c = self.conv.lock().unwrap();
                c.save();
                c.id.clone()
            }
            Some(target) => {
                let resolved = if let Ok(num) = target.parse::<u64>() {
                    let c = self.conv.lock().unwrap();
                    c.agents.iter().find(|a| a.id == num).map(|a| a.conv.clone())
                } else {
                    let wanted = target.trim_start_matches('@');
                    let c = self.conv.lock().unwrap();
                    c.agents
                        .iter()
                        .find(|a| a.name.trim_start_matches('@').eq_ignore_ascii_case(wanted) || a.conv == target)
                        .map(|a| a.conv.clone())
                        .or_else(|| {
                            c.swarm.as_ref().and_then(|seat| {
                                crate::swarm::get(&seat.swarm)
                                    .lock()
                                    .unwrap()
                                    .member(&wanted.to_lowercase())
                                    .map(|m| m.conv.clone())
                            })
                        })
                };
                let Some(id) = resolved else {
                    return Err(format!("No subagent or swarm member matching {target:?}."));
                };
                if let Some(session) = find_session(&id) {
                    session.conv.lock().unwrap().save();
                }
                id
            }
        };

        match name {
            "TRANSCRIPT_READ" => {
                let from = input["from"].as_u64().map(|v| v as usize);
                let to = input["to"].as_u64().map(|v| v as usize);
                let full = input["full"].as_bool().unwrap_or(false);
                crate::transcript_dump::read_cached(&conv_id, from, to, full)
            }
            "TRANSCRIPT_SEARCH" => {
                let query = input["query"].as_str().unwrap_or("");
                let max = input["max_matches"].as_u64().unwrap_or(20) as usize;
                crate::transcript_dump::search_cached(&conv_id, query, max)
            }
            _ => Err(format!("Unknown tool {name}")),
        }
    }

    /// After PROGRESS_SET: the meter's first reading, or why it gave none,
    /// if its first run ends within FIRST_READING (so a command that
    /// prints the wrong thing gets fixed at once). An interrupt ends the wait.
    fn first_reading(&self, input: &Value) -> String {
        let label = crate::tools::one_line(input["label"].as_str().unwrap_or("")).to_lowercase();
        let t = Instant::now();
        while t.elapsed() < FIRST_READING && !self.stopping() {
            {
                let c = self.conv.lock().unwrap();
                let Some(m) = c.meters.iter().find(|m| m.label.to_lowercase() == label) else {
                    return String::new();
                };
                match (&m.value, m.error.as_str()) {
                    (Some(r), _) if r.note.is_empty() => {
                        return format!("First reading: {}.", r.value);
                    }
                    (Some(r), _) => return format!("First reading: {} ({}).", r.value, r.note),
                    (None, e) if !e.is_empty() => {
                        return format!(
                            "The first run gave no value: {e}\nFix the command with PROGRESS action=set (same label)."
                        );
                    }
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        format!(
            "The first run is still going after {}s; the value shows when it ends.",
            t.elapsed().as_secs()
        )
    }

    /// A task's state and the output it printed since the last read, as
    /// TASK_GET_NEW_OUTPUT returns them; `waited` goes after the state, and
    /// `after` after its sentence.
    fn task_output(&self, id: u64, p: &Proc, waited: &str, after: &str) -> String {
        // Read the exit first: if it is set, the output is complete.
        let exit = p.exit();
        let (out, more) = p.take_new(MAX_OUTPUT);
        let out = if out.is_empty() {
            "(no new output)\n".to_string()
        } else {
            out
        };
        let more = if more {
            "\n[more output waiting; call TASK action=output]"
        } else {
            ""
        };
        // How long it ran, as the notice of its end says it.
        let took = tasks::fmt_took(p.elapsed());
        let state = match exit {
            Some(_) => {
                self.mark_reported(id);
                format!("{} after running {took} in all", p.status())
            }
            None => format!("is running ({took} so far)"),
        };
        let after = if after.is_empty() {
            String::new()
        } else {
            format!(" {after}")
        };
        format!("Task {id} {state}{waited}.{after}\n{out}{more}")
    }

    /// TASK_WAIT: waits for a task to exit, at most the `timeout` the model
    /// gave (up to TASK_WAIT_MAX seconds), then returns its new output. A
    /// message from the user or an interrupt ends the wait early. Its time
    /// counts only while Oak runs: closing Oak with the background tasks
    /// left running doesn't end it, and it carries on at the next start
    /// (`carry_on_waits`) for the rest of its timeout.
    fn task_wait(&self, call_id: &str, id: u64, input: &Value) -> (Result<String, String>, bool) {
        let p = match self.task(id) {
            Ok(p) => p,
            Err(e) => return (Err(e), false),
        };
        let timeout = match input["timeout"].as_u64() {
            Some(s @ 1..=TASK_WAIT_MAX) => Duration::from_secs(s),
            _ => {
                return (
                    Err(format!(
                        "`timeout` must be from 1 to {TASK_WAIT_MAX} seconds."
                    )),
                    false,
                );
            }
        };
        // What it waited before (an Oak that closed on it), and since when.
        let before = self.begin_wait(call_id);
        let prior = Duration::from_millis(
            (before.waited_ms + (api::now_ms() - before.since)).max(0) as u64,
        );
        let t = Instant::now();
        let waited = || prior + t.elapsed();
        let waiting = Running::new(&self.live, true);
        let (why, interrupted) = loop {
            if p.exit().is_some() {
                break (String::new(), false);
            }
            let (ultra, closing) = {
                let l = self.live.lock().unwrap();
                (l.ultra, l.closing)
            };
            // Oak closing with the tasks left running: the wait stays open.
            if ultra && !closing {
                // (The task was killed with the rest: its end, if it shows.)
                p.wait_exit(Duration::from_secs(1));
                break (
                    "; the user stopped everything, which ended the wait".to_string(),
                    true,
                );
            }
            if self.interrupted() {
                break (
                    "; the user sent a message, which ended the wait".to_string(),
                    true,
                );
            }
            if self.live.lock().unwrap().ready_count() > 0 {
                break (
                    format!(
                        "; the wait ended after {} because the user sent a message",
                        fmt_duration(waited())
                    ),
                    false,
                );
            }
            if checker::has_mid_turn_notice(&self.conv.lock().unwrap()) {
                break (
                    format!(
                        "; the wait ended after {} because a message arrived (it follows)",
                        fmt_duration(waited())
                    ),
                    false,
                );
            }
            if waited() >= timeout {
                break (
                    format!("; still running after waiting {}s", timeout.as_secs()),
                    false,
                );
            }
            self.wait_a_bit(30);
        };
        drop(waiting);
        let after = self.end_wait(call_id).filter(|w| w.closed_ms > 0).map_or(String::new(), |w| {
            // (The task's state says whether it kept running, ended or was
            // stopped meanwhile.)
            let closed = fmt_duration(Duration::from_millis(w.closed_ms as u64));
            match p.exit() {
                None => format!("(Oak was closed for {closed} during this wait; the task kept running, and the wait carried on when Oak started again, the time Oak was closed not counting toward the timeout.)"),
                Some(_) if p.status() == tasks::STOPPED_ON_CLOSE => format!("(Oak was closed for {closed} during this wait.)"),
                Some(_) => format!("(Oak was closed for {closed} during this wait, which carried on when Oak started again.)"),
            }
        });
        (Ok(self.task_output(id, &p, &why, &after)), interrupted)
    }

    /// TASK_CONTINUE (LEAN): resumes waiting on task `id` using its
    /// original inactivity timeout and 2x wall-clock check-in (cannot change
    /// timeout). Returns exit status + output when finished, or checks in
    /// again if it hits inactivity or the 2x wall-clock limit.
    fn task_continue(&self, call_id: &str, id: u64) -> (Result<String, String>, bool) {
        let p = match self.task(id) {
            Ok(p) => p,
            Err(e) => return (Err(e), false),
        };
        let inactivity = p.timeout();
        let wall = inactivity.saturating_mul(2);
        let before = self.begin_wait(call_id);
        let prior = Duration::from_millis(
            (before.waited_ms + (api::now_ms() - before.since)).max(0) as u64,
        );
        let wait_start_ms = api::now_ms();
        let t = Instant::now();
        let waited = || prior + t.elapsed();
        let _streaming = tasks::Streaming::new(call_id, &p);
        let mut shown_lines = 0;
        let waiting = Running::new(&self.live, true);
        let (check_in, why, interrupted) = loop {
            if p.exit().is_some() {
                break (None, String::new(), false);
            }
            let (ultra, closing) = {
                let l = self.live.lock().unwrap();
                (l.ultra, l.closing)
            };
            if ultra && !closing {
                p.wait_exit(Duration::from_secs(1));
                break (
                    None,
                    "; the user stopped everything, which ended the wait".to_string(),
                    true,
                );
            }
            if self.interrupted() {
                break (
                    None,
                    "; the user sent a message, which ended the wait".to_string(),
                    true,
                );
            }
            if self.live.lock().unwrap().ready_count() > 0 {
                break (
                    None,
                    format!(
                        "; the wait ended after {} because the user sent a message",
                        fmt_duration(waited())
                    ),
                    false,
                );
            }
            if checker::has_mid_turn_notice(&self.conv.lock().unwrap()) {
                break (
                    None,
                    format!(
                        "; the wait ended after {} because a message arrived (it follows)",
                        fmt_duration(waited())
                    ),
                    false,
                );
            }
            let silent = Duration::from_millis(
                (api::now_ms() - p.last_output_ms().max(wait_start_ms)).max(0) as u64,
            );
            if silent >= inactivity {
                break (Some(MovedWhy::Inactive(inactivity)), String::new(), false);
            }
            if waited() >= wall {
                break (Some(MovedWhy::WallClock(wall)), String::new(), false);
            }
            if let Some(n) = tasks::streaming_len(call_id).filter(|&n| n != shown_lines) {
                shown_lines = n;
                self.ctx.request_repaint();
            }
            self.wait_a_bit(30);
        };
        drop(waiting);
        let after = self.end_wait(call_id).filter(|w| w.closed_ms > 0).map_or(String::new(), |w| {
            let closed = fmt_duration(Duration::from_millis(w.closed_ms as u64));
            match p.exit() {
                None => format!(" (Oak was closed for {closed} during this wait; the task kept running, and the wait carried on when Oak started again, the time Oak was closed not counting toward the timeout.)"),
                Some(_) if p.status() == tasks::STOPPED_ON_CLOSE => format!(" (Oak was closed for {closed} during this wait.)"),
                Some(_) => format!(" (Oak was closed for {closed} during this wait, which carried on when Oak started again.)"),
            }
        });
        if let Some(code) = p.exit() {
            self.mark_reported(id);
            let (out, _) = p.take_new(usize::MAX);
            let ran = tasks::fmt_took(p.elapsed());
            let tail = if p.status().starts_with("exited with code ") {
                format!("[exit code {code}, ran {ran}]")
            } else {
                format!("[{}, ran {ran}]", p.status())
            };
            let body = if out.trim().is_empty() {
                format!("{tail}{after}")
            } else {
                format!("{}\n{tail}{after}", out.trim_end())
            };
            return (Ok(body), interrupted);
        }
        let (out, more) = p.take_new(MAX_OUTPUT);
        *self.checked_in.lock().unwrap() = Some(id);
        if let Some(reason) = check_in {
            let msg = format_checkin(
                &out,
                more,
                id,
                p.elapsed(),
                p.log_path(),
                reason,
                &after,
                self.tasks.running() > 1,
            );
            return (Ok(msg), false);
        }
        let more_note = if more {
            format!(" More output is in {}.", p.log_path().display())
        } else {
            String::new()
        };
        let msg = format!(
            "Output so far:\n{}\n\nTask {id} is still running ({} so far{why}; log: {}).{more_note}{after} It keeps running whatever you do next, and you will be told when it ends, with its output. {}",
            if out.trim().is_empty() { "(none)" } else { out.trim_end() },
            tasks::fmt_took(p.elapsed()),
            p.log_path().display(),
            how_to_go_on(id, self.tasks.running() > 1)
        );
        (Ok(msg), interrupted)
    }

    /// The record of the TASK wait of call `call` (`Conversation::task_waits`):
    /// the one kept from before Oak closed, or a new one (none for no call).
    fn begin_wait(&self, call: &str) -> store::TaskWait {
        let mut c = self.conv.lock().unwrap();
        if let Some(w) = c.task_waits.iter().find(|w| w.call == call) {
            return w.clone();
        }
        let w = store::TaskWait {
            call: call.into(),
            since: api::now_ms(),
            ..Default::default()
        };
        if !call.is_empty() {
            c.task_waits.push(w.clone());
            c.save();
        }
        w
    }

    /// The wait of call `call` is over: its record goes.
    fn end_wait(&self, call: &str) -> Option<store::TaskWait> {
        let mut c = self.conv.lock().unwrap();
        let i = c
            .task_waits
            .iter()
            .position(|w| w.call == call && !call.is_empty())?;
        let w = c.task_waits.remove(i);
        c.save();
        Some(w)
    }

    fn execute(
        &self,
        call_id: &str,
        input: &Value,
        folder: &std::path::Path,
    ) -> (Result<String, String>, bool) {
        if tools::LEAN
            && let Some(action) = input["action"].as_str().map(|a| a.trim().to_ascii_lowercase())
        {
            match action.as_str() {
                "continue" => {
                    return match self.running_task(input, false) {
                        Ok(id) => self.task_continue(call_id, id),
                        Err(e) => (Err(e), false),
                    };
                }
                "stop" => return (self.running_task(input, true).and_then(|id| self.stop_task(id)), false),
                "list" => return (Ok(self.task_list()), false),
                "run" => {}
                other => {
                    return (
                        Err(format!(
                            "Unknown EXECUTE action `{other}` (use \"run\", \"continue\", \"stop\" or \"list\")."
                        )),
                        false,
                    );
                }
            }
        }
        let command = input["command"].as_str().unwrap();
        let summary = input["summary"].as_str().unwrap_or("");
        let background = tools::LEAN && input["background"].as_bool() == Some(true);
        let started = execute_timeout(input).and_then(|timeout| {
            if !background {
                crate::sleeps::check(command)?;
            }
            crate::guard::check(command, folder)?;
            let (p, pre_id) = if tools::LEAN {
                let (scratch, id) = {
                    let mut conv = self.conv.lock().unwrap();
                    (scratchpad(&mut conv), conv.id.clone())
                };
                let scratch_env = scratch.display().to_string().replace('\\', "/");
                let (log_id, pre_id) = if background {
                    let id = self.alloc_task_id();
                    (id, Some(id))
                } else {
                    (self.conv.lock().unwrap().next_task_id, None)
                };
                let log = scratch.join("task-output").join(format!("task{log_id}.output"));
                let _ = std::fs::remove_file(&log);
                let opts = tasks::Opts {
                    env: vec![("SCRATCH".into(), scratch_env), (tasks::CONVERSATION_VAR.into(), id)],
                    log: Some(log),
                    stdin: false,
                };
                (tasks::spawn_with(command, folder, opts)?, pre_id)
            } else {
                let env = vec![(tasks::CONVERSATION_VAR.into(), self.conv.lock().unwrap().id.clone())];
                (tasks::spawn_with(command, folder, tasks::Opts { env, ..Default::default() })?, None)
            };
            p.set_timeout(timeout);
            Ok((timeout, p, pre_id))
        });
        let (timeout, p, pre_id) = match started {
            Ok(started) => started,
            Err(e) => return (Err(e), false),
        };
        if background {
            let id = match pre_id {
                Some(id) => self.adopt_with_id(id, &p, summary),
                None => self.adopt(&p, summary),
            };
            return (
                Ok(format!(
                    "Started background task {id} (log: {}). You will be notified with its output when it finishes.",
                    p.log_path().display()
                )),
                false,
            );
        }
        match self.run_command(call_id, &p, timeout, summary) {
            Ran::Exited { out, code } => {
                // How long it ran, when that is worth knowing.
                let ran = p.elapsed();
                let ran = if ran >= Duration::from_secs(1) {
                    format!(", ran {}", tasks::fmt_took(ran))
                } else {
                    String::new()
                };
                // Not clipped: a long output is saved whole (see run_call).
                (
                    Ok(format!("{}\n[exit code {code}{ran}]", out.trim_end())),
                    false,
                )
            }
            Ran::Killed { out, took } => {
                let msg = format!(
                    "Output so far:\n{}\n\nThe turn was stopped, so the command was killed after {}.",
                    if out.trim().is_empty() {
                        "(none)"
                    } else {
                        out.trim_end()
                    },
                    tasks::fmt_took(took)
                );
                (Err(msg), true)
            }
            Ran::Moved {
                out,
                more,
                id,
                took,
                interrupted,
                why,
            } => {
                if tools::LEAN {
                    *self.checked_in.lock().unwrap() = Some(id);
                    let others = self.tasks.running() > 1;
                    let msg = if interrupted {
                        let more_note = if more {
                            format!(" More output is in {}.", p.log_path().display())
                        } else {
                            String::new()
                        };
                        format!(
                            "Output so far:\n{}\n\nThe user sent a message after the command had run for {}, so the wait ended. It is still running (task {id}, log: {}).{more_note} It keeps running whatever you do next, and you will be told when it ends, with its output. {}",
                            if out.is_empty() { "(none)" } else { out.trim_end() },
                            tasks::fmt_took(took),
                            p.log_path().display(),
                            how_to_go_on(id, others)
                        )
                    } else {
                        format_checkin(&out, more, id, took, p.log_path(), why, "", others)
                    };
                    return (Ok(msg), interrupted);
                }
                let took = tasks::fmt_took(took);
                let why = if interrupted {
                    format!(
                        "The user sent a message after the command had run for {took}, so it was moved to the background"
                    )
                } else {
                    format!(
                        "The command was still running after {took} (timeout {}s), so it was moved to the background",
                        timeout.as_secs()
                    )
                };
                let more = if more {
                    " More output is already waiting."
                } else {
                    ""
                };
                let msg = format!(
                    "Output so far:\n{}\n\n{why}: it is now task {id} and still running.{more} Use TASK action=output with id {id} to read new output; you will be notified when it finishes.",
                    if out.is_empty() {
                        "(none)"
                    } else {
                        out.trim_end()
                    }
                );
                (Ok(msg), interrupted)
            }
        }
    }

    /// Waits for a command started for call `call_id` (its output shows
    /// under the call's row meanwhile, unless the id is empty) to exit:
    /// ultrapause kills it; an interrupt or timeout adopts it as a task
    /// (`summary` says what it is). With `tools::LEAN`, `timeout` is
    /// the inactivity timeout with a hard wall-clock check-in at `2 * timeout`.
    pub(super) fn run_command(
        &self,
        call_id: &str,
        p: &Arc<Proc>,
        timeout: Duration,
        summary: &str,
    ) -> Ran {
        let _streaming = tasks::Streaming::new(call_id, p);
        let mut shown_lines = 0;
        let t = Instant::now();
        let wait_start_ms = api::now_ms();
        let wall = timeout.saturating_mul(2);
        loop {
            if let Some(code) = p.exit() {
                let (out, _) = p.take_new(usize::MAX);
                return Ran::Exited { out, code };
            }
            let interrupted = self.interrupted();
            if self.ultra() || self.external_cancelled() {
                // Ultrapause or a lost CLI lease: kill it instead of adopting.
                p.kill();
                let (out, _) = p.take_new(MAX_OUTPUT);
                return Ran::Killed {
                    out,
                    took: t.elapsed(),
                };
            }
            let moved_why = if interrupted {
                Some(MovedWhy::Interrupted)
            } else if tools::LEAN {
                let silent = Duration::from_millis(
                    (api::now_ms() - p.last_output_ms().max(wait_start_ms)).max(0) as u64,
                );
                if silent >= timeout {
                    Some(MovedWhy::Inactive(timeout))
                } else if t.elapsed() >= wall {
                    Some(MovedWhy::WallClock(wall))
                } else {
                    None
                }
            } else if t.elapsed() > timeout {
                Some(MovedWhy::Timeout(timeout))
            } else {
                None
            };
            if let Some(why) = moved_why {
                let (out, more) = p.take_new(MAX_OUTPUT);
                let id = self.adopt(p, summary);
                return Ran::Moved {
                    out,
                    more,
                    id,
                    took: t.elapsed(),
                    interrupted,
                    why,
                };
            }
            // New output: a frame for the row, unless the transcript isn't
            // being drawn (it catches up when it is).
            if let Some(n) = tasks::streaming_len(call_id).filter(|&n| n != shown_lines) {
                shown_lines = n;
                let drawn = self.live.lock().unwrap().drawn;
                if drawn + 1
                    >= self
                        .ctx
                        .cumulative_pass_nr_for(eframe::egui::ViewportId::ROOT)
                {
                    self.ctx.request_repaint();
                }
            }
            // Until it exits (its result goes at once), or for at most a
            // tick: what else ends the wait (an interrupt, ultrapause, the
            // timeout) and new output for the row are looked at that often.
            let left = if tools::LEAN {
                let silent = Duration::from_millis(
                    (api::now_ms() - p.last_output_ms().max(wait_start_ms)).max(0) as u64,
                );
                timeout
                    .saturating_sub(silent)
                    .min(wall.saturating_sub(t.elapsed()))
                    .max(Duration::from_millis(1))
            } else {
                timeout
                    .saturating_sub(t.elapsed())
                    .max(Duration::from_millis(1))
            };
            p.wait_exit(EXECUTE_TICK.min(left));
        }
    }
}

/// Why a foreground command hit a check-in or moved to the background.
#[derive(Clone, Copy, Debug)]
pub(super) enum MovedWhy {
    Interrupted,
    Timeout(Duration),
    Inactive(Duration),
    WallClock(Duration),
}

/// What can be done about a command that runs on. `others`: it isn't the
/// only one, so a call must say which.
fn how_to_go_on(id: u64, others: bool) -> String {
    let id = if others { format!(" id={id}") } else { String::new() };
    format!("To wait for it again: EXECUTE action=continue{id}. To end it: EXECUTE action=stop{id}.")
}

/// What EXECUTE says when its wait for a command ends at the inactivity
/// timeout or the 2x wall-clock check-in.
#[allow(clippy::too_many_arguments)]
fn format_checkin(
    out: &str,
    more: bool,
    id: u64,
    took: Duration,
    log: &Path,
    why: MovedWhy,
    after: &str,
    others: bool,
) -> String {
    let reason = match why {
        MovedWhy::Inactive(d) => format!("no output for {}s", d.as_secs()),
        MovedWhy::WallClock(d) => format!("reached {}s check-in (2x timeout)", d.as_secs()),
        MovedWhy::Timeout(d) => format!("timeout {}s", d.as_secs()),
        MovedWhy::Interrupted => "interrupted".to_string(),
    };
    let more_note = if more {
        " More output is in the log."
    } else {
        ""
    };
    format!(
        "Output so far:\n{}\n\nStill running after {} ({reason}; task {id}, log: {}).{more_note}{after}\nIt keeps running whatever you do next, and you will be told when it ends, with its output. {}",
        if out.is_empty() { "(none)" } else { out.trim_end() },
        tasks::fmt_took(took),
        log.display(),
        how_to_go_on(id, others)
    )
}

/// How a command `Worker::run_command` waited for ended.
pub(super) enum Ran {
    /// With its exit code and all its output.
    Exited { out: String, code: i32 },
    /// Ultrapause killed it: its output so far.
    Killed { out: String, took: Duration },
    /// It became task `id`, after an interrupt or timeout/check-in: its output
    /// so far (`more` waiting).
    Moved {
        out: String,
        more: bool,
        id: u64,
        took: Duration,
        interrupted: bool,
        why: MovedWhy,
    },
}

/// How often a running EXECUTE looks at what isn't its command's exit (an
/// interrupt, ultrapause, the timeout, new output to show); the exit itself
/// ends the wait at once.
const EXECUTE_TICK: Duration = Duration::from_millis(30);

/// How long PROGRESS_SET waits for the meter's first reading.
const FIRST_READING: Duration = Duration::from_secs(15);

/// EXECUTE's `timeout`, if it is in range (EXECUTE_TIMEOUT_MIN to _MAX).
/// With `tools::LEAN`, `timeout` is optional and defaults to 240s.
pub fn execute_timeout(input: &Value) -> Result<Duration, String> {
    if tools::LEAN && input.get("timeout").is_none_or(Value::is_null) {
        return Ok(Duration::from_secs(tools::EXECUTE_TIMEOUT_DEFAULT));
    }
    match input["timeout"].as_u64() {
        Some(s @ tools::EXECUTE_TIMEOUT_MIN..=tools::EXECUTE_TIMEOUT_MAX) => {
            Ok(Duration::from_secs(s))
        }
        _ => Err(format!(
            "`timeout` must be from {} to {} seconds.",
            tools::EXECUTE_TIMEOUT_MIN,
            tools::EXECUTE_TIMEOUT_MAX
        )),
    }
}

/// What ASK returns while a goal is active (its questions wait for the
/// user, and the turn goes on).
pub const ASKED_DURING_GOAL: &str = "The questions are shown to the user, who is asked asynchronously since a goal is active: this doesn't wait for their answers, so keep working on the goal meanwhile, on what doesn't depend on them. When the user answers (or skips the questions), a message brings you the questions and their answers together.";

/// What a call of REQUEST_ASK gets (a conversation an older Oak started
/// still has it in its tool list).
pub const REQUEST_ASK_GONE: &str = "REQUEST_ASK is gone: call ASK with your questions instead. While a goal is active it doesn't wait: the user is asked asynchronously, you keep working, and their answers come later in a message.";

/// Whether ASK asks asynchronously: a goal is set, not paused and not
/// finished (then ending the turn hands control back to the user, who can
/// answer at once).
pub fn goal_active(c: &Conversation) -> bool {
    !c.goal.is_empty() && !c.goal_paused && !c.goal_finished
}

/// CD: the conversation's working folder becomes `path` (`tools::folder_path`,
/// `home` for `~`), an existing folder. The scratchpad stays where it is:
/// its name becomes its full path, which `scratchpad` and the scratchpads'
/// scan take as it is. The system prompt keeps the folder its cache was
/// written with until the next cold moment (`prefix::Pin::folder`), so the
/// result says what changed, with the new folder's project instructions
/// (the user's own file is in the context already).
pub fn change_folder(
    c: &mut Conversation,
    input: &Value,
    home: &Path,
) -> Result<String, String> {
    let typed = input["path"].as_str().unwrap_or("").trim();
    if typed.is_empty() {
        return Err("`path` is empty: give the folder to switch to.".into());
    }
    let dir = tools::folder_path(&c.folder, typed, home);
    match std::fs::metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(format!("{} is a file, not a folder.", dir.display())),
        Err(e) => return Err(format!("No folder {}: {e}", dir.display())),
    }
    if tools::path_key(&dir) == tools::path_key(&c.folder) {
        return Ok(format!(
            "Your working folder is {} already.",
            c.folder.display()
        ));
    }
    if !c.scratch.is_empty() && Path::new(&c.scratch).is_relative() {
        c.scratch = c
            .folder
            .join(SCRATCH_ROOT)
            .join(&c.scratch)
            .display()
            .to_string();
    }
    let old = std::mem::replace(&mut c.folder, dir);
    let mut out = format!(
        "Your working folder is now {} (it was {}): relative paths, EXECUTE and new tasks use it from now on; tasks already running keep the old one.",
        c.folder.display(),
        old.display()
    );
    if !c.scratch.is_empty() {
        out += &format!(" Your scratchpad stays at {}.", c.scratch);
    }
    let _ = home;
    Ok(out)
}

/// The stop reason of a reply cut short (interrupted, paused, broken off,
/// refused) after some of its tool calls had started: it is kept up to
/// the last of them.
pub const CUT_SHORT: &str = "cut_short";

/// A reply's tool calls, in order, the read-only ones together (see
/// `waits_for`), each on its own thread of the turn's scope. Each starts as soon as it has
/// streamed in and the calls it waits for are done, while the rest of the
/// reply still comes in
/// (ASK and a call whose input didn't parse wait for the reply's end);
/// their results join the transcript once the reply is in it (`finish`),
/// and the model gets them all in one go, as always.
pub struct Batch<'scope, 'env> {
    w: &'env Worker,
    scope: &'scope std::thread::Scope<'scope, 'env>,
    calls: Vec<Value>,
    mini_swe: bool,
    pub(super) started: Vec<bool>,
    running: Vec<Option<std::thread::ScopedJoinHandle<'scope, Value>>>,
    results: Vec<Option<Value>>,
    /// The user sent a message: no more calls start.
    stopped: Arc<AtomicBool>,
    done_tx: Sender<usize>,
    done_rx: Receiver<usize>,
    /// A call came in or ended since the last `pump`.
    dirty: bool,
    /// Counts the calls coming in, starting and ending (`generation`).
    changes: u64,
    /// The status line the reply and its calls last set (`show`).
    shown: String,
}

impl<'scope, 'env> Batch<'scope, 'env> {
    pub fn new(w: &'env Worker, scope: &'scope std::thread::Scope<'scope, 'env>) -> Self {
        let (done_tx, done_rx) = channel();
        w.live.lock().unwrap().early = Some(vec![]);
        *w.newest_task.lock().unwrap() = None;
        Batch {
            w,
            scope,
            calls: vec![],
            mini_swe: w.conv.lock().unwrap().mini_swe,
            started: vec![],
            running: vec![],
            results: vec![],
            stopped: Arc::default(),
            done_tx,
            done_rx,
            dirty: false,
            changes: 0,
            shown: String::new(),
        }
    }

    /// Changes whenever a call comes in, starts or ends.
    pub fn generation(&self) -> u64 {
        self.changes
    }

    /// The calls running now (started, with no result yet), as the status
    /// line names them. Not ASK: it runs on its own, and says it waits for
    /// the user's answer.
    pub fn running_names(&self) -> Vec<String> {
        (0..self.calls.len())
            .filter(|&i| self.started[i] && self.results[i].is_none())
            .filter(|&i| self.calls[i]["name"] != "ASK")
            .map(|i| crate::transcript::shown(&self.calls[i]))
            .collect()
    }

    /// What the status line was last set to here.
    pub fn shown(&self) -> &str {
        &self.shown
    }

    /// Puts `status` on the status line when it says something new (what
    /// the reply or its calls are doing changed), or when `force`; a status
    /// something else set meanwhile (a call waiting for permission) stays
    /// until then.
    pub fn show(&mut self, l: &mut Live, status: String, force: bool) {
        if force || status != self.shown {
            l.status = status.clone();
            self.shown = status;
        }
    }

    /// A call that has streamed in whole.
    pub fn add(&mut self, call: Value) {
        self.calls.push(call);
        self.dirty = true;
        self.changes += 1;
        self.started.push(false);
        self.running.push(None);
        self.results.push(None);
    }

    /// A call that ran already, with its result (`result`, a `tool_result`
    /// block): it counts as done, and its result joins the transcript with
    /// the others.
    pub fn provided(&mut self, call: Value, result: Value) {
        self.calls.push(call);
        self.dirty = true;
        self.changes += 1;
        self.started.push(true);
        self.running.push(None);
        // The caller holds `live` locked (a reply's events are applied
        // under it) and keeps the result with the reply's early ones
        // (`Live::early`); delivering it here would lock `live` again.
        self.results.push(Some(result));
    }

    pub fn any_started(&self) -> bool {
        self.started.iter().any(|&s| s)
    }

    /// An ASK running alongside the reply (`asks_alongside`) has no result
    /// yet: the reply ended before it ran, or while it runs.
    pub fn asks_unsettled(&self) -> bool {
        self.calls
            .iter()
            .zip(&self.results)
            .any(|(c, r)| r.is_none() && asks_alongside(c))
    }

    /// Marks the batch as interrupted by the user so unstarted calls do not
    /// run and `finish` reports that the turn was stopped.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    /// A reply cut short: its blocks up to the last call that started (the
    /// ones after it, and any not whole, dropped).
    pub fn kept(&self, blocks: Vec<Value>) -> Vec<Value> {
        let started: Vec<&Value> = self
            .calls
            .iter()
            .zip(&self.started)
            .filter(|(_, s)| **s)
            .map(|(c, _)| &c["id"])
            .collect();
        let last = blocks
            .iter()
            .rposition(|b| oak::is_call(b) && started.contains(&&b["id"]));
        let mut kept: Vec<Value> = blocks
            .into_iter()
            .take(last.map_or(0, |i| i + 1))
            .filter(|b| b.get("_oak_partial").is_none())
            .collect();
        // A call that started has its input as it ran.
        for b in &mut kept {
            if let Some(c) = self
                .calls
                .iter()
                .find(|c| oak::is_call(b) && c["id"] == b["id"])
            {
                *b = c.clone();
            }
        }
        kept
    }

    /// Takes in the calls that are done, then starts those that may start
    /// now: those whose calls they wait for (`waits_for`) are done (`last`:
    /// the reply is complete, so all may; otherwise not ASK, nor a call
    /// whose input didn't parse). Once the user sent a message, none
    /// start, and at the end the rest are not run; nor are they when the
    /// reply was cut short (`stop`).
    pub fn pump(&mut self, last: bool, stop: &str) {
        while let Ok(i) = self.done_rx.try_recv() {
            self.reap(i);
        }
        if !std::mem::take(&mut self.dirty) && !last {
            return;
        }
        let stopped = self.stopped.load(Ordering::SeqCst);
        for (i, deps) in waits_for(&self.calls).into_iter().enumerate() {
            if self.started[i] {
                continue;
            }
            if last && (stopped || stop == CUT_SHORT) {
                let why = if stopped {
                    "Not run: the user sent a message."
                } else {
                    "Not run: the reply was cut short before this call started."
                };
                // A Fast BROWSER or WINDOW plan may have started as it streamed in.
                let call_id = self.calls[i]["id"].as_str().unwrap_or("");
                let browser_started = crate::browser::fast::cancel(call_id);
                #[cfg(any(windows, target_os = "linux"))]
                let window_started = crate::window_tool::cancel(call_id);
                #[cfg(not(any(windows, target_os = "linux")))]
                let window_started = false;
                let why = if browser_started || window_started {
                    format!("{why} (Its first commands had already run as they streamed in: look to see where it got to.)")
                } else {
                    why.to_string()
                };
                self.results[i] = Some(self.w.not_run(&self.calls[i], &why));
                self.started[i] = true;
            } else if !stopped
                && (last || (!self.mini_swe && early_ok(&self.calls[i])))
                && deps.iter().all(|&j| self.results[j].is_some())
            {
                if self.mini_swe && self.calls.len() != 1 && mini_swe::is_submission(&self.calls[i]) {
                    self.results[i] = Some(mini_swe::error_result(&self.calls[i], "The submission command must be the only tool call in the reply."));
                    self.started[i] = true;
                } else {
                    self.start(i, stop);
                }
            }
        }
        // The reply is in: the status line names the calls still running
        // (those that started while it streamed in too). While it streams,
        // the reply sets it (`Streaming::refresh`).
        if last {
            let names = self.running_names();
            if !names.is_empty() {
                let w = self.w;
                w.set(|l| self.show(l, format!("Running {}", names.join(", ")), false));
            }
        }
    }

    fn start(&mut self, i: usize, stop: &str) {
        let (w, call, stop, stopped, done) = (
            self.w,
            self.calls[i].clone(),
            stop.to_string(),
            self.stopped.clone(),
            self.done_tx.clone(),
        );
        self.started[i] = true;
        self.changes += 1;
        self.running[i] = Some(self.scope.spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                w.run_traced(&call, &stop, &stopped)
            }))
            .unwrap_or_else(|_| {
                result_block(
                    &call,
                    json!("The tool failed unexpectedly (Oak caught a crash)."),
                    true,
                )
            });
            // (A Quick snippet's call carries what came in meanwhile.)
            let r = w.with_arrivals(r);
            w.deliver(r.clone());
            // A Quick turn may be waiting for it (a call of Quick's snippet).
            crate::quick::turn::ran(&r);
            let _ = done.send(i);
            r
        }));
    }

    fn reap(&mut self, i: usize) {
        self.dirty = true;
        self.changes += 1;
        if let Some(h) = self.running[i].take() {
            self.results[i] = h.join().ok();
        }
    }

    /// The reply is complete (and in the transcript): `calls` are its tool
    /// calls (those not yet in the batch join it). Runs them all, then puts
    /// their results in the calls' order (the API pairs them by ID, but the
    /// transcript reads better this way). True when the user sent a message.
    pub fn finish(mut self, calls: &[Value], stop: &str) -> bool {
        for c in calls {
            if !self.calls.iter().any(|b| b["id"] == c["id"]) {
                self.add(c.clone());
            }
        }
        self.w.release_early();
        loop {
            self.pump(true, stop);
            if self.results.iter().all(Option::is_some) {
                break;
            }
            match self.done_rx.recv() {
                Ok(i) => self.reap(i),
                Err(_) => break,
            }
        }
        let ordered: Vec<Value> = std::mem::take(&mut self.results)
            .into_iter()
            .flatten()
            .collect();
        let mut c = self.w.conv.lock().unwrap();
        if let Some(last) = c.messages.last_mut().filter(|m| m["role"] == "user") {
            let ids: Vec<&Value> = ordered.iter().map(|r| &r["call_id"]).collect();
            let others: Vec<Value> = last["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| !(b["type"] == "tool_result" && ids.contains(&&b["call_id"])))
                .cloned()
                .collect();
            last["content"] = Value::Array(ordered.iter().cloned().chain(others).collect());
            c.save();
        }
        drop(c);
        self.w.absorb_own_changes(&self.calls);
        self.w.ctx.request_repaint();
        self.stopped.load(Ordering::SeqCst)
    }
}

/// Whether a call runs a command or code that may change files.
fn runs_commands(call: &Value) -> bool {
    matches!(call["name"].as_str(), Some("EXECUTE" | "TASK_NEW" | "REPL" | mini_swe::TOOL))
        || (call["name"] == "TASK" && call["input"]["action"] == "new")
}

/// Results held for a reply that never made it to the transcript go to it
/// anyway (rather than being lost).
impl Drop for Batch<'_, '_> {
    fn drop(&mut self) {
        self.w.release_early();
    }
}

/// Whether a call may start while its reply still streams in: not ASK
/// (the user is asked once the reply is done), nor one whose input didn't
/// parse (the reply's end says why).
fn early_ok(call: &Value) -> bool {
    (call["name"] != "ASK" || asks_alongside(call)) && call.get("_oak_raw").is_none()
}

/// An ASK that runs alongside the reply's other calls, as soon as it is
/// in: the decision cards Quick wrote mid-turn during a goal
/// (`quick::ASK_NOW_CALL`). It returns at once, and Quick's turn goes on,
/// its calls with it, so it neither waits for them nor holds them.
pub fn asks_alongside(call: &Value) -> bool {
    call["name"] == "ASK"
        && call["id"]
            .as_str()
            .is_some_and(|id| id.starts_with(crate::quick::ASK_NOW_CALL))
}

/// For each of a reply's tool calls, the calls before it that it waits
/// for. A call that only reads (`tools::read_only`) runs at the same time
/// as the other read-only calls around it, but never crosses a call that
/// changes something: it waits for every earlier one, and every later one
/// waits for it. Every other call runs on its own: it waits for all the
/// calls before it, and all the calls after it wait for it. So the calls
/// of a reply take effect in the order they were made. (A Quick decision
/// card that runs alongside the reply, `asks_alongside`, runs at once and
/// holds nothing up.)
pub fn waits_for(calls: &[Value]) -> Vec<Vec<usize>> {
    let aside: Vec<bool> = calls.iter().map(asks_alongside).collect();
    let own: Vec<bool> = calls
        .iter()
        .zip(&aside)
        .map(|(c, &a)| !a && !tools::read_only(c["name"].as_str().unwrap_or(""), &c["input"]))
        .collect();
    (0..calls.len())
        .map(|i| {
            if aside[i] {
                vec![]
            } else if own[i] {
                (0..i).collect()
            } else {
                (0..i).filter(|&j| own[j]).collect()
            }
        })
        .collect()
}
