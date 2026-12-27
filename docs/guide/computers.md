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

- **New tab:** the kinds of conversation have **Agent on** *computer* beside Agent, Chat and Oak, for each connected one. **New agent** on Home opens a tab set to it. Pick the folder there, and one of its models. Without a folder, Oak there gives it one.
- **The conversation** works as any other: messages with files, the queue, pause, stop, revert, model, effort, goals and answers to its questions. Lists show the computer after its folder. It can't be forked, have a side chat or run a swarm from here; its fallbacks, prompt and tools are set on the computer it runs on, and commands that need approval are approved there. Requests for a window, the desktop or a browser tab are approved without asking when **Auto-approve attachments** is on in Settings on either computer; otherwise the card shows there.
- **There**, it is listed as well, with "for" and the name of the computer that started it, and can be worked from either.
- **Subagents:** an agent can start its subagents on a connected computer (`computer` in `AGENT action=new`), message them, wait for them and get their final replies like those here. Tell it which computer to use, or let it pick.

If the other computer goes off or offline, the conversation keeps what it has and says so. Messages you send wait, and go when it is back. An agent that is working there carries on when your Oak closes; deleting the conversation here deletes it there.
