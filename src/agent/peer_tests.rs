//! Both ends in one Oak: what computer `LOOP` is asked, this Oak answers,
//! as if `LOOP` had asked it.

use super::*;
use crate::peers::Link;

const LOOP: &str = "loop-computer";
static ONE: Mutex<()> = Mutex::new(());
/// What was asked, by name, and whether the other computer can be reached.
static ASKED: Mutex<Vec<String>> = Mutex::new(vec![]);
static AWAY: AtomicBool = AtomicBool::new(false);

fn other() -> Computer {
    Computer { id: LOOP.into(), name: "Desk".into(), os: "linux".into(), online: true, link: Link::Linked }
}

pub(crate) fn called(to: &str, m: &str, p: &Value) -> Option<Result<Value, Fail>> {
    if to != LOOP {
        return None;
    }
    if AWAY.load(Ordering::SeqCst) {
        return Some(Err(Fail::Away("Desk isn't on.".into())));
    }
    ASKED.lock().unwrap().push(m.to_string());
    Some(asked(&other(), m, p.clone()).map_err(Fail::No))
}

fn say(role: &str, words: &str) -> Value {
    json!({"role": role, "content": [{"type": "text", "text": words}]})
}

/// A conversation as another computer started it, no worker running it.
fn theirs(key: &str) -> Session {
    let conv = Conversation {
        id: format!("theirs-{key}"),
        title: "Look around".into(),
        titled: true,
        folder: "/srv/project".into(),
        model: "claude-opus-5-5".into(),
        effort: "high".into(),
        parent: Some(format!("{ELSEWHERE}{LOOP}:{key}")),
        agent_id: 3,
        from: Some(From { computer: LOOP.into(), name: "Laptop".into(), key: key.into(), ..Default::default() }),
        ..Default::default()
    };
    let (s, w) = Session::with_worker(conv, Default::default(), false, Tasks::open(""));
    // (Kept, so that waking it isn't an error.)
    std::mem::forget(w);
    SESSIONS.lock().unwrap().insert(format!("theirs-{key}"), s.clone());
    host(&s);
    s
}

/// The mirror of `theirs(key)`, started already.
fn mine(key: &str) -> Session {
    let mut conv = mirror(key.into(), &other(), json!({"model": "claude-opus-5-5"}));
    conv.peer.as_mut().unwrap().start = Value::Null;
    (conv.parent, conv.agent_id, conv.title, conv.titled) = (Some(format!("{key}-parent")), 3, "Look around".into(), true);
    Session::start_with(conv, Default::default(), Tasks::open(""))
}

/// One look, taken in; how much came.
fn sync(key: &str) -> usize {
    let mut have = have_of(LOOP);
    have.retain(|k, _| k == key);
    // (Only this test's.)
    let e = hosted(LOOP, key).and_then(|h| h.look(key, &have[key]));
    let n = e.as_ref().map_or(0, |e| e.to_string().len());
    if let Some(e) = e {
        take_entry(LOOP, e);
    }
    n
}

