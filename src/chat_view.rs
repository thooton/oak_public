//! A transcript in its tab: a list (`vlist`) in the panel, its scroll bar at
//! the edge and the minimap beside it (when there is room), and the bar
//! to jump back to the end when far up. A conversation's (`chat_view`), and a
//! cloud session's or an Oak agent's (`read_only_view`), are drawn the same
//! way.

use super::*;
use std::ops::Range;

/// Where a transcript's parts go in `view`.
pub(crate) struct Frame {
    pub view: Rect,
    /// The scroll bar's track.
    pub track: Rect,
    /// The column, lined up with the message box, clear of the minimap.
    pub col: Rangef,
    /// The minimap, when there is room for it.
    pub map: Option<Rect>,
    left: bool,
}

/// What a plugin drawing over a transcript (`chat_scene`) is told of it
/// (`app_chat_scene` has the fields), in points on the page.
#[derive(Clone, serde::Serialize)]
pub(crate) struct Scene {
    pub conversation: String,
    pub view: [f32; 4],
    pub solids: Vec<[f32; 4]>,
    pub text_size: f32,
    pub units: Vec<(usize, f32)>,
    pub rows: Vec<(usize, [f32; 4])>,
}

thread_local! {
    static SCENE: std::cell::RefCell<Option<Scene>> = const { std::cell::RefCell::new(None) };
}

fn corners(r: Rect) -> [f32; 4] {
    [r.left(), r.top(), r.right(), r.bottom()]
}

impl Scene {
    /// Conversation `id`'s, as `list` showed it this frame, with the boxes
    /// over it.
    pub fn of(ctx: &egui::Context, id: &str, list: &vlist::List, solids: &[Rect]) -> Scene {
        let view = list.scene_view;
        let (units, rows) = list.scene(ctx, view);
        let text_size = ctx.global_style().text_styles.get(&egui::TextStyle::Body).map_or(14.0, |f| f.size);
        Scene {
            conversation: id.to_string(),
            view: corners(view),
            solids: solids.iter().map(|r| corners(*r)).collect(),
            text_size,
            units,
            rows: rows.into_iter().map(|(i, r)| (i, corners(r))).collect(),
        }
    }

    /// Runs `f` with this the scene `scene_now` gives.
    pub fn during<R>(self, f: impl FnOnce() -> R) -> R {
        SCENE.set(Some(self));
        let r = f();
        SCENE.set(None);
        r
    }
}

/// The transcript a plugin's `chat_scene` is drawing over, while it is.
pub(crate) fn scene_now() -> Option<Scene> {
    SCENE.with_borrow(|s| s.clone())
}

impl Frame {
    pub fn new(view: Rect) -> Frame {
        let left = look::left_chat_scrollbar();
        let x = if left { view.left() + 2.0 } else { view.right() - vlist::BAR_W_HOVER - 2.0 };
        let track = Rect::from_x_y_ranges(x..=x + vlist::BAR_W_HOVER, view.top() + 2.0..=view.bottom() - 2.0);
        let mut col = chat_column(view.x_range());
        if left {
            let x = track.right() + 6.0;
            let map = (view.width() >= 640.0 && x + vlist::MINIMAP_W + 4.0 <= col.min)
                .then(|| Rect::from_x_y_ranges(x..=x + vlist::MINIMAP_W, view.y_range()));
            return Frame { view, track, col, map, left };
        }
        let map_on = view.width() >= 640.0;
        let limit = track.left() - if map_on && !crate::workbench::on() { vlist::MINIMAP_W + 16.0 } else { 4.0 };
        if col.max > limit {
            col = Rangef::new(col.min.min((limit - 100.0).max(view.left())), limit);
        }
        let map = map_on.then(|| Rect::from_min_max(egui::pos2(track.left() - 6.0 - vlist::MINIMAP_W, view.top()), egui::pos2(track.left() - 6.0, view.bottom())));
        Frame { view, track, col, map, left }
    }

