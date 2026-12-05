//! The side requests agy's tools make (`agent::agy`): search_web asks a
//! small model with Google Search, generate_image an image model, each as a
//! one-shot `generateContent` on the conversation's account, as agy does.

use super::{auth, endpoint_candidates, with_headers};
use crate::api;
use serde_json::{Value, json};

/// The model search_web asks.
const SEARCH_MODEL: &str = "gemini-3.5-flash-lite";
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
mod tests {
    use super::*;

    #[test]
    fn search_cites_where_supports_end() {
        let r = json!({"candidates": [{"content": {"parts": [{"text": "Tokio wins. It is used."}]}, "groundingMetadata": {
            "groundingSupports": [{"segment": {"endIndex": 10}, "groundingChunkIndices": [0, 1]}, {"segment": {"endIndex": 22}, "groundingChunkIndices": [1]}],
            "groundingChunks": [{"web": {"uri": "https://a", "title": "a.com"}}, {"web": {"uri": "https://b", "title": "b.com"}}]}}]});
        assert_eq!(
            search_output("tokio", &r),
            "The search for \"tokio\" returned the following summary:\nTokio wins[1][2]. It is used[2].\n\nSources:\n[1] [a.com](https://a)\n[2] [b.com](https://b)\n\nNote: Source URLs are HTTP redirects; check where they resolve if you need the direct link."
        );
    }
}
