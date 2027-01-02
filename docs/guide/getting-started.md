# Getting started with Oak

Oak is a coding agent app for Windows, Linux and Android. One Rust executable opens a window where you work with AI models in conversations that can read, change and run code in a folder you choose. This guide takes you from installing Oak to a first working conversation.

## What Oak needs

- **Windows:** Windows 10 or 11 with Git for Windows. Oak's commands run in Git Bash.
- **Linux:** a desktop with X11 or Wayland. Oak's commands run in `bash`.
- **Android:** Android 8 or later on a 64-bit ARM phone. Commands run in Android's own `sh` with its basic tools, and in Oak's own folder or the phone's shared storage. See [On a phone](interface.md#on-a-phone).
- **To build from source:** a recent stable Rust toolchain (edition 2024). Full build details are in [development/build-and-test.md](../development/build-and-test.md).
- **Optional for the agent's tools:** Chrome, Chromium, Brave or Edge for `FETCH` `render`, `SCREENSHOT` and the `BROWSER` kit; `curl` on the `PATH` for `SEARCH`; on Linux, `Xvfb`, `xdotool` and ImageMagick for off-screen GUI testing, `parec`, `pw-record` or `arecord` for dictation, and `pactl` or `wpctl` for the volume.

Oak keeps settings, conversations and accounts in a local data folder: `%APPDATA%\oak` on Windows, `~/.config/oak` (or `$XDG_CONFIG_HOME/oak`) on Linux, or the folder named by `OAK_DIR`. See [data-and-privacy.md](data-and-privacy.md) for what it stores. Only one Oak window runs per data folder: starting Oak again raises the running window instead.

## Installing Oak

### From GitHub Releases

