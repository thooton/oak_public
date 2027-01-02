# Oak on a phone

Remote control puts this computer's Oak on a phone: a web page that looks like Oak's own look, through which you read and answer every conversation and start new ones. Nothing runs on the phone or in the cloud. The conversations, their files and commands stay on the computer, and the page shows what Oak does there as it happens.

It needs a connected command center (a plugin adds one), which hosts the page and passes messages between the phone and Oak.

## Setting it up

1. Turn on **Settings → Remote control**. Under it is whether Oak is connected.
2. Click **New token** beside **Phones**. The token is shown once, with the address to open.
3. Open the address in Safari, enter the token, and use Share → **Add to Home Screen**. The app then opens without Safari's bars.

A token opens this computer only, for as long as it is kept: **Remove** beside it in **Phones** signs that phone out. It allows what sitting at the computer allows, including running commands, so give each phone its own and remove those no longer used.

Turning Remote control off, or closing Oak, makes the page show "Oak is closed"; the tokens stay.

## What it does

- **Home, Conversations, folders and pins** are Oak's own, kept current while the page is open.
- **A conversation** shows the same steps as on the computer, streamed as they arrive. A step opens on its output or its diff. You can send messages with photos and files, queue them while it works, pause, stop, revert, change the model and effort, answer questions and approve requests.
- **Files** a reply links to, and those `DISPLAY` shows, open over the conversation: HTML pages with their scripts running, Markdown, text and code, pictures, video and audio. Others, and any of these, can be saved to the phone. Up to 25 MB. An HTML page brings the stylesheets, scripts, pictures and fonts it names from its own folder or the conversation's; files its scripts load by themselves (`fetch`, module imports) are not found. It runs apart from the app, without access to it or to your token.
- **The browser**: an agent can use its [browser](browser-and-window.md#the-browser-pane) in a conversation worked in from the phone, whether or not that has a tab on the computer. It runs on the computer; the phone shows the agent's steps and screenshots, not the live page. Without a tab it stays open while the agent works, while the phone has the conversation open, and for 30 minutes after.
- **Dictation**: the microphone in the message box writes down what you say, looking as in Oak: the words show in grey in their place in the text as you speak, over the dot scope and the time. The square stops and keeps them, the arrow stops and sends, the cross drops them. The phone's microphone hears it and the computer has it written, in the language and with the choices of [Oak's own dictation](conversations.md#dictation). Settings → **Dictation** picks by whom: **Claude** (what you say goes on to Anthropic, on your Claude login), **Hex** (it stays on your computer) or **This phone** (a small English model of about 100 MB on the phone, which works with Oak closed and makes more mistakes). Until you pick, it is what Oak's own microphone is set to, else Claude when Oak has a Claude login, else Hex. It sends about 21 KB a second, and ends when the app is left, keeping the words so far.
- **For the next turn**: while Oak works, hold the send button (or press Ctrl+Enter on a keyboard) to have a message wait until it ends its turn, as [Ctrl+Enter does in Oak](conversations.md).
- **On the same network** as the computer, the phone talks to Oak directly, without the command center in between, and goes back to it by itself when you leave. Settings → **Connection** says which it is. It needs nothing set up; a network that keeps its devices apart (many guest networks) or a firewall that blocks Oak leaves it at the command center, which is still what lets the phone in and introduces the two.
- **New conversation** has the folder, model and effort. **Phone only** (on at first) makes it a phone conversation.
- **Settings** has the choices of Oak's that make sense away from it, and the phone's own.

## Notifications

Agents and scripts on the computer can notify you on the phone, also while the app and Oak are closed. Turn them on in the app under Settings → **Notifications**; on an iPhone the app has to be on the Home Screen (iOS 16.4 or newer), and the phone asks once whether to allow them. A tap opens the conversation it came from, or the address it was sent with. **Off** there, signing out or removing the phone's token ends them.

Ask an agent to tell you on your phone when something happens, or send one yourself: in a conversation's commands `oak-notify "The build is done"`, anywhere else `oak --notify "The build is done"`. `oak-notify --help` lists its options: a title (`-t`), what a tap opens (`-o`), a name by which a later one takes its place (`--tag`) and how long it is worth showing (`--expires`). It goes to every phone of this computer that has them on. Remote control has to have been on once with a command center connected, for Oak to get the key it sends with.

## Phone conversations

A phone conversation runs on the computer like any other. With **Phone conversations** on **Listed apart** (the default) it is in none of Oak's lists on the computer; **Show them** beside that opens the Conversations page with only those. **With the others** lists them everywhere. Their right-click menu, and the menu on the phone, move a conversation either way.

## Music

With the Music plugin, the page has its Music: laid out for a phone, in the plugin's look, with the same library, which both sides may change. It plays on the phone itself and works with Oak closed. Played songs are kept on the phone up to a limit set in the page's Settings; **Download** keeps a song until it is removed, to play with no connection. Audio files imported on the computer are only available there; those songs are left out of the phone's library and playlists.
