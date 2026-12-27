//! Session info in the Workbench look (`workbench.rs`), pulled out beside a
//! conversation, its sections a tab each:
//!
//! - Overview: its folder, goal, agents, timers, schedules, meters and use.
//! - Prompt: the system prompt as it was sent, a part at a time.
//! - Tools: which tools it may use.
//! - Context: what the next request sends, by part and size.
//! - Trace: every block of it, the newest first, as the model gets it.
//! - Tasks: its background tasks.
//!
//! Prompt, Context and Trace come from what is saved of the requests
//! (`agent::sent_messages`, `prefix::Pin`, the marks' `sent`), never from a
//! prompt built afresh, and are worked out on a thread of their own when the
//! conversation changed (`Report`).

use super::*;
use crate::session_box::{BoxActions, SessionInfo, goal_rows, meter_rows, notes_list, tasks_list};
use crate::theme::hex;
use crate::widgets::chevron;
use crate::workbench as wb;
use crate::workbench_top::TaskRows;
use std::sync::atomic::{AtomicBool, Ordering};

const TABS: [&str; 6] = ["Overview", "Prompt", "Tools", "Context", "Trace", "Tasks"];
/// Its width as it starts, and opened out.
pub(crate) const WIDTH: f32 = 340.0;
const WIDE: f32 = 640.0;
/// The conversation keeps at least this.
const ROOM: f32 = 420.0;
const MIN_WIDTH: f32 = 280.0;
const MAX_MODE_MIN: f32 = 248.0;
/// Side chat's minimum plus the room it leaves for the main conversation.
const TWO_CHATS: f32 = 700.0;
const ROW: f32 = 26.0;
const PAD: f32 = 16.0;

/// What part of a request a block is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    System,
    Tools,
    Summary,
    You,
    Oak,
    Reply,
    Thinking,
    Calls,
    Results,
    Images,
}

impl Part {
    const ALL: [(Part, &str, u32); 10] = [
        (Part::System, "System prompt", 0xb9d49e),
        (Part::Tools, "Tools", 0x7fa66a),
        (Part::Summary, "Summary", 0xd0bc7a),
        (Part::You, "Your messages", 0xf0a35e),
        (Part::Oak, "Notes from Oak", 0xa07a56),
        (Part::Reply, "Replies", 0x78b5d4),
        (Part::Thinking, "Thinking", 0x5b7f97),
        (Part::Calls, "Tool calls", 0xb79ce0),
        (Part::Results, "Tool output", 0x7d6aa3),
        (Part::Images, "Images", 0xf08f88),
    ];

    fn look(self) -> (&'static str, Color32) {
        let (_, name, color) = Self::ALL[self as usize];
        (name, hex(color))
    }
}

/// One block of what the model gets.
#[derive(Debug)]
struct Entry {
    part: Part,
    /// Its first words, and the whole of it as the model gets it.
    head: String,
    text: String,
    tokens: u64,
}

/// What the next request sends, as of the conversation's revision `rev`.
#[derive(Default)]
struct Report {
    rev: u64,
    /// The system prompt's parts: a heading each, and its text.
    system: Vec<(String, String)>,
    tools: Vec<(String, String)>,
    entries: Vec<Entry>,
}

/// About how many tokens an image is.
const IMAGE: u64 = 1500;

fn size(text: &str) -> u64 {
    crate::rolling::estimate(text.len())
}

impl Report {
    fn of(c: &Conversation, rev: u64) -> Report {
        let pin = c.prefix.pin.as_ref();
        // (A provider with nothing pinned: as its first request was marked.)
        let marked = |kind: store::MarkKind| c.marks.iter().rev().find(|m| m.kind == kind && !m.sent.is_empty()).map(|m| store::split_sent(&m.sent)).unwrap_or_default();
        let mut system = vec![];
        match pin.map(|p| p.system.as_str()).filter(|s| !s.is_empty()) {
            Some(s) => system = parts(s),
            None => {
                for (title, body) in marked(store::MarkKind::Instructions) {
                    let mut of = parts(body);
                    if let Some(first) = of.first_mut().filter(|f| f.0.is_empty()) {
                        first.0 = title.to_string();
                    }
                    system.extend(of);
                }
            }
        }
        let tools = match pin.filter(|p| !p.tools.is_empty()) {
            Some(p) => p.tools.iter().map(|d| (d["name"].as_str().or(d["type"].as_str()).unwrap_or("tool").to_string(), pretty(d))).collect(),
            None => marked(store::MarkKind::Tools).into_iter().map(|(name, body)| (name.to_string(), body.to_string())).collect(),
        };
        let summarized = c.rolling.active().is_some();
        let mut entries = vec![];
        for (i, m) in agent::sent_messages(c).iter().enumerate() {
            let yours = m["role"] == "user";
            for b in m["content"].as_array().into_iter().flatten() {
                entries.push(entry(b, yours, summarized && i == 0));
            }
        }
        Report { rev, system, tools, entries }
    }

    /// How much each part is, those that are there, in `Part::ALL`'s order.
    fn sizes(&self) -> Vec<(Part, u64)> {
        let of = |p: Part| match p {
            Part::System => self.system.iter().map(|s| size(&s.1)).sum(),
            Part::Tools => self.tools.iter().map(|s| size(&s.1)).sum(),
            p => self.entries.iter().filter(|e| e.part == p).map(|e| e.tokens).sum::<u64>(),
        };
        Part::ALL.iter().map(|p| (p.0, of(p.0))).filter(|p| p.1 > 0).collect()
    }
}

