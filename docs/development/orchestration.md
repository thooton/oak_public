# Orchestration

Beyond one conversation's agent loop, Oak coordinates several conversations: subagents, swarms, super agents, the Advisor, Code Mode hosts, and supporting machinery for instruction files, scratchpads, monitors, file-change tracking, side chats and forks. The per-conversation runtime is in [agent-runtime.md](agent-runtime.md); user-facing swarm behavior is in [../guide/swarms.md](../guide/swarms.md).

## Where it lives

- `src/agent/subagents.rs`: `AGENT` actions and session messaging.
- `src/swarm.rs`, `src/agent/swarm.rs`, `src/swarm_view.rs`, `src/bot.rs`: swarm board, roster, seats, wake rules, SWARM actions, stall monitor and view.
- `src/agent/prompt.rs`, `src/new_screen.rs`, `src/super_local.rs`, `src/super_view.rs`, `src/agent/pulse.rs`: super agent role, New screen, local rendering, shared view and pulse.
- `src/agent/advisor.rs`: Advisor session, tool, nudges and replies.
- `src/code_mode.rs`, `src/agent/repl.rs`, `src/code_mode/host.js`, `src/code_mode/prompt.md`: Code Mode hosts, REPL tool, JavaScript library and snapshots.
- `src/instructions.rs`, `src/scratch.rs`, `src/disksize.rs`: instruction files, project memory, scratchpad lifecycle and the parallel directory-size scanner.
- `src/monitor.rs`, `src/changes.rs`: MONITOR watches and changed-file reporting.
- `src/side_chat.rs`, `src/fork.rs`, `src/pausing.rs`: side chats, forks and group pauses.
- `src/agent.rs`, `src/conversations.rs`, `src/store.rs`, `src/lib.rs`: registry, spawned/deleted handling, persistence, deletion and startup.

## Subagents

A subagent is an ordinary conversation with `parent` set to its starter, an `agent_id` number, a title that is its name, and the parent's folder, role, custom prompt and Allowed-tools policy. It runs its own worker and saves its own file. The parent records `AgentRef { id, conv, name }` in `Conversation::agents` and increments `next_agent_id`; ids are `<parent id>-agent<N>`. A subagent does not see the parent conversation: its first message carries the prompt it was given.

### AGENT actions

`src/agent/subagents.rs` implements `AGENT`:

- **new.** Takes `name`, `prompt`, optional `model`, `effort` and `can_spawn`. The name is cut to 60 characters; the prompt must be non-empty. `model_and_effort` accepts known non-local models (plugin-provided models included) and the six effort levels (`low`, `medium`, `high`, `xhigh`, `max`, `ultra`); missing values use the parent's. A plugin model's subagent gets the basic tools, with AGENT for messages to the main session and its siblings. Antigravity's native harness can refuse a subagent model (`agy::refuses_sub`). A Freebuff subagent gets its prompt as a plain message instead of an agent message; when `src/agent/rewrite.rs` is enabled and the prompt has a trigger word, it is rewritten first. The child keeps the parent's role, custom prompt, policy, folder, provider, model and effort, inherits `rolling.off`, and gets `parent` and `agent_id`. `spawner` is true only when the caller passes `can_spawn` and is itself a main session. The session starts at once, the prompt is delivered, and the new conversation and session are registered through `take_spawned`; the result gives the agent number, model, effort and a messaging hint.
- **send.** Sends a message to an agent id. Senders address `0` as the main session (or "main session (<title>)") and their own agents; a sub-orchestrator reaches the main session and its own agents, not siblings; a normal subagent reaches the main session and its siblings. Messages are wrapped as `<agent-message from="..." type="...">` (or plain for a Freebuff agent); an idle agent wakes at once.
- **list.** Returns a Markdown table with ID, state, last progress, last change, model (with effort and queued switch) and name. State comes from `Session::state`: `paused`, `working` with status, `starting on new messages`, `idle (its last turn ended with an error)` or `idle`. Last progress comes from `Pulse::of`.
- **set.** Changes an agent's `model` and/or `effort` from its next request through `Command::Model` and `Command::Effort`. A request under way finishes on its old model and effort; its tool results go to the new one next. The result says whether the agent is switching yet.
- **pause / resume.** `pause` queues a pause after the current request (`request_pause`); `resume` clears it. Given `model` instead of `id`, both act on every own agent on that model (matched by id, family word such as `opus` or `sol`, or provider) and name the agents left alone.
- **stop.** Sets `quiet_stop` and interrupts the agent. Its turn ends without a final reply to the parent; it goes idle and keeps its conversation, so `send` can give it more work.
- **delete.** Removes the agent from the parent's `agents` list, folds its usage into the parent's `agent_tokens`, kills its tasks and removes its conversation file. A non-running agent's file is removed too and it is reported in `take_deleted` so its tab closes.
- **wait.** Waits 1 to 900 seconds (`tools::AGENT_WAIT_MAX`) for a message from another session, a user message, or timeout. An arrived message follows the tool result in the next request.

