//! Skydive mode: live desktop-control conversation mode with a floating
//! top-of-monitor status pill, voice dictation bridge (manual toggle +
//! optional hands-free auto-send on natural pause via the Dictation plugin),
//! and a click-through transparent overlay for animated reply bubbles,
//! positioned callouts, UI highlights, and click ripples.

use crate::theme::Theme;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, ViewportBuilder, ViewportId, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::f32::consts::TAU;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Duration a reply bubble stays visible after the agent finishes a turn.
const REPLY_HOLD: Duration = Duration::from_secs(12);
/// Fade-out duration for bubbles and highlights.
const FADE_OUT: Duration = Duration::from_millis(450);
/// Default lifetime of positioned callouts & highlights before auto-fading.
const ANNOTATION_TTL: Duration = Duration::from_secs(20);
/// Lifetime of a click ripple on the desktop.
const RIPPLE_TTL: Duration = Duration::from_millis(380);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VoicePhase {
    #[default]
    Idle,
    Opening,
    Recording,
    Transcribing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VoiceCmd {
    StartManual,
    StartHandsFree,
    Stop,
}

struct ReplyBubble {
    text: String,
    shown_at: Instant,
    updated_at: Instant,
    /// When set, fades out starting from this instant.
    fade_after: Option<Instant>,
}

struct Callout {
    /// Target coordinates in monitor pixels.
    x: i32,
    y: i32,
    text: String,
    created_at: Instant,
    ttl: Duration,
}

struct Highlight {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    note: String,
    created_at: Instant,
    ttl: Duration,
}

struct Ripple {
    x: i32,
    y: i32,
    created_at: Instant,
}

struct State {
    active_conv: Option<String>,
    monitor: usize,
    visible: bool,
    status_override: Option<String>,
    reply: Option<ReplyBubble>,
    callouts: Vec<Callout>,
    highlights: Vec<Highlight>,
    ripples: Vec<Ripple>,
    // Voice bridge (with oak_plugin_dictation).
    voice_available: bool,
    voice_phase: VoicePhase,
    voice_level: f32,
    voice_partial: String,
    voice_error: Option<(String, Instant)>,
    hands_free: bool,
    pending_cmd: Option<VoiceCmd>,
    incoming: Vec<(String, String)>,
    // Smooth UI animation state.
    pill_width: f32,
    last_pill_geom: Option<(i32, i32, i32, i32)>,
    last_frame: Option<Instant>,
    // Global double-tap Escape emergency stop state.
    esc_was_down: bool,
    last_esc_tap: Option<Instant>,
    stopped_notice_until: Option<Instant>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            active_conv: None,
            monitor: 0,
            visible: false,
            status_override: None,
            reply: None,
            callouts: vec![],
            highlights: vec![],
            ripples: vec![],
            voice_available: false,
            voice_phase: VoicePhase::Idle,
            voice_level: 0.0,
            voice_partial: String::new(),
            voice_error: None,
            hands_free: false,
            pending_cmd: None,
            incoming: vec![],
            pill_width: 245.0,
            last_pill_geom: None,
            last_frame: None,
            esc_was_down: false,
            last_esc_tap: None,
            stopped_notice_until: None,
        }
    }
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Mutex::default);

