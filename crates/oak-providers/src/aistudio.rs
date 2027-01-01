//! Google AI Studio: hears audio for READ, through the user's own Gemini
//! API key. It serves no conversations (`providers::Kind::on` is false for
//! it), so no picker lists it.
//!
//! Every request is meant to be free: only models with a free tier are
//! asked, and a key whose Google project has no billing is refused over its
//! limits, never charged. (Oak can't see whether a project has billing, so
//! it takes no key it wasn't given for this: GEMINI_API_KEY is left alone.)
//! On the free tier Google may use what it is sent to improve its products.
//!
//! Words come from `gemini-transcribe-1` on the Interactions API, which
//! took 20 two-minute clips in 19 seconds; its free limits are 30 requests
//! a minute and 300 a day. On a song it missed 1.4% of the words with times
//! and speakers asked for, where 3.8 Flash misses 3 to 7%. It hears words
//! only. What else there is to hear is Antigravity's to say
//! (`antigravity::side::describe_sounds`), as the free tier's general models
//! share 6 requests a minute and are often overloaded; they do it when no
//! Antigravity account can.
//!
//! The keys are kept in aistudio.json in Oak's folder, or by the command
//! center for every Oak (`provider::Keys`).

use crate::{api, provider};
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;

const BASE: &str = "https://generativelanguage.googleapis.com/v1beta";
const TRANSCRIBE_MODEL: &str = "gemini-transcribe-1";
/// Asked for the sounds, each when the one before refuses.
const SOUND_MODELS: [&str; 2] = ["gemini-3.6-flash", "gemini-3.5-flash-lite"];

#[derive(Clone, Default)]
pub struct Stats {
    /// The last check of the key failed (not a refusal: the network).
    error: Option<String>,
}

pub static KEYS: LazyLock<provider::Keys<Stats>> = LazyLock::new(|| {
    provider::Keys::new(provider::KeyCfg { name: "AI Studio", kind: api::Provider::AiStudio, file: "aistudio.json", env: "OAK_AISTUDIO_KEY", vault: "aistudio" })
});

/// An AI Studio key is set.
pub fn on() -> bool {
    KEYS.on()
}

/// Checks `key` with the API (its model list, which costs nothing), then
/// saves it (on the vault when one is connected) beside the others.
pub fn set_key(key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("Paste an AI Studio key.".into());
    }
    if key.chars().any(char::is_whitespace) {
        return Err("A key has no spaces in it.".into());
    }
    check(key).map_err(|(_, e)| format!("AI Studio refused the key: {e}"))?;
    KEYS.take_remote(key)?;
    KEYS.edit(&provider::key_id(key), |k| k.extras.error = None);
    Ok(())
}

/// Whether the API takes `key`: Err says why not, and whether it is the key
/// itself that was refused.
fn check(key: &str) -> Result<(), (bool, String)> {
    let resp = api::http()
        .get(format!("{BASE}/models?pageSize=1"))
        .header("x-goog-api-key", key)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(|e| (false, api::network_error(e)))?;
    read(resp).map(drop).map_err(|(status, e)| (bad_key(status, &e), e))
}

/// Checks each key again, for the account boxes (in the background).
pub fn refresh() {
    for k in KEYS.list() {
        match check(&k.key) {
            Ok(()) => {
                KEYS.accepted(&k.id);
                KEYS.edit(&k.id, |k| k.extras.error = None);
            }
            Err((true, e)) => drop(KEYS.reject(&k.id, &e)),
            Err((false, e)) => KEYS.edit(&k.id, |k| k.extras.error = Some(e)),
        }
    }
}

/// A key as the UI shows it.
#[derive(Clone, Debug, Default)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub error: Option<String>,
    /// The vault's.
    pub remote: bool,
    /// The API refused the key itself: requests skip it.
    pub rejected: bool,
}

/// Each key, in order.
pub fn accounts() -> Vec<Account> {
    KEYS.list()
        .iter()
        .map(|k| Account {
            id: k.id.clone(),
            label: provider::short_key(&k.key),
            error: k.rejected.as_ref().map(|why| format!("AI Studio rejected this key ({why}): remove it")).or_else(|| k.extras.error.clone()),
            remote: k.remote,
            rejected: k.rejected.is_some(),
        })
        .collect()
}

/// A response's JSON, or its status and what Google said.
fn read(resp: reqwest::blocking::Response) -> Result<Value, (u16, String)> {
    let status = resp.status();
    let text = resp.text().unwrap_or_default();
    let mut v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    // (Some errors come in a list.)
    if let Some(first) = v.as_array_mut().filter(|l| !l.is_empty()).map(|l| l.swap_remove(0)) {
        v = first;
    }
    if status.is_success() {
        return Ok(v);
    }
    Err((status.as_u16(), format!("HTTP {}: {}", status.as_u16(), provider::error_msg(&v, &text, None))))
}

