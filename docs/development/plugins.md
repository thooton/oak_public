# Plugin host internals

Oak's plugin host loads dynamic libraries at startup, exposes one C ABI, and lets plugins add parts to the window and Oak's services. Oak's side of the host includes discovery, copies and reloads, registered parts, the interface, the Rust SDK and the tests; the author-facing guide is [PLUGINS.md](../PLUGINS.md).

## Discovery, loading and reload

`src/plugins.rs` owns discovery and the running set.

### Folders and switches

`dirs()` returns the plugin folders in the order Oak searches them: first every folder named in `OAK_PLUGINS` (separated as `PATH` is), then `plugins` in Oak's data folder, then `plugins` beside the executable. Duplicate folders are removed by canonical path. `libraries()` reads library files from those folders in sorted order per folder, using the platform's `DLL_EXTENSION` (`.dll` on Windows, `.so` on Linux). `OAK_PLUGINS=off` or `0`, or the `--no-plugins` flag (`disable`), makes Oak load and reload no plugins (`none_loaded`).

Switches live in `plugins.json` in Oak's data folder as `{"disabled": [ids]}` (`SwitchFile`, `switch_file`). `enabled(id)` reflects saved switches. `set_enabled(ids, on)` saves changes: when switching on, it recursively adds the ids of found plugins that the requested plugin needs, and when switching off it adds the requested ids; it writes the file atomically and logs failures to `crash.log`. `applied` and `saved` are compared by `pending()` to tell the UI that a reload or restart is needed. A switched-off plugin's library is still opened and described so Home can show its name and version, but its `init` is not called.

`Found` holds each library path, optional `Info`, optional `trouble` text, `disabled` state and a `Stamp` (file length and modified time). `found()` returns the list; `report()` implements `oak --plugins`, printing folders, found libraries and their state, and counts of registered parts. It returns 1 if any found library has trouble.

### Copies and loading

Oak never loads a library from the plugins folder directly. `copy_of` writes a copy into `plugin-copies/` in the data folder under a name made from the file stem and a hash of canonical path, size and modification time, with a numeric suffix when this process already loaded that copy. Copies are written to a `.part` file and renamed into place so no Oak loads a partial copy. If the copy fails to load, `open` falls back to the original file so a library can still find files beside it. `clear_copies` runs on a background thread after a reload and removes copies this process no longer uses and stale part files; on Windows another running Oak may hold a copy open.

`library()` loads with `libloading` and leaks the handle for the life of the process. Libraries are never unloaded: retired plugins' threads may still run inside them and registered parts are borrowed for good. `copy_of` therefore makes a fresh copy when the same file is restarted in one process; loading the same path again would return the same library instance with its statics intact.

`describe` resolves the exported symbol `ENTRY_SYMBOL` (`oak_plugin`), checks the descriptor's size is large enough to reach `init`, reads it through `oak_sdk::abi::read` (so only the fields the plugin's build knows are read), checks `abi == OAK_ABI`, rejects a plugin whose `api` version is greater than `OAK_API_VERSION`, and splits the comma-separated `needs` text into ids. The result is `(Info, init)` or a trouble string. The entry point must return a non-null `const OakPlugin *`.

