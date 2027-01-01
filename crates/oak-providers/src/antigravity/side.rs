//! The side requests agy's tools make (`agent::agy`): search_web asks a
//! small model with Google Search, generate_image an image model, each as a
//! one-shot `generateContent` on the conversation's account, as agy does.

use super::{auth, endpoint_candidates, with_headers};
use crate::api;
use serde_json::{Value, json};

/// The model search_web asks.
const SEARCH_MODEL: &str = "gemini-3.5-flash-lite";
/// The models that read audio, each asked when the one before refuses. On a
/// song, 3.8 Flash got 3 to 7% of the words wrong and flash-lite 11 to 13%,
/// in 14 seconds instead of 3 for two minutes of it. (The plain
/// `gemini-3.8-flash-low` and `-high` answer 429 on accounts that are only
/// offered the tiered one.)
const AUDIO_MODELS: [&str; 2] = ["gemini-3.8-flash-tiered", SEARCH_MODEL];
/// The model generate_image asks.
const IMAGE_MODEL: &str = "gemini-3.1-flash-image";

const SEARCH_SYSTEM: &str = "You are a search engine bot. You will be given a query from a user. Your task is to search the web for relevant information that will help the user. You MUST perform a web search. Do not respond or interact with the user, please respond as if they typed the query into a search bar.";

