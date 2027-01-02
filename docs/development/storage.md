# Storage

How Oak stores its data folder: conversation files, settings, images, tasks, sessions, locks and logs. Source files: `src/store.rs`, `src/conversations.rs`, `src/blobs.rs`, `src/images.rs`, `src/geometry.rs`, `src/instance.rs`, `src/settings.rs`, `src/tasks.rs`, `src/tray.rs`, `src/scratch.rs`, `src/startup.rs`, `src/usage.rs`, `src/plugins.rs`, `src/plugin_prefs.rs`, `src/mcp.rs`, `src/swarm.rs`, `src/browser.rs`, `src/browser/state.rs`, `src/code_mode.rs`, `src/quick/mod.rs`, `src/quick/handoff.rs`, `src/cloud/cloud_carry.rs`, `src/rotation.rs`, `src/api/models.rs`, `src/api.rs`, `src/agent/prompt.rs`, `src/agent/memory.rs`, `src/oak.rs`.

## Data folder

`store::dir()` chooses the data folder:

- `OAK_DIR` when set (for example to run a build or a test against a copy);
- otherwise `dirs::config_dir()/oak`: `%APPDATA%\oak` on Windows and `~/.config/oak` (or `$XDG_CONFIG_HOME/oak`) on Linux.

Calling `store::dir()` also creates the `conversations/` subfolder. A first start creates other folders as they are needed. All paths in this document are relative to the data folder unless stated otherwise.

### Atomic writes

`src/store.rs` writes files whole or not at all:

- `write_atomic(path, bytes)` writes to a temporary sibling named `<name>.<pid>-<n>.tmp`, fsyncs it, then renames it over the target, so a crash leaves the old file or the new one and the temporary file is removed on failure.
- `write_atomic_unsynced` skips the fsync for content-addressed files such as image blobs and the conversation index, where a file is checked against its name before reuse.
- `write_private` and `write_private_json` use the same replacement and set mode `0600` on Unix. `store::PRIVATE_FILES` lists old login files fixed by `store::make_private()` at startup when they still allow group or other access: `accounts.json`, `codex.json`, `antigravity.json`, `openrouter.json`, `nodeclub.json`, `refuseless.json`, `musecode.json`, `freebuff.json`, `freebuff-device.json`, `freebuff-device-key.json` and `local.json`.
- `read_json::<T>` returns `None` for a missing or unreadable file. `write_json` writes pretty JSON atomically without private permissions.

### One Oak per data folder

`src/instance.rs` takes an OS file lock on `oak.lock` in the data folder before plugins load and holds it for the life of the window; the OS releases it if Oak crashes. A second Oak on the same folder:

- started normally, writes its process id to `oak.raise`, prints that it brought the running Oak to the front, and exits 0. The running Oak watches `oak.raise` every 400 ms and on change unminimizes, shows and focuses its window and requests attention (through the taskbar on Wayland);
- started from inside Oak, detected through the inherited `OAK_INSTANCE` variable (set to the lock holder's process id and inherited by its children), prints why it does not start and exits 1.

`OAK_DIR` gives another folder its own lock. A self-restart for an update or GPU loss calls `instance::release` before spawning the new executable. Windowless modes and `--plugins` return before `instance::acquire`. See [build-and-test.md](build-and-test.md).

## Files in the data folder

| Path | Contents |
| --- | --- |
| `conversations/` | One JSON file per conversation and the `index.bin` cache. Details below. |
| `conversations-backup-anthropic/` | Copies of conversations before their first upgrade from the Anthropic message format (`store::backup_dir`). |
| `images/` | Content-addressed image blobs, named `<sha256>.<ext>` with `png`, `jpg`, `gif` or `webp`. |
| `image-temp/` | Temporary copies of images the user sends in a message; deleted after one minute. |
| `phone-files/` | Files sent from a phone, a folder for each message. |
| `packed-plugins/` | Android: plugins that were packed into the app before an update to one without any (`src/update/apk.rs`). |
| `settings.json` | Application settings (`store::Settings`). An unreadable file is renamed `settings.json.unreadable`. |
| `drafts.json` | Android: what is written in each tab's message box and not sent (`App::keep_drafts`), as `{"<conversation id>": [text, attachments]}`. |
| `schedule.json` | The schedule (`schedule::Book`): `next_id`, `tasks` and the last 40 `runs`. Oak look only. |
| `work/` | A folder for each conversation started without one in the Oak look (`workbench_new::work_folder`); removed with the conversation when empty. |
| `worktrees/<id>/` | Linked Git checkout made by `src/worktree.rs` on branch `oak/<id>`. Stored apart from `work/` and scratchpads; neither conversation deletion nor scratchpad cleanup removes it. |
| `plugins.json` | Plugins switched off: `{"disabled": ["id", ...]}`. |
| `plugin-prefs.json` | Plugin preferences from `prefs_set`: an object keyed by plugin id, then key, with JSON values. |
| `plugins/` | Plugin libraries to load. `OAK_PLUGINS` adds folders, and the folder beside the executable is also searched. |
| `plugin-copies/` | Copies of plugin libraries that Oak actually loads. |
| `protocols/` | The user's MCP protocol files (one server per file, or a file with `mcpServers` or `servers`). |
| `protocols.json` | Protocol switches: `{"off": ["name", ...]}`. All protocols are on unless listed. |
| `protocol-cache.json` | Each external MCP server's last tool listing, instructions, name and time, keyed by server and checked against its configuration key. |
| `protocol-logs/` | Stderr logs of stdio MCP servers, one `<name>.log` per server, from its newest run. |
| `checks/<conversation id>/` | The checker's checks (`agent::checker`): `list.json`, an array of `Record` (when, model, cost, outcome, error), and an `Exchange` (what was sent, thinking, reply) each in `<ms>.json.gz`. |
| `code-mode/` | One `<conversation id>.json` per Code Mode conversation with its saved JavaScript REPL context. |
| `swarms/` | One folder per swarm, named after the coordinator's conversation id, with `board.jsonl` and `roster.json`. |
| `quick-handoff/` | Copies of long Quick messages uploaded to Quick in files, kept three days. |
| `quick.json` | Quick logins (one login or a list of logins, with ids). |
| `quick-plain-threads.json` | Thread keys (`account|thread`) of Quick threads that started before Oak used incognito threads and cannot switch to it. |
| `accounts.json` | Claude accounts and sign-ins. |
| `codex.json`, `antigravity.json` | Codex and Google Antigravity logins. |
| `openrouter.json`, `nodeclub.json`, `refuseless.json`, `musecode.json`, `aistudio.json`, `local.json` | Provider API keys and local-provider configuration (`src/provider.rs` keys and `src/local.rs`). |
| `freebuff.json`, `freebuff-device.json`, `freebuff-device-key.json`, `freebuff-instance.json` | Freebuff login, device authorization, device key and the stable `cli:<uuid>` instance id reused across runs. |
| `peers.json` | This computer's key for [other computers](computers.md), and what the connected ones said of themselves last. Owner-only. |
| `gateway.json` | Model gateway configuration: `port` (default 47801), bearer `token` and `in_app`. Written with private permissions when created or repaired. |
| `model-relay.json` | The running model relay's process id, port and token (`src/route.rs`). Owner-only; stale once the relay stops. |
| `models.json` | Cached model lists, output limits, context windows, effort levels and thinking-off capabilities (`src/api/models.rs`). |
| `antigravity-models.json` | Cached Antigravity model catalog (`src/antigravity/catalog.rs`). |
| `seats.json` | The account each conversation is seated on, by provider and conversation id, with when its cache was last used and its TTL (`src/rotation.rs`). |
| `desktop-control.token` | Linux: the RemoteDesktop portal's single-use restore token, owner-only (`src/window_linux.rs`). |
| `window.json` | Normal window size, position, scale and maximized state (`src/geometry.rs`). |
| `wallpapers/` | Images offered by Settings → Wallpaper, in addition to Oak's built-in forest (`src/wallpaper.rs`). |
| `browser/`, `browser-profiles/` | Chromium profiles: one folder per conversation and named shared profiles (`src/browser/state.rs`). |
| `browser-private/`, `browser-extension/` | Isolated profiles for plugin pages, discarded when the page closes (`src/browser.rs`), and the extension files written from Home's Protocols tab. |
| `notify.json` | The key `oak --notify` sends notifications to this computer's phones with, and the command center it is for (`src/remote/notify.rs`). Owner-only. |
| `ghidra-cache/` | `oak-bin ghidra`'s analyses, one folder per binary (by hash). Each run deletes those used longest ago beyond 2 GB, but none used in the last hour |
| `bin/` | The bundled ripgrep (`rg` or `rg.exe`), the `oak-size`/`oakdu` wrappers around `oak --size`, `oak-notify` around `oak --notify`, `oak-bin` around `oak --bin` and `lspctl` around `oak --lspctl` (`src/toolbin.rs`), first on the `PATH` of agent commands. |
| `tasks/` | Task records, the taskbar widget manifest and legacy holder file. |
| `task-output/` | Logs and exit-code files of commands and background tasks. |
| `tray/` | The widget's copy of the executable (`Oak tasks.exe`), feature font files and `promoted` marker. |
| `usage.jsonl` | One JSON record per reply: tokens, cost, limits and cache diagnostics. |
| `crash.log` | Panics and crash log entries (GPU loss, failed background saves). |
| `startup.log` | Startup timing, written when the first frame reaches the screen. |
| `frame.log` | Window frame diagnostics, only with `OAK_FRAME_LOG`. |

`auth.json` was the single Claude sign-in before multi-account support. On start, when `accounts.json` does not exist and `auth.json` exists, the sign-in is moved into `accounts.json` and `auth.json` is deleted (`api::load_auth`). Login and token files are written privately; see [Atomic writes](#atomic-writes).

### Settings

`settings.json` holds a `store::Settings` object. Fields and defaults (from `store::Settings::default`):

| Field | Default | Meaning |
| --- | --- | --- |
| `theme` | `"oak"` | Theme id (`"oak"`, `"workbench"`, `"antigravity"`, `"glass"` or a plugin's). |
| `font` | `"plex"` | Interface font id (`"plex"`, `"niphra"` or a plugin's). |
| `look` | `0` | The version of the Oak look the file was moved to (`Settings::take_look`); `1` once moved, so picking Oak Classic later sticks. |
| `pins` | `[]` | Conversation ids by slot on Home. An empty string leaves that slot open; trailing empty slots are omitted. An older dense list fills the first slots in its original order. |
| `chat_icons` | `{}` | Pixel icons picked for conversations, by id. |
| `plugin_icons` | `{}` | Pixel icons picked for plugins, by plugin id. |
| `split_views` | `[]` | The split views (Oak look): columns, each with its share of the width and its panes (a conversation and its share of the height). |
| `side_width`, `side_shut`, `side_folders` | `240`, `false`, `false` | The Oak look's sidebar: width, hidden, showing the user's folders. |
| `top_bar`, `top_bar_max` | `false`, `false` | Sidebar when `top_bar` is false; otherwise title-bar navigation. `top_bar_max` opts into the right-hand summary (`src/workbench_info.rs`); without it, use the top-left session box (`src/workbench_top.rs`). |
| `title_spot` | `"right"` | On trial: where the title bar's plugin widget sits: `right`, `center`, or `grove` (right, with the grove in the center). |
| `chat_folders` | `[]` | Those folders (`ChatFolder`): `name`, `chats` (conversation ids) and `shut`. |
| `remote` | `false` | [Remote control](remote.md). |
| `remote_id` | `""` | This computer's id to the command center, made when Remote control is first turned on. |
| `remote_apart` | `true` | Phone conversations are listed apart. |
| `peers` | `true` | [Other computers](computers.md) on the command center see this one, and it them. |
| `temporary` | `[]` | Conversations that are deleted when their tab closes. |
| `spinner` | `""` | What turns while a conversation works: `""`, `"pi"`, `"oak"` or `"logo"`. |
| `snow` | `true` | Snow on the Oak look's New tabs. |
| `festive` | `true` | Holiday decorations on the Oak look's pages, shown from December 1 to January 6. |
| `dictation_model`, `dictation_language`, `dictation_no_fillers` | `""`, `""`, `false` | Dictation in the Oak look: Hex's model (or `"claude"`: Anthropic) and language, and leaving out "um". |
| `session_info`, `info_width` | `false`, `340` | Session info is open beside conversations in Sidebar or Top bar, and the session panel's width in all three Oak layouts. Top bar (Max) switches between its summary and inspector in memory. |
| `normal_compaction` | `false` | Compaction waits until the context is nearly full (`rolling::normal`). |
| `folder` | `""` | Last chosen working folder. |
| `provider`, `model`, `effort` | unset / `""` / `"medium"` | Model choices for new conversations. |
| `role` | `""` | System prompt role id for new conversations. |
| `custom_prompts` | `[]` | User-created prompt presets, copied into conversations at creation. |
| `extra_instructions`, `extra_instructions_on` | `""`, `false` | Text for the end of every system prompt, and whether it goes there. |
| `checker` | off, `every_s` 120 | The checker of new conversations: whether it is on, its provider, model and interval in seconds. |
| `tool_policy` | default | Default Allowed tools for new folder conversations. |
| `rolling` | `true` | Smart context on for new conversations. |
| `roll_trigger`, `roll_keep`, `roll_recent` | `120000`, `40000`, default recent value | Smart context trigger, kept tail and recent tool-output size, in tokens. |
| `quick_trigger` | `0` | Quick compaction trigger; `0` means use `roll_trigger`. |
| `local_summarizer` | `"local"` | Who writes summaries for local models. |
| `cache` | `"auto"` | Prompt cache lifetime (`"auto"`, `"5m"` or `"1h"`). |
| `threads` | `false` | Server-side threads. |
| `keep_alive` | `true` | Reread an idle Claude conversation's cache before it expires. |
| `cache_diagnostics` | `true` | Log Claude cache diagnostics to `usage.jsonl`. |
| `fast_browsing` | `false` | Experimental BROWSER `act` mode. |
| `rotation` | `true` | Account rotation. |
| `zoom` | `1.0` | Interface zoom factor. |
| `click_zoom` | `false` | Image viewer click-to-zoom instead of wheel zoom. |
| `touchpad_speed` | `3.0` | Linux touchpad scroll multiplier. |
| `tabs` | `[]` | Open tabs, by conversation id or tab key, in order. |
| `notes_alert` | `true` | Remind the model to prune notes past 85% of the limit. |
| `notes_limit` | `agent::DEFAULT_NOTES_LIMIT` | Hard limit on session notes in tokens. |
| `title_model` | first OpenRouter title choice | OpenRouter model that names conversations. |
| `or_routing` | `"balanced"` | OpenRouter provider routing choice. |
| `model_route` | `""` | How model requests leave the machine: `""` default route, `"mullvad"`, or `"if:<interface>"`. |
| `or_models` | `[]` | Extra OpenRouter models added to the picker. |
| `paused_on_close` | `[]` | Conversations paused because Oak closed while they worked; offered once for resume at the next start. |
| `scratch_clear` | `0` | Idle scratchpad clearing age in seconds; `0` means never. |
| `chat_sort` | `""` | Home conversation sort (`""` latest message, `"folder"` by working folder path, `"scratchpad"` largest scratchpad first). Kept as a string so an unknown value does not break the file. |
| `wallpaper` | `""` | Chosen wallpaper file name, or empty for the built-in forest. |
| `mix_provider`, `mix_model`, `mix_effort`, `mix_max_help` | unset / `""` / `"medium"` / `3` | Defaults for a new Mix conversation: executor provider, model, effort and help limit (`0` unlimited). |

`#[serde(default)]` on the struct fills missing fields with defaults, so older files load. Unknown fields are ignored. `load_settings` also migrates the old `oak` field: when `theme` is empty, `oak: false` becomes `"claude"` and anything else becomes `"oak"`; the old field is not saved again. A file that fails to parse is renamed to `settings.json.unreadable` and defaults are used, so the next save does not overwrite it. `save_settings` writes the whole object with `write_json`; errors are ignored.

## Conversation files

Each conversation is a JSON object serialized from `store::Conversation`. The file name (`Conversation::file_name`) is built from the working folder's base name and the first 50 characters of the title, cleaned for Windows file names, joined with `" - "`, then ` - <id>.json`. If both parts are empty, the name is `<id>.json`. Cleaning replaces control characters and `< > : " / \ | ? *` with spaces, collapses whitespace to one line, and trims leading and trailing dots and spaces. A conversation that gets a real title is saved under the new name; the old file is removed after the new one is written. If a file name is too long or empty fallback applies, the id keeps the file identifiable. If two files with the same id exist at start (Oak stopped between writing a new name and deleting the old), the one with the newer modification time is kept and the other is deleted.

Top-level fields include:

- Identity and setup: `id`, `title`, `folder`, `provider`, `model`, `effort`, `fallbacks`, `checker` (on, provider, model, `every_s`), `checked` (how many messages the last check read, the violation in force, why the last check failed), `role`, `custom_prompt`, `tool_policy`, `chat`, `code_mode`, `mini_swe`, `mix`, `phone`, `scratch`, `titled`, `last_message_at`. `external` is present only for `oak-worker` conversations and stores the CLI turn count, last status, elapsed seconds and last tool name. `peer` is present for a conversation that runs on another computer, `from` for one another computer started here ([Other computers](computers.md)).
- Transcript and prefix: `messages`, `format`, `prefix`, `rolling`, `cache`, `memory`, `earlier`.
- Goals, notes and progress: `goal`, `goal_justification`, `goal_finished`, `goal_endless`, `goal_paused`, `pending_ask`, `notes`, `next_note_id`, `heartbeats`, `next_heartbeat_id`, `meters`, `next_meter_id`, `progress_at`, `progress`, `marks`.
- Relations and orchestration: `parent`, `agent_id`, `side_chat_of`, `spawner`, `swarm`, `agents`, `next_agent_id`, `advisor`, `is_advisor`, `inbox`, `held`, `quiet` (the ends of tasks the user stopped, for the next request), `task_waits`.
- Usage, wait and legacy state: `limit_wait`, `spent`, `tokens`, `agent_tokens`, `served_by`, `paused`, `pause_queued`, `stopped` (the pause is Stop's), `next_task_id`, `quick_session`, `agy`; `ask_request` and `ask_granted` are read once to retire old `REQUEST_ASK` states and never saved; `deleted` is skipped and only stops a winding-down worker from writing a deleted conversation.

Optional fields use `skip_serializing_if` and `#[serde(default)]` so files stay small and old files load. A missing `format` means format 0 (Anthropic Messages format); `Conversation::upgrade` converts it to the current Oak format (`oak::FORMAT` is 2) and sets `provider` from the model when missing. Before the first upgrade, a copy of the old file is saved under `conversations-backup-anthropic/` (once; an existing backup is never overwritten).

### Messages and blocks

`messages` is an array of messages in the Oak format: `{"role": "user"|"assistant", "content": [block, ...]}`. Blocks are `text`, `image`, `document`, `reasoning`, `tool_call` and `tool_result`. Internal keys start with `_oak_` and are stripped before a request leaves (`oak::clean`): `_oak_at` records arrival time; `image` blocks name a `blob` file and `_oak_size` instead of base64 `data`; `reasoning` blocks keep `by` (provider), `sig` (signature, not sent to another provider), `redacted` and optional token counts; `tool_result` blocks carry `call_id`, `is_error` and content. `_oak_image_copy` marks an image copy note, and other `_oak_` keys mark internal state such as a Quick snippet call or provider-native call mapping. `marks` on the conversation are transcript lines for the user only, never sent; each has a time, kind, text and what the model was sent with it.

The stored transcript is append-only in normal use. Smart context, reverts and clearing change what requests send, not the saved history, except that reverting removes trailing messages and an upgrade rewrites the file once. See [agent-runtime.md](agent-runtime.md) for request construction and summary state.

## Lazy loading and saving

### Loading at start

`src/lib.rs` starts plugin loading on a background thread (after `gpu::init`, which must run before any thread); once the plugins are loaded that thread calls `preload()`, beside the window and graphics setup. `preload()` calls `store::load_conversations_then`, then `tasks::open_all` for every conversation id; `App::new` joins the plugin thread with `plugins::wait_loaded` and takes the result with `take_preloaded`. Loading reads files on all available cores, largest first, and records startup notes. Conversations without a task record file get an empty `Tasks` without trying to open a missing file.

`conversations/index.bin` is a cache, not the source of truth. It has magic `OAKINDEX3\n`, the rewriter key it was made under (`rewrites::key`), and per file: name, size, modification time in nanoseconds, metadata without messages and without the lazy fields (`marks`, `earlier`, `prefix`), each message's byte range, each lazy field's byte range in the conversation file, and the first indices for lost calls and pending rewrites. A file matching the index by size and time is not read again; its metadata, ranges and look results come from the index. Missing or mismatched files are read normally. The index is rewritten in the background after a start that read any file or whose entry count changed, and ignored if the key or magic differs. Duplicate ids are resolved as described above. Renamed or upgraded files are saved before loading returns.

The large metadata fields `marks`, `earlier` and `prefix` are `store::Lazy`: reading a conversation file (or its index entry) keeps only their byte ranges; the value is parsed from the conversation file the first time it is looked at and held from then on. The ranges are tied to the conversation's `Messages::Disk`; if another copy of the conversation wrote the file first (`Disk::lost`) the field is found again by its top-level name. Saving serializes the fields, reading them first; a field that can't be read makes the save fail instead of writing an empty one. Unit tests share one conversations folder and so read the fields eagerly (`FORCE_LAZY` lets `heavy_fields_are_read_on_demand` exercise the lazy path).

Pictures still stored as inline data in a conversation file (format 2 or newer) are moved to `images/` while that file is read and the file is written again once without the data.

### Reading messages on demand

`store::Messages` keeps only the last messages in memory when a conversation is first looked at:

- A window starts at least 60 messages (`WINDOW_MIN`), extends back while its bytes are at most 1.5 MB and its count at most 400 (`WINDOW_MAX`), and never starts on a user message that contains only tool results (`results_only`); that message is read with the call before it.
- Messages before the window are `Null` slots in memory and are read from their byte ranges when needed: scrolling near them (`chat_view::read_back`), loading a conversation's earlier part, or building a request from the summary cut. `load_from(i)`, `load_earlier()` and `load_all()` do this; `read_range` and `each_on_disk` read parts without holding them.
- `agent::forget_messages` lets messages go when the conversation is not busy: after ten minutes without being shown (`SHOWN_HOLD` is 600 seconds), all messages are unloaded if the file holds them as saved; otherwise messages well above the current view are dropped, never between a call and its results. A conversation at work is never unloaded.
- `Messages::snapshot` copies messages for a fork without reading unheld ones: it keeps held messages, opens the file and records the ranges of the rest. This keeps the conversation lock short.

Changing a message loads it and the messages after it (`Messages::changed`) and externalizes inline pictures from the first changed position onward. `forget_before` and `unload` act only when the file matches memory and all queued saves are written.

### Saving

`Conversation::save()` queues a save and returns; a single background thread named `conversation writer` writes queued saves in order. The save data is built before queueing:

- Everything except `messages` is serialized normally.
- `Messages::entries` returns only messages changed since the last save (`Entry::Bytes`, with any inline images externalized first) and `Entry::Disk(i)` for messages that are still identical to the file.
- The writer copies runs of unchanged messages from the old file and writes changed messages between the serialized prefix and suffix, producing `<id>.tmp` in `conversations/`. It flushes, renames the temporary file over the target, updates the message ranges and written save sequence, and removes the old file when the conversation was renamed.
- If several saves of one conversation wait together, only the newest is written, carrying changed entries from earlier ones. A failed write keeps its data and carries it into the next save; the error goes to stderr.
- Other in-memory copies of the conversation (side chats or forks) lose their disk ranges when one copy writes the file (`Disk::lost`); they reload before copying from disk.
- `store::flush()` waits until every queued save is on disk; shutdown and conversation removal call it first.

`store::remove_conversation(id)` flushes, deletes the conversation file, releases a Freebuff session if the conversation used a Freebuff model, removes its Code Mode snapshot, deletes its checks and its swarm folder and has its [pictures](#content-addressed-blobs) no other conversation uses deleted. Deleting from the UI also stops the conversation, closes tabs and drafts, kills its tasks (`Tasks::forget`), removes its browser profile and ends its hidden-desktop apps and private Blender instance (`src/conversations.rs`). Deleting a conversation also deletes its subagents and side chats.

## Images

### Content-addressed blobs

`src/blobs.rs` stores pictures once per distinct byte content:

- `blobs::externalize` moves a standard-base64 `data` field of an `image` block (and images inside tool results) to `images/<sha256>.<ext>`. Only media types `image/png`, `image/jpeg`, `image/gif` and `image/webp` get an extension, and only data that decodes and re-encodes with standard padded base64 to the exact same string is moved, so a request sends byte-for-byte what it sent before. Data that fails either check stays inline.
- The block loses `data`, gains `blob` and, when the image dimensions can be read, `_oak_size: [width, height]`. The same picture in several messages or conversations shares one file. The file is written with `write_atomic_unsynced` only if it is missing or has a different length.
- `blobs::inline` puts data back before a request goes out (`api::stream`) and removes `blob` and `_oak_size`. A block whose file is gone, lacks both `data` and `blob`, or names an invalid blob becomes a text block reading `[A picture that is no longer on disk]`, never a null or a bad image block.
- `blobs::path` accepts only a 64-character hex hash followed by `png`, `jpg`, `gif` or `webp`, so a conversation file cannot name a path outside `images/`.
- `store::remove_conversation` hands the names in the deleted file to `blobs::forget`, whose background thread deletes those no other conversation names (`clean_up`): neither the messages running conversations hold (`agent::pictures_held`) nor any conversation file (`store::pictures_on_disk`, which finds `"blob"` fields without parsing). Only pictures the deleted conversations named are considered, so files orphaned otherwise (a reverted message, a deletion before this existed) stay.
- When the conversations can't all be read, another is deleted meanwhile or a file can't be removed, nothing in doubt goes and the cleanup tries again every half second for a minute; what is left waits for the next deletion while Oak runs. A name that goes into a message during a cleanup is kept (`touch`). Code that copies messages out of a conversation holds `blobs::hold()` until the copy is saved or in a session (`fork::make`, `peer::take_entry`). A revert puts the picture's data in the message box, not its file's name (`blobs::with_data`).

### Temporary image copies

When a user sends images in a message, `images::with_copies` runs once as the message joins the queue (including queued messages). For each image block it writes a copy to `image-temp/image-<ms>-<pid>-<n>.<ext>`, inserts a text block after it marked `_oak_image_copy`, and gives its path to the model as `[image saved at <path>, deleted in 1 minute: copy it to your scratchpad to keep it]`. Each copy is deleted by a timer after 60 seconds (`COPY_LIFE`); copies left by a closed Oak are swept at the next start (`images::sweep_copies`).

## Scratchpads

`src/agent/prompt.rs` and `src/scratch.rs` manage per-session scratchpads:

- A scratchpad is `.oak/tmp/tempN` in the conversation's working folder (`.oak\.gitignore` on Windows). `N` starts at 0 and is one past the highest `tempN` already present; a deleted pad is made again when needed. The conversation stores its pad name in `scratch`; after a `CD` the name can be the pad's full path in the previous folder.
- `.oak/.gitignore` is written with `tmp/` when missing, keeping scratchpads out of git. If the working folder cannot hold the pad, a folder under the system temp folder (`oak/<conversation id>`) stands in.
- Settings → Scratchpads offers clearing ages `Never` (0 seconds), `1 hour`, `12 hours`, `1 day`, `7 days` and `1 month` (`scratch::AGES`). A background thread runs once 30 seconds after start and then every ten minutes; it empties pads whose age exceeds `scratch_clear`.
- A pad's age is the later of its owning conversation's last message and the newest file in the pad, so a pad a background task writes to stays young. A `tempN` folder no conversation claims goes by its files alone. Sizes are measured by the parallel scanner in `src/disksize.rs` (`measure_many`, one pool for all pads); it reads each folder once and counts links without following them.
- A pad is never cleared automatically while one of its conversations is at work or has a background task running. Side chats share their source conversation's pad. Links are counted, not followed.
- `scratch::clear` empties the folder and keeps the folder itself; files in use may remain. Deletion runs in parallel across entries and pads, removes emptied subfolders, and republishes progress in `ClearStatus` (bytes and files freed of the totals measured first, pads done, current folder, and the conversation for a single clear) through `clearing()`; Settings and Home show it while clearing. A scan reports bytes and owners for Settings and the session box, and a rescan after clearing repaints through the last UI context. Clearing one conversation is `clear_conversation`.

Private Blender instances keep their runtime files in the conversation's scratchpad (`blender-runtime`, `blender-user`), not in the data folder.

## Background tasks and the taskbar widget

`src/tasks.rs` persists background tasks per conversation so they survive restarts.

- Each conversation's records are in `tasks/<name>.json`, where `<name>` is the conversation id with characters outside ASCII letters, digits, `-` and `_` replaced by `_`. The file is `Saved { saved_ms, tasks: [Record] }`. A `Record` has the task id, command, summary, start and end times, exit code, note, read cursor, process id, Windows job name and held handle, log/exit/script paths, removed flag and detached flag.
- Records are saved when tasks are added, finish or are removed, and at shutdown (`tasks::close_all`). Ended tasks and their output are kept for 7 days (`KEEP_ENDED_MS`); older records are dropped when the file loads, and a sweep removes output files older than that plus one day.
- Commands run through `bash` (Git for Windows' MSYS bash on Windows, the system's bash elsewhere). Each command is written to a script in the system temp folder (`oak-cmd-<pid>-<ms>-<n>.sh`) with `trap 'echo $? > "$OAK_EXIT_FILE"' EXIT`; its stdout and stderr share one file in `task-output/` (`oak-cmd-<pid>-<ms>-<n>.log`) and its exit code goes to the matching `.exit` file. On Windows the command runs in a job object named `Local\oak-task-<name>`; on Unix bash leads its own process group.
- On start, `tasks::open_all` opens every conversation's records. A running task is revived: Oak checks whether the same process is alive (pid and start time; on Unix also the script name in `/proc/<pid>/cmdline`), reopens its job on Windows, reads output from where it stopped and watches it again. If it ended while Oak was closed, the exit file supplies the code; otherwise it gets code 137 with the note `was stopped when Oak closed`. Revived running tasks are reported to their session so it can tell the model when they end.
- When the user chooses to keep tasks running on close, `tasks::close_all` detaches them, saves the records and returns `Kept` entries. On Windows a detached task gets a handle to its own job from `give_job`, so the named job still kills on close after Oak exits; the next Oak reopens it and closes bash's extra handle (`take_job`). `release_holder` at startup terminates a legacy `--hold-jobs` holder named in `tasks/holder.json`.
- The Windows taskbar widget (`src/tray.rs`) copies the executable to `tray/Oak tasks.exe`, writes `tasks/tray.json` with kept tasks, conversation titles, theme colors and font names, and starts the copy with `--tasks-tray` and `OAK_INSTANCE` removed. It watches each task's bash by pid and start time, reads exit files, shows a count in the notification area and a task list, and closes when Oak starts again or all tasks end. `tray/promoted` records that its icon was moved to the taskbar.

Deleting a conversation calls `Tasks::forget`, which stops its monitors, removes its task output and script files and deletes its `tasks/<name>.json`.

## Window geometry

`src/geometry.rs` saves `window.json` as `Geometry { width, height, x, y, scale, maximized }`:

- Values are the normal, non-maximized window in logical pixels (so interface zoom does not change them), the monitor scale where it was, and whether it was maximized. The default size is 1200×800 and the minimum is 760×480; saved sizes are limited to 16384.
- A state is written only after it has held for one second (`SETTLE`), so intermediate frames of a move, resize or maximize are not saved. A new state often changes within the second and is tracked again. The final state is forced at shutdown with `geometry::save_now`.
- On opening, `geometry::place` fits the window to the monitors: monitors come from Win32 work areas on Windows and RandR monitors on X11; Wayland reports none. If the saved position overlaps no monitor, the position is dropped and the system places the window. A window partly off its monitor is shrunk to fit (never below the minimum) and moved inside, keeping the top-left visible. Invalid or non-finite values fall back to defaults.
- A maximized window keeps its normal geometry and opens maximized; on X11 Oak repeats the maximize request every 200 ms for up to 3 seconds because a window not yet shown can ignore it. Wayland restores only size and maximized state.

## Logs and usage

- `crash.log` is appended by the startup panic hook and `log_crash` for non-panic failures (GPU loss, failed `plugins.json` or `plugin-prefs.json` writes, GPU recovery). Entries have local time, Unix milliseconds, version, commit, pid, thread, message, location and backtrace. The file restarts when larger than 4 MiB.
- `startup.log` is written once per start when the first frame has reached the screen (`src/startup.rs`), replacing the previous file. It lists each startup step with milliseconds since process creation, the step's own duration and cumulative processor time, preceded by the time from process creation to `main`; notes report conversation counts, index reads and task load times. CI collects it in the run summary for the startup timing step.
- `usage.jsonl` gets one JSON record per model reply (`src/usage.rs`, `oak_sdk::usage::Rec`). Records hold the conversation, account, provider, model, tokens (input, cache read/write, output), cost for OpenRouter, plan utilization before the reply and measured value of a percent, cache diagnostics (`miss`, `missed`, `thr`), dropped or mismatched thinking tokens and timestamps. Plugin records from other machines are merged into the same view for the Usage page. Records older than the page's range are dropped in memory; the file is appended.
- `frame.log` is written only when `OAK_FRAME_LOG` is set, one line per resize event with window client edges (`src/window.rs`).

## Imports, migrations, backups and carry-over

The source has no general settings or conversation export/import feature. It does have these explicit migrations and carry-over mechanisms:

- **Format upgrade backup.** Before a conversation in format 0 is upgraded to the Oak format, its original file is copied into `conversations-backup-anthropic/`, beside `conversations/`. An existing backup is kept; the copy is made once.
- **Single-login import.** `auth.json` is imported into `accounts.json` as the first Claude account when `accounts.json` is missing, then `auth.json` is removed.
- **Protocol rename migrations.** The user's files are moved from `mcp/` to `protocols/`, `mcp.json` to `protocols.json`, `mcp-cache.json` to `protocol-cache.json` and `mcp-logs/` to `protocol-logs/` when the new path is missing and the old one exists.
- **File naming migration.** Conversations loaded under an old file name are saved under the current `<folder> - <title> - <id>.json` name and the old file is removed. Covered conversation files are upgraded and renamed once, then flushed before loading returns.
- **Cloud carry-over.** When a cloud session's account reaches its usage limit and a session kit is available, `src/cloud/cloud_carry.rs` writes the event history as text (every message, tool call and result), posts it to the kit's server (`POST /conversations`), and starts a new session on another account. The new session's first message opens with the kit's carry block naming the saved conversation and its `resume` command; user pictures from the old session are attached to it. The old sandbox is not carried; the agent must clone repositories and redo unpushed work.
- **Quick long-message handoff.** A Quick message over `handoff::MESSAGE_MAX` (45,000 bytes) is split into parts sized for one Quick read (`PART_ROOM` is 100,000 serialized characters), uploaded to the thread's workspace before the message, and the message names the files and asks for them to be read. Copies stay in `quick-handoff/` for three days (`KEEP_FOR`). Quick's reads count as catch-up (`quick::is_boot`) and create no new turn; until they are read, the first Oak tool call gets one reminder.
- **Quick thread migration.** `quick-plain-threads.json` remembers threads that began before Oak made threads incognito, so each is retried without incognito only once instead of on every restart.
- **Browser cookie import/export.** The BROWSER tool's cookie actions save cookies to JSON or Netscape `cookies.txt` and load them from JSON, Playwright storage state, browser extension exports or `cookies.txt` (`src/browser/state.rs`). This is profile data managed by the model, not an Oak-wide backup format.

## Where it lives

`src/store.rs` holds the data folder, atomic writes, settings, `Conversation`, lazy `Messages`, the save queue, the index and deletion. `src/blobs.rs` and `src/images.rs` own image files; `src/scratch.rs` scratchpads; `src/instance.rs` the lock files; `src/geometry.rs` `window.json`; `src/tasks.rs` and `src/tray.rs` task records, output and the taskbar manifest; `src/plugins.rs` and `src/plugin_prefs.rs` plugin switches, copies and prefs; `src/mcp.rs` protocol files, switches, cache and logs; `src/swarm.rs` swarm folders; `src/code_mode.rs` REPL snapshots; `src/quick/mod.rs` and `src/quick/handoff.rs` Quick files; `src/browser.rs` and `src/browser/state.rs` browser data. `src/usage.rs`, `src/startup.rs` and `src/lib.rs` write the logs and usage file; `src/cloud/cloud_carry.rs` handles cloud carry-over.

Related docs: [../guide/data-and-privacy.md](../guide/data-and-privacy.md) for the user view of stored data and privacy, [build-and-test.md](build-and-test.md) for CLI modes, [agent-runtime.md](agent-runtime.md) for message and summary semantics, [orchestration.md](orchestration.md) for swarms, side chats and forks, and [providers.md](providers.md) for account files and rotation.
