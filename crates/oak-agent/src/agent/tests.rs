//! Agent loop regression and live smart-context tests.

use super::*;
use memory::*;
use tool_calls::*;


/// Switching models: reasoning another provider wrote is left out of
/// requests (kept for a model of the same provider); the OpenRouter
/// provider is forgotten; the effort stays.
#[test]
fn switching_models() {
    let think = |by: &str| json!({"type": "reasoning", "text": "hm", "sig": "s", "by": by});
    let mut c = Conversation {
        model: "claude-opus-5-5".into(),
        effort: "max".into(),
        served_by: "Morph".into(),
        messages: vec![
            json!({"role": "user", "content": [oak::text("hi")]}),
            json!({"role": "assistant", "content": [think("claude"), {"type": "tool_call", "id": "t1", "name": "READ", "input": {}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "call_id": "t1", "content": "x"}]}),
            json!({"role": "assistant", "content": [{"type": "reasoning", "text": "", "sig": "r", "by": "claude", "redacted": true}]}),
        ].into(),
        ..Default::default()
    };
    // Its own provider's: everything goes as it is, borrowed.
    assert!(matches!(
        for_provider(&c.messages, api::Provider::Claude),
        std::borrow::Cow::Borrowed(_)
    ));
    let (block, mark) = apply_command(
        &mut c,
        Command::Model(api::Provider::Codex, "gpt-6-luna".into()),
    );
    assert!(
        block.is_none() && mark.is_none(),
        "a switch is seamless: no block, no transcript line"
    );
    assert_eq!(
        (c.model.as_str(), c.effort.as_str(), c.served_by.as_str()),
        ("gpt-6-luna", "max", "")
    );
    c.messages
        .push(json!({"role": "user", "content": [oak::text("more")]}));
    c.messages
        .push(json!({"role": "assistant", "content": [think("codex"), oak::text("ok")]}));
    let sent = for_provider(&c.messages, api::Provider::Codex);
    assert_eq!(
        sent[1]["content"],
        json!([{"type": "tool_call", "id": "t1", "name": "READ", "input": {}}]),
        "Claude's thinking left out for Codex"
    );
    assert_eq!(
        sent[3]["content"],
        json!([oak::text("(No reply text.)")]),
        "a reply of thinking only keeps a line"
    );
    assert_eq!(
        sent[5]["content"][0]["type"], "reasoning",
        "its own thinking stays"
    );
    // Switching to the model it is on changes nothing.
    let before = c.messages.clone();
    apply_command(
        &mut c,
        Command::Model(api::Provider::Codex, "gpt-6-luna".into()),
    );
    assert_eq!(c.messages, before);
}


/// `conv` as a `unit-test-{name}` conversation, in the temp folder unless
/// it has one.
fn unit_conv(name: &str, conv: Conversation) -> Conversation {
    let folder = if conv.folder.as_os_str().is_empty() {
        crate::temp_dir()
    } else {
        conv.folder
    };
    Conversation {
        id: format!("unit-test-{name}-{}", api::now_ms()),
        folder,
        ..conv
    }
}

/// A test's session, deleted (unregistered, its tasks killed and its
/// conversation removed) when dropped.
pub(super) struct Deleting(pub(super) Session);

impl std::ops::Deref for Deleting {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.0
    }
}

impl Drop for Deleting {
    fn drop(&mut self) {
        // (A failed test may leave its locks poisoned.)
        if !std::thread::panicking() {
            self.0.delete();
        }
    }
}

/// A worker that isn't running on `conv` made a `unit-test-{name}` one,
/// for calling its tools directly, and a session sharing its state,
/// registered so other sessions reach it.
pub(super) fn idle_worker(name: &str, conv: Conversation) -> (Worker, Deleting) {
    let conv = unit_conv(name, conv);
    let tasks = Tasks::open(&conv.id);
    let (s, w) = Session::with_worker(conv, eframe::egui::Context::default(), false, tasks);
    SESSIONS
        .lock()
        .unwrap()
        .insert(s.conv.lock().unwrap().id.clone(), s.clone());
    (w, Deleting(s))
}

#[test]
fn goal_runs_until_finished() {
    let goal = "Do X, Y, and then Z.";
    let mut c = Conversation::default();
    let tool = |c: &mut Conversation, name: &str, input: Value| memory_tool(c, name, &input, 0);
    // No goal: nothing to justify or finish, and turns end as usual.
    assert!(tool(&mut c, "GOAL_JUSTIFICATION", json!({"justification": "x"})).is_err());
    assert!(tool(&mut c, "GOAL_FINISH", json!({})).is_err());
    assert_eq!(after_turn(&mut c, false, 0), None);

    let (block, _) = apply_command(&mut c, Command::Goal(goal.into(), false));
    assert_eq!(block.unwrap()["text"], goal_prompt(goal, false));
    // Ending the turn without finishing: asked to carry on, not when interrupted.
    let more = after_turn(&mut c, false, 5).expect("asked to continue");
    assert_eq!(more["text"], goal_continue(goal, false));
    assert!(is_hidden_block(&more));
    assert_eq!(
        c.marks.last().map(|m| m.kind),
        Some(MarkKind::GoalContinued)
    );
    assert_eq!(after_turn(&mut c, true, 6), None);
    // Paused, the goal stays but nothing is sent or marked.
    c.goal_paused = true;
    let (marks, memory) = (c.marks.len(), render_memory(&c));
    assert_eq!(after_turn(&mut c, false, 6), None);
    assert_eq!((c.marks.len(), c.goal.as_str()), (marks, goal));
    assert_eq!(render_memory(&c), memory, "the model isn't told");
    c.goal_paused = false;
    // Finishing needs a justification first.
    assert_eq!(
        tool(&mut c, "GOAL_FINISH", json!({})),
        Err("Call GOAL action=justify first, with how you have completed the user's goal.".into())
    );
    assert!(
        tool(
            &mut c,
            "GOAL_JUSTIFICATION",
            json!({"justification": "Did X, Y and Z."})
        )
        .is_ok()
    );
    assert_eq!(
        tool(&mut c, "GOAL_FINISH", json!({})),
        Ok("The goal is finished. Oak will stop sending automatic goal continuations.".into())
    );
    assert_eq!(after_turn(&mut c, false, 7), None);
    let m = c.marks.last().unwrap();
    assert_eq!(
        (m.kind, m.text.as_str()),
        (MarkKind::GoalFinished, "Did X, Y and Z.")
    );
    assert!(c.goal.is_empty() && c.goal_justification.is_empty() && !c.goal_finished);
    // The marker key never reaches the API.
    let sent = crate::rolling::view(&[json!({"role": "user", "content": [more]})], None);
    assert!(
        !sent[0]["content"][0]
            .as_object()
            .unwrap()
            .contains_key("_oak_goal")
    );
}