### Messaging, persistence and final replies

Messages travel through `Conversation::inbox` and `Session::deliver`; the worker sends them with the next request even mid-turn, after tool results, and wakes an idle session. When a subagent's turn ends, `Worker::report_to_parent` sends its final reply (or how it stopped) to the parent unless `quiet_stop` was set by a stop or deletion; a final reply has `type="final reply"`. A swarm member reports nothing and talks on the board instead. Antigravity native subagents log their transcript into the agy conversation before reporting. ASK is main-session only: `can_ask_for` checks `tools::allowed("ASK", parent.is_some(), spawner)`, and `MAIN_ONLY` includes ASK, so subagents cannot ask the user. Deleting a main conversation deletes its subagents recursively (`src/conversations.rs::delete_conversation`); deleting a subagent deletes its conversation.

## Swarms

A swarm is a coordinator conversation plus named member conversations sharing a working folder and an append-only board. `src/swarm.rs` owns board and roster, `src/agent/swarm.rs` the SWARM tool, delivery and stall monitor, and `src/swarm_view.rs` the view.

### Starting and refusing `/swarm`

`/swarm <task>` is recognized by the composer (`composer::slash`) only at the very start of the message box followed by a space, line break or nothing. On the New screen it starts a new conversation; elsewhere it queues `Command::Swarm(task)`. The worker applies it through `agent::swarm::start`:

- `refuses` rejects a chat, side chat, any conversation with a parent, Code Mode, and local, Freebuff or plugin-provided models. The slash command is refused with a hint where applicable (chat refuses `/goal` and `/swarm`; Code Mode and super agents refuse `/swarm`).
- The first `/swarm` gives the conversation a seat `Seat { swarm: <coordinator conversation id>, name: "coordinator", killed: false }` on `Conversation::swarm` and adds the coordinator member to the roster.
- A conversation with no messages gets the `SWARM` kit from its first request. One already under way is told to run `LOAD name=SWARM`; `LOAD` refuses SWARM without a seat.
- The task arrives as a hidden `<swarm>` message instructing the coordinator to split the work, add workers and verifiers, and not do the technical work itself. A mark shows the swarm started.

### Roster, board and seats

Swarm data lives in the data folder under `swarms/<coordinator conversation id>/`: `board.jsonl` has one JSON post per line (`seq`, `from`, `text`, `at`) and `roster.json` holds title, members and monitor state. `Swarm::save` writes the roster atomically and appends posts; `Swarm::load` reads both. Deleting the coordinator conversation calls `swarm::remove` and deletes the folder.

A member has `name`, `conv`, `added_by`, `killed`, `seen` (last post delivered or read) and `any` (asleep for any post). Member names are lowercase letters, digits, `-` and `_`, start with a letter, are at most 32 characters (`NAME_MAX`), and cannot be `all`, `coordinator`, `monitor` or `user`; a leading `@` is dropped. `names(member, mention)` matches a member exactly or a numbered group: `fix` matches `fix-1`, `fix-2` and so on. Members are subagents of the coordinator with ids `<coordinator>-agent<N>`, titles `@name`, the coordinator's folder, role, custom prompt, policy and rolling off setting, `parent` set to the coordinator, `agent_id`, and a `swarm` seat whose `swarm` is the coordinator id and whose `name` is the member name. A member starts with `prefix.kits = ["SWARM"]`. The coordinator's seat has `name: "coordinator"`.

### SWARM tool actions

`SWARM` needs a live seat (`seat()` refuses a missing or killed seat):

