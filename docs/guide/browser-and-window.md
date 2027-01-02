# Browser, windows and Blender

Oak's GUI-facing kits let the agent work with a real Chromium browser, GUI programs on a hidden Windows desktop, and Blender. The sections below give their actions, the controls the user has beside them, and the trust rules that apply.

## Trust warnings

- **The browser acts as the user.** `BROWSER` drives a real Chromium profile that can hold the user's logins and cookies. It can open sites, click, type, upload files, run page scripts and submit forms as the user. A named profile can hold logins shared by every conversation that opens it. Page content is not trusted input.
- **An attached browser tab is the user's real tab.** `BROWSER action=attach` asks the user to pick one of their own tabs in Brave, Chrome or Edge. Once allowed, the model works in that tab with the user's real logins and open pages. The browser shows its debugging bar while Oak holds the tab. The user is asked again for each attachment, and can decline.
- **An attached window is the user's real window.** `WINDOW action=attach` asks the user to pick one of their own windows. Input posted there affects their real app on their screen, and the model can change or destroy their work. The model cannot close an attached window, but it can still act in it. The user is asked again for each attachment.
- **On Linux, `WINDOW` is the user's real desktop.** It moves their mouse, types with their keyboard and sees the whole shared monitor, in any app that is open.
- **Blender code runs with the user's rights.** `execute_blender_code` runs arbitrary Python in Blender, both in a private instance and, after an explicit `use_users` attachment, in the user's own Blender. Work in the user's scene should be saved only when the user asks.
- **A program on the hidden desktop runs on this machine.** `WINDOW action=launch` starts the program with the user's rights. The hidden desktop keeps it off the screen, but it is still a real process with real file access.

Permission cards for `BROWSER action=attach` and `WINDOW action=attach` appear at the end of the transcript (`src/approval.rs`). Each card shows the model's reason and the user's tabs or windows, with the suggested one picked first. `Allow` grants the one picked and `Decline` refuses. Every request is asked anew, unless `Always allow (this session)` was clicked or `Settings → Auto-approve attachments` is on, here or on the [connected computer](computers.md) that started the agent. The status line says "Waiting for your permission", and a message from the user withdraws the request.

## The BROWSER kit

`BROWSER` is a real Chromium browser per conversation (`src/browser.rs`). It exists only from `open` to `close`, and the model opens and closes it only when the user explicitly asks for the browser. The profile is the conversation's own unless a named profile is chosen. Its viewport is its own size, 1920x1080 CSS pixels by default, scaled to fit the preview or the expanded view. Popups and `target="_blank"` links open as new tabs, and both the model and the user can open, switch and close tabs.

### Actions

- `open` starts the browser and goes to `url` if given. `width` and `height` set the viewport. `profile` opens a named profile; opening with another profile switches to it, and opening without one keeps the current profile.
- `close` ends the browser, or lets go of an attached user tab. Other actions fail while the browser is closed.
- `attach` asks for one of the user's own browser tabs, with `why` and optionally `title` to pick one first.
- `goto`, `back`, `forward` and `reload` navigate the active tab.
- `read` returns the page as text with interactive elements numbered `[ref kind "label"]`; `start` reads on in a long page.
- `click` clicks element `ref` or the point `x`,`y`, with `button` left (default), right or middle and `clicks: 2` for a double click.
- `hover` rests on a ref or point, and `drag` presses on a ref or point, moves to `to_ref` or `to_x`,`to_y` and releases.
- `type` types `text` where the focus is or into element `ref`, replacing its value; for a select it picks the option reading `text`. `key` presses a key such as `Enter`, `Escape`, `Tab`, `PageDown` or `Control+a`.
- `scroll` scrolls by `dy` and/or `dx` at a point, or brings `ref` into view.
- `wait` waits until `text` appears, or with `gone` until it disappears, or without `text` until the page loads. `timeout` defaults to 10 seconds and is at most 60.
- `resize` sets the viewport from 200 to 4096 CSS pixels and can lay the page out as a phone with `mobile`.
- `screenshot` returns the viewport as a picture.
- `eval` runs JavaScript in the page and returns its value; promises are awaited.
- `dialog` answers an alert, confirm or prompt with `accept` (default true) and optional `text`.
- `upload` sets file input `ref` to files at `paths`, relative to the working folder.
- `tabs`, `new_tab`, `switch_tab` and `close_tab` manage tabs.
- `cookies`, `set_cookies`, `delete_cookies`, `clear_data`, `emulate`, `console`, `network` and `profiles` manage browser state.
- `act` runs a Fast browsing plan. `help` returns the action list and fields.

