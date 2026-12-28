//! Antigravity's harness for its Gemini models, run (`antigravity::agy`
//! has its prompts, declarations and words): a conversation on one gets
//! agy's system prompt and tools, its messages as agy sends them
//! (`messages`), and its tool calls run as agy runs them, results worded
//! as agy's (`Worker::agy_call`): stamped with when they ran, long ones cut
//! with the whole in a file, background tasks with agy's ids, and their
//! news as agy's system messages.

use super::*;
use crate::antigravity::{agy, native, side};
use agy::{Role, SubKind, TOOL_ERROR};
use std::collections::HashMap;

/// Whether conversation `c` goes through agy's harness: a coding
/// conversation on a Gemini model through Antigravity.
pub(crate) fn on(c: &Conversation) -> bool {
    c.provider() == api::Provider::Antigravity && native::on(&c.model) && !c.chat && !c.code_mode && !c.mini_swe && c.mix.is_none()
}

/// Whether `model` on `provider` runs on agy's harness (as `on`, in a
/// conversation of none of Oak's own modes).
pub(crate) fn harness_model(provider: api::Provider, model: &str) -> bool {
    provider == api::Provider::Antigravity && native::on(model)
}

/// Why an agent `parent` starts (or switches) can't run on `model`: agy's
/// harness runs an agent only under a parent on it (its subagents, workflow
/// agents and swarm workers), not under Oak's (AGENT, Oak's swarm).
pub(crate) fn refuses_sub(parent: &Conversation, provider: api::Provider, model: &str) -> Option<String> {
    (!on(parent) && harness_model(provider, model)).then(|| {
        format!("{model} runs on Antigravity's own harness, which an agent can only run on under a parent on it too: pick another model.")
    })
}

/// Why `c` can't run on `model`: it is an agent Oak's harness started
/// (agy's own agents have their roles), so it can't run on agy's.
pub(crate) fn refuses_model(c: &Conversation, provider: api::Provider, model: &str) -> Option<String> {
    (c.parent.is_some() && c.agy.role == Role::Main && harness_model(provider, model)).then(|| {
        format!("{model} runs on Antigravity's own harness, which this agent can't run on: its parent isn't on that harness. Pick another model.")
    })
}

/// `c`'s agy conversation id.
pub(crate) fn conv_id(c: &Conversation) -> String {
    agy::conv_id(&c.id)
}

/// The longest tool output agy sends whole (bytes).
const MAX_OUTPUT: usize = 10_240;

/// What a call gave.
enum Out {
    /// Its text: stamped with when it ran, cut if long.
    Text(String),
    /// Its text and images (inlineData parts go with it).
    Image(String, Vec<Value>),
    /// As it is (a call that went to the background).
    Bare(String),
    /// Its error.
    Err(String),
}

fn ok(s: impl Into<String>) -> Out {
    Out::Text(s.into())
}

fn err(s: impl Into<String>) -> Out {
    Out::Err(s.into())
}

/// A command's output as agy reads it from its terminal: lines end `\r\n`.
fn pty(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).replace("\r\n", "\n").replace('\n', "\r\n")
}

/// How run_command words a command that exited.
fn command_result(code: i32, out: &str) -> String {
    if out.is_empty() {
        format!("Command exited with code {code}.\n\nNo output from the command.")
    } else {
        format!("Command exited with code {code}.\n\nCommand output:\n{out}")
    }
}

/// `text` cut as agy cuts long output: the whole goes to `file`, the
/// model gets its head and tail with a note.
fn truncate(text: &str, file: &Path) -> String {
    if text.len() <= MAX_OUTPUT {
        return text.to_string();
    }
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(file, text);
    let prefix = format!(
        "The tool's output was truncated due to being too long. You can find the full output in a file at {}.\n\nHere is a preview with the middle of the output truncated:\n",
        agy::file_uri(file)
    );
    let total = text.len();
    let marker = |cut: usize| format!("\n<truncated {cut} of {total} bytes from the middle of the output>\n");
    let mut half = MAX_OUTPUT.saturating_sub(prefix.len() + marker(total).len()) / 2;
    // (Once more with the marker's own length: its number is shorter.)
    half = MAX_OUTPUT.saturating_sub(prefix.len() + marker(total - 2 * half).len()) / 2;
    let mut a = half.min(total);
    while !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = total - half.min(total);
    while !text.is_char_boundary(b) {
        b += 1;
    }
    format!("{prefix}{}{}{}", &text[..a], marker(total - a - (total - b)), &text[b..])
}

impl Worker {
    /// `c`'s agy id, folder and the brain folder.
    fn agy_ids(&self) -> (String, PathBuf, PathBuf) {
        let c = self.conv.lock().unwrap();
        let id = conv_id(&c);
        (id.clone(), c.folder.clone(), agy::brain(&id))
    }