/// `v` without Oak's own keys, over several lines.
fn pretty(v: &Value) -> String {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| !k.starts_with("_oak"));
    }
    serde_json::to_string_pretty(&v).unwrap_or_default()
}

fn entry(b: &Value, yours: bool, summary: bool) -> Entry {
    let text = |b: &Value| b["text"].as_str().or(b["thinking"].as_str()).unwrap_or("").to_string();
    let (part, head, text) = match b["type"].as_str().unwrap_or("") {
        "tool_call" => {
            let name = b["name"].as_str().unwrap_or("");
            let (tool, input) = tools::canonical_cow(name, &b["input"]);
            let what = crate::look::one_line(&crate::transcript::tool_summary(&tool, &input));
            (Part::Calls, if what.is_empty() { name.to_string() } else { format!("{name}  {what}") }, format!("{name}\n{}", pretty(&b["input"])))
        }
        "tool_result" => {
            let out = match &b["content"] {
                Value::Array(list) => list.iter().map(|x| if x["type"] == "text" { text(x) } else { "[image]".into() }).collect::<Vec<_>>().join("\n"),
                x => x.as_str().unwrap_or("").to_string(),
            };
            (Part::Results, String::new(), if b["is_error"] == true { format!("(an error)\n{out}") } else { out })
        }
        "image" => (Part::Images, "An image".into(), "[image]".into()),
        "reasoning" | "thinking" => (Part::Thinking, String::new(), text(b)),
        "text" if summary => (Part::Summary, String::new(), text(b)),
        "text" if !yours => (Part::Reply, String::new(), text(b)),
        "text" => (if crate::transcript::user_authored(b) { Part::You } else { Part::Oak }, String::new(), text(b)),
        _ => (if yours { Part::Oak } else { Part::Reply }, String::new(), pretty(b)),
    };
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("(nothing)");
    let head = if head.is_empty() { first.chars().take(160).collect() } else { head };
    let tokens = if part == Part::Images { IMAGE } else { size(&text) };
    Entry { part, head, text, tokens }
}

/// A prompt cut at its headings ("# …", "## …") and tags that take a line of
/// their own ("<env>"), each part with its name; what comes first may have
/// none.
fn parts(s: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut fence = false;
    let mut inside: Option<String> = None;
    for line in s.split_inclusive('\n') {
        let l = line.trim_end();
        fence ^= l.trim_start().starts_with("```");
        let tag = l.strip_prefix('<').and_then(|x| x.strip_suffix('>')).filter(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)));
        let name = match () {
            _ if fence || inside.is_some() => None,
            _ => l.strip_prefix("# ").or_else(|| l.strip_prefix("## ")).or(tag).map(|n| n.trim().to_string()),
        };
        if tag.is_some() && !fence && inside.is_none() {
            inside = tag.map(|t| format!("</{t}>"));
        }
        if let Some(name) = name {
            out.push((name, String::new()));
        } else if out.is_empty() {
            out.push(Default::default());
        }
        if let Some(last) = out.last_mut() {
            last.1.push_str(line);
        }
        if inside.as_deref() == Some(l) {
            inside = None;
        }
    }
    out.retain(|p| !p.1.trim().is_empty());
    out
}

/// The panel's state (`workbench::State`).
#[derive(Default)]
pub(crate) struct Panel {
    tab: usize,
    /// The conversation reported on, the report, and whether one is being
    /// made.
    of: String,
    report: Arc<Mutex<Option<Arc<Report>>>>,
    making: Arc<AtomicBool>,
    made: Option<Instant>,
    tools_filter: String,
    trace_filter: String,
    /// Session info (including Max's card) was handled before the transcript.
    pub(crate) docked: bool,
    /// Max opens details from the short summary, independently of the tab-strip toggle.
    pub(crate) max_expanded: bool,
    /// Right limit for a centered chat beside a floating card (not a dock).
    pub(crate) chat_right: Option<f32>,
}

impl Panel {
    pub(crate) fn open_max(&mut self) {
        self.tab = 0;
        self.max_expanded = true;
    }
}

// ------------------------------------------------------------------- parts