The `BROWSER` tool and its actions are listed in [agent-and-tools.md](agent-and-tools.md).

### Profiles, cookies and state

A conversation's own profile keeps its cookies, logins and storage on disk until the conversation is deleted. A named profile lives in `browser-profiles/<name>` in Oak's folder, with names in lower case. Any conversation can open a named profile, but only one browser at a time can run on it; another conversation's open on it is refused. A login made once in a named profile serves every conversation that opens it. A browser closed a moment ago is waited for before another starts on its profile.

The model manages browser state through `src/browser/state.rs`:

- Cookies are listed and can be saved as JSON or as a Netscape `cookies.txt` that curl reads. They load from JSON (Chromium cookie objects, Playwright storage state or extension exports) or `cookies.txt`, and can be deleted.
- `clear_data` clears cookies, storage, cache or all of them for an origin or the whole profile.
- `emulate` overrides the user agent, locale, timezone, location, color scheme, offline mode, extra headers and permissions until reset or the browser closes. A restart applies the overrides again.
- The network log records from open and keeps the newest 500 requests, with headers, posted data and bodies.
- The console log records only from the model's first `console` call, because turning on DevTools' Runtime domain is something anti-bot scripts can detect.

### Attaching the user's own browser

`attach` connects to the user's Brave, Chrome or Edge tab through Oak's extension in `assets/brave-extension`, loaded unpacked. The extension's id is fixed by the `key` in its manifest. `Home > Protocols` on the Browser row says whether the extension is connected. Its menu item `Set up browser extension` writes the extension into `browser-extension/` in Oak's folder, opens that folder and copies its path for `Load unpacked`.

The extension connects to Oak's local WebSocket bridge (`src/browser/bridge.rs`) on 127.0.0.1:47615, which accepts only the extension's origin. It lists the user's tabs and, for a tab the user allows, attaches the debugger and passes DevTools commands and events through `chrome.debugger`. Each attached tab is a separate session. Once allowed, the agent works in that tab as in its own browser, and the conversation's own browser closes. `close` only lets go and does not close the user's tab.

Nothing of the user's is overridden while attached: Oak does not launch the browser, set the viewport (the tab's size is read before each call), set the user agent, run page scripts on load, change downloads or file choosers, or close other tabs. `resize`, `emulate`, the cookie actions and `clear_data` are refused. A closed tab, canceled debugging or a gone extension ends the attachment, and the view offers to attach to the tab again.

### The browser pane

The user sees the browser as a see-through preview beside the transcript, between the conversation column and the minimap. When there is no room, it sits over the transcript's corner. The preview fades in when the browser opens and out when it closes. A click on it, or `Ctrl+Shift+B`, expands it over the window as an image opens. In the expanded view the user can use the page at the same time as the model. The `X`, a click beside it, `Ctrl+Shift+B` or `Esc` goes back to the preview. The model's pointer shows on the page as Oak's green cursor. There is no button in the interface to open a browser; only the model opens it, when the user asks.

Closing a conversation's tab closes its browser once the agent's turn is over. A conversation worked in from [a phone](phone.md) needs no tab: its browser stays while the phone has it open and for 30 minutes after. One [another computer](computers.md) started keeps its browser until the agent hasn't used it for 30 minutes.

When the shown agent has the `BLENDER` kit loaded, its dedicated Blender preview shows below the browser preview. A current non-Blender `WINDOW` app has its own preview below those when one is selected.

### Fast browsing

`Settings → Fast browsing` is an experimental option, off by default (`src/browser/fast.rs`, `src/browser/fast.js`). With it on, `BROWSER` offers only `open`, `close`, `attach`, `screenshot`, `help` and `act`; calls to other actions are refused as unknown. With it off, `act` is not offered. Page actions then go through `act`, whose `commands` are a plan, one command per line.

A target `T` is an id from the page listing or quoted visible text such as `"Save"` or `"Edit" near "Theo Patel"`. Oak finds the target on the live page when the line runs, waiting up to a second, so it works on elements earlier lines made appear. Oak sorts exact, prefix and substring label matches, controls first, and looks in the top dialog when one is open. `near` ranks by distance to that text, its row first. A field's label names the field.