- **status.** Shows the title, board head, this seat's seen sequence, and each member with state, model and non-coordinator adder.
- **models.** Returns `tools::models_text()`.
- **add.** Takes a checked `name`, non-empty `brief`, optional `model`/`effort`, and `n` (1 to 16, `ADD_MAX`) or `tasks` (up to 16). A numbered group creates `name-1`, `name-2` and so on; each task appends `Your part: <task>` to the brief. Defaults are the coordinator's model and effort. Provided, Local, Freebuff, plugin and Antigravity harness models are refused, and a name already in the roster is refused for good. Each member starts on the SWARM kit; the adder's brief is posted as `@name <brief>` as its first message.
- **model.** Switches a member's or its own model/effort with `Command::Model` and `Command::Effort`. The coordinator may switch any member; a member may switch itself or its own added members. Killed members are refused. A member whose last turn failed while idle and unpaused resumes its turn.
- **kill.** Kills a member or numbered group for good. The coordinator cannot be killed, a member cannot kill itself, and a non-coordinator kills only members it added. Killing clears the inbox, kills tasks, sets the quiet stop and interrupts; the conversation remains readable and the name is never reused. Its helpers carry on.
- **title.** Only the coordinator sets the title (one line, at most 80 characters).
- **post.** Appends a trimmed non-empty post and delivers it to recipients (below); the result gives its sequence number and who it woke.
- **read.** Returns up to 100 posts after `since`, or the latest 20 with no `since` (noting older posts exist; `since=0` reads from the start). Reading advances `seen`. Posts render `#12 @parser: text` (`swarm::post_line`).
- **wait.** With `since` (default `seen`) and `mentions_only` (default true), returns at once if the inbox is non-empty or user messages are queued. Otherwise it returns up to 50 missed posts it would wake for and advances `seen`. If none, it sets `any = !mentions_only` and `Live::park = true`; the turn ends once this reply's calls finish (`parked()`), sleeping on the board at no token cost. A new turn clears `any` (`turn_starts`), so only addressed posts wake it until it sleeps for any post again.

### Board wake rules

`swarm::addressees` extracts names a post addresses. Only `@name` mentions that open the post, a line, or a sentence (after `.`, `!`, `?`, `:`, `;` and a space; list markers do not count) are addressees, plus the run of `@names` right after one. A mention mid-sentence, in parentheses, in backtick code, in quotes, or inside a word or path wakes nobody. `@all` means everyone. A mention matches a member's name or its numbered group prefix.

A post's recipients are non-killed members other than its author that are addressed or asleep for any post (`any`). They get `<agent-message from="@author" type="board post" seq="N"> ... </agent-message>` at once, which wakes them, advances `seen` and clears `any`. A post naming nobody waits until a member reads it or is woken for something else. The Swarm Graph's edges use the same rules.

### Member lifecycle and limits

`state_of(member)` reports `Working` when its session is busy, has inbox messages or has ready queued messages; `Waiting` when idle; `Paused` when the user paused it; `Failed(error)` when its last turn ended with an error (text clipped to 160 characters); `Killed`; or `Gone` when no session runs. `word()` maps them to `working`, `waiting`, `stopped` (paused, failed or gone) or `killed`. `SWARM add` caps one call at 16 members, and `SWARM wait` sleeps without holding tokens. A member gets no `AGENT` tools: it works through SWARM actions only and uses the worker text of `prompts/tools.md` instead of the subagent paragraph. The coordinator's model and effort are independent of its members'.

### Stall monitor

`agent::swarm::after_turn` starts a thread that sleeps `STALL_DELAY` (5 seconds) after any member's or coordinator's turn ends, then calls `check_stall`. A mutex ensures one check runs at a time. A stall notice is posted as `@monitor` only when all of these hold:

- The board has a last post newer than the last stall post (`roster.stall_at`), and the job is not done. The job is done when the coordinator's latest post starts with `[done]` (case-insensitive, leading whitespace ignored).
- At least two live (non-killed) members exist, and no live member is `Working` or `Paused`.

The notice names waiting non-coordinator members and any failed or gone members, gives the last post number and author, and asks the coordinator to hand out the next step by name, switch a failed member's model, or post `[done] <summary>`. It sets `stall_at` to its sequence number and costs no model tokens.

### Swarm view

`src/swarm_view.rs` adds a strip above the coordinator's transcript with tabs Chat, Board, Members and Graph, followed by the swarm title and number of members working. `src/pausing.rs::swarm_running` builds the member rows under the transcript: each non-killed member except the coordinator gets its state, the first sentence of its brief (from the adder's `@name <brief>` post), live status while working, and whether its last post contains `[done]`. Rows hide once the job is done and no member works; clicking a row or bot opens its conversation.

- **Board** shows every post live with colored mentions (`swarm::split_mentions`).
- **Members** lists each member's state, model, adder and post count; a click opens it, and the right-click menu removes (kills) it.
- **Graph** draws bots with `src/bot.rs`: 26 Oak Bots plugin shapes from `assets/bot-shapes.json` (without eyes), picked deterministically by the member name hash in board color. The coordinator is larger in the middle; a force simulation lays members on a ring, and working, waiting, stopped and killed bots have distinct visuals. Curved arrows show who named whom (thicker for more posts, lit after the latest), and new posts pulse along edges. Hover shows member details; a click opens the member, dragging moves a bot, background drag pans, scrolling zooms and double click resets. Repaints stay at full rate only while something moves, at 30 fps while a member works, else once a second. `member_rows_are_evenly_spaced_and_open_their_member` covers row layout.

