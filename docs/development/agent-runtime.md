# Agent runtime

Each conversation runs on its own worker thread. The worker turns the saved transcript into requests, streams replies, runs tool calls, maintains the prompt prefix and produces smart-context summaries. Provider wire details live in [providers.md](providers.md), UI rendering in [ui.md](ui.md) and storage in [storage.md](storage.md).

## Where it lives

- `src/agent.rs`: `Session`, `Live`, `Worker`, worker and turn loops, commands, usage-limit waits, fallbacks, reverts, summary installation and message shaping (`for_provider`, `request_messages`, `summary_messages`).
- `src/agent/reply.rs`: `request_body`, streaming event handling, cache keep-alive, `after_reply`, background summaries and Quick compaction.
- `src/agent/tool_calls.rs`: `Batch`, ordering (`waits_for`), `run_call`, ASK, task notifications, MONITOR delivery and file-change reporting.
- `src/agent/prompt.rs`: roles, templates, placeholders, kit blocks and the scratchpad folder.
- `src/agent/mini_swe.rs`: Mini SWE's standalone prompt, user-task wrapper, native `bash` schema and JSON observations.
- `src/agent/memory.rs`: goals, notes, heartbeats, progress meters, their tools and the session memory block.
- `src/agent/title.rs`, `src/agent/rewrite.rs`, `src/agent/alerts.rs`, `src/agent/pulse.rs`, `src/rename.rs`: titles, Freebuff prompt rewriting, ACCOUNTS, pulse and rename.
- `src/agent/rolling_capture.rs`: opt-in check that summary requests carry only the part of the conversation they replace, as the model saw it, against a fake API that records each request.
- `src/oak.rs`: the conversation format, `Request`, `Event`, stop reasons, usage and call-id fitting.
- `src/prefix.rs`: prefix invariant and per-provider system messages.
- `src/rolling.rs`: smart-context state, cut planning, tool-output clearing, summary requests and validation.
- `src/progress.rs`, `src/pausing.rs`: meter watchers and group pause/close behavior.

## Session, Live and the worker

`Session` is the handle shared with the UI: the conversation behind `Arc<store::Shared>`, `Live` UI state, atomic `paused`, `interrupt`, `deleted` and `resume` flags, a wake channel and the conversation's `Tasks`. `Live` holds the busy flag, status line, streaming blocks, queued user messages, pending task and monitor notes, pending ASK, queued `Command`s, pending revert, tool counts, pause flags and the pulse phase timestamp.

`Session::start_with` prepares a conversation before spawning its worker:

- Answers tool calls left without results by a previous close, except `EXECUTE continue` calls that can carry on (`answer_lost_calls_but`, `carry_waits`).
- Turns a saved `pause_queued` into `paused`, retires the removed `REQUEST_ASK` with a message, and sets `resume` when the conversation is paused; the worker checks the last message for a user turn when it resumes.
- Resets meter watchers, restores a pending ASK asked during a goal, starts unfinished plugin rewrites, starts progress watchers (`src/progress.rs`) and re-registers for notifications from tasks that survived the restart (`Worker::watch_revived`).
- Registers the session in the global `SESSIONS` table by conversation id and starts its worker thread only if it has something to do now: open task waits, revived tasks, inbox messages, heartbeats or a usage-limit wait. Otherwise the worker is stored as a closure and its thread starts on the first `wake` (a message, command, pause toggle, resume and so on).

The app makes a `Session` for every saved conversation at Oak start (`src/lib.rs`), not only when a tab opens; an idle conversation has no worker thread until it is woken (`Session::ensure_worker`). `Session` methods are the mutation points used by the UI and other sessions: `send`, `send_later` (for the next turn: `Queued::later`), `unqueue`, `hold`, `release` for queued messages; `command` for a queued `Command::Goal`, `Command::Effort`, `Command::Model` or `Command::Swarm`; `set_paused`, `request_pause`, `ultrapause`, `ultrapause_keeping_tasks` for pause; `interrupt`, `rewind`/`revert`, `resume_next`; `deliver` for inbox messages; `answer_questions`; `set_fallbacks`, `set_goal_paused`, `stop_heartbeat`, `remove_meter`; and `delete`, which marks the conversation deleted, stops Blender and hidden-desktop resources, kills tasks, removes the file and records the deletion. `take_spawned` and `take_deleted` hand started and deleted conversations to the window thread.

## The turn loop

`Worker::run` handles deletion, applies a waiting revert, retries a request interrupted by a usage limit before a restart, and sleeps while paused. When awake it takes queued messages, due heartbeats (`due_beats`), the inbox, queued commands and a resumed goal, pushes a user message if any of those produced content, and enters `turn()`.

`turn()` opens a thread scope so tool calls can start while a reply still streams. `turn_loop_with` then repeats:

1. Stop for a revert or interrupt; after an interrupt queued user messages are absorbed and sent at once. Those for the next turn stay (`Live::take_queued(mid_turn)`) until `goal_step`, where the model ended its turn, makes them `due`, or the turn returns to `Worker::run`; they go with a hidden note (`LATER`).
2. Wait for a usage limit (`wait_for_limit`) and hold while paused (`hold_while_paused`).
3. Gather input: task and monitor notes, inbox messages, queued messages, commands, background ASK answers, Advisor nudges and file-change reports join the next request.
4. Run `ask`, which builds the request, streams the reply and returns `Reply`: `Done(blocks, stop, usage)`, `Interrupted`, `Paused`, `Limited(reset_time)` or `Failed(error)`.
5. Handle the outcome:
   - A reply without tool calls ends the turn unless `goal_step` asks the model to carry on or a output/context limit error is recorded.
   - A reply with tool calls runs them through `Batch::finish` and loops for the next request. Mini SWE waits until the full reply is in, then runs only `bash`; a successful stand-alone submission command ends the turn. Three consecutive malformed replies end it with an error.
   - A Quick reply with `stop::COMPLETE` is already complete; `stop::STEERED` means Quick took in a user message mid-turn and continues on the same thread.
   - A safety-classifier refusal retries on the normal schedule, then every minute and a half, without falling back to another model (`wait_after_refusal`).
   - A "prompt is too long" error summarizes immediately (`summarize_now`) and retries unless the summary made no headway (`overflowed`).
   - A usage limit tries the conversation's fallbacks first (`fall_back`), otherwise records a wait until the account reset.
   - Other failures follow provider retry rules in `src/agent/reply.rs` and `src/api.rs`.

Usage-limit waits set `limit_wait` and a transcript mark. `wait_for_limit_if` sleeps until the reset plus `LIMIT_SLACK_MS` (15 seconds), ending early when another account is signed in or frees up (`api::accounts_freed`), when the user picks another model, or when a fallback is ready. `fall_back_if` picks the first fallback that can take the request now, applies `Command::Model`, clears the wait and adds a `FellBack` mark. Queued model and effort switches take effect in `take_commands` through `apply_command`.

### External worker turns

`src/external_worker.rs` accepts one authenticated, bounded request per connection. `App::logic` resolves a request against the real sessions (including with the window hidden), and `Session::start_external_turn` atomically reserves an idle session. `src/agent/external.rs` runs that turn through the usual streaming/tool loop, capturing the latest nonempty assistant reply even if a tool-only follow-up came after it. A distinct lease prevents an old connection from cancelling a later turn on the same session.

The socket thread watches EOF and the worker checks a sticky cancellation flag for the CLI deadline, UI interrupt or deletion. The worker finishes its scoped tool calls and kills its managed background commands before publishing the result. Task-exit notices are kept within their originating lease. An abandoned running lease becomes cancelled on app restart; it does not resume tool waits or model work. External conversations use a fixed provider/model (any provider; the CLI can change the effort with a turn, as `Command::Effort`) and a headless tool policy separate from the ordinary interactive harness. Gemini models on Antigravity's harness lose its agent, workflow, swarm and schedule tools too, and their `run_command` waits in the foreground (`external::COMMAND_WAIT`): the end of the turn would kill a background command they stopped to wait for. Freebuff backs off again on transient network/HTTP failures after the provider’s normal retries, without resending the user turn.

## Request construction and the system prompt

`Worker::request_body` in `src/agent/reply.rs` builds the next request and its `Pin`:

- `memory_for_request` refreshes session memory and context only on the first request or when the rolling base changes; otherwise the pinned memory stays as sent.
- `scratchpad` creates the scratchpad folder lazily, except for chats.
- Mini SWE skips Oak's role, session memory and starter kits. Its system prompt is a single sentence; the workflow is added to the request view of the first user message (or the summary after compaction), not to the saved transcript. Its Bash tool honors the `EXECUTE` policy entry.
- Kits are filtered by `tools::Policy`. Loaded protocols, the Advisor kit and a plugin model's GOAL kit join the list. `prefix::loads_of` finds kit LOADs shown in the current summary view: those kits stay out of the base prompt and tool list, and their tools appear as `prefix::Join` entries right after their LOAD result. Kits covered by a summary move into the base prompt and tools.
- Tool definitions come from `tools::definitions_with_policy`. A chat gets `tools::chat_definitions_for`; Code Mode gets only the `REPL` definition; a Mix adds `SWITCH`.
- `effort_for` maps the conversation's effort to a level the model accepts, or returns empty for models without effort levels.
- `c.messages.load_from(cut)` loads only the transcript from the active summary cut onward.

### System prompt rendering

`system_prompt_on` in `src/agent/prompt.rs` renders the role text with its variables and conditional blocks:

- Built-in roles compile through `build.rs` (`Normal`, `Normal codex`, `Super agent`; `prompts/chat.md` is a whole chat prompt). They embed self-contained `prompts/<id>.md` templates (`tools::LEAN`) with the harness text inline and explicit variables (`{{window}}`, `{{agents}}`, `{{swarm}}`, `{{mcp}}`, `{{mode}}`, `{{memory}}`). Comments (`<!-- ... -->`) are removed before placeholder lookup.
- Custom prompts live in settings and are copied into each conversation (`Conversation::custom_prompt`). With `tools::LEAN`, every prompt is rendered verbatim: only the `{{variables}}` and `{{#blocks}}` written in the prompt are expanded, and nothing (shared instructions, kit blocks, MCP instructions, mode notices or session memory) is appended behind the user's back; only the checker's note, while it is on, and the extra instructions the user wrote follow it. Plugin roles register through `add_roles` and keep their registration for the process lifetime; a plugin cannot replace a built-in id.
- `fill_prompt` strips comments, keeps `{{#windows}}`/`{{#unix}}` and `{{#main}}`/`{{#agent}}` blocks, and fills `{{folder}}`, `{{scratch}}`, `{{date}}`, `{{os}}`, `{{model}}` and `{{agent}}`. `system_prompt_on` also keeps `{{#full}}` (all but `local::basic_tools`), `{{#local}}` (`local::basic`), `{{#goal}}`, `{{#window}}`, `{{#agents}}`, `{{#swarm}}`, `{{#member}}`, and `{{#solo}}`.
- A model with a short window (`local::basic`: the local server's or a plugin's) gets the `{{#local}}` blocks. One with the basic tools only (`local::basic_tools`: a plugin's) gets no `{{#full}}` blocks, and `{{#goal}}` only with a goal. Loaded MCP server instructions (`mcp::prompt_section`) expand at `{{mcp}}`, except for plugin models.
- `prompt::with_extra` puts the user's extra instructions (`Settings::extra_instructions`, in force through `prompt::set_extra`) after whatever was rendered, chats and Mini SWE included, inside the closure the pin is rendered with, so a change waits for the pin's renewal. `agy_request` adds them to agy's prompt, which has no pin. `quick::briefing` and anything else that takes Oak's prompt apart uses `prompt::split_extra`.
- `prompt::with_checker` puts `oak::CHECKER_NOTE` before the extra instructions while the conversation's checker is on (`Pin::checker`, which renews the pin when it changes). `agy_request` adds it as well, and `quick::briefing` says it in the user's words.
- `kit_prompt` extracts a kit block from `prompts/tools.md` for the LOAD result (and for `{{window}}`, `{{agents}}`, `{{swarm}}` expansion). `prefix::loads_of` decides when that block and the kit tools move into the prefix.

### The prefix invariant

`src/prefix.rs` enforces that everything before the latest message stays as sent: system prompt, tools and earlier messages only grow, except on a summary cut, a user change to Allowed tools, the checker turned on or off, or a revert. A `Pin` holds the rendered system prompt, tool definitions, date, kits, effort, tool policy, working folder, model id, notes limit and whether it tells of the checker. Cache expiry, another account or model, settings changes and restarts do not renew the pin.

Mid-conversation changes travel as system messages (`SysMsg`) at the transcript position where they happened: a new date, a changed notes limit (with the current note total when over it), a changed tool definition (for example `AGENT`'s model list) or a kit whose LOAD a summary covers, and a changed effort on Claude models that accept per-message effort. How they travel depends on `Mode`:

- `Mode::Claude`: a mid-conversation `role: "system"` message with `tool_definition` blocks (beta `inline-tools-2026-09-15`) and an `effort` field (beta `mid-conversation-output-config-2026-07-01`). Models or endpoints that reject system messages fall back to generic mode (`plain_body`).
- `Mode::Codex`: a developer message and `additional_tools` items; a refusal turns Codex native messages off for the session.
- `Mode::Generic`: a `<system-reminder>` text block at the end of the user turn, with tool definitions in text. Tools cannot join the list, so a kit tool is called through LOAD with `input` until a summary covers the LOAD.

`State::prepare` renews the pin on a summary cut, a changed Allowed-tools policy or the checker turned on or off. `State::inject` places saved system messages at their original transcript positions in the request view. `State::fold` compresses content the pinned memory or prompt supersedes: NOTE call text once notes are in session memory, repeated LOAD results, and instructions of a LOAD that a later UNLOAD removed before the renewal. `State::reverted` reinstates or drops kits for the truncated transcript. Freebuff is the exception: its service checks the current date in its prompt and tools, so its prompt is always dated today while its messages still only grow.

## Conversation format and message shaping

`src/oak.rs` defines format 2, the internal currency between storage, the agent and every provider. A message is `{"role": "user" | "assistant", "content": [block, ...]}` with blocks of type `text`, `image`, `document`, `reasoning`, `tool_call` and `tool_result`.

- Stored images use `{media_type, blob, _oak_size}` referencing Oak's `images` folder (`crate::blobs`); `api::stream` restores base64 data for requests. `document` holds a PDF in base64 or plain text.
- `reasoning` holds `text`, optional `sig`, `by` (the provider that wrote it) and `redacted`; only the provider that wrote a reasoning block can use its signature. Claude also sends the short updates it writes to the user before its calls as `thinking` blocks, whose signature names the kind `narration` instead of `thinking`; `oak::is_narration` reads it, as Claude Code does. They stay `reasoning` blocks, since the API wants them back unchanged, but are shown, rewritten and sent to the checker as messages.
- `tool_call` has `id`, `name`, `input`; `tool_result` has `call_id`, `content` and optional `is_error`.
- Keys starting with `_oak_` never leave Oak; `clean` and `clean_blocks` strip them. Examples: `_oak_at` (when a block went in), `_oak_ms` (thinking duration), `_oak_tokens`, `_oak_tps`, `_oak_partial` (streaming input), `_oak_raw` (unparsed input), `_oak_calls` (Code Mode calls made from a script), `_oak_display` (shown files), `_oak_goal` (hidden goal blocks) and provider markers such as `_oak_repl`.

`fit_call_ids` makes call ids acceptable to the strictest API (1 to `max` characters of `A-Z a-z 0-9 _ -`, unique), with each result following the newest call of its id. Ids that already fit stay unchanged, and renamed ids depend only on earlier messages so requests still only grow. `from_anthropic` migrates old Anthropic-format conversations.

`Request` carries the provider kind, model, max tokens, system prompt, cleaned messages, tools, thinking flag, effort, purpose, cache TTL, optional one-hour anchor, summary instruction, fallback models, OpenRouter route, folder, conversation id, unseen Quick messages, Quick session, scratchpad, seat and Antigravity ids. `Usage` tracks input, cache reads, cache writes (total, five-minute and one-hour), output and reasoning tokens; `Usage::merge` keeps the larger report. `Event` is the provider stream currency: `Start`, `Usage`, `Block`, `Text`, `Reasoning`, `Sig`, `Input`, `BlockEnd`, `Stop`, `Cost`, `ServedBy`, `Retry`, `ThreadRestart` and `Headers`. Stop reasons are `end`, `tool_calls`, `max_tokens`, `refusal`, `context`, `pause`, `complete` and `steered`.

`for_provider` adapts the transcript when a conversation switches providers:

- Reasoning blocks written by another provider are left out because their signatures are invalid elsewhere; reasoning stays among models of the same provider.
- Quick snippet calls and their results are left out for other providers; the Oak calls they ran are already in the transcript.
- Calls wrapped by Freebuff (`freebuff_tools::KEY`) and Antigravity (`antigravity::NATIVE_KEY`) are sent only to that provider.
- Quick's read-back of a conversation on a fresh thread (`quick::is_boot`) is sent to no one.
- Quick-internal recovery instructions become a plain carry-on for other providers; `quick::STEERED_KEY` markers are dropped by key cleaning and handled by the filter.
- A message left empty by filtering gets a placeholder line.

`request_messages` combines the rolling view (`rolling::view`), `for_provider` and the context block at the start of the first user message. `summary_messages` rebuilds the part before a summary cut exactly as the model saw it, including folds and prefix system messages before the cut, and nothing kept verbatim.

## Streaming replies, stop reasons and early tool execution

`Worker::ask_inner` sends the request on a provider thread and consumes `Event`s until the stream ends, pauses or is interrupted. `Streaming::apply` updates `Live::blocks`:

- `Block` starts text, reasoning or tool-call blocks and sets the status line to "Thinking", "Writing" or "Writing <tool>"; `Text` and `Reasoning` append text; `Sig` stores a reasoning signature; `Input` accumulates partial JSON for display and names a kit tool being written through LOAD.
- `BlockEnd` records thinking duration (`_oak_ms`), spreads the reply's thinking token count across thinking blocks (`spread_thinking_tokens`; narration isn't in the count and gets none), parses and repairs completed tool-call input (`finish_call` with `tools::repair`, or keeps `_oak_raw`), and hands the call to the `Batch`. A call its provider already ran (Quick's `_oak_result`) is recorded with its result instead of running again.
- `Retry` updates the status line; `Usage` updates counters; `Stop` stores the reason and any classifier detail; `ThreadRestart` resets collected text and usage.
- `refresh` keeps the status line current as blocks, early tool calls and provider-run calls start and finish. A call that runs is named before the block being written.
- `Live::tokens` counts what the model wrote this turn: characters while a reply streams in, the provider's count once it reports one.

A pause requested while a request streams is deferred until the request ends (`end_request`), so the paid-for reply is kept and its tool calls still run. A pause that takes hold while streaming drops the reply and resends the same request on resume, so the model sees no trace of the pause. An interrupt stops the stream; running calls are handled by the batch. If a reply is cut short after some tool calls started (interrupt, pause, refusal, dropped stream), `Batch::kept` keeps the blocks up to the last started call and marks the reply `cut_short`, so those calls' results drive the next request.

Quick steering (`steer_quick`, `settle_steers`): while a Quick reply streams, text-only queued user messages and background ASK answers are handed to the running Quick turn unless `OAK_QUICK_STEER=off`. Messages Quick reports as taken in join the transcript after the reply's results; the rest stay queued. A Quick reply ending with `stop::STEERED` continues on the same thread after the message.

## Running tool calls

`Batch` in `src/agent/tool_calls.rs` runs a reply's calls on threads of the turn's scope. `waits_for` orders them:

- Read-only calls (`tools::read_only`: `READ`, `SEARCH`, `FETCH`, `DISPLAY`, `ACCOUNTS`, `TASK_LIST`, `AGENT_LIST`, `NOTE_LIST`, `SWARM_STATUS`, `SWARM_MODELS`, `SWARM_READ`, `MONITOR_LIST`, `BROWSER_HELP`) may run together, never crossing a call that changes something.
- Every other call runs alone: it waits for all earlier calls, and all later calls wait for it.
- A call can't know an ID that an earlier call of its reply returns, so `TASK wait` and `TASK output` without an `id` use `Worker::newest_task`: the task started last in the batch (a command moved to the background counts). `Batch::new` and each `TASK new` clear it, so it is never an older task's.
- Calls start as they stream in once their dependencies finish: `Batch::pump` starts ready calls as each call parses and reaps finished ones. `early_ok` holds back ASK (except a Quick decision card that runs alongside, `asks_alongside`) and calls whose input did not parse until the reply ends.
- A user message sets `stopped`: no more calls start, and unstarted calls get "Not run" results. `finish` reaps started calls, puts results into the transcript in call order, prepends them to the last user message, saves, and refreshes tracked files after commands.

`run_call` dispatches each call with live checks in this order:

1. `MAX_TOKENS` or `context` stop: "Not run" error telling the model to retry with smaller input.
2. Unparsed input (`_oak_raw`): invalid JSON error.
3. `chat_refuses`: a chat runs only `tools::CHAT_TOOLS` (web search, fetch and ASK), whatever was sent to the model.
4. `tool_blocked`: the Allowed-tools policy; a blocked `BROWSER act` cancels its plan and a blocked `TASK wait` ends its wait.
5. Antigravity-native calls, `REPL`, Code Mode's direct-call refusal, `LOAD`, `UNLOAD`, unloaded-kit refusal, MCP calls, BROWSER calls, WINDOW calls (Windows only), the retired `REQUEST_ASK`, Mix `SWITCH`, canonical input validation, `DISPLAY`, and image-producing tools (`READ` on an image, `SCREENSHOT`, image `SEARCH`).
6. Remaining tools through `tool_for`, including EXECUTE, tasks, NOTE/HEARTBEAT/PROGRESS/GOAL, CD, AGENT and SWARM.
7. EXECUTE output over 50,000 characters is saved to the scratchpad with a preview (`tools::persist`).

ASK builds an `Ask` with 1 to 6 questions and at most 10 options each (options may be strings or `{label, description}`). Without an active goal it sets `Live::ask` and waits for answers or a skip; user messages written meanwhile stay queued. With an active goal (`goal_active`), ASK returns at once, stores the questions in `Conversation::pending_ask` (persisted), and answers or a skip arrive later as an `<ask-answers>` message. A new ASK replaces any unanswered one and says what was replaced. `Session::answer_questions` delivers the answers and drops them if a newer ASK replaced the questions.

A task the user stops (`Tasks::user_stop`) has its notification put in `Conversation::quiet` instead, which wakes nothing and goes in with the next request; a monitor of it ends without one of its own. Task exit notifications come from `Worker::tell_exit`: when a `Proc` exits and the model has not seen the exit (`Live::reported`), a `<task-notification>` note goes into `Live::notes` and joins the next request even mid-turn. The notification inlines the log path and the tail of unread output (up to 16,000 bytes, with omitted line count). `EXECUTE continue` calls open at shutdown carry on first thing at the next start for the time left (`carry_on_waits`, `Conversation::task_waits`). `mark_reported` records that the model saw a task exit and drops a pending duplicate.

Files the model reads, writes or edits are tracked per worker in `changes::Tracked`; reporting rules are in [orchestration.md](orchestration.md). Chats and Code Mode have their own refusals (`chat_refuses`, `code_mode_refuses`) so a model cannot reach files or commands through a tool it was not offered.

## Smart context and summaries

`rolling::State` persists a conversation's smart-context state: whether summaries are off for the conversation, the active `Summary { cut, text, made_at, clear }`, measured prompt sizes on the current summary, last context size, compression count and saved tokens, last summary cost and error, legacy cold-clearing bounds, and Quick ratio, start and rebrief fields. Defaults are a 120,000-token trigger and 40,000 tokens kept verbatim; the trigger clamps to 20,000 to 2,000,000 and the keep to 5,000 and at most three quarters of the trigger. `max_trigger` limits the trigger to 90% of a model's context window, with a smaller cap for short windows. With normal compaction (`rolling::normal`, a setting for every conversation) `config_for` gives that cap as the trigger (the set trigger when the window is unknown) and keeps 20,000 tokens, whatever sizes are set. `summary_cap` limits a summary request's input to three quarters of the model's window.

`rolling::view_with` produces the messages a request sends:

- With an active summary it prepends `[Summary of the earlier part of this conversation] ... [End of summary]` and a continuation note. A cut at a user message gets an acknowledgement assistant turn so roles alternate; a cut at an assistant message follows directly. `detach_results` turns tool results whose calls were summarized into text.
- Old tool output in the kept part becomes `CLEARED` for results over 600 characters, except `LOAD`, `ASK`, `AGENT_NEW`, `AGENT_SEND`, `AGENT_WAIT`, `TASK_WAIT`, `TASK_CONTINUE` and `TASK_GET_NEW_OUTPUT`. Output in the newest `recent()` tokens stays: default 20,000, set by "Tool output kept" up to 1,000,000.
- `strip_oak` removes `_oak_` keys and renames legacy `BASH` calls to `EXECUTE`.

`plan_within` chooses the cut from the reported prompt size, measured boundaries and character estimates. Any message boundary can be a cut (a tool-result cut detaches its call); a user-turn start is preferred when it keeps no more than half again the target keep. A cut must take out at least `least_for(model)` tokens (10,000, or a quarter of the trigger for a basic local model) and fit within `summary_cap`; `plan_summary_within` reports when the oldest part left is too large for one summary request. With clearing enabled, `clear` marks where old tool output stops being cleared, based on the newest `recent()` tokens.

`summary_request_for` builds the summary request from the chat request:

- `summary_messages` sends only the part the summary replaces, exactly as the request that sent those messages gave it to the model: the previous summary, context block, clears, folds and prefix system messages before the cut, with placeholder results for calls whose results lie in the kept part. It excludes the verbatim tail, cleared-output placeholders, other providers' reasoning, transcript lines and reverted messages.
- `rolling::summary_request` sets purpose `Summary` and appends the housekeeping instruction to the last turn after a cache breakpoint. `prompt_for` asks for the summary in the user's voice and requires the headings `## Active Goal`, `## Previous Goals`, `## Timeline`, `## Current State` and `## Key Details`. With `tools::LEAN` (no `NOTE`), `LEAN_RULES` replaces the note-referencing instruction with stronger retention rules (exact paths, symbols, commands, decisions and rationale, rejected dead ends, verification results, background tasks and loaded kits). A basic local model gets a short variant.
- For Quick, `quick_summary_prompt` asks for a handoff in the user's voice, and `validated_summary` accepts only those exact five headings with content under each, rejecting plain refusals and incomplete shapes.

`rolling::summarize` tries a local model's configured cloud summarizer first (`rolling::set_summarizer`: Local model, DeepSeek, Particle-1, Nemotron or Haiku). `summarize_with` retries transient stream errors twice, asks again with a `NO_TOOLS` reminder when the model calls a tool, then turns tools off; it retries refusals on the API retry schedule, retries Quick's mid-reply service errors on fresh throwaway threads, and rejects empty or invalid Quick replies.

`finish_summary` installs a summary only if the base and revert count did not change meanwhile. It adds a `Summarized` mark pointing at the cut (`Mark::done` is the cut index), calls `install_summary`, records saved tokens and cost, and clears measurements. A refused summary retries after the retry schedule; other failures cool down for 300 seconds unless the context grows by a tenth. `after_reply` starts a background summary once the reported context passes the trigger and the summary is not cooling down; `summarize_now` runs it blocking when a request is refused as too long. The transcript on disk is never rewritten, and turning smart context off stops only new summaries while the current summary remains in use.

Quick keeps its own thread and does not use these summaries directly: `compact_quick` asks Quick's server to compact its thread (`quick::compact`), marks `MarkKind::Compacted`, and sets `rolling.quick_rebrief` so the thread's next message repeats Oak's briefing (`quick::rebrief`). A long Quick reply yields after its next tool result once the thread passes `quick_trigger_for` (`quick_should_yield`), so compaction can run unless one is running or cooling down. A summary made on another model replaces Quick's thread with a fresh one carrying the summary and kept part (`install_summary`, `open_compacted_thread`), and a too-long Quick request summarizes on a throwaway thread with the validated Quick format.

## Notes, goals, heartbeats and progress meters

`src/agent/memory.rs` owns the session memory block and its tools:

- **Goals.** `GOAL` has justify and finish actions. `GOAL justify` stores the justification; `GOAL finish` requires one, marks the goal finished, and control returns to the user when the turn ends. An endless goal refuses both actions and lasts until the user pauses or clears it. `after_turn` ends a finished goal with a `GoalFinished` mark, or sends a carry-on with a `GoalContinued` mark while the goal is open and not paused or interrupted. While a goal is active, ASK runs asynchronously and the model keeps working.
- **Notes.** (Only with `tools::LEAN` off, the classic toolset; otherwise they are in no tool, memory block or UI, and stay in the conversation's file.) `NOTE` actions are new, update (whole text), edit (exact `old_string` to `new_string`, optional `replace_all`), append, delete (`id` and/or `ids`, unknown ids skipped and named) and list. Each result gives the note's size and the total against the limit; the memory block lists `[3] (~40 tokens) text` with the total. The default limit is 2,000 tokens; Settings offers 1,000, 2,000, 4,000, 8,000 and 16,000, and saved values clamp from 100 to 1,000,000. `NOTE` refuses a new note or a change that makes a note longer when the total would pass the limit; notes already over a lowered limit are kept and can only be shortened or deleted. At 85% of the limit, the "Notes reminder" setting (on by default) adds a tidy-up reminder to `NOTE` results and the memory block; while over the limit it says the model must shorten or delete first.
- **Heartbeats.** `HEARTBEAT start` stores a message and an interval of 1 to 10,080 minutes; `stop` removes one. Due heartbeats are sent as `<heartbeat>` messages when the worker is idle or before the next request; beats missed while busy are skipped and rescheduled one interval later. The `TIME` kit replaces them; those set before it (`store::Heartbeat`, with `once` for a timer, which `due_beats` removes when it comes) go on, `TIME stop` ends them, and the old calls still work.
- **Schedules.** `src/schedule.rs` holds the app's one schedule (`schedule.json`), changed only through `schedule::change`, whose closure takes no other lock, since the window and agents' threads both use it. `App::run_schedule` ticks once a second in `App::logic`, so it runs while minimized; `run_task` makes a conversation or sends to one, and `end_runs` marks a run done once its session is idle. `src/schedule_when.rs` reads times and finds the next one (`When`: once, every, days, cron). A task's `check` runs on its own thread (`schedule::look`), and `send_if` with what it saw last (`Seen`) decides whether the message is sent; `left` and `until` end it. The `TIME` kit is `src/schedule_tool.rs`: a task it makes has `by` set to its conversation. `quiet` marks one that writes to the conversation that set it: it waits while that is at work, makes no `Run` and goes when it is over. Every scheduled message is a `SCHEDULE_TAG` block delivered through the conversation's inbox, as heartbeats are, so it isn't one the user wrote (`user_authored`). A task the user saves loses `by`.
- **Checker.** `src/agent/checker.rs` runs the checks of `Conversation::checker`. `Session::start` and `set_checker` put a session in its `BOOK` (`watch`), and one clock thread starts what is due, a thread per check. `Check::of` skips a session without a new assistant message since `Checked::seen` and the last `CHECK_TAG` message, or with one still in the inbox. The request (`Purpose::Check`) has no `conv`, system prompt or tools: one user message with `CRITERIA`, the reply's form and `abridged`. The checker gets each saved `reasoning` block's readable text in transcript order, regardless of provider, as labeled text rather than provider-native blocks. Signatures and encrypted data stay out, and blocks with no readable text are marked as such. When `fitted` drops parts for the context budget, it keeps thinking ahead of other agent content and the user's messages longest, and reports the number of thinking blocks omitted. `settle` sets `Checked::violation` (`Glance::flagged`) and queues the corrective message in the inbox, or clears the flag only on an accepted clean verdict. A revert or turning the checker off can cancel an unsent correction but does not clear the saved flag. `take_inbox` leaves corrections queued across Claude tool continuations, including through OpenRouter, to preserve signed thinking; Claude receives them at the next turn boundary. A deferred correction doesn't wake a tool wait. WRITE results carry their lines added and removed in `LINES_KEY`, since the old text is gone by then. Every check, a failed one or one whose verdict came too late too, is kept in `checks/` (`keep`): `records` gives a conversation's list from memory once it is read, `exchange` reads one transcript from disk. The UI is `src/checker_view.rs`.
- **Progress meters.** `PROGRESS set` stores a label, shell command and interval; a repeated label replaces the command and resets the meter; `remove` deletes one. At most 12 meters exist (`progress::MAX_METERS`). The watcher runs the command on schedule and shows the last line of its output; the first reading waits briefly before `PROGRESS set` returns.
- **Session memory block.** `render_memory` puts the goal, notes and total, heartbeats and meters under `# Session memory`. The block is part of the prefix and is rebuilt only on the first request, at a summary base change, or when the instruction files' loaded set changes. `memory_for_request` also loads instruction files and the memory index into the context block and adds a transcript mark when the loaded files change.

## Pause, interrupt, revert and resume

Pause has three forms. A normal pause (`request_pause`) queues behind a request under way in `Live::pause_queued`, saved on the conversation (`pause_queued`), and takes hold when the request ends so the reply is kept; otherwise `set_paused(true)` sets the atomic flag and conversation field at once. Paused workers send nothing; queued messages, notifications and heartbeats wait; a streaming reply is dropped and re-requested on resume. An ultrapause (`ultrapause`) sets the ultra flag, clears any queued pause and kills the conversation's tasks; the streaming reply is dropped, waits end, and running tools see `stopping()` so they stop and report what happened; on resume the turn carries on from those results. Pause all and close (`ultrapause_keeping_tasks`) stops everything immediately except `TASK wait` calls, whose tasks keep running and whose waits continue at the next start. `set_paused` keeps in `Conversation::stopped` that a pause came from an ultrapause, across restarts, and `Session::glance` gives lists and tabs what they show: a stopped session is neither busy (though its worker holds its turn) nor paused. `Live::held` marks a worker paused while holding its next request; `pause_settled` treats a worker as paused when idle, held, or running only waits. A pause survives a restart, including one still queued behind a request; `pausing.rs` coordinates pauses across subagents and the close dialog.

Interrupt (`interrupt`) sets an atomic flag read by the worker, waiting tools and retry sleeps. Interactions are recognized in that order: a revert is checked before an interrupt, and queued user messages are absorbed after an interrupt to start the next request at once. `retry_sleep` wakes early for a pause or a model switch away from the current provider.

Revert (`rewind`/`revert`) sets `Live::revert` and interrupts the worker; `apply_revert` runs on the worker thread after it stops:

- `RevertTo::Block(msg, block, was)` requires the block at that position to still equal what the user saw. In a user message earlier blocks (tool results) stay; in a reply earlier blocks stay unless only thinking remains, and calls among them keep their results while results of removed calls go too. `RevertTo::End(n)` cuts back to the first `n` messages (before a streaming reply).
- Quick state is adjusted (`quick_holds`, `quick_thread_reverted`, `quick_thread_edited`), pending ASK during a goal is cleared, marks and the cached last request are dropped, `Live::reverts` increments so summaries begun before the revert are discarded, and `resume` is cleared. Files on disk are never touched.

`resume_next` sets the resume flag so a worker takes up a transcript ending in a user message. A conversation paused when Oak closed starts with the resume flag set; when it is unpaused the worker checks whether the transcript ends in a user turn and carries on if it does.

## Titles, rewrites, model switches and bookkeeping

- **Titles.** A new conversation gets a first-line title from the first user message (or image name) at once. `Worker::name_session` then requests a short title in a background thread from `agent::title::title_for`: the OpenRouter title model when an OpenRouter key is set (falling back through OpenRouter's title models), otherwise the newest Haiku or the conversation's model at low effort; non-Claude providers use their own model instead of Haiku. The request has no cache, no thinking, a 64-token limit, a sentence-case instruction and fallback models for OpenRouter title models. `clean_title` keeps one line, strips punctuation and limits the title to 80 characters. `src/rename.rs` replaces the title, including one still being generated; the conversation id and history stay, and the conversation file takes the new name on the next save.
- **Rewrites.** A plugin's rewriter can rewrite replies, and optionally thinking and notes, for display while the model's own text stays in its context. `src/rewrites.rs` stores rewrites under a plugin key starting with `_oak_`, shows them in the transcript, starts unfinished rewrites again at session start, and drops note rewrites when the rewriter starts a new epoch. During streaming, thinking sections can be sent to the rewriter as they arrive.
- **Freebuff prompt rewrite.** `src/agent/rewrite.rs` has a disabled-by-default rewriter for Freebuff subagent prompts: with `ENABLED` true, a prompt containing a trigger word from `assets/freebuff-rewrite-triggers.txt` is rewritten by an OpenRouter model using `assets/freebuff-rewrite-prompt.txt` before the Freebuff agent receives it. With the switch off, Freebuff agents get their prompt as a plain message unchanged.
- **Model switches.** `Command::Model` and `Command::Effort` are queued and applied in `take_commands`. A session-box switch writes nothing to the transcript; the next request goes to the new provider/model with the same transcript filtered by `for_provider`, and the prefix keeps the system prompt rendered for the old model until a summary renews it (`Pin::model`). Effort is sent as request effort or, on Claude models that accept it, as a mid-conversation system-message change. Switching away from Quick, Freebuff or Antigravity applies provider constraints (`chat_refuses_provider`, `code_mode_refuses_provider`, `mix_refuses_provider`, `agy::refuses_model`).
- **Usage and cache bookkeeping.** `after_reply` adds the request's tokens to `Conversation::tokens`, records the prompt measurement and cache record (TTL from the provider, optional one-hour anchor), and arms cache keep-alive for Claude requests. `keep_alive_due`/`keep_warm` send a non-generating request about half a minute before the five-minute cache expires and keep it alive up to `KEEP_ALIVE_FOR` (30 minutes) after the user's last request when the setting is on and the last request fits. `cache_ttl` chooses the TTL and one-hour anchor. `alerts.rs` forms the ACCOUNTS result: it names the current model and reports the OpenRouter credit (warning under `LOW_BALANCE` of $0.50); Claude and Codex plan limits are Oak's own business and are not reported to the model. `pulse.rs` records the session phase and last progress in the conversation (`progress_at`, `progress`), never sent to providers, for super-agent views and `AGENT_LIST`.

## Related documentation

- [orchestration.md](orchestration.md): subagents, swarms, super agents, Advisor, Code Mode, scratchpads, monitors, file changes, side chats and forks.
- [providers.md](providers.md): provider adapters, wire formats, accounts and limits.
- [storage.md](storage.md): conversation files, lazy message loading and saves.
- [../guide/conversations.md](../guide/conversations.md) and [../guide/agent-and-tools.md](../guide/agent-and-tools.md): user-visible behavior of conversations and tools.