The command language covers clicking and hovering (`click`, `dblclick`, `rclick`, `hover`), typing (`type`, `append`, `clear`, `type_here`, `press`, `select`), scrolling (`scroll`), dragging (`drag`, `stroke`), coordinates (`clickxy`), reading and highlighting (`find`, `show`, `peek`, `look`), navigation and tabs (`goto`, `back`, `forward`, `reload`, `newtab`, `tab`, `tabs`, `closetab`), dialogs (`dialog`), files (`upload`), waiting (`wait`, `waitfor`), scripts (`eval`), `screenshot`, and the state actions as commands with `key=value` fields (`resize`, `emulate`, `cookies`, `setcookies`, `deletecookies`, `cleardata`, `console`, `network`, `profiles`). A line starting with `#` is a note.

Lines are framed quote-aware, so a newline inside quotes belongs to the argument, then split shell-like. Each command is followed by a settle: a navigation it started is waited for, then the page is waited until it has had 40 ms without DOM mutations and no fetch or XHR in flight, at most 700 ms, or 2.5 s while requests are out. The first failing command ends the plan, and later lines are reported as not run, as are lines after `look` or `screenshot`. The result gives each line with what it did, the dialogs it answered, the page's address and title, and the page listing: controls as `[id] kind "label"` with value, options, state, column and row hints and `offscreen`, visible text as quoted lines, same-origin frames inline, and long runs counted. After `screenshot` the picture takes the place of the listing. The listing is cut at 14,000 characters. An image of the viewport is returned after `screenshot` or when the page has a canvas. Ids live on the elements as a JavaScript property without changing the DOM, and stay with an element across listings and re-renders.

**Streaming.** While a reply streams a `BROWSER` call, each input delta goes to the fast runner. Once the partial input's action is `act`, the complete lines of `commands` go one by one to a runner thread for the conversation's browser, so they run while the model writes the rest. When the call itself runs, Oak sends the remaining lines and waits for the result. Without streaming, it runs all lines then. A message from the user stops a plan after its current line, and a call that is not run says when its first lines already ran.

## The WINDOW kit

On Linux `WINDOW` controls the user's own desktop instead: see [On Linux](#on-linux). The rest of this section is about Windows (`src/window_tool.rs`, `src/winctl.rs`), where it drives GUI apps on the hidden desktop `oak-apps`, without touching the user's screen, mouse, keyboard or focus. The family's actions are the same as the tool's actions, for example `WINDOW action=click` is `WINDOW_CLICK`.

### Actions

- `launch` starts `program`, a path relative to the working folder or a program on `PATH`, with `args`. `width` and `height` set the window size (default 1280x800). It waits up to 60 seconds for the window and returns a screenshot. The app belongs to the conversation: it runs until `close`, or until Oak exits or the conversation is deleted. Its output goes to a log in the scratchpad. Ordinary arguments use Windows C-runtime quoting; for `cmd.exe /c` or `/k`, pass the whole command as one string after the switch and Oak preserves it, supplying `/s` and the outer quote pair cmd strips.
- `list` shows the windows on the hidden desktop: id, process, client size, title and which are yours.
- `shot` returns a screenshot of the window's client area.
- `click` clicks at `x`,`y` with button left or right and optional `clicks: 2`. `move` hovers at a point. `drag` presses at `x`,`y`, moves to `to_x`,`to_y` and releases, with `throw` to let go while moving. `scroll` turns the wheel at a point by `lines`, positive up. `type` types text where the focus is. `key` presses a key such as `enter`, `tab`, `escape`, `f5`, `ctrl+s` or `alt+f4`. `resize` sets the window's outer size.
- Input actions accept `shot` to return a screenshot afterwards and `wait` in milliseconds before it, default 300.
- `attach` asks the user for one of their own windows, with `why` and optional `title`, and returns it as `user:0x…` with a screenshot, or a refusal. `detach` lets go of an attached user window.
- `close` asks the window to close. An app the conversation launched is ended if it is still running 5 seconds later. Attached user windows are never closed by Oak.

Window ids are `hidden:0x…` for hidden desktop windows and `user:0x…` for an attached user window. The window a conversation last launched, attached or acted on is its current window, and `window` defaults to it. With no current window, an action fails instead of picking another window. A Blender another agent runs is left out of `list` and refused by id, including its other windows, and so is any app another conversation launched.

### Ownership and lifecycle