### Forks, side chats and restarts

- A fork copies the transcript and durable context but drops the swarm seat and removes `SWARM` from `prefix.kits` (`src/fork.rs`).
- A side chat copies the snapshot but not the swarm seat or running work (`src/side_chat.rs`), so SWARM calls are refused there; the source swarm continues.
- Board, roster, seats, killed flags and member conversations are saved on disk. Oak loads a session for every saved conversation at startup, and a member's worker starts when a message (an inbox message or a board post) wakes it, so roster, board and member states return after a restart; watches and hidden processes are runtime-only. Deleting the coordinator deletes the swarm folder; deleting a member conversation leaves its roster entry showing as `Gone`.

## Super agents

A super agent is a conversation that coordinates subagents in a folder. It has the built-in role `super` (`agent::prompt::SUPER_ROLE`), whose prompt is `prompts/super.md`: a main super agent coordinates and delegates through `AGENT` in its working folder, and its subagents inherit the role but render the `{{#agent}}` block. The super role is not offered in the System prompt picker. Its conversation saves `role: "super"`, its tab has Oak's tree icon, and its Home row says "folder, super agent".

### Local super agents

The New screen's Super agent path (`Here::Super` in `src/new_screen.rs`) asks for a name (up to 40 characters), folder, model and effort, then Create or a first message. A name is required; Create or Send starts the conversation with `title` set to the name, `titled = true` and role `super`. Its `tool_policy` is empty (all tools allowed), and its subagents work in the same folder with their own tabs and conversations. A first message can be sent right away; an empty one creates an idle super agent waiting for the user. Plugin cloud backends add their own New screen choices; there is currently no separate built-in cloud super agent path.

Subagents keep the coordinator's role, folder, model, effort and policy. A subagent's model switches in place from its pickers or `AGENT action=set`: its conversation and work continue, the request under way finishes on its old model (the box says it is switching until then, and `AGENT_LIST` and `set` report the switch), and the next request with those tool results goes to the new model, which is not told of the switch. Switching to another provider asks first, as the session box does.

### Shared view, plugin interface and pulse

`src/super_view.rs` is the single implementation of the super-agent look: a text conversation with the user's messages in deep blue bubbles on the right and the super agent's beside its avatar on the left, grouping consecutive messages from one sender within 5 minutes, with a day and time line after a 30-minute break and three dots in a bubble only while a text reply streams in. It also draws the corner box (what it is doing with Stop, model and effort pickers, Pause or Resume, a detail line and blockers, a switch-waiting line) and a subagent's corner box. Plugins draw command-center super agents with the same view through `oak_sdk::ui::super_chat`, `super_box`, `super_agent_box` (interface version 3) and `super_agent_box_act` (version 4). Oak's own `NewKind` choices win over a plugin's `NewKind` with the same id, and built-in roles win over plugin roles with the same id, so a plugin cannot replace the local super agent or its role.

`src/super_local.rs` renders a local super agent's tab: only user text and images, the super agent's text, errors and time marks appear in the chat; tool calls, thinking, subagent messages and hidden blocks stay out. Questions asked during a goal appear under the chat. Each chat is cached per conversation revision, queued messages show after what was said, and a subagent's box shows its notes and background tasks underneath. A collapsed "Local controls" section keeps provider/model/effort switching, goals, progress meters, heartbeats, folder actions and parent navigation available without crowding the shared layout.

Every session has a pulse (`src/agent/pulse.rs`): a factual phase from the status line (`model`, `tools`, `waiting`, `summarizing`, `idle`, `blocked`, `paused`), time since the phase began, last progress (the model's last reply or a tool's result, named by tool name, never a command, kept in `Conversation::progress_at` and `progress`, never sent to a model), and a blocker only when known (a named wait or the error ending the last turn). `Pulse::detail` and `blocked` format it for the box and `AGENT_LIST`.

## Advisor

The Advisor is a persistent second opinion for one coding conversation, owned by Oak but configured by the Advisor plugin, and loaded as a kit like Oak's others. The plugin supplies an `advisor.config` shared JSON with `model`, `provider_id`, `effort` and `nudge_minutes`. `installed()` requires that config; `eligible(c)` requires a main conversation (no parent), no chat, a non-basic local model, and Allowed tools that allow `ADVISOR_SEND` and the `ADVISOR` kit. `loaded(c)` requires the plugin, eligibility and the `ADVISOR` kit in `c.prefix.kits`; there is no user opt-in or enable flag.