    /// Runs a call Gemini made with one of agy's tools (`native::KEY`).
    pub(super) fn agy_call(&self, call: &Value) -> (Value, bool) {
        let input = &call["input"];
        let name = input[native::KEY]["name"].as_str().unwrap_or("").to_string();
        let args = input[native::KEY]["args"].clone();
        if let Some(e) = self.tool_blocked(native::permission_name(&name)) {
            return (result_block(call, json!(format!("{TOOL_ERROR}{e}")), true), false);
        }
        let call_id = call["id"].as_str().unwrap_or("").to_string();
        let start = api::now_ms();
        let step = self.agy_step(&call_id);
        let (out, interrupted) = self.agy_run(&call_id, &name, &args, step);
        let stamp = |t: &str| format!("Created At: {}\nCompleted At: {}\n{t}", agy::local_time(start), agy::local_time(api::now_ms()));
        let (id, ..) = self.agy_ids();
        let long = agy::brain(&id).join(".system_generated").join("steps").join(step.to_string()).join("output.txt");
        let (content, is_error) = match out {
            Out::Text(t) => (json!(truncate(&stamp(&t), &long)), false),
            Out::Bare(t) => (json!(t), false),
            Out::Image(t, images) => {
                let mut v = vec![oak::text(&stamp(&t))];
                v.extend(images);
                (json!(v), false)
            }
            Out::Err(e) => (json!(format!("{TOOL_ERROR}{e}")), true),
        };
        if !is_error
            && let Some((oak_name, oak_input)) = native::to_oak(&name, &args).filter(|(n, _)| n.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
        {
            self.track(&oak_name, &oak_input);
        }
        (result_block(call, content, is_error), interrupted)
    }

    /// The step of agy's trajectory call `call_id` is: where its result
    /// stands among the turns (each system message a step of its own), as
    /// agy numbers them for its task ids and long outputs.
    fn agy_step(&self, call_id: &str) -> usize {
        let mut c = self.conv.lock().unwrap();
        let cut = c.rolling.base();
        c.messages.load_from(cut);
        let msgs = &c.messages[cut..];
        let found = msgs.iter().enumerate().rev().find_map(|(k, m)| {
            let calls = m["content"].as_array()?;
            let i = calls.iter().filter(|b| oak::is_call(b)).position(|b| b["id"] == call_id)?;
            Some((k, i))
        });
        let (k, i) = found.unwrap_or((msgs.len().saturating_sub(1), 0));
        let upto = &msgs[..(k + 1).min(msgs.len())];
        let embedded = upto
            .iter()
            .filter(|m| m["role"] == "user")
            .filter_map(|m| m["content"].as_array())
            .filter(|b| b.iter().any(|b| b["type"] == "tool_result"))
            .flat_map(|b| b.iter())
            .filter(|b| b["text"].as_str().is_some_and(agy::is_system_message))
            .count();
        let contents = crate::antigravity::agy_contents(upto, "gemini");
        contents.len() + usize::from(cut > 0) + embedded + i
    }

    fn agy_run(&self, call_id: &str, name: &str, args: &Value, step: usize) -> (Out, bool) {
        let (_, folder, _) = self.agy_ids();
        let s = |k: &str| args[k].as_str().unwrap_or("");
        let out = match name {
            "read_file" => self.agy_read(&folder, args),
            "write_file" => agy_write(&folder, args),
            "edit_file" => agy_edit(&folder, args),
            "run_command" => return self.agy_command(call_id, args, step),
            "manage_task" => self.agy_manage_task(args),
            "update_steps" => {
                self.conv.lock().unwrap().agy.steps = args["steps"].clone();
                ok("OK")
            }
            "schedule" => self.agy_schedule(args, step),
            "ask_question" => return self.agy_ask(args),
            "search_web" => {
                let (conv, model) = {
                    let c = self.conv.lock().unwrap();
                    (c.id.clone(), c.model.clone())
                };
                let (q, d) = (s("query").to_string(), args["domain"].as_str().map(str::to_string));
                if q.trim().is_empty() {
                    return (err("query is required"), false);
                }
                let (r, interrupted) = self.abandonable("Search", move || side::search(&conv, &model, &q, d.as_deref()));
                return (r.map_or_else(Out::Err, Out::Text), interrupted);
            }
            "generate_image" => return self.agy_image(args),
            "send_message" => self.agy_send(s("Recipient"), s("Message")),
            "define_subagent" => self.agy_define(args),
            "invoke_subagent" => self.agy_invoke(args),
            "manage_subagents" => self.agy_manage_subagents(args),
            "run_workflow" => return self.agy_workflow(args, step),
            "finish" => self.agy_finish(args),
            "swarm" | "post_message" | "read_board" | "swarm_wait" => return self.agy_swarm(name, args),
            _ => err(format!("unknown tool {name}")),
        };
        (out, false)
    }

    // ------------------------------------------------------------ files

    fn agy_read(&self, folder: &Path, args: &Value) -> Out {
        let path = tools::resolve(folder, args["Path"].as_str().unwrap_or(""));
        if path.is_dir() {
            return err("path is a directory, not a file");
        }
        let Ok(bytes) = std::fs::read(&path) else { return err("file does not exist") };
        if let Some(mime) = media_type(&path) {
            use base64::Engine;
            let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
            return Out::Image(format!("Showing binary file of type {mime}"), vec![json!({"type": "image", "media_type": mime, "data": data})]);
        }
        let text = String::from_utf8_lossy(&bytes);
        let n = text.split_inclusive('\n').count();
        if n == 0 {
            return ok("File is empty.");
        }
        let start = native::int(&args["StartLine"]).unwrap_or(1).max(1) as usize;
        if start > n {
            return err(format!("StartLine {start} is beyond the end of the file ({n} lines)"));
        }
        let end = native::int(&args["EndLine"]).map_or(n, |e| e as usize).clamp(start, n).min(start + native::READ_LINES as usize - 1);
        let skip = native::int(&args["ByteOffset"]).unwrap_or(0) as usize;
        let mut body = String::new();
        let mut last = start - 1;
        let mut budget = 46_080usize;
        for (i, line) in text.split_inclusive('\n').skip(start - 1).take(end - start + 1).enumerate() {
            let shown = format!("{}: {}\n", start + i, line.trim_end_matches(['\n', '\r']));
            if i == 0 && skip > 0 {
                let s = shown.get(skip.min(shown.len())..).unwrap_or("");
                body.push_str(s);
            } else {
                if shown.len() > budget {
                    break;
                }
                body.push_str(&shown);
            }
            budget = budget.saturating_sub(shown.len());
            last = start + i;
        }
        let mut out = format!("Showing lines {start}-{last} of {n}\n{}", body.trim_end_matches('\n'));
        if last == n && !text.ends_with('\n') {
            out.push_str("\n(no newline at end of file)");
        }
        ok(out)
    }

    // ------------------------------------------------------------ commands

    /// The environment agy's commands run with.
    fn agy_env(&self) -> Vec<(String, String)> {
        let (id, ..) = self.agy_ids();
        vec![
            ("ANTIGRAVITY_AGENT".into(), "1".into()),
            ("ANTIGRAVITY_APP_DATA_DIR".into(), agy::app_dir().display().to_string()),
            ("ANTIGRAVITY_CONVERSATION_ID".into(), id),
            ("GIT_EDITOR".into(), "false".into()),
        ]
    }

    /// A task's log file, for step `step`.
    fn agy_task_log(&self, step: usize) -> (String, PathBuf) {
        let (id, _, brain) = self.agy_ids();
        (format!("{id}/task-{step}"), brain.join(".system_generated").join("tasks").join(format!("task-{step}.log")))
    }

    /// Tells the model `content` as agy does, from `sender`: with its next
    /// request (it wakes if idle).
    fn agy_notifier(&self) -> Notifier {
        let (live, wake, ctx) = (Arc::downgrade(&self.live), self.wake.clone(), self.ctx.clone());
        Arc::new(move |sender: &str, low: bool, content: &str| {
            let Some(live) = live.upgrade() else { return };
            live.lock().unwrap().notes.push((u64::MAX, agy::message(api::now_ms(), sender, low, content)));
            let _ = wake.send(());
            ctx.request_repaint();
        })
    }

    /// Whether task `id` is over (cancelled or done).
    fn agy_task_done(conv: &Weak<store::Shared>, id: &str) -> bool {
        let Some(conv) = conv.upgrade() else { return true };
        let c = conv.lock().unwrap();
        c.agy.tasks.iter().find(|t| t.id == id).is_none_or(|t| t.done)
    }

    fn agy_set_done(conv: &Weak<store::Shared>, id: &str) -> bool {
        let Some(conv) = conv.upgrade() else { return false };
        let mut c = conv.lock().unwrap();
        let Some(t) = c.agy.tasks.iter_mut().find(|t| t.id == id && !t.done) else { return false };
        t.done = true;
        c.save();
        true
    }

    fn agy_command(&self, call_id: &str, args: &Value, step: usize) -> (Out, bool) {
        let cmd = args["CommandLine"].as_str().unwrap_or("").to_string();
        if cmd.trim().is_empty() {
            return (err("CommandLine is required"), false);
        }
        let (_, folder, _) = self.agy_ids();
        let wait = Duration::from_millis(native::int(&args["WaitMsBeforeAsync"]).unwrap_or(5_000).clamp(500, 10_000));
        if let Err(e) = crate::guard::check(&cmd, &folder) {
            return (err(e), false);
        }
        let (task_id, log) = self.agy_task_log(step);
        let opts = tasks::Opts { env: self.agy_env(), log: Some(log.clone()), stdin: true };
        let p = match tasks::spawn_with(&cmd, &folder, opts) {
            Ok(p) => p,
            Err(e) => return (err(e), false),
        };
        let _streaming = tasks::Streaming::new(call_id, &p);
        let t = Instant::now();
        let mut interrupted = false;
        loop {
            if let Some(code) = p.exit() {
                return (ok(command_result(code, &pty(&p.raw_output()))), false);
            }
            if self.ultra() {
                p.kill();
                return (err("Tool execution was canceled"), true);
            }
            if self.interrupted() {
                interrupted = true;
                break;
            }
            if t.elapsed() >= wait {
                break;
            }
            p.wait_exit(Duration::from_millis(50).min(wait.saturating_sub(t.elapsed()).max(Duration::from_millis(1))));
        }
        // Still running: a background task from here.
        let summary = args["toolSummary"].as_str().unwrap_or("").to_string();
        let oak_id = self.alloc_task_id();
        self.tasks.add(oak_id, p.clone(), &summary);
        let uri = agy::file_uri(&log);
        {
            let mut c = self.conv.lock().unwrap();
            c.agy.tasks.push(agy::Task { id: task_id.clone(), oak: oak_id, tool: "run_command".into(), summary, description: cmd.clone(), start_ms: api::now_ms(), log: log.clone(), done: false });
            c.save();
        }
        let notify = self.agy_notifier();
        let conv = Arc::downgrade(&self.conv);
        let (id2, uri2, p2) = (task_id.clone(), uri.clone(), Arc::downgrade(&p));
        let (tasks, conv2) = (Arc::downgrade(&self.tasks), conv.clone());
        p.on_exit(Box::new(move || {
            let Some(p) = p2.upgrade() else { return };
            if !Worker::agy_set_done(&conv2, &id2) {
                return; // cancelled: told already
            }
            let result = command_result(p.exit().unwrap_or(-1), &pty(&p.raw_output()));
            notify(&id2, false, &format!("Task id \"{id2}\" finished with result:\n{result}\nLog: {uri2}"));
            if let Some(t) = tasks.upgrade() {
                t.retire(oak_id, &p);
                t.remove(oak_id);
            }
        }));
        if let Some(secs) = native::int(&args["NotificationTimeoutSeconds"]).filter(|s| *s > 0) {
            let notify = self.agy_notifier();
            let (id3, cmd3) = (task_id.clone(), cmd.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(secs));
                if !Worker::agy_task_done(&conv, &id3) {
                    notify(&id3, false, &format!("Background command is still running after {secs}s: {cmd3}"));
                }
            });
        }
        let so_far = pty(&p.raw_output());
        let mut text = format!("Tool is running as a background task with task id: {task_id}\nTask logs are available at: {uri}");
        if !so_far.is_empty() {
            text.push_str(&format!("\nLog output:\n{so_far}"));
        }
        (Out::Bare(text), interrupted)
    }

    fn agy_manage_task(&self, args: &Value) -> Out {
        let action = args["Action"].as_str().unwrap_or("");
        let (conv, ..) = self.agy_ids();
        if action == "list" {
            let c = self.conv.lock().unwrap();
            let running: Vec<Value> = c
                .agy
                .tasks
                .iter()
                .filter(|t| !t.done)
                .map(|t| {
                    json!({"taskId": t.id, "toolName": t.tool, "toolSummary": t.summary, "description": t.description, "startTime": agy::utc_time(t.start_ms), "logUri": agy::file_uri(&t.log)})
                })
                .collect();
            if running.is_empty() {
                return ok("You have no background tasks currently running.");
            }
            return ok(format!("You have {} background task(s) currently running:\n{}", running.len(), Value::Array(running)));
        }
        let id = args["TaskId"].as_str().unwrap_or("").trim().to_string();
        let valid = id.split_once("/task-").is_some_and(|(c, n)| c.len() == 36 && !n.is_empty() && n.chars().all(|d| d.is_ascii_digit()));
        if !valid {
            return err(format!("invalid task ID format: {}", json!(id)));
        }
        let task = self.conv.lock().unwrap().agy.tasks.iter().find(|t| t.id == id).cloned();
        let Some(task) = task.filter(|t| id.starts_with(&conv) || !t.id.is_empty()) else { return err(format!("task {} not found", json!(id))) };
        let proc = (task.oak != 0).then(|| self.tasks.get(task.oak)).flatten();
        match action {
            "status" => {
                let status = if !task.done { "RUNNING" } else if proc.as_ref().is_some_and(|p| p.exit().is_some()) || task.tool != "run_command" { "COMPLETED" } else { "CANCELED" };
                let mut out = format!("Task: {id}\nStatus: {status}\nLog: {}\n", agy::file_uri(&task.log));
                let raw = std::fs::read(&task.log).unwrap_or_default();
                if !raw.is_empty() {
                    let text = pty(&raw);
                    let tail = if text.len() > 8_000 {
                        let mut i = text.len() - 8_000;
                        while !text.is_char_boundary(i) {
                            i += 1;
                        }
                        &text[i..]
                    } else {
                        &text[..]
                    };
                    let ago = std::fs::metadata(&task.log).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).unwrap_or_default();
                    out.push_str(&format!("Log output:\n{tail}\n\nLast progress: {} ago\n", agy::go_duration(ago.as_millis() as i64)));
                }
                ok(out)
            }
            "send_input" => {
                let Some(p) = proc.filter(|_| !task.done) else { return err(format!("task {} is not running", json!(id))) };
                match p.send_input(args["Input"].as_str().unwrap_or("")) {
                    Ok(()) => ok(format!("Input sent to task {}.", json!(id))),
                    Err(e) => err(e),
                }
            }
            "kill" => {
                if task.done {
                    return err(format!("task {} is not running", json!(id)));
                }
                Worker::agy_set_done(&Arc::downgrade(&self.conv), &id);
                if let Some(p) = proc {
                    p.kill();
                    self.mark_reported(task.oak);
                    self.tasks.retire(task.oak, &p);
                    self.tasks.remove(task.oak);
                }
                self.agy_notifier()(&id, true, &format!("Task id {} was canceled with result:\nTool execution was canceled\nLog: {}", json!(id), agy::file_uri(&task.log)));
                ok(format!("Task {} cancelled.", json!(id)))
            }
            _ => err(format!("unknown action {}", json!(action))),
        }
    }

    // ------------------------------------------------------------ schedule

    fn agy_schedule(&self, args: &Value, step: usize) -> Out {
        let prompt = args["Prompt"].as_str().unwrap_or("").to_string();
        if prompt.trim().is_empty() {
            return err("Prompt is required");
        }
        let secs = native::int(&args["DurationSeconds"]);
        let cron = args["CronExpression"].as_str().filter(|c| !c.trim().is_empty()).map(str::to_string);
        let cron = match (secs, cron) {
            (Some(_), Some(_)) => return err("DurationSeconds and CronExpression are mutually exclusive"),
            (None, None) => return err("one of DurationSeconds or CronExpression is required"),
            (_, Some(c)) => match Cron::parse(&c) {
                Ok(c) => Some(c),
                Err(e) => return err(e),
            },
            _ => None,
        };
        let (task_id, log) = self.agy_task_log(step);
        if let Some(d) = log.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&log, "");
        {
            let mut c = self.conv.lock().unwrap();
            let description = prompt.clone();
            c.agy.tasks.push(agy::Task { id: task_id.clone(), oak: 0, tool: "schedule".into(), summary: String::new(), description, start_ms: api::now_ms(), log: log.clone(), done: false });
            c.save();
        }
        let notify = self.agy_notifier();
        let conv = Arc::downgrade(&self.conv);
        let condition = args["TimerCondition"].as_str().unwrap_or("never").to_string();
        let max = native::int(&args["MaxIterations"]).unwrap_or(0);
        let live = Arc::downgrade(&self.live);
        let id = task_id.clone();
        std::thread::spawn(move || {
            let fire = |n: u64| {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&log) {
                    let _ = writeln!(f, "{} fired ({n})", agy::utc_time(api::now_ms()));
                }
                notify(&id, false, &prompt);
            };
            match (secs, cron) {
                (Some(s), _) => {
                    let until = Instant::now() + Duration::from_secs(s);
                    let seen = live.upgrade().map_or(0, |l| l.lock().unwrap().notes.len());
                    while Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(500));
                        if Worker::agy_task_done(&conv, &id) {
                            return;
                        }
                        // A message the timer waits for ends it early.
                        if condition != "never" && let Some(l) = live.upgrade() {
                            let l = l.lock().unwrap();
                            let came = l.notes.iter().skip(seen).any(|(_, t)| condition == "any" || t.contains(&format!("sender={condition} ")));
                            if came {
                                drop(l);
                                Worker::agy_set_done(&conv, &id);
                                return;
                            }
                        }
                    }
                    if Worker::agy_set_done(&conv, &id) {
                        fire(1);
                    }
                }
                (None, Some(cron)) => {
                    let mut n = 0;
                    let mut last_minute = -1i64;
                    loop {
                        std::thread::sleep(Duration::from_millis(1_000));
                        if Worker::agy_task_done(&conv, &id) {
                            return;
                        }
                        let now = chrono::Local::now();
                        let minute = now.timestamp() / 60;
                        if minute != last_minute && cron.matches(&now) {
                            last_minute = minute;
                            n += 1;
                            fire(n);
                            if max > 0 && n >= max {
                                Worker::agy_set_done(&conv, &id);
                                return;
                            }
                        }
                    }
                }
                _ => {}
            }
        });
        Out::Bare(format!("Tool is running as a background task with task id: {task_id}\nTask logs are available at: {}", agy::file_uri(&self.agy_task_log(step).1)))
    }

    // ------------------------------------------------------------ ask

    fn agy_ask(&self, args: &Value) -> (Out, bool) {
        let qs: Vec<Value> = args["questions"].as_array().into_iter().flatten().map(|q| json!({"question": q["question"], "options": q["options"], "multiple": q["is_multi_select"] == true})).collect();
        let ask = match Ask::new(&json!({"questions": qs})) {
            Ok(a) => a,
            Err(e) => return (err(e), false),
        };
        self.set(|l| {
            l.ask = Some(ask);
            l.status = "Waiting for your answer".into();
        });
        let _waiting = Running::new(&self.live, true);
        loop {
            if self.stopping() {
                self.set(|l| l.ask = None);
                return (err("Tool execution was canceled"), true);
            }
            {
                let mut l = self.live.lock().unwrap();
                let done = l.ask.as_ref().is_some_and(|a| a.sent || a.skipped);
                if done {
                    let a = l.ask.take().unwrap();
                    drop(l);
                    self.ctx.request_repaint();
                    let lines: Vec<String> = (0..a.questions.len())
                        .map(|i| {
                            if a.skipped {
                                return format!("A{}: User Skipped", i + 1);
                            }
                            let mut picks: Vec<String> = a.questions[i].options.iter().zip(&a.picked[i]).filter(|(_, p)| **p).map(|(o, _)| o.clone()).collect();
                            let (other, on) = &a.other[i];
                            if *on && !other.trim().is_empty() {
                                picks.push(other.trim().to_string());
                            }
                            format!("A{}: {}", i + 1, picks.join(", "))
                        })
                        .collect();
                    return (ok(lines.join("\n")), false);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    // ------------------------------------------------------------ images

    fn agy_image(&self, args: &Value) -> (Out, bool) {
        let prompt = args["Prompt"].as_str().unwrap_or("").to_string();
        let name: String = args["ImageName"].as_str().unwrap_or("image").chars().map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
        let (conv, model, folder, root) = {
            let c = self.conv.lock().unwrap();
            (c.id.clone(), c.model.clone(), c.folder.clone(), agy_root(&c))
        };
        let mut inputs = vec![];
        for p in args["ImagePaths"].as_array().into_iter().flatten().filter_map(|p| p.as_str()) {
            let path = tools::resolve(&folder, p);
            let Ok(bytes) = std::fs::read(&path) else { return (err(format!("could not read image {p}")), false) };
            use base64::Engine;
            inputs.push((media_type(&path).unwrap_or("image/png").to_string(), base64::engine::general_purpose::STANDARD.encode(bytes)));
        }
        let aspect = args["AspectRatio"].as_str().map(str::to_string);
        let (r, interrupted) = self.abandonable("Image generation", move || side::image(&conv, &model, &prompt, aspect.as_deref(), &inputs));
        let (mime, data) = match r {
            Ok(x) => x,
            Err(e) => return (err(e), interrupted),
        };
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD.decode(&data).unwrap_or_default();
        let ext = if mime.contains("png") { "png" } else { "jpg" };
        let path = agy::brain(&root).join(format!("{name}_{}.{ext}", api::now_ms()));
        let _ = std::fs::create_dir_all(agy::brain(&root));
        if let Err(e) = std::fs::write(&path, bytes) {
            return (err(e.to_string()), interrupted);
        }
        (Out::Image(format!("Generated image is saved at {}.", path.display()), vec![json!({"type": "image", "media_type": mime, "data": data})]), interrupted)
    }
}

/// The agy id of the conversation at the root of `c`'s agents.
fn agy_root(c: &Conversation) -> String {
    let mut id = c.id.clone();
    let mut parent = c.parent.clone();
    while let Some(p) = parent {
        id = p.clone();
        parent = find_session(&p).and_then(|s| s.conv.lock().unwrap().parent.clone());
    }
    agy::conv_id(&id)
}

/// The media type of an image agy shows as one (by its extension).
fn media_type(p: &Path) -> Option<&'static str> {
    let ext = p.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

fn agy_write(folder: &Path, args: &Value) -> Out {
    let path = tools::resolve(folder, args["Path"].as_str().unwrap_or(""));
    let content = args["Content"].as_str().unwrap_or("");
    let append = args["Append"] == true;
    if path.exists() && !append && args["Overwrite"] != true {
        return err(format!("{} already exists. To overwrite it, retry with Overwrite=true. To edit it, view its contents first and use a code edit tool. Otherwise, choose a different file name", path.display()));
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let r = if append {
        use std::io::Write;
        std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| f.write_all(content.as_bytes()))
    } else {
        std::fs::write(&path, content)
    };
    match r {
        Ok(()) => ok("Created file."),
        Err(e) => err(e.to_string()),
    }
}

fn agy_edit(folder: &Path, args: &Value) -> Out {
    let path = tools::resolve(folder, args["Path"].as_str().unwrap_or(""));
    let Ok(old) = std::fs::read_to_string(&path) else { return err("file does not exist") };
    let edits: Vec<(String, String)> = match args["Edits"].as_array().filter(|e| !e.is_empty()) {
        Some(e) => e.iter().map(|e| (e["Target"].as_str().unwrap_or("").to_string(), e["Replacement"].as_str().unwrap_or("").to_string())).collect(),
        None => vec![(args["Target"].as_str().unwrap_or("").to_string(), args["Replacement"].as_str().unwrap_or("").to_string())],
    };
    let mut text = old;
    let (mut count, mut first_line, mut added, mut removed) = (0usize, usize::MAX, 0usize, 0usize);
    for (target, replacement) in &edits {
        if target.is_empty() || !text.contains(target.as_str()) {
            return err("target content not found in the file; the Target must exactly match existing file text, including whitespace");
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        let mut done = 0usize;
        while let Some(i) = rest.find(target.as_str()) {
            let at = done + i;
            let line = text[..at].matches('\n').count() + 1;
            first_line = first_line.min(line);
            removed += target.matches('\n').count() + 1;
            added += replacement.matches('\n').count() + 1;
            out.push_str(&rest[..i]);
            out.push_str(replacement);
            rest = &rest[i + target.len()..];
            done = at + target.len();
            count += 1;
        }
        out.push_str(rest);
        text = out;
    }
    if let Err(e) = std::fs::write(&path, &text) {
        return err(e.to_string());
    }
    let n = |k: usize, w: &str| format!("{k} {w}{}", if k == 1 { "" } else { "s" });
    if edits.len() > 1 {
        ok(format!("Applied {} edits ({}) in {} (+{added}/-{removed} lines).", edits.len(), n(count, "replacement"), path.display()))
    } else {
        ok(format!("Made {} in {} starting at line {first_line} (+{added}/-{removed} lines).", n(count, "replacement"), path.display()))
    }
}

/// A five-field cron expression (schedule's CronExpression).
struct Cron([Vec<u32>; 5]);

impl Cron {
    fn parse(expr: &str) -> Result<Cron, String> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(format!("invalid cron expression {}: expected 5 fields", json!(expr)));
        }
        let ranges = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 7)];
        let mut out: [Vec<u32>; 5] = Default::default();
        for (k, (f, (lo, hi))) in fields.iter().zip(ranges).enumerate() {
            for part in f.split(',') {
                let (range, step) = match part.split_once('/') {
                    Some((r, s)) => (r, s.parse::<u32>().map_err(|_| format!("invalid cron expression {}", json!(expr)))?.max(1)),
                    None => (part, 1),
                };
                let (a, b) = if range == "*" {
                    (lo, hi)
                } else if let Some((a, b)) = range.split_once('-') {
                    (a.parse().map_err(|_| format!("invalid cron expression {}", json!(expr)))?, b.parse().map_err(|_| format!("invalid cron expression {}", json!(expr)))?)
                } else {
                    let v: u32 = range.parse().map_err(|_| format!("invalid cron expression {}", json!(expr)))?;
                    (v, if part.contains('/') { hi } else { v })
                };
                out[k].extend((a..=b.min(hi)).step_by(step as usize));
            }
        }
        if out[4].contains(&7) {
            out[4].push(0);
        }
        Ok(Cron(out))
    }

    fn matches(&self, t: &chrono::DateTime<chrono::Local>) -> bool {
        use chrono::{Datelike, Timelike};
        let v = [t.minute(), t.hour(), t.day(), t.month(), t.weekday().num_days_from_sunday()];
        self.0.iter().zip(v).all(|(set, x)| set.contains(&x))
    }
}

