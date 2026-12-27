use super::*;

fn folder(name: &str) -> PathBuf {
    let d = crate::temp_dir().join(format!("oak-test-move-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Nothing is ticked until the user ticks it; a folder stands for all in it,
/// and leaving one thing out of it leaves the rest.
#[test]
fn only_what_is_ticked_goes() {
    let d = folder("tick");
    std::fs::create_dir_all(d.join("a/b")).unwrap();
    for f in ["a/one", "a/b/two", "a/b/.env", "three"] {
        std::fs::write(d.join(f), f).unwrap();
    }
    let mut tree = Tree::new(vec![("Folder".into(), d.clone())]);
    assert!(tree.picked.is_empty() && !tree.has(&d));
    let went = |tree: &Tree| {
        let raw = pack(&tree.picked, vec![], &AtomicU64::new(0)).unwrap();
        let mut a = tar::Archive::new(flate2::read::GzDecoder::new(&raw[..]));
        let mut names: Vec<String> = a.entries().unwrap().map(|e| format!("/{}", e.unwrap().path().unwrap().display()).replace(&there(&d), "")).collect();
        names.sort();
        names
    };
    assert!(went(&tree).is_empty());
    tree.set(&d.join("a"), true);
    assert_eq!(went(&tree), ["/a/b/.env", "/a/b/two", "/a/one"]);
    assert!(tree.has(&d.join("a/b/two")) && tree.partly(&d) && !tree.has(&d.join("three")));
    tree.set(&d.join("a/b/two"), false);
    assert_eq!(went(&tree), ["/a/b/.env", "/a/one"]);
    tree.set(&d, true);
    assert_eq!((tree.picked.len(), went(&tree).len()), (1, 4));
}

/// Files come back to their places; one changed here meanwhile stays, with
/// the other beside it.
#[test]
fn changes_come_back_beside_ones_made_here() {
    let d = folder("back");
    let (same, both) = (d.join("same"), d.join("both"));
    std::fs::write(&same, "there").unwrap();
    std::fs::write(&both, "there").unwrap();
    let raw = pack(&[same.clone(), both.clone()].into(), vec![], &AtomicU64::new(0)).unwrap();
    let old = std::fs::File::options().write(true).open(&same).unwrap();
    old.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1000)).unwrap();
    std::fs::write(&both, "here").unwrap();
    let got = unpack(&raw[..], 2_000_000, None).unwrap();
    assert_eq!(got, std::slice::from_ref(&both));
    assert_eq!(std::fs::read_to_string(&both).unwrap(), "here");
    assert_eq!(std::fs::read_to_string(format!("{}{OTHER}", both.display())).unwrap(), "there");
    // Started there: into a folder of this computer's.
    let to = folder("own");
    let from = there(&d);
    unpack(&raw[..], 0, Some((&from, &to))).unwrap();
    assert_eq!(std::fs::read_to_string(to.join("same")).unwrap(), "there");
}

#[test]
fn reminders_go_and_come_back() {
    let now = api::now_ms();
    let t = Task { id: 4, name: "Look".into(), prompt: "look".into(), when: When::Every(30), next_at: now + 60_000, check: "true".into(), send_if: SendIf::Changes, until: now + 9_000_000, left: 2, quiet: true, ..Default::default() };
    let back = task(&timer(&t, now), "c", Path::new("/x")).unwrap();
    assert_eq!((back.when, back.send_if, back.left, back.until, back.check.as_str(), back.conv.as_str()), (t.when, t.send_if, 2, t.until, "true", "c"));
}

/// Against a real command center, which the private repository's
/// TestSessionWithApp starts: a conversation moves there with a file, a
/// reminder and its past, works there, and comes back with what it changed.
#[test]
#[ignore = "needs a command center"]
fn there_and_back() {
    let url = std::env::var("OAK_TEST_CENTER").expect("OAK_TEST_CENTER");
    crate::plugins::share_value(crate::remote::SHARED, Some(json!({"url": url, "token": "full"})));
    peers::pretend(vec![peers::Computer { id: CENTER.into(), name: "Command center".into(), os: "linux".into(), online: true, link: peers::Link::Linked }], vec![]);
    let until = |what: &str, f: &dyn Fn() -> bool| {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(40), "{what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let proj = instructions::user_home().join("proj");
    let put = || {
        let _ = std::fs::remove_dir_all(&proj);
        std::fs::create_dir_all(&proj).unwrap();
        for (f, text) in [("a.txt", "one\n"), ("gone.txt", "x"), ("secret.txt", "not ticked")] {
            std::fs::write(proj.join(f), text).unwrap();
            std::fs::File::options().write(true).open(proj.join(f)).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
        }
    };
    put();
    let say = |role: &str, blocks: Value| json!({"role": role, "content": blocks});
    let mut conv = Conversation { id: "1798000000001".into(), title: "Suvi".into(), titled: true, folder: proj.clone(), model: "claude-opus-5-6".into(), effort: "high".into(), ..Default::default() };
    conv.provider = Some(providers::Kind::from_id("claude").unwrap());
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    for m in [
        say("user", json!([{"type": "text", "text": "look"}, {"type": "image", "media_type": "image/png", "data": png}])),
        say("assistant", json!([{"type": "tool_call", "id": "toolu_old", "name": "READ", "input": {"path": "a.txt"}}])),
        say("user", json!([{"type": "tool_result", "call_id": "toolu_old", "content": "one"}])),
        say("assistant", json!([{"type": "text", "text": "Seen."}])),
    ] {
        conv.messages.push(m);
    }
    let id = conv.id.clone();
    schedule::change(|b| b.put(Task { prompt: "look at it".into(), conv: id.clone(), when: When::Every(90), quiet: true, ..Default::default() }, api::now_ms()));
    let s = Session::start_with(conv, Default::default(), crate::tasks::Tasks::open(""));
    let conv = send(&s, &[proj.join("a.txt"), proj.join("gone.txt")].into(), &Work::default()).unwrap();
    s.step_aside();
    std::fs::remove_dir_all(&proj).unwrap(); // (its "cloud computer" is this one)
    let s = Session::start_with(conv, Default::default(), crate::tasks::Tasks::open(""));
    crate::agent::peer::follow(CENTER);
    let all = |s: &Session| s.conv.lock().unwrap().messages.iter().map(|m| m.to_string()).collect::<Vec<_>>().join("\n");
    s.send("go on".into(), vec![]);
    until("its reply comes", &|| all(&s).contains("All done."));
    let text = all(&s);
    assert!(text.contains("a.txt\\ngone.txt") && !text.contains("secret.txt\\n"), "{text}");
    assert_eq!(text.matches("go on").count(), 1, "{text}");
    assert!(text.starts_with("{") && s.conv.lock().unwrap().messages.len() >= 8);
    // Saved there, then this computer's files as they were.
    until("it is saved", &|| ask(None, "export", json!({"key": id})).unwrap()["ready"] == true);
    put();
    let conv = fetch(&s, &Work::default()).unwrap();
    assert!(conv.peer.is_none() && conv.inbox.len() == 1 && conv.paused);
    assert_eq!(conv.folder, proj);
    assert_eq!(std::fs::read_to_string(proj.join("a.txt")).unwrap(), "one\ntwo\n");
    assert_eq!(std::fs::read_to_string(proj.join("b.txt")).unwrap(), "new\n");
    assert_eq!(std::fs::read_to_string(proj.join("secret.txt")).unwrap(), "not ticked");
    assert!(!proj.join("gone.txt").exists());
    let back: Vec<When> = schedule::book().tasks.iter().filter(|t| t.conv == id).map(|t| t.when).collect();
    assert_eq!(back, [When::Every(90)]);
    // What its model sees next pairs every call with its result.
    let sees = json!(agent::messages_to_move(&conv)).to_string();
    assert_eq!((sees.matches("\"tool_use\"").count(), sees.matches("\"tool_result\"").count()), (2, 2), "{sees}");
}

/// The menu's item opens the dialog, nothing is ticked in it, and a click
/// ticks; Cancel closes it.
#[test]
#[ignore]
fn whole_app_move_dialog() {
    use crate::app_hover_test::painted;
    let id = "movedialog-a";
    let (dir, mut h, mut app) = crate::app_hover_test::Headless::start("move-dialog", &[crate::app_hover_test::conv_json(id, id, json!([]))]);
    peers::pretend(vec![peers::Computer { id: CENTER.into(), name: "Command center".into(), os: "linux".into(), online: true, link: peers::Link::Linked }], vec![]);
    let proj = folder("dialog");
    std::fs::write(proj.join("notes.md"), "x").unwrap();
    app.sessions[id].conv.lock().unwrap().folder = proj.clone();
    app.settings.theme = crate::workbench::ID.into();
    app.settings.tabs = vec![id.into()];
    app.open(id.into());
    for _ in 0..3 {
        h.events(&mut app, vec![]);
    }
    let click = |h: &mut crate::app_hover_test::Headless, app: &mut App, at, button| {
        h.events(app, vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            h.events(app, vec![egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }]);
        }
        h.events(app, vec![]);
        painted(&h.events(app, vec![]))
    };
    let find = |seen: &[(String, Rect)], s: &str| seen.iter().rfind(|x| x.0.starts_with(s)).map(|x| x.1);
    let out = h.events(&mut app, vec![]);
    let left = app.settings.side_width;
    let tab = painted(&out).into_iter().filter(|x| x.0 == id && x.1.left() > left).min_by(|a, b| a.1.top().total_cmp(&b.1.top())).expect("no tab").1.center();
    let menu = click(&mut h, &mut app, tab, egui::PointerButton::Secondary);
    let item = find(&menu, "Move to command center").expect("no item").center();
    let seen = click(&mut h, &mut app, item, egui::PointerButton::Primary);
    assert!(find(&seen, "Nothing picked").is_some(), "{seen:?}");
    let place = find(&seen, "Working folder").expect("no folder");
    let seen = click(&mut h, &mut app, place.center(), egui::PointerButton::Primary);
    assert!(app.moving.as_ref().unwrap().tree.picked.is_empty(), "opening a folder ticked it");
    let file = find(&seen, "notes.md").expect("no file");
    let seen = click(&mut h, &mut app, file.center(), egui::PointerButton::Primary);
    assert!(app.moving.as_ref().unwrap().tree.has(&proj.join("notes.md")) && find(&seen, "Nothing picked").is_none());
    assert_eq!(app.moving.as_ref().unwrap().tree.picked.len(), 1);
    let seen = click(&mut h, &mut app, find(&seen, "Cancel").unwrap().center(), egui::PointerButton::Primary);
    assert!(app.moving.is_none() && find(&seen, "Pick the files").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