fn until(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_patch_gives_the_new_text() {
    for (a, b) in [("", "abc"), ("abc", ""), ("aaa", "aaaa"), ("aé", "aè"), ("héllo", "héllö wörld"), ("same", "same"), ("abcabc", "abc"), ("日本", "日木本")] {
        assert_eq!(patched(a, &diff(a, b)).as_deref(), Some(b), "{a} to {b}");
    }
    // One of something else is no patch, not a panic.
    assert_eq!(patched("ab", &diff("a long text", "a long word")), None);
    assert_eq!(patched("é", &json!({"at": 1, "end": 0, "put": ""})), None);
}

#[test]
fn a_mirror_follows_what_runs_there() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    crate::peers::pretend(vec![other()], vec![]);
    let key = "peer-follow";
    let (there, here) = (theirs(key), mine(key));
    there.conv.lock().unwrap().messages.push(say("user", "Hello"));
    there.live.lock().unwrap().busy = true;
    sync(key);
    let same = || assert_eq!(here.conv.lock().unwrap().messages, there.conv.lock().unwrap().messages);
    same();
    assert!(here.live.lock().unwrap().busy);
    assert_eq!(here.conv.lock().unwrap().folder, PathBuf::from("/srv/project"));
    assert_eq!(sync(key), 0, "nothing new, nothing sent");

    // A reply streaming in goes as what is added.
    let long = "word ".repeat(4000);
    there.live.lock().unwrap().blocks = vec![json!({"type": "text", "text": long})];
    assert!(sync(key) > 20_000);
    there.live.lock().unwrap().blocks = vec![json!({"type": "text", "text": format!("{long}and more")})];
    assert!(sync(key) < 400);
    assert_eq!(here.live.lock().unwrap().blocks, there.live.lock().unwrap().blocks);

    // Then it is a message, and only that message comes.
    {
        there.live.lock().unwrap().blocks.clear();
        let mut c = there.conv.lock().unwrap();
        c.messages.push(say("assistant", "One"));
        c.messages.push(say("user", "Two"));
    }
    sync(key);
    same();
    // That Oak was restarted: it finds what is here by its name.
    host(&there);
    there.conv.lock().unwrap().messages.push(say("assistant", "Three"));
    let e = hosted(LOOP, key).unwrap().look(key, &have_of(LOOP)[key]).unwrap();
    assert_eq!((e["cut"].as_u64(), e["messages"].as_array().unwrap().len()), (Some(3), 1));
    take_entry(LOOP, e);
    same();
    // A revert there parts from what is here; what is before it stays.
    {
        let mut c = there.conv.lock().unwrap();
        c.messages.truncate(1);
        c.messages.push(say("assistant", "Another way"));
    }
    let e = hosted(LOOP, key).unwrap().look(key, &have_of(LOOP)[key]).unwrap();
    assert_eq!(e["cut"], 1);
    take_entry(LOOP, e);
    same();
    assert!(!here.active(), "closing Oak doesn't stop it");
    here.delete();
    until("the other end goes with it", || hosted(LOOP, key).is_none());
}

#[test]
fn a_parent_hears_from_an_agent_elsewhere_once() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    crate::peers::pretend(vec![other()], vec![]);
    let key = "peer-report";
    let conv = Conversation { id: format!("{key}-parent"), ..Default::default() };
    let (parent, w) = Session::with_worker(conv, Default::default(), false, Tasks::open(""));
    std::mem::forget(w);
    SESSIONS.lock().unwrap().insert(format!("{key}-parent"), parent.clone());
    let (there, here) = (theirs(key), mine(key));
    there.conv.lock().unwrap().from.as_mut().unwrap().tell(agent_message("agent 3 (Look around)", true, "Found it"));
    let e = hosted(LOOP, key).unwrap().look(key, &have_of(LOOP)[key]).unwrap();
    // (The same again, as when an answer is late.)
    take_entry(LOOP, e.clone());
    take_entry(LOOP, e);
    let inbox = parent.conv.lock().unwrap().inbox.clone();
    assert_eq!(inbox.len(), 1);
    assert_eq!(parse_agent_message(&inbox[0]), Some(("agent 3 (Look around)", true, "Found it")));
    // Had here, it is let go there.
    sync(key);
    assert!(there.conv.lock().unwrap().from.as_ref().unwrap().out.is_empty());

    // Lost while it worked: the parent isn't left waiting.
    here.live.lock().unwrap().busy = true;
    take_entry(LOOP, json!({"key": key, "gone": true}));
    let inbox = parent.conv.lock().unwrap().inbox.clone();
    assert!(inbox.len() == 2 && inbox[1].contains("deleted on Desk"), "{inbox:?}");
    there.delete();
    here.delete();
    parent.delete();
}

