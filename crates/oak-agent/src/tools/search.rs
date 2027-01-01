//! SEARCH: the web the way a search engine shows it. A ranked list of
//! pages, each with its title, link and a summary, and no page text: the
//! model FETCHes the pages worth reading, as a person clicks results.
//!
//! Two keyless engines always answer, needing neither a key nor a browser:
//! DuckDuckGo and Parallel. When an Antigravity account is signed in,
//! `Google (Antigravity)` (Gemini `googleSearch` grounding — AI-grounded
//! summaries and cited sources, not raw Google SERP rankings) also joins
//! the default `auto` pool. By default all active engines are asked at once
//! and their rankings merged; a provider name asks just that one. `recency`
//! narrows results to the past day, week, month or year. `page` reads on:
//! each engine is asked for everything up to the page's end (as far as it
//! goes) and the earlier pages are left out.
//!
//! Left out on purpose, as measured in December 2026: Bing gives a client
//! that isn't a browser results for the query's first word or so, as an
//! ordinary HTTP 200 (and DuckDuckGo's results are nearly all Bing's); Google
//! wants JavaScript, hides its results' links behind `/goto` tokens it won't
//! resolve in bulk, and soon stops answering; Brave rate limits a few
//! queries at once.

use crate::tools::Head;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use super::one_line;

/// Results returned when the call doesn't say.
pub const DEFAULT_RESULTS: usize = 10;
pub const MAX_RESULTS: usize = 20;
/// The last page that can be asked for.
pub const MAX_PAGE: usize = 5;
/// A result's summary, at most: enough to tell what the page covers before
/// a FETCH.
const SUMMARY_CHARS: usize = 1000;
/// One engine's request, at most.
const TIMEOUT: Duration = Duration::from_secs(20);
/// The line closing a result list, which also tells the model what next.
pub const FOOTER: &str = "Summaries only, not the pages: use WEB action=fetch on any link you want to read in full before relying on details from it.";
/// How it ended before the web tools were one, in older conversations.
const OLD_FOOTER: &str = "Summaries only, not the pages: call FETCH on any link you want to read in full before relying on details from it.";
/// The most results asked of one engine for one query: two DuckDuckGo
/// pages' worth.
const PER_ENGINE: usize = 20;
/// A text browser's user agent, for DuckDuckGo: it answers curl claiming
/// to be Chrome with its anomaly page (HTTP 202) every time, as curl's
/// handshake is not Chrome's, and a text browser with its results.
const TEXT_AGENT: &str = "Lynx/2.9.0 libwww-FM/2.14";

/// One search result, whichever engine found it.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub url: String,
    pub title: String,
    pub summary: String,
    /// YYYY-MM-DD when the provider knows it.
    pub published: Option<String>,
    /// The engines that found it, when more than one was asked.
    engines: Vec<&'static str>,
}

/// A result list read back (`parse_results`).
pub struct Listed {
    /// The engines that answered: "DuckDuckGo + Parallel".
    pub via: String,
    /// Which engines didn't answer and why, as a sentence; empty when all did.
    pub failed: String,
    pub hits: Vec<ListedHit>,
}

pub struct ListedHit {
    pub title: String,
    pub url: String,
    pub summary: String,
    /// The engines that found it: "DuckDuckGo + Parallel"; empty when only
    /// one was asked.
    pub engines: String,
}

/// One engine's answer for a search: a list of hits for each query.
type EngineRuns = Result<Vec<Vec<Hit>>, String>;

/// The `provider` a SEARCH call picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Every available engine at once, merged.
    Auto,
    Ddg,
    Parallel,
    /// Gemini `googleSearch` grounding via a signed-in Antigravity account
    /// (AI-grounded summaries + cited sources, not raw Google SERP output).
    AgyGoogle,
}

impl Provider {
    /// The provider named by `s`; none when it isn't one.
    pub fn parse(s: &str) -> Option<Provider> {
        match s.trim().to_ascii_lowercase().replace(['_', ' '], "-").as_str() {
            "" | "auto" | "meta" | "meta-search" | "metasearch" | "all" => Some(Provider::Auto),
            "ddg" | "duckduckgo" | "duck-duck-go" => Some(Provider::Ddg),
            "parallel" => Some(Provider::Parallel),
            "google" | "agy" | "antigravity" | "agy-google" | "google-agy" => Some(Provider::AgyGoogle),
            _ => None,
        }
    }

    /// The engines this provider asks.
    fn engines(self) -> Vec<Engine> {
        match self {
            Provider::Auto => {
                let mut list = vec![Engine::Ddg, Engine::Parallel];
                if crate::antigravity::on() {
                    list.push(Engine::AgyGoogle);
                }
                list
            }
            Provider::Ddg => vec![Engine::Ddg],
            Provider::Parallel => vec![Engine::Parallel],
            Provider::AgyGoogle => vec![Engine::AgyGoogle],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    Ddg,
    Parallel,
    AgyGoogle,
}

impl Engine {
    fn name(self) -> &'static str {
        match self {
            Engine::Ddg => "DuckDuckGo",
            Engine::Parallel => "Parallel",
            Engine::AgyGoogle => "Google (Antigravity)",
        }
    }
}

/// The `recency` a SEARCH call can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recency {
    Day,
    Week,
    Month,
    Year,
}