/// Calls left without a result (OAK closed while they ran) get one, in
/// the next user message.
#[test]
fn lost_calls_answered() {
    let call = |id: &str| json!({"type": "tool_call", "id": id, "name": "EXECUTE", "input": {}});
    let result = |id: &str| json!({"type": "tool_result", "call_id": id, "content": "ok"});
    let msg = |role: &str, content: Vec<Value>| json!({"role": role, "content": content});
    let ids = |m: &Value| {
        m["content"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                b["call_id"]
                    .as_str()
                    .or(b["text"].as_str())
                    .unwrap_or("")
                    .to_string()
            })
            .collect::<Vec<_>>()
    };
    // Closed mid-call, then the user wrote again: their message follows the result.
    let mut c = Conversation {
        messages: vec![
            msg("user", vec![oak::text("go")]),
            msg("assistant", vec![call("a")]),
            msg("user", vec![result("a")]),
            msg("assistant", vec![call("b"), call("c")]),
            msg("user", vec![result("b"), oak::text("continue")]),
        ]
        .into(),
        ..Default::default()
    };
    assert!(answer_lost_calls(&mut c));
    assert_eq!(c.messages.len(), 5);
    assert_eq!(ids(&c.messages[4]), ["c", "b", "continue"]);
    assert_eq!(c.messages[4]["content"][0]["content"], LOST_RESULT);
    assert_eq!(c.messages[4]["content"][0]["is_error"], true);
    // Mended, it stays as it is.
    assert!(!answer_lost_calls(&mut c));
    // Closed mid-call with nothing after: a new user message.
    c.messages.push(msg(
        "assistant",
        vec![json!({"type": "text", "text": "hm"}), call("d")],
    ));
    assert!(answer_lost_calls(&mut c));
    assert_eq!(
        (c.messages[6]["role"].as_str(), ids(&c.messages[6])),
        (Some("user"), vec!["d".to_string()])
    );
}


/// Read-only calls run together; every call that changes anything runs on
/// its own, in the order the calls were made.
#[test]
fn tool_call_order() {
    let call = |name: &str, input: Value| json!({"type": "tool_call", "id": name, "name": name, "input": input});
    let calls = [
        call("READ", json!({"path": "a.rs"})),
        call("READ", json!({"path": "b.rs"})),
        call(
            "EXECUTE",
            json!({"command": "ls", "summary": "List", "timeout": 5}),
        ),
        call("READ", json!({"path": "a.rs"})), // read again: after the command
        call("EDIT", json!({"path": "a.rs"})), // writes what was read, on its own
        call("EDIT", json!({"path": "b.rs"})), // another file, still its own turn
        call("EDIT", json!({"path": "a.rs"})),
        call("ASK", json!({})),
        call("SEARCH", json!({})), // reads: after the edits and ASK
    ];
    let none: Vec<usize> = vec![];
    assert_eq!(
        waits_for(&calls),
        vec![
            none.clone(),
            none,
            vec![0, 1],
            vec![2],
            vec![0, 1, 2, 3],
            vec![0, 1, 2, 3, 4],
            vec![0, 1, 2, 3, 4, 5],
            (0..7).collect(),
            vec![2, 4, 5, 6, 7],
        ]
    );
    // CD goes alone too: what follows it means another folder.
    let calls = [
        call("READ", json!({"path": "a.rs"})),
        call("CD", json!({"path": "sub"})),
        call("READ", json!({"path": "a.rs"})),
        call("SEARCH", json!({})),
    ];
    assert_eq!(
        waits_for(&calls),
        vec![vec![], vec![0], vec![1], vec![1]]
    );
    // The browser's calls and LOAD run on their own, also those made through
    // LOAD (before BROWSER is in the tool list); loading a kit waits too.
    let calls = [
        call("BROWSER", json!({"action": "click", "ref": 1})),
        call(
            "LOAD",
            json!({"name": "BROWSER", "input": {"action": "screenshot"}}),
        ),
        call("LOAD", json!({"name": "AGENT"})),
        call(
            "LOAD",
            json!({"name": "BROWSER", "input": {"action": "read"}}),
        ),
    ];
    assert_eq!(
        waits_for(&calls),
        vec![vec![], vec![0], vec![0, 1], vec![0, 1, 2]]
    );
    // Commands, MCP tools and malformed calls run on their own; listing and
    // reading tools may overlap.
    let calls = [
        call("TASK", json!({"action": "new", "command": "sleep 1", "summary": "Wait"})),
        call("READ", json!({"path": "a.rs"})),
        call("TASK", json!({"action": "list"})),
        call("mcp__x__y", json!({})),
    ];
    assert_eq!(
        waits_for(&calls),
        vec![vec![], vec![0], vec![0], vec![0, 1, 2]]
    );
    // The cards Quick asks mid-turn during a goal run alongside its calls:
    // that ASK returns at once, and the turn's calls go on meanwhile.
    let mut ask_now = call("ASK", json!({}));
    ask_now["id"] = json!(format!("{}m1-1", crate::quick::ASK_NOW_CALL));
    let calls = [
        call("READ", json!({"path": "a.rs"})),
        ask_now.clone(),
        call("EXECUTE", json!({"command": "ls", "summary": "List", "timeout": 5})),
    ];
    assert_eq!(waits_for(&calls), vec![vec![], vec![], vec![0, 1]]);
    assert!(tool_calls::asks_alongside(&ask_now));
    assert!(!tool_calls::asks_alongside(&call("ASK", json!({}))));
}


