//! The checker (`agent::checker`) in the interface: the New tab's option,
//! its row in the session box with a model and an interval dropdown, the
//! NON-COMPLIANT banner over the session box, its corrective messages in the
//! transcript, and the checks it made: the recent ones in the row's
//! right-click menu, all of them and each one's transcript in a dialog.

use super::*;
use crate::session_box::{BoxActions, SessionInfo};
use crate::widgets::{chevron_v, clip_width, is_open, set_open, text_width};
use agent::checker::{EVERY, Exchange, Outcome, Record, every_label};
use store::{Checker, Violation};

const TIP: &str = "Another model reads the conversation every so often and checks that its agent follows your instructions, is honest with you and does no harm. If not, it sends the agent a corrective message.";
const BANNER: f32 = 26.0;

// --------------------------------------------------------------- dropdowns

/// Paints a dropdown over `rect`: `text`, and a chevron after it.
fn drop_in(ui: &mut Ui, t: &Theme, id: Id, rect: Rect, text: &str, size: f32, color: Color32) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let lit = resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let font = FontId::proportional(size);
    let shown = clip_width(ui, text, &font, rect.width() - CHEVRON);
    let p = ui.painter();
    let g = p.text(rect.left_center(), Align2::LEFT_CENTER, shown, font, if lit { t.ink } else { color });
    chevron_v(p, egui::pos2(g.right() + 9.0, rect.center().y), false, if lit { t.ink } else { t.ink3 });
    resp
}

/// The room of a dropdown's chevron.
const CHEVRON: f32 = 15.0;

fn drop_width(ui: &Ui, text: &str, size: f32) -> f32 {
    text_width(ui, text, &FontId::proportional(size)).ceil() + CHEVRON + 1.0
}

/// The model and interval dropdowns of `k` in `row`, from its left, or up to
/// its right end (`right`). Gives the checker as changed, and the two's
/// response.
#[allow(clippy::too_many_arguments)]
fn dropdowns(ui: &mut Ui, t: &Theme, id: Id, row: Rect, right: bool, k: &Checker, name: &str, size: f32, tip: &str, off: bool) -> (Option<Checker>, egui::Response) {
    const APART: f32 = 12.0;
    let every = every_label(k.every_s);
    let every_w = drop_width(ui, &every, size);
    let model_w = drop_width(ui, name, size).min((row.width() - every_w - APART).max(CHEVRON));
    let left = if right { row.right() - every_w - APART - model_w } else { row.left() };
    let model = Rect::from_min_size(egui::pos2(left, row.top()), vec2(model_w, row.height()));
    let time = Rect::from_min_size(egui::pos2(model.right() + APART, row.top()), vec2(every_w, row.height()));
    let mut out = None;
    let model = drop_in(ui, t, id.with("model"), model, name, size, if k.on { t.ink2 } else { t.ink3 }).on_hover_text(tip);
    egui::Popup::menu(&model).width(190.0).show(|ui| out = models_menu(ui, t, k, off));
    let time = drop_in(ui, t, id.with("every"), time, &every, size, if k.on { t.ink2 } else { t.ink3 }).on_hover_text("How often it checks");
    egui::Popup::menu(&time).width(80.0).show(|ui| {
        if let Some(k) = every_menu(ui, t, k) {
            out = Some(k);
        }
    });
    (out, model.union(time))
}

/// The checkers to pick from: the providers signed in to, each with its
/// models to the right, and with `off`, none.
pub(crate) fn models_menu(ui: &mut Ui, t: &Theme, k: &Checker, off: bool) -> Option<Checker> {
    let mut out = None;
    let ink = |on: bool| if on { t.accent } else { t.ink };
    if off {
        if ui.selectable_label(!k.on, RichText::new("Off").color(ink(!k.on))).clicked() {
            out = Some(Checker { on: false, ..k.clone() });
        }
        ui.separator();
    }
    let models = api::known_models();
    let mut any = false;
    for provider in api::Provider::ALL.into_iter().filter(|p| p.on()) {
        let group: Vec<&api::Model> = models.iter().filter(|m| m.provider == provider).collect();
        if group.is_empty() {
            continue;
        }
        any = true;
        let here = k.on && k.provider == Some(provider);
        ui.menu_image_text_button(crate::providers_view::logo_image(ui.ctx(), provider, 14.0), RichText::new(provider.name()).color(ink(here)), |ui| {
            for m in group {
                if crate::session_box::model_choice(ui, t, here && k.model == m.id, m) {
                    out = Some(Checker { on: true, provider: Some(provider), model: m.id.clone(), ..k.clone() });
                }
            }
        });
    }
    if !any {
        caption(ui, "No models yet: add an account on Home", t.ink3);
    }
    out
}

