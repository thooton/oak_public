//! Other computers in the window (`peers.rs`): on Home, who else is on the
//! command center, asking one to connect, answering one that asks and
//! disconnecting; and on the New tab, starting an agent on a connected one.

use super::*;
use crate::peers::{Computer, Link};
use crate::session_box::{BoxActions, SessionInfo};
use crate::workbench::{self as wb, glyph};
use serde_json::json;

const ROW: f32 = 50.0;

/// What the New tab would start on another computer.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct NewPeer {
    pub(crate) computer: String,
    /// The folder there (empty: the one its own Oak starts in).
    folder: String,
    provider: Option<api::Provider>,
    model: String,
    effort: String,
}

/// What a computer's row asks for.
enum Act {
    Connect(bool),
    New,
}

/// The system a computer runs, as people call it.
fn system(os: &str) -> &str {
    match os {
        "linux" => "Linux",
        "windows" => "Windows",
        "macos" => "macOS",
        other => other,
    }
}

/// A computer's state, in a line, and whether it is one to act on.
fn state_line(c: &Computer) -> (String, bool) {
    let on = if c.online { "On now" } else { "Off" };
    if c.id == peers::CENTER {
        return ("Runs agents while your computers are off".into(), false);
    }
    match c.link {
        Link::Asks => ("Asks to connect".into(), true),
        Link::Asked => ("Waiting for its answer".into(), false),
        Link::Linked => (format!("Connected. {on}"), false),
        Link::None if c.os.is_empty() => (on.into(), false),
        Link::None => (system(&c.os).into(), false),
    }
}

const ACCEPT_TIP: &str = "Its agents can then use files and run commands on this computer, with this Oak's accounts, and yours on it";

/// The words a computer's row has as buttons, from the right.
fn buttons(c: &Computer) -> Vec<(&'static str, &'static str, Act)> {
    match c.link {
        Link::Asks => vec![("Decline", "", Act::Connect(false)), ("Accept", ACCEPT_TIP, Act::Connect(true))],
        Link::Asked => vec![("Cancel", "Takes the request back", Act::Connect(false))],
        Link::Linked if c.online => vec![("New agent", "Starts one there", Act::New)],
        Link::Linked => vec![],
        Link::None => vec![("Connect", "Asks the person there. Once they accept, each computer can start agents on the other", Act::Connect(true))],
    }
}

fn disconnect_menu(resp: &egui::Response, c: &Computer) -> bool {
    let mut off = false;
    if c.link == Link::Linked && c.id != peers::CENTER {
        resp.context_menu(|ui| {
            if ui.button("Disconnect").on_hover_text("Agents either started on the other pause, and stay where they ran").clicked() {
                off = true;
                ui.close();
            }
        });
    }
    off
}

#[oak_macros::by_module]
impl App {
    fn peer_act(&mut self, c: &Computer, act: Act) {
        match act {
            Act::Connect(on) => peers::connect(&c.id, on),
            Act::New => {
                if wb::on() {
                    self.add_new_tab();
                } else {
                    self.screen = Screen::New;
                    self.page = Page::Chats;
                }
                self.pick_peer(&c.id);
            }
        }
    }