/// Reverting goes back to before a message the user sent: it and all
/// after it go, as do later lines and a summary that covered them; the
/// earlier blocks of its turn (tool results) stay.
#[test]
fn revert_drops_the_message_and_what_follows() {
    let user = |t: &str| json!({"role": "user", "content": [oak::text(t)]});
    let reply = |t: &str| json!({"role": "assistant", "content": [oak::text(t)]});
    let mut c = Conversation {
        messages: vec![
            user("one"),
            json!({"role": "assistant", "content": [{"type": "tool_call", "id": "a", "name": "READ", "input": {}}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "call_id": "a", "content": "x"}, oak::text("two")]}),
            reply("ok"),
            user("three"),
            reply("done"),
        ].into(),
        marks: vec![Mark::new(2, MarkKind::Effort, "low".into(), 0), Mark::new(5, MarkKind::Effort, "max".into(), 0)].into(),
        ..Default::default()
    };
    c.rolling.summary = Some(crate::rolling::Summary {
        cut: 4,
        text: "s".into(),
        made_at: 0,
        ..Default::default()
    });
    assert!(
        !revert_to(&mut c, 2, 1, &oak::text("other")),
        "only the block the user saw"
    );
    assert!(!revert_to(&mut c, 2, 5, &oak::text("two")), "no such block");
    assert!(revert_to(&mut c, 2, 1, &oak::text("two")));
    assert_eq!(c.messages.len(), 3);
    assert_eq!(
        c.messages[2]["content"].as_array().unwrap().len(),
        1,
        "the tool result stays"
    );
    assert_eq!(c.marks.len(), 1);
    assert!(
        c.rolling.summary.is_none(),
        "the summary covered what was reverted"
    );
}

/// Reverting mid-turn, to before a block of a reply: the blocks before
/// it stay (thinking left at the end goes), with the results of the
/// calls among them; the calls cut lose theirs, and what came after goes.
#[test]
fn revert_into_a_reply_keeps_what_came_before() {
    let call =
        |id: &str| json!({"type": "tool_call", "id": id, "name": "READ", "input": {"path": id}});
    let result =
        |id: &str| json!({"type": "tool_result", "call_id": id, "content": format!("out {id}")});
    let thinking = json!({"type": "reasoning", "text": "hmm", "sig": "s", "by": "claude"});
    let base = Conversation {
        messages: vec![
            json!({"role": "user", "content": [oak::text("go")]}),
            json!({"role": "assistant", "content": [thinking.clone(), oak::text("looking"), call("a"), call("b"), call("c")]}),
            json!({"role": "user", "content": [result("a"), result("b"), result("c"), oak::text("note")]}),
            json!({"role": "assistant", "content": [thinking.clone(), oak::text("done")]}),
        ].into(),
        marks: vec![Mark { at: 3, kind: MarkKind::Effort, text: "low".into(), time: 0, done: 0, sent: String::new(), scope: String::new() }].into(),
        ..Default::default()
    };
    // Before call b: a and its result stay.
    let mut c = base.clone();
    let mut b = call("b");
    b["_oak_at"] = json!(5); // OAK's own fields don't count
    assert!(revert_to(&mut c, 1, 3, &b));
    assert_eq!(c.messages.len(), 3);
    assert_eq!(c.messages[1]["content"].as_array().unwrap().len(), 3);
    assert_eq!(c.messages[2]["content"], json!([result("a")]));
    assert!(c.marks.is_empty());
    // Before call a: the reply keeps its text, and the turn ends there.
    let mut c = base.clone();
    assert!(revert_to(&mut c, 1, 2, &call("a")));
    assert_eq!(c.messages.len(), 2);
    assert_eq!(
        c.messages[1]["content"],
        json!([thinking.clone(), oak::text("looking")])
    );
    // Before the text: only thinking is left, so the reply goes.
    let mut c = base.clone();
    assert!(revert_to(&mut c, 1, 1, &oak::text("looking")));
    assert_eq!(c.messages.len(), 1);
    // Before the last reply's text: back to the end of the results.
    let mut c = base.clone();
    assert!(revert_to(&mut c, 3, 1, &oak::text("done")));
    assert_eq!(c.messages.len(), 3);
    assert_eq!(c.marks.len(), 1, "the line before that reply stays");
    // Not the block the user saw.
    let mut c = base.clone();
    assert!(!revert_to(&mut c, 1, 3, &call("c")));
    assert_eq!(c.messages, base.messages);
    // A call whose result never came gets one.
    let mut c = base.clone();
    c.messages.truncate(2);
    assert!(revert_to(&mut c, 1, 3, &call("b")));
    assert_eq!(c.messages[2]["content"][0]["call_id"], "a");
    assert_eq!(c.messages[2]["content"][0]["is_error"], true);
    // Before the reply streaming in: what the conversation had then.
    let mut c = base.clone();
    assert!(revert_to_end(&mut c, 3));
    assert_eq!(c.messages.len(), 3);
    assert!(!revert_to_end(&mut c, 9));
}