- The model loads the kit with `LOAD name=ADVISOR` and unloads it with `UNLOAD name=ADVISOR`; `load_tool` checks the plugin and eligibility, adds the kit to `c.prefix.kits` once and saves, then sends a message from `input` if there is one. `unload` removes the kit and saves. Both the `ADVISOR` entry in `LOAD`'s kit list (`tools::defs`) and the `ADVISOR_SEND` description tell the model to load or use Advisor only when the user explicitly asks for it. `ADVISOR_SEND` and native `send_message` to Advisor are refused when the kit isn't loaded. Child id, nudges setting and last activity live in `Conversation::advisor` (`enabled` and `announce` are gone; old files' fields are ignored).
- The kit is `ADVISOR`, with tool `ADVISOR_SEND`. Sending works through `ADVISOR_SEND` or `LOAD` with `name=ADVISOR` and `input: {"message": "..."}` when the tool is not in the list. Unloading keeps its session and transcript intact, and the kit can be loaded again with `LOAD` when the user asks.
- The first send starts a child conversation `<parent>-agent<N>` titled "Advisor" with `is_advisor: true`, the parent's folder, role, custom prompt and policy, the configured model/effort/provider, and `parent` set to the parent; it is recorded in `agents` and has its own worker and transcript. Its first message is prefixed with the Advisor instruction. Later sends reuse the child session and queue `Command::Model`/`Command::Effort`. Parallel sends are serialized by a mutex. Local and plugin providers are refused, as is an unavailable model; the default `antigravity/gemini-4-neon` is allowed without being in the model list.
- The Advisor replies through `agent::advisor::reply`, delivered to the parent as an `<agent-message from="Advisor">` (or an agy system message for a native Antigravity parent), and follows the parent's next request. Its purple row opens its own transcript.
- "Advisor Nudges", off by default and shown in the session box once the kit is loaded, reminds the agent on its next request once `nudge_minutes` (clamped 1 to 30) pass without a consultation. `notice` produces a nudge only when the kit is loaded and a request is already being prepared; it never wakes an idle session or starts a turn, and loading no longer announces itself. Model, effort and nudge interval are chosen in the plugin's settings.

## Code Mode

Code Mode (`Conversation::code_mode`, experimental) gives a conversation one tool, `REPL`, whose JavaScript runs in a persistent Node.js context and can call Oak's other tools as async functions. It is refused for chats, Freebuff and plugin-provided models (`code_mode_refuses_provider`, `chat_refuses`), and it is unavailable when Node.js 18 or later cannot be found. `src/code_mode.rs` manages Node.js discovery, hosts and snapshots; `src/agent/repl.rs` implements the tool and answers script calls; `src/code_mode/host.js` is the host.

### Node.js, hosts and the JavaScript library

Node.js is looked for through `OAK_NODE` (a path, or empty to mean none for tests), then `node`/`node.exe` on `PATH` and usual folders (Windows `ProgramFiles\nodejs` and `ProgramFiles(x86)\nodejs`; Unix `/usr/local/bin`, `/opt/homebrew/bin`, `/usr/bin`, `~/.volta/bin`). It must report major version 18 or later (`NODE_MIN`); the finding is cached 15 seconds so installing Node.js works without restarting Oak. The New screen greys out Code Mode with the reason when Node.js is missing, and a REPL call returns that reason.

Each conversation gets one host process (`code_mode::host`). `host.js` is written to a temp file named by a hash of `HOST_JS` (written beside it and renamed into place) and started as `node <script> <snapshot path>`, isolated for Linux OOM handling (`oom::isolate`) and without a console window on Windows. JSON lines flow over stdin and stdout: `{t:"eval", code, tools, note}`, `{t:"reply", id, ok, value}` and `{t:"interrupt"}` to the host; `{t:"call", id, name, input}` and `{t:"done", text, error}` back. Startup waits up to 60 seconds for `{t:"ready", restored, lost, saved}`. A host unused for 15 minutes is stopped (`stop_idle`, checked every minute once started), and a dead host is dropped with its exit status and stderr.

The host runs Node's `node:repl` on a sealed `vm` context (no `require`, `process`, `import`; only bare V8 globals survive) and installs a library: `log` and console methods collect output (`console.tail(n)`, `console.buffer()`, `console.dropped()` keep the last 1,000 lines); `$` as a tagged template `` $`command` `` or `$("command", timeoutMs)` returns a promise-like `ShellPromise` with `stdout`, `stderr`, `exitCode`, `output`, `truncated`, `file`/`bytes` on long output, `running` for a background task, and helpers such as `text()`, `lines()`, `json()`, `nothrow()`, `quiet()`, `timeout(ms)`, `cwd(dir)` and `env(vars)`; `file(path)` reads files (`text`, `lines`, slicing, `exists`); `edit(path, old, new, opts)` or `edit(path, [[old, new], ...], opts)` makes exact edits (optional `replace_all`, `soft`); `write(path, content)` calls WRITE; `tool(name, input)` calls any Oak tool; `searchTools(query, max)` and `describeTool(name)` inspect tool definitions. `ToolError` marks tool failures, `ShellError` marks failed commands, and a `setTimeout` wrapper keeps timers working while a script awaits.

### REPL execution and concurrency

`Worker::repl_call` requires `code_mode` and rejects recursive `REPL` calls or a direct REPL call outside Code Mode. Each call builds offered tool definitions from the conversation policy and kits, sends the eval with the restore note when the host is fresh, and loops on the worker thread until `done` arrives.

A `call` message spawns a thread that runs `script_call` and sends the reply to the host, so calls overlap inside a script. Each call checks Allowed tools for `REPL` and its mapped tool (`$` to `EXECUTE`, `_file` to `READ`, `_edit` to `EDIT`, `tool` to `REPL`) and runs through `run_call` with the `_oak_repl` marker, so subagent limits, the command guard, sleep checks and file tracking apply. `$` runs on bash with a default timeout of 120 seconds, a 600-second maximum and the remaining script time as a cap; a command that times out or is interrupted moves to the background as a task and returns its task id and output path. `_file` reads at most 64 MB (`FILE_MAX`); `_edit` validates every edit before applying any, then performs each as an `EDIT` call; `_write` goes through WRITE. Command output is capped at 16 MB (`SHELL_MAX`) for the script, with the whole output saved to a file when over the tool output limit.

A script has a 600-second limit (`SCRIPT_LIMIT`), not counting waits for the user in `ASK`, `BROWSER_ATTACH` or `WINDOW_ATTACH`. Interrupt, ultrapause or deletion sends an interrupt message; a script that does not stop within 5 seconds (`STOP_GRACE`, such as a loop that never awaits) has its host dropped and restarted with a message that variables are as last saved. Calls record names, inputs and errors in `_oak_calls` for the transcript; image results join the REPL result and long text is saved to the scratchpad. A direct tool call outside a script is refused by `code_mode_refuses`, because Code Mode's one tool is REPL.

After each script the host saves the context's variables to `code-mode/<conversation id>.json` in the data folder (up to 64 MB, `SNAPSHOT_MAX`). Values, cycles, `Map`/`Set`/`Date`/`RegExp`/`BigInt`/typed arrays, functions and classes by source, instances of script classes and `let`/`const` bindings are represented; unsupported names (promises, symbols, closures' hidden state, too-large values) are listed in `lost`. A new host restores the snapshot before its first script, and that first result names what could not be kept and when the snapshot was saved. Deleting a conversation stops its host and removes its snapshot (`code_mode::forget`); a fork or side chat copies the snapshot (`copy_snapshot`). `src/code_mode/prompt.md` supplies the Code Mode system prompt section with the tool list.

