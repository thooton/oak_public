# Providers and accounts

Oak can use models from several providers, each through one or more accounts. This guide covers the providers Oak offers, signing in and adding keys, rotation, usage limits, fallbacks, switching models, AWS Quick and Cloud sessions.

## How providers and accounts work

A provider serves models through accounts. An account is a subscription login (Claude, Codex, Google Antigravity, Freebuff, AWS Quick) or an API key (Claude, OpenRouter, Muse Code, NodeClub, Refuseless). A conversation keeps its provider, model and account (its seat) in its saved state.

Providers appear in this order in pickers and on Home (`src/providers.rs`): Claude, Codex, Antigravity, OpenRouter, Muse Code, NodeClub, Freebuff, Refuseless, AWS Quick, AI Studio (on Home only: it has no models to pick), Local and Plugin. Each has an icon from `assets/`.

Home's right cell, headed `Providers`, groups the accounts of the signed-in providers. Each provider box shows its name, account count and a summary (`src/providers_view.rs`):

- **Claude, Codex and Antigravity:** summed shared limits (`5h` and `Week`, or every quota pool for Antigravity) with the next reset; an API-key-only Claude box says `API keys, pay as you go`.
- **AWS Quick:** the average `Month` across the logins.
- **OpenRouter and Refuseless:** `Available credits` and `Credits spent` through Oak.
- **Muse Code:** `Billing` (`pay as you go`) and `Spent through Oak`.
- **NodeClub, Freebuff, Local and Plugin:** `free`.

Clicking a provider box opens its account cards. Each card shows how many conversations are on the account now (`1 active`, `2 active`), or `this machine` when the account is local to it. Right-click a card to move it to a vault or remove or sign it out. Claude account cards also list the usage-limit resets Anthropic offers for that account.

## Providers

### Claude

Claude is the default provider. Models are the newest Opus, Sonnet, Haiku and Fable that the Models API lists (`src/api/models.rs`), each with its own effort levels and maximum output. If the current Claude account can't refresh the list, Oak tries the other Claude accounts, then shows the last good list if it has one. Fable's entry says how the accounts' plans pay for it, including any time-limited launch offer and usage credits after it.

An account is either a subscription login or an API key. Subscription accounts have a plan read from the profile: Pro, Max, Ultra, Team Standard or Team Premium. Oak shows Max and Ultra for the Max 5x and Max 20x tiers; stored data, the usage log and vaults keep the names `Max 5x` and `Max 20x`. Claude plan limits are shared `5h` and `Week` windows that apply to every Claude model, plus model-scoped quotas such as Fable's week. API keys are pay as you go and have no plan limits.

Claude-specific settings live in Settings:

- **Prompt cache:** `Auto` (default), `5 minutes` or `1 hour`. Auto chooses the lifetime per conversation from whether a long enough pause is likely (`src/cache_ttl.rs`).
- **Server threads:** experimental API that sends only new messages and lets the server keep the conversation; falls back to a full request if needed.
- **Keep cache warm:** on by default; Claude rereads an idle conversation's 5-minute cache just before it expires, up to 30 minutes.
- **Cache diagnostics:** on by default; Claude reports why a request missed the cache, logged in `usage.jsonl`.

### Codex

Codex serves the GPT models a ChatGPT plan includes, through the backend the Codex CLI uses (`src/codex.rs`). Sign in with a `Codex account`. The model list includes GPT-6.2 Astra and Sol, GPT-6.1 Sol and Terra, GPT-6 models and GPT-5.6 models, each with its own context window and effort levels (some up to `max` or `ultra`).

Codex accounts have 5-hour and weekly limits. Home sums them by plan size: Plus counts 1, Pro 5x counts 5 and Pro 20x counts 20.

### Google Antigravity

Antigravity serves Gemini, Claude and GPT-OSS models through a Google account sign-in (`src/antigravity/mod.rs`). Oak model ids carry the `antigravity/` prefix.