// ------------------------------------------------------------ requests

/// Notes the model `c` is on as the next message tells it (agy tells the
/// model of a switch with the user's next message): by the index of the
/// last of the user's messages in `raw` (the transcript from the cut).
fn note_model(c: &mut Conversation, raw: &[Value]) {
    if !matches!(c.agy.role, Role::Main | Role::SwarmCoordinator) {
        return;
    }
    let display = agy::display_name(&c.model, &crate::antigravity::runtime_model(&c.model, &c.effort));
    let typed = |m: &Value| m["role"] == "user" && m["content"].as_array().is_some_and(|b| b.iter().any(is_typed));
    if let Some(k) = raw.iter().rposition(typed) {
        let at = c.rolling.base() + k;
        if c.agy.models.last().is_none_or(|(_, d)| *d != display) && !c.agy.models.iter().any(|(i, _)| *i >= at) {
            c.agy.models.push((at, display));
        }
    }
}

/// The messages a request of `c` sends, as agy sends them (`wire` makes
/// its turns of them), for `raw`, the transcript from the summary's cut:
/// Oak's own notes out, the user's messages wrapped as agy wraps them, the
/// summary (if any) first, as agy's.
pub(super) fn messages(c: &Conversation, raw: &[Value]) -> Vec<Value> {
    let cut = c.rolling.base();
    let mut out = Vec::with_capacity(raw.len() + 1);
    let mut calls: std::collections::HashSet<&str> = std::collections::HashSet::new();
    if cut > 0 && let Some((text, at, requests)) = summary_of(c) {
        out.push(json!({"role": "user", "content": [oak::text(&agy::context_summary(&text, at, &requests))]}));
    }
    let workflow = matches!(c.agy.role, Role::Workflow { .. });
    let mut first = cut == 0;
    for (k, m) in raw.iter().enumerate() {
        let blocks = m["content"].as_array();
        if m["role"] != "user" {
            calls.extend(blocks.into_iter().flatten().filter(|b| oak::is_call(b)).filter_map(|b| b["id"].as_str()));
            out.push(m.clone());
            continue;
        }
        let mut content = Vec::new();
        for b in blocks.into_iter().flatten() {
            if b.get("_oak_context").is_some() {
                continue;
            }
            // (A result whose call the summary took in goes with it.)
            if b["type"] == "tool_result" && !b["call_id"].as_str().is_some_and(|id| calls.contains(id)) {
                continue;
            }
            if is_typed(b) {
                let at = b["_oak_at"].as_i64().unwrap_or_else(api::now_ms);
                let text = b["text"].as_str().unwrap_or("");
                let wrapped = if workflow && first { wrap_typed(c, cut + k, &format!("{text}\n\nWhen you are done, call the finish tool with your result."), at) } else { wrap_typed(c, cut + k, text, at) };
                first = false;
                let mut nb = oak::text(&wrapped);
                nb["_oak_at"] = json!(at);
                content.push(nb);
            } else if b["type"] != "text" || b["text"].as_str().is_some_and(agy::is_system_message) {
                content.push(b.clone());
            }
            // (Oak's own notes have no place in agy's conversation.)
        }
        if !content.is_empty() {
            out.push(json!({"role": "user", "content": content}));
        }
    }
    out
}

