//! Oak on Android: where the app starts (`main`), and an egui plugin
//! between the window and `OakActivity` (`Phone`) for what winit doesn't
//! do there: the keyboard, the clipboard, the bars around the screen, the
//! Back button, and what other apps share. The app itself is the same
//! (`lib.rs`), laid out for a narrow window (`look::narrow`).

use crate::*;
use eframe::egui::{Event, FullOutput, ImeEvent, Modifiers, OutputCommand, RawInput, SafeAreaInsets, ViewportCommand, ViewportId};
use oak_sys::android::{self as java, Event as Said};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub use egui_winit::winit::platform::android::activity::AndroidApp;

static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);

/// The app's `android_main`.
pub fn main(app: AndroidApp) {
    // SAFETY: the pointers are the running activity's.
    unsafe { java::init(app.vm_as_ptr(), app.activity_as_ptr()) };
    let files = app.internal_data_path().unwrap_or_else(|| "/data/data/io.github.thooton.oak/files".into());
    environment(&files);
    java::hooks(|| {}, || closing());
    *APP.lock().unwrap() = Some(app);
    if let Err(e) = crate::main() {
        log_crash(&format!("The window couldn't open: {e}"));
        java::call("fatal", &e.to_string());
    }
}

/// The app, for eframe.
pub(crate) fn app() -> Option<AndroidApp> {
    APP.lock().unwrap().clone()
}

/// What a login shell would have set: Oak and the commands it runs find
/// their folders by it.
fn environment(files: &std::path::Path) {
    let home = files.join("home");
    let tmp = files.parent().unwrap_or(files).join("cache/tmp");
    let _ = std::fs::create_dir_all(&home);
    let _ = std::fs::create_dir_all(&tmp);
    let set = |k: &str, v: &std::path::Path| {
        // SAFETY: no thread of Oak's runs yet.
        unsafe { std::env::set_var(k, v) }
    };
    set("HOME", &home);
    set("TMPDIR", &tmp);
    set("SHELL", "/system/bin/sh".as_ref());
    if let Some(libs) = libraries() {
        set("OAK", &libs.join("liboakrun.so"));
        set("OAK_LIBS", &libs);
    }
    let _ = std::env::set_current_dir(&home);
}

/// The folder Android unpacked the app's libraries to (`liboak.so`, the
/// launcher, the plugins that come with it).
fn libraries() -> Option<PathBuf> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    let line = maps.lines().find(|l| l.ends_with("/liboak.so"))?;
    Some(PathBuf::from(&line[line.find('/')?..]).parent()?.to_path_buf())
}

/// Between egui and Android, each frame.
#[derive(Default)]
struct Phone {
    /// A text field has the keyboard, and it is up or coming.
    typing: bool,
    /// The composed text shown, if any.
    composing: bool,
    /// The bars and the keyboard, in physical pixels.
    bars: [f32; 4],
    keyboard: f32,
    /// The finger was lifted this frame.
    tapped: bool,
    /// It is still to be taken away from where it was lifted.
    lifted: bool,
    /// Text for the next frame's paste.
    paste: Option<String>,
    /// egui was told that there is a touch screen.
    told: bool,
    /// A finger is down; and egui's scroll areas stand still for it.
    down: bool,
    still: bool,
}

impl Phone {
    /// A finger put down stops what runs on after the last one (egui's
    /// scroll areas would go on under it until it moves), and then clicks
    /// nothing there: it only caught it.
    fn catch(&mut self, ctx: &egui::Context, events: &mut Vec<Event>) {
        // winit lets go where the finger last moved to, not where it left: a
        // flick quicker than a frame would be a tap where it began.
        let mut i = 0;
        while i + 1 < events.len() {
            if let (Event::Touch { phase: egui::TouchPhase::End, pos, .. }, Event::PointerButton { pos: at, pressed: false, .. }) = (&events[i], &events[i + 1])
                && pos != at
            {
                let pos = *pos;
                events.insert(i + 1, Event::PointerMoved(pos));
                if let Event::PointerButton { pos: at, .. } = &mut events[i + 2] {
                    *at = pos;
                }
            }
            i += 1;
        }
        let mut landed = None;
        for (i, e) in events.iter().enumerate() {
            match e {
                Event::PointerButton { pressed: true, pos, .. } => {
                    landed = Some((i, *pos));
                    self.down = true;
                }
                Event::PointerButton { .. } | Event::PointerGone => self.down = false,
                _ => {}
            }
        }
        let still = self.down || landed.is_some();
        if still != self.still {
            self.still = still;
            ctx.all_styles_mut(|s| s.spacing.scroll.kinetic.decay_time = if still { 0.0 } else { oak_render::coast::DECAY });
        }
        // (There and back in no time: a drag, to egui, that went nowhere.)
        if let Some((i, pos)) = landed
            && oak_render::coast::caught(ctx, pos)
        {
            events.splice(i + 1..i + 1, [Event::PointerMoved(pos + vec2(1000.0, 0.0)), Event::PointerMoved(pos)]);
        }
    }
}