`load()` runs once, before the window is created; it sets the no-plugins flag when requested and calls `apply(true)`. `reload()` (Home's Plugins tab) calls `apply(false)` and returns `Changes { started, restarted, stopped, failed }`; it does nothing when plugins are disabled or never loaded. `on_disk()` checks the folders at most every `DISK_EVERY` (2 seconds) and returns added, changed and removed library paths for the "Changed on disk" notice. `take_reloaded()` tells the window that a reload changed the theme or font set so it can reapply them.

### Apply algorithm

`apply(first)` runs under the state lock. It reads and applies the saved switches, scans the folders (opening new or changed files, reusing unchanged `Opened` entries), marks empty or duplicate ids as trouble, and keeps disabled plugins in `Found` without wanting them to run. `runnable` is the set of wanted plugins whose `needs` are satisfied by other runnable plugins, looped until stable. A running plugin is kept when its path, stamp and id still match a runnable plugin and it was healthy before; other running plugins are retired in reverse start order, each `Hooks` part gets `exiting()`, and their parts leave the aggregate (the old `Parts` lent to Oak stays valid). A fresh `Parts` copies kept plugins' parts, then new or changed runnable plugins start in dependency order: each `init(&api::TABLE)` runs while `REGISTERING` holds a fresh `Parts`, and the `add_*` functions in `src/plugins/api.rs` collect registrations. Each `SettingsSection` is tagged with the plugin id. A failed `init` gives trouble and appears in `failed`; a plugin with dependencies that did not start gets trouble naming the missing or switched-off ids.

The new running list is stored and all parts are aggregated into a fresh leaked `Box<Parts>` published through the `PARTS` atomic pointer; `parts()` returns it for the process, and a reload replaces it whole. Roles are registered in `src/agent/prompt.rs`, copy cleanup starts, and on a reload Oak saves usage cutoffs when a Claude cutoff changed, calls `started(ctx)` on newly started hooks, triggers `accounts::vault_changed()` in the background when the vault appeared, disappeared or changed and is connected, and sets `RELOADED` so the window reapplies themes and fonts. The returned `Changes` lists started, restarted, stopped and failed plugin names for Home's Plugins tab.

If a plugin panics while running, the Rust SDK catches it at the boundary and calls `plugin_failed`, which records trouble in `Found` ("it stopped: ...") and writes to `crash.log`. The plugin's parts answer nothing afterwards while Oak keeps running. A C plugin that aborts, or any process abort, takes Oak down with it.

## Registered parts and extension points

`src/plugins/parts.rs` wraps each C descriptor as a Rust type whose methods call the plugin's C callbacks or named `call(user, method, args, data, out, out_user)` JSON method. `Calls` handles the common named-call convention: `OAK_CALL_UNKNOWN` means the plugin does not implement the method, a negative return value is an error string, a non-negative value is success with optional output. Oak-side structures convert the answers into its own types. `Parts` is the aggregate of all running plugins' registrations.

### Home, tabs and New screen

- **HomeTab** (`HomeTab`, `OakHomeTab`). Fields are id, label, optional Nerd Font `icon`, `icon_is_text`, `tip`, `order` (default 100; lower first, ties by label), `shown` predicate, and drawing callback. A normal tab appears in Home's left cell beside Conversations and Cloud; `src/home.rs` builds the tab list with `home_tab_looks`, putting Oak's Conversations at order 0 and Cloud at 10, plugin tabs in their order, then Protocols and Plugins (the manager) at the end. A `link` tab sits at the right end of the tab row and opens the tab whose key is its id; a `page` tab (both `OAK_HOME_TAB_LINK` and `OAK_HOME_TAB_PAGE`) opens a full-window page under the tabs row through `Page::Plugin`. `App::plugin_go_page` in `src/plugin_app.rs` only switches to the page when the matching `HomeTab` reports `page()`. `plugin_tab` in `src/home.rs` finds the tab that draws the left cell.
- **TabKind** (`TabKind`, `OakTabKind`). Owns tab keys by a predicate (`owns`), draws the tab page, optionally draws a corner box, and provides the tab's `TabLook` (`title`, `busy`, `icon`, `icon_is_text`) and tab existence through named calls. `composer(key)` says whether the tab has a message box (default true); `send` handles a message sent from it with text and file blocks; `corner` draws its corner. Tab kinds are consulted in `src/tabs.rs`, `src/composer.rs`, `src/session_box.rs`, `src/new_screen.rs` and `src/lib.rs`. Keys a tab kind owns are excluded from local conversation and cloud shortcut handling.
- **NewKind** (`NewKind`, `OakNewKind`). Adds a choice to the New screen with id, label, icon, tip, `heading`, form drawing, and a `start` named call that receives text and files. `src/new_screen.rs` lists these after Oak's Local folder, Chat and Super agent choices and after plugin cloud backends.

### Cloud sessions, themes, fonts, roles and vault

- **CloudBackend** (`CloudBackend`, `OakCloudBackend`) puts another service behind Oak's cloud session engine in `src/cloud.rs`. It supplies id, name, icon and about text, a form, `accounts`, `unavailable`, `note_limit(rid, until)`, `request(rid, Call)` returning a response, and an optional `problem(status)`. Account ids for a plugin backend start with `<backend id>~`, and `Provider::from_rid` routes them back to that backend. `Provider::all` starts with Oak's own provider and appends plugin backends by running order. `src/new_screen.rs` offers each backend as a New screen choice; `src/cloud.rs` runs list, transcript, files and carry-over through the backend.
- **SessionKit** (`SessionKit`, `OakSessionKit`) is keyed by backend id (`""` for Oak's own cloud sessions, or the backend's id). Calls are `ready`, `server` (URL and token), `server_name`, `environment_name`, `setup_script(server)`, `variables(server, token)`, `setup_block`, `cli`, `tags` (pairs for `setup`, `files` and `carry`, defaulting to `Tags::of("oak")`), `notes`, and `raw(method, path, body, timeout)`. `src/cloud.rs` uses it to provision the session's server and setup, pass files, and carry conversations between accounts.
- **ThemeDef** (`ThemeDef`, `OakThemeDef`) supplies id, name, nine palette colors (`bg`, `panel`, `panel2`, `ink`, `ink2`, `ink3`, `ink4`, `accent`, `error`) and `line_alpha` (0 to 255, the opacity of the line color derived from ink). `Theme::from_palette` builds the theme. Settings lists plugin themes with Oak's.
- **FontDef** (`FontDef`, `OakFontDef`) supplies id, name, `faces` (four byte arrays: regular, bold, italic and bold italic, or none when not present) and an optional `fetch` that downloads them. `src/settings.rs` calls `download_font` in the background when a plugin font is first picked; the font data reaches rendering through `src/markdown.rs` and `src/theme.rs`.
- **Role** (`Role`, `OakRole`) is a system prompt preset. After loading or reloading, `src/plugins.rs` calls `agent::prompt::add_roles`, making plugin roles available on the New screen and to conversations. Role registration semantics are in `src/agent/prompt.rs`.
- **Vault** (`Vault`, `OakVault`) is optional and at most one is used (`Parts::vault`). Its named calls are `name`, `connected`, `takes_new`, `failed(error)`, `unreachable(error)`, `cannot_keep(error)`, `list(kind)`, `add(kind, login)`, `remove(kind, id)` and `token(kind, id, refused)`. `src/api/vault.rs` treats a connected plugin vault as the holder of Claude logins and asks it for access tokens so only the vault renews refresh tokens; when a vault appears or changes, account lists synchronize and the other providers' remote logins are cleared or refreshed. Vault errors from `failed`, `unreachable` and `cannot_keep` let UI messages distinguish vault trouble from account trouble.

### Settings pages, gates and hooks

- **SettingsSection** (`SettingsSection`, `OakSettings`) is a block of controls on the plugin's own settings page. `settings_of(id)` returns the plugin's sections sorted by `order`. The gear on a running plugin's row in Home's Plugins tab, or `Settings` in its right-click menu (`src/plugins_view.rs`), calls `App::open_plugin_settings` in `src/settings.rs`, which sets `Page::PluginSettings`. `plugin_settings_page` renders the sections in a Settings-style card with the plugin's name as heading and an X/Escape that returns to the previous page. Sections are titled when there is more than one or the first title differs from the plugin name. They never appear on the main Settings page.
- **Gate** (`Gate`, `OakGate`) provides `shut()` and a drawing callback. `src/lib.rs` checks gates before drawing the normal screen; while a gate reports shut, its screen is shown instead of the app (for example a sign-in wall).
- **Hooks** (`Hooks`, `OakHooks`) has callbacks at Oak's turns:
  - `started` runs once when the window is up or a reload starts the plugin (`plugins::started`).
  - `frame` runs every frame before drawing and gets the `App`.
  - `providers_top` draws at the top of Home's Providers column (`src/home.rs`).
  - `composer_corner` draws in a message box's bottom left corner above Oak's Settings link, one row high, at the width of that corner (`composer_corner` in `src/plugins.rs`; `ROW_H` 22 points with a 6-point gap). Space is added only when the hook actually drew a widget or painted something.
  - `home_scene` draws over Home's wallpaper under its menu every frame Home is shown; `ui` is the whole page, and a plugin can request repaints to animate it (`src/home.rs`).
  - `chat_scene` draws over an open local conversation's transcript, clipped to the transcript view, in `src/chat_view.rs` and `src/lib.rs`. `App::chat_scene` supplies the transcript view description: the view rectangle, overlapping boxes, body text size, visible units with their positions, and text rows. It is not used for plugin tab kinds or cloud sessions.
  - `composer_button` draws one button inside a message box's top right corner in a `BOX_BUTTON` 22-point square with a 4-point gap, placed right to left; the box keeps its text clear. `app_insert_input` puts text into the message box at its cursor, and `input_box` tracks the last message box that drew plugin buttons.
  - `exiting` runs when Oak closes or when a reload retires the plugin. It should stop the plugin's threads and servers because the library stays loaded.
- `begin_frame` in `src/plugins.rs` sets the current frame context and theme for plugin drawing; every callback that draws runs through `api::with_app`, which lends the window to the plugin for the call.

### Rewriters

`Rewriter` (`src/plugins/parts.rs`, implemented against `crate::rewrites::Rewriting`) lets the first registered plugin replace what transcripts show for the model's replies, thinking and notes without changing what the model is sent. Named calls supply `epoch`, `sections(text, done)` (byte ranges of complete thinking sections to rewrite) and `rewrite(text, progress)` (returns the rewrite or an error, plus cost). The plugin's key is kept alive for the process; rewrite state is stored in the block under that `_oak_` key, which is dropped before any request is built.

`src/rewrites.rs` manages the state machine:

- replies are marked `{"id": "..."}` while being rewritten, `{"id", "text"}` when done, and `{"id", "error"}` when failed (the original shows). Responses stream into pending jobs and unfinished rewrites restart after a reload;
- thinking is rewritten section by section as it streams, with a marker `{"parts": [{"id", "start", "end", "text"?, "error"?}, ...]}`; a finished section's rewrite can wait for the reply to join the conversation;
- notes store a rewrite alongside the note and drop it when the note changes; the notes the model sees stay original;
- moving `epoch` discards rewrites made under the earlier epoch so they are made again when next shown;
- the rewriter's capability bits select replies, thinking and notes; "No drafts" also hides "Drafted a message" rows so a marked block shows only its rewrite or the original on failure.

Transcript display of rewrites is in `src/chat_view.rs`; the user-visible behavior is described in [the conversations guide](../guide/conversations.md).

### Composer box and model providers

- **ComposerBox** (`ComposerBox`, `OakComposerBox`) is the first registered box drawn beside the message box. `src/composer.rs` puts it in the layout left of the message box buttons, framed like smart context and the same height, and gives the row room only while one is registered; the narrow layout drops it before smart context. It is used for switches that affect every conversation.
- **ModelProvider** (`Provider` in `src/plugins/parts.rs`, `ModelProvider` in `sdk/src/plugin.rs`, `OakProvider` in the ABI) serves models for normal conversations. The plugin supplies `models`, `logo` and `stream(request, event)`. `src/provided.rs` assigns model ids `plugin:<provider>/<model>`; missing context and max output default to 32,000 and 8,000; effort ids are filtered to Oak's known effort levels. The request is JSON: model, system prompt, Oak messages, tools, effort, thinking, max tokens, purpose, conversation and folder. Events are JSON objects for text, thinking, tool calls, retry, usage and stop. Oak runs returned tool calls as it does for any provider. Plugin model conversations receive the basic local-model tools and are limited to normal conversations, not chats, Code Mode or subagents. Only the first provider per id is kept. A reply failure containing `provider::TOO_LONG` (`"prompt is too long"`) triggers Oak's summarize-and-retry path in `src/agent.rs`.

### Claude subscription cutoffs

`add_claude_usage_cutoff(five_hour, weekly)` (interface version 18) accepts inclusive percentages greater than 0 and at most 100. `Parts::add_claude_usage_cutoff` keeps the lowest value for each window across all plugins (`UsageCutoff::tighten`). `src/api/limits.rs` reads that cutoff when deciding whether a Claude login may serve a model request. Changes take effect while the plugin is loaded and are saved by the reload path.

## Plugin window API

`src/plugin_app.rs` implements the `app_*` functions of the C table. `App` exists only during a plugin callback; `api::with_app` lends `&mut App` to one call at a time, and `app()` returns none when no call holds it or when a nested call (for example Oak drawing a plugin-supplied transcript) is using it. The window methods implemented there include:

- navigation and tabs: current theme via `api::begin_frame`, `open`, `close_tabs` (also dropping closed tabs from the reopen list), `shown`, `go_home`, `go_new`, `go_settings`, `go_page` for a Home tab page, and starting the New screen with a kind or cloud backend;
- message box and files: `hint`, reading and changing `input`, `attachments`, `take_files` and `pick_files` for pasted, dropped or chosen files, and `insert_input` at the cursor;
- conversation listing and control: `conversations` (local conversations, excluding side chats and subagents), `activity` (page, Home menu and corner rectangles, window state, task count, per-conversation phase and status), `session`, `set_model`, `send`, `interrupt`, `resume`, and `start_conversation` from a `NewConversation` (custom folder, model, provider, effort, role, chat flag, or the New screen defaults);
- embedded views: `transcript` draws a plugin `Chat` through `chat_view::read_only_view` using the conversation transcript renderer, `cloud_list` draws a plugin backend's Cloud list, and `chat_scene` supplies transcript geometry during a `chat_scene` hook;
- sign-in and browsers: `start_sign_in` for `claude`, `codex`, `antigravity`, `freebuff` and `quick` returns the authorization URL without opening a browser or touching the clipboard, and `sign_in_form` draws the pending form. `private_browser` draws a user-operated browser on a Home plugin page (HTTPS URL without credentials, temporary profile, closed when the page changes; the plugin receives no pixels or input). `open_background_browser` creates a `browser::automation::Lease` owned by the current plugin page; `background_browser_view` draws it or a detached session read-only; `background_browser_live_view` hands a session opened through `oak_sdk::browser::open` to the user for interaction. `src/lib.rs` drops page-owned private and background sessions when the page changes, and `src/browser/automation.rs` validates HTTPS URLs and optional proxies and isolates the temporary profiles.

`src/plugin_app.rs` also adapts a `Chat` from `sdk::chat` into Oak's `Conversation` and synthetic `Live` state for drawing, and converts Oak's `Conversation` and `Live` state into `sdk::host::Session` for `session()`. `Host` services in `src/plugins.rs` include HTTP through Oak's client (`http`, `http_client`, streamed `Response` handles), the data folder, private-file writes, repaint requests, usage log access, cloud accounts and naming, image and file blocks, `model_stream`, the shared blackboard (`shared`, `share`) and plugin prefs.

## C ABI and versioning

`sdk/src/abi.rs` is the single declaration of the interface. `OAK_ABI` is 1 and only changes if the interface is broken, which is never intended. `OAK_API_VERSION` counts up when functions are appended to the table at its end; the current version is 20. `ENTRY_SYMBOL` is `oak_plugin`. `OakPlugin` starts with `size`, `abi`, `api`, reserved fields, five `OakStr` texts and `init`. `OakApi` is the function-pointer table. Array entries gained by appending functions are generated by the `table::<Host>()` macro from the declared `FUNCTIONS`; `src/plugins/api.rs` implements the host side as `Oak` and passes `TABLE` to `init`.

Interface rules:

- Only C data crosses: integers, floats, `OakStr` (UTF-8 bytes with length, borrowed for the call), `OakBytes`, `OakRect`, colors as `0xRRGGBBAA`, opaque handles, ids as `u64`, and callbacks with a `user` pointer. Structured data such as accounts, logins, requests, replies and tool calls is JSON text or JSON event strings. Variable text and bytes returned by Oak go through an `OakSink`.
- `OakStr`, `OakBytes`, `OakRect` and `OakResponse` are fixed and never change. Every other struct starts with `size: u32` and is all zeroes by default, so fields can be appended at the end. `abi::read` copies at most the smaller of the maker's size and this build's size, leaving missing fields zero; `abi::write` fills only the room the receiver declares. Structs that can grow are held by pointer, never by value. `structs_that_grow_are_held_by_pointer` enforces this.
- Callbacks are kept for the plugin's life; strings Oak keeps are copied. Callbacks named in descriptors include drawing bodies, key predicates, sinks and event emitters. A callback returning `bool` can stop an event stream.
- Threads: functions that take an `OakUi` and those named `ui_`, `paint_`, `input_`, `app_`, `oak_`, `window`, `texture_` work on the UI thread inside an Oak callback. The rest work from any thread.
- `sdk/include/oak_plugin.h` is generated by `abi::header()` and must match `abi.rs` (`the_header_is_current`). `sdk/abi/1.txt` through `sdk/abi/20.txt` record each version's shape through `abi::shape()`; `no_version_breaks_an_earlier_one` checks that the newest matches and every earlier version can grow into it, and `what_breaks_a_plugin_is_caught` documents what counts as a break: a moved, removed or changed function, a field added before the end or with another type, growth of a fixed struct, a changed callback or constant, or a changed `abi`. `the_table_starts_as_version_1_did` pins the first four table entries and the table layout. `structs_cross_between_builds_of_different_sizes` tests reading older and newer structs.
- To add to the interface: append functions and fields, increment `OAK_API_VERSION`, then run `OAK_WRITE_HEADER=1 OAK_WRITE_ABI=1 cargo test -p oak-sdk`.

Version milestones visible in the ABI and SDK comments include: version 7 for `activity` and `chat_scene`; version 8 for the view components; version 9 for `model_stream`, composer boxes and rewriters; version 10 for plugin model providers; version 11 for `insert_input` and `composer_button`; version 12 for sign-in calls; version 13 for `private_browser`; version 14 for `open_background_browser`; version 15 for `background_browser_view`; version 16 for `oak_sdk::browser::open` and background Quick sign-in; version 17 for `background_browser_live_view`; version 18 for Claude usage cutoffs; version 19 for the background browser proxy; and version 20 for `Host::agent_models`.

## Rust SDK and C helpers

`oak-sdk` (`sdk/src/lib.rs`) wraps the table for Rust plugins. Modules:

- `abi` is the interface declaration. `rt` holds the API pointer, text/bytes conversion, panic guard and plugin entry registration. A Rust panic at a boundary is caught and rethrown through the plugin's own frames where Oak called through an inner closure, and is stopped at the outer entry, where Oak gets `plugin_failed`; `DEAD` makes later calls return nothing. `export_plugin!` in `plugin` builds the descriptor and sets up the entry symbol.
- `plugin` declares the author traits (`Plugin`, `HomeTab`, `TabKind`, `NewKind`, `CloudBackend`, `SessionKit`, `ThemeDef`, `FontDef`, `Role`, `Vault`, `SettingsSection`, `Gate`, `Hooks`, `Rewriter`, `ComposerBox`, `ModelProvider`) and `Registrar`, which converts each trait object into the C descriptors and callbacks. `Info` carries id, name, version, about and `needs`; `TabLook`, `Tags` and `Rewrites` are shared value types.
- `egui` provides an egui-shaped drawing API (`Ui`, `RichText`, `Button`, `TextEdit`, `Frame`, `ScrollArea`, `Grid`, `ComboBox`, `Window`, `Area`, `Painter`, `Response`, and the rest of what Oak's own screens use). Each call goes through the table to Oak, which draws with its own egui. Geometry and color types come from `emath` and `ecolor`. Widget ids hash to the same `u64` on both sides, so a `Response` id can be passed to `Memory::request_focus`; each plugin keeps its per-id state in its own maps. The SDK does not cover custom fonts, `LayoutJob`, meshes or custom shaders.
- `view` has Oak's own components as builders: `Page`, `Heading`, `Section`, `Card`, `Action`, `Badge`, `Item`, `Field`, `Toggle`, `setting`, `Choice`, `Slider`, `Progress`, `Notice`, `Empty`, `Stat`, `Table`, `columns`, `toast`, and `Look` for per-component or scoped color and size overrides. It also provides `State<T>` (a static value initialized lazily), `Stored<T>` (serde JSON kept in plugin prefs under the plugin id) and `Job<T>` (work on a thread whose result is collected while drawing and whose panic is reported as an error). `src/view.rs` is Oak's implementation of the same components for its own pages and the C component functions.
- `host` defines `Host` (Oak's services from any thread), `App` (the window during drawing), `Request` and `Response` for HTTP, `NewConversation`, `Conversation`, `Session`, `Activity`, `Attached` and related data types. `Host::agent_models` returns id, name, provider display name, provider id and effort ids from Oak's model catalog for plugin settings pickers.
- `browser` provides `Browser::open` / `open_with_proxy` (private background Chromium sessions), `observe` (accessibility labels and controls, never field values), `fill`, `click`, `navigate` and `close`, with version checks for newer calls. It reflects `src/browser/automation.rs`.
- `provider` defines `ModelInfo`, `Request`, `event` constructors (`text`, `thinking`, `tool_call`, `retry`, `usage`, `stop`) and `TOO_LONG` matching `src/provided.rs`.
- `cloud` defines `Account`, `Call` (sessions API request) and tab key helpers (`cloud:<account>:<session>`). `chat` defines read-only transcript `Chat` and `Mark` plus `agent_message`. `usage` defines the `Rec` usage record and merge helpers. `theme` defines `Theme`, `Palette`, `hex` and `mix`. `time` has local-time and calendar helpers. `ui`, `widgets` and `text_menu` expose Oak's layout sizes, visual building blocks, right-click text menus and secret-field behavior.

`plugins/hello/src/lib.rs` is the smallest Rust example and `plugins/hello-c/hello.c` is the same plugin in C through `sdk/include/oak_plugin.h` and the optional `sdk/include/oak_view.h` header-only helpers (`ov_init`, `ov_page`, `ov_section`, `ov_primary`, `ov_item`, `ov_input`, `ov_toggle`, `ov_choice`, `ov_notice`, `ov_table`, `ov_toast`, `OV_ITEM(...)`, `ov_fmt`, `ov_next_look`, `ov_look_scope`, `OV_ZERO` and pref helpers). The author-facing explanation of both is in [PLUGINS.md](../PLUGINS.md).

## Plugin state, prefs and UI integration

`src/plugin_prefs.rs` stores plugin preferences in `plugin-prefs.json` in Oak's data folder as JSON: plugin id to key to JSON value. `get(plugin, key)` returns the value as JSON text; `set(plugin, key, json)` parses it, treats an empty string as deletion, drops a plugin entry when it has no keys left, and marks the store dirty only on a real change. A writer thread waits `SETTLE` 400 ms after a change, writes atomically, and repeats if another change arrived during the write; `flush()` writes pending changes when Oak closes. Write failures go to `crash.log`. The SDK's `Stored<T>` uses these calls, and `State<T>` and `Job<T>` live inside the plugin. Plugins keep their own locks for shared state; parts are `Send + Sync`.

UI surfaces that consume plugin parts:

- Home's Plugins tab (`src/plugins_view.rs`) lists every found library with its switch, version, description or failure, a "Changed on disk" note, Enable all and Disable all, the folder button, Reload (lit when something is pending or changed on disk), and Restart to apply when saved switches differ from what runs. Clicking a row toggles its switch through `set_enabled`, which also switches on needed plugins. A running plugin with settings gets a gear button and a right-click `Settings` entry opening its settings page.
- A plugin's settings page is `Page::PluginSettings` in `src/settings.rs`; `Page::Plugin` in `src/lib.rs` draws a `page` Home tab; `Page::Home`, `Page::New` and chat tabs consume plugin Home tabs, links, New kinds and Tab kinds in `src/home.rs`, `src/new_screen.rs`, `src/tabs.rs`, `src/composer.rs` and `src/session_box.rs`.
- Plugin chat scene drawing, composer boxes, composer buttons and composer corner hooks are wired in `src/lib.rs`, `src/chat_view.rs` and `src/composer.rs`. `src/theme.rs` and `src/markdown.rs` use plugin themes and fonts; `src/plugins.rs` triggers theme/font reapply via `take_reloaded`.
- `src/plugins.rs` exposes `name_of`, `enabled`, `set_enabled`, `pending`, `none_loaded`, `dirs`, `found`, `on_disk` and `report` to the rest of Oak. A failed plugin stays listed with its trouble text, and `crash.log` has the panic or startup error.

## Tests

The SDK tests in `sdk/src/abi.rs` verify the header, version records, compatibility rules, table layout and struct-size behavior described above. `src/plugins/api.rs` has in-process tests that exercise Oak's table through the Rust SDK: `oak_sdk::rt::attach(&TABLE)` points the SDK at Oak's table without building a library, and tests register parts and check the returned JSON and traits. `oak_sdk::egui` includes drawing-equivalence tests such as `the_sdk_draws_what_egui_does`.

Whole-app plugin tests live in `src/plugins.rs` and use the headless harness in `src/app_hover_test.rs` with a scratch `OAK_DIR`:

- `the_example_plugins_draw_in_the_window` (`the_example_plugins` filter): needs `cargo build -p oak-hello` and `OAK_PLUGINS=target/debug`; compiles the C example using `OAK_TEST_CC`, else `CC`, else `gcc` on Windows and `cc` elsewhere; draws the Rust and C tabs, clicks and types, checks the theme on Settings, the plugin settings page, the role on the New screen, and the Plugins tab switches. `OAK_PLUGIN_SEED` copies files from a seed folder into the scratch data folder before plugins load.
- `every_plugin_draws`: loads whatever `OAK_PLUGINS` names, then draws every Home tab and plugin page in Oak's theme and every plugin theme, Settings, each plugin's settings page, Home's Plugins tab, every New screen choice, and the tabs listed in `OAK_PLUGIN_TABS` (comma-separated keys). It fails if a plugin does not load or stops answering. `OAK_PLUGIN_WAIT_MS` gives each view time for background fetches; `OAK_PLUGIN_SHOW=1` prints the drawn text with `--nocapture`. Each run uses a scratch data folder.
- `reloading_picks_up_what_changed` (`reloading_picks_up` filter): builds variants of the C example, checks copies in `plugin-copies/`, rebuilds a library while it runs, reloads, adds, switches off and on, deletes, and checks the `Changes` result.
- Plugins load once per process, so run each of these tests alone. Commands and environment variables are collected in [build-and-test.md](build-and-test.md); the author guide's testing section is in [PLUGINS.md](../PLUGINS.md).

## Where to look

| Area | Files |
| --- | --- |
| Host discovery, loading, copies, reload, switches | `src/plugins.rs` |
| Host side of the C table and widgets | `src/plugins/api.rs` |
| Registered parts and named calls | `src/plugins/parts.rs` |
| Window operations for plugins | `src/plugin_app.rs` |
| Preferences, `plugins.json`, `plugin-prefs.json` | `src/plugin_prefs.rs`, `src/plugins.rs` |
| Plugins manager and settings page | `src/plugins_view.rs`, `src/settings.rs` |
| Rewrites, plugin model providers, vault, limits | `src/rewrites.rs`, `src/provided.rs`, `src/api/vault.rs`, `src/api/limits.rs` |
| Browser sessions for plugins | `src/browser/automation.rs`, `src/approval.rs` |
| C ABI, header, version records | `sdk/src/abi.rs`, `sdk/include/oak_plugin.h`, `sdk/abi/` |
| Rust SDK | `sdk/src/lib.rs`, `sdk/src/rt.rs`, `sdk/src/plugin.rs`, `sdk/src/egui.rs`, `sdk/src/view.rs`, `sdk/src/host.rs`, `sdk/src/provider.rs`, `sdk/src/browser.rs`, `sdk/src/cloud.rs`, `sdk/src/chat.rs`, `sdk/src/theme.rs`, `sdk/src/time.rs`, `sdk/src/ui.rs`, `sdk/src/widgets.rs`, `sdk/src/text_menu.rs`, `sdk/src/usage.rs` |
| C helpers and examples | `sdk/include/oak_view.h`, `plugins/hello/src/lib.rs`, `plugins/hello-c/hello.c` |

Related docs: [the plugin author guide](../PLUGINS.md), [the architecture overview](../ARCHITECTURE.md), [the UI guide](../guide/interface.md), [ui.md](ui.md), [protocols.md](protocols.md), [providers.md](providers.md), [storage.md](storage.md), [orchestration.md](orchestration.md), [build-and-test.md](build-and-test.md).