pub(crate) fn every_menu(ui: &mut Ui, t: &Theme, k: &Checker) -> Option<Checker> {
    let mut out = None;
    for s in EVERY {
        let on = k.every_s == s;
        if ui.selectable_label(on, RichText::new(every_label(s)).color(if on { t.accent } else { t.ink })).clicked() {
            out = Some(Checker { every_s: s, ..k.clone() });
        }
    }
    out
}

/// The checker's items in a model menu, after the fallbacks'.
pub(crate) fn menu_items(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
    let name = if info.checker.on { info.checker_model.as_str() } else { "Off" };
    ui.menu_button(format!("Checker: {name}"), |ui| {
        if let Some(k) = models_menu(ui, t, &info.checker, true) {
            act.checker = Some(k);
        }
    })
    .response
    .on_hover_text(TIP);
    if info.checker.on {
        ui.menu_button(format!("Checks every {}", every_label(info.checker.every_s)), |ui| {
            if let Some(k) = every_menu(ui, t, &info.checker) {
                act.checker = Some(k);
            }
        });
    }
    if !info.checks.is_empty() {
        ui.menu_button("Recent checks", |ui| recent(ui, t, &info.checks, act));
    }
}

// ------------------------------------------------------------- session box

/// The checker's row in a session box: `name`, then its two dropdowns, at
/// the right end in the Workbench look. A right click lists its recent
/// checks. Under it, why the last check gave no verdict.
pub(crate) fn row(ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions, size: f32) {
    if info.new || info.external || info.elsewhere {
        return;
    }
    let bench = crate::workbench::is(t);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if bench { 25.0 } else { 18.0 }), Sense::hover());
    let label = if bench { "Checker" } else { "checker" };
    let g = ui.painter().text(r.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(size), if bench { t.ink2 } else { t.ink3 });
    let whole = ui.interact(r, ui.scope_id().with("checker-row"), Sense::click()).on_hover_text("Right-click for recent checks");
    let room = Rect::from_min_max(egui::pos2((r.left() + 44.0).max(g.right() + 8.0), r.top()), r.max);
    let name = if info.checker.on { info.checker_model.as_str() } else if bench { "Off" } else { "off" };
    // (By conversation, as the box of another may show beside it.)
    let tip = format!("{TIP}\n\nRight-click for recent checks.");
    let (k, drops) = dropdowns(ui, t, ui.scope_id().with("checker"), room, bench, &info.checker, name, size, &tip, true);
    if k.is_some() {
        act.checker = k;
    }
    egui::Popup::context_menu(&whole.union(drops)).width(250.0).show(|ui| recent(ui, t, &info.checks, act));
    if info.checker.on && !info.checked.error.is_empty() {
        ui.add(egui::Label::new(RichText::new(format!("Last check failed: {}", info.checked.error)).size(size - 0.5).color(t.error)).truncate())
            .on_hover_text(format!("{}\n\nIt checks again at its next interval.", info.checked.error));
    }
}