Quotas are split into pools, such as `Gemini Models`, `Claude and GPT models` and `Gemini 4 Argon`. Each pool has its own `5h` and `Week` windows (some pools have only one) with reset countdowns. The composer shows the conversation's active pool; an account card on Home shows every pool; the provider box sums each pool across accounts and shows the next reset. A full weekly limit fills that account's 5-hour bar in the same pool and shows when it can next be used.

Antigravity's Gemini models can run on Antigravity's own harness, with Antigravity's prompt, skills and tools and the folder's `GEMINI.md` and `AGENTS.md` rules. The New screen says when that applies. The other providers and Antigravity's Claude and GPT-OSS models do not use that harness. See [agent-and-tools.md](agent-and-tools.md) for the user-facing behavior.

### OpenRouter

OpenRouter serves models from other labs, including DeepSeek, through its Anthropic-format Messages endpoint (`src/openrouter.rs`), paid per token from the account's credits. Add an `OpenRouter API key` (`sk-or-v1-…`, from `openrouter.ai/keys`). Each conversation uses one key through rotation.

OpenRouter models have built-in entries and models added in Settings under `OpenRouter models`. `Add…` opens a searchable picker of OpenRouter models that call tools; an added model shows in the model picker with an OpenRouter key and can be removed with a click on its name. Built-in requests carry price ceilings so routing goes to cheaper full-precision providers; free models are capped at $0. When no provider within the ceiling can take the request, Oak tries again at the maker's price.

Settings also has:

- **OpenRouter routing:** `Balanced` (cost times the square root of time, default), `Cheapest` (cost per request, counting cache reads), `Fastest` (first token plus reply time) or `OpenRouter` (OpenRouter's own routing within Oak's price ceiling). A conversation stays with its provider while it is within 1.3× of the best, to keep its cache.
- **Title model:** `Nemotron 3.5 Lightning` (free) or `Gemma 4 31B` (a fraction of a cent per title). Each is the other's fallback and either requires an OpenRouter key.

An OpenRouter account card shows the key label, `Credits left`, `Credits spent` and any key or credits error. A rejected key says `Key rejected: remove it`.

### AI Studio

A Google AI Studio key writes down the words in audio and video files for `READ`, whichever model a conversation is on (`src/aistudio.rs`). It serves no models itself. Oak only asks models that have a free tier, so with a key whose Google project has no billing every request is free, and one over the limits is refused instead of charged. Oak can't see whether a project has billing. On the free tier Google may use the audio to improve its products.

`gemini-transcribe-1` gives the words with their times and speakers (free limits: 30 requests a minute, 300 a day, per Google project). Antigravity describes the music and other sounds at the same time, or `gemini-3.6-flash` and `gemini-3.5-flash-lite` on the key without an Antigravity account. Without a key, or when it fails, Antigravity does all of it.

### Muse Code

Muse Code serves Meta's Muse models through the Meta Model API with a Meta Model API key (`LLM_…`, from `dev.meta.ai`), paid per token (`src/musecode.rs`). Models are Muse Spark 1.3, Muse Wonder 1.0, Muse Ember 1.0 and Muse Spark 1.3 Contributor, each with effort levels low, medium, high and xhigh, and always-on adaptive thinking. `Muse Spark 1.3 Contributor` is a contributor mode: Meta may train on what is sent to it. A Muse Code subscription works only in Meta's own `muse` CLI; Oak does not use it.

Keys are checked against the model list when added. The account card shows `Billing: pay as you go` and `Spent through Oak`, computed from each reply's tokens at Meta's listed rates. A rejected key says `Key rejected: remove it`.

### NodeClub

NodeClub serves Qwen through an OpenAI-compatible chat completions API (`src/nodeclub.rs`). It has one model, Qwen3.8 27B, with 128k context, up to 32,768 output tokens and effort levels low and high. Add a `NodeClub API key` (`sk-…`, `api.nodeclub.ai`). NodeClub is free; the account card shows its key and `Tokens since Oak started` (new prompt tokens, cache reads and output over its requests).

