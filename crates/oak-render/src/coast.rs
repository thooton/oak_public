//! How what a finger scrolls moves once it is let go, as on iOS: it runs on,
//! slowing down exponentially (`UIScrollView`'s normal rate), and past an end
//! it stretches and springs back. egui's own scroll areas do the same
//! (`egui::style::KineticScrollStyle`); this is for what Oak scrolls itself:
//! the transcript (`vlist`) and the tabs.
//!
//! Distances are in points, times in seconds, positive towards the end.

use eframe::egui::{Context, Id, Pos2, Rect, Vec2, scroll_area::ScrollAreaOutput};

/// The speed falls by a factor e in this long (0.998 a millisecond), so it
/// runs on for the speed it was let go at times this.
pub const DECAY: f32 = 0.5;
/// It rests once it has less than this left to go.
const REST: f32 = 0.5;
/// How much of the finger's way it follows just past an end; less and less
/// further out.
const GIVE: f32 = 0.55;
/// The spring that brings it back (critically damped, so it doesn't swing).
const SPRING: f32 = 0.1;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Coast {
    /// How fast it runs on.
    pub speed: f32,
    /// How far past an end it is stretched: below 0 before the start.
    pub stretch: f32,
}

impl Coast {
    pub fn moving(&self) -> bool {
        self.speed != 0.0 || self.stretch != 0.0
    }

    /// Lets `dt` pass. Gives how far it ran on, the same over a second
    /// however many frames that is.
    pub fn step(&mut self, dt: f32) -> f32 {
        if self.stretch != 0.0 {
            let (x, v) = (self.stretch, self.speed);
            let (pull, fade) = (v + x / SPRING, (-dt / SPRING).exp());
            let to = (x + pull * dt) * fade;
            self.speed = (v - pull * dt / SPRING) * fade;
            if to * x < 0.0 {
                // Thrown back in faster than the spring pulls: it runs on there.
                self.stretch = 0.0;
                return to;
            }
            self.stretch = to;
            if to.abs() < REST && (self.speed * SPRING).abs() < REST {
                *self = Coast::default();
            }
            return 0.0;
        }
        if self.speed.abs() * DECAY < REST || !self.speed.is_finite() {
            self.speed = 0.0;
            return 0.0;
        }
        let was = self.speed;
        self.speed *= (-dt / DECAY).exp();
        DECAY * (was - self.speed)
    }

    /// Stretches by `by` past an end (or back towards it) in a view `room`
    /// tall. Gives what is left of `by` once it is back at the end.
    pub fn pull(&mut self, by: f32, room: f32) -> f32 {
        let give = (GIVE * (1.0 - self.stretch.abs() / room.max(1.0)).max(0.0).powi(2)).max(0.01);
        let to = self.stretch + by * give;
        if self.stretch * to < 0.0 || (to == 0.0 && self.stretch != 0.0) {
            let left = by + self.stretch / give;
            self.stretch = 0.0;
            return left;
        }
        self.stretch = to;
        0.0
    }
}

/// What ran on in the last frame: the frame, where, and the buttons over it.
type Running = (u64, Vec<Rect>, Vec<Rect>);

fn key() -> Id {
    Id::unique("coasting")
}

/// What shows in `area` is running on: a finger put down on it now stops it,
/// and clicks nothing (`caught`).
pub fn running(ctx: &Context, area: Rect) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let last = d.get_temp_mut_or_default::<Running>(key());
        if last.0 != now {
            *last = (now, vec![], vec![]);
        }
        last.1.push(area);
    });
}

/// The same for one of egui's scroll areas, just shown.
pub fn running_area<R>(ctx: &Context, shown: &ScrollAreaOutput<R>) {
    if shown.state.velocity() != Vec2::ZERO {
        running(ctx, shown.inner_rect);
    }
}

/// A button floats at `r` over what may be running on, and is clicked as ever.
pub fn floats(ctx: &Context, r: Rect) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let last = d.get_temp_mut_or_default::<Running>(key());
        if last.0 == now {
            last.2.push(r);
        }
    });
}

/// Whether what shows at `at` ran on in the last frame (asked between two).
pub fn caught(ctx: &Context, at: Pos2) -> bool {
    let now = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<Running>(key())).is_some_and(|(frame, areas, buttons)| frame + 1 == now && areas.iter().any(|r| r.contains(at)) && !buttons.iter().any(|r| r.contains(at)))
}
