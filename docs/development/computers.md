# Other computers internals

Agents on [another computer](../guide/computers.md): `src/peers.rs` has the connection, `src/agent/peer.rs` both ends of a conversation, `src/peers_view.rs` the window's part. The relay between the computers is the command center's, outside this repository.

## Connection

`peers::apply` starts one thread, which holds a streamed GET to the command center while `settings.peers` is on and the command-center plugin shares a connection (`remote::center`). It sends the computer's name, system and key. The key is random, made once and kept in `peers.json`; the command center knows the computer by its hash, so the shared command center token alone can't pass for it. The stream brings every change of the list of computers (`Computer`, with `Link` for how they stand to this one) and calls from connected ones. The command center refuses calls between computers that haven't both agreed, and `take` checks again.

`peers::call` asks a connected computer something and waits, never on the window's thread. `Fail::Away` is worth trying again; `Fail::No` is the other Oak's refusal.

`About` is what a computer says of itself: its folder, model, effort, folders used lately and models. It is asked for when a computer comes on, and kept in `peers.json`, so the definition of `AGENT` doesn't change each time one goes off.

## A conversation on another computer

The running side is an ordinary session with `Conversation::from`. The starting side mirrors it: a conversation with `Conversation::peer`, whose worker is `Worker::run_peer` in place of the turn loop. Both have the same id towards each other, the mirror's (`key`).

**Out.** The mirror's worker sends what is done to the session, one thing at a time and in this order: starting it, stop or revert, pause, goal pause, commands, agent messages, user messages, answers. Each stays until the other end has it. Messages carry an id, kept there in `From::seen`, so one sent again after a lost answer is taken once. A user message handed over shows as queued until it is taken up there.

**In.** `follow` runs a thread for each connected computer that is on. It asks for what changed (`look`), giving for each mirror what it has, and the other end answers when something differs, or after 20 seconds:

- `messages` from the first that differs: each message has a hash that includes those before it, and the mirror names what it has by count and hash. Pictures are fetched by their hash into `images/` before the messages are taken in.
- `parts`: title, folder, model, goal, spending and so on (`Shown`), marks, and the smart-context state, each when its hash differs.
- `live`: the streaming reply, status, error, queue and questions, as the difference from the last sent.
- `out`: the agent's messages to its parent, numbered. They stay in `From::out` until the mirror says it has them.

`new` and `look` also say whether the starting computer auto-approves attachments (`auto_approve`). The running side keeps that for the conversation and its subagents (`approval::allow_from_peer`), in memory, until a look says otherwise (within 20 seconds of a change) or the conversation is let go.

Since both sides go by what the mirror has, either Oak can restart at any time.

A subagent on another computer is a mirror in its parent's `agents`, so the `AGENT` actions work it like any other. There, its `parent` is `peer:<computer>:<key>`, which no session has; its messages to `0` go to `From::out`.

Deleting a mirror deletes the agent there; if that computer is off, the agent is let go when `follow` next sees it. `only_linked` ends mirrors of computers that aren't connected any more and lets go of what they had started here.

`src/agent/peer_tests.rs` runs both ends in one Oak.

## Sessions on the command center

An Oak that asks for the computers with `sessions=1` is also given computer `command-center` (`peers::CENTER`), which the command center answers for itself with the calls above. Agents aren't offered it (`for_agents`, `find`). `src/center_move.rs` moves a conversation there and back:

- There: pause, `import` (settings, goal, reminders, ticked paths), `import_messages`, `import_view` (what the model sees, in Claude's form), the ticked files as a tar.gz in parts (`PUT /sessions/KEY/pack?at=`), `import_go`. Only then does the conversation here become a mirror (`Session::step_aside`). Each part can be sent again.
- Back: `export` until it is ready, the last messages by the usual `look`, `GET /sessions/KEY/work` (what changed since), then `delete`.

`center_move::tests::there_and_back` runs against the real command center code, started by the private repository's `TestSessionWithApp` (`OAK_APP_TEST` is this repository's test program).