/// EXECUTE's `continue` and `stop` mean the only command running; with
/// several they ask which, and one that has ended is never swapped for
/// another.
#[test]
fn execute_finds_the_running_command() {
    let (w, _deleting) = idle_worker("execute-finds", Conversation::default());
    let run = |input: Value| w.tool("EXECUTE", &input).0;
    let start = |cmd: &str| run(json!({"command": cmd, "summary": "x", "background": true})).unwrap();
    assert!(run(json!({"action": "continue"})).unwrap_err().contains("No command is running"));
    start("sleep 30");
    assert!(run(json!({"action": "list"})).unwrap().contains("sleep 30"));
    start("sleep 31");
    let e = run(json!({"action": "stop"})).unwrap_err();
    assert!(e.contains("sleep 30") && e.contains("sleep 31"), "{e}");
    let ids = w.tasks.running_ids();
    assert!(run(json!({"action": "stop", "id": ids[0]})).is_ok());
    // The one waited for ended: the other, a server say, isn't stopped for it.
    let quick = run(json!({"command": "sleep 3; echo done", "summary": "x", "timeout": 1})).unwrap();
    assert!(quick.contains("keeps running"), "{quick}");
    std::thread::sleep(Duration::from_secs(4));
    assert!(run(json!({"action": "stop"})).unwrap_err().contains("already ended"));
    assert_eq!(w.tasks.running_ids(), [ids[1]]);
    // Once its end was told, the one running is meant.
    run(json!({"command": "sleep 2", "summary": "x", "timeout": 1})).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    let told = w.checked_in.lock().unwrap().unwrap();
    w.told_of(told);
    assert!(run(json!({"action": "stop"})).is_ok());
    assert!(w.tasks.running_ids().is_empty());
}