/// Puts `Phone` in, as the window opens.
pub(crate) fn install(ctx: &egui::Context) {
    let wake = ctx.clone();
    java::hooks(move || wake.request_repaint(), || closing());
    ctx.add_plugin(Phone::default());
}

fn key(events: &mut Vec<Event>, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
    }
}

/// A file another app gave, as if dropped on the window.
#[derive(Debug)]
struct Given(PathBuf);

impl egui::DroppedFile for Given {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

impl egui::Plugin for Phone {
    fn debug_name(&self) -> &'static str {
        "android"
    }

    fn input_hook(&mut self, ctx: &egui::Context, raw: &mut RawInput) {
        // The Back button closes what is open, as Escape does; with
        // nothing to close it goes back a page (`App::phone_back`).
        for e in &mut raw.events {
            if let Event::Key { key, physical_key, .. } = e
                && *key == Key::BrowserBack
            {
                *key = Key::Escape;
                *physical_key = Some(Key::BrowserBack);
            }
        }
        // egui has its scroll areas follow a finger only once it knew one, which
        // is too late for the first: one that isn't there comes before it.
        if !std::mem::replace(&mut self.told, true) {
            let (device_id, id) = (egui::TouchDeviceId(0), egui::TouchId(0));
            raw.events.insert(0, Event::Touch { device_id, id, phase: egui::TouchPhase::Cancel, pos: egui::Pos2::ZERO, force: None });
        }
        self.catch(ctx, &mut raw.events);
        self.tapped = raw.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: false, .. }));
        // A lifted finger is nowhere at once, but what was clicked (a link in
        // a text) looks for the pointer there: it goes a frame later.
        if std::mem::take(&mut self.lifted) {
            raw.events.insert(0, Event::PointerGone);
        }
        let up = raw.events.iter().rposition(|e| matches!(e, Event::PointerButton { .. }));
        if let Some(up) = up
            && matches!(raw.events[up], Event::PointerButton { pressed: false, .. })
            && let Some(gone) = raw.events[up..].iter().position(|e| matches!(e, Event::PointerGone))
        {
            raw.events.remove(up + gone);
            self.lifted = true;
            ctx.request_repaint();
        }
        for said in java::take_events() {
            match said {
                Said::Insets { bars, keyboard } => {
                    self.bars = bars;
                    self.keyboard = keyboard;
                }
                Said::Preedit(text) => {
                    self.composing = !text.is_empty();
                    let n = text.chars().count();
                    raw.events.push(Event::Ime(ImeEvent::Preedit { text, active_range_chars: Some(n..n) }));
                }
                Said::Commit(text) => {
                    self.composing = false;
                    raw.events.push(Event::Ime(ImeEvent::Commit(text)));
                }
                Said::Delete { before, after } => raw.events.push(Event::Ime(ImeEvent::DeleteSurrounding { before_chars: before, after_chars: after })),
                Said::Newline => key(&mut raw.events, Key::Enter, Modifiers::NONE),
                Said::Key(name) => {
                    let k = match name.as_str() {
                        "backspace" => Key::Backspace,
                        "delete" => Key::Delete,
                        "enter" => Key::Enter,
                        "tab" => Key::Tab,
                        "left" => Key::ArrowLeft,
                        "right" => Key::ArrowRight,
                        "up" => Key::ArrowUp,
                        "down" => Key::ArrowDown,
                        _ => continue,
                    };
                    key(&mut raw.events, k, Modifiers::NONE);
                }
                Said::Edit(what) => match what.as_str() {
                    "copy" => raw.events.push(Event::Copy),
                    "cut" => raw.events.push(Event::Cut),
                    "paste" => self.paste = java::call("paste", ""),
                    _ => key(&mut raw.events, Key::A, Modifiers::COMMAND),
                },
                Said::File(path) => raw.dropped_files.push(Arc::new(Given(path))),
                Said::Shared(text) => SHARED.lock().unwrap().push(text),
                Said::Open(what) => *OPEN.lock().unwrap() = Some(what),
                Said::Toast(text) => view::toast(view::Tone::Bad, &text),
                Said::Speech(said) => dictation::system::heard(said, ctx),
                Said::Resume | Said::Stop => ctx.request_repaint(),
            }
        }
        if let Some(text) = self.paste.take().filter(|t| !t.is_empty()) {
            raw.events.push(Event::Paste(text));
        }
        let ppp = ctx.pixels_per_point();
        let [l, t, r, b] = self.bars.map(|v| v / ppp);
        raw.safe_area_insets = Some(SafeAreaInsets(egui::epaint::MarginF32 { left: l, top: t, right: r, bottom: b.max(self.keyboard / ppp) }));
    }

    fn output_hook(&mut self, ctx: &egui::Context, out: &mut FullOutput) {
        let o = &mut out.platform_output;
        o.commands.retain(|c| match c {
            OutputCommand::CopyText(text) => {
                java::call("copy", text);
                false
            }
            OutputCommand::OpenUrl(url) => {
                java::call("view", &url.url);
                false
            }
            _ => true,
        });
        if let Some(root) = out.viewport_output.get_mut(&ViewportId::ROOT) {
            root.commands.retain(|c| match c {
                ViewportCommand::RequestPaste => {
                    self.paste = java::call("paste", "");
                    ctx.request_repaint();
                    false
                }
                // (There is no window to close, move or resize; Oak goes to
                // the background as other apps do.)
                ViewportCommand::Minimized(true) => {
                    java::call("leave", "");
                    false
                }
                ViewportCommand::Minimized(_) | ViewportCommand::Maximized(_) | ViewportCommand::Focus | ViewportCommand::StartDrag | ViewportCommand::BeginResize(_) => false,
                _ => true,
            });
        }
        // (Taken, so that winit doesn't bring up a keyboard of its own,
        // which types keys only.)
        match o.ime.take() {
            Some(ime) => {
                let secret = ime.purpose == egui::viewport::IMEPurpose::Password;
                // Again on a tap: the user may have put the keyboard away.
                if !self.typing || (self.tapped && self.keyboard == 0.0) {
                    java::call("keyboard", &serde_json::json!({"lines": true, "secret": secret}).to_string());
                }
                if self.typing && (ime.should_interrupt_composition || (self.tapped && !self.composing)) {
                    java::call("restart-input", "");
                }
                self.typing = true;
            }
            None if self.typing => {
                self.typing = false;
                self.composing = false;
                java::call("no-keyboard", "");
            }
            None => {}
        }
    }
}