    /// Shows the list (already `sync`ed): its `units` of `items`, then `tail`
    /// at the end, with the scroll bar, the minimap (`cut` marks where the
    /// summary open covers it) and the jump bar. `cleared`: the unit before
    /// which old tool output is cleared, marked in the transcript only.
    /// `tail` is told the empty room above it (under what the last unit
    /// shows) and gives the room to leave under it.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &self,
        ui: &mut Ui,
        t: &Theme,
        list: &mut vlist::List,
        items: &[Item],
        units: &[Range<usize>],
        results: &transcript::Results,
        revert: Option<&[Value]>,
        mut tail: impl FnMut(&mut Ui, f32) -> f32,
        cut: impl FnOnce(&Ui) -> Option<usize>,
        cleared: Option<usize>,
    ) {
        let Frame { view, track, col, map, left } = *self;
        list.input(ui, t, view);
        list.bar_input(ui, track);
        if let Some(map) = map {
            list.map_input(ui, map, col.span());
        }
        let cut = cut(ui);
        // Where the line marking the summarized part ends: at the minimap
        // (its cut line goes on from there), else at the scroll bar.
        let mark_end = if left { col.max } else { map.map_or(track.left(), |m| m.left()) - 4.0 };
        // The empty room under what the last unit shows, for the tail: the
        // list's spacing and what the unit leaves empty at its end
        // (`transcript::shown_end`), a message's bar too (it shows only on
        // hover). This frame's, as the last unit is laid out just before
        // the tail; else the last frame's.
        let room_id = Id::unique(("oak-tail-room", list as *const vlist::List as usize));
        let mut room = ui.data(|d| d.get_temp::<f32>(room_id)).unwrap_or(TAIL_PAD);
        let last = units.len().checked_sub(1);
        let mut render = |ui: &mut Ui, i: usize| {
            if i == 0 {
                ui.add_space(TAIL_PAD);
            }
            crate::find::begin_unit(i);
            let top = ui.cursor().top();
            match units.get(i) {
                Some(u) => {
                    let is_last = last == Some(i);
                    if is_last {
                        transcript::take_shown_end();
                    }
                    transcript_unit(ui, t, items, u.clone(), results, revert);
                    if is_last {
                        let end = ui.min_rect().bottom();
                        let shown = match transcript::take_shown_end() {
                            Some((shown, to)) if to > end - 0.5 => shown,
                            _ => end,
                        };
                        room = end + ui.spacing().item_spacing.y - shown;
                    }
                }
                None => {
                    let pad = tail(ui, if last.is_some() { room } else { TAIL_PAD });
                    ui.add_space(pad);
                }
            }
            if cut == Some(i) && i > 0 {
                mark_line(ui, t.accent, "above context is summarized", top, col, mark_end);
            } else if cleared == Some(i) && i > 0 {
                mark_line(ui, CLEARED_BLUE, "above tool output is cleared", top, col, mark_end);
            }
        };
        list.show(ui, view, col, &mut render);
        ui.data_mut(|d| d.insert_temp(room_id, room));
        let scene_x = if left {
            Rangef::new(map.map_or(track.right(), |m| m.right()), view.right())
        } else {
            Rangef::new(view.left(), map.map_or(track.left(), |m| m.left()))
        };
        list.scene_view = Rect::from_x_y_ranges(scene_x, view.y_range());
        list.bar_paint(ui, t, track, left);
        if let Some(map) = map {
            // (Workbench: it shows while the pointer is over it or the bar.)
            let near = map.union(track).expand(6.0);
            let shown = if crate::workbench::is(t) {
                ui.ctx().animate_bool_with_time(room_id.with("map"), ui.rect_contains_pointer(near), 0.15)
            } else {
                1.0
            };
            if shown > 0.0 {
                ui.scope(|ui| {
                    ui.multiply_opacity(shown);
                    list.map_paint(ui, t, map, col.span(), cut);
                });
            }
        }
        if list.far_from_end() && jump_bar(ui, t, Rect::from_x_y_ranges(col, view.bottom() - 40.0..=view.bottom() - 10.0)) {
            list.jump_to_end();
        }
    }
}

/// The room under the transcript's end, above the message box.
const TAIL_PAD: f32 = 20.0;

/// A transcript nothing can be reverted from (a cloud session's, an Oak
/// agent's), with `tail` at its end (its state hashed in `tail_sig`).
pub(crate) fn read_only_view(ui: &mut Ui, t: &Theme, conv: &store::Conversation, live: &Live, list: &mut vlist::List, tail_sig: u64, mut tail: impl FnMut(&mut Ui)) {
    let frame = Frame::new(ui.max_rect());
    let (mut items, msgs, results) = items_at(conv, live);
    for x in &mut items {
        if let Item::UserText(_, r, ..) | Item::Image(_, r) | Item::File(_, r) = x {
            *r = None;
        }
    }
    let units = units(&items);
    let mut sigs: Vec<u64> = units.iter().map(|u| unit_sig(&items[u.clone()], &results)).collect();
    sigs.push(tail_sig);
    rebase(list, &units, &msgs);
    list.sync(&sigs, frame.col.span());
    crate::transcript::for_conversation(&conv.id, || frame.show(ui, t, list, &items, &units, &results, None, |ui, _| {
        tail(ui);
        TAIL_PAD
    }, |_| None, None));
}

/// What the session's subagents are doing, for the transcript's tail
/// (`transcript_status`): any still pausing, and for a swarm's
/// coordinator its members, a row each (`App::swarm_running`).
#[derive(Clone, Default)]
pub(crate) struct Group {
    pub(crate) agents_pausing: bool,
    pub(crate) running: Vec<transcript::MemberRow>,
}