    /// Computers, on the Workbench look's Home, across `x` from `y`; gives
    /// where they end. Nothing without a command center.
    pub(crate) fn home_computers(&mut self, ui: &mut Ui, t: &Theme, x: Rangef, y: f32) -> f32 {
        let (list, error) = (peers::computers(), peers::error());
        if !peers::connected() && error.is_none() && list.is_empty() {
            return y;
        }
        wb::bold(ui, egui::pos2(x.min, y + 10.0), "Computers", 17.0, x.span(), t.ink);
        let n = list.len().max(1);
        let r = Rect::from_x_y_ranges(x, y + 30.0..=y + 30.0 + ROW * n as f32);
        wb::frame(ui.painter(), t, r);
        if list.is_empty() {
            let note = error.unwrap_or_else(|| "No other computers here now".into());
            wb::text(ui, egui::pos2(r.left() + 14.0, r.center().y), &note, 13.5, r.width() - 28.0, t.ink3);
            ui.interact(r, Id::unique("bench-no-computers"), Sense::hover()).on_hover_text("Computers with Oak open on the same command center show here");
        }
        let mut act = None;
        for (i, c) in list.iter().enumerate() {
            let at = Rect::from_x_y_ranges(x, r.top() + i as f32 * ROW..=r.top() + (i + 1) as f32 * ROW);
            if i > 0 {
                ui.painter().hline(x, at.top(), Stroke::new(1.0, t.line));
            }
            let row = ui.interact(at, Id::unique(("bench-computer", &c.id)), Sense::click());
            if disconnect_menu(&row, c) {
                act = Some((c.clone(), Act::Connect(false)));
            }
            let dot = if c.online { t.accent } else { t.ink4 };
            ui.painter().circle_filled(egui::pos2(at.left() + 20.0, at.center().y), 4.0, dot);
            let mut right = at.right() - 14.0;
            if peers::busy(&c.id) {
                wb::text_right(ui, egui::pos2(right, at.center().y), "…", 13.0, t.ink3);
                right -= 24.0;
            } else {
                for (word, tip, a) in buttons(c) {
                    let w = crate::widgets::text_width(ui, word, &FontId::proportional(13.0)) + 16.0;
                    let b = Rect::from_min_max(egui::pos2(right - w + 8.0, at.center().y - 13.0), egui::pos2(right + 8.0, at.center().y + 13.0));
                    let resp = ui.interact(b, Id::unique(("bench-computer-act", &c.id, word)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() {
                        ui.painter().rect_filled(b, 4.0, wb::hover());
                    }
                    let color = if matches!(a, Act::Connect(false)) { t.ink3 } else { t.accent };
                    ui.painter().text(b.center(), Align2::CENTER_CENTER, word, FontId::proportional(13.0), color);
                    if resp.clicked() {
                        act = Some((c.clone(), a));
                    }
                    if !tip.is_empty() {
                        resp.on_hover_text(tip);
                    }
                    right = b.left() - 10.0;
                }
            }
            let left = at.left() + 36.0;
            let (line, mark) = state_line(c);
            wb::text(ui, egui::pos2(left, at.center().y - 9.0), &c.name, 14.0, right - left, t.ink);
            wb::text(ui, egui::pos2(left, at.center().y + 10.0), &line, 12.5, right - left, if mark { t.accent } else { t.ink3 });
        }
        if let Some((c, a)) = act {
            self.peer_act(&c, a);
        }
        r.bottom() + 26.0
    }

    /// The same as plain rows, for the classic look's Home.
    pub(crate) fn computers_rows(&mut self, ui: &mut Ui, t: &Theme) {
        let list = peers::computers();
        if list.is_empty() {
            return;
        }
        caption(ui, "Computers", t.ink3);
        let mut act = None;
        for c in &list {
            ui.horizontal(|ui| {
                let (line, mark) = state_line(c);
                let resp = ui.add(egui::Label::new(RichText::new(&c.name).color(t.ink)).sense(Sense::click()));
                if disconnect_menu(&resp, c) {
                    act = Some((c.clone(), Act::Connect(false)));
                }
                caption(ui, &line, if mark { t.accent } else { t.ink3 });
                let busy = peers::busy(&c.id);
                for (word, tip, a) in buttons(c).into_iter().rev() {
                    let resp = ui.add_enabled(!busy, Button::new(word));
                    let clicked = resp.clicked();
                    if !tip.is_empty() {
                        resp.on_hover_text(tip);
                    }
                    if clicked {
                        act = Some((c.clone(), a));
                    }
                }
            });
        }
        if let Some((c, a)) = act {
            self.peer_act(&c, a);
        }
    }

    /// Settings' rows: whether this computer and the others see each other.
    pub(crate) fn peers_settings(&mut self, ui: &mut Ui, t: &Theme) {
        let before = self.settings.peers;
        self.on_off_row(ui, t, "Other computers", |s| &mut s.peers, |_| {}, "Computers with Oak open on your command center see this one on Home, and can ask to connect. Connected ones can start agents on each other.");
        if before != self.settings.peers {
            peers::apply(&self.settings);
        }
    }

    // ------------------------------------------------------- the New tab

    /// The connected computer the New tab starts on, if one is picked.
    pub(crate) fn new_on(&self) -> Option<Computer> {
        peers::computer(&self.new_peer.as_ref()?.computer).filter(|c| c.link == Link::Linked)
    }

    /// The New tab starts an agent on computer `id`, as its own would.
    pub(crate) fn pick_peer(&mut self, id: &str) {
        let a = peers::about(id).unwrap_or_default();
        self.new_peer = Some(NewPeer { computer: id.to_string(), provider: providers::Kind::from_id(&a.provider), folder: a.folder, model: a.model, effort: a.effort });
        (self.new_cloud, self.new_kind, self.new_here, self.hint) = (false, None, new_screen::Here::Folder, None);
        peers::refresh_about(id);
    }

    /// Starts an agent on the computer picked: its conversation opens at
    /// once, and says how it goes there.
    pub(crate) fn start_on_peer(&mut self, to: &Computer, words: String, files: Vec<Value>, cmd: Option<Command>, ctx: &egui::Context) {
        let Some(new) = self.new_peer.clone() else { return };
        if !to.online {
            self.hint = Some(format!("{} isn't on now", to.name));
            return;
        }
        if matches!(cmd, Some(Command::Swarm(_))) {
            self.hint = Some("A swarm runs on this computer only".into());
            return;
        }
        let start = json!({
            "folder": new.folder.trim(),
            "provider": new.provider.map_or("", |p| p.id()),
            "model": new.model,
            "effort": new.effort,
            "strict": !new.model.is_empty(),
        });
        let now = api::now_ms();
        let id = (now..).map(|n| n.to_string()).find(|id| !self.sessions.contains_key(id)).unwrap_or_default();
        let mut conv = agent::peer::mirror(id.clone(), to, start);
        let goal = match &cmd {
            Some(Command::Goal(g, _)) => g.as_str(),
            _ => "",
        };
        let first = if words.trim().is_empty() { goal } else { &words };
        conv.title = first.trim().lines().next().unwrap_or("").head(60).to_string();
        let tab = self.current_tab().map(str::to_string);
        let s = Session::start(conv, ctx.clone());
        if let Some(cmd) = cmd {
            s.command(cmd);
        }
        if !words.is_empty() || !files.is_empty() {
            s.send(words, files);
        }
        self.sessions.insert(id.clone(), s);
        self.open(id.clone());
        if let Some(tab) = tab {
            self.fill_new_tab(&tab, &id);
        }
    }

    /// Where it works there: a word under the New tab's title, and its
    /// picker. Where that is.
    pub(crate) fn peer_place(&mut self, ui: &mut Ui, t: &Theme, at: egui::Pos2, to: &Computer) -> Rect {
        let Some(new) = &mut self.new_peer else { return Rect::from_center_size(at, vec2(0.0, 0.0)) };
        let about = peers::about(&to.id).unwrap_or_default();
        let folder = new.folder.trim();
        // (Its separators may not be this system's.)
        let last = folder.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(folder);
        let words = if folder.is_empty() { format!("Work on {} without a folder", to.name) } else { format!("Work on {} in {last}", to.name) };
        let font = FontId::proportional(14.0);
        let words = crate::widgets::clip_width(ui, &words, &font, 420.0);
        let w = crate::widgets::text_width(ui, &words, &font);
        let r = Rect::from_center_size(at, vec2(w + 42.0, 28.0));
        let resp = ui.interact(r, Id::unique("bench-peer-place"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
            ui.painter().rect_filled(r, 4.0, wb::hover());
        }
        wb::text(ui, egui::pos2(r.left() + 10.0, at.y), &words, 14.0, w + 4.0, t.ink);
        wb::icon(ui.painter(), egui::pos2(r.right() - 17.0, at.y), glyph::EXPAND_MORE, 13.0, t.ink3);
        egui::Popup::menu(&resp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).align(egui::RectAlign::BOTTOM).width(400.0).show(|ui| {
            if folder_choice(ui, t, to, &about, &mut new.folder) {
                ui.close();
            }
        });
        r
    }

    /// The model and effort it runs on there, in the row under the box from
    /// `x`.
    pub(crate) fn peer_model(&mut self, ui: &mut Ui, t: &Theme, r: Rect, mut x: f32, to: &Computer) {
        let Some(info) = self.peer_info(to) else {
            let words = if to.online { "Loading its models…" } else { "Off now" };
            wb::text(ui, egui::pos2(x + 8.0, r.center().y), words, 13.5, r.right() - x, t.ink3);
            return;
        };
        let mut act = BoxActions::default();
        let name = if info.model.is_empty() { "Pick a model".to_string() } else { info.model.clone() };
        let room = crate::workbench_new::model_room(ui, r, x, &info);
        let model = wb::status_word(ui, t, &mut x, r, &name, "new-peer-model", room, t.ink).on_hover_text(info.provider.name());
        egui::Popup::menu(&model).width(190.0).show(|ui| crate::session_box::provider_menu(ui, t, &info, &mut act));
        if !info.efforts.is_empty() {
            let effort = wb::status_word(ui, t, &mut x, r, &info.effort, "new-peer-effort", 90.0, t.ink2).on_hover_text("Effort");
            egui::Popup::menu(&effort).width(120.0).show(|ui| crate::session_box::effort_menu(ui, t, &info, &mut act));
        }
        self.peer_picked(act);
    }

    fn peer_picked(&mut self, act: BoxActions) {
        let Some(new) = &mut self.new_peer else { return };
        let (model, effort) = act.picks();
        if let Some((p, m)) = model {
            (new.provider, new.model) = (Some(p), m);
        }
        if let Some(e) = effort {
            new.effort = e;
        }
    }

    /// The model rows' content for the computer picked; the model becomes
    /// one it has. None: it hasn't said yet.
    fn peer_info(&mut self, to: &Computer) -> Option<SessionInfo> {
        let models = peers::models(&to.id);
        let new = self.new_peer.as_mut()?;
        let first = models.first()?;
        if new.model.is_empty() && new.folder.is_empty() {
            // (Picked before it had said anything of itself.)
            let a = peers::about(&to.id)?;
            (new.folder, new.model, new.effort) = (a.folder, a.model, a.effort);
        }
        let m = models.iter().find(|m| m.id == new.model && Some(m.provider) == new.provider).or(models.iter().find(|m| m.id == new.model)).unwrap_or(first).clone();
        (new.provider, new.model) = (Some(m.provider), m.id.clone());
        let mut as_picked = Settings::default();
        (as_picked.provider, as_picked.model, as_picked.effort) = (new.provider, new.model.clone(), new.effort.clone());
        Some(SessionInfo::new(None, &as_picked, models, |_| m.name.clone()))
    }

    /// The classic New screen's rows for the computer picked.
    pub(crate) fn peer_form(&mut self, ui: &mut Ui, t: &Theme, to: &Computer) {
        let about = peers::about(&to.id).unwrap_or_default();
        caption(ui, &format!("Folder on {}", to.name), t.ink3);
        if let Some(new) = &mut self.new_peer {
            folder_choice(ui, t, to, &about, &mut new.folder);
        }
        ui.add_space(16.0);
        caption(ui, "Model", t.ink3);
        let Some(info) = self.peer_info(to) else {
            caption(ui, if to.online { "Loading its models…" } else { "It is off now" }, t.ink3);
            return;
        };
        let mut act = BoxActions::default();
        ui.horizontal(|ui| {
            ui.menu_button(&info.model, |ui| crate::session_box::provider_menu(ui, t, &info, &mut act));
            if !info.efforts.is_empty() {
                ui.menu_button(&info.effort, |ui| crate::session_box::effort_menu(ui, t, &info, &mut act));
            }
        });
        self.peer_picked(act);
        ui.add_space(16.0);
    }
}

/// A folder on `to`: typed, or one it used lately. True when one was picked.
fn folder_choice(ui: &mut Ui, t: &Theme, to: &Computer, about: &peers::About, folder: &mut String) -> bool {
    let field = TextEdit::singleline(folder).desired_width(f32::INFINITY).hint_text(if to.os == "windows" { "C:\\path\\to\\project" } else { "/path/to/project" });
    let typed = crate::text_menu::add(ui, field);
    let mut done = typed.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        for f in &about.folders {
            if ui.selectable_label(f == folder, RichText::new(f).color(t.ink2)).clicked() {
                *folder = f.clone();
                done = true;
            }
        }
    });
    done
}