Releases are published on the [oak_public GitHub Releases page](https://github.com/thooton/oak_public/releases). Each release provides Windows and Linux builds, with a `.sha256` checksum beside each file:

- `oak-windows-x86_64.exe`: the Windows app. Put it in place of `oak.exe`, or run it directly.
- `oak-linux-x86_64.tar.gz`: the Linux bundle. Unpack it anywhere and run `./oak`; or run `./install.sh` to add it to the application launcher and to `~/.local/bin/oak`. `./install.sh --uninstall` removes those entries.
- `oak-linux-x86_64`: the Linux binary by itself, the asset the updater installs.

The Linux bundle needs no extra libraries to start: it links only glibc and libgcc_s, and uses the system's OpenGL, X11 or Wayland and libxkbcommon. Fonts, pictures, the system prompt and TLS are built in. A Chromium-based browser on `PATH` enables `FETCH` `render` and `SCREENSHOT`. The bundle is built by `linux/package.sh`.

### From source

With Rust installed, run `cargo run --release` from the repository. Build requirements, `build.rs`, the bundled ripgrep and the test commands are in [development/build-and-test.md](../development/build-and-test.md).

### On Android

Open `oak-android-arm64.apk` from the [latest release](https://github.com/thooton/oak_public/releases/latest) on the phone and allow the browser or file manager to install apps. Google Play Protect warns about the app's old target version; **More details** has **Install anyway**. To build it from source instead, see [development/build-and-test.md](../development/build-and-test.md#android).

## First start

Oak opens to Home: a wallpaper with the Settings gear and the menu button in its bottom right corner. To start a new conversation, click the `+` tab at the end of the tab strip, press Ctrl+T, or use the **New conversation** button of the Antigravity theme. The **New conversation** screen opens with the message box at the bottom. In the [Oak look](interface.md#the-oak-look) each `+` opens a New tab of its own, with the message box in the middle and the choices below around it.

### Where it runs

One choice on the New screen is the kind of conversation (in the Oak look a picker at the right under the message box, with the less common kinds under **More**):

- **Agent**: works in the folder you choose. This is the standard coding-agent conversation. In the Oak look it can also have **No folder**: it then works in one Oak makes for it, under `work/` in the data folder, which goes with the conversation if nothing was left in it.
- **Chat**: web search and fetch only; no access to files, commands or the browser. A chat has no folder, no goal and no system prompt role.
- **Super agent**: runs subagents in a folder on this machine. Give it a name and a folder; it coordinates subagents to get a larger task done. See [agent-and-tools.md](agent-and-tools.md).
- **Code Mode**: experimental; the model works in a folder by running JavaScript in a persistent Node.js REPL, with Oak's tools as functions. When Node.js is missing the choice is shown greyed out, and its hover text says that Node.js 18 or later is needed.
- **Mini SWE**: works on an issue in a local folder with a mini-SWE-agent-style prompt and one Bash tool. It has no system prompt picker.
- **Skydive**: controls your desktop, by voice too.

A plugin can add its own kinds. The other choice, beside it, is where it runs:

- **Local**: on this computer.
- A [connected computer](computers.md) or the command center, when there is one. It starts an **Agent** there.
- **Cloud**: a Claude Code session in Anthropic's cloud on one of your Claude accounts; it needs a Claude sign-in. A plugin can add other cloud services.

### Folder, provider, model and effort

For a local **Agent** or **Code Mode** conversation, the screen shows these fields:

- **Folder**: type the working folder or use **Choose…**. The folder must exist (only the Oak look starts without one). `~` expands to your home folder.
- **Provider**: the providers that have models available, each with its logo. A chat hides providers that cannot serve a chat, and Code Mode hides providers it cannot use.
- **Model**: the chosen provider's models. Some entries carry a note on hover, such as a limited-time offer or a plan restriction. If models fail to load, **Retry** appears.
- **Effort**: the effort levels the model supports. A model without levels says **Not supported by this model**.
- **System prompt**: the role prompt for the conversation. Built-in roles are **Normal** and **Normal codex**; plugins can add more. `+` adds a custom prompt; right-click a custom prompt to edit it. Each conversation keeps its own copy of the prompt it started with. Quick and Freebuff use their own prompts; some Antigravity models use Antigravity's prompt, and the screen says so.
- **Allowed tools**: an expandable list with a **Search tools…** field and checkboxes grouped by tool family. A check means the tool is allowed, not that it is loaded or usable with this model. Model and kit requirements still apply. The choices are saved as the default for new conversations; each conversation keeps its own copy.

A **Super agent** has a **Name** field, then Folder, Provider, Model and Effort, and a **Create** button; sending a first message from the message box starts it too. It has no system prompt picker or Allowed tools and always uses the super-agent role. A **Chat** shows only Provider, Model and Effort. The system prompt picker and Allowed tools appear for a local Agent and Code Mode.

## First conversation

Type in the message box and press Enter to start. Shift+Enter adds a new line. The `+` button left of the box attaches files, and you can paste images or drop files on the window. When the folder or model is missing, the screen says why (`Folder required`, `Folder not found`, `Model required`, `Name required`) instead of starting.

After sending, the conversation opens as a tab:

- The **transcript** fills the centre. Replies stream in with thinking, tool calls, tool results and text.
- The **session box** at the top left shows the title, folder, provider, model, effort and fallbacks, plus the goal, progress meters, agents and notes when present. A double-click on the title renames it; a click on the folder opens it in the file manager.
- The **message box** stays docked at the bottom. Its buttons are `+` to attach, pause and Stop on the left; **Settings** sits in the corner; the smart context box and account usage box sit on the right.
- The **Notes** and **Tasks** boxes sit under the session box and show the session's notes and background tasks.
- **Slash commands** work only at the very start of the message box: `/goal <goal>` sets a goal and `/swarm <task>` starts a swarm. Both are refused where they do not apply.
- If the model asks for one of your own windows or browser tabs, a **Permission** card appears at the end of the transcript with the reason and choices. Nothing is attached until you click **Allow**; the model asks again for each request.

The agent runs Oak's tools in the working folder. Files it changes and commands it runs are shown in the transcript; a background task can keep running after its turn ends.

## A quick tour

- **Home** (the first tab, Alt+H) has the wallpaper and the menu with conversations, cloud sessions, plugins, protocols and provider accounts. Its **Conversations** tab searches titles and folders with Ctrl+F. The gear opens Settings; the corner menu button (or Alt+H on Home) opens and closes the menu.
- **Tabs** hold Home, open conversations and plugin tabs. Click a tab to switch; the `x` or a middle click closes it; drag to reorder. Ctrl+W closes the shown tab, Ctrl+Tab and Ctrl+Shift+Tab cycle, Ctrl+1 to Ctrl+8 pick a tab and Ctrl+9 picks the last. Ctrl+Shift+T reopens a closed tab. Closing a tab never stops its conversation or loses its draft.
- **Themes** are Oak, Liquid Glass and Antigravity, chosen in Settings; plugins can add more. The Antigravity theme replaces the tab strip with a sidebar and Home with a desktop of tiles and a dock.
- **Settings** opens from the gear in a conversation's bottom left corner or in Home's bottom right corner. It holds theme, font, wallpaper, zoom, prompt cache, fast browsing, notes, scratchpads and other global options; plugin settings live on Home's Plugins tab instead.
- **Side chats** open from the speech-bubble button in the title bar; they show a forked copy of the conversation in a resizable pane on the right.
- **Updates** are described below.

## Updating Oak

Oak checks the GitHub releases for its own repository at start and every 10 minutes. The refresh button beside the version on Home (`v<version>`) checks at once; its tooltip names the repository and the check state. When a newer release exists, Oak shows **Update available <current> → <new>** in Home’s menu, the sidebar footer, or the top bar, depending on the layout. A click downloads the build for this machine, checks its SHA-256 and replaces Oak's executable; the label then becomes **Restart to update**. Restarting pauses active conversations and resumes them in the new build.

On Windows, **Restart to update** also appears if a newer Oak executable is installed while Oak is running. If you run Oak from its Git checkout, Oak checks that branch’s upstream too. The installed or published update takes priority; newer upstream commits appear as a smaller, versioned **Upstream** option, or as **Pull and rebuild** when there is no release update. Choosing it fast-forwards a clean checkout, builds and installs Oak with Cargo, and leaves you in the current app until you click **Restart to update**. There’s no automatic pull, build, or restart.

On Android, **Update available** is at the top right. A tap downloads and checks the new app, then Android asks before installing it, the first time also whether Oak may install apps. Installing closes Oak, so let running conversations finish first. If you cancel, **Install update** asks again. An app signed with another key than the releases can't be updated; Oak says so.

An update replaces Oak alone. Plugins are not part of the release and do not need rebuilding: the plugin interface only grows, so installed plugins keep working. Set `OAK_NO_UPDATE=1` to turn update checks off. Release process and updater details are in [development/releases.md](../development/releases.md).

## Where to go next

| Topic | Doc |
| --- | --- |
| Window, Home, tabs, themes, settings and transcript behavior | [interface.md](interface.md) |
| Conversation kinds, message controls, goals, notes, smart context, forks and side chats | [conversations.md](conversations.md) |
| System prompt roles, Allowed tools, the tool catalog, subagents, super agents, Code Mode and protocols | [agent-and-tools.md](agent-and-tools.md) |
| Providers, accounts, sign-in, rotation, limits, fallbacks, AWS Quick and Cloud sessions | [providers-and-accounts.md](providers-and-accounts.md) |
| Browser, Window and Blender tools | [browser-and-window.md](browser-and-window.md) |
| Swarms and the coordinator/member team | [swarms.md](swarms.md) |
| Data folder, privacy, secrets and what leaves the machine | [data-and-privacy.md](data-and-privacy.md) |
| System overview for contributors and agents | [../ARCHITECTURE.md](../ARCHITECTURE.md) |
| Building, testing and CLI flags | [../development/build-and-test.md](../development/build-and-test.md) |
| Writing plugins | [../PLUGINS.md](../PLUGINS.md) |

The full index and documentation rules are in [../README.md](../README.md).