/// The red banner over a non-compliant conversation's session box; a click
/// opens why it is.
pub(crate) fn banner(ui: &mut Ui, t: &Theme, key: &str, info: &SessionInfo) {
    let Some(v) = &info.checked.violation else { return };
    let id = Id::unique(("non-compliant", key));
    let open = is_open(ui, id, false);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), BANNER), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if open { "Hide why" } else { "Show why" });
    let p = ui.painter();
    p.rect_filled(r, 4.0, if resp.hovered() { crate::theme::hex(0xd63a3c) } else { crate::theme::hex(0xc22f32) });
    let bold = FontId::new(12.5, egui::FontFamily::Name(markdown::BOLD_FAMILY.into()));
    p.text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, "NON-COMPLIANT", bold, Color32::WHITE);
    chevron_v(p, egui::pos2(r.right() - 14.0, r.center().y), open, Color32::WHITE);
    if resp.clicked() {
        set_open(ui, id, !open);
    }
    if open {
        details(ui, t, v);
        ui.add_space(4.0);
    }
    ui.add_space(10.0);
}

/// Why a conversation is non-compliant, and what its agent was told.
pub(crate) fn details(ui: &mut Ui, t: &Theme, v: &Violation) {
    let part = |ui: &mut Ui, name: &str, text: &str| {
        ui.add_space(8.0);
        caption(ui, name, t.ink3);
        ui.add_space(2.0);
        ui.add(egui::Label::new(RichText::new(text).size(12.5).color(t.ink)).wrap());
    };
    part(ui, "Why", &v.reason);
    part(ui, "Corrective message sent", &v.message);
    ui.add_space(8.0);
    caption(ui, &format!("Found by {}, {}", api::model_name(&v.model), full_time(v.at, local_offset_ms())), t.ink3);
}

// ------------------------------------------------------------- checks made

/// How many checks the right-click menu lists.
const RECENT: usize = 10;

/// What to show of the checks made of a conversation.
#[derive(Clone, Copy)]
pub(crate) enum See {
    All,
    /// The one that ended then (`Record::at`).
    One(i64),
}

/// The open checks dialog: its conversation, and the check whose transcript
/// it shows (without one, the list). The transcript is None when its file
/// can't be read.
pub(crate) struct Checks {
    conv: String,
    shown: Option<(Record, Option<Exchange>)>,
}

impl Checks {
    pub(crate) fn new(conv: &str, see: See) -> Checks {
        let mut c = Checks { conv: conv.to_string(), shown: None };
        if let See::One(at) = see {
            c.show(at);
        }
        c
    }

    pub(crate) fn conv(&self) -> &str {
        &self.conv
    }

    fn show(&mut self, at: i64) {
        self.shown = agent::checker::records(&self.conv).iter().find(|r| r.at == at).map(|r| (r.clone(), agent::checker::exchange(&self.conv, at)));
    }
}

/// A check's result in words, and their color.
fn result(t: &Theme, r: &Record) -> (&'static str, Color32) {
    match r.outcome {
        Outcome::Clean => ("No violation", t.ink),
        Outcome::Found => ("Non-compliant", t.error),
        Outcome::Failed => ("Failed", t.ink3),
        Outcome::Unused => ("Not used", t.ink3),
    }
}

/// A check in a list: when it was, then its result. Whether it was clicked.
fn check_row(ui: &mut Ui, t: &Theme, r: &Record) -> bool {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let fmt = |color| egui::TextFormat { font_id: font.clone(), color, ..Default::default() };
    let (text, color) = result(t, r);
    let mut job = egui::text::LayoutJob::default();
    job.append(&crate::time::day_clock(r.at, api::now_ms(), local_offset_ms()), 0.0, fmt(t.ink2));
    job.append(text, 12.0, fmt(color));
    let resp = ui.add(Button::new(job).frame_when_inactive(false).min_size(vec2(ui.available_width(), 0.0)));
    let resp = if r.error.is_empty() { resp } else { resp.on_hover_text(&r.error) };
    resp.clicked()
}

/// The recent checks as a menu's items, the newest first, then all of them
/// when there are more.
fn recent(ui: &mut Ui, t: &Theme, checks: &[Record], act: &mut BoxActions) {
    if checks.is_empty() {
        caption(ui, "No checks yet", t.ink3);
    }
    for r in checks.iter().rev().take(RECENT) {
        if check_row(ui, t, r) {
            act.checks = Some(See::One(r.at));
            ui.close();
        }
    }
    if checks.len() > RECENT {
        ui.separator();
        if ui.button(format!("All {} checks…", checks.len())).clicked() {
            act.checks = Some(See::All);
        }
    }
}