/// Google answers a mistyped key with a 400.
fn bad_key(status: u16, why: &str) -> bool {
    matches!(status, 401 | 403) || (status == 400 && why.to_ascii_lowercase().contains("api key"))
}

/// Posts `body` to `path`, on the next key when one is refused.
fn post(path: &str, body: &Value) -> Result<Value, (u16, String)> {
    loop {
        let key = KEYS.pick("oak-audio-read", |_| 1.0).map_err(|e| (0, e))?;
        let sent = api::http().post(format!("{BASE}/{path}")).header("x-goog-api-key", &key.key).timeout(Duration::from_secs(90)).json(body).send();
        let (status, why) = match sent.map_err(|e| (0, api::network_error(e))).and_then(read) {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let another = if bad_key(status, &why) {
            KEYS.reject(&key.id, &why)
        } else {
            // Limits differ by model, so a key is only passed over, not put
            // aside, for one on the general models.
            let day = why.contains("PerDay") || why.contains("per day");
            status == 429 && path == "interactions" && KEYS.limited(&key.id, api::now_ms() + if day { 3_600_000 } else { 30_000 })
        };
        if !another {
            return Err((status, why));
        }
    }
}

// ----------------------------------------------------------------- words

/// A word as it was heard: when it starts (seconds into the clip) and who
/// says it.
#[derive(Clone, Debug, PartialEq)]
struct Word {
    text: String,
    at: f64,
    speaker: String,
    /// What the transcript has between the word before and this one.
    gap: String,
}

/// The words spoken or sung in a clip, a line per sentence or so, each with
/// its `[MM:SS]` in the file (the clip starts `offset` seconds into it).
/// Only those that start `within` these seconds of the file, when given.
/// Empty: there are none.
pub fn transcribe(mime: &str, bytes: &[u8], offset: f64, within: Option<(f64, f64)>) -> Result<String, String> {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mime = if mime == "audio/mp4" { "audio/m4a" } else { mime };
    let ask = |speakers: bool| {
        let mut mode = json!({"type": "verbatim", "timestamp_granularities": ["word"]});
        if speakers {
            mode["diarization_mode"] = json!("speaker");
        }
        post(
            "interactions",
            &json!({
                "model": TRANSCRIBE_MODEL,
                "input": [{"type": "audio", "data": data, "mime_type": mime}],
                "generation_config": {"transcription_config": {"mode": mode}},
                "store": false,
            }),
        )
    };
    // It tells speakers apart in up to 15 minutes only, and refuses more.
    let v = match ask(true) {
        Err((400, _)) => ask(false),
        r => r,
    }
    .map_err(|(_, e)| e)?;
    if v["status"].as_str().is_some_and(|s| s != "completed") {
        return Err(format!("the transcription ended as {}", v["status"]));
    }
    let mut words = words(&v);
    if let Some(range) = within {
        keep_within(&mut words, offset, range);
    }
    Ok(lines(&words, offset))
}

fn words(v: &Value) -> Vec<Word> {
    let mut out = vec![];
    for c in v["steps"].as_array().into_iter().flatten().flat_map(|s| s["content"].as_array().into_iter().flatten()) {
        let text = c["text"].as_str().unwrap_or("");
        let mut from = 0;
        for a in c["annotations"].as_array().into_iter().flatten().filter(|a| a["type"] == "word_info") {
            let Some(word) = a["text"].as_str().filter(|w| !w.is_empty()) else { continue };
            // Found in the transcript, for the space before it (some
            // languages have none).
            let gap = match text[from..].find(word) {
                Some(i) => {
                    let gap = text[from..from + i].to_string();
                    from += i + word.len();
                    gap
                }
                None => " ".into(),
            };
            let at = a["start_offset"].as_str().and_then(|s| s.trim_end_matches('s').parse().ok()).unwrap_or_else(|| out.last().map_or(0.0, |w: &Word| w.at));
            out.push(Word { text: word.into(), at, speaker: a["speaker"].as_str().unwrap_or("").into(), gap });
        }
        // No times came with it: still the words.
        if from == 0 && !text.trim().is_empty() {
            out.push(Word { text: text.trim().into(), at: 0.0, speaker: String::new(), gap: " ".into() });
        }
    }
    out
}

/// Drops the words that start outside `from..to` (seconds of the file), if
/// the words have times at all.
fn keep_within(words: &mut Vec<Word>, offset: f64, (from, to): (f64, f64)) {
    if words.iter().any(|w| w.at > 0.0) {
        words.retain(|w| (from..to).contains(&(w.at + offset)));
    }
}

/// A line ends with a sentence once it has lasted this long (seconds)...
const LINE: f64 = 3.0;
/// ...and anywhere after this long, or before a pause of `PAUSE`.
const LONG_LINE: f64 = 15.0;
const PAUSE: f64 = 4.0;

fn lines(words: &[Word], offset: f64) -> String {
    let mut speakers: Vec<&str> = vec![];
    for w in words {
        if !speakers.contains(&w.speaker.as_str()) {
            speakers.push(&w.speaker);
        }
    }
    let mut out = String::new();
    let mut start = 0.0;
    for (i, w) in words.iter().enumerate() {
        let new = i.checked_sub(1).map(|p| &words[p]).is_none_or(|p| {
            // (Not at the initials of "A. W. S.".)
            let ended = p.text.ends_with(['.', '!', '?', '…', '。', '！', '？']) && !(p.text.ends_with('.') && p.text.chars().count() == 2);
            p.speaker != w.speaker || w.at - p.at >= PAUSE || w.at - start >= LONG_LINE || (ended && w.at - start >= LINE)
        });
        if !new {
            out.push_str(&w.gap);
            out.push_str(&w.text);
            continue;
        }
        start = w.at;
        if !out.is_empty() {
            out.push('\n');
        }
        let s = (w.at + offset.max(0.0)) as u64;
        out.push_str(&if s >= 3600 { format!("[{}:{:02}:{:02}] ", s / 3600, s % 3600 / 60, s % 60) } else { format!("[{:02}:{:02}] ", s / 60, s % 60) });
        if speakers.len() > 1
            && let Some(n) = speakers.iter().position(|s| *s == w.speaker)
        {
            out.push_str(&format!("Speaker {}: ", n + 1));
        }
        out.push_str(&w.text);
    }
    out
}

// ---------------------------------------------------------------- sounds

/// What `prompt` asks of a clip, from a general model on the free tier.
pub(crate) fn ask(mime: &str, b64: &str, prompt: &str) -> Result<String, String> {
    let body = json!({"contents": [{"role": "user", "parts": [{"inlineData": {"mimeType": mime, "data": b64}}, {"text": prompt}]}]});
    let mut last = String::new();
    for model in SOUND_MODELS {
        match post(&format!("models/{model}:generateContent"), &body) {
            Ok(v) => {
                let text: String =
                    v["candidates"][0]["content"]["parts"].as_array().into_iter().flatten().filter(|p| p["thought"] != true).filter_map(|p| p["text"].as_str()).collect();
                if !text.trim().is_empty() {
                    return Ok(text.trim().to_string());
                }
                last = "AI Studio returned no description.".into();
            }
            Err((_, e)) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(text: &str, words: &[(&str, &str, &str)]) -> Value {
        let notes: Vec<Value> = words.iter().map(|(w, at, who)| json!({"type": "word_info", "text": w, "start_offset": at, "speaker": who})).collect();
        json!({"status": "completed", "steps": [{"content": [{"text": text, "annotations": notes}]}]})
    }

    #[test]
    fn words_become_timed_lines() {
        let v = heard(
            "Hi there. I am new. Who are you? Me.",
            &[("Hi", "1.8s", "spk:0"), ("there.", "2s", "spk:0"), ("I", "5.2s", "spk:0"), ("am", "5.4s", "spk:0"), ("new.", "5.9s", "spk:0"), ("Who", "6.5s", "spk:1"), ("are", "7s", "spk:1"), ("you?", "7.2s", "spk:1"), ("Me.", "20s", "spk:0")],
        );
        assert_eq!(lines(&words(&v), 60.0), "[01:01] Speaker 1: Hi there.\n[01:05] Speaker 1: I am new.\n[01:06] Speaker 2: Who are you?\n[01:20] Speaker 1: Me.");
        let v = heard("It is A. W. S.", &[("It", "0s", ""), ("is", "4s", ""), ("A.", "4.5s", ""), ("W.", "8s", ""), ("S.", "9s", "")]);
        assert_eq!(lines(&words(&v), 0.0), "[00:00] It\n[00:04] is A. W. S.");
        // One speaker isn't named, and a language without spaces gets none.
        let v = heard("今日は。", &[("今日", "0.5s", "spk:0"), ("は。", "1s", "spk:0")]);
        assert_eq!(lines(&words(&v), 0.0), "[00:00] 今日は。");
        assert_eq!(lines(&words(&heard("Just text.", &[])), 0.0), "[00:00] Just text.");
        assert_eq!(lines(&words(&heard("", &[])), 0.0), "");
    }

    #[test]
    fn words_around_the_part_asked_for_are_dropped() {
        let mut w = words(&heard("a b c", &[("a", "1s", ""), ("b", "5s", ""), ("c", "9s", "")]));
        keep_within(&mut w, 55.0, (60.0, 64.0));
        assert_eq!(lines(&w, 55.0), "[01:00] b");
        let mut w = words(&heard("No times.", &[]));
        keep_within(&mut w, 55.0, (60.0, 64.0));
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn a_mistyped_key_is_told_from_a_bad_request() {
        assert!(bad_key(400, "HTTP 400: API key not valid. Please pass a valid API key."));
        assert!(!bad_key(400, "HTTP 400: Precondition check failed."));
        assert!(bad_key(403, "HTTP 403: denied"));
    }
}
