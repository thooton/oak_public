# UI and rendering

Oak's interface is one immediate-mode egui app (`eframe`) in `src/lib.rs`. Every view is drawn each frame from `App` state and a `Theme`; user-visible behavior is covered in [../guide/interface.md](../guide/interface.md).

## App state and frame loop

`src/main.rs` only calls `oak::main()`. Before the window opens, `main` handles CLI-only modes (`src/cli.rs`, `src/transcript_dump.rs`, `src/winctl.rs`, `src/mcp/blender.rs`, `src/gateway.rs`), acquires the instance lock (`src/instance.rs`), loads plugins (`src/plugins.rs`, with `--no-plugins`), initializes the GPU and OOM protection, prepares tasks, makes the data folder private, installs the Linux desktop entry (`src/window.rs`), restores geometry, preloads conversations, sweeps temporary image copies (`src/images.rs`) and starts `eframe::run_native` with `App::new`.

`App` (`src/lib.rs`) holds all window state: `settings`, `signed_in`, models and account forms; `sessions: HashMap<String, Session>`; `screen` (`New`, `Chat(id)`) and `page` (`Home`, `Settings`, `Chats`, `Usage`, `Plugin`, `PluginSettings`); per-tab drafts, `last_sent`, `input`, `hint`, `editing`, `attachments` and `goal_edit`; dialogs (`model_switch`, `fallback_edit`, `renaming`, `deleting_chat`, `reset_dialog`); `lists: HashMap<String, vlist::List>`; `swarm_tabs`, `usage`, `home_menu`, `home_list`, `home_max`, `chat_filter`, `wallpaper` and picker state; tab state (`tab_drag`, `tab_scroll`, `closed_tabs`); plugin state (`home_menu_rect`, `home_buttons_rect`, `session_boxes`, `plugin_page`, `plugin_chats`, `private_browser`, `background_browser`, `new_kind`); and close or pause state (`group_pauses`, `closing`, `resume_offer`, `side_chat`).

`App::new` applies settings to the API, summaries, Fast browsing, OpenRouter, scratchpad cleanup and rotation; installs fonts, theme, zoom and the `copy_menu`/`autoscroll` input hooks; loads auth and starts the gateway; starts preloaded conversations with `Session::start_with`; starts updates, fetches models and calls `plugins::started` once the window is up.

`eframe::App::ui` draws one frame: `startup::frame` and `sync_zoom`; reapply theme and fonts after a plugin reload; resolve the theme, begin the glass frame (`glass::Frame::begin`), call `plugins::begin_frame`, draw toasts, reset `view::begin_frame`, draw the image viewer below the title bar, sweep unused message snapshots every five seconds, run `select::begin`, and reinstall a changed font. It then draws the title bar and side-chat toggle, installs window edge resizing, tracks geometry, shows close and resume dialogs, handles account changes and plugin `frame` hooks (a shut gate replaces the page), applies subagent and fork events, refresh and draft switches, rename and cloud-start results. It draws the Antigravity sidebar or top tab strip, then `show_page` in the central panel, and requests a repaint after 30 seconds for countdowns. Worker threads call `egui::Context::request_repaint` when state changes.

`show_page` dispatches by `Page`. `Page::Chats` calls `chats_page`: retain browsers for open tabs, draw the browser lightbox, conversation pane and docked composer, draw the central transcript area, then the session box, browser, Blender and Windows window previews in that order, plugin `chat_scene` overlays and queued chat actions (queue, revert, rewind). Plugin pages come from `plugins::parts().home_tabs`; Settings, plugin settings and the Usage page have their own pages.

The `App` frame is the only writer of window state. Requests, tools, summaries, task output and updates run on worker threads; the window never waits on them. Background work calls `request_repaint` or `request_repaint_after` (30 seconds for countdowns, 2 seconds while the Plugins tab is shown, shorter for animations).

On exit, `main` calls `plugins::exiting`, saves geometry, closes tasks, flushes store and plugin preferences, releases Freebuff time, shuts down browsers, Blender jobs and MCP servers, and relaunches for an update or GPU restart when asked. On Windows with remaining background tasks, it starts the tray widget (`src/tray.rs`).