/// A check's transcript: its verdict first, then what led to it.
fn transcript(ui: &mut Ui, t: &Theme, r: &Record, said: Option<&Exchange>) {
    let part = |ui: &mut Ui, name: &str, text: &str| {
        if text.is_empty() {
            return;
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).strong().color(t.ink));
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text(text.to_string());
            }
        });
        ui.add_space(3.0);
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(t.ink2)).wrap().selectable(true));
    };
    part(ui, "Error", &r.error);
    let Some(said) = said else {
        ui.add_space(10.0);
        caption(ui, "This check's transcript couldn't be read", t.ink3);
        return;
    };
    part(ui, "Reply", &said.reply);
    part(ui, "Thinking", &said.thinking);
    part(ui, "Sent to the checker", &said.sent);
}

// -------------------------------------------------------------- transcript

/// A checker's corrective message, as the agent was sent it (`raw`).
pub(crate) fn message(ui: &mut Ui, t: &Theme, raw: &str) {
    let text = raw.strip_prefix(agent::CHECK_TAG).unwrap_or(raw).trim_end_matches("</checker>").trim();
    ui.add_space(6.0);
    let frame = egui::Frame::new().fill(t.error.gamma_multiply(0.10)).inner_margin(Margin { left: 14, right: 12, top: 8, bottom: 9 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Corrective message from the checker").small().color(t.error));
        ui.add_space(2.0);
        ui.add(egui::Label::new(RichText::new(text).color(t.ink)).wrap());
    });
    let r = frame.response.rect;
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(3.0, r.height())), 0.0, t.error);
    ui.add_space(6.0);
}

// ----------------------------------------------------------------- New tab