## Instruction files and project memory

`src/instructions.rs` loads project context as a block at the start of the first user message, not in the system prompt.

- CLAUDE.md files load from the user's `~/.claude/CLAUDE.md` (global, trusted imports) and from the working folder only: `CLAUDE.md`, `.claude/CLAUDE.md` and `CLAUDE.local.md`. Nothing loads from parent folders or subfolders. AGENTS.md (`AGENTS.md`, `.claude/AGENTS.md`) loads instead only when none of those three CLAUDE.md files is in the working folder; the user's global file does not count for that and loads anyway. Path lists are platform-specific (`CLAUDE_FILES`, `AGENTS_FILES`).
- `@path` imports expand relative to the importing file, with `~/` for the home folder, at most four hops deep (`MAX_HOPS`). Imports from a project file leading outside the working folder are not followed; they are collected in `skipped` and named in the transcript's instructions mark. Block-level HTML comments are removed except inside fenced code blocks. Files over 200,000 bytes are skipped and the same file is added once by path key.
- The context block labels each file by kind (`user's private global instructions for all projects`, `project instructions, checked into the codebase`, or `user's private project instructions, not checked in`). Project memory is one Markdown file per memory in `.oak/memory`; its first line describes it and the memory index lists each file with that line (`memory_index`).
- Both features are off for now: `INSTRUCTION_FILES` and `PROJECT_MEMORY` are `false` outside tests (`load` returns an empty list and the memory index is empty). The memory paragraphs in `prompts/tools.md` are commented out. The loading and import rules are implemented and tested, ready to be enabled by flipping those constants.
- `memory_for_request` in `src/agent/memory.rs` refreshes the context block only on the first request or when the rolling base changes, and adds an `Instructions` transcript mark when the loaded file set changes (`loaded_line` shortens paths relative to the folder or `~`).

