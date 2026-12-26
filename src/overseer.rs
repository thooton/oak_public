//! The Oak agent the logo calls: a click on it lets a board down on two
//! chains (`art.rs`, drawn with `ink.rs`), Clawd picks up the phone, and
//! what the user says goes to one conversation kept out of the lists
//! (`is`), whose agent works the app through the OAK kit (`kit.rs`). Its
//! replies show on the board; then it goes up again. A right click has its
//! transcript, which is an ordinary tab, and starts it over. The same agent
//! can be had as an ordinary conversation from a New tab
//! (`new_screen::Here::Oak`).

mod art;
mod ink;
pub(crate) mod kit;
mod volume;

use crate::dictation::{Heard, How, claude, hex};
use crate::store::Conversation;
use crate::tools::Head;
use crate::workbench as wb;
use crate::*;
use art::{Look, Mood};
use serde_json::json;
use std::sync::atomic::Ordering;

/// The prompt's role (prompts/oak.md), and what its conversation runs on.
pub(crate) const ROLE: &str = "oak";
const MODEL: &str = "gpt-6.1-terra";
const EFFORT: &str = "medium";
/// Its context stays small: it has little to remember.
pub(crate) const SIZES: rolling::Config = rolling::Config { trigger: 60_000, keep: 12_000 };
const ID: &str = "oak-overseer-";

/// Whether conversation `id` is the logo's.
pub(crate) fn is(id: &str) -> bool {
    id.starts_with(ID)
}

/// Nothing more was heard for this long: that was it.
const PAUSE: Duration = Duration::from_millis(1500);
/// Nobody says anything: it hangs up.
const SILENCE: Duration = Duration::from_secs(14);
/// Work that takes longer than this goes on with the board up; it comes
/// down again with the answer.
const LONG: Duration = Duration::from_secs(12);
/// Letters written a second.
const PACE: f32 = 46.0;

/// The microphone while the board listens.
struct Ear {
    heard: Arc<Heard>,
    since: Instant,
    /// What it had last, and since when it is that.
    words: String,
    still: Instant,
}

/// Something asked, until its answer is in.
struct Call {
    since: Instant,
    /// How many messages the conversation had.
    from: usize,
}

#[derive(Default)]
pub(crate) struct State {
    /// The board is down, or on its way; else up, or on its way.
    open: bool,
    /// When that last changed (seconds, `InputState::time`).
    at: f64,
    /// How far down it is (0 out of sight, 1 in its place) and how fast it
    /// moves; how far it is turned, and how fast.
    drop: f32,
    speed: f32,
    turn: f32,
    spin: f32,
    ear: Option<Ear>,
    call: Option<Call>,
    /// What the board says, whether it is the user's words, and how many
    /// letters of it are written.
    text: String,
    yours: bool,
    written: f32,
    /// What the user types in place of talking.
    typed: Option<String>,
    /// The answer is all there since then: how long it stays.
    said: Option<Instant>,
    hello: bool,
    greeted: usize,
    ink: Option<ink::Ink>,
    texture: Option<egui::TextureHandle>,
    drawn: Option<Instant>,
}

/// What the agent said last after message `from`: what it is writing now,
/// or its last words.
fn answer(s: &Session, from: usize) -> Option<String> {
    let texts = |blocks: &[Value]| blocks.iter().rev().find(|b| b["type"] == "text").and_then(|b| b["text"].as_str()).map(str::to_string).filter(|t| !t.trim().is_empty());
    // (Never both locks at once.)
    let now = {
        let l = s.live.lock().unwrap();
        if l.requesting { texts(&l.blocks) } else { None }
    };
    now.or_else(|| {
        let c = s.conv.lock().unwrap();
        let n = c.messages.len();
        c.messages.read_range(from.min(n), n).iter().rev().filter(|m| m["role"] == "assistant").find_map(|m| texts(m["content"].as_array()?))
    })
}

