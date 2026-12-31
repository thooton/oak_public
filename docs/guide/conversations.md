# Conversations

A conversation is one ongoing exchange with a model: its transcript, working folder, system prompt, notes, goal and tools. Oak keeps each conversation in its own file and opens it in a tab next to Home.

## Starting a conversation

The New screen starts every conversation. One choice is what to start:

- `Agent` starts a conversation in a folder. This is the default kind.
- `Chat` starts a conversation with no folder, role or goal.
- `Super agent` starts a coordinating agent in a folder, under a name.
- `Code Mode` starts an experimental JavaScript REPL conversation in a folder.
- `Mini SWE` starts a local coding conversation with the mini-SWE-agent-style prompt and one `bash` tool.
- `Skydive` controls your desktop, by voice too.

The other (`Runs on`; in the Oak look the picker left of the kind) is where it runs:

- `Local` is this computer.
- A [connected computer](computers.md) or the command center runs an agent in its own Oak.
- `Cloud` starts a Claude Code session in Anthropic's cloud on one of your Claude accounts.

Everywhere but `Local` only `Agent` can be started. Plugins can add kinds, which say themselves where they run, and cloud services. Each choice has its own form below. In the Oak look, the kinds after `Super agent` are under **More**.

For a local `Agent` and `Code Mode`, the form has:

- `Folder`: the working folder where the agent works. `Chooseâ€¦` opens a folder picker, and a leading `~` expands to the home folder. Starting without a folder says `Folder required`; a folder that does not exist says `Folder not found`.
- `Provider`, `Model` and `Effort`: the provider, model and thinking effort for the conversation. Only models allowed for the chosen kind are offered. Effort levels belong to the model; a saved level the model lacks shows its nearest level, and a model without effort says `Not supported by this model`.
- `System prompt`: `Normal`, `Normal codex`, and any roles that plugins add. `View presetsâ€¦` opens the built-in and plugin templates without changing your selection (each is self-contained and has an `Edit copyâ€¦` button). `+` adds a custom named prompt; right-click a custom prompt to edit it (right-click a built-in preset to view or edit a copy). Prompts are sent verbatim with only the variables and blocks you write expanded (`{{window}}`, `{{agents}}`, `{{swarm}}`, `{{mcp}}`, `{{mode}}`, `{{memory}}`, etc.) and nothing appended. A custom prompt is copied into each conversation that uses it, and editing it affects new conversations only. A super agent always uses `prompts/super.md`. Quick, Freebuff and Antigravity's own harness show a note that they use their own prompt or handle the preset differently.
- `Use only Freebuffâ€™s tools` appears under `Effort` for Freebuff. It skips Oakâ€™s setup briefing and extra tool bridge. The choice is saved as the default for new Freebuff conversations and does not change existing ones.
- `Allowed tools`: a collapsed list with a `Search toolsâ€¦` field. Each group has a count, and a check means allowed, not that the tool is loaded or usable with this model. `Model and kit requirements still apply.` Choices on the New screen are saved as defaults for new conversations. Opening the list scrolls the form to the bottom, and the wheel inside the list does not scroll the form. This is a tool control, not a sandbox: another allowed tool, such as EXECUTE, can still perform overlapping operations.

For `Super agent`, the form has a `Name` field (up to 40 characters), `Folder`, `Provider`, `Model`, `Effort` and a `Create` button. It has no `System prompt` or `Allowed tools` rows and always uses `prompts/super.md`. The name becomes the conversation's title and is kept. Sending a first message creates the super agent as well. `Chat` shows only the provider, model and effort rows. `Code Mode` is greyed out with a note when Node.js 18 or later is not found.

Starting requires a model, and a valid folder except for `Chat` and `Cloud`. Sending the first message, or a slash command, starts the conversation. `/goal` and `/swarm` on the New screen start a new conversation whose title is the first line of the text after the command, cut to 60 characters. The New screen's choices for model, effort, folder, prompt and allowed tools are saved in settings as the defaults for the next conversation.

## Conversation kinds

### Local folder

A local `Agent` works in the chosen working folder with the full tool set allowed by its model and `Allowed tools`. Relative paths, commands and new tasks resolve from that folder. `CD` can move the working folder for the rest of the session. Each session gets a scratchpad at `.oak/tmp/tempN` in its working folder for scripts, downloads, screenshots and logs; Settings â†’ Scratchpads can clear idle ones.