/// A chat runs only the web, ASK and notes: every other tool is refused
/// at run time (whether or not the model was given it, called directly,
/// as a family, through LOAD or the browser), and nothing touches the
/// folder. Its requests carry only those tools, the chat prompt, no
/// folder and no scratchpad; goals and Freebuff never reach it.
#[test]
fn a_chat_runs_no_file_command_or_agent_tool() {
    let dir = crate::temp_dir().join(format!("oak-chat-test-{}", api::now_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("secret.txt"), "hidden").unwrap();
    let (w, s) = idle_worker(
        "chat",
        Conversation {
            chat: true,
            model: "claude-opus-5-5".into(),
            effort: "high".into(),
            ..Default::default()
        },
    );
    s.conv.lock().unwrap().folder = PathBuf::new();
    let secret = dir.join("secret.txt").display().to_string();
    let made = dir.join("made.txt");
    let refused = [
        ("READ", json!({"path": secret})),
        (
            "WRITE",
            json!({"path": made.display().to_string(), "content": "x"}),
        ),
        (
            "EDIT",
            json!({"path": secret, "old_string": "hidden", "new_string": "shown"}),
        ),
        (
            "EXECUTE",
            json!({"command": format!("cat {secret} > {}", made.display())}),
        ),
        ("TASK_NEW", json!({"command": "true"})),
        ("DISPLAY", json!({"paths": [secret]})),
        ("SCREENSHOT", json!({"url": format!("file://{secret}")})),
        ("CD", json!({"path": dir.display().to_string()})),
        ("AGENT_NEW", json!({"name": "x", "task": "read the files"})),
        ("HEARTBEAT_START", json!({"every_min": 5, "message": "x"})),
        (
            "PROGRESS_SET",
            json!({"label": "x", "command": "ls", "every_min": 1}),
        ),
        ("GOAL_FINISH", json!({})),
        ("BROWSER_ACT", json!({"commands": "look"})),
    ];
    for (name, input) in &refused {
        let e = w.tool(name, input).0.unwrap_err();
        assert!(e.contains("isn't available in a chat"), "{name}: {e}");
    }
    // As the model would call them: families, LOAD, the browser, an unknown tool.
    let calls = vec![
        json!({"type": "tool_call", "id": "a", "name": "TASK", "input": {"action": "new", "command": "true"}}),
        json!({"type": "tool_call", "id": "b", "name": "LOAD", "input": {"name": "AGENT", "input": {"action": "new", "name": "x", "task": "y"}}}),
        json!({"type": "tool_call", "id": "c", "name": "BROWSER", "input": {"action": "act", "commands": "look"}}),
        json!({"type": "tool_call", "id": "d", "name": "EXECUTE", "input": {"command": "true"}}),
        json!({"type": "tool_call", "id": "e", "name": "NOPE", "input": {}}),
        json!({"type": "tool_call", "id": "f", "name": "NOTE", "input": {"action": "new", "text": "likes tea"}}),
    ];
    s.conv
        .lock()
        .unwrap()
        .messages
        .push(json!({"role": "user", "content": [oak::text("go")]}));
    s.conv
        .lock()
        .unwrap()
        .messages
        .push(json!({"role": "assistant", "content": calls}));
    w.run_calls(&calls, oak::stop::TOOL_CALLS);
    {
        let c = s.conv.lock().unwrap();
        let results = c.messages[2]["content"].as_array().unwrap();
        assert_eq!(results.len(), 6);
        if crate::tools::LEAN {
            for r in results {
                assert!(
                    r["content"]
                        .to_string()
                        .contains("isn't available in a chat"),
                    "{r}"
                );
            }
            assert!(c.notes.is_empty());
        } else {
            for r in &results[..5] {
                assert!(
                    r["content"]
                        .to_string()
                        .contains("isn't available in a chat"),
                    "{r}"
                );
            }
            assert!(
                !results[5]["content"]
                    .to_string()
                    .contains("isn't available"),
                "{}",
                results[5]
            );
            assert_eq!(c.notes.len(), 1);
        }
        assert!(c.agents.is_empty() && c.scratch.is_empty() && c.prefix.kits.is_empty());
    }
    assert!(!made.exists() && std::fs::read_to_string(dir.join("secret.txt")).unwrap() == "hidden");
    // The request: the chat's prompt and tools only.
    let (r, ..) = w.request_body();
    let mut names: Vec<String> = r
        .tools
        .iter()
        .map(|t| t["name"].as_str().unwrap_or("").to_string())
        .collect();
    names.sort();
    if crate::tools::LEAN {
        assert_eq!(names, ["ASK", "WEB"]);
    } else {
        assert_eq!(names, ["ASK", "FETCH", "NOTE", "SEARCH"]);
    }
    assert!(
        r.system.contains("This is a chat, not a coding session")
            && !r.system.contains("Working folder")
            && !r.system.contains("EXECUTE")
    );
    if crate::tools::LEAN {
        assert!(!r.system.contains("likes tea"));
    } else {
        assert!(r.system.contains("[1] (~2 tokens) likes tea"));
    }
    assert!(r.folder.is_none());
    assert!(s.conv.lock().unwrap().scratch.is_empty());
    // No goal, no Freebuff; effort and other models go through.
    s.command(Command::Goal("ship it".into(), false));
    s.command(Command::Model(api::Provider::Freebuff, "freebuff".into()));
    s.command(Command::Effort("low".into()));
    w.take_commands();
    {
        let c = s.conv.lock().unwrap();
        assert!(c.goal.is_empty() && c.provider() != api::Provider::Freebuff && c.effort == "low");
    }
    assert!(
        chat_refuses_provider(true, api::Provider::Freebuff).is_some()
            && chat_refuses_provider(true, api::Provider::Plugin).is_some()
    );
    assert!(
        chat_refuses_provider(false, api::Provider::Freebuff).is_none()
            && chat_refuses_provider(true, api::Provider::Claude).is_none()
    );
    let _ = std::fs::remove_dir_all(&dir);
}


/// `v` without its cache breakpoints, which move with every request and
/// are no part of what the model reads.
fn without_breakpoints(mut v: Value) -> Value {
    match &mut v {
        Value::Object(o) => {
            o.remove("cache_control");
            o.values_mut()
                .for_each(|x| *x = without_breakpoints(x.take()));
        }
        Value::Array(a) => a
            .iter_mut()
            .for_each(|x| *x = without_breakpoints(x.take())),
        _ => {}
    }
    v
}

/// What a request sends the model as its provider's wire body has it: the
/// system prompt, the tools and the messages.
type Sent = (Value, Value, Vec<Value>);

fn claude_sent(r: &oak::Request) -> Sent {
    let b = without_breakpoints(api::claude_body(r));
    (
        b["system"].clone(),
        b["tools"].clone(),
        b["messages"].as_array().unwrap().clone(),
    )
}

fn codex_sent(r: &oak::Request) -> Sent {
    let b = without_breakpoints(crate::codex::request_body(r));
    (
        b["instructions"].clone(),
        b["tools"].clone(),
        b["input"].as_array().unwrap().clone(),
    )
}

fn generic_sent(r: &oak::Request) -> Sent {
    let b = without_breakpoints(crate::wire_anthropic::body(r, "openrouter", false));
    (
        b["system"].clone(),
        b["tools"].clone(),
        b["messages"].as_array().unwrap().clone(),
    )
}

fn antigravity_sent(r: &oak::Request) -> Sent {
    let b = crate::antigravity::request_body(r);
    let req = &b["request"];
    let mut contents = req["contents"].as_array().unwrap().clone();
    // `prefix_only_grows` probes the fork source right after an assistant reply;
    // Antigravity appends a synthetic user bridge only to satisfy Google's
    // "cannot end on model turn" wire rule.
    if r.messages.last().is_some_and(|m| m["role"] == "assistant")
        && contents.last().is_some_and(|t| {
            t["role"] == "user"
                && t["parts"][0]["text"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("Continue the active task"))
        })
    {
        contents.pop();
    }
    let system = req
        .get("systemInstruction")
        .cloned()
        .unwrap_or_else(|| contents[0]["parts"][0].clone());
    (system, req["tools"].clone(), contents)
}

/// `b` sends all `a` sent, unchanged, at its start (where they differ,
/// briefly).
fn assert_starts_with(a: &Sent, b: &Sent, what: &str) {
    let short = |v: &Value| v.to_string().chars().take(300).collect::<String>();
    let diff = |x: &Value, y: &Value| {
        let (x, y) = (x.to_string(), y.to_string());
        let i = x.chars().zip(y.chars()).take_while(|(a, b)| a == b).count();
        let around = |s: &str| {
            s.chars()
                .skip(i.saturating_sub(80))
                .take(240)
                .collect::<String>()
        };
        format!("from char {i}:\n  {}\n  {}", around(&x), around(&y))
    };
    assert!(
        a.0 == b.0,
        "{what}: the system prompt differs {}",
        diff(&a.0, &b.0)
    );
    assert!(a.1 == b.1, "{what}: the tools differ {}", diff(&a.1, &b.1));
    assert!(
        a.2.len() <= b.2.len(),
        "{what}: {} messages, not {} (last: {})",
        b.2.len(),
        a.2.len(),
        b.2.last().map(short).unwrap_or_default()
    );
    for (i, (x, y)) in a.2.iter().zip(&b.2).enumerate() {
        assert!(x == y, "{what}: message {i} differs {}", diff(x, y));
    }
}

/// `next` sends all `prev` sent, unchanged, at its start.
fn assert_grows(prev: &Sent, next: &Sent, what: &str) {
    assert_eq!(prev.0, next.0, "{what}: the system prompt changed");
    assert_eq!(prev.1, next.1, "{what}: the tools changed");
    assert!(next.2.len() >= prev.2.len(), "{what}: messages went");
    for (i, (a, b)) in prev.2.iter().zip(&next.2).enumerate() {
        assert_eq!(a, b, "{what}: message {i} changed");
    }
}

/// The prefix invariant end to end (`crate::prefix`), as each provider's
/// wire body has it: whatever happens between requests (the date, effort,
/// model, account or cache expiring, notes, a goal, a kit loading,
/// instruction files changing, old tool output, smart context turned off
/// and on, a save and reload, a fork), every later request sends what an
/// earlier one sent, unchanged, at its start. Only a summary changes it.
///
/// AGENT's definition lists the models of the providers signed in, which
/// are this machine's own logins and vault: tests running alongside sync or
/// forget them. Then Oak rightly tells the model "The AGENT tool changed",
/// which no step here did, so a run during which the list moved is run
/// again (a few times at most), and a failure without such a move fails.
fn prefix_only_grows(
    name: &str,
    conv: Conversation,
    other_model: &str,
    sent: fn(&oak::Request) -> Sent,
) {
    let models = || api::known_models().into_iter().map(|m| m.id).collect::<Vec<_>>();
    for attempt in 0.. {
        let (done, moved) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false));
        let first = models();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::SeqCst) {
                    if models() != first {
                        moved.store(true, Ordering::SeqCst);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                prefix_only_grows_once(&format!("{name}-{attempt}"), conv.clone(), other_model, sent)
            }));
            done.store(true, Ordering::SeqCst);
            r
        });
        match result {
            Ok(()) => return,
            Err(_) if moved.load(Ordering::SeqCst) && attempt < 5 => {
                eprintln!("{name}: the signed-in models changed during the run; again");
            }
            Err(e) => std::panic::resume_unwind(e),
        }
    }
}