## Scratchpads

A session's scratchpad is `.oak/tmp/tempN` in its working folder (`.oak\tmp\tempN` on Windows, `SCRATCH_ROOT`). `agent::prompt::scratchpad` creates it on first use, choosing N one past the highest `tempN` there (from 0), and recreates it if deleted. It writes `.oak/.gitignore` with `tmp/` so scratchpads stay out of git. If the working folder cannot hold the scratchpad, a folder under the system temp folder (`oak/<conversation id>`) stands in. The saved field `scratch` holds its name; after a `CD` the name becomes its full path in the previous folder, which scans understand.

`src/scratch.rs` scans scratchpads (`pads`), computes size and age, clears them, and handles expiry. A scratchpad's age is the later of its session's last message and the newest file in it, so a pad still written by a background task stays young; a `tempN` folder with no owning conversation goes by its files alone. Sizes come from `disksize::measure_many` (the parallel scanner behind `oak --size`): all pads of a scan are measured together in one pool of workers that read each folder once, count links without following them and skip unreadable entries. A pad is `in_use` when an owning session is at work or has a background task running; in-use or empty pads are never auto-cleared. Settings offers `Never`, `1 hour`, `12 hours`, `1 day`, `7 days` and `1 month` (`AGES`); when on, a background thread waits 30 seconds after Oak starts and then clears due pads every 10 minutes. Clearing empties the folder but keeps it; files that cannot be removed stay (on Windows a read-only file has its flag cleared and is tried again; links are removed, never followed). It deletes files in parallel across top-level entries and pads with a small worker pool, removes emptied subfolders deepest first, and publishes progress through `ClearStatus` and `clearing()` (bytes and files freed of the totals measured before deleting, pads done, the current pad, and the conversation for a single clear); `clearing()` is None when idle and Settings and Home show the progress line while it is set. `clear_conversation` clears one conversation's pad and returns bytes freed. A side chat shares its source's scratchpad; a fork gets its own.

## MONITOR

MONITOR (only with `tools::LEAN` off, the classic toolset) is a kit modelled on Claude Code's Monitor tool, usable by any session except a chat or basic local model, including subagents and swarm members (`src/monitor.rs`, `tool_calls::monitor_tool`). It watches output and sends new lines as task notifications.

- `start` takes `command` (a new task the watch owns and stops when it ends) or `task` (an existing task id, watched from its next line on), optional `filter` (`|`-separated alternatives; a line must contain any, case-insensitive), optional `summary` (shown in notices, defaulting to the command start), and a deadline: `timeout_minutes` from 1 to 30, default 5 (`DEFAULT_MINUTES`), or `persistent: true` for none. A thread per watch waits on `Proc::lines_since`, woken by the output reader, with no polling.
- Lines arriving within 500 ms of the first go in one notification (`BATCH`); at most 50 lines and 8,000 characters are shown (`MAX_LINES`, `MAX_CHARS`), with the rest counted and the log path given. Notices arrive at the session's `Live::notes` through `monitor_deliver` and are wrapped as `<task-notification>` when sent. The watch has its own cursor, apart from `TASK action=output`.
- A watch ends at its deadline (a notice says so and its own command is stopped), when its own command exits (one notice says how), when a watched task exits (no notice; the task notification says so), on `stop` (own command stopped, no notice), after more than 300 lines a minute (`MAX_PER_MINUTE`, stopped with a notice to filter), or when its session is gone. Watches are runtime-only, belong to the running Oak and go with their conversation.
- `stop` ends a watch by id and stops its own command; `list` prints id, task, running time, time left, lines sent, filter and summary.

## Files changed on disk

`src/changes.rs` tracks files the model read, wrote or edited, so it learns about outside edits before its next request. Each `Snap` records path, mtime, length and, for text files up to 1,000,000 bytes, the text. `Worker::track` records a file after a successful `READ`, `WRITE` or `EDIT`.

Before a request, `report_changes` checks tracked files when the transcript ends in a user turn; otherwise the report waits for the next user turn. `Tracked::check` produces `Modified` with changed lines (numbered as in the new file, three lines of context, at most 45 changed lines, `MAX_LINES`, including removed-line notices) or without a diff when old text is unavailable or only the timestamp changed, and `Deleted` when the file is gone. `changes::message` wraps notices in a `<system-reminder>` telling the model that the change was intentional, not to revert it unless asked, not to tell the user (they already know), and to READ again or not recreate deleted files. The report is pushed as a hidden context user message and gets a `FilesChanged` mark whose title lists the file names. After a reply's tool calls, if any call ran a command (`EXECUTE`, `TASK new` or `REPL`), `absorb_own_changes` refreshes tracked snapshots so changes the model made through a command are not reported back; a background task's later writes still are. Tracking is per worker and is not saved across restarts.