impl Recency {
    fn parse(s: &str) -> Option<Recency> {
        match s.trim().to_ascii_lowercase().as_str() {
            "day" | "d" | "24h" | "today" | "past day" => Some(Recency::Day),
            "week" | "w" | "past week" => Some(Recency::Week),
            "month" | "m" | "past month" => Some(Recency::Month),
            "year" | "y" | "past year" => Some(Recency::Year),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Recency::Day => "day",
            Recency::Week => "week",
            Recency::Month => "month",
            Recency::Year => "year",
        }
    }

    fn ddg(self) -> &'static str {
        match self {
            Recency::Day => "d",
            Recency::Week => "w",
            Recency::Month => "m",
            Recency::Year => "y",
        }
    }
}

/// The sites every query is limited to with `site:` (none unless each
/// query names one): not every engine keeps to them by itself.
fn sites(queries: &[String]) -> Vec<String> {
    let of = |q: &String| -> Vec<String> {
        q.split_whitespace()
            .filter_map(|w| w.strip_prefix("site:"))
            .map(|s| s.split('/').next().unwrap_or(s).trim_start_matches("www.").to_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    };
    let each: Vec<Vec<String>> = queries.iter().map(of).collect();
    if each.iter().any(Vec::is_empty) { vec![] } else { each.concat() }
}

/// Whether `url` is on one of `sites` (or a subdomain of one).
fn on_site(url: &str, sites: &[String]) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or(rest).to_lowercase();
    sites.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

pub fn search(input: &Value) -> Result<String, String> {
    let objective = input["objective"].as_str().unwrap_or("").trim().to_string();
    let mut queries: Vec<String> = input["queries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| q.as_str())
        .map(|q| q.trim().to_string())
        .filter(|q| !q.is_empty())
        .take(5)
        .collect();
    if queries.is_empty() {
        if objective.is_empty() {
            return Err("Give at least one query.".into());
        }
        queries.push(objective.clone());
    }
    let objective = if objective.is_empty() { queries.join(", ") } else { objective };
    let provider = match input["provider"].as_str() {
        Some(s) => Provider::parse(s).ok_or_else(|| format!("Unknown provider \"{s}\": use auto (the default), ddg, parallel or google."))?,
        None => Provider::Auto,
    };
    let recency = match input["recency"].as_str().or_else(|| input["filter"].as_str()).map(str::trim).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("any")) {
        Some(s) => Some(Recency::parse(s).ok_or_else(|| format!("Unknown recency \"{s}\": use day, week, month or year."))?),
        None => None,
    };
    let limit = input["max_results"].as_u64().map_or(DEFAULT_RESULTS, |n| (n as usize).clamp(1, MAX_RESULTS));
    let page = input["page"].as_u64().map_or(1, |n| (n as usize).clamp(1, MAX_PAGE));
    // The pages before this one, and everything up to its end.
    let (skip, want) = ((page - 1) * limit, page * limit);
    let sites = sites(&queries);
    let per_query = want.min(PER_ENGINE);
    let engines = provider.engines();
    let Ranked { hits: ranked, via, failed } = rank_engines(&engines, &objective, &queries, per_query, recency, &sites)?;
    let total = ranked.len();
    let hits: Vec<Hit> = ranked.into_iter().skip(skip).take(limit).collect();
    if !hits.is_empty() {
        let more = (page < MAX_PAGE && skip + hits.len() < total).then_some(page + 1);
        return Ok(format_results(&objective, &via, &failed, &hits, skip, more));
    }
    let mut none = if page > 1 { format!("No more results: page {page} is past the last. Try different queries.") } else { "No search results found. Try different queries.".to_string() };
    if !failed.is_empty() {
        none.push_str(&format!(" (No answer from {}.)", failed.join("; ")));
    }
    Ok(none)
}

/// What the engines found together.
struct Ranked {
    hits: Vec<Hit>,
    /// The engines that answered: "DuckDuckGo + Parallel".
    via: String,
    /// Those that didn't, each with why: "DuckDuckGo (rate limited)".
    failed: Vec<String>,
}

/// Asks `engines` at once and merges their rankings. One answering is
/// enough, and the others are named in `failed`; only when none does is it
/// an error.
fn rank_engines(engines: &[Engine], objective: &str, queries: &[String], per_query: usize, recency: Option<Recency>, sites: &[String]) -> Result<Ranked, String> {
    let runs: Vec<(Engine, EngineRuns)> = std::thread::scope(|s| {
        let handles: Vec<_> = engines
            .iter()
            .map(|&e| (e, s.spawn(move || engine_search(e, objective, queries, per_query, recency))))
            .collect();
        handles
            .into_iter()
            .map(|(e, h)| (e, h.join().unwrap_or_else(|_| Err("search thread panicked".into()))))
            .collect()
    });

    let mut lists: Vec<Vec<Hit>> = vec![];
    let (mut answered, mut failed) = (vec![], vec![]);
    for (engine, res) in runs {
        match res {
            Ok(mut engine_runs) => {
                answered.push(engine.name());
                if !sites.is_empty() {
                    engine_runs.iter_mut().for_each(|run| run.retain(|h| on_site(&h.url, sites)));
                }
                if engines.len() > 1 {
                    engine_runs.iter_mut().flatten().for_each(|h| h.engines = vec![engine.name()]);
                }
                lists.extend(distinct_runs(engine_runs));
            }
            Err(e) => failed.push(format!("{} ({e})", engine.name())),
        }
    }
    if answered.is_empty() {
        return Err(format!("Search failed: no answer from {}", failed.join("; ")));
    }
    Ok(Ranked { hits: merge_ranked(lists), via: answered.join(" + "), failed })
}

/// An engine's lists for the queries, each list once: queries close enough
/// to get the same list would otherwise count it once each and lift it
/// above the other engine's answers.
fn distinct_runs(runs: Vec<Vec<Hit>>) -> Vec<Vec<Hit>> {
    let mut seen = HashSet::new();
    runs.into_iter().filter(|run| run.is_empty() || seen.insert(run.iter().map(|h| page_key(&h.url)).collect::<Vec<_>>())).collect()
}

/// One engine's results: a list per query (Parallel ranks all the queries
/// at once, so it answers with one). Some queries answering is enough;
/// only when every query fails is it an error.
fn engine_search(engine: Engine, objective: &str, queries: &[String], want: usize, recency: Option<Recency>) -> EngineRuns {
    match engine {
        Engine::Ddg => query_runs(queries, |q| ddg(q, want, recency)),
        Engine::Parallel => parallel(objective, queries, recency).map(|hits| vec![hits]),
        Engine::AgyGoogle => query_runs(queries, |q| agy_google(q, want, recency)),
    }
}

fn query_runs<T: Send>(queries: &[String], run: impl Fn(&str) -> Result<T, String> + Sync) -> Result<Vec<T>, String> {
    let runs: Vec<_> = std::thread::scope(|s| {
        let run = &run;
        let jobs: Vec<_> = queries.iter().map(|q| s.spawn(move || run(q))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_else(|_| Err("search thread panicked".into()))).collect()
    });
    if runs.iter().all(Result::is_err) {
        return Err(runs.into_iter().find_map(Result::err).unwrap_or_default());
    }
    Ok(runs.into_iter().filter_map(Result::ok).collect())
}

/// The list the model reads (and the transcript shows as links):
///
/// ```text
/// 1. Title
///    https://example.com/page [DuckDuckGo + Parallel]
///    2024-05-01, A sentence or two about the page.
/// ```
///
/// `skip`: how many results came before these (on earlier pages), so the
/// numbers carry on. The engines after a link are those that found it, when
/// more than one was asked; `more`: the page to ask for next, when there may be one.
/// `failed`: the engines that didn't answer, named under the heading.
fn format_results(objective: &str, via: &str, failed: &[String], hits: &[Hit], skip: usize, more: Option<usize>) -> String {
    let mut out = if skip == 0 {
        format!("{} result{} for \"{}\" (via {via}):\n", hits.len(), crate::plural(hits.len()), one_line(objective))
    } else {
        format!("Results {}-{} for \"{}\" (via {via}):\n", skip + 1, skip + hits.len(), one_line(objective))
    };
    if !failed.is_empty() {
        out.push_str(&format!("No answer from {}.\n", failed.join("; ")));
    }
    for (i, h) in hits.iter().enumerate() {
        out.push_str(&format!("\n{}. {}\n   {}", skip + i + 1, one_line(&h.title), h.url));
        if !h.engines.is_empty() {
            out.push_str(&format!(" [{}]", h.engines.join(" + ")));
        }
        out.push('\n');
        let line = match (&h.published, h.summary.is_empty()) {
            (Some(d), false) => format!("{d}, {}", h.summary),
            (Some(d), true) => d.clone(),
            (None, _) => h.summary.clone(),
        };
        if !line.is_empty() {
            out.push_str(&format!("   {line}\n"));
        }
    }
    out.push('\n');
    if let Some(page) = more {
        out.push_str(&format!("For more results, use WEB action=search again with page={page}. "));
    }
    out.push_str(FOOTER);
    out
}

/// A result list read back (for the transcript).
pub fn parse_results(text: &str) -> Option<Listed> {
    if ![FOOTER, OLD_FOOTER].iter().any(|f| text.trim_end().ends_with(f)) {
        return None;
    }
    let mut blocks = text.split("\n\n");
    let first = blocks.next()?;
    let (heading, failed) = first.split_once('\n').unwrap_or((first, ""));
    let via = heading.rsplit_once("(via ").map_or("", |(_, v)| v.trim_end_matches("):")).to_string();
    let mut hits = vec![];
    for block in blocks {
        let mut lines = block.lines();
        let Some((n, title)) = lines.next().and_then(|l| l.split_once(". ")) else { continue };
        if n.parse::<usize>().is_err() {
            continue;
        }
        let Some(link) = lines.next().map(str::trim).filter(|u| u.starts_with("http")) else { continue };
        let (url, engines) = link.split_once(" [").map_or((link, ""), |(u, e)| (u, e.trim_end_matches(']')));
        let summary = lines.map(str::trim).collect::<Vec<_>>().join(" ");
        hits.push(ListedHit { title: title.to_string(), url: url.to_string(), summary, engines: engines.to_string() });
    }
    Some(Listed { via, failed: failed.trim().to_string(), hits })
}

/// Merges ranked lists of hits (each engine's, for each query) by
/// reciprocal rank fusion: a page found by several engines or queries
/// rises, and each page is kept once, with the longest summary offered.
/// Lists are read in rank order (every list's first, then every second,
/// …) so ties keep the engines and queries taking turns.
fn merge_ranked(lists: Vec<Vec<Hit>>) -> Vec<Hit> {
    const K: f64 = 60.0;
    struct Entry {
        hit: Hit,
        score: f64,
    }
    let mut order: Vec<Entry> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    for rank in 0..longest {
        for list in &lists {
            let Some(h) = list.get(rank) else { continue };
            let key = page_key(&h.url);
            let weight = 1.0 / (K + rank as f64);
            if let Some(&i) = at.get(&key) {
                let e = &mut order[i];
                e.score += weight;
                if bare_title(&e.hit) && !bare_title(h) {
                    e.hit.title = h.title.clone();
                }
                if h.summary.len() > e.hit.summary.len() {
                    e.hit.summary = h.summary.clone();
                }
                if e.hit.published.is_none() {
                    e.hit.published = h.published.clone();
                }
                e.hit.engines.extend(&h.engines);
                e.hit.engines.sort_unstable();
                e.hit.engines.dedup();
            } else {
                at.insert(key, order.len());
                order.push(Entry { hit: h.clone(), score: weight });
            }
        }
    }
    order.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    order.into_iter().map(|e| e.hit).collect()
}

/// Whether a result's title is only its site ("github.com"), which is all
/// Google's grounding gives.
fn bare_title(h: &Hit) -> bool {
    !h.title.is_empty() && !h.title.contains(char::is_whitespace) && h.url.split('/').nth(2).is_some_and(|host| host.ends_with(h.title.as_str()))
}

/// A title for a page known only by its address: its site, and the words of
/// the address's last part that has any ("github.com: gfx-rs wgpu issues 5374").
fn title_of_url(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let asks = rest.contains('?');
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let words = |s: &str| one_line(&s.replace(['-', '_', '+'], " ").replace("%20", " "));
    let parts: Vec<String> = path.split('/').map(|p| words(p.trim_end_matches(".html").trim_end_matches(".htm"))).filter(|p| !p.is_empty()).collect();
    // A slug says what the page is; otherwise the whole path does.
    let about = parts.iter().rev().find(|p| p.split(' ').count() >= 3).cloned().unwrap_or_else(|| parts.join(" "));
    // ("watch?v=…" and "item?id=…" say nothing.)
    let nothing = about.is_empty() || about.contains('%') || (asks && !about.contains(' '));
    let host = host.trim_start_matches("www.");
    Some(if nothing { host.to_string() } else { cut(&format!("{host}: {about}"), 120) })
}

/// A URL as one page: no scheme, `www.`, fragment, trailing slash or
/// tracking parameters, so the same page found twice counts once.
fn page_key(url: &str) -> String {
    let url = url.split('#').next().unwrap_or(url);
    let url = url.split_once("://").map_or(url, |(_, rest)| rest);
    let url = url.strip_prefix("www.").unwrap_or(url);
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let noise = |k: &str| k.starts_with("utm_") || ["fbclid", "gclid", "ref", "ref_src", "search", "srsltid"].contains(&k);
    let kept: Vec<&str> = query.split('&').filter(|p| !p.is_empty() && !noise(p.split('=').next().unwrap_or(p))).collect();
    let path = path.trim_end_matches('/').to_lowercase();
    if kept.is_empty() { path } else { format!("{path}?{}", kept.join("&")) }
}

// ------------------------------------------------------------- summaries

/// A short summary of a result from whatever text its engine gave (a
/// search snippet, or excerpts of the page): its prose, without markdown,
/// navigation or code, cut at a word near SUMMARY_CHARS.
pub fn summarize(text: &str, title: &str) -> String {
    let mut lines = vec![];
    let mut fenced = false;
    for raw in text.lines() {
        let l = raw.trim();
        if l.starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let l = plain(l);
        if l.is_empty() || l == "..." || l == "…" || l.eq_ignore_ascii_case(title.trim()) {
            continue;
        }
        lines.push(l);
    }
    // Prose first: sentences, or long runs of words. Menus, headings and
    // code fragments only when there is nothing else.
    let prose: Vec<&String> = lines.iter().filter(|l| is_prose(l)).collect();
    let picked: Vec<&String> = if prose.is_empty() { lines.iter().collect() } else { prose };
    let mut out = String::new();
    for l in picked {
        if out.len() >= SUMMARY_CHARS {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(l);
    }
    cut(&one_line(&out), SUMMARY_CHARS)
}

fn is_prose(l: &str) -> bool {
    let words = l.split_whitespace().count();
    let letters = l.chars().filter(|c| c.is_alphabetic() || c.is_whitespace()).count();
    let wordy = letters * 10 >= l.chars().count() * 8;
    wordy && (words >= 12 || (words >= 5 && l.ends_with(['.', '!', '?', ':'])))
}

/// A line of markdown as plain text.
fn plain(l: &str) -> String {
    let l = l.trim_start_matches(['#', '>', '-', '*', '+', '|', ' ']).trim_end_matches(['|', ' ']);
    // Code comments' markers (`///`, `//!`), as in source files' excerpts.
    let l = l.strip_prefix("//").map_or(l, |c| c.trim_start_matches(['/', '!', ' ']));
    let mut out = String::with_capacity(l.len());
    let mut rest = l;
    while let Some(i) = rest.find(['[', '!', '\\', '`', '*', '_']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        // ![alt](src): dropped. [text](url): the text. [...]: dropped.
        if let Some(t) = tail.strip_prefix("![").or_else(|| tail.strip_prefix('['))
            && let Some(close) = t.find(']')
        {
            let label = &t[..close];
            let after = &t[close + 1..];
            let after = match after.strip_prefix('(').and_then(|a| a.find(')').map(|j| &a[j + 1..])) {
                Some(a) => a,
                None => after,
            };
            if !tail.starts_with('!') && label != "..." && label != "…" {
                out.push_str(&plain(label));
            }
            rest = after;
            continue;
        }
        match tail.chars().next().unwrap() {
            // \_ and the like: the character itself.
            '\\' => {
                let mut cs = tail[1..].chars();
                if let Some(c) = cs.next() {
                    out.push(c);
                }
                rest = cs.as_str();
            }
            // Emphasis and code marks; `_` only around words, not in names.
            '_' if !out.ends_with(|c: char| c.is_whitespace()) && !out.is_empty() => {
                out.push('_');
                rest = &tail[1..];
            }
            '`' | '*' | '_' => rest = &tail[1..],
            c => {
                out.push(c);
                rest = &tail[c.len_utf8()..];
            }
        }
    }
    out.push_str(rest);
    one_line(&out)
}

/// `s` at most `max` bytes, cut after a word, with "…" when cut.
fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let head = &s[..s.floor_char_boundary(max)];
    let head = head.rfind(' ').filter(|&i| i > max / 2).map_or(head, |i| &head[..i]);
    format!("{}…", head.trim_end_matches([',', ';', ':', ' ', '-', '–', '(']))
}

/// "2024-05-01" from the dates providers give.
fn day(s: &str) -> Option<String> {
    let date = s.trim().get(..10)?;
    let iso = date.bytes().enumerate().all(|(i, b)| if matches!(i, 4 | 7) { b == b'-' } else { b.is_ascii_digit() });
    iso.then(|| date.to_string())
}

fn hit(url: &str, title: Option<&str>, text: &str, published: Option<&str>) -> Option<Hit> {
    let url = url.trim();
    if !url.starts_with("http") {
        return None;
    }
    let title = title.map(one_line).filter(|t| !t.is_empty() && t != "N/A").unwrap_or_else(|| url.to_string());
    Some(Hit { url: url.to_string(), summary: summarize(text, &title), title, published: published.and_then(day), engines: vec![] })
}

// ------------------------------------------------------------- engines

/// One client for every request Oak makes from search and images: a
/// clone shares its connection pool, so a search soon after another to
/// the same host skips the new connection and TLS handshake.
pub(super) fn client() -> reqwest::blocking::Client {
    static CLIENT: std::sync::LazyLock<reqwest::blocking::Client> =
        std::sync::LazyLock::new(|| crate::api::client_builder().timeout(TIMEOUT).user_agent("oak/0.1").build().unwrap_or_default());
    CLIENT.clone()
}

pub(super) fn http_error(status: reqwest::StatusCode) -> String {
    match status.as_u16() {
        429 => "rate limited (HTTP 429)".into(),
        401 | 403 => format!("not authorized (HTTP {})", status.as_u16()),
        _ => format!("HTTP {status}"),
    }
}

/// Runs the `curl` program as `agent`: the HTTP status and body of `url`,
/// posting `form` when given.
fn curl(url: &str, agent: &str, form: &[(&str, &str)]) -> Result<(u16, String), String> {
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-sS", "-L", "--compressed", "--max-time", "20", "-A", agent, "-H", "Accept-Language: en-US,en;q=0.9", "-w", "\n%{http_code}"]);
    for (k, v) in form {
        cmd.args(["--data-urlencode", &format!("{k}={v}")]);
    }
    cmd.arg(url).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("couldn't run curl: {e}"))?;
    if !out.status.success() {
        let why = one_line(&String::from_utf8_lossy(&out.stderr)).head(160);
        return Err(if why.is_empty() { format!("curl failed ({})", out.status) } else { why });
    }
    // The status is the last line (`-w`), after the body.
    let cut = out.stdout.iter().rposition(|&b| b == b'\n').ok_or("curl returned nothing")?;
    let status = std::str::from_utf8(&out.stdout[cut + 1..]).ok().and_then(|s| s.trim().parse().ok()).ok_or("curl returned no status")?;
    let body = String::from_utf8_lossy(&out.stdout[..cut]).into_owned();
    Ok((status, body))
}