/// System prompt instructions appended for Skydive conversations.
pub(crate) fn prompt() -> &'static str {
    if cfg!(target_os = "linux") {
        return "You are in Skydive mode: a live, real-time desktop control session. The user's desktop (desktop:0) is already attached to your WINDOW tool.\n\
            Act immediately and decisively using WINDOW action=act with batched commands (`;` chains them on one line). It is the user's real mouse and keyboard. Targets are X,Y pixels in the last screenshot, which every plan returns: start with `shot` if you haven't seen the screen. The first use shows the desktop's own permission dialog, which only the user can answer: if they decline or end it, ask before trying again.\n\
            Open apps with `open \"App Name\"` and switch windows with `focus \"App\"` rather than by clicking around. Before typing into an app, pin it with `expect \"App\"`, which stops the plan if another window comes to the front.\n\
            Keep replies short, crisp and direct.";
    }
    "You are in Skydive mode: a live, real-time desktop control session. Your WINDOW tool is already loaded, attachments are auto-approved for this session, and monitor 0 (desktop:0) is already attached as your current target.\n\
    Act immediately and decisively using WINDOW action=act with fast batched commands (multiple targets per command like `click 100,200 300,400` or `click \"File\" \"Save\"`, and `;` to chain commands on one line). Coordinates match the screenshot 1:1 (including UIA listings, clicks, drags, bubbles, and highlights—no manual scaling needed). Before sending sensitive keyboard batches to a specific app, pin focus with `focus \"App\"` / `expect \"App\"` (aborts immediately if focus shifts), and use `pace MS` if a 3D viewport or game needs pacing between inputs.\n\
    Mouse input on desktop:0 is cursor-free by default (using UIA patterns and background window messages so you do NOT move or hijack the user's real mouse). Only fall back to `realclick` / `realdrag` if a specific app (e.g. a DirectInput game or custom canvas) visibly ignores background clicks.\n\
    To open installed Windows apps, use the Start Menu tool directly instead of clicking the Start button: `WINDOW action=start` (with `app=\"Paint\"` to launch or `query=\"...\"` to list), or inside `WINDOW action=act` use `apps [filter]` and `open \"App Name\"` (or `start \"App Name\"`).\n\
    Your text replies appear automatically in a floating on-screen bubble below the top Skydive pill (and in Oak's transcript), so keep spoken/visible replies short, crisp, and direct. During a plan you can also use overlay commands in WINDOW action=act: `say \"short update\"` (updates the top reply bubble immediately), `status \"2-4 words\"` (updates the top pill badge, e.g. `status \"Writing poem\"`), `bubble X,Y \"note\"` or `bubble T \"note\"` (places a callout bubble pointing at a spot on screen), `highlight X,Y [W H]` or `highlight T [\"note\"]` (draws a glowing ring/box on screen), and `clear` (fades out on-screen annotations)."
}

/// Activates Skydive mode for conversation `conv` on `monitor` (default 0).
pub(crate) fn activate(conv: &str, monitor: usize) {
    crate::approval::allow_session(conv);
    #[cfg(windows)]
    let _ = crate::window_tool::attach_desktop_direct(conv, monitor);
    #[cfg(target_os = "linux")]
    crate::window_tool::attach_desktop_direct(conv);
    let mut s = STATE.lock().unwrap();
    let changed = s.active_conv.as_deref() != Some(conv);
    s.active_conv = Some(conv.to_string());
    s.monitor = monitor;
    s.visible = true;
    if changed {
        s.status_override = None;
        s.reply = None;
        s.callouts.clear();
        s.highlights.clear();
        s.ripples.clear();
        s.last_pill_geom = None;
    }
}

/// Ends Skydive completely for `conv`: cancels running window plans, detaches
/// desktop monitors, stops voice listening, and clears & destroys all overlays.
pub(crate) fn deactivate(conv: &str) {
    #[cfg(any(windows, target_os = "linux"))]
    {
        // (Every deleted conversation comes here: only Skydive's own end
        // stops the plans of others.)
        let active = STATE.lock().unwrap().active_conv.as_deref() == Some(conv);
        if active {
            crate::window_tool::cancel_all();
        }
        crate::window_tool::detach_desktops(conv);
    }
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() == Some(conv) {
        s.active_conv = None;
        s.visible = false;
        s.hands_free = false;
        s.status_override = None;
        s.reply = None;
        s.callouts.clear();
        s.highlights.clear();
        s.ripples.clear();
        s.last_pill_geom = None;
        if s.voice_phase != VoicePhase::Idle {
            s.pending_cmd = Some(VoiceCmd::Stop);
        }
        #[cfg(windows)]
        {
            crate::skydive_overlay::submit(None);
            crate::skydive_overlay::reset_pill_clip();
        }
    }
}

pub(crate) fn active_conv() -> Option<String> {
    let s = STATE.lock().unwrap();
    s.visible.then(|| s.active_conv.clone()).flatten()
}

pub(crate) fn is_visible_for(conv: &str) -> bool {
    let s = STATE.lock().unwrap();
    s.visible && s.active_conv.as_deref() == Some(conv)
}