/// A conversation's transcript. Returns what was done to the queue.
pub(crate) fn chat_view(ui: &mut Ui, t: &Theme, id: &str, s: &Session, list: &mut vlist::List, editing: &mut Option<Editing>, group: Group) -> Option<QueueAction> {
    let Group { agents_pausing, running } = group;
    let frame = Frame::new(ui.max_rect());
    let jump = ui.data_mut(|d| d.remove_temp::<usize>(Id::unique(JUMP_REQUEST)));
    read_back(&s.conv, list, jump);
    let conv = s.conv.lock().unwrap();
    let mut live = s.live.lock().unwrap();
    live.drawn = ui.ctx().cumulative_pass_nr();
    live.drawn_viewport = Some(ui.ctx().viewport_id());
    // (Out while the items borrow the rest; back before the lock goes.)
    let mut ask = live.ask.take();
    let mut action = None;
    // The conversation's items, kept from an earlier frame while it is
    // unchanged (`Built`), unless calls ran while their reply still
    // streams in: their results are the reply's.
    let mut built = None;
    let mut fresh = None;
    // The first message the view shows.
    let shown_from;
    {
        let (items, msgs, results, mut units, mut sigs, split) = if let Some(early) = &live.early {
            let (items, msgs, mut results) = items_at(&conv, &live);
            crate::transcript::add_results(&mut results, early);
            let split = transcript::cleared_split(&conv, &items, &msgs, &results);
            let units = transcript::units_split(&items, split);
            let sigs: Vec<u64> = units.iter().map(|u| unit_sig(&items[u.clone()], &results)).collect();
            let (items, msgs, results) = fresh.insert((items, msgs, results));
            (&items[..], &msgs[..], &*results, units, sigs, split)
        } else {
            built.insert(Built::take(id, &conv)).frame(&conv, &live)
        };
        let folds = transcript::folds(ui.ctx(), id, items, conv.messages.len(), live.busy);
        transcript::fold_units(&folds, items, results, &mut units, &mut sigs);
        let mut tail = tail_sig(&conv, &live, editing) ^ agents_pausing as u64 ^ transcript::MemberRow::sig(&running);
        if let Some(a) = &ask {
            // (Another ASK can replace them, as many questions or not.)
            tail ^= a.questions.iter().fold(a.background as u64 + 1, |h, q| h.wrapping_mul(31).wrapping_add(q.text.len() as u64 + q.options.len() as u64));
        }
        if crate::approval::waiting(id) {
            tail ^= 0x9e37_79b9;
        }
        // Find (Ctrl+F): in the messages, as shown.
        let texts = |u: usize| {
            items[units[u].clone()]
                .iter()
                .filter_map(|x| match x {
                    Item::UserText(s, ..) => Some(crate::find::Text::Plain(s)),
                    Item::Text(s, _, _, _, None, _) => Some(crate::find::Text::Markdown(s)),
                    Item::Text(s, _, _, _, Some(r), _) => Some(crate::find::Text::Markdown(transcript::shown_text(s, r))),
                    _ => None,
                })
                .collect()
        };
        rebase(list, &units, msgs);
        let find = crate::find::begin(ui, id, &sigs, texts, list.first_shown());
        sigs.push(tail);
        list.sync(&sigs, frame.col.span());
        // The unit a message starts (the first one at or after it).
        let unit_of = |msg: usize| units.iter().position(|u| msgs[u.start] >= msg).unwrap_or(units.len());
        if let Some(msg) = jump {
            list.jump_to(unit_of(msg), frame.view.height());
        }
        shown_from = units.get(list.first_shown()).map_or(usize::MAX, |u| msgs[u.start]);
        // The end: what OAK is doing, then its questions and the queue.
        let tail = |ui: &mut Ui, room: f32| {
            let status = transcript_status(ui, t, &conv, &live, agents_pausing, &running, room);
            if let Some(a) = ask.as_mut()
                && ask_view(ui, t, a)
            {
                a.sent = true;
            }
            crate::approval::view(ui, t, id);
            action = queue_view(ui, t, id, &live.queued, editing);
            // The status line last: as much room under it as above it.
            match status {
                Some(s) if ui.min_rect().bottom() <= s.bottom + 0.5 => s.pad,
                _ => TAIL_PAD,
            }
        };
        // The summarized part, always marked: the newest summary's cut,
        // regardless of the banner's open state.
        let cut = |_: &Ui| items.iter().rev().find_map(|i| if let Item::Summary { cut, .. } = i { Some(unit_of(*cut)) } else { None });
        // Where old tool output stops being cleared (by a summary or at a
        // cold moment), when any above is: a unit starts there, even
        // within a run of tool calls (`cleared_split`).
        let cleared = marker_unit(&units, items.len(), split);
        // File links in replies are relative to the working folder (a chat
        // has none).
        crate::markdown::set_link_base(ui.ctx(), (!conv.chat).then_some(conv.folder.as_path()));
        transcript::with_folds(folds, || transcript::for_conversation(id, || frame.show(ui, t, list, items, &units, results, Some(&conv.messages), tail, cut, cleared)));
        crate::markdown::set_link_base(ui.ctx(), None);
        let right = frame.map.map_or(frame.track.left(), |m| m.left()) - 4.0;
        crate::find::end(ui, t, id, find, list, frame.view, right);
    }
    drop(fresh);
    if let Some(b) = built {
        b.put_back(id, ui.ctx().cumulative_pass_nr());
    }
    // Answers to questions asked during a goal go to the model as a
    // message, once the locks are let go.
    let answered = ask.take_if(|a| a.background && (a.sent || a.skipped));
    live.ask = ask;
    live.shown = Some((std::time::Instant::now(), shown_from));
    drop(live);
    drop(conv);
    if let Some(a) = answered {
        s.answer_questions(a);
    }
    action
}

/// How near the top (in view heights) earlier messages are read.
const READ_BACK_SCREENS: f32 = 2.0;

/// Reads earlier messages of the transcript in `conv` when the view is
/// near the top of what is held, or a jump goes to a message before it.
/// (`rebase` keeps the view's place.)
fn read_back(conv: &store::Shared, list: &vlist::List, jump: Option<usize>) {
    let near = list.near_top(READ_BACK_SCREENS);
    let (base, loaded) = {
        let c = conv.lock().unwrap();
        (c.messages.base(), c.messages.loaded())
    };
    if base == 0 || !loaded {
        return;
    }
    match jump {
        Some(msg) if msg < base => conv.lock().unwrap().messages.load_from(msg.saturating_sub(store::WINDOW_MIN)),
        _ if near => {
            conv.lock().unwrap().messages.load_earlier();
        }
        _ => {}
    }
}

