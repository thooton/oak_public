//! Self-contained egui visual, animation, syntax highlighting, text/copy menu,
//! worktree, and video playback modules for Oak.

pub mod animation;
pub mod approval;
pub mod bot;
pub mod copy_menu;
pub mod highlight;
pub mod select;
pub mod text_menu;
pub mod video;
pub mod workbench_festive;
pub mod workbench_snow;
pub mod workbench_snow_balls;
pub mod workbench_snow_crash;
pub mod workbench_snow_splat;
pub mod workbench_snow_drift;

pub(crate) use oak_sdk::hash_of;
pub(crate) use oak_sdk::theme::Theme;
#[cfg(test)]
pub(crate) use oak_sys::temp_dir;

use eframe::egui::{self, ColorImage, TextureHandle, Ui};
use std::cell::RefCell;

thread_local! {
    /// A clear pixel, drawn in place of a picture that isn't on screen.
    static CLEAR: RefCell<Option<TextureHandle>> = const { RefCell::new(None) };
}

pub fn placeholder(ctx: &egui::Context) -> TextureHandle {
    CLEAR.with(|c| {
        c.borrow_mut()
            .get_or_insert_with(|| {
                ctx.load_texture(
                    "image-placeholder",
                    ColorImage::filled([1, 1], egui::Color32::TRANSPARENT),
                    egui::TextureOptions::LINEAR,
                )
            })
            .clone()
    })
}

/// Stands in for a picture that isn't on screen, so the minimap still draws
/// one there.
pub fn paint_placeholder(ui: &Ui, rect: egui::Rect) {
    egui::Image::new(&placeholder(ui.ctx())).paint_at(ui, rect);
}