/// An attribute's value in a tag (between its `<` and `>`), HTML-decoded.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&name) {
        let at = from + i;
        from = at + name.len();
        if !lower[..at].chars().last().is_some_and(char::is_whitespace) {
            continue;
        }
        let rest = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim_start();
        let value = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or(""),
            _ => rest.split(|c: char| c.is_whitespace() || c == '>' || c == '/').next().unwrap_or(""),
        };
        return Some(crate::web::decode(value));
    }
    None
}

/// The end of an opening tag, skipping a `>` inside a quoted attribute.
fn tag_gt(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices().skip(1) {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// The text of an HTML fragment: tags out, character references decoded,
/// whitespace collapsed to one line.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        rest = match tail.find('>') {
            Some(j) => &tail[j + 1..],
            None => "",
        };
    }
    out.push_str(rest);
    one_line(&crate::web::decode(&out))
}

/// DuckDuckGo: its HTML endpoint, which wants a POST (a GET gets a
/// challenge), from a text browser (see TEXT_AGENT). Ten results a page;
/// the second is what the first page's Next form posts (its `s=10` alone
/// gets the first page again, or a 403), and asking for a third gets a
/// challenge, so two are its most. It refuses (HTTP 403) many queries with
/// a quoted phrase and some with `site:`, but not their plain words: those
/// are asked instead, and the results kept to the site here.
fn ddg(query: &str, want: usize, recency: Option<Recency>) -> Result<Vec<Hit>, String> {
    let refused = match ddg_pages(query, want, recency) {
        Err(e) if e == DDG_REFUSED => e,
        answer => return answer,
    };
    let plain = one_line(&query.replace('"', " ").replace("site:", " "));
    if plain.is_empty() || plain == one_line(query) {
        return Err(refused);
    }
    let sites = sites(&[query.to_string()]);
    let mut hits = ddg_pages(&plain, want, recency)?;
    hits.retain(|h| sites.is_empty() || on_site(&h.url, &sites));
    Ok(hits)
}