/// Tells `list` where its units start (messages came or went at the start).
fn rebase(list: &mut vlist::List, units: &[Range<usize>], msgs: &[usize]) {
    let firsts: Vec<usize> = units.iter().map(|u| msgs.get(u.start).copied().unwrap_or(usize::MAX)).collect();
    list.rebase(&firsts);
}

/// The unit the line marking cleared tool output goes over: the one that
/// starts at `split` (`transcript::cleared_split`), or the transcript's end
/// after the `len` items when all their old output is cleared.
fn marker_unit(units: &[Range<usize>], len: usize, split: Option<usize>) -> Option<usize> {
    let s = split?;
    if s >= len { Some(units.len()) } else { units.iter().position(|u| u.start == s) }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread worked out a conversation's items
    /// (`Built::new`): the frame benchmark and tests see whether they were kept.
    pub(crate) static BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many conversations' items `Built` keeps.
const BUILT_KEPT: usize = 8;

thread_local! {
    static BUILT: std::cell::RefCell<HashMap<String, Built>> = Default::default();
}

/// A conversation's items (`conv_items`) as worked out from one revision of
/// it (`store::Shared`), kept for its next frames: a long transcript is
/// walked when it changes rather than every frame (in a 3000-turn one that
/// was most of the frame). What changes without the conversation changing
/// is worked out again each frame: the reply streaming in and the turn end
/// before it, rewrites under way and commands running (`volatile`).
struct Built {
    rev: u64,
    /// In the Workbench look, whose units are others (`transcript::steps_end`).
    bench: bool,
    /// The pass it was last drawn in: the one drawn longest ago goes first.
    used: u64,
    /// Borrowed from the conversation, as it was at `rev` and still is
    /// while its revision is `rev`. Between frames they are only the
    /// conversation's (`len` of them); during one, the reply streaming in
    /// follows.
    items: Vec<Item<'static>>,
    msgs: Vec<usize>,
    results: transcript::Results<'static>,
    len: usize,
    /// Where the units worked out each frame start: at the unit of the last
    /// item that isn't a mark (or the start of its work group), as whether
    /// it ends a turn depends on what follows it.
    tail: usize,
    /// The units before `tail`, and their signatures.
    units: Vec<Range<usize>>,
    sigs: Vec<u64>,
    /// Of those units, the ones that show what isn't in the conversation: a
    /// rewrite (Unslop), or a command with no result yet whose output grows.
    volatile: Vec<usize>,
    /// The item where old tool output stops being cleared, which starts a
    /// unit (`transcript::cleared_split`).
    split: Option<usize>,
}

impl Built {
    /// The items kept for `conv` when it hasn't changed since, else new ones.
    fn take(id: &str, conv: &store::SharedGuard) -> Built {
        let rev = conv.rev();
        BUILT.with(|m| m.borrow_mut().remove(id)).filter(|b| b.rev == rev && b.bench == crate::workbench::on()).unwrap_or_else(|| Built::new(conv, rev))
    }

    fn new(conv: &Conversation, rev: u64) -> Built {
        #[cfg(test)]
        BUILDS.set(BUILDS.get() + 1);
        let (mut items, msgs, results) = transcript::conv_items(conv);
        transcript::mark_turn_ends(&mut items, 0, false);
        let len = items.len();
        let split = transcript::cleared_split(conv, &items, &msgs, &results);
        let all = transcript::units_split(&items, split);
        let last = items.iter().rposition(|x| !matches!(x, Item::Mark(_)));
        let kept = last.and_then(|l| {
            let first = transcript::step_run_start(&items, l);
            all.iter().position(|u| u.contains(&first))
        }).unwrap_or(0);
        let tail = all.get(kept).map_or(len, |u| u.start);
        let units = all[..kept].to_vec();
        let sigs = units.iter().map(|u| unit_sig(&items[u.clone()], &results)).collect();
        let volatile = (0..units.len()).filter(|&u| items[units[u].clone()].iter().any(|x| transcript::volatile(x, &results))).collect();
        // SAFETY: only the lifetime changes. The items are used again only
        // while the conversation's revision is still `rev` (`take`), when it
        // is unchanged (nothing can change it without a new revision) and in
        // the same place (in the `Arc` its revision belongs to), so they are
        // as good as borrowed from it then (`frame`).
        let (items, results) = unsafe { (std::mem::transmute::<Vec<Item<'_>>, Vec<Item<'static>>>(items), std::mem::transmute::<transcript::Results<'_>, transcript::Results<'static>>(results)) };
        Built { rev, bench: crate::workbench::on(), used: 0, items, msgs, results, len, tail, units, sigs, volatile, split }
    }

    /// This frame's items (with `live`'s reply streaming in), each one's
    /// message, the tool results, the units and their signatures, and the
    /// item where old tool output stops being cleared.
    #[allow(clippy::type_complexity)]
    fn frame<'f>(&'f mut self, conv: &'f store::SharedGuard, live: &'f Live) -> (&'f [Item<'f>], &'f [usize], &'f transcript::Results<'f>, Vec<Range<usize>>, Vec<u64>, Option<usize>) {
        // The conversation the items were worked out from, unchanged.
        assert_eq!(conv.rev(), self.rev);
        let conv: &'f Conversation = conv;
        // SAFETY: `conv` is the conversation at `self.rev`, so the items
        // and results borrow it as it is (see `new`). The reply's items,
        // borrowed from `live`, are taken out (`put_back`, or the next
        // `frame`) before anything reads them again, and only dropped
        // otherwise.
        let items = unsafe { std::mem::transmute::<&mut Vec<Item<'static>>, &'f mut Vec<Item<'f>>>(&mut self.items) };
        let results = unsafe { std::mem::transmute::<&transcript::Results<'static>, &'f transcript::Results<'f>>(&self.results) };
        items.truncate(self.len);
        self.msgs.truncate(self.len);
        // Rewrites as they stand now: in the units that have them, and in
        // those worked out each frame (the latest reply's, where they are).
        for &u in &self.volatile {
            for x in &mut items[self.units[u].clone()] {
                transcript::refresh(x, conv);
            }
        }
        for x in &mut items[self.tail..] {
            transcript::refresh(x, conv);
        }
        transcript::push_live(items, &mut self.msgs, conv, live);
        transcript::mark_turn_ends(items, self.tail, live.busy);
        let mut units = Vec::with_capacity(self.units.len() + 8);
        units.extend_from_slice(&self.units);
        let split = self.split.and_then(|s| s.checked_sub(self.tail));
        units.extend(transcript::units_split(&items[self.tail..], split).into_iter().map(|u| u.start + self.tail..u.end + self.tail));
        let mut sigs = Vec::with_capacity(units.len() + 1);
        sigs.extend_from_slice(&self.sigs);
        for &u in &self.volatile {
            sigs[u] = unit_sig(&items[units[u].clone()], results);
        }
        sigs.extend(units[self.units.len()..].iter().map(|u| unit_sig(&items[u.clone()], results)));
        (items, &self.msgs, results, units, sigs, self.split)
    }

    /// Kept for the next frame, drawn in pass `pass`, without the reply.
    fn put_back(mut self, id: &str, pass: u64) {
        self.items.truncate(self.len);
        self.msgs.truncate(self.len);
        self.used = pass;
        BUILT.with(|m| {
            let mut m = m.borrow_mut();
            m.insert(id.to_string(), self);
            if m.len() > BUILT_KEPT
                && let Some(oldest) = m.iter().min_by_key(|(_, b)| b.used).map(|(k, _)| k.clone())
            {
                m.remove(&oldest);
            }
        });
    }
}

/// The line marking where old tool output stops being cleared.
pub(crate) const CLEARED_BLUE: Color32 = Color32::from_rgb(0x6f, 0xa8, 0xe8);

/// A line where a part of the transcript ends (`top`, the top of the first
/// unit after it): where the summarized part ends (in the accent), or the
/// part whose old tool output is cleared (in blue). From the column's right
/// edge to `end`, with what it means over it.
fn mark_line(ui: &Ui, color: Color32, label: &str, top: f32, col: Rangef, end: f32) {
    let y = top - ui.spacing().item_spacing.y / 2.0;
    let font = egui::FontId::proportional(11.0);
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(label.into(), font, color);
    // The words over the line where there is room for them right of the
    // column, else running back over its edge.
    let x0 = col.max + 8.0;
    let text_x = (end - galley.size().x).min(x0);
    let start = text_x.min(x0) - 4.0;
    painter.line_segment([egui::pos2(start, y), egui::pos2(end, y)], Stroke::new(1.0, color));
    painter.circle_filled(egui::pos2(start, y), 2.0, color);
    painter.galley(egui::pos2(text_x, y - 2.0 - galley.size().y), galley, color);
}

/// Far up the transcript: a bar over its bottom that goes back to the end.
fn jump_bar(ui: &mut Ui, t: &Theme, rect: Rect) -> bool {
    let rect = Rect::from_center_size(rect.center(), vec2(rect.width().min(220.0), rect.height()));
    let resp = ui.interact(rect, ui.scope_id().with("transcript-jump-bar"), Sense::click());
    let lit = resp.hovered();
    let p = ui.painter();
    p.rect_filled(rect.translate(vec2(0.0, 2.0)), 4.0, Color32::from_black_alpha(60));
    p.rect_filled(rect, 4.0, if lit { t.panel2 } else { t.panel });
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, if lit { t.accent } else { t.line }), egui::StrokeKind::Inside);
    let color = if lit { t.ink } else { t.ink2 };
    let font = FontId::proportional(12.5);
    let g = p.layout_no_wrap("Jump to the end".into(), font, color);
    let w = g.size().x + 18.0;
    let x = rect.center().x - w / 2.0;
    // An arrow down: a stem and a head.
    let a = egui::pos2(x + 4.0, rect.center().y);
    let s = Stroke::new(1.5, if lit { t.accent } else { color });
    p.line_segment([a + vec2(0.0, -5.0), a + vec2(0.0, 5.0)], s);
    p.line_segment([a + vec2(-3.5, 1.5), a + vec2(0.0, 5.0)], s);
    p.line_segment([a + vec2(3.5, 1.5), a + vec2(0.0, 5.0)], s);
    p.galley(egui::pos2(x + 18.0, rect.center().y - g.size().y / 2.0), g, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Back to the latest").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a frame shows, worked out from scratch (`items_at`).
    fn fresh(conv: &Conversation, live: &Live) -> (Vec<Range<usize>>, Vec<u64>, Vec<usize>, Option<usize>) {
        let (items, msgs, results) = items_at(conv, live);
        let split = transcript::cleared_split(conv, &items, &msgs, &results);
        let units = transcript::units_split(&items, split);
        let sigs = units.iter().map(|u| unit_sig(&items[u.clone()], &results)).collect();
        (units, sigs, msgs, split)
    }

    /// A tool loop: a message, `rounds` calls each with a long output, and
    /// the reply's text.
    fn tool_loop(rounds: usize) -> Conversation {
        let big = "y".repeat(7_000);
        let mut m = vec![serde_json::json!({"role": "user", "content": [{"type": "text", "text": "go"}]})];
        for i in 0..rounds {
            m.push(serde_json::json!({"role": "assistant", "content": [{"type": "reasoning", "text": format!("think {i}")}, {"type": "tool_call", "id": format!("t{i}"), "name": "EXECUTE", "input": {"command": format!("step {i}"), "summary": format!("Round {i}")}}]}));
            m.push(serde_json::json!({"role": "user", "content": [{"type": "tool_result", "call_id": format!("t{i}"), "content": big}]}));
        }
        m.push(serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": "Done."}]}));
        Conversation { messages: m.into(), ..Default::default() }
    }

    /// The marker of cleared tool output goes between the last call whose
    /// output is cleared and the first whose isn't, in the middle of the
    /// run of calls they are in (not after the run, at the reply's text),
    /// wherever the clearing ends: at a call or at its result, by a cold
    /// moment or a summary (one from before a revert shortened the
    /// transcript too), with a reply streaming in or not.
    #[test]
    fn cleared_marker_is_at_the_last_cleared_call() {
        let mut conv = tool_loop(30);
        let n = conv.messages.len();
        let check = |conv: &Conversation, live: &Live, what: &str| {
            let (items, msgs, results) = items_at(conv, live);
            let split = transcript::cleared_split(conv, &items, &msgs, &results);
            let cleared = conv.rolling.cleared_calls(&conv.messages);
            // The calls after the summary's cut (those before it are summarized).
            let base = conv.rolling.base();
            let calls: Vec<(usize, bool)> = items
                .iter()
                .enumerate()
                .filter(|&(i, _)| msgs[i] >= base)
                .filter_map(|(i, x)| if let Item::Tool(b, _) = x { b["id"].as_str().map(|id| (i, cleared.contains(id))) } else { None })
                .collect();
            let Some(split) = split else {
                assert!(calls.iter().all(|c| !c.1), "{what}: no marker, none cleared");
                return;
            };
            assert!(calls.iter().any(|c| c.0 < split && c.1), "{what}: one cleared above");
            assert!(calls.iter().all(|&(i, c)| c == (i < split)), "{what}: cleared above {split} only: {calls:?}");
            let units = transcript::units_split(&items, split.into());
            let at = marker_unit(&units, items.len(), Some(split)).expect("a unit starts at the marker");
            if at == units.len() {
                assert_eq!(calls.iter().filter(|c| !c.1).count(), 0, "{what}: at the end, all cleared");
                return;
            }
            // (Past the transcript's end, it is before the reply streaming in.)
            assert!(at > 0 && (msgs[split] >= conv.messages.len() || matches!(items[units[at - 1].start], Item::Thinking(..) | Item::Tool(..))), "{what}: within the run");
        };
        let live = Live::default();
        let mut streaming = Live::default();
        streaming.busy = true;
        streaming.blocks = vec![serde_json::json!({"type": "reasoning", "text": "more"}), serde_json::json!({"type": "tool_call", "id": "live", "name": "READ", "input": {}})];
        assert!(conv.rolling.clear_cold(&conv.messages));
        check(&conv, &live, "cold moment");
        check(&conv, &streaming, "cold moment, streaming");
        for to in 2..n {
            conv.rolling.cold = rolling::Clearing { base: 0, to, sup: 0 };
            check(&conv, &live, &format!("cold to {to}"));
            check(&conv, &streaming, &format!("cold to {to}, streaming"));
        }
        conv.rolling.cold = rolling::Clearing::default();
        for clear in [6, 7, 30, 31, n + 10] {
            conv.rolling.summary = Some(rolling::Summary { cut: 3, text: "s".into(), made_at: 0, clear });
            check(&conv, &live, &format!("summary clearing to {clear}"));
            check(&conv, &streaming, &format!("summary clearing to {clear}, streaming"));
        }
        // None cleared: no marker.
        conv.rolling.summary = Some(rolling::Summary { cut: 3, text: "s".into(), made_at: 0, clear: 3 });
        assert_eq!(fresh(&conv, &live).3, None);
    }

    /// A saved task notification must not prevent the cached work run from
    /// becoming one completed unit when the next reply starts streaming.
    #[test]
    #[ignore = "sets the global Workbench look"]
    fn task_updates_stay_in_the_cached_work_run() {
        use serde_json::json;
        crate::workbench::set_on(true);
        let text = |s: &str| json!({"type": "text", "text": s});
        let call = |id: &str| json!({"type": "tool_call", "id": id, "name": "READ", "input": {}});
        let note = text("<task-notification>Task finished</task-notification>");
        let messages = vec![
            json!({"role": "user", "content": [text("go"), note]}),
            json!({"role": "assistant", "content": [call("a")]}),
            json!({"role": "user", "content": [note]}),
            json!({"role": "assistant", "content": [call("b")]}),
            json!({"role": "user", "content": [note]}),
        ];
        let shared = store::Shared::new(Conversation { id: "task-updates".into(), messages: messages.into(), ..Default::default() });
        let conv = shared.lock().unwrap();
        let mut built = Built::new(&conv, conv.rev());
        let mut live = Live::default();
        live.busy = true;
        let ctx = egui::Context::default();
        {
            let (items, _, _, _, _, _) = built.frame(&conv, &live);
            let folds = transcript::folds(&ctx, &conv.id, items, conv.messages.len(), live.busy);
            assert_eq!(folds.len(), 1, "one work group despite the updates");
        }
        live.blocks = vec![text("Done.")];
        let (_, _, _, units, sigs, _) = built.frame(&conv, &live);
        let expected = fresh(&conv, &live);
        assert_eq!(units, [0..1, 1..2, 2..6, 6..7], "only updates after work starts join it");
        assert_eq!((units, sigs), (expected.0, expected.1));
        crate::workbench::set_on(false);
    }

    /// The kept items give a frame what working them out again would, with
    /// a reply streaming in or not, busy or not, marks after the last
    /// message, and after the conversation changes.
    #[test]
    fn kept_items_match_fresh_ones() {
        let mut conv: Conversation = serde_json::from_value(crate::frame_bench::long_conversation("kept", 6)).unwrap();
        conv.marks.push(store::Mark { at: conv.messages.len(), kind: store::MarkKind::GoalContinued, text: "x".into(), time: 0, done: 0, sent: String::new(), scope: String::new() });
        let shared = store::Shared::new(conv);
        let id = "kept-items-test";
        let live = |busy: bool, blocks: Vec<Value>| {
            let mut l = Live::default();
            l.busy = busy;
            l.blocks = blocks;
            l
        };
        let lives = [
            live(false, vec![]),
            live(true, vec![]),
            live(true, vec![serde_json::json!({"type": "text", "text": "partly"})]),
            live(true, vec![serde_json::json!({"type": "reasoning", "text": "hm"}), serde_json::json!({"type": "tool_call", "id": "c9", "name": "READ", "input": {}})]),
        ];
        let builds = || BUILDS.get();
        for change in 0..7 {
            match change {
                // The reply's rewrite streams in, a few words a frame.
                0 => {
                    let mut c = shared.lock().unwrap();
                    c.messages.push(serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": "Earlier.", rewrites::key(): {"id": "kept-early"}}]}));
                    c.messages.push(serde_json::json!({"role": "user", "content": [{"type": "text", "text": "Go on"}]}));
                    c.messages.push(serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": "Latest.", rewrites::key(): {"id": "kept-latest"}}]}));
                }
                // A reply ending in text (whether it ends the turn depends
                // on what streams in after it), then a call and its result
                // with a message.
                1 => shared.lock().unwrap().messages.push(serde_json::json!({"role": "assistant", "content": [{"type": "text", "text": "Done."}]})),
                2 => {
                    let mut c = shared.lock().unwrap();
                    c.messages.push(serde_json::json!({"role": "assistant", "content": [{"type": "tool_call", "id": "late", "name": "EXECUTE", "input": {"command": "ls"}}]}));
                    c.messages.push(serde_json::json!({"role": "user", "content": [{"type": "tool_result", "call_id": "late", "content": "a\nb"}, {"type": "text", "text": "Thanks"}]}));
                }
                3 => {
                    shared.lock().unwrap().messages.truncate(4);
                }
                // A tool loop, its old output cleared at a cold moment: the
                // marker within it, kept.
                4 => {
                    let mut c = shared.lock().unwrap();
                    let looped = tool_loop(30);
                    c.marks.clear();
                    c.messages = looped.messages;
                    let messages = c.messages.to_vec();
                    assert!(c.rolling.clear_cold(&messages));
                }
                // Its reply's text gone: the marker in the last run.
                5 => {
                    let mut c = shared.lock().unwrap();
                    let n = c.messages.len();
                    c.messages.truncate(n - 1);
                }
                // Cleared to past the end (a summary from before a revert):
                // the marker before the reply streaming in.
                _ => {
                    let mut c = shared.lock().unwrap();
                    c.rolling.cold = Default::default();
                    c.rolling.summary = Some(rolling::Summary { cut: 3, text: "s".into(), made_at: 0, clear: 500 });
                }
            }
            if change >= 4 {
                assert!(fresh(&shared.lock().unwrap(), &lives[0]).3.is_some(), "change {change}: a marker");
            }
            let before = builds();
            for (i, live) in lives.iter().enumerate() {
                rewrites::set_job_text("kept-early", &"early ".repeat(i));
                rewrites::set_job_text("kept-latest", &"latest ".repeat(i));
                let conv = shared.lock().unwrap();
                let (units, sigs, msgs, split) = fresh(&conv, live);
                let mut b = Built::take(id, &conv);
                let (items, kept_msgs, _, kept_units, kept_sigs, kept_split) = b.frame(&conv, live);
                assert_eq!((&kept_units, &kept_sigs, kept_msgs, kept_split), (&units, &sigs, &msgs[..], split), "change {change}");
                assert_eq!(items.len(), msgs.len());
                b.put_back(id, 0);
            }
            // Worked out once for each revision, then kept.
            assert_eq!(builds() - before, 1, "change {change}");
        }
        // Reading the conversation keeps its revision; a change makes a new one.
        let rev = shared.lock().unwrap().rev();
        let _ = shared.lock().unwrap().messages.len();
        assert_eq!(shared.lock().unwrap().rev(), rev);
        shared.lock().unwrap().title.push('!');
        assert_ne!(shared.lock().unwrap().rev(), rev);
    }

    /// The status line under a working transcript ("Thinking", with its
    /// spinner) sits midway between what is above it and the view's
    /// bottom (the message box's top line): as much room above it as
    /// below, whatever the transcript ends with and in every theme.
    #[test]
    fn status_line_is_centered_above_the_message_box() {
        use crate::app_hover_test::{run_frame, test_ctx};
        use serde_json::json;
        let user = |s: &str| json!({"role": "user", "content": [{"type": "text", "text": s}]});
        let reply = |s: &str| json!({"role": "assistant", "content": [{"type": "text", "text": s}]});
        let call = json!({"role": "assistant", "content": [{"type": "tool_call", "id": "c1", "name": "EXECUTE", "input": {"command": "ls", "summary": "List files"}}]});
        let result = json!({"role": "user", "content": [{"type": "tool_result", "call_id": "c1", "content": "a\nb"}]});
        // (Long enough to fill the view: it shows its end.)
        let filler: String = (0..40).map(|i| format!("Paragraph {i} of filler.\n\n")).collect();
        let start = vec![user("go"), reply(&filler)];
        let thought = json!({"role": "assistant", "content": [{"type": "reasoning", "text": "Weighing it."}]});
        let ends: [(&str, Vec<serde_json::Value>); 4] = [
            ("thinking", [start.clone(), vec![user("more"), thought]].concat()),
            ("a reply", [start.clone(), vec![user("more"), reply("Last line of the reply.")]].concat()),
            ("a call", [start.clone(), vec![user("more"), call, result]].concat()),
            ("a message", [start.clone(), vec![user("Last line of the message.")]].concat()),
        ];
        let themes = [("oak", Theme::oak()), ("antigravity", crate::gravity::theme()), ("glass", crate::glass::theme())];
        for (theme, t) in themes {
            for (what, messages) in &ends {
                let (ctx, _) = test_ctx(true, true);
                crate::theme::apply_theme(&ctx, &t);
                let conv = Conversation { id: format!("unit-test-status-{theme}-{}-{}", what.len(), api::now_ms()), folder: crate::temp_dir(), messages: messages.clone().into(), ..Default::default() };
                let id = conv.id.clone();
                let s = agent::Session::start(conv, ctx.clone());
                let mut list = vlist::List::default();
                let mut editing = None;
                let mut time = 0.0;
                let mut out = None;
                for _ in 0..6 {
                    {
                        // (Each frame: the session, idle, clears it.)
                        let mut live = s.live.lock().unwrap();
                        live.busy = true;
                        live.status = "Thinking".into();
                    }
                    out = Some(run_frame(&ctx, vec2(1000.0, 500.0), &mut time, 0.1, vec![], |ui| {
                        chat_view(ui, &t, &id, &s, &mut list, &mut editing, Group::default());
                    }));
                }
                s.delete();
                let out = out.unwrap();
                let rects: Vec<(Option<String>, Rect)> = out
                    .shapes
                    .iter()
                    .filter(|c| c.clip_rect.is_positive())
                    // (What shows: no empty text, no unfilled, unstroked boxes.)
                    .filter(|c| match &c.shape {
                        egui::Shape::Text(x) => !x.galley.text().trim().is_empty(),
                        egui::Shape::Rect(r) => r.fill.a() > 0 || (r.stroke.width > 0.0 && r.stroke.color.a() > 0),
                        egui::Shape::Noop => false,
                        _ => true,
                    })
                    .map(|c| (if let egui::Shape::Text(x) = &c.shape { Some(x.galley.text().to_string()) } else { None }, c.shape.visual_bounding_rect().intersect(c.clip_rect)))
                    .filter(|(_, r)| r.is_positive())
                    .collect();
                let status = rects.iter().find(|(s, _)| s.as_deref() == Some("Thinking")).map(|(_, r)| *r).unwrap_or_else(|| panic!("the status line: {:?}", rects.iter().filter_map(|(s, r)| s.as_ref().map(|s| (s, r.top()))).collect::<Vec<_>>()));
                // The row: its text and the spinner beside it.
                let row = rects.iter().filter(|(_, r)| r.top() < status.bottom() && r.bottom() > status.top() && r.width() < 200.0 && r.height() < 40.0).fold(status, |a, (_, r)| a.union(*r));
                let above = rects.iter().filter(|(_, r)| r.bottom() <= row.top() + 0.5 && r.height() < 400.0).map(|(_, r)| r.bottom()).fold(f32::MIN, f32::max);
                let (gap_above, gap_below) = (row.top() - above, 500.0 - row.bottom());
                assert!((gap_above - gap_below).abs() <= 3.0, "{theme}, ending with {what}: {gap_above} above the status line, {gap_below} below");
            }
        }
    }
}
