# Remote control internals

`src/remote.rs` serves [Oak on a phone](../guide/phone.md). The page itself and the relay between it and Oak are the command center's, outside this repository; this describes Oak's end.

## Connection

`remote::apply` takes `settings.remote` and `settings.remote_id` (this computer's id, 32 hex digits, made the first time). It starts two threads once: `connect` holds a streamed GET to the command center, which sends one JSON call per line, and `watch` notices changes and posts them back. The command center's address and token come from the value `"command-center"` its plugin shares. The connection is tried again after 1 second, doubling to 15, and counted dead after 40 seconds without a line. Oak shares `"remote-control"` (`{"computer", "on"}`) for plugins that keep something in step with the phone.

## Calls

A call is `{client, m, p}`: which open page asks, the method, its parameters. `chat.*` calls run off the window's thread against the `Session`; the others (`hello`, `new`, `models`, `settings`, `set`, `rename`, `pin`, …) are run by `App::run_remote` on it, within 25 seconds. `settings` offers what the Oak agent's `oak_set` can change, less what only matters at the screen. Files sent from a phone are kept in `phone-files/`.

**Directly.** On the computer's network a page talks to Oak over a WebRTC data channel (`src/remote/direct.rs`, with `str0m`), the one thing a page from the web may open to a computer beside it. The call `direct` brings the page's offer through the command center and returns the answer, so only a phone with a token gets one and each end knows the other's key. Oak offers its own IPv4 addresses and no server is asked for others, so it opens on a shared network (or VPN) only. It looks up the `.local` names the page offers and sends first, which is what lets Windows' firewall pass the answers. The channel carries calls (`{k, m, p}` → `{k, ok|error}`), a ping a second, and what `tell_phone` sends (the open conversation); the list of conversations still goes to all phones by the command center. A message goes in pieces of 16,000 bytes, each behind a byte that says whether more follow; calls over 1 MB go by the command center. A page that hears nothing for 3 seconds says so (`direct` with `off`), asks again there what wasn't answered, and reads its conversation anew; calls sent directly have a key (`_k`), by which one that comes twice is done once (`answered`). Oak lets go after 6 seconds, or when the phone's stream ends.

`chat.send` with `later` is for the next turn (`Session::send_later`); `hello` has `direct` and `later` for pages that would use them.

Dictation is `dictate.start` (on the window's thread, for the settings), then `dictate.hear` with each piece of sound, answered with the words so far, and `dictate.drop` (`src/dictation/phone.rs`). The sound is 16 kHz mu-law, a byte a sample. A piece names its place (`at`), so one sent again after a lost answer is taken once. The `last` one waits up to 20 seconds for the end and is asked again until then. A phone silent for 30 seconds ends it. `hello` says who writes it down until the phone picks (`dictation`); a page that isn't told uses the phone's own model.

## Notifications

`oak --notify` (`src/remote/notify.rs`, and `oak-notify` in `bin/`) posts `{title, body, url, tag, ttl}` to the command center's `/remote/notify`, which passes it by Web Push to the phones that signed up (`push.js` and `sw.js` of the page). It runs without the window and needs no running Oak. Its key notifies this computer's phones and reaches nothing else: `notify::keep` has the command center make one after the stream opens (`/remote/notify-key`) when `notify.json` has none for this command center and `remote_id`, so agents' commands never need the command center's token. The command center keeps the key's hash; making another replaces it, and a refused one is deleted so that the next connection makes another. `EXECUTE` sets `OAK_CONVERSATION` to the conversation's id, which is what a tap opens unless `--open` says otherwise (`#/c/ID` in the page).

## What a page is shown

The rows are Oak's own: `src/transcript/phone.rs` turns `transcript::items_at` into JSON, so steps, their wording and their order match the window. A row's key is `(message, n)`; the reply being streamed uses message `LIVE` (2^40), so it sorts last. A row carries only what its closed form shows; `chat.step` and `chat.image` fetch the rest when it is opened, with pictures shrunk to 1600 pixels.

`chat.file` reads a file for the page's viewer (`phone::file`): `path` as the reply wrote it, resolved by `markdown::link_target` like the window's links, against the conversation's folder or that of the file it was found in (`by`). A phone's token may read any file, as it may run any command, but an HTML file opened there is not trusted with that: its scripts run and can reach the network. So the page shows it in a frame with an origin of its own (`view.html`, by its `sandbox` policy), and what the app puts into it (`part`) is only stylesheets, scripts, pictures, fonts and media, from that file's folder or the conversation's, with links followed.

`watch` looks at each open conversation every 70 ms and sends rows that changed, those gone, and text added to a row as an addition rather than the whole row. The list is looked at about once a second and sent as changed rows. The theme's colors go with it (`look`), so the page follows the theme.

## Phone conversations

`Conversation.phone` marks one. `App::chat_rows` leaves them out while `settings.remote_apart` is on, and `home::PHONE_TAB` is the Conversations page showing only those.