/// How `ddg_pages` says DuckDuckGo refused the query.
const DDG_REFUSED: &str = "HTTP 403";

fn ddg_pages(query: &str, want: usize, recency: Option<Recency>) -> Result<Vec<Hit>, String> {
    if want == 0 {
        return Ok(vec![]);
    }
    let pages = want.div_ceil(10).clamp(1, 2);
    let mut out: Vec<Hit> = vec![];
    let mut last = None;
    let mut next: Option<Vec<(String, String)>> = None;
    for page in 0..pages {
        let form: Vec<(String, String)> = match next.take() {
            Some(f) => f,
            None if page > 0 => break,
            None => {
                let mut f = vec![("q".to_string(), query.to_string())];
                if let Some(r) = recency {
                    f.push(("df".into(), r.ddg().into()));
                }
                f
            }
        };
        let form_refs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (status, body) = match curl("https://html.duckduckgo.com/html/", TEXT_AGENT, &form_refs) {
            Ok(r) => r,
            Err(e) => {
                if out.is_empty() {
                    return Err(e);
                }
                break;
            }
        };
        if status == 202 || body.contains("anomaly-modal") || body.contains("<title>Anomaly") {
            if out.is_empty() {
                return Err("rate limited".into());
            }
            break;
        }
        if !(200..300).contains(&status) {
            last = Some(format!("HTTP {status}"));
            break;
        }
        let found = parse_ddg(&body);
        if found.is_empty() {
            break;
        }
        next = ddg_next(&body);
        for h in found {
            if !out.iter().any(|o| page_key(&o.url) == page_key(&h.url)) {
                out.push(h);
            }
        }
    }
    if out.is_empty() && let Some(e) = last {
        return Err(e);
    }
    out.truncate(want);
    Ok(out)
}

