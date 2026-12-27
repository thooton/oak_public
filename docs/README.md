# Oak documentation

Oak is a coding agent app for Windows and Linux, written in Rust with egui. Its documentation is split by audience: what Oak does and what users see, how it is built and where to change it, and how to write plugins.

## Documentation tree

`guide/` describes behavior and what users see. `development/` describes how Oak is built, its invariants, data formats and where to change things. `ARCHITECTURE.md` is the bridge between them, `PLUGINS.md` is the author guide for plugins, and this file is the index and the rules for the tree.

| Document | Audience | What it covers |
| --- | --- | --- |
| [guide/getting-started.md](guide/getting-started.md) | New users | Installing Oak, the first start and New screen, a first conversation, a quick tour, and updating Oak. |
| [guide/interface.md](guide/interface.md) | Users, QA | Window layout, Home, tabs, themes, fonts and zoom, window state, Settings, the conversation view, and transcript behavior. |
| [guide/conversations.md](guide/conversations.md) | Users, QA | Conversation kinds, session and message box controls, streaming, goals, notes, smart context, conversation management, forks, side chats and rewrites. |
| [guide/agent-and-tools.md](guide/agent-and-tools.md) | Users, QA, AI agents | System prompt roles, Allowed tools, the tool catalog and families, instruction files, overviews of subagents, super agents, Code Mode, Chats, Advisor and protocols. |
| [guide/providers-and-accounts.md](guide/providers-and-accounts.md) | Users, QA | Every provider, models and effort, signing in, the vault, rotation, usage limits, fallbacks, switching models, AWS Quick and Cloud sessions. |
| [guide/browser-and-window.md](guide/browser-and-window.md) | Users, QA | The BROWSER kit and Fast browsing, the Windows WINDOW kit, the Blender protocol and add-on, and their trust warnings. |
| [guide/swarms.md](guide/swarms.md) | Users, QA | `/swarm`, the coordinator and members, SWARM actions, the board and wake rules, member lifecycle, limits and the Swarm view. |
| [guide/phone.md](guide/phone.md) | Users, QA | Remote control: Oak on a phone, its tokens, phone conversations and Music there. |
| [guide/computers.md](guide/computers.md) | Users, QA | Other computers: connecting two Oaks, and agents and subagents on the other one. |
| [guide/data-and-privacy.md](guide/data-and-privacy.md) | Users, QA | The data folder and stored files, the one-window lock, secrets, what leaves the machine, plugin and protocol trust, cleaning data and update verification. |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Contributors, AI agents | Core concepts, the life of a user message, the process and thread model, the repository map and cross-cutting invariants. |
| [development/build-and-test.md](development/build-and-test.md) | Contributors | Requirements, build commands, `build.rs` and bundled ripgrep, CLI flags and modes, `cargo test` and clippy, test organization and environment variables. |
| [development/releases.md](development/releases.md) | Contributors | The release workflow, versioning, the self-updater, and Linux packaging. |
| [development/storage.md](development/storage.md) | Contributors | Every file in the data folder, the conversation format, lazy loading, atomic saves, image blobs, settings, tasks, locks and logs. |
| [development/agent-runtime.md](development/agent-runtime.md) | Contributors | The per-conversation worker, turn loop, streaming events, prompt rendering, the prefix invariant, tool execution, smart context, notes and goals. |
| [development/orchestration.md](development/orchestration.md) | Contributors | Subagents, swarms, super agents, Advisor, Code Mode, instruction files, scratchpads, monitors, file-change tracking, side chats and forks. |
| [development/providers.md](development/providers.md) | Contributors | The Oak format as common currency, the provider boundary, accounts, vault, rotation, usage limits, each provider's wire quirks, cloud sessions and titles. |
| [development/quick.md](development/quick.md) | Contributors | AWS Quick internals: sign-in, threads, tools run by Oak, markup, outpost, recovery, compaction, wire protocol, persistence and tests. |
| [development/ui.md](development/ui.md) | Contributors | The egui app and frame loop, every screen and view, the transcript pipeline, input and text editing, theming, animations, window geometry and UI copy rules. |
| [development/remote.md](development/remote.md) | Contributors | Remote control: the connection to the command center, the calls a phone makes, and how a conversation is sent. |
| [development/computers.md](development/computers.md) | Contributors | Other computers: the connection, and how a conversation that runs on one is mirrored on another. |
| [development/protocols.md](development/protocols.md) | Contributors | The tools layer, kits and LOAD/UNLOAD, MCP infrastructure, and the Blender, Browser and Window native protocols. |
| [development/plugins.md](development/plugins.md) | Contributors | Plugin discovery and loading, hooks and extension points, the C ABI, the `oak-sdk` wrapper, plugin state and UI integration. |
| [PLUGINS.md](PLUGINS.md) | Plugin authors | How to write, build and load plugins, the C interface and its stability rules, `oak-sdk` and its view components. |

## Reading paths