## Window chrome and top-level screens

### Title bar, window edges and geometry

`window::title_bar` draws a 32-point custom title bar (`TITLE_H`): "Oak" at the left, caption buttons (`CAPTION_W` = 36 points) at the right, primary-drag move and double-click maximize. Caption icons are painted strokes; close turns red on hover or press. Antigravity paints the shell color, logo and no bottom line. `window_edges` adds resize grips. On Linux, `install_desktop_entry` writes Oak's icon and `oak.desktop`, then runs `kbuildsycoca6` when they change.

`src/geometry.rs` persists normal size, position, monitor scale and maximized flag in `window.json`: default 1200 by 800 logical pixels, minimum 760 by 480, stored independent of zoom (`track` divides the viewport by it). A state saves after holding one second (`SETTLE`); an opened maximized window is asked to maximize every 200 ms for up to 3 seconds (`MAXIMIZE_FOR`, `MAXIMIZE_EVERY`). On restore, Win32 work areas or X11 RandR place the window: a missing monitor drops the position, and a partly off-screen window is moved and shrunk to fit. Wayland returns only size and maximized state. `save_now` writes on exit.

### Home

`src/home.rs` draws Home: wallpaper via `paint_wallpaper` (`wallpaper::Player` for animations), optional Antigravity dimming, `Hooks::home_scene`, the click-catching backdrop, the menu (`home_menu`) and bottom-right buttons (`home_corner`, or the `gravity_home.rs` dock). `home_grid` splits the menu box: left tabs and conversations, right providers, accounts, usage preview and version. `home_tabs` orders `LOCAL_TAB`, `CLOUD_TAB`, plugin tabs, then `mcp_view::TAB` and `plugins_view::TAB`; plugins add links at the right. `App::home_list` picks `chat_list` (`filter_rows`, `sort_by_scratch`) or `cloud_view::cloud_list_view`.

A Home plugin tab can open full screen under the title bar (`App::home_max`, not persisted). The maximize button (`maximize_button`, `HOME_MAX_W` = 30) sits at the right end of the tab row when `home_list` is a plugin tab and at least 220 points remain left of the update notice. `plugin_maximized` then draws an `Area` over the page below the title bar: a 32-point bar (`HOME_MAX_BAR`) with the tab's icon, label and **Restore**, and the tab's `show` in the body below. Restore, Esc, Alt+H (`go_home_or_toggle_menu`) or leaving Home in `show_page` clears `home_max`.

`gravity_home.rs` draws clock, calendar, overview, recent conversations, agents at work and usage tiles: `layout` reflows three columns to two or one below 860 and 580 points, scrolling when short, with a dock (`DOCK_H` = 58) for menu lists, New conversation and Settings.

### New screen

`src/new_screen.rs` draws the New conversation screen in a centered 640-point scrolling column. `where_row` selects a local folder, chat, super agent, Code Mode, cloud provider or plugin `NewKind`; `Here` records `Folder`, `Chat`, `Super` or `Code`. The form shows folder, model, effort, role and `agent_options::allowed_tools`; a chat shows only model and effort, a super agent adds a name field of up to 40 characters, and Code Mode is disabled when Node.js is missing. Cloud choices draw `cloud_new_info` and optional plugin forms.

### Conversation page layout

`lib.rs::chats_page` composes the conversation view. `conversation_pane` handles the side-chat pane split and draws the main conversation and side chat. Unless a plugin tab declares no composer, `composer::dock` puts the composer row in a bottom panel. The `CentralPanel` draws `screen_view`: `chat_view` for a local conversation, `read_only_view` for cloud or plugin transcripts, `swarm_view` tabs for a swarm coordinator, `super_view` for a super agent, or a plugin tab view.

`session_box` draws into the top-left corner with `look::corner_area` and `look::corner_width`, which return no room when the window is narrow beside the transcript. `SessionInfo` supplies title, folder, model and provider, effort, fallbacks, goal state, heartbeats, meters, notes, subagents, Advisor, parent, swarm and mode. The model picker confirms switches, the fallbacks dialog edits the ordered list, and the goal editor sets, edits, clears or makes a goal endless; Notes and Tasks boxes below list notes and tasks and open task output, including rewrite states from `rewrites.rs`.