/// The user's text `text` of message `at_index`, sent at `at`, as agy
/// wraps it (with the model it was sent to, when that changed).
fn wrap_typed(c: &Conversation, at_index: usize, text: &str, at: i64) -> String {
    let change = c.agy.models.iter().position(|(i, _)| *i == at_index).map(|p| (p.checked_sub(1).map(|q| c.agy.models[q].1.as_str()), c.agy.models[p].1.as_str()));
    agy::user_request(text, at, change)
}

/// Whether a user-turn block is the user's own text (wrapped as a
/// request), not a note from Oak or one of agy's system messages.
fn is_typed(b: &Value) -> bool {
    if b["type"] != "text" || b.get("_oak_context").is_some() || b.get("_oak_image_copy").is_some() {
        return false;
    }
    let t = b["text"].as_str().unwrap_or("");
    if agy::is_system_message(t) {
        return false;
    }
    // A /goal the user set goes as they typed it.
    if b.get("_oak_goal").is_some() {
        return t.starts_with("/goal ") || t.starts_with("/swarm ");
    }
    !t.starts_with('<') || !(t.starts_with(NOTE_TAG) || t.starts_with(AGENT_TAG) || t.starts_with(BEAT_TAG) || t.starts_with(super::SCHEDULE_TAG) || t.starts_with(ANSWERS_TAG))
}

/// The summary in force: its text, when it was made, and the user's
/// requests before it.
fn summary_of(c: &Conversation) -> Option<(String, i64, Vec<String>)> {
    let s = c.rolling.active()?;
    let text = s.text.clone();
    let at = s.made_at;
    let mut requests: Vec<String> = c.messages[..c.rolling.base().min(c.messages.len())]
        .iter()
        .filter(|m| m["role"] == "user")
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .filter(|b| is_typed(b))
        .filter_map(|b| b["text"].as_str().map(str::to_string))
        .collect();
    let n = requests.len();
    requests.drain(..n.saturating_sub(10));
    Some((text, at, requests))
}

/// What the request of `c` goes with in agy's terms.
pub(super) fn ids(c: &Conversation) -> oak::AgyIds {
    let (parent, subagent_type) = match &c.agy.role {
        Role::Subagent { parent, kind } => (
            Some(parent.clone()),
            Some(match kind {
                SubKind::Same => "self".to_string(),
                SubKind::Research => "research".into(),
                SubKind::ImageGenerator => "image-generator".into(),
                SubKind::Custom(k) => k.name.clone(),
            }),
        ),
        Role::SwarmWorker { .. } => (c.parent.as_deref().map(agy::conv_id), Some("worker".to_string())),
        _ => (None, None),
    };
    oak::AgyIds { conv: conv_id(c), root: agy_root(c), parent, subagent_type }
}

// ------------------------------------------------------------ agents

impl Worker {
    fn agy_send(&self, to: &str, msg: &str) -> Out {
        let to = to.trim();
        if to.eq_ignore_ascii_case("Advisor") && super::advisor::installed() {
            let loaded = super::advisor::loaded(&self.conv.lock().unwrap());
            if !loaded {
                return err("Advisor isn't loaded in this session. Load it with LOAD name=ADVISOR when the user asks.");
            }
            return match self.advisor_send(msg) {
                Ok(text) => ok(text),
                Err(why) => err(why),
            };
        }
        let (me, target, advisor_parent) = {
            let c = self.conv.lock().unwrap();
            let me = conv_id(&c);
            let parent = match &c.agy.role {
                Role::Subagent { parent, .. } if parent == to => c.parent.clone(),
                _ => None,
            };
            let sub = c.agy.subagents.iter().find(|s| s.id == to && !s.killed).map(|s| s.oak.clone());
            let advisor_parent = c.is_advisor && parent.is_some();
            (me, parent.or(sub), advisor_parent)
        };
        let Some(s) = target.as_deref().and_then(find_session) else {
            return err(format!("recipient {} not found", json!(to)));
        };
        if advisor_parent {
            super::advisor::reply(&s, &me, false, msg);
        } else {
            s.deliver(agy::message(api::now_ms(), &me, false, msg));
        }
        self.conv.lock().unwrap().agy.messaged = true;
        ok(format!("Message sent to {}.", json!(to)))
    }

    fn agy_define(&self, args: &Value) -> Out {
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        let name = s("Name");
        if name.is_empty() || s("SystemPrompt").is_empty() {
            return err("Name and SystemPrompt are required");
        }
        if matches!(name.as_str(), "self" | "research" | "image-generator") {
            return err(format!("subagent {} already exists", json!(name)));
        }
        let custom = agy::Custom {
            name: name.clone(),
            description: s("Description"),
            system_prompt: args["SystemPrompt"].as_str().unwrap_or("").to_string(),
            write_tools: args["EnableWriteTools"] == true,
            subagent_tools: args["EnableSubagentTools"] == true,
            mcp_tools: args["EnableMCPTools"] == true,
        };
        let mut c = self.conv.lock().unwrap();
        c.agy.defined.retain(|d| d.name != name);
        c.agy.defined.push(custom);
        c.save();
        ok(format!("Subagent {} defined successfully. It can now be invoked via invoke_subagent.", json!(name)))
    }

    pub(super) fn agy_start_agent(&self, title: &str, role: Role, model: String, effort: String, first: Option<String>) -> (String, String) {
        start_agent(&self.conv, &self.ctx, title, role, model, effort, first)
    }

    fn agy_invoke(&self, args: &Value) -> Out {
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        let (type_name, role, prompt) = (s("TypeName"), s("Role"), args["Prompt"].as_str().unwrap_or("").to_string());
        if prompt.trim().is_empty() {
            return err("Prompt is required");
        }
        let (me, folder, model, effort, defined) = {
            let c = self.conv.lock().unwrap();
            (conv_id(&c), c.folder.clone(), c.model.clone(), c.effort.clone(), c.agy.defined.clone())
        };
        let kind = match type_name.as_str() {
            "self" => SubKind::Same,
            "research" => SubKind::Research,
            "image-generator" => SubKind::ImageGenerator,
            other => match defined.into_iter().find(|d| d.name == other) {
                Some(d) => SubKind::Custom(d),
                None => return err(format!("subagent {} not found or not allowed to be invoked", json!(other))),
            },
        };
        let (model, effort) = match (&kind, args["Model"].as_str().unwrap_or("inherit")) {
            (SubKind::ImageGenerator, _) => ("antigravity/gemini-4-hydrogen-tiered".to_string(), "high".to_string()),
            (_, "flash" | "flash_lite") if crate::antigravity::models().iter().any(|m| m.id == "antigravity/gemini-3.5-flash") => ("antigravity/gemini-3.5-flash".into(), if args["Model"] == "flash_lite" { "low".into() } else { "high".into() }),
            _ => (model, effort),
        };
        let first = agy::message(api::now_ms(), &me, false, &prompt);
        let title = if role.is_empty() { type_name.clone() } else { role.clone() };
        let (oak_id, id) = self.agy_start_agent(&title, Role::Subagent { parent: me, kind }, model, effort, Some(first));
        {
            let mut c = self.conv.lock().unwrap();
            c.agy.subagents.push(agy::Sub { id: id.clone(), oak: oak_id, role, type_name, killed: false });
            c.save();
        }
        let log = agy::file_uri(&agy::brain(&id).join(".system_generated").join("logs").join("transcript.jsonl"));
        ok(format!(
            "Created the following subagent:\n{{\n  \"conversationId\":  {},\n  \"logAbsoluteUri\":  {},\n  \"workspaceUris\":  [\n    {}\n  ]\n}}\nThe subagent will send you a message when it has completed its task or requires guidance. There is no need to poll for its response.",
            json!(id),
            json!(log),
            json!(agy::file_uri(&folder))
        ))
    }