- **Users:** start with [guide/getting-started.md](guide/getting-started.md), then [guide/interface.md](guide/interface.md), [guide/conversations.md](guide/conversations.md), [guide/agent-and-tools.md](guide/agent-and-tools.md) and [guide/providers-and-accounts.md](guide/providers-and-accounts.md). Read [guide/swarms.md](guide/swarms.md) and [guide/browser-and-window.md](guide/browser-and-window.md) when using those features, and [guide/data-and-privacy.md](guide/data-and-privacy.md) for storage and privacy.
- **Contributors:** read [ARCHITECTURE.md](ARCHITECTURE.md), then [development/build-and-test.md](development/build-and-test.md), then the development doc for the subsystem being changed and its matching guide doc. Read [development/ui.md](development/ui.md) for UI work and [PLUGINS.md](PLUGINS.md) when touching plugin boundaries.
- **Plugin authors:** read [PLUGINS.md](PLUGINS.md), then [development/plugins.md](development/plugins.md). Read [development/ui.md](development/ui.md) for how Oak draws plugin views, and [ARCHITECTURE.md](ARCHITECTURE.md) for the rest of the system.
- **AI agents:** read this index, then [ARCHITECTURE.md](ARCHITECTURE.md), then the owning development doc for the code area (each cites its source files) and the matching guide doc for user-visible behavior. Use the "Where changes go" table below to find every doc to update.

## How these docs work

- `guide/` describes behavior, labels and limits for users and QA. `development/` describes architecture, data flow, formats, invariants, extension points and decisions that code alone does not explain.
- A behavior change updates the owning guide doc and the matching development doc in the same change.
- Docs describe current behavior. Do not append changelog-style notes, release diaries or "what changed" sections.
- A source file's opening comment describes what that file holds. Docs describe behavior, invariants and the reasons behind them, and link to the source files they cover.
- Link to the owning doc instead of duplicating text. Each topic has one home; a guide doc mentions implementation only when it helps and links the matching development doc.
- Split a doc when it gets past about 400-450 lines and add the new file to this index.
- Use the exact label text from the UI in quotes or backticks, and code symbols, files, functions, types, environment variables and flags in backticks. Repository paths in backticks are relative to the repository root and must exist in the tree.
- Use relative Markdown links to files under `docs/`. Do not use absolute paths or links outside the Oak repository.

## Where changes go

| Change area | Docs to update |
| --- | --- |
| Agent loop, turn handling, pause, interrupt, revert, streaming | [guide/conversations.md](guide/conversations.md), [development/agent-runtime.md](development/agent-runtime.md) |
| System prompt, roles, prefix invariant, request construction | [guide/agent-and-tools.md](guide/agent-and-tools.md), [development/agent-runtime.md](development/agent-runtime.md) |
| Tools, tool definitions, Allowed tools, guards, approvals, background tasks, notes, goals | [guide/agent-and-tools.md](guide/agent-and-tools.md), [guide/conversations.md](guide/conversations.md), [development/agent-runtime.md](development/agent-runtime.md), [development/protocols.md](development/protocols.md) |
| Smart context, summaries, Quick compaction | [guide/conversations.md](guide/conversations.md), [development/agent-runtime.md](development/agent-runtime.md), [development/quick.md](development/quick.md) |
| Subagents, swarms, super agents, Advisor, Code Mode | [guide/swarms.md](guide/swarms.md), [guide/conversations.md](guide/conversations.md), [guide/agent-and-tools.md](guide/agent-and-tools.md), [development/orchestration.md](development/orchestration.md) |
| Providers, models, accounts, vault, rotation, usage limits, fallbacks, model switching | [guide/providers-and-accounts.md](guide/providers-and-accounts.md), [development/providers.md](development/providers.md) |
| AWS Quick behavior | [guide/providers-and-accounts.md](guide/providers-and-accounts.md), [development/quick.md](development/quick.md) |
| Cloud sessions | [guide/providers-and-accounts.md](guide/providers-and-accounts.md), [development/providers.md](development/providers.md) |
| Browser, Window and Blender tools | [guide/browser-and-window.md](guide/browser-and-window.md), [development/protocols.md](development/protocols.md) |
| Protocols, MCP servers, Home Protocols tab | [guide/agent-and-tools.md](guide/agent-and-tools.md), [guide/interface.md](guide/interface.md), [development/protocols.md](development/protocols.md) |
| UI screens, Home, tabs, transcript, themes, UI copy | [guide/interface.md](guide/interface.md), [guide/conversations.md](guide/conversations.md), [development/ui.md](development/ui.md) |
| Remote control, phone conversations | [guide/phone.md](guide/phone.md), [development/remote.md](development/remote.md) |
| Other computers, agents on them | [guide/computers.md](guide/computers.md), [development/computers.md](development/computers.md) |
| Storage, conversation format, images, settings, locks | [guide/data-and-privacy.md](guide/data-and-privacy.md), [development/storage.md](development/storage.md) |
| Plugins, hooks, SDK, plugin UI | [PLUGINS.md](PLUGINS.md), [development/plugins.md](development/plugins.md), [guide/interface.md](guide/interface.md), [development/ui.md](development/ui.md) |
| Build, build script, CLI flags, tests | [development/build-and-test.md](development/build-and-test.md), [ARCHITECTURE.md](ARCHITECTURE.md) |
| Releases, updates, Linux packaging | [development/releases.md](development/releases.md), [guide/getting-started.md](guide/getting-started.md), [guide/data-and-privacy.md](guide/data-and-privacy.md) |
| New or moved documents | This index and its table, plus every relative link that points to the moved file |