### Freebuff

Freebuff is a separate agent service Oak talks to as a pipe (`src/freebuff.rs`), with its own login, agent definitions and system prompt. Sign in with a `Freebuff account` in the browser. It is free and serves DeepSeek V4.1 Flash Fast with effort levels minimal, low, high and max. Freebuff controls session expiry and usage limits. Oak can renew an expired session within the same turn, without a grace countdown or an extra user message.

Freebuff runs its own system prompt and tools. By default Oak adds its prompt and extra tools in a setup briefing that Freebuff reads before doing other work. When starting a conversation with Freebuff, turn on `Use only Freebuff’s tools` to skip that briefing (including the selected Oak prompt preset) and disable calls to Oak-only tools. Freebuff’s own file, shell and other tools still run locally through Oak and respect `Allowed tools`. Oak goals are unavailable without the extra tools. Freebuff’s system prompt date is always today’s and a new day renews its cache; its messages still only grow. Device identifiers are synthetic and generated per Oak data folder, not taken from the real machine.

### Refuseless

Refuseless serves hosted abliterated models through an OpenAI-compatible API, paid per token from credits on the account (`src/refuseless.rs`). Add a `Refuseless API key` (`abl_…`, `refuseless.com`). Models are GLM 5.3 Flash Abliterated, DeepSeek V4.1 Flash 1214 Abliterated and DeepSeek V4.1 Flash 1214 Fast Abliterated. They read images and take effort levels low, high and max; the DeepSeek models also accept off.

The account card shows `Credits left` and `Credits spent`. A rejected key says `Key rejected: remove it`.

### AWS Quick

AWS Quick is Amazon Quick's own agent, not a token pipe (`src/quick/mod.rs`). Quick runs its own system prompt, agent loop and model (Claude Opus through Bedrock) over its chat WebSocket. Oak runs the tools Quick asks for in the conversation's working folder, with the same tools it runs for other models.

The picker lists Quick's three modes, `Quick Smart`, `Quick Balanced` and `Quick Fast`, each with effort levels low, medium and high. Quick has no xhigh or max: a conversation at either goes as high.

Sign in with an `AWS Quick account` in the browser through AWS IAM Identity Center's OIDC flow. A conversation is a Quick thread whose id is the conversation id, so Quick keeps the thread history and Oak sends only the newest user turn. When another provider worked on the conversation since Quick's last reply, Oak sends that part too as `<conversation_so_far>`. Quick threads are incognito by default, so Quick saves no memories from them; `OAK_QUICK_INCOGNITO=0` turns that off. A thread that began without incognito stays plain, tracked in `quick-plain-threads.json`.

Quick's reply markup is read, not shown: decision cards become an Oak ASK at the reply's end, and the answers go back as Quick's `<decision_response>`. Quick's own server calls (`web_search`, `kg_search`, cloud `run_python`, `load_skill`) show as tool blocks. A message past about 45,000 bytes is uploaded whole as files in the thread workspace (`src/quick/handoff.rs`), and Quick's reads of them show as one closed row. Quick compacts long threads itself (`src/quick/compact.rs`); Settings and the Compaction box control Oak's compaction behavior for Quick conversations (see [conversations.md](conversations.md)).

The account box shows `AWS Quick, <plan>`, the account email, a `Month` usage bar and, while used, a `Session` window bar with reset countdowns. `OAK_QUICK_HOST` names the socket host instead of the one the sign-in callback reports, and the box says `Workspace address not reported: set OAK_QUICK_HOST` when no host is known. Connected to a vault, a Quick login is kept there with the client registration and refresh token so every machine connected to the vault has it. See [development/quick.md](../development/quick.md) for the internals.

### Local llama.cpp

Oak connects to one llama.cpp server of your own (`llama-server`) through its Anthropic Messages endpoint (`src/local.rs`). Add it with `Local llama.cpp server`: the URL (default `http://127.0.0.1:8080`), an optional model name and an optional context cap. Empty fields use what the server reports.

