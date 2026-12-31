//! `oak --notify` (the `oak-notify` agents have on their PATH): a
//! notification on the phones of this computer, by the command center and
//! the phones' push services, so it needs neither the phone's app open nor
//! Oak itself.
//!
//! It is sent with a key that notifies these phones and does nothing else.
//! The running Oak has the command center make it (`keep`) and leaves it in
//! `notify.json`, so nothing an agent runs handles the command center's token.

use crate::{api, store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

const USAGE: &str = "\
usage: oak-notify [options] MESSAGE      (- reads the message from stdin)
       oak --notify [options] MESSAGE

Shows a notification on the user's phone, where Oak's app has them turned on
(its Settings, Notifications). It arrives with the app and Oak closed too.

  -t, --title TEXT     its first line (default Oak)
  -o, --open WHERE     what a tap opens: an http(s) address, or a conversation's
                       id (default: the conversation it was sent from, if any)
      --tag NAME       takes the place of the last one with this name
      --expires SECS   not shown to a phone that is first reached after this
                       long (default and most: a day)
  -h, --help           show this help

Exits with 0 once a phone's push service took it, else 1 and why on stderr.
";

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Kept {
    url: String,
    computer: String,
    key: String,
}

fn file() -> PathBuf {
    store::dir().join("notify.json")
}

/// Has a key made for this computer, unless there is one. (A command center
/// from before there were any answers 404: tried again at the next connection.)
pub(super) fn keep(url: &str, token: &str, computer: &str) {
    if store::read_json::<Kept>(&file()).is_some_and(|k| !k.key.is_empty() && k.url == url && k.computer == computer) {
        return;
    }
    let sent = api::default_http().post(format!("{url}/remote/notify-key")).query(&[("computer", computer)]).bearer_auth(token).timeout(Duration::from_secs(15)).send();
    let Some(made) = sent.ok().filter(|r| r.status().is_success()).and_then(|r| r.json::<Value>().ok()) else { return };
    let Some(key) = made["key"].as_str() else { return };
    let kept = json!(Kept { url: url.into(), computer: computer.into(), key: key.into() });
    if let Err(e) = store::write_private(&file(), kept.to_string()) {
        eprintln!("oak: couldn't keep the key for notifications: {e}");
    }
}

/// `oak --notify`: its exit code.
pub(crate) fn main(args: &[String]) -> i32 {
    let ask = match read(args) {
        Ok(Some(ask)) => ask,
        Ok(None) => {
            print!("{USAGE}");
            return 0;
        }
        Err(e) => {
            eprintln!("oak-notify: {e}\n\n{USAGE}");
            return 2;
        }
    };
    match send(&ask) {
        Ok(n) => {
            println!("Sent to {n} phone{}.", if n == 1 { "" } else { "s" });
            0
        }
        Err(e) => {
            eprintln!("oak-notify: {e}");
            1
        }
    }
}

/// What the arguments ask to send; None for `--help`.
fn read(args: &[String]) -> Result<Option<Value>, String> {
    let (mut words, mut title, mut tag, mut ttl) = (vec![], String::new(), String::new(), None);
    let mut open = std::env::var(crate::tasks::CONVERSATION_VAR).unwrap_or_default();
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        let (name, given) = match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let mut value = || given.clone().or_else(|| rest.next().cloned()).ok_or_else(|| format!("{name} needs a value"));
        match name {
            "-h" | "--help" => return Ok(None),
            "-t" | "--title" => title = value()?,
            "-o" | "--open" => open = value()?,
            "--tag" => tag = value()?,
            "--expires" => ttl = Some(value()?.parse::<u64>().map_err(|_| "--expires takes a number of seconds")?),
            "--" => words.extend(rest.by_ref().cloned()),
            "-" => {
                let mut all = String::new();
                std::io::stdin().read_to_string(&mut all).map_err(|e| format!("couldn't read the message: {e}"))?;
                words.push(all);
            }
            _ if a.starts_with('-') && a.len() > 1 && !a.contains(' ') => return Err(format!("no option {a}")),
            _ => words.push(a.clone()),
        }
    }
    let body = words.join(" ");
    if body.trim().is_empty() {
        return Err("a notification needs a message".into());
    }
    let url = match open.as_str() {
        "" => String::new(),
        o if o.starts_with("http://") || o.starts_with("https://") => open,
        id if id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') => format!("#/c/{id}"),
        _ => return Err("--open takes an http(s) address or a conversation's id".into()),
    };
    let mut ask = json!({"title": title, "body": body, "url": url, "tag": tag});
    if let Some(s) = ttl {
        ask["ttl"] = json!(s);
    }
    Ok(Some(ask))
}

fn send(ask: &Value) -> Result<u64, String> {
    let k = store::read_json::<Kept>(&file())
        .filter(|k| !k.key.is_empty())
        .ok_or("no phone is set up for this computer yet: turn on Oak's Settings, Remote control, with a command center that has notifications.")?;
    let r = api::default_http().post(format!("{}/remote/notify", k.url)).bearer_auth(&k.key).json(ask).timeout(Duration::from_secs(45)).send().map_err(|_| "the command center can't be reached.")?;
    let status = r.status().as_u16();
    let v: Value = r.json().unwrap_or_default();
    match status {
        200 => Ok(v["sent"].as_u64().unwrap_or(0)),
        401 => {
            // (Oak has another made when it next connects.)
            let _ = std::fs::remove_file(file());
            Err("the command center doesn't take this computer's key any more. Oak gets a new one when it next connects (turn Remote control off and on).".into())
        }
        n => Err(v["error"].as_str().map_or_else(|| format!("the command center answered {n}."), String::from)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(args: &[&str]) -> Result<Option<Value>, String> {
        read(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn arguments() {
        let a = ask(&["-t", "Build", "--open=https://a.example/?x=1", "--expires", "60", "it", "passed"]).unwrap().unwrap();
        assert_eq!(a, json!({"title": "Build", "body": "it passed", "url": "https://a.example/?x=1", "tag": "", "ttl": 60}));
        assert_eq!(ask(&["-o", "1798601728854", "-5% today"]).unwrap().unwrap()["url"], "#/c/1798601728854");
        assert!(ask(&["--help"]).unwrap().is_none());
        for bad in [&["-t", "x"][..], &[" "], &["--what", "x"], &["-o", "javascript:x", "x"], &["--expires", "soon", "x"], &["x", "--tag"]] {
            assert!(ask(bad).is_err(), "{bad:?}");
        }
    }
}