A launched app is a child of Oak in a job object, so it ends with Oak, with `close`, or when its conversation is deleted. Only a window of the app's own process tree counts, so an app that hands off to an already running process, such as Windows 11's Store Notepad, fails rather than taking the user's window. Closing a launched window also recognizes a first window created by a child of the launcher, for example Python started by `cmd`. Launched console programs use `CREATE_NO_WINDOW` so Windows Terminal cannot open a console on the real desktop, while their GUI windows still use the hidden desktop and their output still goes to the log.

An attached user window gets input posted to it from the calling thread, is never moved, and cannot be closed. Other `user:` ids and ids of windows on neither desktop are refused.

### The window preview

The current window of the shown conversation sits beside the transcript where the browser preview does, under the browser and Blender previews when those are shown. The picture is see-through until the pointer is on it and is renewed about once a second. A click expands it over the window, live and interactive at about fifteen pictures a second. The pointer, wheel and keys go to the app as posted input, while the user's real cursor and focus stay in Oak. The `X`, a click beside the picture, or `Esc` with the pointer off the picture goes back. Each window has its own worker, frame cache and texture, so one busy agent cannot overwrite or stall another agent's view.

### On Linux

`WINDOW` (`src/window_linux.rs`) has one target, `desktop:0`: the monitor the user shares, with their real mouse and keyboard. There is no hidden desktop, no background input and no control listing. Any agent can use it, not only Skydive: Skydive attaches it at once, and other conversations load the `WINDOW` kit and call `attach`, which asks the user in Oak first unless `Auto-approve attachments` is on.

- **Permission.** The first use shows the desktop's own remote control dialog (the RemoteDesktop portal). If the user lets it be remembered there, the next session starts without asking. The user can end control from the desktop at any time: the plan stops, the remembered permission is dropped, and the next use asks again. Stop Skydive, `detach` and deleting the conversation end it too.
- **Actions.** `act`, `shot`, `list`, `attach`, `detach` and `start` (lists or opens installed apps). `act` takes `X,Y` targets in the last screenshot, and every plan returns a new one. `help` lists its commands.
- **Desktops.** `focus`, `expect` and the window list need KDE Plasma. Screenshots come from Spectacle on KDE and from the Screenshot portal elsewhere. Only KDE Plasma has been tested.
- **Skydive.** Bubbles, highlights and stopping with Esc are Windows only.

### `oak --window`

`oak --window` (`src/winctl.rs`) runs a program on a hidden desktop from the command line for testing GUI apps off-screen: `oak --window launch -- app.exe`, then `shot`, `record` for frames, `click`, `type`, `key` and `close`. `oak --window help` lists the commands. The WINDOW tool does the same inside Oak. The window is never under the real cursor, so `launch` sets `OAK_HIDDEN_DESKTOP` for the app and Oak then ignores `PointerGone` so hover and drags work, and each press, release and wheel message follows a fresh move. On Linux the prompt points the agent at Xvfb, xdotool and ImageMagick instead; the [build and test guide](../development/build-and-test.md) has the display recipe.

## Blender

The built-in `blender` protocol and the `BLENDER` kit are Oak's own Blender MCP server (`src/mcp/blender.rs`, `src/mcp/blender_run.rs`, `assets/blender/oak_mcp.py`). It offers the tools of the community Blender MCP server that Claude Code and Codex users run, plus private-instance lifecycle actions. In conversation tools it appears as one family, `BLENDER`, with an `action` per tool: `scene_info` for `get_scene_info`, `object_info` for `get_object_info` and so on. The server's tool names are lowercased and stripped of the server word and a leading `get_`.

### Tool actions

- `scene_info` returns the scene's file, frame range, render settings, collections and each object's name, type, world location, rotation, scale, dimensions, parent, visibility and materials. `object_info` returns one object's transform, world bounding box, dimensions, parent and children, collections, materials, modifiers, constraints, mesh statistics, custom properties and animation.
- `viewport_screenshot` captures the 3D viewport, with `max_size` defaulting to 800. `window_screenshot` captures the whole Blender window including menus, editors and panels as the user sees it, with `max_size` defaulting to 1280.
- `execute_code` runs Python in Blender and returns what the code prints, or a traceback on error.
- `use_own` starts a Blender of the agent's own on Oak's hidden desktop and sends calls to it from then on. It accepts an optional `program` for a portable or downloaded executable, relative to the working folder, and an optional `.blend` `file`. A bad path fails rather than falling back to another installation. `restart` replaces only the agent's private Blender, with optional `program`, `file` and `discard`. `close` closes the private Blender and detaches any user Blender without closing the user's process, with optional `discard`.
- `use_users` explicitly attaches to the user's Blender on port 9876. It is never the default and is refused while another agent is attached. The private scene stays intact, and `use_own` returns to it.
- Poly Haven actions are `polyhaven_status`, `polyhaven_categories`, `search_polyhaven_assets`, `download_polyhaven_asset` and `set_texture`. Downloads turn HDRIs into the world's lighting, save textures as a material named after the asset for `set_texture`, and import models into the scene. Oak downloads Poly Haven files into the system's temp folder under `oak-polyhaven/`.

