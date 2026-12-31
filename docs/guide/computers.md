# Other computers

Two computers with Oak open on the same command center can be connected, so that each starts agents on the other. An agent on another computer runs in that computer's Oak: with its files, programs, accounts, models, system prompt and allowed tools. What you see of it is the whole conversation, as it happens.

It needs a connected command center (a plugin adds one) on both computers.

## Connecting

**Home → Computers** lists the other computers with Oak open on the command center, and the ones you are connected to.

1. Click **Connect** beside a computer. It shows "Waiting for its answer"; **Cancel** takes the request back.
2. The other computer says who asks, and shows **Accept** and **Decline** on its Home.
3. Once accepted, both show "Connected".

Accepting lets the other computer's user and agents use files and run commands on yours, and you on theirs, and use your desktop, windows and browser tabs without asking you if they have **Auto-approve attachments** on: accept only computers you trust. The connection is kept when either Oak closes. To end it, right-click the computer and choose **Disconnect**, on either side. Agents started from the other computer pause and stay where they ran, as conversations like the others there.

**Settings → Other computers** (on by default) turns all of this off: the computer is then neither listed on others nor reachable from them.

## Agents on another computer

- **New tab:** the picker left of the kind of conversation says where it runs: **Local**, a connected computer, the command center or **Cloud**. Computers start an **Agent**; the other kinds are local only. **New agent** on Home opens a tab set to that computer. Pick the folder there, and one of its models. Without a folder, Oak there gives it one.
- **The conversation** works as any other: messages with files, the queue, pause, stop, revert, model, effort, goals and answers to its questions. Lists show the computer after its folder. It can't be forked, have a side chat or run a swarm from here; its fallbacks, prompt and tools are set on the computer it runs on, and commands that need approval are approved there. Requests for a window, the desktop or a browser tab are approved without asking when **Auto-approve attachments** is on in Settings on either computer; otherwise the card shows there.
- **There**, it is listed as well, with "for" and the name of the computer that started it, and can be worked from either.
- **Subagents:** an agent can start its subagents on a connected computer (`computer` in `AGENT action=new`), message them, wait for them and get their final replies like those here. Tell it which computer to use, or let it pick.

If the other computer goes off or offline, the conversation keeps what it has and says so. Messages you send wait, and go when it is back. An agent that is working there carries on when your Oak closes; deleting the conversation here deletes it there.

## The command center

A command center that runs agents itself is listed among the computers, with nothing to connect. An agent there works on a cloud computer of its own and carries on while all of yours are off; its conversation is shown here like any other computer's.

- **New tab:** pick **Command center** as where it runs.
- **Moving a conversation there:** right-click it and pick **Move to command center**. Tick the files it takes along: nothing is ticked at first, a ticked folder goes with everything in it, and the agent has no other files there. They keep their paths. The messages, goal and reminders always go. The conversation stops here first, so its running commands end; if the move fails or you cancel it, it stays here as it was.
- **Moving it back:** right-click it and pick **Move to this computer**. The files it changed return to their places. A file you changed here meanwhile stays, with the agent's version beside it, ending in `.from-command-center`.

There it has the file and command tools, web search, questions, goals and reminders, but no subagents, browser or desktop. Its cloud computer sleeps after about 45 minutes without a command, which ends what runs on it. Changed files are saved every few minutes and as a turn ends, except in folders that are made again (`node_modules`, `target`, `.venv`, `__pycache__`, `.cache`) and files over 500 MB.
