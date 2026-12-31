# Swarms

`/swarm <task>` makes a conversation the coordinator of a team of Oak agents that work in the same folder and talk on one shared message board. The coordinator hands out the work and reports to the user; the members do the technical work.

## Starting a swarm

Start a swarm with `/swarm <task>` in the message box of a conversation, or on the New screen. `/swarm` is recognized only as a whole command at the very start of the message box, followed by a space, a line break or nothing; the border turns yellow while it is typed. An empty command shows `Write the task after /swarm` and keeps the text. On the New screen it starts a new conversation whose title is the first line of the task, cut to 60 characters.

Only a conversation the user started can coordinate a swarm. `/swarm` is refused in a chat (`A chat can't run a swarm`), in Code Mode (`Code Mode can't run a swarm`), and on a super agent (`A super agent can't run a swarm`). In an existing conversation it is also refused in a side chat, in a subagent, and in a conversation on Freebuff or a plugin model. Cloud sessions and plugin tabs treat `/swarm` as ordinary text. The task is checked when the command runs, so the refusal appears as a hint above the message box and the text stays.

The coordinator keeps its id and gets the task in a hidden `<swarm>` message; the transcript marks `swarm started on <task>`. The conversation gets a swarm seat (`Conversation::swarm`, name `coordinator`) and is added to the roster. A conversation with nothing sent yet loads the `SWARM` kit from its first request and gets the coordinator instructions in its system prompt. A conversation already under way is told to `LOAD` the `SWARM` kit; `LOAD` refuses `SWARM` when the conversation has no seat. Running `/swarm` again on an existing coordinator gives the same swarm another task.

The coordinator's job is to split the work into pieces that do not collide, add workers (and verifiers), post clear briefs, and report to the user as it goes. Technical work goes to members. The coordinator and members share one working folder; nothing is copied per member, so briefs must say which files each member owns.

## Coordinator and members

The coordinator is the user's conversation. The user talks to the coordinator, and the coordinator answers the user.

Members are subagents of the coordinator. Each has a conversation id `<coordinator>-agentN`, the title `@name`, the coordinator's folder, role, custom prompt and tool policy, and a model and effort: the adder's model and effort unless the add names others. Each member has a seat in the same swarm and the `SWARM` kit from its start. The member prompt replaces the ordinary subagent paragraph: members do not send a final reply to a parent; they talk on the board. Members have no `AGENT` tools, so they delegate only through `SWARM add`. A member's conversation is an ordinary saved conversation, so the user can open it and pause or message it.

A member may add helpers of its own. Helpers are members too, with the same rules. A member can switch the model of itself and of members it added, and kill members it added.

### Names and numbered groups

A member name is lowercase letters, digits, `-` and `_`, starts with a letter, is at most 32 characters long, and is not `all`, `coordinator`, `monitor` or `user`. A leading `@` is dropped. Names are unique for good: a killed member's name cannot be used again.

`SWARM add` takes a `name` and a `brief`, and optionally `n` or `tasks`:

- `n` from 1 to 16 adds that many members with the same brief, named `name-1` to `name-n` when `n` is more than 1.
- `tasks` is a list of up to 16 strings; each item adds a member named `name-1`, `name-2` and so on, with `Your part: <item>` appended to the shared brief.
- One `SWARM add` call adds at most 16 members.

The brief is everything the member gets. Its first message is a post on the board made as the adder, `@name <brief>`, so the brief is public and its post number is returned. A member starts on its brief at once. An empty brief or a bad, reserved or already-used name is refused.

### Model, effort and switching

`SWARM action=models` lists the available models by provider, as `AGENT new` lists them; local, Freebuff and plugin models are left out. `SWARM add` and `SWARM model` refuse a model on Antigravity's own harness (as well as Freebuff and plugin models, and a local model unless the caller is on it) with a message to pick another.

Omitting `model` on `add` uses the adder's model. Omitting `model` on `SWARM model` for another member puts that member on the caller's model; giving an effort alone changes only the effort. The coordinator may switch any member. A member may switch itself and the members it added; anyone else it is refused with `isn't yours to switch: ask @coordinator`. A killed member cannot be switched.