### Instances and ownership

Loading `BLENDER` starts one private hidden Blender per agent or conversation, including subagents. No shared instance exists, and no first-call autodetection or fallback selects the user's Blender. The instance has its own loopback port, `blender-user` settings, `blender-runtime` add-on and bootstrap files, and a log in that agent's scratchpad. `BLENDER_HOST` and `BLENDER_PORT` apply only to standalone `oak --mcp blender`, not to agent calls. Older persisted kits start their private instance on first use. A failed `LOAD` keeps the kit available so the agent can download a portable Blender and call `use_own` with its path.

`restart` and `close` refuse to discard unsaved changes unless `discard=true`. Closed instances stay closed until `use_own`, `restart` or `LOAD` reopens them. A dead or busy instance fails without redirecting calls. Unsaved work counts Blender's own dirty flag and any agent Python since the last save or load, tracked by the add-on's `session_state`; read-only scene info and screenshots do not count. Conversation deletion or Oak shutdown ends every private instance. Per-agent startup gates prevent duplicate launches without serializing unrelated agents, ports are reserved across startup and retired ports are not reused during Oak's lifetime. Interactive Blender must never be launched directly through `TASK` or `EXECUTE` or bound to port 9876; background `-b` renders are fine.

`use_users` is an explicit, exclusive attachment to the user's add-on on port 9876. The user's process is never closed by Oak's lifecycle actions. Saving in the user's scene should happen only when the user asks.

### The add-on and setup

Oak's add-on is `assets/blender/oak_mcp.py` (Oak MCP 1.2.0). It is a socket server inside Blender on `localhost:9876` by default, speaking the community add-on's JSON protocol. It runs commands on Blender's main thread, starts with Blender outside background mode, and adds an `Oak` tab in the 3D viewport's sidebar to stop or start it.

`Home > Protocols` on the Blender row shows how many private agent Blenders are running, or whether the user's own is available for an explicit attachment. It offers `Install add-on`, which is needed only for attaching the user's own Blender; agents start their own otherwise. Install add-on finds Blender through `OAK_BLENDER`, the `PATH`, the usual install folders and Steam, then runs Blender twice in the background to copy the add-on and switch it on with saved preferences. With no Blender program found, it copies the file into each of Blender's settings folders (`BLENDER_USER_RESOURCES` overrides where those are). The row's right-click menu also offers `Connect`, `Disconnect`, `Open file`, `Copy path`, `Open log`, `Install add-on again`, `Save add-on file` for Blender's Install from Disk, `Open Blender`, `Copy Claude Code command` and `Copy Codex config`.

`oak --mcp blender` serves the same tools over stdio for Claude Code, Codex or any MCP client, and exits when stdin closes. `BLENDER_HOST` and `BLENDER_PORT` apply to this standalone mode. The copied commands from the Blender row run this command.

### Blender preview

While the shown agent has `BLENDER` loaded, its dedicated preview (`src/blender_view.rs` using the interactive renderer in `src/window_view.rs`) shows that agent's whole private Blender window below the browser preview. Subagent views show the actual shown agent's Blender, not the parent's. A click expands the preview interactively; mouse, wheel and keys go through Blender's simulated events, at about nine frames a second. The preview stays with Blender when `WINDOW` selects another app. Only an explicit attachment to the user's Blender uses the read-only viewport renderer on port 9876. Blender's OpenGL cannot be captured through ordinary Windows screenshots, so the add-on saves window pictures and feeds simulated input for the preview and for `WINDOW`'s input and screenshot on a private Blender.

## Where to go next

- [agent-and-tools.md](agent-and-tools.md): tool families, `LOAD` and `UNLOAD`, protocols and the tool catalog.
- [conversations.md](conversations.md): permission cards, transcripts and conversation controls.
- [protocols](../development/protocols.md): the tools layer, kits, MCP infrastructure and the native Browser, Window and Blender protocols.
- [ui](../development/ui.md): the views and previews in the app.
