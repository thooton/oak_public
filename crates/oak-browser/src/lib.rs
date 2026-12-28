//! Headless/interactive Chromium automation over CDP (`browser`) and web
//! fetch/screenshot helpers (`web`).

pub mod browser;
pub mod web;

pub(crate) use oak_sdk::plural;
pub(crate) use oak_sys::cdp;
pub(crate) use oak_sys::image_io as images;
pub(crate) use oak_sys::oom;
pub(crate) use oak_sys::paths as store;
pub(crate) use oak_sys::temp_dir;
pub(crate) use oak_visuals::approval;

pub(crate) mod api {
    pub use oak_core::net::client_builder;
    pub use oak_sys::paths::now_ms;
}

pub(crate) mod tools {
    pub use oak_core::text::one_line;
    pub use oak_sys::paths::{Head, clip, resolve};
}