    fn agy_manage_subagents(&self, args: &Value) -> Out {
        let subs: Vec<agy::Sub> = self.conv.lock().unwrap().agy.subagents.iter().filter(|s| !s.killed).cloned().collect();
        match args["Action"].as_str().unwrap_or("") {
            "list" => {
                if subs.is_empty() {
                    return ok("You have no active subagents.");
                }
                let list: Vec<Value> = subs
                    .iter()
                    .map(|s| {
                        let session = find_session(&s.oak);
                        let (busy, at, detail) = session.map_or((false, 0, String::new()), |x| {
                            let l = x.live.lock().unwrap();
                            let c = x.conv.lock().unwrap();
                            (l.busy, c.progress_at.max(c.last_message_at), l.status.clone())
                        });
                        let mut v = json!({"role": s.role, "type": s.type_name, "conversationId": s.id, "transcript": agy::file_uri(&agy::brain(&s.id).join(".system_generated").join("logs").join("transcript.jsonl")), "state": if busy { "running" } else { "idle" }});
                        if busy && !detail.is_empty() {
                            v["stateDetail"] = json!(detail);
                        }
                        v["lastStepTime"] = json!(agy::utc_time(at));
                        v
                    })
                    .collect();
                ok(format!("You have {} active subagent(s):\n{}", list.len(), Value::Array(list)))
            }
            a @ ("kill" | "kill_all") => {
                let ids: Vec<String> = args["ConversationIds"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
                let pick: Vec<agy::Sub> = subs.into_iter().filter(|s| a == "kill_all" || ids.contains(&s.id)).collect();
                if pick.is_empty() {
                    return err("no matching subagents");
                }
                for s in &pick {
                    kill_agent(&s.oak);
                }
                let mut c = self.conv.lock().unwrap();
                for s in c.agy.subagents.iter_mut().filter(|s| pick.iter().any(|p| p.id == s.id)) {
                    s.killed = true;
                }
                c.save();
                let roles: Vec<&str> = pick.iter().map(|s| s.role.as_str()).collect();
                ok(format!("Successfully killed {} subagent(s) and their descendants.\nKilled roles: {}", pick.len(), roles.join(", ")))
            }
            other => err(format!("unknown action {}", json!(other))),
        }
    }
}

/// Starts an agent of `role` on `model` in a conversation of its own,
/// its first message `first`: its Oak id and agy id.
fn start_agent(parent: &Arc<store::Shared>, ctx: &eframe::egui::Context, title: &str, role: Role, model: String, effort: String, first: Option<String>) -> (String, String) {
    let mut c = parent.lock().unwrap();
    c.next_agent_id += 1;
    let n = c.next_agent_id;
    let conv = Conversation {
        id: format!("{}-agent{n}", c.id),
        title: title.to_string(),
        titled: true,
        folder: c.folder.clone(),
        provider: Some(api::Provider::Antigravity),
        model,
        effort,
        role: c.role.clone(),
        custom_prompt: c.custom_prompt.clone(),
        freebuff_native_tools: c.freebuff_native_tools,
        tool_policy: c.tool_policy.clone(),
        last_message_at: api::now_ms(),
        rolling: rolling::State { off: c.rolling.off, ..Default::default() },
        parent: Some(c.id.clone()),
        agent_id: n,
        agy: agy::State { role, ..Default::default() },
        ..Default::default()
    };
    c.agents.push(crate::store::AgentRef { id: n, conv: conv.id.clone(), name: title.to_string() });
    c.save();
    drop(c);
    conv.save();
    let (id, agy_id) = (conv.id.clone(), agy::conv_id(&conv.id));
    let s = Session::start(conv, ctx.clone());
    if let Some(m) = first {
        s.deliver(m);
    }
    SPAWNED.lock().unwrap().push((id.clone(), s));
    ctx.request_repaint();
    (id, agy_id)
}

/// Stops agent `oak` (Oak's id) and its own agents, for good: their work
/// stops, their tasks are killed; their conversations stay.
fn kill_agent(oak: &str) {
    let Some(s) = find_session(oak) else { return };
    let subs: Vec<String> = s.conv.lock().unwrap().agy.subagents.iter().map(|x| x.oak.clone()).collect();
    for sub in subs {
        kill_agent(&sub);
    }
    s.live.lock().unwrap().quiet_stop = true;
    s.tasks.kill_all();
    s.interrupt();
}

/// A subagent ended its turn: its parent hears it went idle (unless it
/// messaged the parent meanwhile), with its latest reply.
pub(super) fn report_idle(c: &mut Conversation) -> Option<(String, String)> {
    if !matches!(c.agy.role, Role::Subagent { .. }) {
        return None;
    }
    let parent = c.parent.clone()?;
    if std::mem::take(&mut c.agy.messaged) {
        return None;
    }
    let reply = reply_text(c).unwrap_or_default();
    let text = agy::message(api::now_ms(), "system", false, &format!("Subagent {} has gone idle. This was the subagent's most recent response: {reply}", conv_id(c)));
    Some((parent, text))
}

// ------------------------------------------------------------ workflows and swarms

impl Worker {
    fn agy_workflow(&self, args: &Value, step: usize) -> (Out, bool) {
        let (id, folder, brain) = self.agy_ids();
        let script = match (args["Script"].as_str().filter(|s| !s.trim().is_empty()), args["ScriptPath"].as_str().filter(|s| !s.trim().is_empty())) {
            (Some(_), Some(_)) | (None, None) => return (err("set exactly one of Script and ScriptPath"), false),
            (Some(s), None) => s.to_string(),
            (None, Some(p)) => match std::fs::read_to_string(p) {
                Ok(s) => s,
                Err(e) => return (err(format!("workflow {p}: {e}")), false),
            },
        };
        let description = args["Description"].as_str().unwrap_or("").to_string();
        let cwd = args["Cwd"].as_str().filter(|c| !c.is_empty()).map_or(folder.clone(), PathBuf::from);
        let dir = brain.join(".system_generated").join("workflows").join(step.to_string());
        let _ = std::fs::create_dir_all(&dir);
        let (task_id, log) = self.agy_task_log(step);
        if let Some(d) = log.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let paths = (dir.join("workflow.py"), dir.join("runtime.py"), dir.join("output.txt"));
        let written = std::fs::write(&paths.0, &script).and_then(|_| std::fs::write(&paths.1, include_str!("../../assets/antigravity/workflow.py"))).and_then(|_| std::fs::write(&paths.2, ""));
        if let Err(e) = written {
            return (err(e.to_string()), false);
        }
        let mut cmd = std::process::Command::new("python3");
        cmd.arg(&paths.1)
            .current_dir(&cwd)
            .env("OAK_WF_SCRIPT", &paths.0)
            .env("OAK_WF_OUTPUT", &paths.2)
            .env("OAK_WF_ARGS", args.get("Args").map_or("{}".to_string(), Value::to_string))
            .env("OAK_WF_WORKSPACES", json!([folder]).to_string())
            .env("CONVERSATION_ID", &id)
            .env("STEP_INDEX", step.to_string())
            .envs(self.agy_env())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return (err(format!("workflow execution failed: python3: {e}")), false),
        };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return (err("workflow execution failed"), false) };
        {
            let mut c = self.conv.lock().unwrap();
            c.agy.tasks.push(agy::Task { id: task_id.clone(), oak: 0, tool: "run_workflow".into(), summary: description.clone(), description: description.clone(), start_ms: api::now_ms(), log: log.clone(), done: false });
            c.save();
        }
        let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
        let run = Workflow { parent: Arc::downgrade(&self.conv), ctx: self.ctx.clone(), stdin: Arc::new(Mutex::new(stdin)), agents: Default::default(), log: log.clone(), task: task_id.clone(), conv: Arc::downgrade(&self.conv) };
        let output = paths.2.clone();
        std::thread::spawn(move || {
            let r = run.serve(stdout, &description, &output);
            let _ = child.kill();
            let _ = child.wait();
            run.end_agents();
            let _ = tx.send(r);
        });
        let wait = Duration::from_millis(native::int(&args["WaitMsBeforeAsync"]).unwrap_or(0).clamp(0, 10_000));
        let t = Instant::now();
        let mut interrupted = false;
        while t.elapsed() < wait {
            if let Ok(r) = rx.recv_timeout(Duration::from_millis(50)) {
                Worker::agy_set_done(&Arc::downgrade(&self.conv), &task_id);
                return (r.map_or_else(Out::Err, Out::Text), false);
            }
            if self.interrupted() {
                interrupted = true;
                break;
            }
        }
        let notify = self.agy_notifier();
        let conv = Arc::downgrade(&self.conv);
        let (id2, uri) = (task_id.clone(), agy::file_uri(&log));
        std::thread::spawn(move || {
            let Ok(r) = rx.recv() else { return };
            if !Worker::agy_set_done(&conv, &id2) {
                return;
            }
            let text = r.unwrap_or_else(|e| e);
            notify(&id2, false, &format!("Task id \"{id2}\" finished with result:\n{text}\nLog: {uri}"));
        });
        (Out::Bare(format!("Tool is running as a background task with task id: {task_id}\nTask logs are available at: {}", agy::file_uri(&log))), interrupted)
    }

    fn agy_finish(&self, args: &Value) -> Out {
        let mut c = self.conv.lock().unwrap();
        let Role::Workflow { schema } = &c.agy.role else { return err("finish is only available to a workflow's agent") };
        let result = args["result"].clone();
        if let Err(e) = agy::check_schema(&result, schema, "") {
            return err(e);
        }
        c.agy.finished = Some(result);
        c.save();
        drop(c);
        // Its turn ends here: nothing goes back to the model.
        self.live.lock().unwrap().park = true;
        ok("Task finished.")
    }

    /// agy's swarm tools: `swarm` (status, models, add, model, kill,
    /// title), post_message, read_board and swarm_wait, on Oak's board
    /// (`crate::swarm`), worded as agy's.
    fn agy_swarm(&self, name: &str, args: &Value) -> (Out, bool) {
        let out = match name {
            "swarm" => match args["action"].as_str().unwrap_or("") {
                "title" => self.agy_swarm_title(args),
                "models" => {
                    let (conv, model) = {
                        let c = self.conv.lock().unwrap();
                        (c.id.clone(), c.model.clone())
                    };
                    let (r, interrupted) = self.abandonable("Models", move || side::swarm_models(&conv, &model));
                    return (r.map_or_else(Out::Err, |v| ok(v.to_string())), interrupted);
                }
                "add" => self.agy_swarm_add(args),
                "status" => self.agy_swarm_seat().map_or_else(err, |seat| ok(swarm_status(&seat.swarm))),
                "model" => self.agy_swarm_model(args),
                "kill" => self.agy_swarm_kill(args),
                other => err(format!("unknown action {}", json!(other))),
            },
            "post_message" => match self.agy_swarm_seat() {
                Ok(seat) => {
                    let text = args["text"].as_str().unwrap_or("").trim();
                    if text.is_empty() {
                        err("text is required")
                    } else {
                        let p = swarm_post(&seat.swarm, &seat.name, text, false);
                        ok(json!({"status": "posted", "seq": p.seq}).to_string())
                    }
                }
                Err(e) => err(e),
            },
            "read_board" => match self.agy_swarm_seat() {
                Ok(seat) => ok(read_board(&seat, args)),
                Err(e) => err(e),
            },
            "swarm_wait" => self.agy_swarm_wait(args),
            _ => err(format!("unknown tool {name}")),
        };
        (out, false)
    }

    /// This conversation's seat on its swarm's board.
    fn agy_swarm_seat(&self) -> Result<crate::store::Seat, String> {
        match self.conv.lock().unwrap().swarm.clone() {
            Some(s) if !s.killed => Ok(s),
            Some(_) => Err("you were killed from the swarm".into()),
            None => Err("no swarm yet; only the coordinator can start one".into()),
        }
    }

    /// The seat, made the first time for the coordinator (a conversation of
    /// the user's): its swarm starts.
    fn agy_swarm_start(&self) -> Result<crate::store::Seat, String> {
        if let Ok(s) = self.agy_swarm_seat() {
            return Ok(s);
        }
        let mut c = self.conv.lock().unwrap();
        if c.parent.is_some() || c.swarm.is_some() {
            return Err("no swarm yet; only the coordinator can start one".into());
        }
        let seat = crate::store::Seat { swarm: c.id.clone(), name: board::COORDINATOR.into(), killed: false };
        c.swarm = Some(seat.clone());
        c.save();
        let sw = board::get(&c.id);
        let mut s = sw.lock().unwrap();
        if s.member(board::COORDINATOR).is_none() {
            s.roster.members.insert(0, board::Member { name: board::COORDINATOR.into(), conv: c.id.clone(), ..Default::default() });
            s.save();
        }
        Ok(seat)
    }

    fn agy_swarm_title(&self, args: &Value) -> Out {
        let seat = match self.agy_swarm_start() {
            Ok(s) => s,
            Err(e) => return err(e),
        };
        if seat.name != board::COORDINATOR {
            return err("only the coordinator can title the swarm");
        }
        let title = args["title"].as_str().unwrap_or("").trim().to_string();
        let sw = board::get(&seat.swarm);
        let mut s = sw.lock().unwrap();
        s.roster.title = title.clone();
        s.save();
        ok(json!({"status": "titled", "title": title}).to_string())
    }

    fn agy_swarm_add(&self, args: &Value) -> Out {
        let seat = match self.agy_swarm_start() {
            Ok(s) => s,
            Err(e) => return err(e),
        };
        let base = match board::check_name(args["name"].as_str().unwrap_or("")) {
            Ok(n) => n,
            Err(e) => return err(e),
        };
        let brief = args["brief"].as_str().unwrap_or("").trim().to_string();
        if brief.is_empty() {
            return err("brief is required");
        }
        let tasks: Vec<String> = args["tasks"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect();
        let n = native::int(&args["n"]).unwrap_or(1).max(1) as usize;
        let names: Vec<(String, Option<String>)> = if !tasks.is_empty() {
            tasks.iter().enumerate().map(|(i, t)| (format!("{base}-{}", i + 1), Some(t.clone()))).collect()
        } else if n > 1 {
            (1..=n).map(|i| (format!("{base}-{i}"), None)).collect()
        } else {
            vec![(base.clone(), None)]
        };
        let (my_model, my_effort, coord_conv) = {
            let c = self.conv.lock().unwrap();
            (c.model.clone(), c.effort.clone(), c.id.clone())
        };
        let (model, effort) = match args["model"].as_str().filter(|m| !m.trim().is_empty()) {
            Some(m) => match model_of(m) {
                Some(x) => x,
                None => return err(format!("unknown model {}", json!(m))),
            },
            None => (my_model, my_effort),
        };
        let runtime = crate::antigravity::runtime_model(&model, &effort);
        let display = agy::display_name(&model, &runtime);
        let sw = board::get(&seat.swarm);
        if let Some((taken, _)) = names.iter().find(|(nm, _)| sw.lock().unwrap().member(nm).is_some()) {
            return err(format!("member {} already exists", json!(taken)));
        }
        let coord_agy = agy::conv_id(&seat.swarm);
        let parent = find_session(&seat.swarm).map(|s| s.conv.clone()).unwrap_or_else(|| self.conv.clone());
        let mut added = vec![];
        let total = names.len();
        for (k, (name, task)) in names.iter().enumerate() {
            let (oak, id) = start_agent(&parent, &self.ctx, &format!("@{name}"), Role::SwarmWorker { name: name.clone() }, model.clone(), effort.clone(), None);
            if let Some(s) = find_session(&oak) {
                let mut c = s.conv.lock().unwrap();
                c.swarm = Some(crate::store::Seat { swarm: seat.swarm.clone(), name: name.clone(), killed: false });
                c.save();
            }
            {
                let mut s = sw.lock().unwrap();
                s.roster.members.push(board::Member { name: name.clone(), conv: oak.clone(), added_by: seat.name.clone(), ..Default::default() });
                s.save();
            }
            let text = match task {
                Some(t) => format!("@{name} {brief}\n\n{t}"),
                None => format!("@{name} {brief}"),
            };
            let p = swarm_post(&seat.swarm, &seat.name, &text, true);
            let assignment = if total > 1 {
                format!("You have just started. You are @{name} (copy {} of {total} in the @{base} group; when sharding a directory, list, or stream of @{base} posts without per-worker assignments, take items where 0-based index mod {total} == {k} unless directed otherwise). Your assignment (recorded on the board as #{} for @{name}):\n\n{}", k + 1, p.seq, text.trim_start_matches(&format!("@{name} ")))
            } else {
                format!("You have just started. Your assignment (recorded on the board as #{} for @{name}):\n\n{brief}", p.seq)
            };
            if let Some(s) = find_session(&oak) {
                s.deliver(agy::message(p.at, &coord_agy, false, &assignment));
            }
            added.push((name.clone(), id, p.seq));
        }
        let first_turn = {
            let mut c = self.conv.lock().unwrap();
            let first = c.agy.role == Role::Main;
            if first {
                c.agy.role = Role::SwarmCoordinator;
                c.save();
            }
            first
        };
        let _ = coord_conv;
        let later = if first_turn { " post_message, read_board and swarm_wait are not available until your next turn." } else { "" };
        let wake = if seat.name == board::COORDINATOR { "@coordinator".to_string() } else { format!("@{}", seat.name) };
        let (name, id, seq) = &added[0];
        let mut out = serde_json::Map::new();
        out.insert("status".into(), json!("added"));
        if added.len() == 1 {
            out.insert("name".into(), json!(name));
        } else {
            out.insert("names".into(), json!(added.iter().map(|a| &a.0).collect::<Vec<_>>()));
        }
        out.insert("model".into(), json!(runtime));
        out.insert("model_display_name".into(), json!(display));
        if added.len() == 1 {
            out.insert("conversation_id".into(), json!(id));
        } else {
            out.insert("conversation_ids".into(), json!(added.iter().map(|a| &a.1).collect::<Vec<_>>()));
        }
        let at = if added.len() == 1 { format!("#{seq}") } else { added.iter().map(|a| format!("#{}", a.2)).collect::<Vec<_>>().join(", ") };
        out.insert(
            "note".into(),
            json!(format!(
                "The brief is on the board as {at}, where every member of the swarm can read it.{later} Add the rest of the workers, then end your turn: a post that names {wake} wakes you, so brief each worker to post to {wake} when it is done. There is no live board to open here, so don't point the user at one."
            )),
        );
        ok(Value::Object(out).to_string())
    }

    fn agy_swarm_model(&self, args: &Value) -> Out {
        let seat = match self.agy_swarm_seat() {
            Ok(s) => s,
            Err(e) => return err(e),
        };
        let target = args["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&seat.name).to_string();
        let Some(m) = args["model"].as_str().filter(|m| !m.trim().is_empty()) else { return err("model is required") };
        let Some((model, effort)) = model_of(m) else { return err(format!("unknown model {}", json!(m))) };
        let member = board::get(&seat.swarm).lock().unwrap().member(&target).cloned();
        let Some(member) = member.filter(|x| !x.killed) else { return err(format!("member {} not found", json!(target))) };
        if seat.name != board::COORDINATOR && target != seat.name && member.added_by != seat.name {
            return err(format!("you may not switch {}", json!(target)));
        }
        let Some(s) = find_session(&member.conv) else { return err(format!("member {} is not running", json!(target))) };
        s.command(Command::Model(api::Provider::Antigravity, model.clone()));
        s.command(Command::Effort(effort.clone()));
        let runtime = crate::antigravity::runtime_model(&model, &effort);
        ok(json!({"status": "switched", "name": target, "model": runtime, "model_display_name": agy::display_name(&model, &runtime)}).to_string())
    }

    fn agy_swarm_kill(&self, args: &Value) -> Out {
        let seat = match self.agy_swarm_seat() {
            Ok(s) => s,
            Err(e) => return err(e),
        };
        let target = args["name"].as_str().unwrap_or("").trim().to_string();
        let member = board::get(&seat.swarm).lock().unwrap().member(&target).cloned();
        let Some(member) = member.filter(|m| !m.killed && m.name != board::COORDINATOR) else { return err(format!("member {} not found", json!(target))) };
        if seat.name != board::COORDINATOR && member.added_by != seat.name {
            return err(format!("you may not kill {}", json!(target)));
        }
        super::swarm::kill(&seat.swarm, std::slice::from_ref(&target));
        ok(json!({"status": "killed", "name": target}).to_string())
    }

    fn agy_swarm_wait(&self, args: &Value) -> Out {
        let seat = match self.agy_swarm_seat() {
            Ok(s) => s,
            Err(e) => return err(e),
        };
        let mentions_only = args["mentions_only"].as_bool().unwrap_or(true);
        let sw = board::get(&seat.swarm);
        let mut s = sw.lock().unwrap();
        let since = native::int(&args["since"]).unwrap_or(0);
        let waiting = Waiting { since, mentions_only };
        let missed = s.after(since, usize::MAX).iter().any(|p| p.from != seat.name && (!mentions_only || board::Swarm::names_member(p, &seat.name)));
        let head = s.head();
        if let Some(m) = s.member_mut(&seat.name) {
            m.any = !mentions_only;
        }
        s.save();
        drop(s);
        self.conv.lock().unwrap().agy.parked = Some(waiting);
        self.live.lock().unwrap().park = true;
        // Something it waits for came already: it wakes at once.
        if missed {
            let read = read_seq(&seat);
            let at = api::now_ms();
            let mut c = self.conv.lock().unwrap();
            c.inbox.push(agy::message(at, "system", false, &format!("[swarm] new board message #{head}")));
            c.inbox.push(board_nudge(head, read));
            c.agy.parked = None;
        }
        let what = if mentions_only { "a message that calls on you by name, or on @all" } else { "any message" };
        ok(format!("Waiting for {what} posted after #{since}."))
    }
}

use crate::swarm as board;

/// Tells the conversation of a task's end: (task id, quiet, text).
type Notifier = Arc<dyn Fn(&str, bool, &str) + Send + Sync>;

/// What a member waits on (swarm_wait), as read_board's roster shows it.
use agy::Waiting;

/// The model and effort a swarm model name means (a runtime id like
/// `gemini-4-neon-high`, or its display name).
fn model_of(name: &str) -> Option<(String, String)> {
    let name = name.trim();
    for m in crate::antigravity::models() {
        for e in crate::antigravity::efforts(&m.id) {
            let runtime = crate::antigravity::runtime_model(&m.id, e);
            if runtime == name || agy::display_name(&m.id, &runtime) == name {
                return Some((m.id.clone(), e.to_string()));
            }
        }
    }
    None
}

/// The last seq member `seat` has read (its own posts count).
fn read_seq(seat: &crate::store::Seat) -> u64 {
    board::get(&seat.swarm).lock().unwrap().member(&seat.name).map_or(0, |m| m.seen)
}

/// The nudge a member gets when a post wakes it.
fn board_nudge(head: u64, read: u64) -> String {
    format!(
        "{}\n\n<SYSTEM_MESSAGE>\n[board] the latest message is #{head} (you have read up to #{read}). Read anything you have missed, and wait for messages when you have nothing left to do.\n</SYSTEM_MESSAGE>",
        agy::SYSTEM_MESSAGE_HEAD
    )
}

/// Posts `text` to swarm `swarm` as `from` (a brief: as one); the members
/// it calls on (and those waiting on anything) hear of it, as agy tells
/// them: a member between turns is nudged to read the board too.
fn swarm_post(swarm: &str, from: &str, text: &str, brief: bool) -> board::Post {
    let sw = board::get(swarm);
    let (p, to) = {
        let mut s = sw.lock().unwrap();
        let p = s.post(from, text, api::now_ms());
        if brief {
            s.roster.briefs.push(p.seq);
        }
        if let Some(m) = s.member_mut(from) {
            m.seen = m.seen.max(p.seq);
        }
        let to = s.recipients(&p);
        for m in &to {
            if let Some(x) = s.member_mut(&m.name) {
                x.any = false;
            }
        }
        s.save();
        (p, to)
    };
    for m in &to {
        let Some(s) = find_session(&m.conv) else { continue };
        let fresh = s.conv.lock().unwrap().messages.is_empty();
        let idle = !s.live.lock().unwrap().busy;
        let mut c = s.conv.lock().unwrap();
        let parked = c.agy.parked.take().is_some();
        c.inbox.push(agy::message(p.at, "system", false, &format!("[swarm] new board message #{}", p.seq)));
        if (idle || parked) && !fresh {
            c.inbox.push(board_nudge(p.seq, m.seen));
        }
        c.save();
        drop(c);
        s.live.lock().unwrap().error = None;
        s.wake();
    }
    p
}

/// A post as read_board gives it.
fn post_json(s: &board::Swarm, p: &board::Post) -> Value {
    let mut v = json!({"seq": p.seq, "agent": p.from, "text": p.text, "time": agy::board_time(p.at)});
    if s.roster.briefs.contains(&p.seq) {
        v["kind"] = json!("brief");
    }
    v["request_id"] = json!(crate::antigravity::stable_uuid(&format!("antigravity:post:{}:{}", s.id, p.seq)));
    v
}

/// read_board.
fn read_board(seat: &crate::store::Seat, args: &Value) -> String {
    if args["status"] == true {
        return board_roster(&seat.swarm);
    }
    let sw = board::get(&seat.swarm);
    let mut s = sw.lock().unwrap();
    let head = s.head();
    let posts: Vec<board::Post> = if let Some(seqs) = args["seqs"].as_array() {
        let want: Vec<u64> = seqs.iter().filter_map(native::int).collect();
        s.posts.iter().filter(|p| want.contains(&p.seq)).cloned().collect()
    } else {
        let limit = native::int(&args["limit"]).unwrap_or(20).max(1) as usize;
        match native::int(&args["since"]) {
            Some(n) => s.after(n, limit).to_vec(),
            None => s.recent(limit).to_vec(),
        }
    };
    let messages: Vec<Value> = posts.iter().map(|p| post_json(&s, p)).collect();
    if let Some(last) = posts.iter().map(|p| p.seq).max()
        && let Some(m) = s.member_mut(&seat.name)
    {
        m.seen = m.seen.max(last);
        s.save();
    }
    json!({"messages": messages, "head": head}).to_string()
}

/// A member's state, as agy words it.
fn member_state(m: &board::Member) -> &'static str {
    match super::swarm::state_of(m).0 {
        super::swarm::MemberState::Working => "working",
        super::swarm::MemberState::Waiting => "waiting",
        super::swarm::MemberState::Killed => "killed",
        _ => "stopped",
    }
}