Oak reads the server's model and context from `/v1/models` and `/props` at start, on adding and after requests that reach it (at most once a minute), so a server started later or restarted with another model or `-c` is picked up. The context cap never goes past the server's own window. The default context is 32,768 tokens when the server cannot report one, and Oak works with at least 4,096. Right-click the server on Home and choose `Edit server` to change its name or context cap.

The model has the same tools, kits and MCP servers as any other, and can start subagents and run a swarm; those run on its own server too unless given another model, sharing its request slots. Its context is short, so its prompt also has the `{{#local}}` parts (read sparingly) and its summaries are early and short. Sessions on other models are not offered it for their agents. It is sent no images: a screenshot or picture reaches it as a line of text saying one was there. Thinking is off at low effort and for summaries and titles. The account card shows the model name, address, context and total tokens used. `Local summaries` in Settings chooses who writes a local model's summaries: the local model itself (thinking off), DeepSeek, Particle-1 or Nemotron through OpenRouter, or Haiku through Claude; local summaries stay on your server and pause the session, and the setting falls back to local when the chosen account is absent.

### Plugin-provided models

Plugins can serve models through one provider, `Kind::Plugin` (`src/provided.rs`). It is named after the plugins' providers, shown with the plugin's logo, and its model ids are `plugin:<provider>/<model>`. A request goes to the plugin whole (system prompt, Oak messages and tools), and its events come back as Oak events, so its tool calls show and run like any model's.

Plugin models are free and have no accounts. They get reduced treatment: the basic tools, the `{{#local}}` prompt, short summaries and no MCP servers. They work in normal conversations and as subagents' models (a subagent on one gets the basic tools, with AGENT to message the main session and its siblings): chats, Code Mode, Mix and swarms refuse them. A model whose plugin is not running fails its request with a message saying so. A failure starting `prompt is too long` summarizes the conversation and asks again, as for any provider. Author details are in [../PLUGINS.md](../PLUGINS.md).

## Adding accounts and signing in

Open Home's `Providers` column and click `+ Add account`. The menu offers `Claude account`, `Codex account`, `Antigravity account`, `OpenRouter API key`, `Muse Code API key`, `NodeClub API key`, `Freebuff account`, `Refuseless API key`, `AWS Quick account`, `AI Studio API key` and `Local llama.cpp server` (disabled once a server is added).

Browser sign-ins copy the sign-in link to the clipboard and show a form while waiting:

- **Claude:** paste the code from the sign-in page into the `Authorization code` field.
- **Codex:** Oak listens on `localhost:1455` for the callback; if that port is unavailable, paste the callback URL into the `Callback URL` field.
- **Antigravity:** Oak listens on `localhost:51121`; if that port is unavailable, paste the callback URL.
- **Freebuff and Quick:** browser approval finishes in the background. Quick's column shows `Waiting for the browser to approve Oak…` while it waits.

API-key forms validate the key before saving: OpenRouter uses `sk-or-v1-…` (`openrouter.ai/keys`), Muse Code uses `LLM_…` (`dev.meta.ai`), NodeClub uses `sk-…` (`api.nodeclub.ai`), Refuseless uses `abl_…` (`refuseless.com`) and AI Studio uses a key from `aistudio.google.com/api-keys`. Oak also reads `OPENROUTER_API_KEY`, `META_API_KEY`, `NODECLUB_API_KEY`, `REFUSELESS_API_KEY` and `OAK_AISTUDIO_KEY` when set (not `GEMINI_API_KEY`, which may be a paid key). Keys are stored in Oak's data folder or on a connected vault, which shows where each key is kept in the add form.

The local server form takes its URL, name and context cap. Empty fields use what the server reports when it runs.

### Accounts, vaults and removal