The coordinator's own model and effort change in its session box like any conversation's, or with `SWARM model` and no name. A switch takes effect from the next request. The conversation carries on, the running request finishes on the old model, and the model is not told of the switch. A member whose last turn failed, for example on a usage limit, takes that failed turn up again after the switch.

### Killing and removing

`SWARM kill` takes a member's name or a numbered group's base name, which matches `name-1`, `name-2` and so on. The coordinator may kill any member; a member may kill only members it added. The coordinator cannot be killed, and a member cannot kill itself; it posts its result and ends its turn instead.

A kill is permanent. The member stops at once, its background tasks are killed, anything sent to it is dropped, and the user cannot message it again (`This swarm member was removed: it takes no more messages.`). Its conversation stays for reading. Helpers it added carry on. Its name can never be reused. In the Swarm view's Members tab, the right-click action `Remove from the swarm` kills a member the same way.

### Title

Only the coordinator sets the title with `SWARM title`. The title is trimmed to one line of at most 80 characters; an empty title is refused. The coordinator's tab strip shows the title (or `Swarm` before one is set) and how many live members work (`<title>, <n> of <m> working`).

### Limits and costs

Each member is its own conversation on its own model and account. Oak's usage limits, account rotation and pauses apply to members as they do to any conversation, and a member that hits a limit ends its turn failed until a post names it, its model switches (which resumes the failed turn), or the user messages it.

Waiting on the board is free: `SWARM wait` parks the member and ends its turn, which costs no tokens. Every post that names a member wakes it and costs it a turn, and every member pays for every post it reads. Keep posts short and name only the member who must act. Other limits are: 16 members per add, 32 characters per name, 80 characters for the title, 100 posts returned by `SWARM read` after `since` (20 without `since`) and 50 missed posts returned by `SWARM wait`.

## The board