/// What a member waits on, for the roster.
fn parked_on(m: &board::Member) -> Option<Waiting> {
    find_session(&m.conv)?.conv.lock().unwrap().agy.parked.clone()
}

/// The last post by `name`.
fn last_post<'a>(s: &'a board::Swarm, name: &str) -> Option<&'a board::Post> {
    s.posts.iter().rev().find(|p| p.from == name)
}

/// read_board's roster (status: true).
fn board_roster(swarm: &str) -> String {
    let sw = board::get(swarm);
    let s = sw.lock().unwrap();
    let tail = s.posts.first().map_or(0, |p| p.seq);
    let killed = s.roster.members.iter().filter(|m| m.killed).count();
    let mut out = format!("head: #{} (tail_from_seq: #{tail})", s.head());
    if killed > 0 {
        out.push_str(&format!(", {killed} killed"));
    }
    out.push_str("\n| member | state | parked on | read | last post |\n|---|---|---|---|---|\n");
    for m in s.roster.members.iter().filter(|m| !m.killed) {
        let parked = match parked_on(m) {
            Some(w) => format!("{} after #{}", if w.mentions_only { "mentions" } else { "anything" }, w.since),
            None => "\u{2014}".to_string(),
        };
        let last = last_post(&s, &m.name).map_or("\u{2014}".to_string(), |p| format!("#{} {}", p.seq, agy::board_time(p.at)));
        out.push_str(&format!("| {} | {} | {parked} | #{} | {last} |\n", m.name, member_state(m), m.seen));
    }
    out
}

