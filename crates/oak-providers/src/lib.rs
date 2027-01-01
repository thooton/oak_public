//! All LLM provider adapters, Oak conversation format (`oak`), HTTP/SSE/auth
//! layer (`api`), account rotation, routing, and usage logging for Oak.

macro_rules! switch {
    ($flag:ident, $get:ident, $set:ident, $default:expr) => {
        static $flag: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new($default);

        pub fn $set(on: bool) {
            $flag.store(on, std::sync::atomic::Ordering::Relaxed);
        }

        pub fn $get() -> bool {
            $flag.load(std::sync::atomic::Ordering::Relaxed)
        }
    };
}

pub mod aistudio;
pub mod antigravity;
pub mod api;
pub mod cache_ttl;
pub mod codex;
pub mod efforts;
pub mod freebuff;
pub mod freebuff_tools;
pub mod host;
pub mod local;
pub mod musecode;
pub mod nodeclub;
pub mod oak;
pub mod openrouter;
pub mod prefix_wire;
pub mod provided;
pub mod provider;
pub mod providers;
pub mod quick;
pub mod refuseless;
pub mod rolling_wire;
pub mod rotation;
pub mod route;
pub mod token_rate;
pub mod usage;
pub mod wire_anthropic;

pub(crate) use oak_browser::web;
pub(crate) use oak_protocols::mcp;
pub(crate) use oak_sys::bench;
pub(crate) use oak_sys::cdp;
#[cfg(unix)]
pub(crate) use oak_sys::oom;
pub(crate) use oak_sys::paths as store;
pub(crate) use oak_sys::temp_dir;
pub(crate) use oak_sys::time;
pub(crate) use prefix_wire as prefix;
pub(crate) use rolling_wire as rolling;

pub(crate) mod blobs {
    pub use crate::host::{
        blobs_any_file as any_file, blobs_data_of as data_of, blobs_inline as inline,
    };
}

pub(crate) mod toolbin {
    pub use crate::host::toolbin_dir as dir;
}

pub(crate) mod instructions {
    pub fn home() -> std::path::PathBuf {
        dirs::home_dir().unwrap_or_default()
    }
}

pub(crate) mod tools {
    pub use crate::host::{
        canonical_tool as canonical, definitions_with_kits, edit_tool as edit, kits_for,
        read_for_quick, read_only_tool as read_only, search_tool as search, tool_names,
        write_tool as write,
    };
    pub use oak_sys::paths::{Head, clip};
    pub const LEAN: bool = true;
    pub const EXECUTE_TIMEOUT_MAX: u64 = 550;
}

pub(crate) mod agent {
    pub use crate::efforts::EFFORTS;
    #[cfg(test)]
    pub use crate::efforts::{effort_for, efforts};
    pub use crate::host::{can_ask_for, goal_active_for, tool_policy_for};
    pub const BY_KEY: &str = "_oak_by";
    pub const CUT_SHORT: &str = "cut_short";

    pub mod prompt {
        pub const EXTRA_HEAD: &str = "# Extra instructions from the user\n\n";
        pub fn split_extra(system: &str) -> (&str, Option<&str>) {
            system
                .split_once(EXTRA_HEAD)
                .map_or((system, None), |(system, extra)| (system, Some(extra)))
        }
    }
}