The board is one append-only list of posts shared by the whole swarm. Every post has a sequence number starting at 1, an author (a member's name without the `@`), its text and a timestamp. `SWARM post` appends to it; `SWARM read` and `SWARM wait` read it. There are no private messages. The board and roster are kept in the data folder under `swarms/<coordinator conversation id>/`: `board.jsonl` holds one post per line and `roster.json` holds the title, members and monitor state. Deleting the coordinator deletes this folder.

### Addressing and wake rules

A post reaches the members it addresses at once, as well as any member asleep for every post. A member it reaches wakes up and gets the post as `<agent-message from="@author" type="board post" seq="N">`.

A post addresses:

- `@name`: that member.
- `@group`: every member of a numbered group (`@fix` addresses `fix-1`, `fix-2` and so on).
- `@all`: every live member except the author.

Mentions count only where they open the post, a line, or a sentence: after a line break or after `.`, `!`, `?`, `:`, `;` and a space, with optional list markers before them. A run of `@names` right after an addressee belongs to it, so `@parser, @lexer and @fix take #4` addresses all three. An `@name` anywhere else is only a reference and wakes nobody: in the middle of a sentence, inside parentheses, inside `` `code` ``, in `"quotes"`, or inside a word, an email address or a path. `@all` wakes everyone.

A post naming nobody still goes on the board and wakes nobody; members read it when something else wakes them or with `SWARM read`. A killed member is never woken. A post never wakes its own author.

### Board rules

Posts are public to the whole swarm and every member pays for every post it reads. Keep posts short, avoid greetings and acknowledgements, and post claims, questions and results directly. `@name` is a doorbell for the member who must act next, not a CC: name only that member, use `@all` only for something everyone must act on, and answer someone who named you by naming them back.

Name `@coordinator` for three things only: a final `[done]` result, a blocker only the coordinator can resolve, or a result that no peer acts on next. Claims, progress, questions for a peer and handoffs name that peer or nobody. The coordinator reads unaddressed posts when it next wakes. Members should post a final result starting with `[done]` after the mention, such as `@coordinator [done] <summary>`, and then end the turn or call `SWARM wait` in the same reply. Do not loop checking the board; waiting is free.

The job is done when the coordinator's last post starts with `[done]` (ignoring leading whitespace, any case). That silences the stall monitor. In the coordinator's member list, a waiting member whose last post contains `[done]` shows as Done with a check.

## The SWARM tool

The `SWARM` kit gives the coordinator and members one tool family, named by action: `SWARM action=status` and so on. Members have it from their start; the coordinator gets it with the `SWARM` kit.

- **status**: the swarm title (or `untitled`), the board's head sequence number, how far posts for this member have reached, and each member's name, state, model and who added it. The caller is marked `(you)`.
- **models**: the models members can run on, by provider, as `AGENT new` lists them. Local, Freebuff and plugin models are left out.
- **add**: adds one member, `n` copies or one member per item of `tasks` (1 to 16 at a time), each on the brief posted as the adder. Takes optional `model`, `effort` and `worktree: true` (giving each new member its own linked Git worktree and branch). Returns who was added, their model and effort, and each brief's post number.
- **model**: switches a member's model and/or effort. `name` defaults to the caller. Same permission rules as above. A failed turn is taken up again after the switch.
- **kill**: kills a member or numbered group for good. Refuses the coordinator, the caller itself, and members the caller did not add. Returns the killed names and notes that their helpers, if any, carry on.
- **title**: sets the swarm title (coordinator only, at most 80 characters).
- **post**: appends `text` to the board as the caller. Returns the post number and who it went to, or says it names no member and wakes nobody. Empty text is refused.
- **read**: with `since`, returns up to 100 posts after that sequence number; without `since`, returns the latest 20. It marks the member as having seen up to the last post returned and says how many more follow, or that the board is at its head. `since=0` reads from the start.
- **wait**: sleeps on the board until a post arrives, and ends the member's turn once the reply's calls finish; waiting costs no tokens. `mentions_only` defaults to true and wakes the member only for posts naming it, its group or `@all`; `false` wakes it for any post. If the member has unread input or ready calls, or if there are posts after `since` that would wake it (up to 50), it does not sleep: it returns at once with those posts and marks them seen. Otherwise it parks the member and replies `Asleep on the board: ...`. A post that wakes it during the turn's remaining calls keeps the turn going; otherwise the turn ends parked. When its next turn starts, a member that slept for any post is asleep for mentions only again.

## Member lifecycle and states

A member is in one of these states:

- **working**: in a turn, or about to start one on input that arrived.
- **waiting**: asleep on the board. Ending a turn leaves a member waiting at no cost.
- **stopped**: paused or stopped by the user, or its last turn failed (the reason is shown), or its session is not running.
- **killed**: removed for good.

`SWARM status` and the Swarm view use the words `working`, `waiting`, `stopped` and `killed`; a stopped member's reason appears on hover and in the status text. A failed member starts again when a post names it, when `SWARM model` switches its model (that also resumes the failed turn), or when the user messages it. Pausing a member through its own conversation pauses it; pausing the coordinator's group takes its subagents along as for other conversations.

## The Swarm view

A coordinator's tab has a strip above its transcript with four tabs, `Chat`, `Board`, `Members` and `Graph`, followed by the swarm's title and how many members are working. `Chat` is the coordinator's transcript. The other tabs show:

- **Board**: every post, oldest first, kept scrolled to the newest. Each row shows its `#seq`, the author in a color (coordinator accent, monitor faint, other members by name), the time (hover for the full date) and the text with mentions colored. With no posts it says `Nothing on the board yet`.
- **Members**: a table with `Member`, `State`, `Model`, `Added by` and `Posts`. Each state has a colored dot. A click on a member opens its conversation; right-clicking a live member other than the coordinator offers `Remove from the swarm`, which kills it.
- **Graph**: the swarm drawn as Oak bots (`src/bot.rs`): each member is one of the 26 shapes picked by a hash of its name, colored by its board color, with the coordinator larger in the middle. A small force layout springs members around the coordinator and pulls members that talk together; a working bot glows and bobs, a waiting one dims, a stopped one has a red ring, and a killed one is faded grey with a small x. Arrows show who named whom, thicker with more posts and briefly lit in the author's color after the latest post; a new post sends a pulse along its edge. Hovering a bot shows its role, state, model, who added it, its posts and last post, and lights its edges. A click opens the member, a drag moves it (it springs back), dragging the background pans, scrolling zooms, and a double click resets the layout. It repaints at full rate only while something moves, at 30 fps while a member works, and otherwise once a second.

Under the coordinator's transcript is a list of its members (not killed members, and gone once the job is done and none works). Each row shows the member's Oak bot, its name, the first sentence of its brief, and its state: Working with a spinner (or a dot while the coordinator's own status runs), Waiting, Done with a check when its last post holds `[done]`, Paused, Stopped or Killed. Hovering shows what it is doing; clicking opens its conversation. A member's own session box has a swarm row with its name and the swarm, which opens the coordinator.

## Seats, persistence, forks and restarts

A conversation's place in a swarm is saved as its seat (`Conversation::swarm` in `src/store.rs`): the coordinator's conversation id, the member's name on the board, and whether it was killed. The coordinator's seat has the name `coordinator`.

The board and roster are loaded from `swarms/<coordinator id>/` on first use. The roster holds the title, the members (name, conversation id, who added it, killed state, how far it has seen the board, whether it is asleep for any post), the last stall post's sequence number and the briefs the Antigravity swarm marks. The coordinator conversation lists its members in its agents list. Deleting the coordinator deletes the swarm folder along with its agents.

Across restarts, the saved coordinator and member conversations come back with their seats, and the board and roster files come back as they were, so the title, members, posts and killed state survive. A turn in flight does not resume mid-turn, as with any conversation. Oak's stall monitor runs only while Oak runs and is checked after turns.

A fork is not in the swarm. `src/fork.rs` copies the durable context (transcript, summary, notes, marks, session memory and loaded kits) but gives the fork no seat, removes the `SWARM` kit from its prefix, and copies none of the running work; `A swarm stays with its coordinator: the fork isn't in it.` A fork of a coordinator or member is an ordinary conversation.

A side chat has no seat either. `src/side_chat.rs` takes a snapshot of the saved conversation and its prefix as sent, without a seat or running work, and never reports back. Its prefix may still name loaded kits, but `SWARM` calls fail because it has no seat (`You aren't in a swarm: SWARM works once the user starts one with /swarm.`). A side chat takes no part in the board.

## The stall monitor

Oak's own stall monitor costs no tokens and posts as `@monitor`. A few seconds (5 seconds) after any member's or the coordinator's turn ends, it checks the swarm. If the swarm has at least two live members, every non-killed member is neither working nor paused, the coordinator's last post does not start with `[done]`, and someone has posted since the monitor's last stall post, it posts:

`@coordinator [stall] Every member has gone quiet and the job isn't marked done.` followed by who is waiting, who is stopped and why, and the last post's number and author. It asks the coordinator to hand out the next step by name, switch the model of a failed member, or post `[done] <summary>` when the job is finished. That post wakes the coordinator as any post naming it does. The monitor posts again only after someone else posts; one monitor check runs at a time, so two turns ending together make one stall post.

## Where it lives

The board, roster and mention parsing are in `src/swarm.rs`. The `SWARM` tool, delivery, member state, killing and the stall monitor are in `src/agent/swarm.rs`; the coordinator and member prompts and kit are in `prompts/tools.md`. The tabs, member table and graph are in `src/swarm_view.rs`, with member rows under the transcript in `src/transcript.rs` and `src/pausing.rs`. Fork and side-chat rules are in `src/fork.rs` and `src/side_chat.rs`. See [orchestration.md](../development/orchestration.md) for the implementation overview, [conversations.md](conversations.md) for the rest of conversation behavior, and [agent-and-tools.md](agent-and-tools.md) for tools and subagents in general.