`src/composer.rs` lays out the bottom row. `dock` uses `egui::Panel::bottom` and detects a clipped height change, requesting another pass so the bottom stays level. `ComposerLayout::new` computes the message box column, left buttons, Settings link, plugin box and right-side boxes, hiding boxes in priority order as width drops. `composer` draws notices, attachments, the box, attach, pause and ultrapause buttons, Settings, plugin rows and buttons, and the smart-context, compaction and account boxes. `slash` recognizes only `/goal` and `/swarm` at the first character and colors the border. `enter_pressed` sends on Enter without Shift; Up in an empty box recalls `last_sent`.

`src/side_chat.rs` shows a retained side chat in a resizable right pane (default 640 points) with the normal transcript and composer but no session box. It is a persisted `Session` with `side_chat_of` set, made by `fork::make`; closing only hides it. The title-bar bubble toggles or deletes it, and Ctrl+W closes the pane when focused.

`src/approval.rs` keeps one pending permission per conversation and draws a card at the transcript's end with the reason, selectable user windows or tabs, the suggested choice, Allow and Decline. The tool thread waits up to 15 minutes; every request is asked anew, and a user message withdraws it.

`src/swarm_view.rs` adds Chat, Board, Members and Graph tabs above a coordinator's transcript. Board lists posts live; Members lists state, model, who added the member and post count, with remove and open actions; Graph simulates membership (`swarm_view::layout`, `src/bot.rs`) with post pulses. `src/super_view.rs` is the single drawing path for local super agents and plugin command-center chats (`oak_super_chat`, `oak_super_box`, `oak_super_agent_box`): blue user bubbles, agent avatars and corner boxes for status, Stop, model and agents, using `Chat`, `SuperBox` and `AgentBox`.

The browser, Blender and Windows window previews sit between the transcript column and minimap or over the corner when there is no room:

- `src/browser_view.rs` draws a see-through preview with a fade; a click or Ctrl+Shift+B expands a lightbox with toolbar, tab strip, address, model cursor and input. `PrivatePage` serves plugin pages, and `watch`/`live` show plugin background browsers.
- `src/blender_view.rs` uses the interactive renderer in `src/window_view.rs` for the shown agent's private Blender, including subagents; explicit user attachments use the viewport-only worker.
- `src/window_view.rs` draws Windows apps on the hidden desktop with a worker, frame cache and texture id per window, and input through `src/winctl.rs`.

### Pages and dialogs

- **Settings** (`src/settings.rs`): `settings_page` draws a 780-point box and a two-column grid from `settings_rows`; each change applies and saves `settings.json`. `plugin_settings_page` draws a plugin's `SettingsSection`s in a 640-point box, titled when there is more than one. The same file holds add-account, key and local-server forms.
- **Usage** (`src/usage_view.rs`): `usage_view::page` charts `usage.jsonl` over 24 hours, 7 days or 30 days in cache read, cache write, input and output categories, with a legend, end dots and a crosshair tooltip; `Range` and `View` hold filter state.
- **Cloud, providers and resets** (`src/cloud_view.rs`, `src/providers_view.rs`, `src/resets_view.rs`): `cloud_list_view` lists cloud sessions for Home; `cloud_chat_view` uses `read_only_view`. Provider logos decode once from `assets/`; provider boxes sum accounts, limits and credits. Reset rows appear under a Claude account and open a confirmation dialog that needs the acknowledgement tick before Yes.
- **Protocols and Plugins** (`src/mcp_view.rs`, `src/plugins_view.rs`): the Home tabs list protocols and plugin libraries with switches, state, tool count or failure reason, and header actions for folder, reload, add-on install and restart. Background work in `mcp_view.rs` updates `LAST`/`BUSY` and shows progress; `plugins_view.rs` polls folders every two seconds while shown and opens `plugin_settings_page` from a row gear.
- **Rename and fork** (`src/rename.rs`, `src/fork.rs`): the rename dialog edits and saves a title; `fork.rs` runs background forks and side-chat copies, picked up by the frame loop through spawned and made-conversation queues.