/// swarm's status.
fn swarm_status(swarm: &str) -> String {
    let sw = board::get(swarm);
    let s = sw.lock().unwrap();
    let members: Vec<Value> = s
        .roster
        .members
        .iter()
        .map(|m| {
            let (model, effort) = find_session(&m.conv).map(|x| {
                let c = x.conv.lock().unwrap();
                (c.model.clone(), c.effort.clone())
            }).unwrap_or_default();
            let runtime = crate::antigravity::runtime_model(&model, &effort);
            let mut v = json!({
                "name": m.name,
                "role": if m.name == board::COORDINATOR { "coordinator" } else { "worker" },
                "model": runtime,
                "model_display_name": agy::display_name(&model, &runtime),
                "state": member_state(m),
                "killed": m.killed,
                "last_read_seq": m.seen,
            });
            if let Some(p) = last_post(&s, &m.name) {
                v["last_post_seq"] = json!(p.seq);
                v["last_post_time"] = json!(agy::board_time(p.at));
            }
            v
        })
        .collect();
    json!({"title": s.roster.title, "board": "local", "head": s.head(), "tail_from_seq": s.posts.first().map_or(0, |p| p.seq), "members": members}).to_string()
}

impl Worker {
    /// `request_body` for a conversation on agy's harness: agy's system
    /// prompt and tools for its role, its messages as agy sends them. None
    /// of Oak's own: no memory, notes or instruction files (agy's rules are
    /// in its prompt), no prefix, no cleared output.
    pub(super) fn agy_request(&self, c: &mut Conversation) -> (oak::Request, usize, usize) {
        let now = api::now_ms();
        let start = c.memory.is_none();
        let marks_before = c.marks.len();
        let base = c.rolling.base();
        if c.memory.as_ref().is_none_or(|m| m.base != base) {
            c.memory = Some(store::Memory { text: String::new(), context: String::new(), files: vec![], base, used_at: now });
        }
        let (n, cut) = (c.messages.len(), c.rolling.base());
        c.messages.load_from(cut);
        let id = conv_id(c);
        let system = super::prompt::with_extra(agy::system_prompt(&c.agy.role, &c.folder, &id));
        let mut tools = agy::declarations(&c.agy.role);
        tools.retain(|t| t["name"].as_str().is_some_and(|n| c.tool_policy.allows(native::permission_name(n))));
        // (Antigravity's preamble is this prompt and these declarations: `api::preamble` would copy them twice more.)
        let p = api::Preamble { identity: None, system: system.clone(), tools: tools.clone() };
        if start || preamble_changed(c, &p) {
            let at = if start { 0 } else { n };
            start_marks(c, marks_before, &p, "", at);
        }
        let raw = for_provider_since(&c.messages[cut..], c.provider(), None).into_owned();
        note_model(c, &raw);
        log_transcript(c);
        let msgs = messages(c, &raw);
        let req = oak::Request {
            provider: c.provider(),
            model: c.model.clone(),
            max_tokens: api::max_output(&c.model),
            system,
            messages: oak::clean(msgs),
            tools,
            thinking: true,
            effort: Some(effort_for(&c.model, &c.effort).to_string()).filter(|e| !e.is_empty()),
            conv: Some(c.id.clone()),
            folder: Some(c.folder.to_string_lossy().into_owned()),
            agy: Some(ids(c)),
            ..Default::default()
        };
        (req, c.messages.len(), c.rolling.base())
    }
}

/// The model ended its turn with a /goal set (agy's stop hook): a reply
/// that marks the goal complete (or cancelled) ends it; any other gets the
/// hook's message, which sends the model back to it.
pub(super) fn after_turn(c: &mut Conversation, interrupted: bool, now: i64) -> Option<Value> {
    let reply = reply_text(c).unwrap_or_default();
    if reply.contains(agy::GOAL_COMPLETE) || reply.contains(agy::GOAL_CANCELLED) {
        add_mark(c, MarkKind::GoalFinished, String::new(), String::new(), now);
        c.goal.clear();
        c.goal_endless = false;
        c.goal_finished = false;
        c.agy.goal = None;
        return None;
    }
    if interrupted || c.goal_paused {
        return None;
    }
    let goal = c.agy.goal.get_or_insert_with(|| agy::Goal { text: c.goal.clone(), start_ms: now, continuations: 0 });
    goal.continuations += 1;
    let text = agy::goal_continue(&goal.text, goal.continuations, now - goal.start_ms);
    add_mark(c, MarkKind::GoalContinued, String::new(), text.clone(), now);
    Some(goal_block(&text))
}

/// The request that summarizes `c`'s transcript before `cut`, as agy's
/// checkpoint: `body` (agy's prompt and tools) with the turns before the
/// cut, then agy's summary prompt.
pub(super) fn summary_request(c: &Conversation, body: &oak::Request, cut: usize) -> oak::Request {
    let base = c.rolling.base();
    let raw = for_provider_since(&c.messages[base..cut.clamp(base, c.messages.len())], c.provider(), None).into_owned();
    let mut request = body.clone();
    request.messages = oak::clean(messages(c, &raw));
    rolling::summary_request(request, &agy::compact_prompt(false))
}

/// A workflow running (`run_workflow`): its script's runtime asks for
/// agents over the control channel; each runs as a workflow agent of the
/// conversation, its result what it called finish with.
struct Workflow {
    parent: Weak<store::Shared>,
    ctx: eframe::egui::Context,
    stdin: Arc<Mutex<std::process::ChildStdin>>,
    /// Its agents by the script's key: their Oak ids.
    agents: Arc<Mutex<HashMap<u64, String>>>,
    log: PathBuf,
    task: String,
    conv: Weak<store::Shared>,
}

impl Workflow {
    fn reply(&self, v: Value) {
        use std::io::Write;
        let _ = writeln!(self.stdin.lock().unwrap(), "{v}");
    }

    fn append_log(&self, line: &str) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.log) {
            let _ = writeln!(f, "{line}");
        }
    }

    /// Serves the runtime till the script ends: its result, worded as agy's.
    fn serve(&self, stdout: std::process::ChildStdout, description: &str, output: &Path) -> Result<String, String> {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let Ok(m) = serde_json::from_str::<Value>(&line) else { continue };
            if Worker::agy_task_done(&self.conv, &self.task) {
                return Err("Tool execution was canceled".into());
            }
            match m["op"].as_str().unwrap_or("") {
                "log" => self.append_log(&format!("- {}", m["text"].as_str().unwrap_or(""))),
                "agent" => self.agent(&m),
                "end" => {
                    if let Some(oak) = self.agents.lock().unwrap().remove(&m["key"].as_u64().unwrap_or(0)) {
                        kill_agent(&oak);
                    }
                }
                "trajectory" => {
                    let steps = self.conv.upgrade().map(|c| trajectory(&c.lock().unwrap())).unwrap_or_default();
                    self.reply(json!({"id": m["id"], "ok": true, "steps": steps}));
                }
                "done" => {
                    let out = std::fs::read_to_string(output).unwrap_or_default();
                    let out = out.trim_end_matches('\n');
                    if !out.is_empty() {
                        self.append_log(&format!("Output:\n{out}"));
                    }
                    let logs: Vec<String> = m["logs"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).map(|l| format!("- {l}")).collect();
                    let mut tail = String::new();
                    if !logs.is_empty() {
                        tail.push_str(&format!("\nLogs:\n{}", logs.join("\n")));
                    }
                    // (The script's last expression's value is in the result, not the log.)
                    let shown: Vec<&str> = [out, m["value"].as_str().unwrap_or("")].into_iter().filter(|x| !x.is_empty()).collect();
                    if !shown.is_empty() {
                        tail.push_str(&format!("\nOutput:\n{}", shown.join("\n")));
                    }
                    if m["ok"] != true {
                        return Err(format!("{}{tail}", m["error"].as_str().unwrap_or("workflow execution failed")));
                    }
                    let head = if description.is_empty() { "Workflow completed.".to_string() } else { format!("Workflow {} completed.", json!(description)) };
                    return Ok(format!("{head}{tail}"));
                }
                _ => {}
            }
        }
        Err("workflow execution failed: the workflow process exited".into())
    }

    /// Runs a turn of the script's agent `m["key"]` on a thread of its own:
    /// the runtime hears its result (or why it failed).
    fn agent(&self, m: &Value) {
        let Some(parent) = self.parent.upgrade() else { return };
        let key = m["key"].as_u64().unwrap_or(0);
        let prompt = m["prompt"].as_str().unwrap_or("").to_string();
        let schema = m["schema"].clone();
        let label = m["label"].as_str().unwrap_or("").to_string();
        let existing = self.agents.lock().unwrap().get(&key).cloned();
        let session = match existing.as_deref().and_then(find_session) {
            Some(s) => {
                {
                    let mut c = s.conv.lock().unwrap();
                    c.agy.role = Role::Workflow { schema };
                    c.agy.finished = None;
                }
                s.send(prompt, vec![]);
                s
            }
            None => {
                let (model, effort) = {
                    let c = parent.lock().unwrap();
                    (c.model.clone(), c.effort.clone())
                };
                let custom = m["type_name"].as_str().filter(|t| *t != "self");
                if let Some(t) = custom {
                    let known = parent.lock().unwrap().agy.defined.iter().any(|d| d.name == t);
                    if !known {
                        self.reply(json!({"id": m["id"], "ok": false, "error": format!("subagent {} not found or not allowed to be invoked", json!(t))}));
                        return;
                    }
                }
                let (oak, _) = start_agent(&parent, &self.ctx, &label, Role::Workflow { schema }, model, effort, None);
                self.agents.lock().unwrap().insert(key, oak.clone());
                let Some(s) = find_session(&oak) else { return };
                s.send(prompt, vec![]);
                s
            }
        };
        let (stdin, id) = (self.stdin.clone(), m["id"].clone());
        let ended = session.conv.lock().unwrap().agy.ended;
        std::thread::spawn(move || {
            use std::io::Write;
            let r = loop {
                std::thread::sleep(Duration::from_millis(200));
                let c = session.conv.lock().unwrap();
                if c.deleted {
                    break json!({"id": id, "ok": false, "error": "the agent was deleted"});
                }
                if c.agy.ended > ended {
                    break match &c.agy.finished {
                        Some(v) => json!({"id": id, "ok": true, "result": v, "conv": conv_id(&c)}),
                        None => json!({"id": id, "ok": false, "error": format!("agent {} ended without calling finish", conv_id(&c))}),
                    };
                }
            };
            let _ = writeln!(stdin.lock().unwrap(), "{r}");
        });
    }

    /// The workflow ended: its agents stop.
    fn end_agents(&self) {
        for (_, oak) in self.agents.lock().unwrap().drain() {
            kill_agent(&oak);
        }
    }
}