Logins and keys are kept on this machine in Oak's data folder. Oak renews a Claude or Codex login itself when its access token nears expiry. A plugin can bring a vault (`src/api/vault.rs`), an external store that keeps logins and keys and renews them for several machines. When a vault that takes new logins is connected, new sign-ins go to the vault; Oak keeps only access tokens and uses the logins on this machine only when none of the vault's accounts can be used. When the vault is disconnected, or its plugin is switched off or removed (applied by Reload or a restart), its accounts leave this machine but stay in the vault, and they come back when it connects again.

- Right-click an account card and choose `Move to <vault>` to move a login or key to the vault. Claude accounts on this machine shown beside vault accounts appear under `Local fallback accounts`; `Move all N to <vault>` moves them together.
- Removing a shared account says `Remove shared account (every machine)` or `Sign out (every machine)`; the account is removed everywhere.
- Removing a local account says `Sign out`, `Remove from this machine`, `Remove OpenRouter key <label>`, `Remove NodeClub key <label>`, `Remove Refuseless key <label>`, `Remove Muse Code key <label>`, `Sign out of Quick` or `Remove server`.
- Removing an account forgets its seats, so conversations that used it pick another account or wait for one.

Accounts and keys are owner-only files on Linux. See [data-and-privacy.md](data-and-privacy.md).

## Rotation and waiting