## Transcript pipeline

### Items and block model

`src/transcript.rs` turns a conversation into drawable items each frame. `items_at` calls `conv_items` for stored messages and marks, adds streaming blocks from `Live` with `push_live`, computes turn ends with `mark_turn_ends`, and builds `Results`, a map from call id to `ToolOut` (text, images, error flag, DISPLAY files, cleared flag, REPL calls). `Item` is `Summary`, `Note`, `Beat`, `AskReply`, `AgentMessage`, `Mark`, `UserText`, `Image`, `File`, `Text` (with message/block key, timestamp, tokens per second, optional rewrite state and turn-end flag), `Thinking`, `Tool` or `Display`. `refresh` updates volatile items (rewrites and running calls) without rebuilding everything. `unit_sig` hashes each unit and `tail_sig` hashes the tail (status, questions, queue, editing, permission wait), so `vlist` only relayouts changed units. `read_back` loads older messages from `store::Messages` when the view nears the held range. `chat_view::Built` reuses the previous frame's items while the conversation revision is unchanged.

Markdown rendering is in `src/markdown.rs`. `pulldown_cmark` parses into `Block` values (paragraphs, headings, code blocks, lists, quotes, rules, tables) with `Span` runs carrying strong, emphasis, strike, code and `cite` styles and links. `Parsed::extended` reparses only new elements during streaming; `parse_cached` keeps parses by text id. Paragraphs are single `LayoutJob`s so wrapping, selection, links and find marks work on whole paragraphs. Code blocks scroll horizontally with a language label and copy button and use `highlight::for_fence` when highlighted; links use `link_target` to resolve against the working folder (`set_link_base`), strip `file://`, escapes and line suffixes, and open the system handler on a worker thread. `plain_text` flattens shown text for copying. Texts of eight or more blocks (`LONG`) use `draw_long`: blocks over a view away are replaced by measured height and sketch ink unless selection or find is active, with `Measured` caching heights, right edges and ink until two frames agree.

`src/highlight.rs` colors code blocks in READ, WRITE, EDIT and EXECUTE output: a small tokenizer emits `Kind` values Plain, Keyword, Str, Number, Comment, Type and Func from per-language `Syntax` rules, with `detect` for unlabeled text. EDIT calls use a diff view with removed lines on red and added lines on green. `src/images.rs` handles image attachments and drawing: `from_bytes` scales images whose longest edge is over 1568 pixels and keeps the encoded size under 3.75 MB; `show` draws thumbnails from cached textures; `viewer` overlays a clicked image below the title bar with `ZoomMode::Scroll` (wheel zoom, right-drag pan) or `ZoomMode::Click` (toggle zoom, drag pan), clamping zoom and pan around the pointer; `forget_unseen` releases textures no longer drawn; `with_copies` and `sweep_copies` manage temporary `image-temp` copies.

### Units, tool rows and thinking rows

`units_of` groups consecutive `Thinking` and `Tool` items into one unit so a run of calls reads as one block; Quick catching up on a fresh thread forms a single closed unit (`catch_up_end`, `catch_up_view`); every other item is its own unit. `transcript_unit` dispatches to `catch_up_view` or `unit_view`, which draws each item kind.