/// A reply as the board writes it: without the marks of Markdown.
fn bare(s: &str) -> String {
    let s = s.replace("**", "").replace('`', "");
    s.lines().map(|l| l.trim().trim_start_matches('#').trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// What it is doing, in a word or two, by the tool it is on.
fn doing(phase: &str, tool: &str) -> &'static str {
    match (phase, tool) {
        ("limit", _) => "waiting for a usage limit",
        ("retrying", _) => "trying again",
        ("tool", t) if t.starts_with("OAK") => "changing Oak",
        ("tool", t) if t.starts_with("WEB") || matches!(t, "SEARCH" | "FETCH") => "looking it up",
        ("tool", t) if t.starts_with("TIME") => "setting the clock",
        ("tool", "EXECUTE") => "running a command",
        ("tool", _) => "working on it",
        ("writing", _) => "",
        _ => "thinking",
    }
}

/// A letter the board's lettering lacks, from IBM Plex Sans, as `Ink::write`
/// takes it.
fn other(c: char) -> Option<Vec<u16>> {
    use ab_glyph::{Font, FontRef, ScaleFont};
    static FONT: std::sync::LazyLock<Option<FontRef<'static>>> = std::sync::LazyLock::new(|| FontRef::try_from_slice(markdown::PLEX_REGULAR).ok());
    let font = FONT.as_ref()?.as_scaled(12.0);
    let id = font.glyph_id(c);
    if id.0 == 0 {
        return None;
    }
    let mut columns = vec![0u16; font.h_advance(id).ceil().clamp(1.0, 14.0) as usize];
    let glyph = font.outline_glyph(id.with_scale_and_position(12.0, ab_glyph::point(0.0, 9.0)))?;
    let b = glyph.px_bounds();
    glyph.draw(|x, y, on| {
        let (x, y) = (x as i32 + b.min.x as i32, y as i32 + b.min.y as i32);
        if on > 0.45 && (0..12).contains(&y) && let Some(col) = usize::try_from(x).ok().and_then(|x| columns.get_mut(x)) {
            *col |= 1 << y;
        }
    });
    Some(columns)
}

impl App {
    /// The logo's conversation, if there is one.
    fn overseer(&self) -> Option<String> {
        self.sessions.keys().filter(|id| is(id)).max().cloned()
    }

    /// The logo's conversation, made when there is none.
    fn overseer_or_new(&mut self, ctx: &egui::Context) -> Result<String, String> {
        if let Some(id) = self.overseer() {
            return Ok(id);
        }
        let now = api::now_ms();
        let id = format!("{ID}{now}");
        let folder = crate::workbench_new::work_folder("oak");
        std::fs::create_dir_all(&folder).map_err(|e| format!("Couldn't make a folder for it: {e}"))?;
        let mut conv = Conversation {
            id: id.clone(),
            title: "Oak".into(),
            titled: true,
            folder,
            provider: Some(api::Provider::Codex),
            model: MODEL.into(),
            effort: agent::effort_for(MODEL, EFFORT),
            role: ROLE.into(),
            last_message_at: now,
            ..Default::default()
        };
        conv.prefix.kits.push(kit::KIT.into());
        self.sessions.insert(id.clone(), Session::start(conv, ctx.clone()));
        Ok(id)
    }

    /// The logo in the title bar: a click calls Oak or hangs up; the menu
    /// has its transcript and starts it over.
    pub(crate) fn overseer_logo(&mut self, ui: &mut Ui, rect: Rect) {
        let resp = ui.interact(rect.expand(4.0), Id::unique("oak-logo"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        wb::paint_logo(ui.painter(), rect);
        if resp.clicked() {
            self.overseer_toggle(ui.ctx());
        }
        resp.context_menu(|ui| self.overseer_menu(ui));
        if !self.overseer.open {
            resp.on_hover_text("Talk to Oak");
        }
    }

    fn overseer_menu(&mut self, ui: &mut Ui) {
        if ui.button(if self.overseer.open { "Hang up" } else { "Talk to Oak" }).clicked() {
            let ctx = ui.ctx().clone();
            self.overseer_toggle(&ctx);
            ui.close();
        }
        ui.separator();
        let there = self.overseer();
        if ui.add_enabled(there.is_some(), Button::new("Show transcript")).on_disabled_hover_text("Nothing was said yet").clicked() {
            if let Some(id) = &there {
                self.open(id.clone());
            }
            ui.close();
        }
        if ui.add_enabled(there.is_some(), Button::new("Restart conversation")).on_hover_text("Oak forgets what was said so far").on_disabled_hover_text("Nothing was said yet").clicked() {
            if let Some(id) = &there {
                self.delete_conversation(id);
            }
            self.overseer.call = None;
            if self.overseer.open {
                self.overseer.cancel_ear();
                (self.overseer.typed, self.overseer.hello) = (None, true);
                self.overseer_say("Fresh start. What's up?");
            }
            ui.close();
        }
    }

    fn overseer_toggle(&mut self, ctx: &egui::Context) {
        if self.overseer.open {
            return self.overseer_hang_up(ctx);
        }
        let o = &mut self.overseer;
        (o.open, o.at, o.hello) = (true, ctx.input(|i| i.time), true);
        const HELLO: [&str; 4] = ["Yo, what's up?", "Hey, what's up?", "Oak here. What do you need?", "Yep, what's up?"];
        o.greeted += 1;
        let hello = if o.call.is_some() { "Still on it. What else?" } else { HELLO[(o.greeted - 1) % HELLO.len()] };
        self.overseer_say(hello);
        // (The keyboard is the board's while it is down: Enter, Esc, typing.)
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
        ctx.request_repaint();
    }

    /// The board goes up. What was asked goes on.
    fn overseer_hang_up(&mut self, ctx: &egui::Context) {
        let o = &mut self.overseer;
        o.cancel_ear();
        (o.open, o.at, o.typed, o.said) = (false, ctx.input(|i| i.time), None, None);
        ctx.request_repaint();
    }

    fn overseer_say(&mut self, text: &str) {
        let o = &mut self.overseer;
        (o.text, o.yours, o.written, o.said) = (text.to_string(), false, 0.0, None);
    }

    fn overseer_listen(&mut self, ctx: &egui::Context) {
        let s = &self.settings;
        if s.dictation_model != claude::ID && hex::exe().is_none() {
            // (Nothing here writes speech down yet.)
            self.overseer.typed = Some(String::new());
            return;
        }
        let how = How { model: s.dictation_model.clone(), language: s.dictation_language.clone(), no_fillers: s.dictation_no_fillers };
        self.stop_dictation(false);
        let now = Instant::now();
        self.overseer.ear = Some(Ear { heard: crate::dictation::start(how, ctx), since: now, words: String::new(), still: now });
        self.overseer.typed = None;
    }

    /// Sends what the user said, with what Oak shows now.
    fn overseer_ask(&mut self, ctx: &egui::Context, words: &str) {
        let id = match self.overseer_or_new(ctx) {
            Ok(id) => id,
            Err(e) => return self.overseer_say(&e),
        };
        let view = json!({"type": "text", "text": format!("<oak-view>\n{}</oak-view>", self.oak_view()), "_oak_context": true});
        let Some(s) = self.sessions.get(&id) else { return };
        let from = s.conv.lock().unwrap().messages.len();
        // (Stopped from its tab, it goes on when called.)
        if s.pause_on() {
            s.set_paused(false);
        }
        s.send(words.to_string(), vec![view]);
        let o = &mut self.overseer;
        o.call = Some(Call { since: Instant::now(), from });
        (o.text, o.yours, o.written, o.said, o.hello, o.typed) = (words.to_string(), true, f32::MAX, None, false, None);
    }

    /// The keyboard while the board is down and nothing else has it: Esc
    /// hangs up, Enter sends, and typing is an answer too.
    fn overseer_keys(&mut self, ctx: &egui::Context) {
        if !self.overseer.open || ctx.memory(|m| m.focused()).is_some() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        if key(Key::Escape) {
            return self.overseer_hang_up(ctx);
        }
        if self.overseer.call.is_some() && self.overseer.ear.is_none() {
            return;
        }
        let mut new = String::new();
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Text(s) | egui::Event::Paste(s) => {
                    new.push_str(s);
                    false
                }
                _ => true,
            })
        });
        if !new.is_empty() {
            let o = &mut self.overseer;
            o.cancel_ear();
            o.typed.get_or_insert_default().push_str(&new.replace(['\n', '\r'], " "));
            (o.said, o.hello) = (None, false);
        }
        if let Some(typed) = &mut self.overseer.typed {
            if key(Key::Backspace) {
                typed.pop();
            }
            if key(Key::Enter) && !typed.trim().is_empty() {
                let words = typed.trim().to_string();
                self.overseer_ask(ctx, &words);
            }
        } else if let Some(e) = &self.overseer.ear && key(Key::Enter) {
            e.heard.stop.store(true, Ordering::Release);
        }
    }

    /// Only the microphone starts listening; clicking it again sends.
    fn overseer_mic(&mut self, ctx: &egui::Context) {
        if let Some(e) = &self.overseer.ear {
            e.heard.stop.store(true, Ordering::Release);
        } else {
            self.overseer.said = None;
            self.overseer_listen(ctx);
        }
    }

    /// What was heard so far, and whether that was it.
    fn overseer_hear(&mut self, ctx: &egui::Context) {
        let Some(e) = &mut self.overseer.ear else { return };
        let live = e.heard.live();
        let words = live.words();
        if words != e.words {
            (e.words, e.still) = (words.clone(), Instant::now());
        }
        if e.heard.level() > 0.45 && !words.is_empty() && e.still.elapsed() < PAUSE * 3 {
            // (Still talking, its words not written yet.)
            e.still = e.still.max(Instant::now() - PAUSE / 2);
        }
        let quiet = !words.is_empty() && e.still.elapsed() > PAUSE;
        let nobody = words.is_empty() && live.note.is_empty() && e.since.elapsed() > SILENCE;
        let Some(end) = &live.end else {
            if quiet {
                e.heard.stop.store(true, Ordering::Release);
            } else if nobody {
                self.overseer_hang_up(ctx);
            }
            return;
        };
        self.overseer.ear = None;
        match end {
            Err(why) => {
                self.overseer_say(&format!("I can't hear you: {why}. Type it instead."));
                self.overseer.typed = Some(String::new());
            }
            Ok(()) if words.trim().is_empty() => self.overseer_say("I didn't catch that. Click the mic to try again, or type."),
            Ok(()) => self.overseer_ask(ctx, words.trim()),
        }
    }

    /// What came of what was asked.
    fn overseer_answer(&mut self, ctx: &egui::Context) {
        let Some(id) = self.overseer() else {
            self.overseer.call = None;
            return;
        };
        let Some(s) = self.sessions.get(&id).cloned() else { return };
        let (busy, error) = {
            let l = s.live.lock().unwrap();
            (l.busy || !l.queued.is_empty(), l.error.clone())
        };
        let Some(call) = &self.overseer.call else {
            // Something woke it: a time it set, a task that ended. (In its
            // own tab the user sees that.)
            let shown = self.page == Page::Chats && matches!(&self.screen, Screen::Chat(shown) if *shown == id);
            if busy && !shown {
                let from = s.conv.lock().unwrap().messages.len();
                self.overseer.call = Some(Call { since: Instant::now(), from });
            }
            return;
        };
        let (since, from) = (call.since, call.from);
        let said = answer(&s, from).map(|t| bare(&t));
        if let Some(said) = said.clone()
            && (self.overseer.yours || self.overseer.text != said)
            && self.overseer.ear.is_none()
            && self.overseer.typed.is_none()
        {
            let o = &mut self.overseer;
            // (More of the same goes on where it is.)
            if o.yours || !said.starts_with(o.text.as_str()) {
                o.written = 0.0;
            }
            (o.text, o.yours, o.said) = (said, false, None);
        }
        if busy {
            let o = &self.overseer;
            let read = o.yours || o.written >= o.text.chars().count() as f32;
            if o.open && o.ear.is_none() && o.typed.is_none() && since.elapsed() > LONG && read {
                self.overseer_hang_up(ctx);
            }
            return;
        }
        // (The message may only just have been sent.)
        if since.elapsed() < Duration::from_millis(400) {
            return;
        }
        self.overseer.call = None;
        if let Some(e) = error {
            self.overseer_say(&e.head(220));
        } else if said.is_none() {
            return;
        }
        if !self.overseer.open {
            let o = &mut self.overseer;
            (o.open, o.at, o.hello, o.written) = (true, ctx.input(|i| i.time), false, 0.0);
        }
    }

    /// Every frame: hears, asks, answers, and draws the board while any of
    /// it is in sight. (`App::ui`, before the page: the keys are the
    /// board's first.)
    pub(crate) fn overseer_board(&mut self, ctx: &egui::Context) {
        if !wb::on() {
            if self.overseer.open {
                self.overseer_hang_up(ctx);
            }
            return;
        }
        self.overseer_keys(ctx);
        self.overseer_hear(ctx);
        self.overseer_answer(ctx);
        let dt = ctx.input(|i| i.stable_dt).min(0.05);
        let still = self.overseer.fall(dt);
        if !self.overseer.open && self.overseer.drop <= 0.0 {
            // (Nothing to draw; a call under way is looked at as it moves.)
            self.overseer.texture = None;
            return;
        }
        self.overseer_draw(ctx, dt, still);
    }

    fn overseer_draw(&mut self, ctx: &egui::Context, dt: f32, still: bool) {
        let screen = ctx.content_rect();
        let ppp = ctx.pixels_per_point();
        // Scale both dimensions to 90% of the full-size board. Don't round
        // again after scaling: at 100% DPI that would round 1.8 pixels back to 2.
        let fit = (screen.width() * 0.62 / art::W as f32).min(screen.height() * 0.6 / (art::H as f32 - art::HEAD));
        let full_cell_px = (2.0f32.min(fit) * ppp).round();
        let cell = (full_cell_px * 0.90).max(1.0) / ppp;
        let size = vec2(art::W as f32, art::H as f32) * cell;
        // Its middle at three quarters of the window's width.
        let x = (screen.left() + screen.width() * 0.75 - size.x / 2.0).min(screen.right() - size.x - 4.0).max(screen.left());
        let shown = size.y - (art::HEAD - art::HANG) * cell;
        let y = screen.top() - size.y + shown * self.overseer.drop;
        let snap = |v: f32| (v * ppp).round() / ppp;
        let rect = Rect::from_min_size(egui::pos2(snap(x), snap(y)), size);

        let phase = self.overseer().and_then(|id| self.sessions.get(&id)).map(|s| s.live.lock().unwrap().plugin_phase());
        let hovered = ctx.pointer_latest_pos().is_some_and(|p| rect.with_min_y(rect.top() + art::HEAD * cell).contains(p));
        let o = &mut self.overseer;
        let now = ctx.input(|i| i.time);
        let t = (now - o.at) as f32;
        let (level, words, note) = match &o.ear {
            Some(e) => {
                let live = e.heard.live();
                (e.heard.level(), live.words(), live.note)
            }
            None => Default::default(),
        };
        let ending = o.ear.as_ref().is_some_and(|e| e.heard.stop.load(Ordering::Acquire));
        // What it writes: the user's words while they come, else its own,
        // letter by letter once it hangs there.
        let letters = o.text.chars().count() as f32;
        if o.drop > 0.8 {
            o.written = (o.written + dt * PACE).min(letters.max(0.0));
        }
        let written = o.written >= letters;
        let (text, yours) = match (&o.typed, words.is_empty()) {
            (Some(s), _) if !s.is_empty() => (s.clone(), true),
            (_, false) => (words, true),
            _ => (o.text.chars().take(o.written as usize).collect(), o.yours),
        };
        let working = o.call.is_some() && (o.yours || written);
        let mood = match () {
            _ if working && o.ear.is_none() => Mood::Thinking,
            _ if !yours && !written && !o.hello => Mood::Talking,
            _ if o.ear.is_some() => Mood::Listening,
            _ if o.hello && t < 2.2 => Mood::Hello,
            _ => Mood::Idle,
        };
        let note = match () {
            _ if !note.is_empty() => note,
            _ if ending => "got it".into(),
            _ if o.ear.is_some() => "listening".into(),
            _ if o.typed.is_some() => "type, then Enter".into(),
            _ if working => phase.map_or("", |(p, tool)| doing(p, &tool)).into(),
            _ if written && o.call.is_none() => "click mic or type".into(),
            _ => String::new(),
        };
        let moving = !still || !written || o.ear.is_some();
        // A drawing every so often: each a little different, as by hand.
        let every = Duration::from_millis(if moving { 16 } else { 110 });
        if o.texture.is_none() || o.drawn.is_none_or(|d| d.elapsed() >= every) {
            let ink = o.ink.get_or_insert_with(|| ink::Ink::new(art::W, art::H));
            (ink.take, ink.turn, ink.sway) = ((now * 7.0) as u64 as u32 % 4, o.turn, o.turn * -40.0);
            let typing = o.typed.is_some();
            let lines = if typing && text.is_empty() { vec![] } else { art::wrap(&text, &other) };
            art::draw(ink, &Look { t, mood, lines, yours, typing, note, mic: o.ear.is_some() && !ending, level }, &other);
            let bytes: Vec<u8> = ink.px.iter().flatten().copied().collect();
            let image = egui::ColorImage::from_rgba_unmultiplied([art::W as usize, art::H as usize], &bytes);
            match &mut o.texture {
                Some(tex) => tex.set(image, egui::TextureOptions::NEAREST),
                None => o.texture = Some(ctx.load_texture("oak-board", image, egui::TextureOptions::NEAREST)),
            }
            o.drawn = Some(Instant::now());
        }
        // The answer is read: up it goes, unless it asked something, or the
        // pointer is on it.
        if o.open && written && !o.yours && !o.hello && o.call.is_none() && o.ear.is_none() && o.typed.is_none()
            && !o.text.trim_end().ends_with('?')
        {
            let since = *o.said.get_or_insert_with(Instant::now);
            if hovered {
                o.said = Some(Instant::now());
            } else if since.elapsed().as_secs_f32() > 2.6 + letters * 0.045 {
                self.overseer_hang_up(ctx);
            }
        }
        let o = &self.overseer;
        let (Some(tex), Some(ink)) = (&o.texture, &o.ink) else { return };
        let tex = tex.id();
        let (mx, my) = art::mic_center(ink);
        let mic_rect = Rect::from_center_size(rect.min + vec2(mx, my) * cell, vec2(24.0, 28.0) * cell);
        let mic_label = if o.ear.is_some() { "Send dictation" } else { "Start dictation" };
        let area = egui::Area::new(Id::unique("oak-board")).order(egui::Order::Foreground).fixed_pos(rect.min).constrain(false).show(ctx, |ui| {
            // Only the board takes the pointer; the chains don't. Register
            // the microphone last so its button takes priority over the board.
            let board = rect.with_min_y(rect.top() + art::HEAD * cell);
            ui.painter().image(tex, rect, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            let board = ui.allocate_rect(board, Sense::click());
            let mic = ui.interact(mic_rect, Id::unique("oak-board-mic"), Sense::click());
            (board, mic)
        });
        let (board, mic) = area.inner;
        let board = board.on_hover_cursor(egui::CursorIcon::PointingHand);
        let mic = mic.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(mic_label);
        mic.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, mic_label));
        if self.overseer.open {
            if mic.clicked() {
                mic.surrender_focus();
                self.overseer_mic(ctx);
            } else if board.clicked() {
                self.overseer_hang_up(ctx);
            }
        }
        board.context_menu(|ui| self.overseer_menu(ui));
        mic.context_menu(|ui| self.overseer_menu(ui));
        ctx.request_repaint_after(every);
    }
}