/// The steps of `c` so far, as a workflow's `trajectory()` gives them.
fn trajectory(c: &Conversation) -> Vec<Value> {
    let mut steps = vec![];
    let mut tools: HashMap<String, (String, Value)> = HashMap::new();
    for m in c.messages.iter() {
        for b in m["content"].as_array().into_iter().flatten() {
            let index = steps.len();
            match (m["role"].as_str(), b["type"].as_str()) {
                (Some("user"), Some("text")) => {
                    let t = b["text"].as_str().unwrap_or("");
                    let kind = if agy::is_system_message(t) { "SYSTEM_MESSAGE" } else { "USER_INPUT" };
                    steps.push(json!({"index": index, "type": kind, "status": "DONE", "text": t}));
                }
                (Some("assistant"), Some("text")) => steps.push(json!({"index": index, "type": "PLANNER_RESPONSE", "status": "DONE", "text": b["text"]})),
                (Some("assistant"), Some("tool_call")) => {
                    let k = &b["input"][native::KEY];
                    tools.insert(b["id"].as_str().unwrap_or("").to_string(), (k["name"].as_str().unwrap_or(b["name"].as_str().unwrap_or("")).to_string(), k["args"].clone()));
                }
                (Some("user"), Some("tool_result")) => {
                    let (tool, args) = tools.remove(b["call_id"].as_str().unwrap_or("")).unwrap_or_default();
                    let output = match &b["content"] {
                        Value::String(s) => s.clone(),
                        Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
                        _ => String::new(),
                    };
                    let output: String = output.chars().take(200_000).collect();
                    let status = if b["is_error"] == true { "ERROR" } else { "DONE" };
                    steps.push(json!({"index": index, "type": "GENERIC", "status": status, "tool": tool, "args": args, "output": output}));
                }
                _ => {}
            }
        }
    }
    steps
}

// ------------------------------------------------------------ transcript

/// The most of a field transcript.jsonl keeps whole (bytes); a longer one
/// keeps its head and tail (`TRANSCRIPT_KEEP` each).
const TRANSCRIPT_MAX: usize = 4096;
const TRANSCRIPT_KEEP: usize = 2048;

/// `text` cut for transcript.jsonl, if it is too long.
fn transcript_cut(text: &str) -> Option<String> {
    if text.len() <= TRANSCRIPT_MAX {
        return None;
    }
    let mut a = TRANSCRIPT_KEEP;
    while !text.is_char_boundary(a) {
        a -= 1;
    }
    let mut b = text.len() - TRANSCRIPT_KEEP;
    while !text.is_char_boundary(b) {
        b += 1;
    }
    Some(format!("{}\n<truncated {} bytes>\n{}", &text[..a], b - a, &text[b..]))
}

/// Logs `c`'s messages not logged yet to its transcript, as agy keeps
/// one: `transcript_full.jsonl` has each step whole, `transcript.jsonl`
/// with long fields cut and the calls' arguments as JSON.
pub(super) fn log_transcript(c: &mut Conversation) {
    let n = c.messages.len();
    if c.agy.logged >= n {
        return;
    }
    let from = c.agy.logged;
    c.messages.load_from(from);
    let runtime = crate::antigravity::runtime_model(&c.model, &c.effort);
    let mut steps: Vec<Value> = vec![];
    let mut calls: HashMap<String, i64> = HashMap::new();
    let time = |ms: i64| agy::utc_time(ms);
    let mut first_typed = from == 0;
    for k in from..n {
        let m = &c.messages[k];
        let blocks = m["content"].as_array();
        let at_of = |b: &Value| b["_oak_at"].as_i64().unwrap_or_else(api::now_ms);
        if m["role"] == "assistant" {
            let text: String = blocks.into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
            let thinking: String = blocks.into_iter().flatten().filter(|b| b["type"] == "reasoning").filter_map(|b| b["text"].as_str()).collect();
            let tools: Vec<Value> = blocks
                .into_iter()
                .flatten()
                .filter(|b| oak::is_call(b))
                .map(|b| {
                    calls.insert(b["id"].as_str().unwrap_or("").to_string(), at_of(b));
                    let k = &b["input"][native::KEY];
                    json!({"name": k["name"].as_str().or(b["name"].as_str()).unwrap_or(""), "args": if k.is_object() { k["args"].clone() } else { b["input"].clone() }})
                })
                .collect();
            let at = blocks.into_iter().flatten().next().map_or_else(api::now_ms, at_of);
            let mut v = json!({"source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": time(at), "model": runtime});
            if !text.is_empty() {
                v["content"] = json!(text);
            }
            if !thinking.is_empty() {
                v["thinking"] = json!(thinking);
            }
            if !tools.is_empty() {
                v["tool_calls"] = json!(tools);
            }
            steps.push(v);
            continue;
        }
        for b in blocks.into_iter().flatten() {
            let at = at_of(b);
            if b["type"] == "tool_result" {
                let started = b["call_id"].as_str().and_then(|id| calls.get(id).copied()).unwrap_or(at);
                let output = match &b["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                };
                let stamp = format!("Created At: {}\nCompleted At: {}\n", agy::local_time(started), agy::local_time(at));
                let mut v = json!({"source": "MODEL", "type": "GENERIC", "created_at": time(started)});
                if b["is_error"] == true {
                    let e = output.strip_prefix(TOOL_ERROR).unwrap_or(&output).to_string();
                    v["status"] = json!("ERROR");
                    v["error"] = json!(e);
                    v["content"] = json!(format!("{stamp}Encountered error in step execution: {e}"));
                } else if output.starts_with("Tool is running as a background task") {
                    v["status"] = json!("RUNNING");
                    v["content"] = json!(format!("Created At: {}\n{output}", agy::local_time(started)));
                } else {
                    v["status"] = json!("DONE");
                    v["content"] = json!(format!("{stamp}{output}"));
                }
                steps.push(v);
            } else if b["type"] == "text" {
                let t = b["text"].as_str().unwrap_or("");
                if agy::is_system_message(t) {
                    steps.push(json!({"source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE", "created_at": time(at), "content": t}));
                } else if is_typed(b) {
                    let mut text = t.to_string();
                    if matches!(c.agy.role, Role::Workflow { .. }) && first_typed {
                        text.push_str("\n\nWhen you are done, call the finish tool with your result.");
                    }
                    first_typed = false;
                    steps.push(json!({"source": "USER_EXPLICIT", "type": "USER_INPUT", "status": "DONE", "created_at": time(at), "content": wrap_typed(c, k, &text, at)}));
                }
            }
        }
    }
    let dir = agy::brain(&conv_id(c)).join(".system_generated").join("logs");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let (mut full, mut short) = (String::new(), String::new());
    let logged = steps.len();
    for (i, mut v) in steps.into_iter().enumerate() {
        let index = json!(c.agy.logged_steps + i);
        let mut o = serde_json::Map::new();
        o.insert("step_index".into(), index);
        o.extend(v.as_object_mut().map(std::mem::take).unwrap_or_default());
        let mut v = Value::Object(o);
        full.push_str(&v.to_string());
        full.push('\n');
        let mut cut = vec![];
        for f in ["content", "thinking", "error"] {
            if let Some(t) = v[f].as_str().and_then(transcript_cut) {
                v[f] = json!(t);
                cut.push(f);
            }
        }
        for call in v["tool_calls"].as_array_mut().into_iter().flatten() {
            if let Some(a) = call["args"].as_object_mut() {
                for x in a.values_mut() {
                    *x = json!(x.to_string());
                }
            }
        }
        if !cut.is_empty() {
            v["truncated_fields"] = json!(cut);
        }
        short.push_str(&v.to_string());
        short.push('\n');
    }
    use std::io::Write;
    let append = |name: &str, text: &str| {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(name)) {
            let _ = f.write_all(text.as_bytes());
        }
    };
    append("transcript_full.jsonl", &full);
    append("transcript.jsonl", &short);
    c.agy.logged_steps += logged;
    c.agy.logged = n;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_cuts_long_fields_as_agy() {
        assert_eq!(transcript_cut("short"), None);
        let long = format!("{}{}{}", "a".repeat(2048), "m".repeat(100), "z".repeat(2048));
        assert_eq!(transcript_cut(&long), Some(format!("{}\n<truncated 100 bytes>\n{}", "a".repeat(2048), "z".repeat(2048))));
    }

    /// agy's harness runs an agent only under a parent on it.
    #[test]
    fn harness_agents_only_under_a_harness_parent() {
        let ag = api::Provider::Antigravity;
        let gemini = "antigravity/gemini-3.8-flash";
        let oak_parent = Conversation { provider: Some(ag), model: "antigravity/claude-opus-4-6".into(), ..Default::default() };
        let agy_parent = Conversation { provider: Some(ag), model: gemini.into(), ..Default::default() };
        assert!(refuses_sub(&oak_parent, ag, gemini).is_some());
        assert!(refuses_sub(&oak_parent, ag, "antigravity/claude-opus-4-6").is_none());
        assert!(refuses_sub(&agy_parent, ag, gemini).is_none());
        // An agent of Oak's (role Main) can't switch to it; agy's own can.
        let oak_agent = Conversation { parent: Some("p".into()), ..Default::default() };
        assert!(refuses_model(&oak_agent, ag, gemini).is_some());
        let mut agy_agent = Conversation { parent: Some("p".into()), ..Default::default() };
        agy_agent.agy.role = Role::SwarmWorker { name: "w".into() };
        assert!(refuses_model(&agy_agent, ag, gemini).is_none());
        // The user's own conversation is no agent: anything goes.
        assert!(refuses_model(&Conversation::default(), ag, gemini).is_none());
    }

    /// What turning a transcript into agy's messages costs on a 300-turn
    /// conversation. Run on its own:
    /// `cargo test --release bench_agy_messages -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bench_agy_messages() {
        let c: Conversation = serde_json::from_value(crate::frame_bench::long_conversation("1", 300)).unwrap();
        let mut v: Vec<f64> = (0..7)
            .map(|_| {
                let raw = c.messages.to_vec();
                let t = std::time::Instant::now();
                std::hint::black_box(messages(&c, &raw));
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        v.sort_by(f64::total_cmp);
        println!("messages, 300 turns: {:.2} ms (median of 7)", v[3]);
    }

    #[test]
    fn board_nudge_is_agys() {
        assert!(board_nudge(3, 2).ends_with("<SYSTEM_MESSAGE>\n[board] the latest message is #3 (you have read up to #2). Read anything you have missed, and wait for messages when you have nothing left to do.\n</SYSTEM_MESSAGE>"));
    }
}