/// The fields DuckDuckGo's Next form posts for the page after this one
/// (the query, `s`, `vqd` and the rest, hidden); none on the last page.
fn ddg_next(html: &str) -> Option<Vec<(String, String)>> {
    let at = html.find("value=\"Next\"")?;
    let start = html[..at].rfind("<form")?;
    let end = at + html[at..].find("</form>")?;
    let mut fields = vec![];
    let mut rest = &html[start..end];
    while let Some(i) = rest.find("<input") {
        let tag = &rest[i..];
        let gt = tag_gt(tag)?;
        let tag_text = &tag[..=gt];
        if attr(tag_text, "type").is_some_and(|t| t.eq_ignore_ascii_case("hidden"))
            && let Some(name) = attr(tag_text, "name")
        {
            fields.push((name, attr(tag_text, "value").unwrap_or_default()));
        }
        rest = &tag[gt + 1..];
    }
    fields.iter().any(|(k, _)| k == "s").then_some(fields)
}

fn parse_ddg(html: &str) -> Vec<Hit> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(rel) = html[from..].find("class=\"result__a\"") {
        let at = from + rel;
        from = at + 1;
        let Some(tag_start) = html[..at].rfind("<a") else { continue };
        let Some(gt_rel) = html[at..].find('>') else { continue };
        let gt = at + gt_rel;
        let Some(href) = attr(&html[tag_start..=gt], "href") else { continue };
        let url = if let Some(h) = href.strip_prefix("//") { format!("https://{h}") } else { href };
        if url.contains("duckduckgo.com/y.js") || url.contains("bing.com/aclick") {
            continue;
        }
        let text = &html[gt + 1..];
        let Some(title_end) = text.find("</a>") else { continue };
        let title = strip_tags(&text[..title_end]);
        let region_end = html[gt..].find("class=\"result__a\"").map_or(html.len(), |i| gt + i);
        let snippet = html[gt..region_end]
            .find("class=\"result__snippet\"")
            .and_then(|rel| {
                let rest = &html[gt + rel..];
                let text = &rest[rest.find('>')? + 1..];
                Some(strip_tags(&text[..text.find("</a>")?]))
            })
            .unwrap_or_default();
        if let Some(h) = hit(&url, Some(&title), &snippet, None) {
            out.push(h);
        }
    }
    out
}