impl State {
    fn cancel_ear(&mut self) {
        if let Some(e) = self.ear.take() {
            e.heard.cancel.store(true, Ordering::Release);
        }
    }

    /// Lets it fall on its chains (or pulls it up) for `dt` seconds; true
    /// once it hangs still.
    fn fall(&mut self, dt: f32) -> bool {
        // (In small steps: a spring in big ones flies off.)
        let n = (dt / 0.004).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as i32 {
            if self.open {
                // Down fast, then it bounces on the chains.
                self.speed += ((1.0 - self.drop) * 130.0 - self.speed * 10.5) * h;
            } else {
                self.speed += (-14.0 - self.speed * 2.0) * h;
            }
            self.drop += self.speed * h;
            if !self.open && self.drop <= 0.0 {
                (self.drop, self.speed, self.turn, self.spin) = (0.0, 0.0, 0.0, 0.0);
                return true;
            }
            // It swings: the jerk of it sets it off.
            let jerk = if self.open { (1.0 - self.drop) * 1.6 } else { 0.0 };
            self.spin += (jerk - self.turn * 75.0 - self.spin * 3.2) * h;
            self.turn += self.spin * h;
        }
        (1.0 - self.drop).abs() < 0.001 && self.speed.abs() < 0.01 && self.turn.abs() < 0.002 && self.spin.abs() < 0.01
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It comes down, bounces a little and hangs still; then it goes up.
    #[test]
    fn it_falls_and_hangs_still() {
        let mut s = State { open: true, ..Default::default() };
        let mut most = 0.0f32;
        let frames = (0..600).position(|_| {
            let still = s.fall(1.0 / 60.0);
            most = most.max(s.drop);
            still
        });
        assert!(frames.is_some_and(|n| n < 300), "{frames:?}");
        assert!(most > 1.01 && most < 1.25, "{most}");
        s.open = false;
        assert!((0..120).any(|_| s.fall(1.0 / 60.0)) && s.drop == 0.0);
    }

    /// Use a fake recording to exercise the two click targets without
    /// opening a microphone or contacting a dictation service.
    #[test]
    #[ignore]
    fn board_and_microphone_have_separate_clicks() {
        use crate::app_hover_test::{Headless, click, key};
        let name = "oak-board-clicks";
        let dir = crate::temp_dir().join(format!("oak-{name}-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"look": 1, "theme": "workbench"}"#).unwrap();
        let (dir, mut h, mut app) = Headless::start(name, &[]);
        h.events(&mut app, vec![]);
        let logo = h.ctx.read_response(Id::unique("oak-logo")).unwrap().rect.center();
        h.events(&mut app, click(logo, egui::PointerButton::Primary));
        assert!(app.overseer.open && app.overseer.ear.is_none() && app.overseer.typed.is_none());
        h.events(&mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(app.overseer.ear.is_none() && app.overseer.typed.is_none());
        for _ in 0..120 {
            h.events(&mut app, vec![]);
        }
        let mic = h.ctx.read_response(Id::unique("oak-board-mic")).unwrap().rect.center();
        let heard = Arc::new(Heard::default());
        let now = Instant::now();
        app.overseer.ear = Some(Ear { heard: heard.clone(), since: now, words: String::new(), still: now });
        h.events(&mut app, click(mic, egui::PointerButton::Primary));
        assert!(app.overseer.open && heard.stop.load(Ordering::Acquire));
        h.events(&mut app, click(mic - vec2(70.0, 20.0), egui::PointerButton::Primary));
        assert!(!app.overseer.open && app.overseer.ear.is_none() && heard.cancel.load(Ordering::Acquire));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replies_lose_their_marks() {
        assert_eq!(bare("## Done\n\n**Music** is `off`."), "Done\nMusic is off.");
    }

    /// Letters of other languages come from IBM Plex Sans, and long words are
    /// cut to fit.
    #[test]
    fn everything_is_written_somehow() {
        assert!(other('ж').is_some_and(|c| c.iter().any(|b| *b != 0)));
        let lines = art::wrap(&format!("one two {}", "x".repeat(90)), &other);
        assert!(lines.len() > 3 && lines.concat().chars().filter(|c| *c == 'x').count() == 90, "{lines:?}");
    }
}