In the Oak look, open **Options â†’ Work in a worktree** on a New tab for **Agent**, **Code Mode** or **Mini SWE**. Pick a Git folder with an existing commit. When you send the first message, Oak checks out that folder's committed `HEAD` in a separate Git worktree, on a new local `oak/<id>` branch. Staged, unstaged and untracked changes aren't copied. If you chose a subfolder, Oak starts there in the new checkout. If checkout fails, the conversation doesn't start and your draft stays put. The option is off by default and applies only to that New tab.

The worktree isolates files, not permissions. It lives in `worktrees/` under [Oak's data folder](data-and-privacy.md#what-oak-stores), outside the scratchpad. Closing or deleting the conversation does not remove the checkout or its branch. When you're done, you can remove the checkout with `git worktree remove <path>` from the original repository and manage the branch separately.

### External workers

`oak-worker` sends a turn to an External conversation in the running Oak desktop app. Use the same Windows or Linux user and `OAK_DIR` as Oak. Open **Home â†’ External**, next to **Conversations**, to watch the live transcript or step in. A worker does not open a new window or switch away from the selected conversation.

PowerShell example (use the installed executable's full path if it isn't on `PATH`):

```powershell
oak-worker run `
  --name '[AGY] j71_ch2_census' `
  --task-file 'C:\tasks\census.md' `
  --report-file 'C:\tasks\census-report.md' `
  --cwd 'C:\projects\census' `
  --model freebuff
```

- `--task-file` is UTF-8. `--cwd` is an absolute working folder, not a sandbox: commands still run with your OS user permissions. Use trusted prompts and a separate worktree for workers that must not share edits. File and shell tools respect Oakâ€™s **Allowed tools**. Interactive questions, desktop attachments and tools that spawn agents or recurring work are unavailable.
- `--model` takes any model you can pick in Oak: its exact ID, or a provider signed in to (`claude`, `codex`, `antigravity`, `openrouter`, `musecode`, `nodeclub`, `freebuff`, `refuseless`, `quick`, `local`, `plugin`). A provider means the selected model if it belongs to it, or its first one. `oak-worker models` lists every ID with its provider and effort levels, separated by tabs.
- `--effort` sets the effort: `minimal`, `low`, `medium`, `high`, `xhigh`, `max` or `ultra`, whichever the model has; a level it lacks is an error that names the ones it has. Without it, a new worker gets Oak's selected effort, as near as the model has it. On a local model `low` turns thinking off.
- Freebuff is the default for a new worker and always uses **Use only Freebuff’s tools**. Claude and Codex models require a custom system prompt named `GOOD PROMPT SWARMNOTE` (add it under **System prompt** on New if missing); the others use it when there is one, else Normal. Quick and Antigravity’s Gemini models keep their own prompts. Gemini’s commands run in the foreground for up to 10 minutes, unless it starts them as daemons.
- `--model local` runs on the model of the llama.cpp server added in Oak; its exact ID (`local/<alias>`) works too, and another `local/` ID is refused. Oak asks the server which model it serves before a new session starts.
- Pass `--session ID` to append a turn to an idle External conversation in the same working folder. Its model and original prompt stay fixed; omit `--model` or repeat the original provider/model. `--effort` changes its effort from that turn on; without it, the effort stays. The name updates. Ordinary conversations cannot be used through the CLI.
- No time limit applies unless you pass `--timeout SECONDS`. Use **Interrupt** in the app, `oak-worker stop --session ID`, or stop the CLI process. Oak stops the turn and kills its managed background commands when the turn ends. A killed CLI cannot print a footer; find its ID with `oak-worker list`. `oak-worker status --session ID` reports the state, number of CLI turns, elapsed seconds and last tool name.
- For `run`, stdout is a UTF-8 footer: `OAK_STATUS`, `OAK_SESSION`, `OAK_TURNS`, `OAK_ELAPSED_SEC`, `OAK_REPORT`, then a bounded summary between `OAK_SUMMARY_BEGIN` and `OAK_SUMMARY_END`. The report contains the full response text available from that turn, without tool logs. Exit codes: `0` ok, `1` error, `2` timeout, `3` cancelled. A timed-out or cancelled session can be resumed with `--session` after it stops.

### Chat

A chat is a conversation without a project. It has no working folder, role, goal or scratchpad. Its system prompt is `prompts/chat.md` whole; its only tools are WEB (`search`, `fetch`) and ASK. Every other tool, including file tools, EXECUTE, tasks, DISPLAY, SCREENSHOT, CD, goals, heartbeats, progress, LOAD, UNLOAD and kits such as subagents and the browser, is refused at run time, whatever the model calls. Goal commands are dropped. Chat does not accept Freebuff or plugin-provided models, and its tab has a speech-bubble icon. A side chat of a chat is also a chat. Home says `Chat` for it instead of a folder.

### Temporary conversations

In the Oak look, the dashed bubble beside **Settings** opens a temporary New tab. It starts any of Oak's own kinds of conversation, which is in no list, search or schedule and is deleted when its tab closes (one still working asks first). It lasts across restarts while its tab is open. **Keep** over it makes it a conversation like the others, and so is a fork of it.

### Super agent

A super agent is a conversation in a folder that coordinates other agents. Its role is `prompts/super.md`, saved as `"role": "super"`, so its subagents run in the same folder with the same role. It uses the Super agent view: user messages and its replies as a text conversation, its tool calls and thinking kept out, its subagents listed with model and effort pickers, and a `Local controls` section for the usual session controls. `Super agent` is not offered in the `System prompt` row on the New screen. A super agent cannot run `/swarm`. See [agent-and-tools.md](agent-and-tools.md) for subagents and [orchestration.md](../development/orchestration.md) for the implementation.

### Code Mode

Code Mode is experimental. It works in a folder, and its one tool is REPL: the model writes JavaScript, and every other tool is an async function inside the script (`await READ({path})`, families by `action`), with helpers such as `$` for the shell and `file`, `edit`, `write`, `log`, `searchTools` and `describeTool`. It uses the user's own Node.js 18 or later (`OAK_NODE`, then PATH and the usual install folders) and refuses to start without it. A direct call to another tool is refused; calls from a script go through Oak's usual checks.

One persistent REPL context lasts for the conversation. After each script its variables are saved under `code-mode/` in the data folder and restored after a restart or a new host; promises, closures' hidden state and similar values that cannot be saved are named in the result. A script stops after 10 minutes, not counting ASK waits; an interrupt or Stop stops it, and a loop that never awaits has its host restarted. A host unused for 15 minutes is stopped. Freebuff is not offered, subagents are ordinary agents, and a side chat starts from a copy of the snapshot. The Home row says `<folder>, Code Mode`.

### Mini SWE

Choose `Mini SWE`, pick a folder and model, and send the issue you want it to solve. Oak replaces its normal system prompt with the one-line [mini-SWE-agent v2 CLI prompt](https://github.com/SWE-agent/mini-swe-agent/blob/main/src/minisweagent/config/mini.yaml) and adds an adapted workflow to the first message the model sees. The text you typed stays unchanged in the transcript.

The only tool is `bash`. Each call starts a fresh shell in the selected folder and returns its exit code and combined output as JSON. Commands run on this computer under Oak's command guards, not in a sandbox, and are stopped after 30 seconds rather than moved to the background. The model ends the turn by calling `echo COMPLETE_TASK_AND_SUBMIT_FINAL_OUTPUT` on its own. You can then send a follow-up in the same conversation. Quick, Freebuff and plugin-provided models are not offered. `Allowed tools` can disable Bash, which also stops Mini SWE from making more requests until it is enabled; goals and swarms aren't available.

### Cloud

`Cloud` on the New screen starts a Claude Code session in Anthropic's cloud, on one of your Claude accounts. Plugin cloud backends add their own choices there. Cloud sessions without the needed account or service are unavailable with an explanation. Sessions are listed on Home's Cloud tab, and Oak only relays their transcript; local controls such as revert do not apply. Starting, viewing, stopping and carry-over are described in [providers-and-accounts.md](providers-and-accounts.md).

### Plugin conversations

A plugin can add a choice to the New screen that starts its own kind of conversation, with its own form. Plugin conversations open as a plugin tab. See [../PLUGINS.md](../PLUGINS.md) for the plugin author side.

## The session box

The session box sits at the top of a conversation, left of the transcript. **Top bar (Max)** uses a compact box on the right with the conversation icon, a single-line title, the working folder, goal and background tasks. Its **More session info** link hides the box and opens the full sidebar; its Overview includes the same Tasks dropdown. Meanwhile model, effort and fallbacks stay available below the message box. See [the Oak layout](interface.md#the-oak-look).

The full session box holds:

- The title, with double-click or right-click `Renameâ€¦` to rename the conversation.
- The folder. A click opens it in the system file manager; the right-click menu has `Open folder` and `Copy path`. A folder that no longer exists can only be copied.
- The provider, model and effort pickers. Switching provider or model resets the prompt cache and is not written to the transcript. A conversation keeps its effort, fitted to the new model's levels.
- `System prompt: <name>`, the preset the conversation was started with or the custom prompt's name. Open the transcriptâ€™s `instructions loaded` row to see the rendered text Oak recorded for that request. Existing cached prompts keep the text already sent until the cache prefix is rebuilt.
- `Fallbacks`, described below.
- `Checker`, a model and an interval: another model that checks the agent now and then. While it finds the agent non-compliant, a red `NON-COMPLIANT` banner tops the box; click it for why. See [Checker](agent-and-tools.md#checker).
- `Allowed tools`, collapsed. Changes here are saved to this conversation, while changes on the New screen change saved defaults. Disabled tools and actions are left out of new definitions and blocked at dispatch, including calls from an older request, though old messages and a provider's own tool descriptions can still mention them.
- `goal` and the notes and tasks boxes, described under `Goals` and `Notes`.
- Agent rows for the subagents this conversation started, with a dot while one works, a terminal prompt while its background tasks run, a spinner while it pauses and a paused mark once paused (none once stopped); a click opens its conversation. The Advisor row is purple and shows its state; an `Advisor Nudges` switch appears in the session box once the Advisor kit is loaded.
- Progress meter rows, described below.
- Heartbeat rows, each reading `beat every <interval>, <message>`; right-click to stop one.
- Provider notes, such as `Uses its own agent and system prompt`, `Limited tools; no notes, heartbeats, progress meters, subagents, or screenshots.`, or `Code Mode (experimental): ...`.
- A swarm row on a coordinator or member, showing the swarm title or the member's name and opening the coordinator.

A subagent's session box shows its parent and, on the parent's row, its agents. A side chat has only its transcript and message box, not the session box.

### Fallbacks

`Fallbacks` lists backup models in priority order. Hovering shows the list; clicking opens it with `Move up`, `Move down`, `Remove` and `Addâ€¦`, where `Addâ€¦` offers the models the provider row offers, minus the conversation's own model and models already listed. Changes are saved at once.

A conversation keeps its fallback list through forks and side chats; subagents start without one. When a request fails for good, or every account of its provider is at its limit, the conversation moves to the first fallback that is not its current model or one that failed this turn, that can run here, and that can take a request now. The request is sent again there. The move keeps the effort, leaves a cold cache, does not tell the model, and adds a transcript line `fell back to <model> on <provider>, after: <why>`. The conversation stays on that fallback. During a usage-limit wait, a fallback added or becoming available can take over too. A reply clears the turn's failed list; with none left the turn fails or waits for the reset. A model the user picks meanwhile goes first, and a safety refusal or interrupt never falls back. See [providers-and-accounts.md](providers-and-accounts.md) for limits and [providers.md](../development/providers.md) for the selection logic.

### Progress meters

The model can start progress meters with PROGRESS. A meter runs a shell command when set up and then on an interval. The last non-empty line the command prints gives the value: `x/y`, `N%` or a plain number, followed by optional note text. The session box shows the label on the left, the value on the right and a thin bar for `x/y` and `N%` values. Hovering shows the note, command, interval and last failure; a red `!` marks a failed last run. Right-click to remove a meter. A session holds at most 12 meters, and one run is killed after 120 seconds.

## The message box

The message box sits along the bottom of the conversation and grows as the text grows. Enter sends; Shift+Enter adds a line. Its left button column holds attach, pause and Stop.

### Attachments and drafts

Attach files with the paperclip button or by dropping them on the window (`Drop files to attach them`). Pasted images become attachments too. Attachments show in a strip above the message box and can be removed before sending.

Images sent in a message are saved as files in the data folder and copied to `image-temp/`; a text block right after each image tells the model the copy's path and that it is deleted in one minute, so the model can copy it to its scratchpad to keep it. The model's context receives the image normally.

Each conversation keeps its own draft and attachments while Oak runs. Closing the tab does not discard them. Drafts last only while Oak runs, so they do not survive a restart (on Android they do).

### Queueing and steering

Messages sent while Oak works are queued for the next request. A notice above the message box reads `<N> messages queued, next request` (or `awaiting answers`) and has an `Interrupt` button. **Ctrl+Enter** instead of Enter keeps a message for the next turn: what Oak is doing now goes on without it, and it is sent once Oak ends its turn (with a goal, before the goal is carried on), with a note to the model that it was written before that end and may not answer it. Oak idle, Ctrl+Enter sends like Enter. Commands (`/goal`, `/swarm`) and cloud sessions take no notice of it. Queued messages appear as cards in the transcript: `queued`, `queued for the next turn`, or `sent to Quick, read at its next step` when a running Quick turn has taken the message. Hover a card to edit it with the pencil button (`Save` or `Cancel`) or remove it with the X.

`Interrupt` stops the current work and sends the queued messages next. After an interrupt, queued user messages are taken in order as the next user turn. A safety refusal or a usage limit has its own retry behavior; see [providers-and-accounts.md](providers-and-accounts.md).

### Pause and Stop

The pause button waits for the current request and its running commands to finish, keeping the reply; clicking it again, now showing Resume, continues. Pausing a conversation also pauses its subagents, and a spinner shows while the pause is taking hold. A pause survives a restart, including one requested while a request was still running.

The Stop button stops everything at once: it discards the reply streaming in, kills running commands and the session's background tasks, and pauses the session. Resume asks for the dropped reply again. A stopped conversation says `Stopped` at the end of its transcript and has no sign in the lists or on its tab. Stop is unavailable while the session is paused.

### Dictation

In the Oak look, the microphone beside send (or Ctrl+D) writes down what you say, at the cursor. The words show in grey italics while you speak and may still change until a pause. **Stop** (Ctrl+D again) makes them part of the message, the arrow (Enter) also sends it, and the X (Esc) drops them. It goes on in its tab while you are elsewhere in Oak: a box in the title bar, left of the window's buttons, then shows a waveform and the elapsed time. Click it to go back, or its stop button to end it there; the words wait in the tab they were for.

The words are written by Hex (from anoma.ly) on this computer; nothing said leaves it. On Android the phone's own speech recognizer writes them, which may send what you say to its maker (usually Google). Without Hex, the microphone offers to install it. On Linux Oak records with `parec` (pulseaudio-utils), `pw-record` or `arecord`, whichever is there first. The first dictation downloads its speech model (about 730 MB), and what you say meanwhile is kept and written after. Right-click the microphone to pick another model or language, or to leave out "um" and "uh".

Its menu also has **Claude**, which sends what you say to Anthropic on your Claude login (a subscription, not an API key), as Claude Code's voice mode does. It downloads nothing, but it is not a public service: it may change or stop working, and Anthropic may not want it used from other apps.

The Dictation plugin's own microphone is not shown in this look.

### Revert and rewind

The revert icon on a message you sent asks `Remove this message and all later messages? Files are unchanged.` Confirming removes that message and everything after it from the conversation and restores the message as a draft, with its attachments, ahead of anything already in the message box. Edit it and send again to resend. Files on disk are never changed. What Oak is doing stops.

In a local conversation, right-clicking a message or one of the model's items also offers `Revert to before this`. It removes that item and everything after it, stops whatever Oak is doing, and leaves files unchanged. `Fork from here` sits beside it and copies the conversation up to just before that point instead, leaving the source alone. Cloud sessions and the super agent view do not offer these transcript controls.

## Replies and transcript

Replies stream as they arrive. Text, thinking, tool calls and tool results appear as transcript blocks in order. Tool calls show a summary row and can be opened for their input and output; thinking is kept in its own block. The short updates Claude writes for you between its tool calls are shown as messages, although its API sends them as thinking. In the Oak look, task updates that arrive during a run of steps are shown inside its [work dropdown](interface.md#the-oak-look). Markdown is rendered, links to files open them, and images appear as pictures. Right-clicking a file name in a tool row, a DISPLAY file link, or path-like text in a reply's inline or fenced code offers `Copy path`.

Some blocks and lines are Oak's own marks rather than model text: a summary mark where Smart context summarized older messages and a line where its part ends; a cleared-output placeholder `[Old tool output, cleared to save context. Run the tool again if you need it.]` for older tool results; marks for goal changes, effort changes, a fallback, an account rotation, a usage-limit wait, the start of a swarm, and Quick compaction. A message that ends a turn has a bar with copy and its sent time; hovering shows the full date and time.

A safety classifier's refusal is retried like a failed request, then again every minute and a half, and never falls back to another model. See [interface.md](interface.md) for transcript rendering controls and [agent-and-tools.md](agent-and-tools.md) for tool behavior.

## Slash commands

The desktop message box recognizes `/goal <goal>`, `/swarm <task>`, `/export [file name]`, and any slash commands registered by loaded plugins at its very first character. The command must be followed by a space, a line break, or nothing. `/exports`, a leading space, text before the command, or different case (for built-in commands) is ordinary text. The message box border is green for `/goal`, yellow for `/swarm`, the theme accent for `/export`, and the plugin's chosen color (or the theme accent) for a plugin slash command.

`/goal <goal>` sets the conversation's goal, without Endless, as the session box does. `/swarm <task>` makes the conversation a swarm's coordinator; see [swarms.md](swarms.md).

On the New screen, `/goal` and `/swarm` start a new conversation with that command, and the title comes from the first line of its text. Elsewhere they work only in an Oak conversation. A chat refuses both, Code Mode and super agents refuse `/swarm`, and Cloud sessions and plugin tabs treat them as ordinary text. An empty goal or swarm command shows a hint (`Write the goal after /goal` or `Write the task after /swarm`) and keeps the text. `/swarm` is also refused in conversations that cannot coordinate, such as side chats, subagents, and conversations on Freebuff or a plugin model.

Press Enter after `/export transcript.txt` in an open conversation to save its transcript without sending a message. The system’s **Export transcript** dialog opens in Downloads, and you can change the name or location there. A name with no extension gets `.txt`; `/export` alone suggests `transcript.txt`. The file is plain text in the same format as `oak --transcript --full`, regardless of extension. Export includes the history Oak has loaded for remote conversations and works in plugin tabs that show a transcript through Oak’s composer and transcript UI.

## Goals

A goal tells the model to keep working until it calls GOAL finish. Clicking the `goal` row opens the editor with `Set` (or `Start` on a new conversation), `Cancel`, `Clear` when a goal exists, and an `Endless` checkbox. Clicking the goal text also opens the editor; `Edit goal` is its tooltip. `Endless` disables GOAL justify and finish, so the goal lasts until the user pauses or clears it.

When a turn ends with an active, unpaused goal, Oak sends an automatic message asking the model to continue. When the model finishes, GOAL justify gives the justification and GOAL finish ends the goal. A goal row with a goal shows `pause goal`; clicking it pauses automatic continuation without telling the model, and the row changes to `goal paused, resume`. Clearing the goal tells the model it no longer needs to call GOAL.

While a goal is active (set, not paused, not finished), ASK returns at once and tells the model the user was asked asynchronously. The questions wait in the ASK card, across a restart too, and the answers or skip reach the model as a message that repeats the questions. A new ASK replaces still-unanswered questions and lists the replaced ones in its result. The GOAL tool and its actions are covered in [agent-and-tools.md](agent-and-tools.md).

## Smart context and compaction

The smart context box sits beside the message box, except on Quick conversations, which show `Compaction`. It has:

- `Smart context` and a switch for this conversation (or, before a conversation starts, the default for new ones). Turning it off stops new summaries; the summary in use stays. A spinner shows while older context is being summarized, and a red `!` marks a failed summary with the reason on hover. A failed summary is retried after a reply, at least 5 minutes after the failure.
- `Context` with the current size against the trigger and a meter. `Saved` shows `~<tokens>, <N>Ã—` summaries, with the last summary's token use on hover. When the trigger and keep sizes are badly paired, a suggestion row replaces `Saved`: `For keep <x>k: trigger <y>k` or `For trigger <x>k: keep <y>k`; clicking the offered value applies it.
- `Trigger` (default 120k tokens), `Keep` (default 40k tokens) and `Tool output kept` (default 20k tokens). The trigger is capped at 90% of the model's context window (or 90% of a shorter window), `Keep` is at most 75% of the trigger, and a suggested trigger is at least 4/3 of `Keep`. These sizes are saved in settings and apply to summaries made after a change.

Past the trigger, Smart context summarizes the older part in the background and keeps the newest `Keep` tokens verbatim. The transcript itself only grows: a banner marks where a summary was made and a line marks where its part ends. A summary takes out at least 10,000 tokens, or for a local or plugin model a quarter of its trigger when that is less. When a request is refused as too long, the conversation is summarized at once. Old tool output is cleared from requests only when a summary is made: output older than the newest `Tool output kept` tokens becomes the cleared placeholder, while results under 600 characters stay. `0` clears all but the latest.

In the [Oak look](interface.md#the-oak-look) this opens from the context under the message box, with `Compaction` above it: `Smart` is the above, `Normal` waits until the context reaches 90% of the model's window, (or `Trigger`, for a model whose window Oak doesn't know), then summarizes once and keeps about 20,000 tokens, with no sizes or suggestions, and `Off` stops new summaries in this conversation. `Smart` or `Normal` applies to every conversation. Quick has only `Smart` and `Off`.

`Compaction` on a Quick conversation is Quick's own `/compact`. The box has only the switch, `Context` (Quick's count of its thread, with a running estimate while a reply streams) and `Trigger`; the trigger is its own setting, defaulting to the smart context trigger and capped at 90% of the window. Quick's thread starts near 75k tokens, so a lower trigger compacts in vain. Past the trigger, after a reply, Oak asks Quick to compact the thread, and the same thread carries on from Quick's summary; the transcript gets a compaction line, and the next message repeats Oak's briefing for the tools. A compaction that fails, is skipped, or leaves the thread past the trigger is not tried again for 5 minutes unless the thread grows a tenth; a red mark shows why. A reply that passes the trigger yields after its next tool result so compaction can run between replies. When a summary was made on another model, Quick gets a fresh thread opened with the summary, the kept part and the briefing; a request Quick refuses as too long is summarized at once. See [quick.md](../development/quick.md) and [agent-runtime.md](../development/agent-runtime.md).

## Managing conversations

### Titles and rename

After the first message, Oak names the conversation in the background. With an OpenRouter key it uses the OpenRouter title model picked in Settings; otherwise it uses the newest Haiku, and if no Haiku is available the conversation's own model at low effort. The title is one line of 2 to 8 words, without quotes or a trailing period, capped at 80 characters.

Rename from a tab's or Home row's right-click menu (`Renameâ€¦`), or by double-clicking the title in the session box. The `Rename conversation` dialog accepts up to 200 characters and refuses an empty name. The id and history stay; the conversation file is renamed after the new title on the next save. A title still being generated does not replace a renamed title. Subagents keep their titles, since sessions address them by name.

### Fork

A conversation's menu has `Fork conversation` (on the tab or Home row). A fork is a new conversation with its own title (`Fork: <source title>`, with a single prefix even for a fork of a fork), id, scratchpad and tab. It copies the transcript, the summary in force, notes, marks, loaded kits and session memory, and waits for the user; the source carries on unchanged. Files in the working folder are shared, and the pictures in its transcript are the same blobs.

A fork carries none of the running work: no tasks, subagents, goal, heartbeats, meters, inbox, seat, swarm (nor the `SWARM` kit) or usage totals. Its prefix pin is let go, so its first request renders the system prompt for the fork, naming its own scratchpad. Nothing links a fork to its source, so deleting either leaves the other. Forking runs off the window thread from a snapshot, so a long conversation does not block the window; a failed fork shows a toast and can be tried again.

`Fork from here` in the right-click menu on a message or a model item copies the conversation up to just before that item, the same point `Revert to before this` goes back to, and leaves the source as it is.

### Schedule

In the Oak look, Oak can send a message by itself at a set time: once, every so many minutes, hours or days, or at a time on chosen days of the week. **New schedule** on Home / Schedule sets one up, and **Schedule a messageâ€¦** in a conversation's right-click menu starts one for that conversation. The message goes to a new conversation each time, with the folder (or none), model and effort chosen, or to one that is there, picked from a list with a search. **One new conversation** starts one the first time and goes on in it. Right-click a schedule for **Run now**, **Turn off** and **Delete**; a click edits it.

A model can do the same with the [`TIME` kit](agent-and-tools.md#conversation-aids). What it schedules for you is in the same list, marked "set by an agent"; what it sets for itself, such as a check that wakes it when a build is done, is under **Reminders conversations set for themselves**. Its message says that it comes from a schedule and not from the user. Where a schedule has a check, a cron line or an end, its form shows them.

In the conversation the message shows as a line with a calendar, not as one you typed. Session info lists the schedules of a conversation; a click changes one.

Schedules run only while Oak is open, minimized too. What came due while it was closed runs once, a little after Oak starts. A schedule whose last message is still being worked on skips a turn, and one whose conversation was deleted turns itself off. **Activity** says how each went.

### Conversation icons

In the Oak look, right-click a conversation on Home, the Conversations page or the sidebar and open **Icon** to choose a pixel icon. Scroll the grid for more choices, or choose **From its title** to go back to an automatic icon. Oak recognizes programming topics such as worktrees, code review, tests, and tool calls, as well as general subjects.

### Delete and open folder

A conversation's right-click menu, on its tab or in a list, offers `Delete conversation`. The confirmation says: `The conversation, its side chat, its agents, its transcript files and pictures no other conversation uses go. This can't be undone.` Deleting stops the conversation, closes its side chat, ends its browser, hidden windows and private Blender instances, and removes its files. Deleting a swarm's coordinator also removes its swarm folder.

The same menu offers `Clear scratchpad`, which deletes the files in the session's `.oak/tmp` folder; it is disabled when the scratchpad is empty. `Open folder` opens the working folder, and the folder row in the session box does the same.

### Tabs

Conversations, cloud sessions and plugin tabs open as tabs that are remembered across restarts. Closing a tab never closes its conversation, its draft or its work. Ctrl+Shift+T, or the tab menu, reopens tabs closed since Oak started, newest first, in their places. Tab shortcuts are listed in [interface.md](interface.md).

## Side chats

The speech-bubble button in the title bar, left of the window buttons (in the Oak look, at the right end of the tab strip), opens the conversation's side chat in a resizable pane on the right. The pane shows only the side chat's transcript and message box, with attachment, pause and Stop controls. The side chat is an ordinary saved conversation linked to its source, not a subagent and not a Home row; it never reports back to the source.

The first opening snapshots the saved conversation, including Smart context state, notes, the prefix as sent and the scratchpad it names, and adds an instruction message: the session was forked into a side chat for questions or small changes, and the model should not continue the earlier work unless the user asks. A chat's side chat gets a matching chat version. The snapshot is made off the window thread as a fork is, and the pane shows the side chat once it exists; clicks while it is being made do not create a second one.

The side chat shares the working folder, so file changes it makes when the user asks are real, but it inherits no running tasks, subagents, goal or heartbeats. It waits for a question while the original keeps working independently. Closing the pane keeps the side chat and its draft; Ctrl+W closes the pane while it has focus. The bubble reopens the same side chat, even after restarting Oak; drafts last only this run. Its top bar has a `Delete chat` button immediately before the close X, with a confirmation dialog, and right-clicking the bubble also offers deletion. Deleting the source deletes its side chat.

## Rewrites

A plugin can register a rewriter that shows replies, and optionally thinking and notes, in rewritten form for the user. The model's context keeps the model's own text. Oak stores the rewrite under the rewriter's `_oak_` key in the block, which is never sent, shows the rewrite in place of the original, and starts unfinished rewrites again. The plugin says what is rewritten, chooses thinking's sections, and does the rewriting; a new rewriter epoch makes the notes' rewrites again. A plugin that rewrites replies can also turn off `Drafted a message` rows from transcripts.

See [../README.md](../README.md) for the full documentation index and [data-and-privacy.md](data-and-privacy.md) for what conversations store on disk.