#[test]
fn what_is_done_here_goes_there_after_a_lost_connection_too() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    crate::peers::pretend(vec![other()], vec![]);
    let key = "peer-send";
    let (there, here) = (theirs(key), mine(key));
    AWAY.store(true, Ordering::SeqCst);
    here.send("Do this".into(), vec![]);
    until("it says it waits", || here.live.lock().unwrap().error.as_deref().is_some_and(|e| e.starts_with("Desk isn't on")));
    assert!(there.live.lock().unwrap().queued.is_empty());
    AWAY.store(false, Ordering::SeqCst);
    crate::peers::bump();
    until("it is sent", || there.live.lock().unwrap().queued.len() == 1);
    until("it shows as handed over", || here.live.lock().unwrap().queued.iter().all(|q| q.steered));
    // Sent again, it isn't taken twice.
    let id = there.conv.lock().unwrap().from.as_ref().unwrap().seen[0].clone();
    asked(&other(), "send", json!({"key": key, "id": id, "text": "Do this"})).unwrap();
    assert_eq!(there.live.lock().unwrap().queued.len(), 1);
    // Taken up there, it no longer waits here.
    sync(key);
    assert_eq!(here.live.lock().unwrap().queued.len(), 1);
    there.live.lock().unwrap().queued.clear();
    sync(key);
    assert!(here.live.lock().unwrap().queued.is_empty());

    here.deliver("From its parent".into());
    until("a message for it", || there.conv.lock().unwrap().inbox == ["From its parent"]);
    here.request_pause();
    until("a pause", || there.pause_on());
    sync(key);
    assert!(here.pause_on());
    // Resumed there: here too.
    there.set_paused(false);
    sync(key);
    assert!(!here.pause_on());
    here.command(Command::Effort("low".into()));
    until("a command", || there.live.lock().unwrap().commands == [Command::Effort("low".into())]);

    // Its questions are answered from here.
    let asks = json!({"questions": [{"question": "Which?", "options": ["A", "B"]}]});
    there.live.lock().unwrap().ask = Some(Ask::new(&asks).unwrap());
    sync(key);
    {
        let mut l = here.live.lock().unwrap();
        let a = l.ask.as_mut().unwrap();
        a.pick(0, Some(1));
        a.sent = true;
    }
    until("the answer", || there.live.lock().unwrap().ask.as_ref().is_some_and(|a| a.sent && a.picked == [[false, true]]));

    // Not another computer's to work, and let go when they disconnect.
    let stranger = Computer { id: "someone-else".into(), ..other() };
    assert_eq!(asked(&stranger, "stop", json!({"key": key})), Err(DELETED_THERE.to_string()));
    only_linked(&[]);
    let c = there.conv.lock().unwrap();
    assert!(c.from.is_none() && c.parent.is_none() && c.paused);
    drop(c);
    assert!(!here.conv.lock().unwrap().peer.as_ref().unwrap().gone.is_empty());
    there.delete();
    here.delete();
}

#[test]
fn an_agent_can_name_a_computer() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let about = About { name: "Desk".into(), os: "linux".into(), folder: "/srv".into(), models: vec![PeerModel { id: "only-there".into(), name: "Only There".into(), provider: "claude".into(), efforts: vec![] }], ..Default::default() };
    crate::peers::pretend(vec![other()], vec![(LOOP.into(), about)]);
    let tool = tools::definitions_as(false, false, false, false);
    let agent = tool.as_array().unwrap().iter().find(|d| d["name"] == "AGENT").cloned();
    let props = agent.map(|a| a["input_schema"]["properties"].clone()).unwrap_or_else(|| tools::kit_help_for("AGENT", false, &Default::default()).into());
    let said = props.to_string();
    assert!(said.contains("Desk (linux; starts in /srv): only-there."), "{said}");
    assert_eq!(crate::peers::find("desk").unwrap().id, LOOP);
    assert!(crate::peers::find("Attic").unwrap_err().contains("Connected: Desk"));
    crate::peers::pretend(vec![], vec![]);
    assert!(crate::peers::find("Desk").unwrap_err().contains("No other computer"));
}