/// Updates the top-center reply bubble (e.g. from streaming assistant text or `say`).
pub(crate) fn set_reply(conv: &str, text: &str, streaming: bool) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() != Some(conv) || !s.visible {
        return;
    }
    let full = trimmed.to_string();
    let now = Instant::now();
    let fade_after = if streaming { None } else { Some(now + REPLY_HOLD) };
    match &mut s.reply {
        Some(r) => {
            r.text = full;
            r.updated_at = now;
            r.fade_after = fade_after;
        }
        None => {
            s.reply = Some(ReplyBubble { text: full, shown_at: now, updated_at: now, fade_after });
        }
    }
}

/// Marks the current reply bubble ready to auto-fade after `REPLY_HOLD`.
pub(crate) fn finish_turn(conv: &str) {
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() != Some(conv) {
        return;
    }
    s.status_override = None;
    if let Some(r) = &mut s.reply
        && r.fade_after.is_none()
    {
        r.fade_after = Some(Instant::now() + REPLY_HOLD);
    }
}

pub(crate) fn set_status(conv: &str, label: &str) {
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() != Some(conv) {
        return;
    }
    let clean = clip_text(label.trim(), 32);
    s.status_override = (!clean.is_empty()).then_some(clean);
}

pub(crate) fn add_bubble(conv: &str, x: i32, y: i32, text: String) {
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() != Some(conv) {
        return;
    }
    s.callouts.push(Callout { x, y, text: text.trim().to_string(), created_at: Instant::now(), ttl: ANNOTATION_TTL });
    if s.callouts.len() > 8 {
        s.callouts.remove(0);
    }
}

pub(crate) fn add_highlight(conv: &str, x: i32, y: i32, w: i32, h: i32, note: String) {
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() != Some(conv) {
        return;
    }
    s.highlights.push(Highlight {
        x,
        y,
        w: w.max(28),
        h: h.max(28),
        note: note.trim().to_string(),
        created_at: Instant::now(),
        ttl: ANNOTATION_TTL,
    });
    if s.highlights.len() > 8 {
        s.highlights.remove(0);
    }
}

pub(crate) fn add_ripple(conv: &str, x: i32, y: i32) {
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() != Some(conv) || !s.visible {
        return;
    }
    s.ripples.push(Ripple { x, y, created_at: Instant::now() });
    if s.ripples.len() > 12 {
        s.ripples.remove(0);
    }
}

pub(crate) fn clear_annotations(conv: &str) {
    let mut s = STATE.lock().unwrap();
    if s.active_conv.as_deref() != Some(conv) {
        return;
    }
    s.callouts.clear();
    s.highlights.clear();
    s.reply = None;
}

/// Drains dictated utterances ready to be sent immediately to their Skydive conversation.
pub(crate) fn take_incoming() -> Vec<(String, String)> {
    std::mem::take(&mut STATE.lock().unwrap().incoming)
}

// ------------------------------------------------ Dictation plugin bridge

#[derive(Deserialize, Default)]
#[serde(default)]
struct VoicePollIn {
    available: bool,
    phase: String,
    level: f32,
    partial: String,
    committed: Vec<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct VoicePollOut {
    active: bool,
    conv: Option<String>,
    hands_free: bool,
    cmd: Option<&'static str>,
}

/// Called by the Dictation plugin (via `oak_sdk::host().voice_sync`) on each
/// frame to publish mic state / committed utterances and pull start/stop cmds.
pub(crate) fn voice_poll_json(state_json: &str) -> String {
    let incoming: VoicePollIn = serde_json::from_str(state_json).unwrap_or_default();
    let mut s = STATE.lock().unwrap();
    s.voice_available = incoming.available;
    s.voice_phase = match incoming.phase.as_str() {
        "opening" => VoicePhase::Opening,
        "recording" => VoicePhase::Recording,
        "transcribing" => VoicePhase::Transcribing,
        _ => VoicePhase::Idle,
    };
    s.voice_level = incoming.level.clamp(0.0, 1.0);
    s.voice_partial = incoming.partial;
    if let Some(err) = incoming.error.filter(|e| !e.trim().is_empty()) {
        s.voice_error = Some((err, Instant::now()));
    }
    if let Some(conv) = s.active_conv.clone() {
        for text in incoming.committed {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                s.incoming.push((conv.clone(), trimmed.to_string()));
            }
        }
    }
    let cmd = s.pending_cmd.take().map(|c| match c {
        VoiceCmd::StartManual => "start_manual",
        VoiceCmd::StartHandsFree => "start_handsfree",
        VoiceCmd::Stop => "stop",
    });
    let out = VoicePollOut {
        active: s.visible && s.active_conv.is_some(),
        conv: s.active_conv.clone(),
        hands_free: s.hands_free,
        cmd,
    };
    serde_json::to_string(&out).unwrap_or_else(|_| json!({"active": false}).to_string())
}