/// A section's name.
fn head(ui: &mut Ui, t: &Theme, name: &str) {
    ui.add_space(16.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    wb::text(ui, r.left_center(), name, 12.5, r.width(), t.ink3);
}

/// A section's name in Overview, or in the session box (`boxed`), where a
/// line parts it from what is above.
fn section(ui: &mut Ui, t: &Theme, name: &str, boxed: bool) {
    if !boxed {
        return head(ui, t, name);
    }
    crate::workbench_top::rule(ui, t);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    wb::text(ui, r.left_center(), name, 11.5, r.width(), t.ink3);
}

/// The size of rows' text in Overview, or in the smaller session box.
fn text_size(boxed: bool) -> f32 {
    if boxed { crate::workbench_top::TEXT } else { 13.5 }
}

/// What something is, and how much or which.
pub(crate) fn fact(ui: &mut Ui, t: &Theme, name: &str, value: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let right = wb::text_right(ui, r.right_center(), value, 13.5, t.ink);
    wb::text(ui, r.left_center(), name, 13.5, right.left() - r.left() - 10.0, t.ink2);
    resp
}

/// Words in a paragraph.
fn note(ui: &mut Ui, t: &Theme, s: &str) {
    ui.add(egui::Label::new(RichText::new(s).size(13.0).color(t.ink3)).wrap());
}

/// A row that opens: a chevron, a color when it has one, its name and its
/// size. True while it is open.
pub(crate) fn opens(ui: &mut Ui, t: &Theme, id: Id, color: Option<Color32>, name: &str, right: &str) -> bool {
    let mut open = crate::widgets::is_open(ui, id, false);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    if !ui.is_rect_visible(r) {
        return open;
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), 4.0, wb::hover());
    }
    let ink = if resp.hovered() || open { t.ink } else { t.ink2 };
    chevron(ui.painter(), egui::pos2(r.left() + 5.0, r.center().y), open, t.ink3);
    let mut x = r.left() + 18.0;
    if let Some(c) = color {
        ui.painter().rect_filled(Rect::from_center_size(egui::pos2(x + 3.5, r.center().y), vec2(7.0, 7.0)), 1.0, c);
        x += 15.0;
    }
    let p = ui.painter();
    let size = crate::widgets::ink_centered(p, r.right_center(), Align::Max, right.to_owned(), FontId::proportional(12.5), t.ink3);
    let font = FontId::proportional(13.5);
    let name = crate::widgets::clip_width(ui, name, &font, (size.left() - x - 10.0).max(0.0));
    crate::widgets::ink_centered(p, egui::pos2(x, r.center().y), Align::Min, name, font, ink);
    if resp.clicked() {
        open = !open;
        crate::widgets::set_open(ui, id, open);
    }
    open
}

/// Two lines and a time, which a click does something with.
fn two_lines(ui: &mut Ui, t: &Theme, id: Id, name: &str, under: &str, right: &str, dim: bool) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.hovered() {
        ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), 4.0, wb::hover());
    }
    let y = r.center().y;
    let side = wb::text_right(ui, egui::pos2(r.right(), y - 9.0), right, 12.5, t.ink3);
    wb::text(ui, egui::pos2(r.left(), y - 9.0), name, 13.5, side.left() - r.left() - 10.0, if dim { t.ink4 } else { t.ink });
    wb::text(ui, egui::pos2(r.left(), y + 9.0), under, 12.5, r.width(), t.ink3);
    resp
}

fn tokens(n: u64) -> String {
    crate::workbench_work::count(n)
}

fn max_card_room(room: Rect, multiple_panes: bool) -> (Rect, bool) {
    let margin = room.width() / 2.0 - look::MIN_CHAT_W / 2.0;
    let min = look::INFO_MIN_W + 2.0 * look::GAP;
    let beside = !multiple_panes && margin >= min;
    let free = room.right() - look::transcript_x(room.x_range()).max;
    let width = free.clamp(min, look::INFO_W + 2.0 * look::GAP);
    let height = if beside { room.height() } else { room.height() * 0.45 };
    (Rect::from_min_size(egui::pos2(room.right() - width, room.top()), vec2(width, height)), beside)
}