/// One stateless MCP tools/call: the call's result.
fn mcp(url: &str, tool: &str, args: Value) -> Result<Value, String> {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}});
    let resp = client()
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .json(&body)
        .send()
        .map_err(|e| if e.is_timeout() { "timed out".into() } else { e.to_string() })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(http_error(status));
    }
    let text = resp.text().map_err(|e| e.to_string())?;
    let msg = mcp_message(&text).ok_or("unreadable answer")?;
    if let Some(e) = msg.get("error") {
        return Err(brief(e["message"].as_str().unwrap_or("")));
    }
    let result = msg["result"].clone();
    if result["isError"].as_bool() == Some(true) {
        return Err(brief(&mcp_text(&result)));
    }
    Ok(result)
}

/// A provider's error as one short line: its first line only. The rest is
/// the provider's advice to whoever reads it (sign up here, tell the user
/// this, stop the task), which is not for the model to act on. A rate limit
/// is named as just that, as Parallel's comes with such advice in its line.
fn brief(error: &str) -> String {
    if error.to_ascii_lowercase().contains("rate limit") {
        return "rate limited".into();
    }
    one_line(error.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("unknown error")).head(160)
}

/// The JSON-RPC answer in a body that is plain JSON or an SSE stream.
fn mcp_message(text: &str) -> Option<Value> {
    std::iter::once(text.trim())
        .chain(text.lines().filter_map(|l| l.strip_prefix("data:")))
        .filter_map(|p| serde_json::from_str::<Value>(p.trim()).ok())
        .find(|v| v.get("result").is_some() || v.get("error").is_some())
}