// ------------------------------------------------ UI overlays

/// Actions the Skydive top pill requests back to `App`.
#[derive(Default)]
pub(crate) struct OverlayActions {
    pub(crate) interrupt: bool,
    pub(crate) focus_oak: bool,
    pub(crate) dismiss: bool,
}

fn monitor_rect_points(ctx: &egui::Context, monitor: usize) -> (f32, f32, f32, f32, f32) {
    let ppp = ctx.pixels_per_point().max(1.0);
    #[cfg(windows)]
    if let Some(m) = crate::winctl::monitor(monitor) {
        return (m.x as f32 / ppp, m.y as f32 / ppp, m.width as f32 / ppp, m.height as f32 / ppp, ppp);
    }
    let _ = monitor;
    (0.0, 0.0, 1920.0 / ppp, 1080.0 / ppp, ppp)
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn clip_text(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Renders the Skydive top-of-monitor floating pill and updates the native
/// Win32 click-through transparent layered overlay for bubbles/highlights.
pub(crate) fn show_overlays(ctx: &egui::Context, t: &Theme, working: bool, paused: bool, live_status: &str) -> OverlayActions {
    let mut actions = OverlayActions::default();
    let now = Instant::now();

    // When the session is paused/ultrapaused, clear active bubbles and stop voice.
    if paused {
        let mut s = STATE.lock().unwrap();
        s.reply = None;
        s.callouts.clear();
        s.highlights.clear();
        s.ripples.clear();
        s.last_pill_geom = None;
        if s.hands_free || s.voice_phase != VoicePhase::Idle {
            s.hands_free = false;
            s.pending_cmd = Some(VoiceCmd::Stop);
        }
        #[cfg(windows)]
        crate::skydive_overlay::submit(None);
    }

    // Global double-tap Escape emergency stop (works even while another app has focus).
    #[cfg(windows)]
    let esc_double_tap = {
        let down = crate::winctl::escape_pressed();
        let mut s = STATE.lock().unwrap();
        let rising = down && !s.esc_was_down;
        s.esc_was_down = down;
        if rising {
            if let Some(prev) = s.last_esc_tap
                && now.saturating_duration_since(prev) <= Duration::from_millis(650)
            {
                s.last_esc_tap = None;
                true
            } else {
                s.last_esc_tap = Some(now);
                false
            }
        } else {
            false
        }
    };
    #[cfg(not(windows))]
    let esc_double_tap = false;

    if esc_double_tap {
        #[cfg(any(windows, target_os = "linux"))]
        crate::window_tool::cancel_all();
        let mut s = STATE.lock().unwrap();
        let had_activity = working || s.voice_phase != VoicePhase::Idle || s.hands_free || s.reply.is_some() || !s.callouts.is_empty() || !s.highlights.is_empty();
        s.hands_free = false;
        s.status_override = None;
        s.reply = None;
        s.callouts.clear();
        s.highlights.clear();
        s.ripples.clear();
        s.last_pill_geom = None;
        if s.voice_phase != VoicePhase::Idle {
            s.pending_cmd = Some(VoiceCmd::Stop);
        }
        if had_activity {
            s.stopped_notice_until = Some(now + Duration::from_secs(2));
            actions.interrupt = true;
        } else {
            // Double-tapping Escape while already idle hides the pill.
            actions.dismiss = true;
        }
        #[cfg(windows)]
        crate::skydive_overlay::submit(None);
        ctx.request_repaint();
    }

    let (
        visible,
        monitor,
        voice_available,
        voice_phase,
        voice_level,
        voice_partial,
        voice_error,
        hands_free,
        status_override,
        stopped_notice,
        pill_width,
        has_overlay_items,
    ) = {
        let mut s = STATE.lock().unwrap();
        if !s.visible || s.active_conv.is_none() {
            #[cfg(windows)]
            crate::skydive_overlay::submit(None);
            return actions;
        }
        // Expire old annotations and ripples.
        s.callouts.retain(|c| now.saturating_duration_since(c.created_at) < c.ttl + FADE_OUT);
        s.highlights.retain(|h| now.saturating_duration_since(h.created_at) < h.ttl + FADE_OUT);
        s.ripples.retain(|r| now.saturating_duration_since(r.created_at) < RIPPLE_TTL);
        if let Some(r) = &s.reply
            && let Some(end) = r.fade_after
            && now >= end + FADE_OUT
        {
            s.reply = None;
        }
        if let Some((_, at)) = &s.voice_error
            && at.elapsed() > Duration::from_secs(6)
        {
            s.voice_error = None;
        }
        if let Some(until) = s.stopped_notice_until
            && now >= until
        {
            s.stopped_notice_until = None;
        }

        let dt = s.last_frame.replace(now).map_or(0.016, |p| now.saturating_duration_since(p).as_secs_f32().min(0.1));
        let target_w = if !s.voice_partial.is_empty() {
            (280.0 + s.voice_partial.chars().count() as f32 * 6.2).clamp(300.0, 480.0)
        } else if s.voice_error.is_some() {
            360.0
        } else if s.status_override.is_some() || working || s.voice_phase != VoicePhase::Idle || s.stopped_notice_until.is_some() {
            295.0
        } else {
            250.0
        };
        let alpha = 1.0 - (-14.0 * dt).exp();
        s.pill_width += (target_w - s.pill_width) * alpha;
        if (target_w - s.pill_width).abs() > 0.5 {
            ctx.request_repaint();
        }
        let has_overlay = s.reply.is_some() || !s.callouts.is_empty() || !s.highlights.is_empty() || !s.ripples.is_empty();
        (
            s.visible,
            s.monitor,
            s.voice_available,
            s.voice_phase,
            s.voice_level,
            s.voice_partial.clone(),
            s.voice_error.as_ref().map(|(e, _)| e.clone()),
            s.hands_free,
            s.status_override.clone(),
            s.stopped_notice_until.is_some(),
            s.pill_width,
            has_overlay,
        )
    };

    if !visible {
        #[cfg(windows)]
        crate::skydive_overlay::submit(None);
        return actions;
    }

    let (mx, my, mw, _mh, ppp) = monitor_rect_points(ctx, monitor);
    let pill_h = 44.0_f32;
    let pill_w = pill_width.round();
    let pill_x = mx + (mw - pill_w) * 0.5;
    let pill_y = my + 12.0;

    // Keep the pill dead-center on monitor 0 whenever its animated width changes.
    let pill_id = ViewportId::from_hash_of("oak-skydive-pill");
    let pill_builder = ViewportBuilder::default()
        .with_title("Oak Skydive")
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_active(false)
        .with_position(pos2(pill_x, pill_y))
        .with_inner_size(vec2(pill_w, pill_h));

    let time = ctx.input(|i| i.time) as f32;
    let mut toggle_mic = false;
    let mut toggle_hf = false;
    let mut click_stop = false;
    let mut click_focus = false;
    let mut click_close = false;
    let show_stop = working || voice_phase != VoicePhase::Idle || hands_free;

    let pill_geom = (pill_x.round() as i32, pill_y.round() as i32, pill_w as i32, pill_h as i32);
    let geom_changed = {
        let mut s = STATE.lock().unwrap();
        let changed = s.last_pill_geom != Some(pill_geom);
        if changed {
            s.last_pill_geom = Some(pill_geom);
        }
        changed
    };

    ctx.show_viewport_immediate(pill_id, pill_builder, |ctx, _class| {
        if geom_changed {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos2(pill_x, pill_y)));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(pill_w, pill_h)));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_rgb(18, 20, 22)))
            .show(ctx, |ui| {
                let rect = ui.max_rect().shrink(2.0);
                let p = ui.painter().clone();
                let radius = CornerRadius::same((rect.height() * 0.5) as u8);
                let bg = Color32::from_rgb(18, 20, 22);
                let border_col = match voice_phase {
                    VoicePhase::Recording => Color32::from_rgba_unmultiplied(240, 82, 82, 225),
                    VoicePhase::Opening | VoicePhase::Transcribing => t.accent.gamma_multiply(0.9),
                    VoicePhase::Idle if working => t.accent.gamma_multiply(0.75 + 0.25 * (time * 3.5).sin()),
                    VoicePhase::Idle => Color32::from_rgba_unmultiplied(255, 255, 255, 52),
                };
                p.rect_filled(rect, radius, bg);
                p.rect_stroke(rect, radius, Stroke::new(1.5, border_col), StrokeKind::Inside);

                // Left live status orb / icon.
                let orb = pos2(rect.left() + 20.0, rect.center().y);
                match voice_phase {
                    VoicePhase::Recording => {
                        let breath = 0.5 + 0.5 * (time * 3.5).sin();
                        let r = 6.5 + 3.5 * voice_level + 1.2 * breath;
                        p.circle_filled(orb, r + 3.0, Color32::from_rgba_unmultiplied(240, 82, 82, 55));
                        p.circle_filled(orb, 5.5, Color32::from_rgb(240, 82, 82));
                    }
                    VoicePhase::Opening | VoicePhase::Transcribing => {
                        paint_arc_spinner(&p, orb, 6.5, time, t.accent);
                    }
                    VoicePhase::Idle if working => {
                        paint_arc_spinner(&p, orb, 6.5, time, t.accent);
                    }
                    VoicePhase::Idle => {
                        p.circle_filled(orb, 5.0, t.accent);
                    }
                }

                // Right-side compact controls.
                let btn_y = rect.center().y;
                let mut rx = rect.right() - 16.0;
                let close_r = Rect::from_center_size(pos2(rx, btn_y), vec2(22.0, 22.0));
                if pill_icon_btn(ui, close_r, "\u{00d7}", t.ink3, Color32::from_rgb(240, 100, 90), "End Skydive (stops agent, mic, desktop control & overlays)") {
                    click_close = true;
                }
                rx -= 24.0;
                let oak_r = Rect::from_center_size(pos2(rx, btn_y), vec2(22.0, 22.0));
                if pill_icon_btn(ui, oak_r, "\u{25a3}", t.ink3, t.ink, "Show Oak transcript") {
                    click_focus = true;
                }
                rx -= 24.0;
                if show_stop {
                    let stop_r = Rect::from_center_size(pos2(rx, btn_y), vec2(22.0, 22.0));
                    if pill_icon_btn(ui, stop_r, "\u{25a0}", Color32::from_rgb(240, 100, 90), Color32::WHITE, "Stop everything (or double-tap Escape anywhere)") {
                        click_stop = true;
                    }
                    rx -= 24.0;
                }
                let hf_r = Rect::from_center_size(pos2(rx, btn_y), vec2(22.0, 22.0));
                let hf_col = if hands_free { t.accent } else { t.ink3 };
                let hf_tip = if hands_free {
                    "Hands-free ON: auto-sends each sentence on pause (click to stop)"
                } else {
                    "Start hands-free listening: auto-sends each sentence on pause"
                };
                if pill_icon_btn(ui, hf_r, "\u{221e}", hf_col, t.ink, hf_tip) {
                    toggle_hf = true;
                }
                rx -= 24.0;
                let mic_r = Rect::from_center_size(pos2(rx, btn_y), vec2(24.0, 24.0));
                let mic_col = match voice_phase {
                    VoicePhase::Recording => Color32::from_rgb(240, 82, 82),
                    _ if voice_available => t.ink,
                    _ => t.ink3,
                };
                let mic_tip = if !voice_available {
                    "Voice dictation requires the Dictation plugin (Hex)"
                } else if voice_phase == VoicePhase::Recording {
                    "Stop listening and send immediately"
                } else {
                    "Start listening (click again to send)"
                };
                if pill_icon_btn(ui, mic_r, "\u{f130}", mic_col, Color32::WHITE, mic_tip) {
                    toggle_mic = true;
                }
                let text_right = mic_r.left() - 8.0;

                // Center status / live speech text.
                let label = if let Some(err) = &voice_error {
                    clip_text(err, 42)
                } else if stopped_notice {
                    "Stopped (Esc × 2)".into()
                } else if !voice_partial.is_empty() {
                    clip_text(&voice_partial, 48)
                } else {
                    match voice_phase {
                        VoicePhase::Opening => "Opening mic…".into(),
                        VoicePhase::Recording => {
                            if hands_free { "Listening (hands-free)".into() } else { "Listening".into() }
                        }
                        VoicePhase::Transcribing => "Sending…".into(),
                        VoicePhase::Idle => {
                            if paused {
                                "Paused".into()
                            } else if let Some(ov) = &status_override {
                                ov.clone()
                            } else if working {
                                let s = live_status.trim();
                                if s.is_empty() { "Working".into() } else { clip_text(s, 26) }
                            } else {
                                "Ready".into()
                            }
                        }
                    }
                };
                let text_color = if voice_error.is_some() {
                    Color32::from_rgb(245, 120, 110)
                } else if voice_phase == VoicePhase::Recording || working || !voice_partial.is_empty() {
                    Color32::from_rgb(242, 244, 246)
                } else {
                    Color32::from_rgb(185, 192, 198)
                };
                let text_rect = Rect::from_min_max(pos2(orb.x + 14.0, rect.top() + 4.0), pos2(text_right, rect.bottom() - 4.0));
                let clip_p = p.with_clip_rect(text_rect);
                clip_p.text(
                    pos2(text_rect.left(), rect.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(13.0),
                    text_color,
                );
            });
    });

    // Clip the pill HWND corners cleanly into a capsule on Windows.
    #[cfg(windows)]
    crate::skydive_overlay::clip_pill_window("Oak Skydive", (pill_w * ppp).round() as i32, (pill_h * ppp).round() as i32);

    if toggle_mic {
        let mut s = STATE.lock().unwrap();
        if !s.voice_available {
            s.voice_error = Some(("Install/enable Dictation plugin (Hex)".into(), Instant::now()));
        } else if s.voice_phase == VoicePhase::Idle {
            s.pending_cmd = Some(if s.hands_free { VoiceCmd::StartHandsFree } else { VoiceCmd::StartManual });
        } else {
            s.hands_free = false;
            s.pending_cmd = Some(VoiceCmd::Stop);
        }
        ctx.request_repaint();
    }
    if toggle_hf {
        let mut s = STATE.lock().unwrap();
        if !s.voice_available {
            s.voice_error = Some(("Install/enable Dictation plugin (Hex)".into(), Instant::now()));
        } else {
            s.hands_free = !s.hands_free;
            if s.hands_free {
                // Turning hands-free ON immediately starts listening!
                s.pending_cmd = Some(VoiceCmd::StartHandsFree);
            } else if s.voice_phase != VoicePhase::Idle {
                s.pending_cmd = Some(VoiceCmd::Stop);
            }
        }
        ctx.request_repaint();
    }
    if click_stop {
        #[cfg(any(windows, target_os = "linux"))]
        crate::window_tool::cancel_all();
        {
            let mut s = STATE.lock().unwrap();
            s.hands_free = false;
            s.status_override = None;
            s.reply = None;
            s.callouts.clear();
            s.highlights.clear();
            s.ripples.clear();
            if s.voice_phase != VoicePhase::Idle {
                s.pending_cmd = Some(VoiceCmd::Stop);
            }
            s.stopped_notice_until = Some(now + Duration::from_secs(2));
        }
        #[cfg(windows)]
        crate::skydive_overlay::submit(None);
        actions.interrupt = true;
        ctx.request_repaint();
    }
    if click_focus {
        actions.focus_oak = true;
    }
    if click_close {
        actions.dismiss = true;
    }

    // Native Win32 per-pixel alpha transparent overlay (never blacks out the screen).
    #[cfg(windows)]
    {
        if has_overlay_items {
            if let Some(m) = crate::winctl::monitor(monitor) {
                let pulse = 0.75 + 0.25 * (time * 4.0).sin();
                let frame = {
                    let s = STATE.lock().unwrap();
                    let reply = s.reply.as_ref().map(|r| {
                        let enter = ease_out_cubic(now.saturating_duration_since(r.shown_at).as_secs_f32() / 0.22);
                        let leave = r.fade_after.map_or(1.0, |end| {
                            if now <= end {
                                1.0
                            } else {
                                1.0 - (now.saturating_duration_since(end).as_secs_f32() / FADE_OUT.as_secs_f32()).clamp(0.0, 1.0)
                            }
                        });
                        crate::skydive_overlay::OverlayReply { text: r.text.clone(), enter, alpha: enter * leave }
                    });
                    let callouts = s
                        .callouts
                        .iter()
                        .map(|c| {
                            let age = now.saturating_duration_since(c.created_at).as_secs_f32();
                            let enter = ease_out_cubic(age / 0.18);
                            let leave = if age <= c.ttl.as_secs_f32() {
                                1.0
                            } else {
                                1.0 - ((age - c.ttl.as_secs_f32()) / FADE_OUT.as_secs_f32()).clamp(0.0, 1.0)
                            };
                            crate::skydive_overlay::OverlayCallout { x: c.x as f32, y: c.y as f32, text: c.text.clone(), alpha: enter * leave }
                        })
                        .collect();
                    let highlights = s
                        .highlights
                        .iter()
                        .map(|h| {
                            let age = now.saturating_duration_since(h.created_at).as_secs_f32();
                            let enter = ease_out_cubic(age / 0.18);
                            let leave = if age <= h.ttl.as_secs_f32() {
                                1.0
                            } else {
                                1.0 - ((age - h.ttl.as_secs_f32()) / FADE_OUT.as_secs_f32()).clamp(0.0, 1.0)
                            };
                            crate::skydive_overlay::OverlayHighlight {
                                x: h.x as f32,
                                y: h.y as f32,
                                w: h.w as f32,
                                h: h.h as f32,
                                note: h.note.clone(),
                                alpha: enter * leave,
                                pulse,
                            }
                        })
                        .collect();
                    let ripples = s
                        .ripples
                        .iter()
                        .map(|r| {
                            let frac = (now.saturating_duration_since(r.created_at).as_secs_f32() / RIPPLE_TTL.as_secs_f32()).clamp(0.0, 1.0);
                            crate::skydive_overlay::OverlayRipple { x: r.x as f32, y: r.y as f32, frac }
                        })
                        .collect();
                    crate::skydive_overlay::OverlayFrame {
                        mx: m.x,
                        my: m.y,
                        mw: m.width,
                        mh: m.height,
                        scale: ppp,
                        accent: [t.accent.r(), t.accent.g(), t.accent.b()],
                        reply,
                        callouts,
                        highlights,
                        ripples,
                    }
                };
                crate::skydive_overlay::submit(Some(frame));
            }
        } else {
            crate::skydive_overlay::submit(None);
        }
    }

    // Keep polling Escape × 2 + Dictation bridge smoothly while Skydive is active.
    let cadence = if working || voice_phase != VoicePhase::Idle || has_overlay_items { 33 } else { 65 };
    ctx.request_repaint_after(Duration::from_millis(cadence));

    actions
}