/// Text other apps shared, for the message box.
static SHARED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The conversations at work, and whether `watch` runs.
static AT_WORK: Mutex<std::collections::BTreeMap<String, agent::Session>> = Mutex::new(std::collections::BTreeMap::new());
static WATCHED: AtomicBool = AtomicBool::new(false);
/// The conversation of a tapped notification.
static OPEN: Mutex<Option<String>> = Mutex::new(None);

/// While conversations work: Android stops an app that isn't on the screen
/// unless it says it is at work, and it draws no frames there. So this runs
/// on a thread, which also tells the user of the ones that finish then.
fn watch() {
    let mut told = 0;
    loop {
        let mut done = vec![];
        let working = {
            let mut at_work = AT_WORK.lock().unwrap();
            at_work.retain(|id, s| {
                let busy = s.live.lock().unwrap().busy;
                if !busy {
                    done.push((id.clone(), s.conv.lock().unwrap().title.clone()));
                }
                busy
            });
            at_work.len()
        };
        if java::away() {
            for (id, title) in done {
                let title = if title.is_empty() { "Untitled".into() } else { title };
                java::call("notify", &serde_json::json!({"title": title, "body": "Finished working", "open": id, "tag": id}).to_string());
            }
        }
        if working != told {
            told = working;
            java::call("work", &match working {
                0 => String::new(),
                1 => "A conversation is working".into(),
                n => format!("{n} conversations are working"),
            });
        }
        if working == 0 {
            // (Unless another began meanwhile.)
            let at_work = AT_WORK.lock().unwrap();
            if at_work.is_empty() {
                WATCHED.store(false, Ordering::SeqCst);
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// `App::drafts`.
type Drafts = std::collections::HashMap<String, (String, Vec<serde_json::Value>)>;

impl App {
    /// Each frame, before anything is drawn.
    pub(crate) fn phone_tick(&mut self) {
        self.keep_drafts();
        for text in std::mem::take(&mut *SHARED.lock().unwrap()) {
            if !self.input.is_empty() {
                self.input.push('\n');
            }
            self.input.push_str(&text);
        }
        if let Some(id) = OPEN.lock().unwrap().take() {
            self.open(id);
        }
        let mut at_work = AT_WORK.lock().unwrap();
        for (id, s) in &self.sessions {
            if !at_work.contains_key(id) && s.live.lock().unwrap().busy {
                at_work.insert(id.clone(), s.clone());
            }
        }
        if !at_work.is_empty() && !WATCHED.swap(true, Ordering::SeqCst) {
            std::thread::spawn(watch);
        }
    }

    /// What is written but not sent, kept in drafts.json: Android ends an app
    /// that isn't on the screen whenever it wants its memory.
    fn keep_drafts(&mut self) {
        static LOADED: AtomicBool = AtomicBool::new(false);
        static SEEN: Mutex<u64> = Mutex::new(0);
        /// What to write, and whether a thread is about to.
        static NEXT: Mutex<(Option<Drafts>, bool)> = Mutex::new((None, false));
        let path = || store::dir().join("drafts.json");
        if !LOADED.swap(true, Ordering::SeqCst) {
            self.drafts = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            // (A New tab closed before the restart can't be reopened.)
            self.drafts.retain(|k, _| !crate::workbench_new::is_new(k) || self.settings.tabs.contains(k));
            if self.input.is_empty() && self.attachments.is_empty() {
                (self.input, self.attachments) = self.drafts.remove(&self.draft_key).unwrap_or_default();
            }
        }
        // (In any order: a map has none.)
        let sum = |key: &str, text: &str, files: usize| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (key, text, files).hash(&mut h);
            h.finish()
        };
        let mut now = self.drafts.iter().fold(1, |n: u64, (k, (text, files))| n.wrapping_add(sum(k, text, files.len())));
        let shown = !self.input.is_empty() || !self.attachments.is_empty();
        if shown {
            now = now.wrapping_add(sum(&self.draft_key, &self.input, self.attachments.len()));
        }
        if std::mem::replace(&mut *SEEN.lock().unwrap(), now) == now {
            return;
        }
        let mut all = self.drafts.clone();
        if shown {
            all.insert(self.draft_key.clone(), (self.input.clone(), self.attachments.clone()));
        }
        let mut next = NEXT.lock().unwrap();
        next.0 = Some(all);
        if !std::mem::replace(&mut next.1, true) {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let all = {
                    let mut next = NEXT.lock().unwrap();
                    next.1 = false;
                    next.0.take()
                };
                if let Some(all) = all {
                    let _ = store::write_private_json(&path(), &all);
                }
            });
        }
    }

    /// At the frame's end: the Back button nothing took. Back to the
    /// chats from another page, else out of the app.
    pub(crate) fn phone_back(&mut self, ctx: &egui::Context) {
        let back = ctx.input_mut(|i| {
            let n = i.events.len();
            i.events.retain(|e| !matches!(e, Event::Key { key: Key::Escape, physical_key: Some(Key::BrowserBack), pressed: true, .. }));
            i.events.len() != n
        });
        if !back {
            return;
        }
        if self.page != Page::Chats {
            self.page = Page::Chats;
        } else {
            java::call("leave", "");
        }
        ctx.request_repaint();
    }
}
