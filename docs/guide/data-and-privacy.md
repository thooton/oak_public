# Data and privacy

Oak keeps its state in a local data folder and sends data out only for the work a conversation asks for. This guide covers what Oak stores, how secrets are kept, what leaves the machine, plugin and protocol trust, and how to clear data.

## Where Oak keeps its data

Oak's data folder is one of these (`src/store.rs`):

- Windows: `%APPDATA%\oak`
- Linux: `~/.config/oak`, or `$XDG_CONFIG_HOME/oak` when set
- Any platform: the folder named by `OAK_DIR`

Oak writes files to a temporary file and renames it over the old one, so a crash never leaves half a file. An unreadable `settings.json` is kept beside it as `settings.json.unreadable` instead of being overwritten.

### One Oak per data folder

Oak holds an OS lock on `oak.lock` in the data folder while its window runs (`src/instance.rs`). The lock is taken before plugins load; command-line modes such as `--plugins` do not take it. A second Oak on the same folder would read the same conversations, take over the first one's running tasks by process id and stop them on exit, so it does not start:

- Started normally, it touches `oak.raise`, and the running Oak (which checks every 0.4 seconds) comes to the front and asks for attention, then the second process exits.
- Started from inside Oak (an agent's command running `oak` or `cargo run`), it detects `OAK_INSTANCE` (set on the Oak holding the lock and inherited by everything it starts), explains the conflict on stderr and exits with code 1.
- A restart for an update or a lost GPU device lets go of the lock just before starting the new Oak.
- A different data folder via `OAK_DIR` has its own lock, so a scratch Oak runs beside the first.

## What Oak stores

All paths below are inside the data folder unless stated otherwise.

### Conversations and pictures

- `conversations/`: one JSON file per conversation, named after its folder and title with the conversation id last. A conversation holds its messages and its provider, model, effort, role, Allowed tools, fallbacks, goal, notes, smart-context state and other fields.
- `conversations/index.bin`: a cache of conversation metadata, message offsets and the byte ranges of the large metadata fields (`marks`, `earlier`, `prefix`, read on demand) for files unchanged since the last start, checked by file size and time. It is rewritten after a start that read any conversation file.
- `images/`: pictures from conversations as files named after the SHA-256 of their bytes (`src/blobs.rs`). An image block names its file and pixel size instead of holding base64 data; the data is put back only for a request. Each picture is stored once, however many conversations hold it, and deleting a conversation deletes those no other conversation names. A picture whose message was reverted, or whose conversation was deleted before Oak did this, stays.
- `image-temp/`: a temporary copy of each picture the user sends in a message (`src/images.rs`). A text block after the picture gives the model its path and says it is deleted in 1 minute, so the model can copy it to the scratchpad to keep it. Each copy is deleted a minute after it was written, and older copies are swept at start.

At start Oak reads only each conversation's metadata and the positions of its messages; messages load lazily when first viewed or sent, older ones as the view scrolls or a request needs them. Inactive conversations release their loaded messages from memory; they are never released while the conversation works. A save writes only changed messages and copies the rest from the old file.

New tabs started with [**Work in a worktree**](conversations.md#local-folder) put their linked Git checkouts in `worktrees/`. These are project files, not scratchpads; Oak doesn't remove them when you delete the conversation or clear its scratchpad.

### Settings, state and small files

- `settings.json`: all user settings (theme, font, wallpaper, zoom, provider, model, effort, role, custom prompts, Allowed tools defaults, smart context settings, prompt cache, title model, OpenRouter routing and added models, notes limit and reminder, scratchpad clearing age, tabs and more). Each setting saves as it changes.
- `schedule.json`: scheduled messages, with their text, folder and model, and how the last ones went (`src/schedule.rs`).
- `desktop-control.token`: on Linux, what lets the desktop skip its remote control dialog, if the user chose that (`src/window_linux.rs`).
- `window.json`: the window's size, place and maximized state (`src/geometry.rs`).
- `seats.json`: the account each conversation is on, by provider, with its cache time (`src/rotation.rs`).
- `models.json`: the last model list seen per provider.
- `plugin-prefs.json`: values plugins keep through `prefs_set`, by plugin id.
- `plugins.json`: the plugins switched off (not the plugins themselves).
- `quick-plain-threads.json`: Quick threads that began without incognito, so later messages do not ask for incognito again.
- `quick-handoff/`: copies of long messages uploaded to Quick's workspace, kept about three days (`src/quick/handoff.rs`).
- `swarms/`: each swarm's board `board.jsonl` and roster `roster.json`, under its coordinator's conversation id; deleted with that conversation.
- `code-mode/`: each Code Mode conversation's saved REPL context.
- `checks/`: the [checker](agent-and-tools.md#checker)'s checks of each conversation, with all the checker was sent and wrote; deleted with that conversation.

### Accounts and secrets

Login and key files in the data folder:

- `accounts.json` (Claude), `codex.json`, `antigravity.json`, `openrouter.json`, `nodeclub.json`, `refuseless.json`, `musecode.json`, `aistudio.json`, `freebuff.json`, `freebuff-device.json`, `freebuff-device-key.json`, `local.json`, `quick.json` and `peers.json` (this computer's key for [other computers](computers.md)).

On Linux these files are written readable by the owner only (mode `0600`; `src/store.rs`). Access tokens and passwords are not encrypted by Oak itself: the folder's file permissions are what protect them. Oak renews Claude and Codex logins itself when their access tokens near expiry.

A plugin can bring a vault (`src/api/vault.rs`). The vault keeps logins and keys and renews them for several machines; Oak then keeps only access tokens, and uses the logins on this machine only when none of the vault's accounts can be used. The refresh token stays in the vault when a login is moved there. Removing a shared account removes it from the vault for every machine. The vault is provided by a plugin and its own storage and security rules apply.

Freebuff uses synthetic device identifiers generated per Oak folder from a random seed, not identifiers of the real machine.

`OAK_DIR` should be treated like the normal data folder: it holds the same kinds of files, including login files.

`oak-worker` connects only on loopback and authenticates to the Oak app for the chosen profile. Its per-launch credential is kept in `external-worker/` under the user’s default Oak config directory, even when `OAK_DIR` is elsewhere. Do not share it: someone who can read it can submit tasks that run commands as your OS user. External transcripts are saved like other Oak conversations, and CLI reports are written to the caller’s chosen path.

### Plugins, protocols and their caches

- `plugins/`: dynamic libraries to load. Plugins keep their own data beside this folder under names of their own.
- `plugin-copies/`: copies of plugin libraries that Oak loads, named from each file's place, size and time. Copies are reused while the source is unchanged; the rest are deleted at each start or reload. Libraries are never unloaded.
- `protocols/`: the user's MCP server files, one JSON file per server or a Claude Desktop style file with `mcpServers`.
- `protocols.json`: the protocols switched off.
- `protocol-cache.json`: what each MCP server offered (tools, instructions, name) at its last connection.
- `protocol-logs/`: each stdio MCP server's stderr, newest run only.
- `browser-extension/`: the browser extension written by the Browser protocol's `Set up browser extension`.

### Tasks, browser data and tools

- `tasks/` and `task-output/`: background task records and their output. `tasks/tray.json` is what the taskbar widget shows; `tray/` holds its copy of `oak.exe` on Windows.
- `browser/`: Chromium profiles for conversations' private browsers.
- `browser-profiles/`: named browser profiles shared by name.
- `browser-private/`: profiles for private background browser sessions.
- `bin/`: programs for the agent's commands, including the bundled ripgrep (`src/toolbin.rs`).
- `wallpapers/`: wallpapers shown in Settings → Wallpaper.

Browser profiles are real Chromium profiles and can hold cookies, logins and history from sites the agent or the user uses through them. Private profiles belong to one conversation; named profiles are shared by name.

### Logs and usage

- `usage.jsonl`: every reply's tokens and cost, with the account's plan utilization when it was sent (`src/usage.rs`). Claude replies are valued at API list prices; OpenRouter replies at their reported cost. Plugins can add records from other machines.
- `crash.log`: panic and crash details.
- `startup.log`: how long the last start took step by step until the first frame was on screen, with processor time per step (`src/startup.rs`). It is the first place to look when Oak starts slowly.

### Scratchpads in working folders

Each conversation also has a scratchpad in its working folder: `.oak/tmp/tempN` (`src/scratch.rs`). `.oak/.gitignore` keeps it out of git. Test scripts, downloads, screenshots, logs, browser image-search files and temporary working files live there.

A scratchpad's age is the later of its conversation's last message and the newest file in it. A `tempN` folder that no conversation claims (its conversation was deleted) is judged by its files alone. Sizes are measured by Oak's parallel scanner (`src/disksize.rs`), which counts links without following them. Settings → `Scratchpads` shows the total size and the `Clear when idle for` choice: `Never` (default), `1 hour`, `12 hours`, `1 day`, `7 days` or `1 month`. Clearing empties the folder; a conversation makes it again with its next request. Files are deleted in parallel and progress (percentage, bytes and files cleared, and the pad being emptied) shows in Settings and on Home while it runs. Conversations at work or with running tasks are skipped. On Home's conversation row menu, a conversation's scratchpad can be cleared by hand.

## What leaves the machine

Oak sends data only to services that do the work a conversation asks for.

### Model providers

On Linux, Settings can send these requests around a VPN ([Model requests and VPNs](providers-and-accounts.md#model-requests-and-vpns)).

A model request includes the conversation's messages from the current summary cut on, the system prompt and tools, session memory (notes and instruction files), and tool results. Provider-specific details:

- **Claude, Codex and Antigravity:** requests go to Anthropic, OpenAI's Codex backend and Google's Cloud Code Assist endpoints with the account's login or key.
- **OpenRouter:** the request goes to OpenRouter, which routes it to a model provider. OpenRouter chooses the provider under Oak's price ceiling and routing setting; OpenRouter sees the conversation and keeps its own logs under its policies.
- **AI Studio:** the audio of files a model reads goes to Google with the key. On the free tier Google may use it to improve its products.
- **Muse Code, NodeClub, Refuseless, Freebuff:** requests go to Meta's API, NodeClub, Refuseless and Codebuff's service with the account's key or login. Muse Code Contributor explicitly allows Meta to train on what is sent.
- **AWS Quick:** the message goes to Amazon Quick's service over its WebSocket. Quick keeps its own thread history and runs its own agent; Oak runs Quick's requested tools locally and returns their results. Long messages are uploaded to Quick's thread workspace by handoff.
- **Dictation** (Oak look) is written down on this machine by Hex, unless **Claude** is picked in the microphone's menu: then what you say goes to Anthropic on your Claude login. [On a phone](phone.md#what-it-does) it is Claude unless a Hex model is picked in Oak or the phone's Settings say otherwise; the sound reaches this computer through the command center, which keeps none of it, or directly when both are on one network.
- **Cloud sessions:** the session runs in Anthropic's cloud on a Claude account. Messages, attachments, tool activity and kit files go to that cloud service. A plugin's cloud backend sends data to its own service.
- **Local llama.cpp:** the request goes only to your own server at the URL you configured; nothing goes to an external model provider for that conversation.
- **Plugin-provided models:** the request goes to the plugin that serves the model, which decides what to do with it. A plugin is code with all of Oak's rights (see below).
- **Checker:** while a conversation's checker is on, its messages, provider-exposed thinking text (summaries or full traces), and abridged tool calls go to the checker's model through that model's provider, even if the agent uses a different provider. Each check is limited by the checker's context budget. Reasoning signatures and encrypted thinking aren't sent.
- **Title generation:** when an OpenRouter key is present, conversation titles use the title model chosen in Settings through OpenRouter and send the start of the conversation for that purpose.
- **Summaries:** smart context sends the part being summarized to the model that writes summaries. Local summaries stay on your server and pause the session; choosing DeepSeek, Particle-1 or Nemotron sends that context to OpenRouter, and Haiku sends it to Claude.

Pictures in messages are sent to the provider making the request and written to `image-temp/` so the model can copy them to the scratchpad.

### Web and browser tools

- **SEARCH:** a web search sends its queries to DuckDuckGo and Parallel, and Parallel also gets the search's objective. `provider` limits it to one of them. DuckDuckGo is read with `curl`. Results are summaries, not full pages.
- **SEARCH images:** image searches go to Brave's image search page, read with `curl` (`src/tools/image_search.rs`). Image files and index data are saved in the scratchpad.
- **FETCH and SCREENSHOT:** direct HTTP requests go to the URL the tool names (`src/web.rs`). `render` and SCREENSHOT start headless Chrome with a fresh temporary profile, so the user's browser profile is never touched. Requests carry a Chrome user agent.
- **BROWSER kit:** the agent's browser is a Chromium process on the conversation's own profile or a named shared profile, driven over the DevTools protocol (`src/browser.rs`, `src/cdp.rs`). Browser traffic goes to the sites visited. In Fast browsing plans, the pages are read and the model receives their contents.
- **WINDOW kit:** actions act on the user's own hidden desktop or attached windows on the local machine; no network traffic goes out for input. On Linux they act on the user's own desktop, and the model receives a screenshot of the shared monitor after every plan. Blender and the browser extension run locally, except for sites they visit or downloads they make.

### Update checks and downloads

Oak checks GitHub releases for its own repository (`thooton/oak_public` by default; `OAK_UPDATE_REPO` at build time can name another repository or `none`) at start and every 10 minutes (`src/update.rs`). The refresh button beside the version on Home checks at once. The check asks GitHub's API anonymously. Only when GitHub turns that down (a private repository or a rate limit) does Oak try the machine's existing GitHub login, in this order: `OAK_GITHUB_TOKEN`, `GITHUB_TOKEN`, `GH_TOKEN`, `gh auth token`, then git's saved login for `github.com`. A download asset is fetched from GitHub's storage after a redirect, and the token is not sent to the storage host. `OAK_UPDATE_API` points the updater at a stand-in server; no login is sent there. `OAK_NO_UPDATE=1` turns update checks off.

On Windows, if Oak is running inside its Git checkout, it also fetches that checkout’s configured Git remote using Git’s existing credentials and configuration. Fetching does not change the working tree or push anything. Choosing the upstream update fast-forwards the checkout and builds Oak locally with Cargo, which may download dependencies.

Every release asset download is checked against its SHA-256 sum. If the release has no SHA-256 sum for this build, the update stops. If the downloaded bytes do not match the sum, the update stops and says `nothing was changed`. On a match Oak replaces its executable (on Windows, the old file is renamed aside and cleaned up at the next start). An update replaces Oak alone; plugins are not part of the release and keep working. Details are in [../development/releases.md](../development/releases.md).

### MCP servers, vaults and plugins

- **MCP servers (protocols):** a loaded stdio server is a child process started with the command, arguments, environment and working directory in its protocol file; an HTTP server receives requests at its URL with the headers in its file, including `${VAR}` values taken from Oak's environment. The server sees the tool calls and their results for conversations that load its kit. One connection per server serves every conversation, and a server that exits is started again once. Protocol stderr is kept in `protocol-logs/`.
- **Vault:** when a plugin vault is connected, Oak sends logins and keys to it and asks it for access tokens. The vault's plugin and server receive those secrets.
- **Remote control** (off by default): while it is on, the titles, folders and contents of the conversations a signed-in phone opens pass through the command center to it. The command center passes them on without storing them. It keeps each phone token only as a hash, and the Music library the phone shares. [Notifications](phone.md#notifications) an agent or script sends pass through it to Apple's, Google's, Mozilla's or Microsoft's push service, encrypted so that only the phone reads them; it keeps the address each phone gave for them. Files sent from a phone are in `phone-files/`. See [Oak on a phone](phone.md).
- **Other computers** (on by default, with a command center): this computer's name and system are shown to the other computers on the command center. Once you accept one, it is told your models and the folders used lately, and it can start agents here, which use files and run commands as yours do, and may use your desktop, windows and browser tabs without asking if attachments are auto-approved on that computer. Those conversations and their pictures pass through the command center to it, which stores only who is connected to whom. See [Other computers](computers.md).
- **Plugins:** a plugin runs in Oak's process and can read and write files, use the network, call Oak's host functions and draw on the window. It receives the data its hooks and parts are given, which includes conversation and prompt information where its extension point allows.

## Plugin and protocol trust

### Plugins

A plugin is code with all of Oak's rights. It runs in Oak's process as a dynamic library and is not sandboxed. Only install plugins from sources you trust. A plugin can add tabs, themes, fonts, roles, cloud backends, session kits, vaults, settings sections, gates, rewriters, model providers, composer boxes and hooks (`src/plugins.rs`).

Plugins load from the `plugins` folder in Oak's data folder, the folder beside Oak's executable, and folders named by `OAK_PLUGINS`. Each library is loaded from a copy in `plugin-copies/` so the original file can be rebuilt or replaced while Oak runs; libraries are never unloaded. A plugin switched off on Home's Plugins tab is not initialised, but its library file is read to identify it. `oak --no-plugins` and `OAK_PLUGINS=off` start Oak without any plugins. Author guidance and the interface contract are in [../PLUGINS.md](../PLUGINS.md); host internals are in [../development/plugins.md](../development/plugins.md).

### Protocols and MCP servers

Protocols are external MCP servers or Oak's own built-in Browser, Window and Blender kits (`src/mcp.rs`). A stdio MCP server is a program on your machine with your rights; an HTTP MCP server is a remote service that receives the tool calls sent to it. Only add protocol files for servers you trust. A protocol switched off in Home's Protocols tab is listed in `protocols.json` and is not started or offered to conversations. Oak answers a server's `ping` and passes no roots; it declines sampling and elicitation requests from servers. Loading a kit is explicit: the model calls `LOAD`, and the kit's tool then runs as an Oak call.

The Browser, Window and Blender kits have their own trust warnings: the browser can act as the user on sites and see their logins, and attached windows are the user's real windows. See [browser-and-window.md](browser-and-window.md).

## Clearing data and starting clean

- **Scratchpads:** clear an idle scratchpad from Home's conversation row menu, or set Settings → `Scratchpads` → `Clear when idle for` to empty them automatically. Clearing deletes the files in `.oak/tmp/tempN` in parallel, keeps the folder itself, and shows its progress in Settings and on Home.
- **Conversations:** deleting a conversation asks first. The conversation, its side chat, its agents, its transcript files and the pictures no other conversation uses are removed, and its background tasks are killed before the conversation file is removed.
- **Accounts:** remove or sign out an account from its card on Home. Removing an account also removes its saved logins or keys from this machine (or from the vault, when shared).
- **Plugins and protocols:** remove the library from `plugins/` or the protocol file from `protocols/` after switching them off, or start with `oak --no-plugins`. Disabled protocols are listed in `protocols.json`.
- **Old data:** delete files or the whole data folder while Oak is closed to remove local data. Files are not uploaded by Oak for backup. Data already sent to a provider is subject to that provider's policies.
- **A fresh folder:** run `OAK_DIR=<scratch folder> oak` to start a separate Oak with a new data folder, beside any running Oak and without touching the main one.
- **Pictures and image caches:** delete `images/` files only when no conversation, fork, side chat or revert still needs them; the file names are content hashes and conversations refer to them by name. `image-temp/` copies are temporary and swept automatically.

## Where to go next

| Topic | Doc |
| --- | --- |
| Data folder formats, conversation files and saves | [../development/storage.md](../development/storage.md) |
| Releases, updater and Linux packaging | [../development/releases.md](../development/releases.md) |
| Providers, accounts and usage limits | [providers-and-accounts.md](providers-and-accounts.md) |
| Browser, Window and Blender trust warnings | [browser-and-window.md](browser-and-window.md) |
| Tools and protocols as seen by the agent | [agent-and-tools.md](agent-and-tools.md) |
| Writing plugins | [../PLUGINS.md](../PLUGINS.md) |
| Plugin host internals | [../development/plugins.md](../development/plugins.md) |
| Protocol and tool internals | [../development/protocols.md](../development/protocols.md) |
| Updating Oak | [getting-started.md](getting-started.md) |
| Documentation index | [../README.md](../README.md) |