impl App {
    /// Session info, at the right of a conversation. Returns whether it also
    /// drew the side chat, stacked below the info when three columns don't fit.
    pub(crate) fn bench_info(&mut self, ui: &mut Ui, t: &Theme) -> bool {
        let max = self.settings.navigation() == store::Navigation::TopBarMax;
        self.bench.info.docked = false;
        self.bench.info.chat_right = None;
        self.session_boxes.clear();
        let Some(key) = self.info_key().filter(|_| max || self.settings.session_info) else { return false };
        let side = if max { self.shown_side_chat() } else { None };
        if max && !self.bench.info.max_expanded {
            self.bench.info.docked = true;
            self.floating_max_card(ui, t, &key, side.is_some() || self.shown_view().is_some());
            return false;
        }
        let available = ui.available_width();
        let stacked = side.is_some() && available < TWO_CHATS + MAX_MODE_MIN;
        let room = if side.is_some() && !stacked { TWO_CHATS } else { ROOM };
        let most = if max { (available - room).max(MAX_MODE_MIN.min(available * 0.4)) } else { available - room };
        if !max && most < MIN_WIDTH {
            return false;
        }
        let least = if max { MAX_MODE_MIN.min(most) } else { MIN_WIDTH };
        let w = self.settings.info_width.clamp(least, most);
        let id = if max { "bench-info-max" } else { "bench-info" };
        self.bench.info.docked = true;
        let r = egui::Panel::right(id)
            .exact_size(w)
            .resizable(false)
            .frame(egui::Frame::new().fill(t.bg))
            .show_separator_line(false)
            .show(ui, |ui| {
                let r = ui.max_rect();
                ui.expand_to_include_rect(r);
                if let Some(side) = side.as_deref().filter(|_| stacked) {
                    // Fit both in a common right rail, rather than squeeze or
                    // hide either conversation at smaller window widths.
                    let h = r.height() * 0.54;
                    egui::Panel::top("bench-max-over-side-chat").exact_size(h).frame(egui::Frame::NONE).show_separator_line(false).show(ui, |ui| {
                        let r = ui.max_rect();
                        ui.expand_to_include_rect(r);
                        self.info_content(ui, t, r, &key, max);
                    });
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.side_chat_content(ui, t, side));
                } else {
                    self.info_content(ui, t, r, &key, max);
                }
            })
            .response
            .rect;
        // Keep the inspector's chosen width on release.
        ui.painter().vline(r.left() + 0.5, r.y_range(), Stroke::new(1.0, t.line));
        let edge = Rect::from_x_y_ranges(r.left() - 4.0..=r.left() + 4.0, r.y_range());
        let resp = ui.interact(edge, Id::unique((id, "edge")), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if resp.hovered() || resp.dragged() {
            ui.painter().vline(r.left() + 1.0, r.y_range(), Stroke::new(2.0, t.accent.gamma_multiply(0.7)));
        }
        if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.drag_stopped()) {
            self.settings.info_width = (r.right() - p.x).clamp(least, most);
        }
        if resp.drag_stopped() {
            store::save_settings(&self.settings);
        }
        stacked
    }

    /// Float the original card in the right margin. If the room is narrow
    /// or split between panes, use only the height of the card above them.
    fn floating_max_card(&mut self, ui: &mut Ui, t: &Theme, key: &str, multiple_panes: bool) {
        let room = ui.available_rect_before_wrap();
        let (card, beside) = max_card_room(room, multiple_panes);
        if beside {
            // `bench_box` starts the card GAP points inside this rectangle.
            self.bench.info.chat_right = Some(card.left());
        }
        self.bench_box(ui.ctx(), t, card, key);
        if !beside && let Some(r) = self.session_boxes.last() {
            let height = (r.bottom() + look::GAP - room.top()).clamp(0.0, card.height());
            egui::Panel::top("max-card-height")
                .exact_size(height)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(t.bg))
                .show(ui, |ui| ui.expand_to_include_rect(ui.max_rect()));
        }
    }

    fn info_content(&mut self, ui: &mut Ui, t: &Theme, r: Rect, key: &str, max: bool) {
        ui.shrink_clip_rect(r);
        ui.style_mut().text_styles.insert(egui::TextStyle::Small, FontId::proportional(13.0));
        self.info_panel(ui, t, r, key, max);
    }

    fn info_title(ui: &mut Ui, t: &Theme, name: Rect, info: &SessionInfo) -> bool {
        let resp = ui.interact(name, Id::unique("bench-info-title"), Sense::click());
        wb::bold(ui, name.left_center(), &info.title, 15.0, name.width(), t.ink);
        let can_rename = info.parent.is_none();
        let tip = if can_rename { format!("{}\nDouble-click to rename", info.title) } else { info.title.clone() };
        resp.on_hover_text(tip).double_clicked() && can_rename
    }

    fn info_panel(&mut self, ui: &mut Ui, t: &Theme, r: Rect, key: &str, max: bool) {
        let info = self.session_info(key, ui.ctx());
        let mut act = BoxActions::default();
        let b = Rect::from_center_size(egui::pos2(r.right() - 22.0, r.top() + 24.0), vec2(26.0, 26.0));
        if max {
            if wb::panel_btn(ui, t, b, "max-info-collapse", true, true, "Collapse session info") {
                self.bench.info.max_expanded = false;
            }
        } else {
            let wide = r.width() > (WIDTH + WIDE) / 2.0;
            let resp = ui.interact(b, Id::unique("bench-info-wide"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(b, wb::R, wb::hover());
            }
            let way = if wide { 1.0 } else { -1.0 };
            for dx in [-2.5, 2.5] {
                let c = b.center() + vec2(dx, 0.0);
                let line = vec![c + vec2(-way * 2.0, -4.0), c + vec2(way * 2.0, 0.0), c + vec2(-way * 2.0, 4.0)];
                ui.painter().add(egui::Shape::line(line, Stroke::new(1.4, if resp.hovered() { t.ink } else { t.ink3 })));
            }
            if resp.on_hover_text(if wide { "Make it narrow" } else { "Make it wide" }).clicked() {
                self.settings.info_width = if wide { WIDTH } else { WIDE };
                store::save_settings(&self.settings);
            }
        }
        let name = Rect::from_min_max(egui::pos2(r.left() + PAD, r.top() + 12.0), egui::pos2(b.left() - 6.0, r.top() + 36.0));
        act.rename = Self::info_title(ui, t, name, &info);

        // The tabs, as far apart as they fit.
        let font = FontId::proportional(13.5);
        let widths = TABS.map(|s| crate::widgets::text_width(ui, s, &font));
        let content_w = (r.width() - 2.0 * PAD).max(0.0);
        let total = widths.iter().sum::<f32>();
        let wrap = max && total + 6.0 * (TABS.len() - 1) as f32 > content_w;
        let gap = ((content_w - total) / (TABS.len() - 1) as f32).clamp(6.0, 20.0);
        let y = r.top() + 44.0;
        let mut x = r.left() + PAD;
        let line = y + if wrap { 56.0 } else { 28.0 };
        ui.painter().hline(r.x_range(), line, Stroke::new(1.0, t.line));
        for (i, (name, w)) in TABS.iter().zip(widths).enumerate() {
            let (tab, hit) = if wrap {
                let cell = content_w / 3.0;
                let at = egui::pos2(r.left() + PAD + (i % 3) as f32 * cell, y + (i / 3) as f32 * 28.0);
                let hit = Rect::from_min_size(at, vec2(cell, 28.0));
                (Rect::from_min_size(at, vec2(w.min((cell - 4.0).max(0.0)), 28.0)), hit)
            } else {
                let tab = Rect::from_min_size(egui::pos2(x, y), vec2(w, 28.0));
                (tab, tab.expand2(vec2(gap / 2.0, 0.0)))
            };
            let on = self.bench.info.tab == i;
            let resp = ui.interact(hit, Id::unique(("bench-info-tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            wb::text(ui, tab.left_center(), name, 13.5, tab.width() + 2.0, if on || resp.hovered() { t.ink } else { t.ink3 });
            if on {
                ui.painter().hline(tab.x_range(), tab.bottom() - 0.5, Stroke::new(2.0, t.accent));
            }
            if resp.clicked() {
                self.bench.info.tab = i;
            }
            x += w + gap;
        }

        let body = Rect::from_min_max(egui::pos2(r.left() + PAD, line + 1.0), egui::pos2(r.right() - 4.0, r.bottom()));
        let tab = self.bench.info.tab;
        ui.scope_builder(UiBuilder::new().max_rect(body).id_salt(("bench-info", tab)), |ui| {
            // (Each conversation keeps its place in each tab.)
            ScrollArea::vertical().id_salt((key, tab)).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_width(body.width() - PAD + 4.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                match tab {
                    0 => self.info_overview(ui, t, key, &info, &mut act),
                    1 => self.info_prompt(ui, t, key, &info),
                    2 => self.info_tools(ui, t, &info, &mut act),
                    3 => self.info_context(ui, t, key),
                    4 => self.info_trace(ui, t, key),
                    _ => self.info_tasks(ui, t, key, body.height()),
                }
                ui.add_space(20.0);
            });
        });
        self.box_actions(ui.ctx(), t, key, &info, act);
    }

    fn info_overview(&mut self, ui: &mut Ui, t: &Theme, key: &str, info: &SessionInfo, act: &mut BoxActions) {
        ui.add_space(10.0);
        crate::session_box::folder_row(ui, info, RichText::new(&info.folder).size(13.0).color(t.ink3));
        self.info_goal(ui, t, key, info, act, false);
        self.box_tasks(ui, t, key, TaskRows::Overview);
        for s in crate::session_box::about(info) {
            ui.add_space(8.0);
            note(ui, t, s);
        }
        self.info_extras(ui, t, key, info, act, false);

        let Some(s) = self.sessions.get(key) else { return };
        let (k, spent) = {
            let c = s.conv.lock().unwrap();
            (c.tokens, c.spent)
        };
        head(ui, t, "Used so far");
        fact(ui, t, "Requests", &tokens(k.requests));
        fact(ui, t, "Tokens written", &tokens(k.output)).on_hover_text("What the model wrote: replies, thinking and tool calls");
        fact(ui, t, "Tokens read, new", &tokens(k.input + k.cache_write)).on_hover_text("What it read for the first time, or that had left the cache");
        fact(ui, t, "Tokens read, cached", &tokens(k.cache_read)).on_hover_text("What it read again from the provider's cache, at a tenth of the price");
        if spent > 0.0 {
            fact(ui, t, "Spent", &format!("${spent:.2}"));
        }
        if let Some(b) = plugins::parts().composer_boxes.first() {
            ui.add_space(16.0);
            let w = ui.available_width();
            crate::composer::side_box(ui, t, w, |ui| b.show(ui, self));
        }
    }

    pub(crate) fn info_goal(&mut self, ui: &mut Ui, t: &Theme, key: &str, info: &SessionInfo, act: &mut BoxActions, boxed: bool) {
        // (A chat has no goals: `tools::CHAT_TOOLS`.)
        if crate::session_box::takes_goal(info) {
            section(ui, t, "Goal", boxed);
            let editing = self.goal_edit.as_mut().filter(|g| g.key == key);
            if editing.is_none() && info.goal.trim().is_empty() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                wb::text(ui, r.left_center(), "None", 13.5, 100.0, t.ink2);
                act.edit_start |= wb::link(ui, t, r.right_center(), "Set a goal");
            } else {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    goal_rows(ui, t, info, &FontId::proportional(text_size(boxed)), true, editing, act);
                });
            }
        }
    }

    /// Agents, schedule and meters, in Overview and the floating box.
    pub(crate) fn info_extras(&mut self, ui: &mut Ui, t: &Theme, key: &str, info: &SessionInfo, act: &mut BoxActions, boxed: bool) {
        if info.swarm.is_some() || info.parent.is_some() || !info.agents.is_empty() || info.has_advisor() {
            section(ui, t, "Agents", boxed);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                crate::session_box::agent_links(ui, t, info, &FontId::proportional(text_size(boxed)), act);
            });
        }

        let tasks: Vec<_> = crate::schedule::book().tasks.iter().filter(|k| k.conv == key || k.by == key).cloned().collect();
        if !tasks.is_empty() || !info.heartbeats.is_empty() {
            section(ui, t, "Schedule", boxed);
            for (i, k) in tasks.into_iter().enumerate() {
                let time = if k.off || k.next_at == 0 { "off".to_string() } else { crate::workbench_schedule::due_in(k.next_at) };
                let resp = two_lines(ui, t, Id::unique(("bench-info-task", i)), &k.name, &k.words(), &time, k.off);
                if resp.on_hover_text(format!("{}\n\nClick to change it", k.prompt)).clicked() {
                    self.bench.draft = Some(crate::workbench_schedule::Draft::of(k));
                    self.go(wb::Place::Schedule);
                }
            }
            for h in &info.heartbeats {
                let resp = two_lines(ui, t, Id::unique(("bench-info-beat", h.id)), &crate::look::one_line(&h.message), &h.words(), &crate::workbench_schedule::due_in(h.next_at), false);
                let what = if h.once { "timer" } else { "heartbeat" };
                resp.context_menu(|ui| {
                    if ui.button(format!("Stop this {what}")).clicked() {
                        act.stop_beat = Some(h.id);
                        ui.close();
                    }
                });
                resp.on_hover_text(format!("{}\n\nA {what} the agent set. Right-click to stop it", h.message));
            }
        }

        if !info.meters.is_empty() {
            section(ui, t, "Meters", boxed);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                meter_rows(ui, t, &info.meters, act);
            });
        }
    }

    /// What the next request of `key` sends, worked out again a moment after
    /// the conversation changed; what was known meanwhile, None at first.
    fn info_report(&mut self, ctx: &egui::Context, key: &str) -> Option<Arc<Report>> {
        const AGAIN: Duration = Duration::from_secs(2);
        let conv = self.sessions.get(key)?.conv.clone();
        let p = &mut self.bench.info;
        if p.of != key {
            (p.of, p.report, p.making, p.made) = (key.to_string(), Default::default(), Default::default(), None);
        }
        let known = p.report.lock().unwrap().clone();
        let rev = conv.lock().unwrap().rev();
        if known.as_ref().is_none_or(|r| r.rev != rev) && !p.making.load(Ordering::Acquire) {
            if p.made.is_none_or(|at| at.elapsed() >= AGAIN) {
                p.made = Some(Instant::now());
                p.making.store(true, Ordering::Release);
                let (to, making, ctx) = (p.report.clone(), p.making.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let report = {
                        let c = conv.lock().unwrap();
                        Report::of(&c, c.rev())
                    };
                    *to.lock().unwrap() = Some(Arc::new(report));
                    making.store(false, Ordering::Release);
                    ctx.request_repaint();
                });
            } else {
                ctx.request_repaint_after(AGAIN);
            }
        }
        known
    }

    fn info_prompt(&mut self, ui: &mut Ui, t: &Theme, key: &str, info: &SessionInfo) {
        let Some(report) = self.info_report(ui.ctx(), key) else { return note_soon(ui, t) };
        head(ui, t, "System prompt");
        if let Some(name) = &info.prompt_name {
            fact(ui, t, "Preset", name);
        }
        if report.system.is_empty() {
            return note(ui, t, "It is sent with the first message. Until then there is nothing to show, and some providers use a prompt of their own that Oak doesn't see.");
        }
        let total: u64 = report.system.iter().map(|s| size(&s.1)).sum();
        fact(ui, t, "As it was sent", &format!("{} tokens", tokens(total)));
        ui.add_space(6.0);
        // (One part is no list to open: it shows as it is.)
        if let [(_, text)] = &report.system[..] {
            verbatim(ui, t, text);
        }
        for (i, (name, text)) in report.system.iter().enumerate().filter(|_| report.system.len() > 1) {
            let name = if name.is_empty() { "Opening" } else { name };
            if opens(ui, t, Id::unique(("info-prompt", key, i)), None, name, &tokens(size(text))) {
                verbatim(ui, t, text);
            }
        }
        ui.add_space(10.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        if wb::link(ui, t, r.right_center(), "Copy the prompt") {
            ui.ctx().copy_text(report.system.iter().map(|s| s.1.as_str()).collect());
        }
        if !report.tools.is_empty() {
            head(ui, t, "Tools it was told about");
            for (i, (name, text)) in report.tools.iter().enumerate() {
                if opens(ui, t, Id::unique(("info-tool", key, i)), None, name, &tokens(size(text))) {
                    verbatim(ui, t, text);
                }
            }
        }
    }

    /// Which tools the conversation may use, by group.
    fn info_tools(&mut self, ui: &mut Ui, t: &Theme, info: &SessionInfo, act: &mut BoxActions) {
        let Some(mode) = &info.tool_mode else {
            ui.add_space(12.0);
            return note(ui, t, "This conversation's tools are its provider's own.");
        };
        ui.add_space(12.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        home::search_field_as(ui, t, r, &mut self.bench.info.tools_filter, "bench-info-tools", "Search tools");
        ui.add_space(8.0);
        let query = self.bench.info.tools_filter.trim().to_lowercase();
        let catalog = crate::agent_options::tool_groups(mode);
        let kits: Vec<String> = catalog.get("MCP kits").into_iter().flatten().map(|k| k.0.clone()).collect();
        let mut policy = info.tool_policy.clone();
        let mut changed = false;
        let mut any = false;
        for (group, entries) in &catalog {
            let named = group.to_lowercase().contains(&query);
            let shown: Vec<_> = entries.iter().filter(|(k, l)| named || k.to_lowercase().contains(&query) || l.to_lowercase().contains(&query)).collect();
            if shown.is_empty() {
                continue;
            }
            any = true;
            // (A kit that is off takes its tools with it.)
            let kit = kits.contains(group);
            let kit_on = !kit || policy.allows(group);
            let on = if kit_on { entries.iter().filter(|(k, _)| policy.allows(k)).count() } else { 0 };
            let id = Id::unique(("info-tools", group));
            let open = !query.is_empty() || crate::widgets::is_open(ui, id, false);
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), 4.0, wb::hover());
            }
            chevron(ui.painter(), egui::pos2(r.left() + 5.0, r.center().y), open, t.ink3);
            let c = Rect::from_center_size(egui::pos2(r.right() - 8.0, r.center().y), vec2(24.0, 24.0));
            let count = wb::text_right(ui, egui::pos2(c.left() - 4.0, r.center().y), &format!("{on} of {}", entries.len()), 12.5, t.ink3);
            wb::text(ui, egui::pos2(r.left() + 18.0, r.center().y), group, 13.5, count.left() - r.left() - 28.0, t.ink);
            crate::widgets::check(ui, t, c.center(), on, entries.len(), true);
            if ui.interact(c, id.with("all"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if on > 0 { "Turn all of them off" } else { "Turn them on" }).clicked() {
                if kit {
                    policy.set(group, on == 0);
                }
                if !kit || on == 0 {
                    entries.iter().for_each(|(k, _)| policy.set(k, on == 0));
                }
                changed = true;
            } else if resp.clicked() {
                crate::widgets::set_open(ui, id, !open);
            }
            if !open {
                continue;
            }
            for (k, label) in shown {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), if kit_on { Sense::click() } else { Sense::hover() });
                if resp.hovered() && kit_on {
                    ui.painter().rect_filled(r.expand2(vec2(6.0, 0.0)), 4.0, wb::hover());
                }
                let on = policy.allows(k) && kit_on;
                crate::widgets::check(ui, t, egui::pos2(r.right() - 8.0, r.center().y), on as usize, 1, kit_on);
                wb::text(ui, egui::pos2(r.left() + 18.0, r.center().y), label, 13.0, r.width() - 50.0, if on { t.ink2 } else { t.ink4 });
                if resp.clicked() {
                    policy.set(k, !on);
                    changed = true;
                }
            }
        }
        if !any {
            note(ui, t, "No tools found");
        }
        ui.add_space(12.0);
        note(ui, t, "A check means this conversation may use it. What its model and kits need still applies.");
        if changed {
            act.tool_policy = Some(policy);
        }
    }

    fn info_context(&mut self, ui: &mut Ui, t: &Theme, key: &str) {
        let Some(report) = self.info_report(ui.ctx(), key) else { return note_soon(ui, t) };
        let Some(s) = self.sessions.get(key) else { return };
        let (counted, trigger, off, summary) = {
            let c = s.conv.lock().unwrap();
            let summary = c.rolling.active().map(|s| s.text.clone());
            (c.rolling.context, crate::rolling::config_of(&c).trigger, c.rolling.off, summary)
        };
        let sizes = report.sizes();
        let total: u64 = sizes.iter().map(|p| p.1).sum();
        head(ui, t, "What the next message sends");
        ui.add_space(4.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
        let mut x = bar.left();
        for (part, n) in &sizes {
            let w = bar.width() * *n as f32 / total.max(1) as f32;
            ui.painter().rect_filled(Rect::from_x_y_ranges(x..=x + (w - 1.0).max(1.0), bar.y_range()), 0.0, part.look().1);
            x += w;
        }
        ui.add_space(8.0);
        for (part, n) in &sizes {
            let (name, color) = part.look();
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            ui.painter().rect_filled(Rect::from_center_size(egui::pos2(r.left() + 4.0, r.center().y), vec2(8.0, 8.0)), 1.0, color);
            let right = wb::text_right(ui, r.right_center(), &format!("{}%", (n * 100 + total / 2) / total.max(1)), 12.5, t.ink4);
            let n = wb::text_right(ui, egui::pos2(right.right() - 40.0, r.center().y), &tokens(*n), 13.5, t.ink);
            wb::text(ui, egui::pos2(r.left() + 17.0, r.center().y), name, 13.5, n.left() - r.left() - 27.0, t.ink2);
        }
        ui.add_space(6.0);
        fact(ui, t, "About", &format!("{} tokens", tokens(total)));
        if counted > 0 {
            fact(ui, t, "The provider counted", &tokens(counted)).on_hover_text("How large the last request was, by the provider's own count");
        }
        if !off {
            fact(ui, t, "Summarized from", &tokens(trigger)).on_hover_text("Click the context under the message box to change this");
        }
        if let Some(s) = summary {
            head(ui, t, "Summary of what came before");
            if opens(ui, t, Id::unique(("info-summary", key)), None, "What the model has in its place", &tokens(size(&s))) {
                verbatim(ui, t, &s);
            }
        }
        if !tools::LEAN {
            let notes = s.conv.lock().unwrap().notes.clone();
            if !notes.is_empty() {
                head(ui, t, "The agent's notes");
                notes_list(ui, t, &notes, true, 400.0);
            }
        }
    }

    /// Every block the next request sends, the newest first.
    fn info_trace(&mut self, ui: &mut Ui, t: &Theme, key: &str) {
        ui.add_space(12.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        home::search_field_as(ui, t, r, &mut self.bench.info.trace_filter, "bench-info-trace", "Search what the model sees");
        ui.add_space(8.0);
        let Some(report) = self.info_report(ui.ctx(), key) else { return note_soon(ui, t) };
        let query = self.bench.info.trace_filter.trim().to_lowercase();
        let mut any = false;
        for (i, e) in report.entries.iter().enumerate().rev() {
            let (name, color) = e.part.look();
            if !query.is_empty() && !name.to_lowercase().contains(&query) && !e.text.to_lowercase().contains(&query) {
                continue;
            }
            any = true;
            if opens(ui, t, Id::unique(("info-trace", key, i)), Some(color), &e.head, &tokens(e.tokens)) {
                note(ui, t, name);
                verbatim(ui, t, &e.text);
            }
        }
        if !any {
            note(ui, t, if query.is_empty() { "Nothing was sent yet" } else { "Nothing found" });
        } else if query.is_empty() {
            ui.add_space(10.0);
            note(ui, t, "Newest first, exactly as the next request sends it: old tool output that was cleared, and what a summary took the place of, is not here.");
        }
    }

    fn info_tasks(&mut self, ui: &mut Ui, t: &Theme, key: &str, height: f32) {
        ui.add_space(12.0);
        let Some(tasks) = self.sessions.get(key).map(|s| s.tasks.clone()) else { return };
        let sum = tasks.summary();
        if sum.total == 0 {
            return note(ui, t, "No background tasks. Commands the agent leaves running show here, with their output.");
        }
        if sum.running > 0 {
            // Running times and output keep moving.
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        fact(ui, t, "Background tasks", &if sum.running > 0 { format!("{} running of {}", sum.running, sum.total) } else { format!("{}, none running", sum.total) });
        ui.add_space(4.0);
        tasks_list(ui, t, key, &tasks, &tasks.infos(), (height - 80.0).max(120.0));
    }
}

fn note_soon(ui: &mut Ui, t: &Theme) {
    ui.add_space(12.0);
    note(ui, t, "Reading the conversation…");
}

fn verbatim(ui: &mut Ui, t: &Theme, text: &str) {
    ui.add_space(4.0);
    crate::transcript::verbatim_block(ui, t, text);
    ui.add_space(8.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn max_card_keeps_transcript_and_composer_centered() {
        for width in [crate::geometry::MIN[0], 980.0, 988.0, 1200.0, 1440.0, 1920.0] {
            let view = Rect::from_min_size(egui::pos2(7.0, 80.0), vec2(width, 530.0));
            let (card, beside) = max_card_room(view, false);
            assert!(!max_card_room(view, true).1);
            assert!(view.contains_rect(card) && card.right() == view.right());
            assert_eq!(beside, width >= 988.0);
            look::with_max_chat(beside.then_some(card.left()), || {
                let composer = look::chat_column(view.x_range());
                let frame = chat_view::Frame::new(view);
                assert_eq!(frame.col, composer);
                assert_eq!(frame.col.center(), view.center().x);
                assert!(frame.col.span() >= look::MIN_CHAT_W);
                assert_eq!(frame.track.left(), view.left() + 2.0);
                assert!(frame.track.right() < composer.min);
                if let Some(map) = frame.map {
                    assert!(map.left() > frame.track.right() && map.right() < composer.min);
                }
                if beside {
                    assert!(frame.col.max <= card.left());
                }
                if width >= 1440.0 {
                    assert_eq!(frame.col.span(), look::TRANSCRIPT_W);
                }
            });
            assert!(!look::left_chat_scrollbar());
        }
    }

    #[test]
    fn a_prompt_is_cut_at_its_headings() {
        let s = "You are Oak.\n\n# Tools\nUse them.\n```\n# not a heading\n```\n## Edits\nSmall.\n<env>\n# inside\nfolder: x\n</env>\n";
        let got = parts(s);
        assert_eq!(got.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["", "Tools", "Edits", "env"]);
        assert_eq!(got.iter().map(|p| p.1.as_str()).collect::<String>(), s, "nothing is lost");
    }

    /// The report is what the next request sends: its parts, whose each is,
    /// and a tool's output and input in full.
    #[test]
    fn a_report_says_what_is_sent() {
        let messages = vec![
            json!({"role": "user", "content": [{"type": "text", "text": "Why is it empty?"}]}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "Looking."}, {"type": "tool_call", "id": "c1", "name": "READ", "input": {"path": "a.rs"}, "_oak_at": 5}]}),
            json!({"role": "user", "content": [{"type": "tool_result", "call_id": "c1", "content": "fn a() {}"}]}),
        ];
        let mut c = Conversation { messages: messages.into(), ..Default::default() };
        c.prefix.pin = Some(crate::prefix::Pin { system: "Hello\n# Rules\nBe brief.".into(), tools: vec![json!({"name": "READ", "input_schema": {}})], ..Default::default() });
        let r = Report::of(&c, 7);
        let got: Vec<_> = r.entries.iter().map(|e| (e.part, e.head.as_str())).collect();
        assert!(got.contains(&(Part::You, "Why is it empty?")) && got.contains(&(Part::Reply, "Looking.")) && got.contains(&(Part::Results, "fn a() {}")), "{got:?}");
        let call = r.entries.iter().find(|e| e.part == Part::Calls).unwrap();
        assert!(call.head.starts_with("READ  a.rs"), "{}", call.head);
        assert_eq!(call.text, "READ\n{\n  \"path\": \"a.rs\"\n}");
        assert_eq!((r.system.len(), r.tools[0].0.as_str()), (2, "READ"));
        assert!(r.sizes().iter().all(|p| p.1 > 0) && r.sizes()[0].0 == Part::System);
        assert!(Part::ALL.iter().enumerate().all(|(i, p)| p.0 as usize == i));
    }
}
