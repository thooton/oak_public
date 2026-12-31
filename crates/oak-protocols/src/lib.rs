//! MCP protocol infrastructure (`mcp`), built-in Blender protocol, WINDOW
//! desktop/app automation (`window_tool`), and Skydive overlay controller (`skydive`).

pub mod mcp;
// (Android has no overlay to show it on.)
#[cfg_attr(target_os = "android", allow(dead_code, unused_variables))]
pub mod skydive;
#[cfg(windows)]
pub mod window_tool;
#[cfg(target_os = "linux")]
#[path = "window_linux.rs"]
pub mod window_tool;

#[cfg(not(target_os = "android"))]
pub(crate) use oak_browser::browser;
#[cfg(not(target_os = "android"))]
pub(crate) use oak_sdk::plural;
#[cfg(not(target_os = "android"))]
pub(crate) use oak_sys::cdp;
pub(crate) use oak_sys::image_io as images;
pub(crate) use oak_sys::oom;
pub(crate) use oak_sys::paths as store;
#[cfg(windows)]
pub(crate) use oak_sys::skydive_overlay;
pub(crate) use oak_sys::temp_dir;
#[cfg(windows)]
pub(crate) use oak_sys::uia;
#[cfg(windows)]
pub(crate) use oak_sys::winctl;
pub(crate) use oak_visuals::approval;

pub(crate) mod api {
    pub use oak_core::net::client_builder;
    pub use oak_sys::paths::now_ms;
}

pub(crate) mod tasks {
    pub use oak_sys::paths::fmt_took;
}

pub(crate) mod update {
    pub use oak_version::version;
}

pub(crate) mod theme {
    pub use oak_sdk::theme::Theme;
}

pub(crate) mod prefix {
    pub const THROUGH_LOAD: &str = "call it through LOAD";
}

pub(crate) mod tools {
    pub use oak_core::text::one_line;
    use std::sync::OnceLock;

    static RESERVED_NAMES: OnceLock<fn() -> Vec<String>> = OnceLock::new();

    pub fn set_reserved_tool_names(f: fn() -> Vec<String>) {
        let _ = RESERVED_NAMES.set(f);
    }

    pub fn tool_names() -> Vec<String> {
        RESERVED_NAMES.get().map_or_else(Vec::new, |f| f())
    }
}

pub use tools::set_reserved_tool_names;
