//! Oak's agent runtime, conversation store, tools, background tasks,
//! smart context, prefix invariant, peers, rewrites, gateway, and updater.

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

pub mod agent;
pub mod blobs;
pub mod changes;
pub mod code_mode;
pub mod external_worker;
pub mod fork_conv;
pub mod gateway;
pub mod host;
pub mod images;
pub mod instance;
pub mod instructions;
pub mod measure;
pub mod mix;
pub mod monitor;
pub mod peers;
pub mod plugin_prefs;
pub mod prefix;
pub mod progress;
pub mod rewrites;
pub mod rolling;
pub mod scratch;
pub mod skills;
pub mod startup;
pub mod store;
pub mod swarm;
pub mod tasks;
pub mod toolbin;
pub mod tools;
pub mod transcript_dump;
pub mod update;
pub mod worktree;

pub(crate) use oak_browser::{browser, web};
pub(crate) use oak_protocols::{mcp, skydive};
#[cfg(any(windows, target_os = "linux"))]
pub(crate) use oak_protocols::window_tool;
pub(crate) use oak_providers::{
    aistudio, antigravity, api, cache_ttl, codex, freebuff, freebuff_tools, local, musecode, nodeclub, oak,
    openrouter, provided, provider, providers, quick, refuseless, rotation, route, token_rate,
    usage, wire_anthropic,
};
pub(crate) use oak_render::{look, markdown, view};
pub(crate) use oak_sdk::{hash_of, plural};
pub(crate) use oak_sys::paths::log_crash;
pub(crate) use oak_sys::{QuickState, bench, disksize, guard, oom, sleeps, temp_dir, time};
pub(crate) use oak_visuals::{animation, approval, video};

pub(crate) mod workbench {
    pub use oak_render::workbench_theme::{FONT, ID};
}

pub(crate) mod workbench_home {
    pub use oak_render::workbench_theme::HomePins;
}

pub(crate) mod workbench_info {
    pub use oak_render::workbench_theme::INFO_WIDTH as WIDTH;
}

pub(crate) mod workbench_new {
    pub use oak_sys::paths::{is_own_folder, work_folder};
}

pub(crate) mod transcript {
    pub use crate::host::transcript_shown as shown;
    pub use oak_render::look::size_text;
}

pub(crate) mod plugins {
    pub use crate::host::{plugins_context as context, plugins_shared as shared};
}

pub(crate) mod remote {
    pub use crate::host::remote_center as center;
}

pub(crate) mod overseer {
    pub const SIZES: crate::rolling::Config = crate::rolling::Config {
        trigger: 60_000,
        keep: 12_000,
    };
    pub const ID: &str = "oak-overseer-";

    pub fn is(id: &str) -> bool {
        id.starts_with(ID)
    }

    pub mod kit {
        pub const KIT: &str = "OAK";
        pub use crate::host::{
            overseer_kit_ask as ask, overseer_kit_definitions as definitions,
        };
    }
}

pub mod rename {
    use crate::tools::Head;
    pub const MAX_NAME: usize = 200;

    pub fn apply_rename(c: &mut crate::store::Conversation, name: &str) -> bool {
        let name: String = crate::tools::one_line(name).trim().head(MAX_NAME);
        if name.is_empty() || (name == c.title && c.titled) {
            return false;
        }
        c.title = name;
        c.titled = true;
        true
    }
}

#[cfg(test)]
pub(crate) fn init_test_providers_host() {
    oak_providers::host::register(oak_providers::host::Host {
        vault: || None,
        plugin_providers: Vec::new,
        claude_usage_cutoff: || None,
        tool_names: crate::tools::tool_names,
        canonical_tool: crate::tools::canonical,
        definitions_as: crate::tools::definitions_as,
        definitions_with_kits: crate::tools::definitions_with_kits,
        kits_for: crate::tools::kits_for,
        read_only_tool: crate::tools::read_only,
        read_for_quick: crate::tools::read_for_quick,
        write_tool: crate::tools::write,
        edit_tool: crate::tools::edit,
        search_tool: crate::tools::search,
        tool_policy_for: crate::agent::tool_policy_for,
        goal_active_for: crate::agent::goal_active_for,
        can_ask_for: crate::agent::can_ask_for,
        blobs_data_of: crate::blobs::data_of,
        blobs_any_file: crate::blobs::any_file,
        blobs_inline: crate::blobs::inline,
        toolbin_dir: crate::toolbin::dir,
    });
}

#[cfg(test)]
pub(crate) mod frame_bench {
    pub fn long_conversation(id: &str, turns: usize) -> serde_json::Value {
        let mut messages = vec![];
        for i in 0..turns {
            messages.push(serde_json::json!({"role": "user", "content": [{"type": "text", "text": format!("Step {i}: look at the parser and fix what fails.")}]}));
            let reply = format!(
                "## Step {i}\n\nThe parser **fails** on `nested` input, because the *lexer* drops a token:\n\n- first point about `tokens`\n- second point, with a [link](https://example.com)\n\n```rust\nfn parse(input: &str) -> Result<Ast, Error> {{\n    let tokens = lex(input)?;\n    let mut p = Parser::new(&tokens);\n    p.expr(0)\n}}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nNext I run the tests."
            );
            let call = format!("call{i}");
            messages.push(serde_json::json!({"role": "assistant", "content": [
                {"type": "text", "text": reply},
                {"type": "tool_call", "id": call, "name": "EXECUTE", "input": {"command": "cargo test", "timeout": 60, "summary": "Run the tests"}}]}));
            let output: String = (0..400).map(|l| format!("test parser::case_{l} ... ok\n")).collect();
            messages.push(serde_json::json!({"role": "user", "content": [{"type": "tool_result", "call_id": call, "content": output}]}));
        }
        let marks: Vec<_> = (0..turns)
            .filter(|i| i % 2 == 0 || i % 5 == 0)
            .map(|i| {
                let kind = if i % 2 == 0 { "files_changed" } else { "goal_continued" };
                serde_json::json!({"at": i * 3 + 2, "kind": kind, "text": "src/parser.rs", "time": 0, "done": 0, "sent": "changed"})
            })
            .collect();
        serde_json::json!({"id": id, "title": format!("Conversation {id}"), "folder": "/tmp/x", "model": "m", "effort": "low",
            "messages": messages, "marks": marks, "last_message_at": 0, "next_task_id": 0, "format": crate::oak::FORMAT})
    }
}