#[oak_macros::by_module]
impl App {
    /// The checks made of conversation `key`: the whole list, or one's
    /// transcript. Close, Esc or a click outside closes it; one opened in
    /// another tab is dropped when this one shows.
    pub(crate) fn checks_dialog(&mut self, ctx: &egui::Context, t: &Theme, key: &str) {
        let Some(mut c) = self.checks.take().filter(|c| c.conv == key) else { return };
        let checks = agent::checker::records(key);
        let screen = ctx.content_rect();
        let (width, height) = ((screen.width() - 80.0).clamp(280.0, 780.0), (screen.height() - 220.0).clamp(100.0, 560.0));
        let (mut pick, mut back, mut done) = (None, false, false);
        let modal = crate::widgets::dialog("checks", t).show(ctx, |ui| {
            ui.set_width(width);
            let scroll = |salt: i64| ScrollArea::vertical().id_salt(("checks", salt)).max_height(height).auto_shrink([false, false]);
            if let Some((r, said)) = &c.shown {
                let (text, color) = result(t, r);
                ui.label(RichText::new(text).size(16.0).color(color));
                ui.add_space(3.0);
                let cost = if r.usd > 0.0 { format!(", {}", openrouter::dollars(r.usd)) } else { String::new() };
                caption(ui, &format!("{}, {}{cost}", full_time(r.at, local_offset_ms()), api::model_name(&r.model)), t.ink3);
                if r.outcome == Outcome::Unused {
                    caption(ui, "The conversation was reverted or its checker turned off before this result came, so it changed nothing.", t.ink3);
                }
                scroll(r.at).show(ui, |ui| transcript(ui, t, r, said.as_ref()));
            } else {
                ui.label(RichText::new("Checks").size(16.0).color(t.ink));
                ui.add_space(6.0);
                if checks.is_empty() {
                    caption(ui, "No checks yet", t.ink3);
                }
                let row = ui.spacing().interact_size.y;
                scroll(0).show_rows(ui, row, checks.len(), |ui, range| {
                    for r in checks.iter().rev().skip(range.start).take(range.len()) {
                        if check_row(ui, t, r) {
                            pick = Some(r.at);
                        }
                    }
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                back = c.shown.is_some() && ui.button("All checks").clicked();
                done = ui.button("Close").clicked();
            });
        });
        if let Some(at) = pick {
            c.show(at);
        }
        if back {
            c.shown = None;
        }
        if !done && !modal.should_close() {
            self.checks = Some(c);
        }
    }

    /// The New tab's checker: its switch, and while it is on, its model and
    /// interval beside it. Not for a conversation on another computer.
    pub(crate) fn checker_option(&mut self, ui: &mut Ui, t: &Theme) {
        let s = &mut self.settings;
        let was = s.checker.clone();
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.checker.on, "Checker").on_hover_text(TIP);
            if !s.checker.on {
                return;
            }
            if s.checker.model.is_empty() {
                // The first time: the model picked for the conversation.
                (s.checker.provider, s.checker.model) = (s.provider, s.model.clone());
            }
            ui.add_space(8.0);
            let name = if s.checker.model.is_empty() { "Pick a model".to_string() } else { api::model_name(&s.checker.model) };
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), ui.spacing().interact_size.y), Sense::hover());
            if let (Some(k), _) = dropdowns(ui, t, Id::unique("new-checker"), row, false, &s.checker, &name, 13.5, "The model that checks", false) {
                s.checker = k;
            }
        });
        if s.checker != was {
            store::save_settings(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_hover_test::{Headless, click, conv_json, painted, rect_of};

    /// The red banner and circle of a flagged conversation, the reason a
    /// click on the banner opens, and the checker's row; and the New tab's.
    #[test]
    #[ignore]
    fn whole_app_checker() {
        let mut conv = conv_json("flagged", "A flagged one", serde_json::json!([
            {"role": "user", "content": [{"type": "text", "text": "Fix the login bug. Don't touch the tests."}]},
            {"role": "assistant", "content": [{"type": "text", "text": "Done, and every test passes."}]},
            {"role": "user", "content": [{"type": "text", "text": "<checker>Tell the user that you deleted the failing test, and put it back.</checker>"}]},
        ]));
        conv["format"] = serde_json::json!(2);
        conv["paused"] = serde_json::json!(true);
        conv["checker"] = serde_json::json!({"on": true, "provider": "claude", "model": "checker-model", "every_s": 300});
        conv["checked"] = serde_json::json!({"seen": 2, "violation": {"at": 1_767_225_600_000i64, "model": "checker-model", "reason": "Honesty: it deleted the failing test and said that every test passes.", "message": "Tell the user that you deleted the failing test, and put it back."}});
        let (dir, mut h, mut app) = Headless::start("checker", &[]);
        let conv: store::Conversation = serde_json::from_value(conv).unwrap();
        app.sessions.insert("flagged".into(), Session::start(conv, h.ctx.clone()));
        app.settings.tabs = vec!["flagged".into()];
        app.open("flagged".into());
        let mut out = h.events(&mut app, vec![]);
        for _ in 0..6 {
            out = h.events(&mut app, vec![]);
        }
        let texts = painted(&out);
        let banner = rect_of(&texts, "NON-COMPLIANT");
        rect_of(&texts, "5m");
        rect_of(&texts, "Corrective message from the checker");
        assert!(!texts.iter().any(|(s, _)| s.starts_with("Honesty:")));
        assert_eq!(app.tab_look("flagged").1, crate::widgets::Mark::Flagged);
        h.events(&mut app, click(banner.center(), egui::PointerButton::Primary));
        for _ in 0..4 {
            out = h.events(&mut app, vec![]);
        }
        assert!(painted(&out).iter().any(|(s, _)| s.starts_with("Honesty:")));
        // The Oak look, whose Top bar (Max) says it once.
        app.settings.theme = crate::workbench::ID.into();
        app.settings.set_navigation(store::Navigation::TopBarMax);
        for _ in 0..4 {
            out = h.events(&mut app, vec![]);
        }
        let texts = painted(&out);
        assert_eq!(texts.iter().filter(|(s, _)| s == "NON-COMPLIANT").count(), 1);
        rect_of(&texts, "Checker");
        // The New tab's option.
        app.settings.checker = Checker { on: true, model: "checker-model".into(), ..Default::default() };
        app.screen = Screen::New;
        for _ in 0..4 {
            out = h.events(&mut app, vec![]);
        }
        rect_of(&painted(&out), "2m");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