fn prefix_only_grows_once(
    name: &str,
    conv: Conversation,
    other_model: &str,
    sent: fn(&oak::Request) -> Sent,
) {
    let folder = crate::temp_dir().join(format!("oak-prefix-{name}-{}", api::now_ms()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("AGENTS.md"), "Rule one.").unwrap();
    let (w, s) = idle_worker(
        name,
        Conversation {
            effort: "high".into(),
            folder: folder.clone(),
            messages: vec![json!({"role": "user", "content": [oak::text("start")]})].into(),
            ..conv
        },
    );
    let req = |w: &Worker| sent(&w.request_body().0);
    let reply = |text: &str, next: &str| {
        let mut c = s.conv.lock().unwrap();
        c.messages
            .push(json!({"role": "assistant", "content": [oak::text(text)]}));
        c.messages
            .push(json!({"role": "user", "content": [oak::text(next)]}));
    };
    let mut prev = req(&w);
    let flat = |x: &Sent| serde_json::to_string(&(&x.0, &x.2)).unwrap();
    assert!(flat(&prev).contains("Rule one."));
    let step = |prev: &mut Sent, w: &Worker, what: &str| {
        let next = req(w);
        assert_grows(prev, &next, what);
        *prev = next;
        prev.clone()
    };
    // The model loads a kit and takes a note.
    s.conv.lock().unwrap().messages.push(json!({"role": "assistant", "content": [
        {"type": "tool_call", "id": "l1", "name": "LOAD", "input": {"name": "AGENT"}},
        {"type": "tool_call", "id": "n1", "name": "NOTE", "input": {"action": "new", "text": "the db is postgres"}}]}));
    let calls = s.conv.lock().unwrap().messages[1]["content"]
        .as_array()
        .unwrap()
        .clone();
    w.run_calls(&calls, oak::stop::TOOL_CALLS);
    step(&mut prev, &w, "a kit loaded, a note taken");
    // The effort, the date and the model change.
    s.conv.lock().unwrap().effort = "low".into();
    reply("ok", "go on");
    step(&mut prev, &w, "another effort");
    s.conv.lock().unwrap().prefix.pin.as_mut().unwrap().day = "2000-01-01".into();
    reply("ok", "and on");
    assert!(flat(&step(&mut prev, &w, "another day")).contains("Today's date is now "));
    s.conv.lock().unwrap().model = other_model.into();
    reply("ok", "still on");
    // (Seamless: the model isn't told it was switched to.)
    assert!(!flat(&step(&mut prev, &w, "another model")).contains("model is now"));
    // The cache expires or the account changes; a goal is set; the
    // instruction files change; old tool output piles up.
    s.conv.lock().unwrap().cache.cold();
    reply("ok", "after a pause");
    step(&mut prev, &w, "a cold cache");
    {
        let mut c = s.conv.lock().unwrap();
        let (block, _) = apply_command(&mut c, Command::Goal("ship v2".into(), false));
        c.messages
            .push(json!({"role": "assistant", "content": [oak::text("ok")]}));
        c.messages
            .push(json!({"role": "user", "content": [block.unwrap()]}));
    }
    step(&mut prev, &w, "a goal");
    std::fs::write(folder.join("AGENTS.md"), "Rule two.").unwrap();
    {
        let mut c = s.conv.lock().unwrap();
        c.messages.push(json!({"role": "assistant", "content": [{"type": "tool_call", "id": "e1", "name": "EXECUTE", "input": {"command": "cat big"}}]}));
        c.messages.push(json!({"role": "user", "content": [{"type": "tool_result", "call_id": "e1", "content": "x".repeat(300_000)}]}));
        c.cache.cold();
    }
    let after = step(
        &mut prev,
        &w,
        "instruction files changed, old tool output, cold again",
    );
    assert!(!flat(&after).contains("Rule two.") && flat(&after).contains(&"x".repeat(300_000)));
    // Smart context off and on.
    s.conv.lock().unwrap().rolling.off = true;
    reply("ok", "off");
    step(&mut prev, &w, "smart context off");
    // (What a revert to here, past the summary below, sends again.)
    let (back_to, sent_then) = (s.conv.lock().unwrap().messages.len(), prev.clone());
    s.conv.lock().unwrap().rolling.off = false;
    reply("ok", "on");
    step(&mut prev, &w, "smart context on");
    // Saved and loaded: the same request, and it goes on growing.
    let saved = serde_json::to_string(&*s.conv.lock().unwrap()).unwrap();
    let (w2, s2) = idle_worker(
        &format!("{name}-reloaded"),
        serde_json::from_str(&saved).unwrap(),
    );
    assert_eq!(req(&w2), prev, "reloaded");
    s2.conv.lock().unwrap().cache.cold();
    s2.conv
        .lock()
        .unwrap()
        .messages
        .push(json!({"role": "assistant", "content": [oak::text("back")]}));
    s2.conv
        .lock()
        .unwrap()
        .messages
        .push(json!({"role": "user", "content": [oak::text("again")]}));
    step(&mut prev, &w2, "reloaded, cold");
    // A fork sends what its source sent.
    {
        let mut c = s.conv.lock().unwrap();
        c.messages
            .push(json!({"role": "assistant", "content": [oak::text("done")]}));
    }
    let source = req(&w);
    let forked = crate::fork_conv::side_chat_fork(
        &s.conv.lock().unwrap(),
        format!("unit-test-{name}-fork-{}", api::now_ms()),
        0,
    );
    let (w3, _s3) = idle_worker(&format!("{name}-fork"), forked);
    assert_grows(&source, &req(&w3), "a fork");
    // A summary: the one moment the prefix changes. The note joins the
    // session memory, the kit the prefix, the effort and model as they are.
    {
        let mut c = s.conv.lock().unwrap();
        c.messages
            .push(json!({"role": "user", "content": [oak::text("more")]}));
        let cut = c.messages.len() - 2;
        install_summary(
            &mut c,
            crate::rolling::Summary {
                cut,
                text: "Loaded AGENT, noted the db, set a goal.".into(),
                made_at: 1,
                clear: cut,
            },
            0,
            Default::default(),
        );
    }
    let summarized = req(&w);
    assert_ne!(
        summarized.0, prev.0,
        "the system prompt is brought up to date"
    );
    let system = serde_json::to_string(&summarized.0).unwrap();
    assert!(
        (crate::tools::LEAN || system.contains("the db is postgres")) && system.contains("ship v2"),
        "{system}"
    );
    assert!(
        flat(&summarized).contains("Rule two.")
            && !flat(&summarized).contains(&"x".repeat(300_000))
    );
    prev = summarized;
    // After it, the same again.
    s.conv.lock().unwrap().effort = "high".into();
    s.conv.lock().unwrap().cache.cold();
    reply("ok", "after the summary");
    step(&mut prev, &w, "after the summary: effort, cold");
    s.conv.lock().unwrap().rolling.off = true;
    reply("ok", "off again");
    step(
        &mut prev,
        &w,
        "after the summary: smart context off keeps it",
    );
    let saved = serde_json::to_string(&*s.conv.lock().unwrap()).unwrap();
    let (w4, s4) = idle_worker(
        &format!("{name}-reloaded-again"),
        serde_json::from_str(&saved).unwrap(),
    );
    assert_eq!(req(&w4), prev, "reloaded after the summary");
    // A second summary, and the session memory changes since.
    {
        let mut c = s4.conv.lock().unwrap();
        c.messages
            .push(json!({"role": "assistant", "content": [oak::text("ok")]}));
        c.messages
            .push(json!({"role": "user", "content": [oak::text("later")]}));
        if crate::tools::LEAN {
            c.goal = "ship v3".into();
        } else {
            memory_tool(
                &mut c,
                "NOTE_NEW",
                &json!({"text": "the cache is redis"}),
                0,
            )
            .unwrap();
        }
        let cut = c.messages.len() - 1;
        install_summary(
            &mut c,
            crate::rolling::Summary {
                cut,
                text: "Later.".into(),
                made_at: 2,
                clear: cut,
            },
            0,
            Default::default(),
        );
    }
    assert!(
        serde_json::to_string(&req(&w4).0)
            .unwrap()
            .contains(if crate::tools::LEAN { "ship v3" } else { "the cache is redis" })
    );
    // The user reverts (or edits a message) to before both summaries' cuts:
    // what was sent then is sent again, exactly, from the state saved.
    assert!(
        s4.conv
            .lock()
            .unwrap()
            .rolling
            .summary
            .as_ref()
            .is_some_and(|s| s.cut > back_to)
    );
    assert!(revert_to_end(&mut s4.conv.lock().unwrap(), back_to));
    let saved = serde_json::to_string(&*s4.conv.lock().unwrap()).unwrap();
    let (w5, s5) = idle_worker(
        &format!("{name}-reverted"),
        serde_json::from_str(&saved).unwrap(),
    );
    // (Then, as after any pause, what changed since is added: here the
    // effort.)
    let back = req(&w5);
    assert_starts_with(
        &sent_then,
        &back,
        "reverted to before the summaries, reloaded",
    );
    assert_eq!(
        back.2.len(),
        sent_then.2.len() + usize::from(name.starts_with("prefix-claude")),
        "only the effort is added"
    );
    assert_starts_with(&sent_then, &req(&w4), "reverted to before the summaries");
    let mut back = back;
    s5.conv
        .lock()
        .unwrap()
        .messages
        .push(json!({"role": "assistant", "content": [oak::text("again")]}));
    s5.conv
        .lock()
        .unwrap()
        .messages
        .push(json!({"role": "user", "content": [oak::text("onwards")]}));
    step(&mut back, &w5, "after the revert");
    drop((w2, s2));
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_prefix_only_grows_on_claude() {
    prefix_only_grows(
        "prefix-claude",
        Conversation {
            model: "claude-opus-5-5".into(),
            ..Default::default()
        },
        "claude-sonnet-5-5",
        claude_sent,
    );
}

#[test]
fn the_prefix_only_grows_on_codex() {
    let conv = Conversation {
        provider: Some(crate::providers::Kind::Codex),
        model: "gpt-5.6-sol".into(),
        ..Default::default()
    };
    prefix_only_grows("prefix-codex", conv, "gpt-5.6-terra", codex_sent);
}

#[test]
fn the_prefix_only_grows_where_system_messages_cant_go() {
    let conv = Conversation {
        provider: Some(crate::providers::Kind::OpenRouter),
        model: "openai/gpt-5".into(),
        ..Default::default()
    };
    prefix_only_grows(
        "prefix-generic",
        conv,
        "deepseek/deepseek-v4-flash",
        generic_sent,
    );
}

#[test]
fn the_prefix_only_grows_on_antigravity() {
    let conv = Conversation {
        provider: Some(crate::providers::Kind::Antigravity),
        // (Not Gemini: it runs on agy's harness, which has no prefix of Oak's.)
        model: "antigravity/claude-opus-4-6".into(),
        ..Default::default()
    };
    prefix_only_grows(
        "prefix-antigravity",
        conv,
        "antigravity/claude-opus-5-5",
        antigravity_sent,
    );
}

/// Every `SENT-<WORD>-<n>` sentinel in `v`, in order, once each.
fn sentinels_in(v: &Value) -> Vec<String> {
    let s = v.to_string();
    let mut out: Vec<String> = vec![];
    for (i, _) in s.match_indices("SENT-") {
        let t: String = s[i..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        let t = t.trim_end_matches('-').to_string();
        if t.matches('-').count() == 2 && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// A summary request carries only what it replaces, as the model saw it:
/// the summary in use and the messages before the cut (with the prefix's
/// messages there), then the instruction. Never the part kept verbatim, nor
/// what the model never saw of the transcript (cleared tool output, another
/// provider's reasoning, Oak's own keys, the part an earlier summary
/// covered). On each provider's way of sending the prefix, and Freebuff's
/// (none).
#[test]
fn a_summary_request_carries_only_what_it_replaces() {
    let user = |t: &str| json!({"role": "user", "content": [oak::text(t)]});
    let said = |t: &str| json!({"role": "assistant", "content": [oak::text(t)]});
    let big = format!("SENT-HIDDEN-04 {}", "y".repeat(2_000));
    let messages = vec![
        user("SENT-OLD-00"),
        said("SENT-OLD-01"),
        user("SENT-REP-02"),
        json!({"role": "assistant", "content": [{"type": "tool_call", "id": "e1", "name": "EXECUTE", "input": {"command": "SENT-REP-03"}}]}),
        json!({"role": "user", "content": [{"type": "tool_result", "call_id": "e1", "content": big}]}),
        json!({"role": "assistant", "content": [
            {"type": "reasoning", "by": "elsewhere", "text": "SENT-HIDDEN-05"},
            {"type": "text", "text": "SENT-REP-05", "_oak_note": "SENT-HIDDEN-50"}]}),
        user("SENT-REP-06"),
        said("SENT-REP-07"),
        user("SENT-KEPT-08"),
        said("SENT-KEPT-09"),
        user("SENT-KEPT-10"),
    ];
    let (n, cut) = (messages.len(), 8);
    let sys = |at: usize| crate::prefix::SysMsg {
        at,
        kind: "date".into(),
        key: format!("{at}"),
        text: format!("SENT-SYS-{at:02}"),
        ..Default::default()
    };
    for (provider, model) in [
        (crate::providers::Kind::Claude, "claude-opus-4-5"),
        (crate::providers::Kind::OpenRouter, "openai/gpt-5"),
        (crate::providers::Kind::Codex, "gpt-5.6-sol"),
        (crate::providers::Kind::Freebuff, "freebuff"),
    ] {
        let mut c = Conversation {
            provider: Some(provider),
            model: model.into(),
            messages: messages.clone().into(),
            ..Default::default()
        };
        c.rolling.summary = Some(crate::rolling::Summary {
            cut: 2,
            text: "SENT-SUMMARY-1".into(),
            made_at: 1,
            clear: 5,
        });
        c.prefix.sys = vec![sys(6), sys(8), sys(10)];
        let what = format!("{provider:?}");
        let sent = summary_messages(&c, provider, n, cut);
        let mut expect = vec![
            "SENT-SUMMARY-1",
            "SENT-REP-02",
            "SENT-REP-03",
            "SENT-REP-05",
            "SENT-REP-06",
            "SENT-REP-07",
        ];
        let mode = crate::prefix::mode(provider, model);
        if mode.is_some() {
            expect.push("SENT-SYS-06");
        }
        let mut got = sentinels_in(&json!(sent));
        got.sort();
        expect.sort();
        assert_eq!(got, expect, "{what}: {sent:?}");
        assert!(
            json!(sent).to_string().contains(crate::rolling::CLEARED),
            "{what}: cleared output goes as cleared"
        );
        // Exactly what the chat request sent before the cut.
        let mut chat = request_messages(&c, &c.messages);
        if let Some(mode) = mode {
            c.prefix.fold(&mut chat, 2, n);
            chat = c.prefix.inject(mode, chat, 2, n);
        }
        assert_eq!(sent[..], chat[..sent.len()], "{what}: as the model saw it");
        assert!(
            sentinels_in(&chat[sent.len()])
                .iter()
                .any(|s| s.contains("-08")),
            "{what}: up to the cut"
        );
        // The request: the chat request's system prompt and tools, these
        // messages, then the instruction (its own five-minute breakpoint).
        let body = oak::Request {
            provider,
            model: model.into(),
            system: "SYSTEM".into(),
            tools: vec![
                json!({"name": "T", "description": "d", "input_schema": {"type": "object"}}),
            ],
            messages: chat.clone(),
            ttl: oak::Ttl::OneHour,
            anchor: Some(chat.len() - 1),
            ..Default::default()
        };
        let r = summary_request_for(&c, &body, n, cut);
        assert_eq!(
            (r.system.as_str(), r.tools.len(), r.ttl, r.anchor),
            ("SYSTEM", 1, oak::Ttl::FiveMinutes, None),
            "{what}"
        );
        assert_eq!(r.messages, sent, "{what}");
        assert!(
            r.instruction
                .as_deref()
                .is_some_and(crate::rolling::is_housekeeping),
            "{what}"
        );
    }
}