Settings → `Account rotation` is on by default (`src/rotation.rs`). A conversation keeps its account for as long as it can because its prompt cache lives on that account. A new conversation takes the account with the most room after what active conversations on it will use, so parallel conversations spread over accounts; active conversations of the same family (a swarm's lead and agents, a conversation and its subagents) count far more against an account. Preferred accounts (those in a vault) are used before local fallback accounts, and ties go to the account that resets first.

A conversation moves when its account is used up: the request goes again through another account, and the transcript shows an `account rotated` line. A key the provider rejects is skipped the same way. Once the cache is cold anyway, a conversation also moves when its account has under 15% left and another has 20% more. When rotation is off, a conversation keeps its account even when used up and waits for its reset.

When every account is used up, Oak waits for the first reset, or until an account is signed in or comes free early. An account refused for its limit is usable again once a newer usage reading shows its 5-hour and weekly limits below 100%, which also catches a reset used elsewhere. A verified Ultra account has no 5-hour limit, so its weekly limit is enough. Shared windows apply to every Claude model; model-scoped quotas such as Fable's week apply only to that model family. Waiting on only such a quota, the wait line names it (`All accounts at their Fable limit`) and says other models have room. Refusals without a shared-window claim stay with the requested model family, and cloud refusals with no known scope do not disable desktop models. Waiting conversations recheck eligibility for their current model, including fixed seats, so an old wait cannot hide available room.

Plugins can register lower shared usage cutoffs for Claude subscriptions (plugin interface version 18, `Registrar::claude_usage_cutoff`). Once Oak observes a cutoff, it sends no new model requests through that login, regardless of model or cache warmth. A cutoff forces rotation even when ordinary rotation is off; when every account is held, fallback and waiting apply as usual. A window holds until it resets or a fresh reading shows room. Requests already dispatched can finish, and usage reads remain available. An existing cloud session cannot continue on a held account, but can be viewed, stopped, and moved when its provider has a session kit. The model is never told about a cutoff.

## Usage, limits and resets

Each account card shows its own usage (`src/composer.rs`):

- **Claude subscription:** the provider and plan (`Claude, Max`), email, `5h` and `Week` bars with percent used and reset countdown. A used-up weekly limit holds the 5-hour window too, and its tooltip says so with what the 5-hour window itself reads. API-key accounts say `API key, pay as you go, no plan limits`.
- **Codex:** `5h` and `Week` bars with reset countdowns.
- **Antigravity:** every quota pool with its windows and countdowns.
- **AWS Quick:** `Month` usage with units when available and reset countdown, plus `Session` while used; a plan label such as `AWS Quick, Lite trial`.
- **OpenRouter and Refuseless:** `Credits left` (red under $1) and `Credits spent` through Oak.
- **Muse Code:** `Billing` and `Spent through Oak`.
- **NodeClub and Local:** tokens used; both are free.
- **Freebuff and Plugin:** free.

Home's provider boxes sum the accounts' limits by plan size for Claude (Pro 1, Team Standard 1.25, Max 5x 5, Team Premium 6.25, Ultra 10) and Codex (Plus 1, Pro 5x 5, Pro 20x 20). A used-up week fills the summed 5-hour line too; a model's own quota is not summed.

Home's usage preview shows what 1% of the 5-hour limit buys (`src/usage.rs`). Clicking it opens the Usage page (`src/usage_view.rs`) with the tabs `$ per 1%`, `API cost`, `Tokens`, `Limits` and `OpenRouter` and the ranges `24h`, `7d` and `30d`. The page reads `usage.jsonl`, which records every reply's tokens and cost with the account's plan utilization when it was sent; plugins can add records from other machines. Claude replies are valued at API list prices so different models add up fairly; OpenRouter replies at what they cost.

### Claude usage-limit resets

Anthropic offers Claude accounts usage-limit resets (`Full reset`, `Fable reset`, `5-hour reset`, `Weekly reset`). Oak reads the usage report, which includes them, at least every 15 minutes (`src/api/resets.rs`). Each reset appears under its account card on Home with its expiry.

Clicking a reset opens a dialog (`src/resets_view.rs`) that reads the resets afresh, says what the reset refills, what is left of those limits and when it expires. The reset is used only after the person ticks that they understand and presses `Yes`; each dialog uses one request id so trying again cannot use it twice. Nothing else uses a reset: not an agent, not rotation, not a retry.

## Fallbacks

A conversation can list other models, each with its provider, in priority order. The session box's fallback row shows the list (its hover lists them); clicking opens a dialog to move entries up or down, remove them, and `Add…` from the models the provider row offers, less the conversation's own model and those already listed. Changes save at once. Forks and side chats copy the list; subagents start without one.

A conversation moves to the first eligible fallback when a request fails for good (after the usual retries, or a rate limit's five minutes) or when every account of its provider is at its limit. The fallback must not be its current model or one that failed this turn, must be usable by a chat or Code Mode conversation, and must be ready now (`providers::Kind::ready`): signed in; for Claude, Codex and Antigravity an account with room; for a plugin model its plugin running; other providers are tried as they are. The request goes again on the fallback, using the same switch as a model switch: effort is kept, the cache becomes cold, and the model is not told. The move ends a wait for the old provider's limit and adds a transcript line, `fell back to <model> on <provider>, after: <why>`. The conversation stays on the fallback.

During a limit wait, a fallback that is added or becomes available can also take over, still skipping models that failed this turn. A reply clears what failed this turn. With no fallback left, the turn fails or waits for the reset. A model the user picked meanwhile goes first. A safety classifier's refusal or an interrupt never falls back.

## Switching models

The session box's model pickers can switch between every provider, and the same switch applies to a subagent's model, a fallback and a Mix's `SWITCH` (`src/agent.rs`). Nothing is written to the transcript and the model is not told; the new model reads the conversation as its own under the system prompt as it was sent, until a summary renews it.

What one provider's model wrote and another cannot take is left out of its request (`agent::for_provider`): reasoning another provider signed, a Quick snippet's own call block and its result, the Freebuff call an Oak call was made from, and the Antigravity native call an Oak call was made from. Tool call ids are fitted to Claude's pattern and made unique per conversation where an API checks them, so ids from a plugin, NodeClub or Quick never collide. Antigravity gives another model's calls the stand-in signature Google documents rather than turning them into text. Each reply's blocks are marked with the provider that wrote them. Quick receives what other models wrote since its own last reply as `<conversation_so_far>`, so switching to it loses nothing.

When Claude continues another provider's tool turn without signed Claude thinking, Oak uses `disabled` or `between_tools` as the model supports, caps effort at high in those modes and keeps adaptive thinking on for models that require it. Only adaptive thinking gets the context edit that preserves earlier thinking. Prefix and cache details are in [../development/agent-runtime.md](../development/agent-runtime.md) and [../development/providers.md](../development/providers.md).

## Model requests and VPNs

On Linux, Settings → **Model requests** chooses how requests to model providers leave the machine, with their sign-ins, usage and model lists. Tools, commands, web search, FETCH, browsers, plugins, protocols, a local server and updates always use the system's default route, so a VPN can carry those while model requests go around it.

- **Default route**: like everything else.
- **Outside Mullvad** (when Mullvad is installed): through **Oak model relay**, a small program Mullvad lets out of its tunnel. Oak cannot start it that way itself: choosing the option adds it to the applications in the Mullvad app, and the user starts it there, under Split tunneling. It runs until logout or until the setting changes (which also removes the entry), so it is started once per login. With no tunnel up, requests need no relay. Settings shows whether it runs. Other programs running as the same user could use the relay too.
- **An interface** (such as `wlan0`): connections are bound to it. This goes around a plain WireGuard tunnel. Mullvad's firewall blocks it while Mullvad is connected.

When the chosen way is unavailable, requests fail and say why; they never fall back to the VPN. Name lookups may still go through the VPN. Requests in progress when the setting changes finish the way they started.

## Cloud sessions

Cloud sessions (`src/cloud.rs`) are Claude Code sessions in Anthropic's cloud on the Claude accounts (logins on this machine and a vault's, when a plugin brings one). The `Cloud` tab on Home lists them, and the New screen's `Cloud` choice starts one. Oak calls Anthropic's session API itself and only while sessions are on screen: the list is fetched while Home's Cloud tab shows, and a session's stream is open only while its tab is shown. Nothing polls in the background. Each account gets an environment named `OAK <hash>`.

- **Starting and viewing:** a new session starts with the text or attachments in the message box; pictures go as attachments. Its title comes from the text (or `Picture`). It opens as a tab with a read-only transcript and a corner box showing the provider, account, state (`Connecting…`, `Waiting for you`, `Sending…`, `Working`, `Idle`) and actions.
- **Approvals:** when the session needs approval for a tool, the box shows `Approval required: <tool>` with `Allow` and `Deny`.
- **Stopping and archiving:** `Stop` interrupts work. `Archive` removes the session from the list here and everywhere else and returns to Home's Cloud tab.
- **Usage limits:** when the account reaches its limit, the box says until when and offers `Move to another account` when the provider has a session kit and another account is free. What is in the message box goes with it. Carry-over writes the whole event history as text to the session kit's server (`src/cloud/cloud_carry.rs`), and the new session's first message names it for the kit's `resume` tool; pictures ride along.
- **Session kits:** a plugin's `SessionKit` gives sessions a setup script and environment variables, a block at the start of the first message (hidden in the transcript), a files box (`Files on <server>`) to send files to the session and save or delete them back, and `Move to another account`.
- **Cloud backends:** a plugin's `CloudBackend` adds its own service with its own accounts, its own Home tab and its own New screen choice. A session whose backend is not loaded stays in its tab and says so.

Plugin details are in [../PLUGINS.md](../PLUGINS.md) and [../development/providers.md](../development/providers.md).

## Where to go next

| Topic | Doc |
| --- | --- |
| Provider internals, account format and wire quirks | [../development/providers.md](../development/providers.md) |
| AWS Quick internals | [../development/quick.md](../development/quick.md) |
| Agent loop, prompt prefix and model-switch hooks | [../development/agent-runtime.md](../development/agent-runtime.md) |
| Conversations, goals, notes, smart context and Compaction | [conversations.md](conversations.md) |
| Tools and providers as seen by the agent | [agent-and-tools.md](agent-and-tools.md) |
| Data folder, secrets and what leaves the machine | [data-and-privacy.md](data-and-privacy.md) |
| Settings and Home layout | [interface.md](interface.md) |
| Writing plugins with vaults, cloud backends or model providers | [../PLUGINS.md](../PLUGINS.md) |
| Documentation index | [../README.md](../README.md) |
