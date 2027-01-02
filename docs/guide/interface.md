# Oak's interface

Oak draws its own window: a title bar, a tab strip or sidebar, and the active page. This guide describes the layout, Home, Settings, themes, the conversation view and the behavior shared by transcripts and controls. Implementation details are in [../development/ui.md](../development/ui.md).

## Window and title bar

The custom title bar is 32 points tall, with "Oak" at the left and minimize, maximize or restore, and close buttons at the right. Drag it to move the window; double-click to toggle maximize. The window resizes from its edges. Antigravity shows the Antigravity logo before the name, on the shell color with no bottom line.

A tab strip runs below the title bar; Antigravity replaces it with a left sidebar. The Home page, Settings, a plugin settings page, the Usage page and conversations replace each other in the page area.

The window opens with the size, place and maximized state it was closed with (`src/geometry.rs`): default 1200 by 800 points, minimum 760 by 480, stored in logical pixels independent of zoom and kept only after holding for a second. A place on no monitor is dropped; a partly off-screen place is moved onto the monitor and shrunk to fit. A maximized window reopens maximized on the same monitor and restores to its normal size and place. On Wayland only size and maximized state come back.

## On a phone

Oak for Android is the whole app, running on the phone. The button beside **Oak** at the top opens the sidebar: your pages, conversations and Settings. Session info and side chats, from their buttons at the right end of the tabs, fill the screen, and Back closes them. Lists and conversations run on when you flick them, slowing down as on an iPhone, and stretch past their ends; a touch stops them without opening anything. Back also closes menus, returns to the conversations from another page, and then leaves Oak.

Enter starts a new line in the message box; the arrow sends. While a conversation works, a notification keeps Oak running with the screen off or another app in front, and one more says when it has finished. Other apps can share text and files to Oak, which go to the message box.

Plugins work as on a computer, except those that need a desktop browser: Duck.ai, and signing in to Uber Eats in Kitchen.

## Tabs

The first tab is Home, a forest picture (Alt+H). Conversation and plugin tabs follow in their opening order, kept across restarts. Drag a tab to move it; `x` or a middle click closes it. The right-click menu has everything the conversation's menu has in the lists (below), then **Close tab**, **Close others**, **Close tabs to the left**, **Close tabs to the right**, **Close inactive tabs**, **Close all tabs** and **Reopen closed tab**. Tabs scroll when they do not fit.

A sign before a tab's title, and beside a conversation in the lists, shows what it is doing: a dot while it works, a terminal prompt (`>_`) while its background tasks run (in the accent color when it works as well), and a ring while it is paused. An idle or stopped one has none. **Close inactive tabs** keeps the tabs with a sign, and the one shown.

The `+` tab opens the New conversation screen with the message box focused. Browser-like shortcuts apply:

- Ctrl+W or Ctrl+F4 closes the shown tab even while typing; Ctrl+Backspace deletes a word. With a side chat pane focused, Ctrl+W closes that pane instead.
- Ctrl+Tab and Ctrl+PageDown go to the next tab; Ctrl+Shift+Tab and Ctrl+PageUp go to the previous one, round the ends.
- Ctrl+1 to Ctrl+8 pick a tab by position; Ctrl+9 picks the last.
- Ctrl+Shift+T reopens tabs closed since Oak started, newest first, in their places.
- Alt+H goes to Home, or toggles Home's menu when Home is shown.

Closing a tab never closes its conversation, discards its draft or stops its work. In Antigravity a left sidebar (`src/gravity_side.rs`) replaces the strip: **New conversation**, **Home**, **Conversations**, **Usage**, a scrollable list of open tabs with the same shortcuts and menus, and **Settings** at the foot.

## Home

Home shows the wallpaper, anything plugins draw on it, and the Settings gear and menu button in its bottom right corner. The menu is shut at start. The menu button (an X while open), Alt+H on Home or a click on the Home tab opens it; Esc, the menu button or a click on the wallpaper shuts it.

### Wallpaper