`work_block` paints a shared `tool_bg` frame around a run. `tool_row` shows a tool-color marker (`tool_color`; `like_oaks` maps Quick's device names), the tool name or summary (`tool_summary`) and the call row; details come from `tool_input_view` and `tool_output_view`. Streaming input is read with `partial_input`; running commands stream output in `command_output`; finished output is cut with `cut_output`, highlighted where applicable, and may show images or files. EDIT calls show diff statistics (`edit_stats`), a line span (`line_span`) and colored diff lines. Old output cleared by smart context sets `cleared` in `ToolOut`; `cleared_split` places the "above tool output is cleared" line. `display_view` draws DISPLAY files. `tool_block` exposes the same block through `oak_sdk::ui::work_block`.

`thinking_row` collapses thinking to "Thinking…", "Thought for N tokens" or "Thought for Ns"; expanding shows the text. With Rewrite thinking it shows the rewrite state and error instead of raw text.

Other items draw through dedicated helpers:

- Messages: `UserText` draws a selected-text bubble (`select::message`), a hover revert control, a right-click item menu and a turn-end bar (`message_bar`) whose copy uses `turn_text`. `Text` uses `markdown` or `unslop_view`; its turn-end bar adds tokens per second.
- Rewrites: `rewrites.rs` lets a plugin rewriter rewrite assistant text and thinking under a `_oak_*` key. `unslop_view` draws "Drafted a message" over the rewrite while the row opens on the model's own text; with No drafts it shows "Writing…" or "Rewriting…" and only the rewrite. A failed rewrite shows the model's original text plus "Rewrite failed: ..."; the model always keeps its own text in the conversation. Restart resumes unfinished rewrites (`rewrites::look`).
- Lines, notices and banners: `summary_banner`, `mark_row` for goal, effort, usage-limit and goal-finished marks (`limit_box` for limits), collapsible `notice`/`notice_row` for task notes and heartbeats, `agent_message_row`, `AskReply`, and image or file attachments (`file_chip`, `images::show`).
- Turn status: `transcript_status` and `status_line` draw the busy, waiting, error and question cards; at the end of a coordinator's transcript, `member_row` lists swarm members. `ask_view` and `queue_view` draw question and queued-message cards; `time_tip` shows an item's full timestamp from `_oak_at` without inventing one for older items, while the control's own tooltip takes priority.

### Virtual list, scroll bar and minimap

`src/vlist.rs` implements the transcript as a virtualized list modeled on Zed's list. `List` stores one `Unit` per transcript unit with known height, hint, signature, minimap `Ink` sketch and sketch height, plus the anchor, follow-tail flag, height estimate, pending glide, drag state, last-frame counts, `scene_view`, cached tops and rebase positions.

`sync` resets units whose signatures changed and relayouts all units on width change. `show` lays out only visible units: from the end in follow mode, otherwise from the anchor, filling any gap above; off-screen units are measured a few at a time within a 4 ms budget (`MEASURE_BUDGET`), nearest the view first, at `OFFSCREEN_X`. When a unit's real height differs, `shift` moves the shapes it painted in the same frame so nothing jumps, then requests another frame so widgets answer the pointer at their new places. On-screen units are sketched off screen for the minimap when their sketch is missing or stale; `capture`/`sketch_ink` record `Ink` rectangles so `markdown::draw_long` and the minimap can avoid full painting.

The list draws a thin scroll bar (`BAR_W` = 4 points, `BAR_W_HOVER` = 9) with a grab that keeps the handle under the pointer, and the minimap (`MINIMAP_W` = 96) when given room. The minimap is a mesh of ink rectangles with the summarized region tinted and a cut line; its slider drag uses anchored behavior with a 140-point sideways reset (`MAP_DRAG_RESET`). Scrolling handles the wheel through `wheel_notch` (three lines is 100 points, a page is 600), touchpad speed on Linux (`raw_input_hook`), PageUp/PageDown (`PAGE` = 0.875 of the view), Ctrl+Home/End unless a field has focus, and an exponential glide (0.035-second constant). Following the end stops on scroll up and resumes at the end; `far_from_end` and `jump_to_end` drive the jump bar.

`chat_view.rs` supplies frame geometry: `Frame::new` computes the view, scroll-bar track, transcript column (`look::chat_column`) and minimap when the view is at least 640 points wide. `Frame::show` takes a synced list and draws scroll bar, minimap, "above context is summarized" and "above tool output is cleared" marker lines, the tail (status, questions, queue) and the jump bar. `read_only_view` uses the same frame for cloud sessions and plugin transcripts. `Scene::of` serializes the view, solid corner boxes, unit tops and text rows for `Hooks::chat_scene`.

## Input, text and interaction

Every text field uses `src/text_menu.rs`: `add`, `add_secret`, `put` and `show` attach a right-click menu with Cut, Copy, Paste and Select all and shortcuts. Because egui's `TextEdit` moves the cursor on right press, the hook restores the selection; an open menu keeps field focus so edits that commit on blur do not fire. Cut, Copy and Paste use viewport commands and behave like the shortcuts; paste accepts images into the message box. Masked fields (`add_secret`) offer neither Cut nor Copy.

`src/widgets.rs` holds shared primitives: centered `column`, `caption`, width clipping, chevrons, painted icons, icon buttons, `page_card`, modal `dialog` and confirmation dialogs, state dots, switches, notices, centered notes, fade masks and `enter_pressed`. `insert_text` inserts at a cursor range or the end, optionally spacing around neighbors without a space before closing punctuation; `plugins::api` uses it for `app_insert_input`.

In the composer, text uses `text_menu`, Enter uses `enter_pressed`, and Up in an empty box recalls `last_user_text`. Pasted images and dropped files go through `take_drops`; hovering files shows `drop_overlay`, and `attachment_strip` draws thumbnails or file chips. `transcript::file_block` encodes images, PDFs up to 20 MB and text files up to 500 KB as blocks, and other files as a path note; `images::with_copies`, `is_copy_note` and `sweep_copies` manage temporary `image-temp` copies.

`copy_menu.rs` installs an input hook and registers chat regions each pass. A right press over a region is held back so label selection survives; the hook injects a copy to read the selected text while dropping its clipboard command, then opens the menu on release. Entries are Copy, Copy message, Copy link address when `markdown` recorded a link under the pointer (`note_link`), and extras such as Revert to before this. Selection stays while the menu is open and after an entry runs.

`select.rs` handles whole-message selection: `begin` consumes Ctrl+A when text selection is present, and `select::message` lights the message and stores its shown text. Copy returns the whole message through `markdown::plain_text`, including off-screen parts; a click outside the copy menu or Escape ends it.

`find.rs` keeps a `Find` bar per conversation. Ctrl+F opens it; it searches plain user messages and Markdown replies as shown (rewritten text when active), counts and marks matches through `find::mark` in `marked_label`, and steps with Enter, Shift+Enter and F3. With a side chat open, `keyboard_target` gives shortcuts to the pane last clicked.

`autoscroll.rs` adds browser-style middle-click scrolling: a middle press over a scrollable chat shows a ring, and moving farther from it scrolls faster. After a 12-point drag (`DRAG`), release ends it; after a plain click it runs until the next click, Escape, wheel or focus loss. Its input never reaches egui, so selection stays and other middle clicks work. `scroll` returns the per-frame delta for `vlist` and `composer::chat_scroll`.

Other interaction behavior:

- **Drag and drop:** tabs reorder through `tab_drag`; files drop onto the composer. Menus close on Escape or a click outside; dialogs use `widgets::dialog`.
- **Context menus and hovers:** chat rows, tabs, the session-box folder, protocol and plugin rows and transcript items use egui context menus. Tooltips use egui hover text; hover states often animate over about 0.12 seconds.
- **Keyboard and focus:** egui tracks focus, text cursors and keyboard activation. Oak adds focus handoffs (New conversation message box, plugin text insertion, returning to a field after its menu), tab and window shortcuts, and menu, find and composer keys. Modal dialogs use egui's modal layer.
- **Time tips:** resting on a transcript item with `_oak_at` shows its full date and time; items recorded before timestamps existed show none, and a control's own tooltip wins.

## Theming, look and themes

`src/theme.rs` re-exports `Theme` and color helpers from `oak_sdk::theme`, defines built-in ids (`OAK`, `GLASS`, `GRAVITY`), lists built-in and plugin themes in `themes`, and resolves ids in `theme`, falling back to Oak when a plugin is absent. `apply_theme` and `visuals` derive egui colors, borders and radii from the palette; `setup_style` sets text sizes (Small 11.5, Body 14, Button 13.5, Heading 21, Monospace 13), spacing and wheel step. Antigravity also gets rounder buttons and larger menu margins.

Fonts are installed by `markdown::install_fonts` and `install_face`: bundled IBM Plex Sans regular, bold and italic, Nerd Font glyphs (`look::ICONS`) and a code family (`look::CODE`). `markdown::faces` lists IBM Plex Sans and plugin fonts. Settings' Font row shows only when a plugin adds a face; a missing face downloads through `settings::download_font` and `FontJob`. Plugin reload reapplies the theme and marks fonts for reinstall.

`src/view.rs` is Oak's reusable component kit, exposed to plugins through `oak_sdk::view`. It defines `Tone` (`Plain`, `Accent`, `Good`, `Warn`, `Bad`), `Look` overrides (colors, tones, radius, stroke width, padding, size, scale, monospace, frame), and `Style` resolution. `look_next` changes only the next component; `look_scope` changes all components and egui widgets in a scope. Components include `page`, `heading`, `section`, `card`, `action`, `badge`, `item`, `field`, `toggle`, `setting`, `choice`, `progress`, `notice`, `empty`, `stat`, `slider`, `table` and `columns`; `PageOpts` sets title, back link, width (`PAGE_W` = 760) and scrolling. `toast` queues notices shown by `show_toasts`: 4 seconds (8 for errors), 0.4-second fade, at most 4, click to dismiss, top right under the tabs.

`src/look.rs` holds shared layout constants and helpers: icon and code families, `HOME_HEAD` = 34, `BAR_ROOM` = 12, `GAP` = 12, `INFO_W` = 300, `INFO_MIN_W` = 240, `TRANSCRIPT_W` = 820, `MIN_CHAT_W` = 460 and `ROW_H` = 24. `transcript_x`, `chat_column`, `corner_width` and `corner_area` place columns and corner boxes; `panel_box`, `list_rows`, `kv` and `meter` are shared drawing helpers.

Built-in themes:

- **Oak:** `Theme::oak()`, jet black, white text and oak green accents, square corners and one-point lines. `theme::OAK` is also the fallback for unknown theme ids.
- **Liquid Glass** (`src/glass.rs`, `src/glass/gpu.rs`, `src/glass/blur.wgsl`, `src/glass/glass.wgsl`): id `"glass"`, name "Liquid Glass", using Antigravity's dark Onyx palette. `Frame::begin` sets the frame's kit; at frame end, `finish` scans shapes and replaces each matching glass rectangle with a `GlassCallback` of the same rectangle and radius over the flat panel. Strokes become rim lighting, theme fills become faint white overlays, the `SELECT` mark becomes the selection lens and held switches get a lens over the knob. Glass casts no shadow and changes no layout or corner shape. Rectangles sharing a backdrop are grouped; `glass/gpu.rs` draws each group's backdrop before egui's pass into a full-window scene texture with a second egui renderer, copies the group region and builds a quarter-size weighted blur cloud with `blur.wgsl`; callbacks draw glass with `glass.wgsl`. Plugin pages turn to glass by color match. `finish` repaints if any glass needed another frame.
- **Antigravity** (`src/gravity.rs`, `src/gravity_home.rs`, `src/gravity_side.rs`): id `"antigravity"`, name "Antigravity", changing colors, shapes and layout. A shell (`SHELL_HEX` = `0x131419`) surrounds an inset round pane (`BG` = `0x0b0c10`, `PANE_R` = 14, `PANE_MARGIN` = 8) clipped with `mask_pane`. `gravity_side.rs` replaces the tab strip with a 236-point sidebar (`SIDE_W`: New conversation, Home, Conversations, Usage, open tabs, Settings) with the same shortcuts. `round` and `radius` round controls, menus and Oak's boxes. At frame end, boxes in surface or stroke colors get a one-pixel hairline: white at 4.4% on top (`EDGE_TOP`), 3.0% on sides (`EDGE_SIDE`), 2.6% on bottom (`EDGE_BOTTOM`), a 7.7% top line (`TOP_LINE`) and 23% bottom shadow (`UNDER`). Boxes 40 points or taller round corners half again up to 22 points (`ROUNDER_H`, `ROUNDEST`); focus rings stay. `gravity_home.rs` draws tiles and dock; `paint_logo` and `BRAND` color the logo and clock ring. Theme switches keep tabs, conversations and wallpaper.

Animations use egui's time-based helpers rather than a general animation system: `animate_bool_with_time` for the Home menu (0.12 seconds), hover highlights (0.12), browser and preview fades (0.2 to 0.25) and expansion (0.16), the minimap slider fade (0.1), and the dock lift. Toasts fade over 0.4 seconds. Scroll glides decay with a 0.035-second time constant. `browser_view`, `blender_view` and `window_view` request repaints only while a preview is wanted or animating.

Window zoom is separate from geometry. `settings::saved_zoom` clamps values to 0.2 through 5.0 and treats non-finite values as 1.0; `App::sync_zoom` writes egui's current zoom back to `settings.json` when it changes, and `zoom_row` provides smaller, percentage, larger and Reset controls with egui's keyboard shortcuts. The zoom factor scales egui points, so `geometry::track` converts back to logical pixels when saving the window.

## Plugin UI surfaces

Plugin UI at the host boundary is split across `src/plugins.rs`, `src/plugins/parts.rs`, `src/plugins/api.rs`, `src/plugin_app.rs`, `sdk/src/ui.rs` and `sdk/src/view.rs`:

- Each frame runs `plugins::begin_frame` and each hook set's `frame` hook; a shut gate can replace the whole window before the page draws.
- `Hooks::home_scene` draws over Home's wallpaper; `Hooks::chat_scene` draws over a local transcript using `chat_view::Scene`. `Hooks::composer_corner` adds rows above Settings, and 22-point `Hooks::composer_button` buttons sit at the message box's top right with right margin reserved in the text.
- Other surfaces are Home tabs and links, Home pages (`Page::Plugin`), New screen kinds, cloud backends, Settings sections, themes, fonts, roles, model providers, session kits, vault entries, usage sharing, rewriters, providers, composer boxes and buttons.
- Plugins draw with `view.rs` components and `Look` scopes through `oak_sdk::view` and `oak_sdk::ui`. `src/plugin_app.rs` lets a plugin navigate pages, open Settings or Home, pick the New screen kind, close tabs, start conversations, insert input, show private or background browsers, query activity and draw a transcript (`plugin_transcript`).
- Host state lives in `src/plugin_prefs.rs`, `plugins.json` and `plugin-copies/`. Oak draws plugin settings pages from registered sections. Plugin code runs with Oak's rights; the host sanitizes anything that could leak to a model, such as rejecting a rewriter key that does not start with `_oak_`.

Author documentation is in [../PLUGINS.md](../PLUGINS.md); host loading, hooks, ABI and versioning are in [plugins.md](plugins.md).

## UI copy rules

All user-facing copy follows these rules, including labels, tooltips, status text, dialogs and generated replies:

- Treat the user as a competent adult. Never condescend or overexplain.
- Use concise, neutral labels and status text.
- Do not narrate obvious controls, add unsolicited tutorials, or use praise, reassurance or baby talk. Remove redundant copy instead of rephrasing it.
- Put non-obvious operational details in short tooltips. Keep costs, security implications, shared scope and destructive consequences explicit.
- Apply the same standard to generated replies.
- Never use bullets, middle dots or em dashes as separators between labels, metadata or sentences. Use commas, parentheses or spacing instead; actual Markdown lists are unaffected.

## Testing the UI headless

`src/app_hover_test.rs` provides headless harnesses without a window or GPU. `test_ctx` builds an egui context with Oak's fonts, style and a theme; `run_frame` runs one view with synthetic input; `painted`, `rect_of`, `click`, `press`, `key` and `copied` inspect output and drive events. `Headless::start` boots the whole app in a temporary `OAK_DIR`, with `output`/`events` running full frames.

`src/tests.rs` covers tab close targets, cloud views, chat list menus, transcript rendering (including rewrites), revert menus and more. `src/browser_view.rs`, `src/window_view/tests.rs` and `src/pausing.rs` test preview geometry, per-window texture isolation and close flows. The native off-screen helper `oak --window` (`src/winctl.rs`) is described in [../guide/browser-and-window.md](../guide/browser-and-window.md).