## Side chats

`src/side_chat.rs` implements retained side chats. The bubble button in the title bar, left of the window buttons (in the Oak look, in the tab strip), opens the source conversation's side chat in a resizable right-hand pane (default width 640 pixels, minimum 320, leaving the rest of the window at least 380 pixels where it fits). The pane shows only the transcript and message box with attachment, pause and ultrapause controls; it has no session box. Drafts, queued edits, reverts, tasks, shutdown and file changes use normal conversation paths, and closing the pane only hides the retained side chat. The bubble reopens it even after restarting Oak; drafts last only the current run.

The first opening snapshots the saved source off the window thread through `fork::make` (`Messages::snapshot` holds the source lock only for copying and reads the file after releasing it); a click while it is being made does not create a second one. The copy gets an id `side-<ms>-<random>`, title `Side chat: <source title>`, and the source's folder, provider, model, effort, fallbacks, role, custom prompt, `chat`, `code_mode`, `mix`, `format`, rolling state, tool policy, prefix, memory, earlier context, scratchpad (shared), notes, note ids, marks and `side_chat_of`. It does not copy tasks, subagents, goal, heartbeats, meters, inbox, seat, swarm or usage totals. `finish` answers lost calls, marks Quick replies as another thread's (`quick_replies_elsewhere`), and appends the fork instruction as a user message: `FORK_MESSAGE` for a coding conversation (side chat only; make changes only when explicitly asked) or `CHAT_FORK_MESSAGE` for a chat. The side chat waits for a question; the source continues independently. It shares the working folder and scratchpad, and in Code Mode copies the REPL snapshot. Closing the pane retains the chat and draft; Ctrl+W closes the pane while the side chat has focus. Its top bar has a Delete chat icon immediately beside the close X with confirmation, and right-clicking the bubble offers deletion when the pane is closed. Deleting the source conversation also deletes its side chat (`src/conversations.rs::delete_conversation`).

## Forks

`src/fork.rs` makes forks off the window thread (`fork::make`). A fork copies the durable context: transcript, provider, model, effort, fallbacks, role, custom prompt, Allowed-tools policy, `chat`, `code_mode`, `mix`, format, rolling summary state, prefix, session memory, earlier context, notes, note ids and marks. It does not copy running work: no tasks, subagents, goal, heartbeats, meters, inbox, seat, swarm, usage totals or Quick session. The copy gets an id `fork-<ms>-<random>`, its own title (`fork_title`: `Fork: <source>` unless the source already starts with `Fork: `, and `Untitled` for an empty title), its own scratchpad, a fresh tab and Home row, and waits for the user.

The copied prefix has its `pin` cleared so the first request renders the system prompt for the fork, naming its own scratchpad, instead of sending the source's pinned prompt; `SWARM` is removed from `prefix.kits`. `finish` optionally applies `RevertTo` for "Fork from here" (copying up to just before the chosen block or message end), answers lost calls, and calls `quick_replies_elsewhere` so the fork starts its own Quick thread and Quick is sent the whole conversation rather than only unseen messages. If the cut point is gone because the source changed, no fork is made.

`Messages::snapshot` copies the messages while the source lock is held only for the copy, then reads the source file after releasing the lock; a save writes a new file into place, so the opened file still holds the snapshot. Copy, cut, repair and save happen with no lock on the source, and `open_made` opens the finished fork or side chat on the next frame. A panic is caught: the user gets a toast, the source lock is cleared of poisoning, and the side-chat marker is removed so it can be tried again. Files in the working folder are shared, and image blobs are shared and never deleted. Nothing links a fork to its source, so deleting either leaves the other. Tests cover snapshots, panic recovery and long Quick forks (`a_fork_that_panics_says_so_and_can_be_tried_again`, `forking_a_long_saved_quick_conversation_is_quick`).

## Related documentation

- [agent-runtime.md](agent-runtime.md): worker loop, request construction, prefix invariant, tool execution and smart context.
- [../guide/swarms.md](../guide/swarms.md) and [../guide/conversations.md](../guide/conversations.md): user-visible behavior for swarms, side chats and forks.
- [../guide/agent-and-tools.md](../guide/agent-and-tools.md): tool catalog, roles, subagents, super agents, Code Mode and Advisor from a user's point of view.
- [storage.md](storage.md): data folder layout, conversation format, tasks and atomic saves.