The default is Oak's forest. Settings → Wallpaper opens a grid of thumbnails, three to a row: the forest first, then PNG, JPEG, GIF and WebP files from Oak's `wallpapers` data folder. The wallpaper under the pointer plays if animated; a click picks one and closes the grid, as do Esc, the X and a click outside. Wallpapers cover the window, cropped about the middle; animations decode on their own thread; small pixel art is drawn sharp.

### Home menu

The menu is one box in two cells. The left cell has tabs along its top: **Conversations**, **External**, **Cloud**, plugin tabs, then **Protocols** and **Plugins** last; plugins can add links at the right end of that row, beside any update notice. The right cell is headed **Providers** and holds the accounts, usage preview and version.

A plugin tab has a maximize button at the right end of the tabs' row when the row has room; its hover text names the tab. It opens the plugin's page full screen under the title bar, edge to edge, with a slim bar holding the tab's icon, name and **Restore**. **Restore**, Esc or Alt+H goes back to Home's menu; opening another page or closing the tab also leaves full screen.

- **Conversations** lists this machine's conversations. The search field (Ctrl+F opens the menu and focuses it) narrows the list to conversations whose title, folder or model contains every typed word in any case. Enter opens the first match, Esc clears it, and the query is not kept across restarts. Each row shows its folder and model; the picker sorts by **Most recent**, **Working folder** (by folder path, latest first within one) or **Scratchpad size** (biggest first, showing each size); the choice is saved. A click opens the conversation. The row menu offers fork, delete and scratchpad clearing; delete asks first because the conversation, its side chat, agents and transcript files go. While scratchpads are being cleared, the list shows a progress line and the clear action shows its progress and is disabled.
- **External** lists conversations created by [`oak-worker`](conversations.md#external-workers). They do not appear under **Conversations** or in Antigravity’s Recent tile.
- **Cloud** lists cloud sessions on your Claude accounts.
- **Protocols** (`src/mcp_view.rs`) lists loadable protocols: Oak's own (**Browser**, **Window**, **Blender**) first, then files in the data folder's `protocols/` directory. Each row shows its title, switch, state (**Connected**, **Starting** or **Failed**), tool count and a line with its command or URL, why it cannot be used, or its last error. A click flips it; switching off ends its connection, and switching Browser or Window off also takes it out of LOAD. **Open folder** and **Reload** sit above; Reload rereads the files and ends connections whose configuration changed. The Blender row shows how many private agent Blenders run or whether the user's own is available, with **Install add-on** or **Update add-on**. Right-click has **Connect**, **Disconnect**, **Open file**, **Copy path** and **Open log**; Blender adds add-on installation, **Save add-on file...**, **Open Blender**, and **Copy Claude Code command** / **Copy Codex config** (`oak --mcp blender`). The Browser row shows the extension's connection and its **Set up browser extension** writes it to `browser-extension/` for Load unpacked. See [agent-and-tools.md](agent-and-tools.md) and [browser-and-window.md](browser-and-window.md).
- **Plugins** (`src/plugins_view.rs`) lists every library found with name, version, description or why it is not running, and a switch. A click flips it; **Enable all**, **Disable all** and **Open folder** sit above. A running plugin with settings sections has a gear and **Settings** in its right-click menu; either opens its settings page under the plugin's name, and X or Esc goes back. Switches are stored by plugin id in `plugins.json` and apply at the next start or Reload: a changed row says **On after reload** or **Off after reload**, and **Restart to apply** restarts Oak. **Reload** rereads the folders without restarting: added or rebuilt libraries start, removed or switched-off ones stop, unchanged ones keep running, and the heading reports the result. Folders are checked every two seconds while the tab shows; a changed running plugin says **Changed on disk**. Loaded libraries are never unloaded, so a clean slate takes a restart; enabling a plugin enables its needs. See [../PLUGINS.md](../PLUGINS.md) and [../development/plugins.md](../development/plugins.md).
- **Providers** groups accounts by provider with their add, sign-in, remove and vault controls. The usage preview shows what 1% of the 5-hour limit buys; clicking it opens the Usage page with charts of the usage log. The version reads `v<version>` at the right of the heading; the refresh button beside it checks for an update at once and reports the result.

## Themes, fonts and zoom

Settings → Theme offers the built-in and plugin themes; a click applies and saves one. Switching themes leaves tabs, conversations and the wallpaper alone. **Oak** is the look described under [The Oak look](#the-oak-look), and the first theme below is called **Oak Classic**.

- **Oak Classic**: jet black, white and oak green, square corners.
- **Liquid Glass** (`src/glass.rs`): Antigravity's Hub dark Onyx colors with the iOS 27 dark Liquid Glass material. Glass covers what floats: the session box and chat corner boxes, menus, popups, tooltips, dialogs, toasts, the message box row and areas over Home's wallpaper; page cards stay flat Onyx. A selected item is the clear indicator lens, and a held switch lifts a lens over its knob. It casts no shadows, changes no layout or shapes, keeps square corners square, and shows what was painted under the glass.
- **Antigravity** (`src/gravity.rs`): the Google Antigravity desktop Hub's dark Onyx palette moved toward blue, with the logo's gradient colors as accents. Corners are rounded on controls, menus, dialogs and Oak's boxes. The page sits in an inset rounded pane inside a shell, and a left sidebar replaces the tab strip. Boxes get a crisp one-pixel white hairline and a faint shadow instead of their stroke; the body stays flat and focus rings are unchanged. Home becomes a desktop (`src/gravity_home.rs`) over the dimmed wallpaper: a clock (its ring shows seconds), a calendar marking days of conversation activity, an overview of counts, recent conversations, running and paused work, and usage, with a dock at the bottom instead of the corner buttons.

Oak uses IBM Plex Sans, and the Oak look Niphra Sans. Settings → Font picks either or a plugin's font; a plugin font downloads if absent, showing **downloading the font…** and any error.

Ctrl+Plus (or Ctrl+=), Ctrl+Minus and Ctrl+0 zoom the whole window; Settings → Zoom has `−`, the percentage, `+` and **Reset** with the shortcuts on hover. The range is 20% to 500%, saved in `settings.json` across launches. On Linux, Settings → Touchpad scroll sets touchpad sensitivity from 1× to 8× (default 3×); the wheel is unchanged.

## The Oak look

The **Oak** theme, the default, has its own layout. A settings file from an earlier Oak on its own theme moves to it once, with the `sunset-lake-2.webp` wallpaper when that file is in the wallpapers folder. **Oak Classic** in Settings → Theme goes back.

- **Sidebar**: **Home**, **Conversations** and **Plugins**, then the conversations as **Recent** (the folder under each title) or in **Folders** you make: **New folder** adds one, **Add to folder** in a conversation's right-click menu puts it there (a conversation is in one folder at most), or drag it onto the folder, and a folder's own menu renames or deletes it. Folders only list conversations; deleting one keeps them. The field over the list searches it. Below are plugin rows such as the song playing, an update when there is one, and the **Settings** row. A plugin can put an inbox button beside the temporary-chat button there. Drag its edge to resize it; the button in the title bar hides it.
- **Top bar**: **Settings → Look → Navigation → Top bar** has no sidebar. **Home**, **Conversations**, **Plugins**, **Settings** and the temporary tab are icons in the title bar, with an update beside them when there is one. With the Music plugin enabled, its widget is an open row beside the window's buttons with the song's title, a dot waveform inspired by dictation, and a short divider before play/pause and next. Click it to open Music: the note is underlined while Music is shown, and Music has no tab in the strip. While dictation shows in the title bar, the widget slides left to make room. When space is tight it drops the waveform, then the buttons, then the title. **Settings → Look → Music in the top bar** (being tried out) puts it in the center instead, or keeps it at the right with a small grove in the center whose trees grow with the song. A conversation has a **session box** at its top left: its picture (see **Icons**), title (double-click to rename) and folder, the model, effort, fallbacks and [checker](agent-and-tools.md#checker), the goal (**Set a goal** until there is one), any agents, schedules, meters and background tasks, and any plugin rows not already in the title bar. **More session info** opens the panel at the right and hides the box. The box is also hidden when the window is too narrow for it beside the transcript; the model and effort are then still under the message box, and the rest in session info. The user's folders are the sidebar's and don't show; they are kept.
- **Top bar (Max)** keeps the same title-bar navigation and uses a compact session box at the top right without shifting the transcript or message box off center. In a narrow window or with multiple chat panes, the box sits above the chat to leave room to read and type. It shows the conversation’s picture beside a single-line title, with the working folder, checker, goal and background tasks below. Model and effort stay below the message box, with fallbacks in the model menu. The **More session info** link at the lower right hides the box and opens the full sidebar. **Collapse session info** brings the box back. Drag the sidebar's left edge to set its width. When the sidebar is open and the window can't fit three columns, an open side chat sits below the sidebar.
- **Tabs** are for conversations, New tabs and plugin tabs. On Home, Conversations, Plugins and Settings no tab is lit; the sidebar (or the title bar's icons) shows where you are. At the strip's right end are the side chat and, except in **Top bar (Max)**, the session info button.
- **New tab**: `+` or Ctrl+T opens one each time, so several can be written in at once. Each keeps its own text, attachments and choices while Oak runs, and becomes the conversation when it is sent. In the middle is the message box, over it where to work (**No folder**, the folders used lately, or **Choose a folder…**; the path at the bottom of that list can be changed in place, and the list then shows the folders that finish it), under it the model and effort at the left and, at the right, [where it runs and the kind of conversation](getting-started.md#where-it-runs). **Options** has the system prompt, the allowed tools and [**Work in a worktree**](conversations.md#local-folder); below it, [**Extra instructions**](agent-and-tools.md#extra-instructions) go to every conversation, whichever tab they were written in, and [**Checker**](agent-and-tools.md#checker) has another model check the new conversation's agent. A conversation opened while a blank New tab is shown takes its place. Each New tab has its own snowfall. Flakes fall in front of the message box, and snow piling up on top can be rolled into balls and stacked into a snowman. **Settings → Look → Snow** turns it off.
- **Temporary tab**: the dashed bubble beside **Settings** opens a New tab whose conversation is [deleted with its tab](conversations.md#temporary-conversations).
- **Home**: the wallpaper across the top; **Pinned**, six independent spots: click an empty spot to pick a conversation, or drag one from Recents or the sidebar to the spot you want. If that spot is occupied, Oak moves its pin to the nearest open spot. Drag a pin to any other spot to move it or swap the two pins; **Recents** with a search over titles, folders and models, each row with its folder, model and time. At the right, with a command center, **Computers** lists the other computers on it (see [Other computers](computers.md)), **Usage** has a row for each provider with accounts (a click opens **Home / Providers**, where accounts are added and managed; **Charts** opens the Usage page), **Schedule** lists what Oak will send by itself, by when it is due, and **Activity**, shown only when there is some, what became of scheduled messages.
- **Home / Schedule** (**Open** beside Schedule): the scheduled messages, the reminders conversations set for themselves, and Activity. See [Schedule](conversations.md#schedule).
- **Icons**: Home, the Conversations page and the session box show each conversation’s picture, picked from its title (notes for music, a microphone for voice calls, a monitor for remote control, or stacked layers for textures and decals). A title without a matching topic or action gets a forest picture. **Icon** in its right-click menu picks another, or goes back with **From its title**.
- **Conversations**: the whole list with a search, a model to keep to and an order (**Scratchpad size** among them), as **All**, **External** (when there are any) and **Cloud**.
- **Plugins**: a search over the installed plugins and what they add. What a plugin adds to Home opens as a page here, as does **Protocols**. Each installed plugin has a pixel icon, dimmed while it is off: its own, or one picked from its name and description. A plugin's page has the same icon, except for **Protocols** and the pages of a plugin with several, such as **Swarm** and **Email**, which have their own. **Icon** in its right-click menu picks another from the same ones conversations have, or goes back with **Automatic**.
- **A conversation**: your messages sit at the right. Each run of steps is set in under a line, "Working for 41s · 1,234 tokens", which a click closes or opens, and closes into "Worked for…" when the model writes something or its turn ends. The heading counts tokens for that run, estimating those still streaming; the spinner below counts the whole turn. What it writes between them stays in sight. Task updates that arrive during a run stay inside its dropdown, with a count next to the heading. An opened step has **Readable** and **Model view** at its top right: the second shows what the model sent and got back, word for word. At the end of a working conversation are a spinner (**While working** in Settings picks it), what Oak is doing and the tokens the model wrote this turn: an estimate while a reply comes in, then the provider's count. When a turn ends with background tasks still running, a quiet line such as `2 tasks running` stands right under the last message, with a light passing over it now and then; a click opens **Tasks** in the session box, or in session info's **Overview** when that is open or there is no box to show them in. The minimap shows while the pointer is at the right edge. Attach, pause, Stop, [dictate](conversations.md#dictation) and send are inside the message box. Under it are the model and the effort (a click changes them), the context, the share of input read from the provider's cache (`95% cached`) and the cost. A click on the context opens [compaction](conversations.md#smart-context-and-compaction) and the account's usage.
- **Split view**: drag a conversation from the sidebar, or its tab, onto the page. The half it is held over lights up, and it lands there, beside, over or under what is shown; more can be dragged in the same way. Each has its own message box and draft, and a bar with its title to drag it elsewhere and an X that takes it out of the split. The tabs of all that is shown are lit; a click on another tab shows that alone, and one of these brings the split back. Drag the lines between them to resize.
- **Session info** is a panel at the right, opened from the button at the end of the tab strip (or **More session info** in **Top bar (Max)**). Drag its left edge to resize it. In **Sidebar** and **Top bar**, the arrows at its top toggle a wider size. Its tabs:
  - **Overview**: the folder, goal, a background tasks dropdown, agents, schedules (those that write here or were set here, and the agent's own reminders), meters and the tokens used so far.
  - **Prompt**: the system prompt as it was sent, a part at a time, and the tools the model was told about.
  - **Tools**: the [allowed tools](agent-and-tools.md#allowed-tools), with a search. The box beside a group turns all of it on or off.
  - **Context**: what the next message sends, by kind and size (estimated), beside the provider's own count, and the summary in use.
  - **Trace**: every piece of it, the newest first, as the model gets it, with a search.
  - **Tasks**: background tasks and their output.
- A right-click on a conversation, in a list or on its tab, offers **Pin to Home**, **Icon**, **Add to folder**, **Schedule a message…**, **Rename…**, **Fork conversation**, **Clear scratchpad** and **Delete conversation**. The other looks have the last four. A temporary conversation can't be pinned, put in a folder or scheduled.

## Settings

Settings opens from the gear in a conversation's bottom left corner or in Home's bottom right corner: one box in the conversation's colors under a **Settings** heading. X or Esc returns to the page it was opened from. In the Oak look it is a page of its own, opened from the foot of the sidebar or the title bar, with its rows under **Look**, **Conversations**, **Remote control**, **Models** and **Prompt cache**. Each control saves its change to `settings.json` as it is made.

| Row | What it does |
| --- | --- |
| **Theme** | Oak, Oak Classic, Liquid Glass, Antigravity and plugin themes. |
| **Font** | Niphra Sans, IBM Plex Sans and plugin fonts. |
| **Wallpaper** | Opens the wallpaper grid. |
| **Zoom** | `−`, percentage, `+`, **Reset**. |
| **Music in the top bar** | (Top bar layouts, being tried out) **Right** (default), **Center**, or **Right, with the grove**. |
| **Navigation** | (Oak look) **Sidebar** (default), **Top bar** (title-bar icons and a left session box), or **Top bar (Max)** (title-bar icons and a resizable right session panel). |
| **While working** | (Oak look) **Normal** (default), **Pi** (Pi Roam's comet), **Oak through the seasons**, or **Oak's logo through the seasons**, a faster pixel logo with a continuous loop. |
| **Snow** | (Oak look) Snow on New tabs. Drag from the snow on the message box to pick up a snowball, and let go mid-swing to throw it. With **Festive** on, one that hits Clawd in his sleigh draws blood, and the fifth brings the sleigh down. **On** (default) or **Off**. |
| **Festive** | (Oak look) Warm string lights, a few twinkling stars and Clawd flying by in a reindeer-drawn sleigh behind Home, New tabs and Oak's other pages, from December 1 to January 6. **On** (default) or **Off**. |
| **Prompt cache** | **Auto** (default), **5 minutes** or **1 hour**; Auto uses conversation timing. |
| **Server threads** | Off/On experimental server-side conversation threads (default off). |
| **Keep cache warm** | On (default): Claude refreshes an idle conversation's cache for up to 30 minutes. |
| **Cache diagnostics** | On (default): Claude reports cache misses in `usage.jsonl`. |
| **Fast browsing** | Off/On experimental `BROWSER` `act` plan (default off). See [browser-and-window.md](browser-and-window.md). |
| **Title model** | **Nemotron 3.5 Lightning** (free) or **Gemma 4 31B**; needs an OpenRouter key. |
| **OpenRouter routing** | **Balanced**, **Cheapest**, **Fastest** or **OpenRouter**. |
| **OpenRouter models** | Built-in and added models (click to remove); **Add…** opens the picker. |
| **Local summaries** | **Local model** (default), **DeepSeek**, **Particle-1 (free)**, **Nemotron (free)** or **Haiku**; others fall back to local. |
| **Connections** | Provider status; manage connections on Home. |
| **Model requests** | Linux only: **Default route** (default), **Outside Mullvad** or a network interface. See [Model requests and VPNs](providers-and-accounts.md#model-requests-and-vpns). |
| **Account rotation** | On (default): use the account with the most remaining usage at a limit; off: wait for a reset. |
| **Scratchpads** | Total scratchpad size, clearing progress (percentage, bytes and files, current pad) while idle pads are being cleared, and **Clear when idle for**: **Never** (default), **1 hour**, **12 hours**, **1 day**, **7 days** or **1 month**. |
| **Remote control** | (Oak look) Off (default) or On: this computer's Oak on a phone, with the phones let in and where **Phone conversations** are listed. See [Oak on a phone](phone.md). |
| **Other computers** | On (default) or Off: computers on your command center see this one and can ask to connect. See [Other computers](computers.md). |
| **Image zoom** | **Scroll** (default) or **Click**. |
| **Touchpad scroll** | Linux only: 1× to 8× slider, default 3×. |

Plugin settings are not in Settings: open them from the plugin's row on Home's Plugins tab.

## Conversation view

A conversation tab has the transcript in the middle, the session box and its side boxes at the top left, and the docked composer row at the bottom.

### Transcript

The transcript is a virtual list (`src/vlist.rs`) that lays out only what is on screen. The main transcript scrollbar is on the left in **Top bar (Max)** and on the right in the other layouts. When there is room, the minimap beside it marks where the summarized older part ends. Far from the end, a **Back to the latest** bar appears at the bottom of the message column. See [conversations.md](conversations.md) for the blocks.

### Session box and side boxes

The session box sits at the top left and is hidden when the window is too narrow for it beside the transcript. Its rows are:

- **Title**: double-click or right-click **Rename…** to rename; a new conversation reads **New conversation**, an untitled one **Untitled**.
- **Folder**: a click opens it in the file manager; right-click has **Open folder** and **Copy path**. A new conversation without a folder says `no folder chosen`; a chat says `Chat, no files or commands`; a missing folder can only be copied.
- **Provider**, **Model** and **effort**: provider opens providers and models; model lists the provider's models and notes that switching resets the prompt cache, or says `no model`; effort lists the model's levels or `none` with **Not supported by this model**.
- **Fallback**: `none` or the fallback names, opening the **Fallbacks** dialog: an ordered list with move up, down and remove, **Add…**, and **Done**; changes save as made.
- **Checker**: `off` or its model, and its interval, each a dropdown. A red **NON-COMPLIANT** banner is over the box while the [checker](agent-and-tools.md#checker) finds the agent at fault. Right-click the row for the recent checks and their transcripts.
- Any goal, progress meters, subagents, heartbeats, parent or swarm rows that apply, and an **Advisor Nudges** switch once the Advisor kit is loaded. Subagent rows open the subagent; a coordinator's swarm row shows how many members work, and a member's row opens its coordinator; **Stop heartbeat** stops a heartbeat; the goal row opens the editor with **Clear** and **Endless**. Switching model asks **Switch to <name>?** with **Switch** and **Cancel**.

Below the session box, **Tasks** shows the task count, running count and tasks, with a click showing a task's command and output. The square at the right of a running task (**Stop this task**) stops it. See [conversations.md](conversations.md) and [agent-and-tools.md](agent-and-tools.md).

### Message box and composer row

The message box is docked to the bottom, level with its buttons and side boxes as contents change its height. It starts four lines tall, grows up to 300 points or 40% of the window height (whichever is lower), then scrolls. Above it sit attachment thumbnails or names with a remove button on hover, and notices: queued messages with **Interrupt**, a session error, and why the last message could not go. Dragging files over the window shows **Drop files to attach them**.

Left of the box, a conversation has attach `+` (**Attach files**), pause or resume, and Stop. Pause waits for the current request and running commands and keeps the reply; Stop kills running commands and background tasks, discards the reply in progress and pauses. **Settings** sits in the bottom left corner. Plugins can add a box left of the buttons, small buttons in the box's top right corner (the text wraps before them), and rows in the bottom-left corner above Settings. A speech-bubble button in the title bar opens or closes the side chat pane; when a retained side chat exists and its pane is closed, right-clicking it offers **Delete side chat**.

Right of the box sit the smart context box and the account box. When the window narrows they drop in this order: the Settings label (leaving the gear), the account box, a plugin's box, then smart context. The smart context box shows **Smart context** with its switch, **Context** against the trigger, **Saved** or a size suggestion, and **Trigger**, **Keep** and **Tool output kept**; a spinner means a summary is being made and a red `!` a failed one. Quick conversations show a **Compaction** box with its switch, **Context** and **Trigger**. The account box shows the provider's account view, or `+ Add account on Home`. See [conversations.md](conversations.md) and [providers-and-accounts.md](providers-and-accounts.md).

The side chat pane opens to the right of the conversation and message box, resizable, with its own transcript and composer controls and no session box. It is a retained fork, not a subagent; closing the pane only hides it. See [conversations.md](conversations.md).

When the model asks for the user's browser tab or window, a **Permission** card sits at the transcript's end with the reason, the choices (the suggested one picked), **Allow**, **Decline** and "asked anew each time". While it waits the status line says `Waiting for your permission`; a user message withdraws it, and decline or 15 minutes without an answer gives the model an error.

While a model's browser is open, a small preview sits beside the transcript; a click or Ctrl+Shift+B expands it over the window, and the X, a click beside it, Ctrl+Shift+B or Esc returns. A Blender preview shows under it while the shown agent has BLENDER loaded, and a Windows WINDOW app has its own preview under that. See [browser-and-window.md](browser-and-window.md). A swarm coordinator's tab can show **Board**, **Members** and **Graph** instead of the transcript; see [swarms.md](swarms.md).

## Transcript and text behavior

- **Export.** Type [`/export [file name]`](conversations.md#slash-commands) in the message box and press Enter to save that conversation�s transcript.
- **Markdown, links and images.** Replies render as Markdown with highlighted code; links to local files open them. Clicking an image opens a viewer over the window, under the title bar, with **Open externally** and **Close (Esc)**; zoom and pan follow Settings → Image zoom.
- **Times.** Hovering an item with a recorded time (message, reply, image or file, tool or thinking row, a line Oak added) shows its full date and time; items without a recorded time show none. A control's own tooltip wins.
- **Find.** Ctrl+F opens a bar over the transcript's top right with **Find in conversation**. It searches messages as shown, counts (`x of n` or `No matches`), marks matches, and steps with Enter, Shift+Enter, F3 or its arrows; **Close (Esc)** closes it. With a side chat open, shortcuts go to the pane last clicked.
- **Selection and copy.** Ctrl+A after selecting text in a message selects the whole message, copied as it reads. Right-clicking transcript or plugin-chat text opens **Copy** (keeping the selection), **Copy message**, **Copy link address** over a link, **Copy path** over a file name (in inline or fenced code, READ/WRITE/EDIT tool rows and DISPLAY file links), and **Revert to before this** where it applies.
- **Middle-click scrolling.** A middle click in a transcript or plugin chat shows a ring where pressed and scrolls faster the further the pointer moves above or below it. Releasing after moving ends it; after a plain click it runs until the next click, Esc, the wheel or focus loss. It leaves text selection alone, and a middle click on a tab still closes the tab.
- **Text fields and recall.** Every text field has a right-click menu with **Cut**, **Copy**, **Paste** and **Select all** that keeps selection and focus; a masked field has no Cut or Copy. Up in an empty message box brings back the last message sent from that tab (after a restart, the conversation's last user message), cursor at the end, to edit or send again; it sends nothing. With text in the box, Up moves the cursor.
- **Drag and drop, menus and dialogs.** Dropped files and pasted images attach to the message. Menus close on Esc or a click outside; dialogs close with their X, Esc or a click outside where dismissible, and destructive choices ask first.

### Videos

A video shown by `DISPLAY` starts paused on its first frame. Click the video to play or pause it. The controls let you seek, mute and **Enlarge** the video. In the enlarged player, Space plays or pauses, and Esc or a click outside returns to the transcript. Scrolling the video out of view or switching tabs pauses it and keeps your place.

Windows uses its installed codecs. Oak also uses `ffmpeg` and `ffprobe` on `PATH` as a fallback on Windows and for playback on Linux. On Linux, audio uses `pacat`, `pw-play` or `aplay`. If Oak can't play a video, it displays a file link instead. Oak keeps the video's path, not a copy of the file.

## Notifications, closing and tray

App toasts appear at the window's top right below the title bar and tabs. They stay for 4 seconds (8 for errors), fade out over their last 0.4 seconds, and at most four show at once; a click dismisses one.

Closing Oak while conversations are active asks **Close Oak?** with the active count. If background tasks run, a checkbox keeps them running after Oak closes (their output goes to a file; on Windows a taskbar widget counts them; the next Oak sees them in Tasks and is told when they end). **Pause all and close** lets each conversation finish its current request and commands; **Exit now** stops every conversation, kills running commands and tasks and discards replies in progress; **Cancel** keeps Oak open. On the next start, conversations stopped by the close or a restart get **Resume** or **Leave paused**.

On Windows, when Oak closes with background tasks left running, a taskbar notification-area icon shows how many still run. Clicking it lists the tasks with their conversation, running time or end, and last output line; clicking a task opens its output file. Its right-click menu opens Oak or hides the icon while tasks keep running. The icon closes when Oak starts again or all tasks end, with a notification.

## What updates live

The window redraws as replies stream, sessions change state, and tool rows and task output grow. Usage countdowns refresh at least every 30 seconds, and plugin folders are checked every two seconds while the Plugins tab is shown. Provider requests, tool execution, summaries, task output and update checks run on worker threads; the window does not block on them.

## Your own music files

With the Music plugin, open **Music → Songs**. **Add Files** and **Add Folder** add MP3, FLAC, M4A (AAC or Apple Lossless), AAC, Ogg Vorbis, WAV and AIFF files to your library. **Open File** plays files without adding them. You can also drop files or folders onto the Music tab to add them to the library and, if a playlist is open, to that playlist.

Music plays the files where they are and reads names, albums and covers from their tags. It doesn't copy or upload the files. If you move a file, add it again from its new location. Removing a song from the library doesn't delete its file.

## Talking to Oak

In the Oak look, click the Oak logo at the top left. A small board comes down on two chains with Clawd on the phone. Click the microphone in the lower right to talk ("turn the music down", "make a playlist of rainy day songs and play it", "put the parser fix beside this one"). A pause sends it; Enter or another click on the microphone sends it sooner. You can also type and press Enter. He does it, says so, and the board goes up again. If he asks a question, the board stays down so you can click the microphone or type your answer. Click elsewhere on the board, press Esc or click the logo again to put it away. Work already sent goes on, and the board comes back with the result.

Dictation is the one set for message boxes. The agent is GPT-6.1 Terra, with medium effort by default, so it needs a Codex login, and it keeps its context small (smart context from 60K tokens).

Right-click the logo for **Show transcript**, which opens its conversation as a tab, and **Restart conversation**, which makes it forget what was said. The same agent is also on a New tab as **Oak**: an ordinary conversation with the model you pick.