fn mcp_text(result: &Value) -> String {
    result["content"].as_array().into_iter().flatten().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
}

/// Parallel: its keyless MCP search, which ranks results against the
/// objective and returns excerpts that become the summaries.
fn parallel(objective: &str, queries: &[String], recency: Option<Recency>) -> Result<Vec<Hit>, String> {
    let objective = match recency {
        Some(r) => format!("{objective} Prefer results from the past {}.", r.name()),
        None => objective.to_string(),
    };
    let result = mcp("https://search.parallel.ai/mcp", "web_search", json!({"objective": objective, "search_queries": queries}))?;
    let mut hits = parse_parallel(&result);
    hits.truncate(PER_ENGINE);
    Ok(hits)
}

fn parse_parallel(result: &Value) -> Vec<Hit> {
    result["structuredContent"]["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let excerpts: Vec<&str> = r["excerpts"].as_array().into_iter().flatten().filter_map(|e| e.as_str()).collect();
            hit(r["url"].as_str()?, r["title"].as_str(), &excerpts.join("\n"), r["publish_date"].as_str())
        })
        .collect()
}

/// Antigravity Google Search grounding (Gemini `googleSearch`): returns
/// AI-grounded cited sources (not raw Google SERP rankings). Resolves
/// Vertex grounding redirect URLs in parallel when possible so RRF and
/// `site:` filters see the real destinations.
fn agy_google(query: &str, want: usize, recency: Option<Recency>) -> Result<Vec<Hit>, String> {
    if !crate::antigravity::on() {
        return Err("not signed in to Antigravity".into());
    }
    let q = match recency {
        Some(r) => format!("{query} (prefer results from the past {})", r.name()),
        None => query.to_string(),
    };
    let mut raw = crate::antigravity::side::search_hits(&q)?;
    // Some sources come as "https://a.com/page;2026-09-23".
    for h in &mut raw {
        if let Some((url, date)) = h.url.rsplit_once(';')
            && date.len() == 10
            && day(date).is_some()
        {
            h.url = url.to_string();
        }
    }
    let resolved: Vec<String> = std::thread::scope(|s| {
        let jobs: Vec<_> = raw.iter().map(|h| s.spawn(move || resolve_grounding_redirect(&h.url))).collect();
        jobs.into_iter().zip(raw.iter()).map(|(j, h)| j.join().ok().flatten().unwrap_or_else(|| h.url.clone())).collect()
    });
    let mut out = vec![];
    for (h, url) in raw.into_iter().zip(resolved) {
        if let Some(mut entry) = hit(&url, Some(&h.title), &without_tags(&h.summary), None)
            && !out.iter().any(|o: &Hit| page_key(&o.url) == page_key(&entry.url))
        {
            if bare_title(&entry) {
                entry.title = title_of_url(&entry.url).unwrap_or(entry.title);
            }
            out.push(entry);
        }
    }
    out.truncate(want);
    Ok(out)
}