fn pill_icon_btn(ui: &mut Ui, rect: Rect, glyph: &str, color: Color32, hover: Color32, tip: &str) -> bool {
    let resp = ui.interact(rect, egui::Id::unique(("skydive-btn", glyph)), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.circle_filled(rect.center(), rect.width() * 0.48, Color32::from_rgba_unmultiplied(255, 255, 255, 22));
    }
    p.text(rect.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(13.0), if resp.hovered() { hover } else { color });
    resp.on_hover_text(tip).clicked()
}

fn paint_arc_spinner(p: &egui::Painter, center: Pos2, r: f32, time: f32, color: Color32) {
    let start = time * 4.5;
    let sweep = TAU * 0.65;
    let steps = 16;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = start + sweep * (i as f32 / steps as f32);
            pos2(center.x + r * a.cos(), center.y + r * a.sin())
        })
        .collect();
    p.add(Shape::line(pts, Stroke::new(1.8, color)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_bridge_exchanges_commands_and_committed_text() {
        activate("sky-test", 0);
        {
            let mut s = STATE.lock().unwrap();
            s.pending_cmd = Some(VoiceCmd::StartManual);
        }
        let resp = voice_poll_json(r#"{"available":true,"phase":"idle","level":0.0,"partial":"","committed":["open notepad"]}"#);
        let v: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(v["active"], true);
        assert_eq!(v["cmd"], "start_manual");
        let msgs = take_incoming();
        assert_eq!(msgs, vec![("sky-test".to_string(), "open notepad".to_string())]);
        deactivate("sky-test");
    }
}