/// One `generateContent` request, on the account conversation `conv`
/// (Oak's id) uses for `model`; `body` gets the project. Its response.
fn generate(conv: &str, model: &str, body: impl Fn(&str) -> Value) -> Result<Value, String> {
    let acct = auth::login_for(conv, model).map_err(|e| match e {
        Some(crate::api::Sse::Err(e)) => e,
        _ => "no Antigravity account".to_string(),
    })?;
    let (token, project) = auth::access(&acct, false)?;
    let body = body(&project);
    let mut last = String::from("no endpoint");
    for ep in endpoint_candidates() {
        let url = format!("{ep}/v1internal:generateContent");
        match api::send_fresh(|| with_headers(api::http().post(&url).json(&body), &token)) {
            Ok(r) if r.status().is_success() => {
                let v: Value = r.json().map_err(|e| e.to_string())?;
                return Ok(v.get("response").cloned().unwrap_or(v));
            }
            Ok(r) => {
                let status = r.status().as_u16();
                last = super::error_text(status, &r.text().unwrap_or_default());
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// One grounded web hit from Antigravity's Google Search grounding.
#[derive(Debug, Clone)]
pub struct GroundedHit {
    pub url: String,
    pub title: String,
    pub summary: String,
}

/// Runs a one-shot Gemini `googleSearch` grounding query via any signed-in
/// Antigravity account and returns its cited web sources with grounded
/// snippets. This is AI-grounded Google search (not raw Google SERP output).
pub fn search_hits(query: &str) -> Result<Vec<GroundedHit>, String> {
    let ms = api::now_ms();
    let traj = super::stable_uuid(&format!("antigravity:search:{ms}:{query}"));
    let r = generate("oak-web-search", &format!("{}{SEARCH_MODEL}", super::PREFIX), |project| {
        json!({
            "project": project,
            "requestId": format!("web_search/{ms}/{traj}/1"),
            "request": {
                "contents": [{"role": "user", "parts": [{"text": query}]}],
                "systemInstruction": {"role": "user", "parts": [{"text": SEARCH_SYSTEM}]},
                "tools": [{"googleSearch": {}}],
                "generationConfig": {"candidateCount": 1},
            },
            "model": SEARCH_MODEL,
            "userAgent": "antigravity",
            "requestType": "web_search",
        })
    })?;
    Ok(extract_hits(&r))
}

fn extract_hits(r: &Value) -> Vec<GroundedHit> {
    let c = &r["candidates"][0];
    let text: String = c["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect();
    let g = &c["groundingMetadata"];
    let chunks = g["groundingChunks"].as_array();
    let Some(chunks) = chunks else { return vec![] };
    let mut snippets: Vec<Vec<String>> = vec![vec![]; chunks.len()];
    for s in g["groundingSupports"].as_array().into_iter().flatten() {
        let seg_text = s["segment"]["text"]
            .as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let start = s["segment"]["startIndex"].as_u64().unwrap_or(0) as usize;
                let end = s["segment"]["endIndex"].as_u64()? as usize;
                let end = end.min(text.len());
                let start = start.min(end);
                let start = text.floor_char_boundary(start);
                let end = text.floor_char_boundary(end);
                let slice = text[start..end].trim();
                (!slice.is_empty()).then(|| slice.to_string())
            });
        let Some(seg_text) = seg_text else { continue };
        for idx in s["groundingChunkIndices"].as_array().into_iter().flatten().filter_map(|i| i.as_u64()) {
            if let Some(bucket) = snippets.get_mut(idx as usize)
                && !bucket.iter().any(|existing| existing == &seg_text)
            {
                bucket.push(seg_text.clone());
            }
        }
    }
    let mut out = vec![];
    for (i, ch) in chunks.iter().enumerate() {
        let Some(uri) = ch["web"]["uri"].as_str().map(str::trim).filter(|u| u.starts_with("http")) else {
            continue;
        };
        let title = ch["web"]["title"].as_str().unwrap_or("").trim().to_string();
        let summary = snippets.get(i).map(|s| s.join(" ")).unwrap_or_default();
        out.push(GroundedHit { url: uri.to_string(), title, summary });
    }
    out
}

/// search_web: agy's summary of a web search for `query` (on `domain`).
pub fn search(conv: &str, oak_model: &str, query: &str, domain: Option<&str>) -> Result<String, String> {
    let q = match domain.filter(|d| !d.trim().is_empty()) {
        Some(d) => format!("{query} site:{d}"),
        None => query.to_string(),
    };
    let ms = api::now_ms();
    let traj = super::stable_uuid(&format!("antigravity:traj:session:{conv}"));
    let r = generate(conv, oak_model, |project| {
        json!({
            "project": project,
            "requestId": format!("web_search/{ms}/{traj}/1"),
            "request": {
                "contents": [{"role": "user", "parts": [{"text": q}]}],
                "systemInstruction": {"role": "user", "parts": [{"text": SEARCH_SYSTEM}]},
                "tools": [{"googleSearch": {"enhancedContent": {"imageSearch": {"maxResultCount": 5}}}}],
                "generationConfig": {"candidateCount": 1},
            },
            "model": SEARCH_MODEL,
            "userAgent": "antigravity",
            "requestType": "web_search",
        })
    })?;
    Ok(search_output(query, &r))
}

/// A web_search response as search_web's output: the summary with `[n]`
/// cites where its grounding supports end, then its sources.
pub fn search_output(query: &str, r: &Value) -> String {
    let c = &r["candidates"][0];
    let text: String = c["content"]["parts"].as_array().into_iter().flatten().filter(|p| p["thought"] != true).filter_map(|p| p["text"].as_str()).collect();
    let g = &c["groundingMetadata"];
    let mut cites: Vec<(usize, String)> = g["groundingSupports"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let end = s["segment"]["endIndex"].as_u64()? as usize;
            let marks: String = s["groundingChunkIndices"].as_array()?.iter().filter_map(|i| i.as_u64()).map(|i| format!("[{}]", i + 1)).collect();
            Some((end, marks))
        })
        .collect();
    cites.sort_by_key(|c| std::cmp::Reverse(c.0));
    let mut bytes = text.into_bytes();
    for (end, marks) in cites {
        let at = end.min(bytes.len());
        bytes.splice(at..at, marks.into_bytes());
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let sources: String = g["groundingChunks"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, ch)| format!("[{}] [{}]({})\n", i + 1, ch["web"]["title"].as_str().unwrap_or(""), ch["web"]["uri"].as_str().unwrap_or("")))
        .collect();
    let mut out = format!("The search for {} returned the following summary:\n{text}", json!(query));
    if !sources.is_empty() {
        out.push_str(&format!("\n\nSources:\n{}\nNote: Source URLs are HTTP redirects; check where they resolve if you need the direct link.", sources));
    }
    out
}

/// What to ask for the sounds of a clip whose words are written down apart
/// (`aistudio::transcribe`).
const SOUNDS: &str = "List the non-speech sounds in this audio clip, one entry per line, each starting with its [MM:SS] from the start of the clip (the clip starts at [00:00]): the music (style, instruments, where it starts, changes and stops), sound effects, ambient noise, silence, and the tone and manner of any voices. Do not write down the words that are spoken or sung: they are transcribed separately. Reply with the list only: no introduction, headings or Markdown.";

/// What else than words is heard in a clip, each with its time in the file,
/// and who said so: Antigravity, or AI Studio's free models without it.
pub fn describe_sounds(mime: &str, bytes: &[u8], time_offset_sec: f64) -> Result<(String, &'static str), String> {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let agy = if super::on() { ask_models(mime, &b64, SOUNDS) } else { Err("no Antigravity account".into()) };
    let (text, by) = match agy {
        Ok(text) => (text, "Antigravity"),
        Err(e) => (crate::aistudio::ask(mime, &b64, SOUNDS).map_err(|other| format!("{e}; AI Studio: {other}"))?, "AI Studio"),
    };
    Ok((shift_stamps(&bracketed(&text), time_offset_sec), by))
}

/// The first answer of `AUDIO_MODELS` to `prompt` about a clip.
fn ask_models(mime: &str, b64: &str, prompt: &str) -> Result<String, String> {
    let mut last = String::new();
    for model in AUDIO_MODELS {
        match ask_audio(model, mime, b64, prompt) {
            Ok(text) => return Ok(text),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Describes an audio clip using Antigravity's multimodal models (`AUDIO_MODELS`):
/// returns a timestamped log of both verbatim speech and notable non-speech
/// sounds (music, ambience, sound effects, noises).
pub fn describe_audio(mime: &str, bytes: &[u8], time_offset_sec: f64, note: Option<&str>) -> Result<String, String> {
    use base64::Engine as _;
    if !super::on() {
        return Err("Reading audio needs an AI Studio key (free) or an Antigravity account: add one on Home.".into());
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    let extra = note.map(|n| format!(" {n}")).unwrap_or_default();
    let prompt = format!(
        "Provide a clear, accurate, timestamped log of everything heard in this audio clip, one entry per line, each starting with its [MM:SS] from the start of the clip (the clip starts at [00:00]): transcribe all speech AND all sung or rapped lyrics verbatim, also when music plays over them (noting speaker changes if multiple speakers), and briefly describe notable non-speech sounds (the music's style and instruments, sound effects, ambient noises, UI clicks, silence, tone). Never log a stretch as just music when words can be heard in it. Reply with the log only: no introduction, headings or Markdown.{extra}"
    );
    Ok(shift_stamps(&bracketed(&ask_models(mime, &b64, &prompt)?), time_offset_sec))
}

fn ask_audio(model: &str, mime: &str, b64: &str, prompt: &str) -> Result<String, String> {
    let ms = api::now_ms();
    let traj = super::stable_uuid(&format!("antigravity:audio:{ms}:{}", b64.len()));
    let r = generate("oak-audio-read", &format!("{}{model}", super::PREFIX), |project| {
        json!({
            "project": project,
            "requestId": format!("audio_read/{ms}/{traj}/1"),
            "request": {
                "contents": [{"role": "user", "parts": [
                    {"inlineData": {"mimeType": mime, "data": b64}},
                    {"text": prompt},
                ]}],
                "generationConfig": {"candidateCount": 1},
            },
            "model": model,
            "userAgent": "antigravity",
            "requestType": "agent",
        })
    })?;
    let text: String = r["candidates"][0]["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect();
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Antigravity returned no audio description.".into());
    }
    Ok(text)
}

/// `text` with brackets around the times its lines start with ("00:07 -
/// 00:09 Chime"), which the models sometimes leave out.
fn bracketed(text: &str) -> String {
    let stamp = |s: &str| s.split(':').count() >= 2 && s.split(':').all(|p| (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    let line = |l: &str| -> Option<String> {
        let (first, rest) = l.trim_start().split_once(char::is_whitespace)?;
        let first = first.trim_end_matches(':');
        if !stamp(first) {
            return None;
        }
        let rest = rest.trim_start();
        let second = rest.strip_prefix(['-', '–']).map(str::trim_start).and_then(|r| r.split_once(char::is_whitespace)).filter(|(s, _)| stamp(s.trim_end_matches(':')));
        Some(match second {
            Some((s, rest)) => format!("[{first} - {}] {}", s.trim_end_matches(':'), rest.trim_start()),
            None => format!("[{first}] {rest}"),
        })
    };
    text.lines().map(|l| line(l).unwrap_or_else(|| l.to_string())).collect::<Vec<_>>().join("\n")
}

/// `text` with the times in its `[MM:SS]` stamps (also `[ 00:01 ]` and
/// `[00:01 - 00:07]`) moved on by `offset` seconds: the model times a clip
/// from its own start, the reader wants the file's times.
fn shift_stamps(text: &str, offset: f64) -> String {
    let time = |t: &str| -> Option<String> {
        let parts: Vec<f64> = t.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        if !(2..=3).contains(&parts.len()) {
            return None;
        }
        let s = (parts.iter().fold(0.0, |sum, p| sum * 60.0 + p) + offset.max(0.0)).round() as u64;
        Some(if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) })
    };
    let stamp = |inside: &str| -> Option<String> {
        let times = inside.split(['-', '\u{2013}']).map(|t| time(t.trim())).collect::<Option<Vec<_>>>()?;
        Some(format!("[{}]", times.join(" - ")))
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        match rest.find(']').and_then(|close| Some((stamp(&rest[1..close])?, close))) {
            Some((shifted, close)) => {
                out.push_str(&shifted);
                rest = &rest[close + 1..];
            }
            None => {
                out.push('[');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// generate_image: an image for `prompt` (with `images` to work from, as
/// (mime, base64)), as (mime, base64).
pub fn image(conv: &str, oak_model: &str, prompt: &str, aspect: Option<&str>, images: &[(String, String)]) -> Result<(String, String), String> {
    let ms = api::now_ms();
    let traj = super::stable_uuid(&format!("antigravity:traj:session:{conv}"));
    let mut parts = vec![json!({"text": prompt})];
    parts.extend(images.iter().map(|(m, d)| json!({"inlineData": {"mimeType": m, "data": d}})));
    let r = generate(conv, oak_model, |project| {
        let mut cfg = json!({"candidateCount": 1});
        if let Some(a) = aspect {
            cfg["imageConfig"] = json!({"aspectRatio": a});
        }
        json!({
            "project": project,
            "requestId": format!("image_gen/{ms}/{traj}/1"),
            "request": {"contents": [{"role": "user", "parts": parts}], "generationConfig": cfg},
            "model": IMAGE_MODEL,
            "userAgent": "antigravity",
            "requestType": "image_gen",
        })
    })?;
    r["candidates"][0]["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|p| Some((p["inlineData"]["mimeType"].as_str()?.to_string(), p["inlineData"]["data"].as_str()?.to_string())))
        .ok_or_else(|| "image failed to generate: no image generated in response".to_string())
}

/// swarm's `models`: the models a worker can run on, as the account's
/// model list has them (agy's runtime ids), their names and quotas.
pub fn swarm_models(conv: &str, oak_model: &str) -> Result<Value, String> {
    let acct = auth::login_for(conv, oak_model).map_err(|e| match e {
        Some(crate::api::Sse::Err(e)) => e,
        _ => "no Antigravity account".to_string(),
    })?;
    let (token, project) = auth::access(&acct, false)?;
    let (raw, _) = super::catalog::fetch_available_models_raw(&token, &project)?;
    let mut ids: Vec<&String> = raw.iter().filter(|(id, info)| super::catalog::is_selectable_runtime_model(id, info) && info["displayName"].is_string()).map(|(id, _)| id).collect();
    ids.sort();
    let mut names = serde_json::Map::new();
    let mut quotas = serde_json::Map::new();
    for id in &ids {
        let info = &raw[id.as_str()];
        names.insert(id.to_string(), info["displayName"].clone());
        let q = &info["quotaInfo"];
        let mut o = serde_json::Map::new();
        if let Some(r) = q["remainingFraction"].as_f64() {
            o.insert("quota_remaining".into(), json!(format!("{}%", (r * 100.0).round() as i64)));
        } else if q.is_object() {
            o.insert("quota_remaining".into(), json!("0%"));
        }
        if let Some(t) = q["resetTime"].as_str() {
            o.insert("quota_resets".into(), json!(t));
        }
        quotas.insert(id.to_string(), Value::Object(o));
    }
    Ok(json!({"models": ids, "display_names": names, "quotas": quotas}))
}

#[cfg(test)]
mod bare_times {
    use super::*;

    #[test]
    fn get_brackets() {
        assert_eq!(shift_stamps(&bracketed("00:07 - 00:09 Chime\n0:10: Music\n[00:12] Hum\n12 bars of it"), 60.0), "[01:07 - 01:09] Chime\n[01:10] Music\n[01:12] Hum\n12 bars of it");
    }
}