/// `s` without the HTML table tags Gemini copies from a page into what it
/// says of it (other `<...>` may be code: `Vec<u8>`).
fn without_tags(s: &str) -> String {
    const TAGS: [&str; 11] = ["table", "thead", "tbody", "tr", "td", "th", "br", "p", "ul", "li", "div"];
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let tail = &rest[lt..];
        let inner = tail.find('>').map(|gt| &tail[1..gt]);
        let name = inner.map(|t| t.trim_matches('/').split_whitespace().next().unwrap_or("").to_ascii_lowercase());
        if name.is_some_and(|n| TAGS.contains(&n.as_str())) {
            out.push(' ');
            rest = &tail[inner.unwrap().len() + 2..];
        } else {
            out.push('<');
            rest = &tail[1..];
        }
    }
    out + rest
}

/// Follows one hop of a Vertex grounding redirect URL to recover the
/// destination link without downloading the page body.
fn resolve_grounding_redirect(url: &str) -> Option<String> {
    if !url.contains("vertexaisearch.cloud.google.com/grounding-api-redirect/") {
        return None;
    }
    static REDIR_CLIENT: std::sync::LazyLock<reqwest::blocking::Client> = std::sync::LazyLock::new(|| {
        crate::api::client_builder()
            .timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("oak/0.1")
            .build()
            .unwrap_or_default()
    });
    let resp = REDIR_CLIENT.head(url).send().ok()?;
    let loc = resp.headers().get(reqwest::header::LOCATION)?.to_str().ok()?.trim();
    (loc.starts_with("http://") || loc.starts_with("https://")).then(|| loc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(url: &str) -> Hit {
        Hit { url: url.into(), title: url.into(), summary: String::new(), published: None, engines: vec![] }
    }


    #[test]
    fn meta_merge_ranks_agreement_and_keeps_the_longest_summary() {
        let mut first = h("https://a.com/1");
        first.summary = "short".into();
        let mut same = h("https://www.a.com/1/#top?utm_source=x");
        same.summary = "a longer summary of the same page".into();
        let got = merge_ranked(vec![vec![first, h("https://a.com/2")], vec![same, h("https://b.com/1")]]);
        let urls: Vec<&str> = got.iter().map(|h| h.url.as_str()).collect();
        // a1 leads (found twice); a2 and b1 tie on score and keep the order
        // their lists were read in.
        assert_eq!(urls, ["https://a.com/1", "https://a.com/2", "https://b.com/1"]);
        assert_eq!(got[0].summary, "a longer summary of the same page");
    }


    /// Google's grounding names only a page's site: another engine's title
    /// replaces that, else the address gives one.
    #[test]
    fn bare_titles_are_filled_in() {
        let bare = Hit { title: "github.com".into(), ..h("https://github.com/a/b/issues/5") };
        let named = Hit { title: "Resize flickers".into(), ..h("https://github.com/a/b/issues/5") };
        assert_eq!(merge_ranked(vec![vec![bare.clone()], vec![named]])[0].title, "Resize flickers");
        assert_eq!(title_of_url(&bare.url).unwrap(), "github.com: a b issues 5");
        assert_eq!(title_of_url("https://www.x.org/q/53/how-to-smooth-ugly-jitter?a=1").unwrap(), "x.org: how to smooth ugly jitter");
        assert_eq!(title_of_url("https://x.org/").unwrap(), "x.org");
        assert_eq!(title_of_url("https://www.youtube.com/watch?v=jSQ").unwrap(), "youtube.com");
        assert_eq!(one_line(&without_tags("Free </th> <th> 30 a Vec<u8> <br/>b")), "Free 30 a Vec<u8> b");
    }

    #[test]
    fn engines_parse() {
        let ddg = r#"<div class="result"><h2 class="result__title"><a rel="nofollow" class="result__a" href="https://docs.rs/x">X - <b>Rust</b></a></h2><a class="result__snippet" href="https://docs.rs/x">Sets a <b>timeout</b> for the whole request.</a></div><div class="result"><h2 class="result__title"><a rel="nofollow" class="result__a" href="//two.example/a">Two</a></h2><a class="result__snippet" href="//two.example/a">Second result here.</a></div>"#;
        let got = parse_ddg(ddg);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].url.as_str(), got[0].title.as_str(), got[0].summary.as_str()), ("https://docs.rs/x", "X - Rust", "Sets a timeout for the whole request."));
        assert_eq!(got[1].url, "https://two.example/a");

        let par = json!({"structuredContent": {"results": [{"url": "https://p.example", "title": "P", "publish_date": null, "excerpts": ["## P\nA page about the thing, with enough words to read as a sentence."]}]}});
        assert_eq!(parse_parallel(&par)[0].summary, "A page about the thing, with enough words to read as a sentence.");
    }

}
