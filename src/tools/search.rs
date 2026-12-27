//! SEARCH: the web the way a search engine shows it. A ranked list of
//! pages, each with its title, link and a summary, and no page text: the
//! model FETCHes the pages worth reading, as a person clicks results.
//!
//! By default, try Google via Serper when SERPER_API_KEY is set. Use
//! `meta-search` when Google is unconfigured or can't fill the requested
//! page. Meta-search asks four keyless engines (Bing, DuckDuckGo, Parallel
//! and Brave) at once and merges their rankings. A provider name asks just
//! that provider. `recency` narrows results to the past day, week, month or
//! year. `page` reads on: each engine is asked for everything up to the
//! page's end (as far as it goes) and the earlier pages are left out.

use crate::tools::Head;
use base64::Engine as _;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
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
pub const FOOTER: &str = "Summaries only, not the pages: call FETCH on any link you want to read in full before relying on details from it.";
/// The most results asked of one engine for one query: one Brave page or
/// two DuckDuckGo pages' worth.
const PER_ENGINE: usize = 20;
/// A browser-like user agent for the engines' HTML pages.
const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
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
}

/// One engine's answer for a search: a list of hits for each query.
type EngineRuns = Result<Vec<Vec<Hit>>, String>;

/// The `provider` a SEARCH call picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Google first when configured, otherwise the four keyless engines.
    Auto,
    Google,
    /// All four keyless engines at once, merged.
    MetaSearch,
    Bing,
    Ddg,
    Parallel,
    Brave,
}

impl Provider {
    /// The provider named by `s`; none when it isn't one.
    pub fn parse(s: &str) -> Option<Provider> {
        match s.trim().to_ascii_lowercase().replace(['_', ' '], "-").as_str() {
            "" | "auto" => Some(Provider::Auto),
            "google" => Some(Provider::Google),
            "meta" | "meta-search" | "metasearch" | "all" => Some(Provider::MetaSearch),
            "bing" => Some(Provider::Bing),
            "ddg" | "duckduckgo" | "duck-duck-go" => Some(Provider::Ddg),
            "parallel" => Some(Provider::Parallel),
            "brave" => Some(Provider::Brave),
            _ => None,
        }
    }

    /// Its name at the head of the result list.
    fn label(self) -> &'static str {
        match self {
            Provider::Auto => "auto",
            Provider::Google => "Google",
            Provider::MetaSearch => "meta-search",
            Provider::Bing => "Bing",
            Provider::Ddg => "DuckDuckGo",
            Provider::Parallel => "Parallel",
            Provider::Brave => "Brave",
        }
    }

    /// The engines this provider asks.
    fn engines(self) -> &'static [Engine] {
        match self {
            Provider::Auto | Provider::MetaSearch => &[Engine::Bing, Engine::Ddg, Engine::Parallel, Engine::Brave],
            Provider::Google => &[],
            Provider::Bing => &[Engine::Bing],
            Provider::Ddg => &[Engine::Ddg],
            Provider::Parallel => &[Engine::Parallel],
            Provider::Brave => &[Engine::Brave],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Engine {
    Bing,
    Ddg,
    Parallel,
    Brave,
}

impl Engine {
    fn name(self) -> &'static str {
        match self {
            Engine::Bing => "Bing",
            Engine::Ddg => "DuckDuckGo",
            Engine::Parallel => "Parallel",
            Engine::Brave => "Brave",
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

    /// Bing's freshness filter: `ez1`/`ez2`/`ez3` for a day/week/month,
    /// and a day range `ez5_<from>_<to>` (days since 1970-01-01) for a year.
    fn bing(self) -> String {
        match self {
            Recency::Day => "ez1".into(),
            Recency::Week => "ez2".into(),
            Recency::Month => "ez3".into(),
            Recency::Year => {
                let today = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
                format!("ez5_{}_{today}", today.saturating_sub(365))
            }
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

    fn brave(self) -> &'static str {
        match self {
            Recency::Day => "pd",
            Recency::Week => "pw",
            Recency::Month => "pm",
            Recency::Year => "py",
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
        Some(s) => Provider::parse(s).ok_or_else(|| format!("Unknown provider \"{s}\": use auto (the default), google, meta-search, bing, ddg, parallel or brave."))?,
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
    let key = if matches!(provider, Provider::Auto | Provider::Google) { serper_key() } else { None };
    let (ranked, via, maybe_more) = search_ranked(
        provider, want, key.as_deref(),
        |key| google_search(key, &queries, per_query, recency, &sites),
        || rank_engines(provider.engines(), &objective, &queries, per_query, recency, &sites, page == 1),
    )?;
    let total = ranked.len();
    let hits: Vec<Hit> = ranked.into_iter().skip(skip).take(limit).collect();
    if !hits.is_empty() {
        let more = (page < MAX_PAGE && (skip + hits.len() < total || maybe_more)).then_some(page + 1);
        return Ok(format_results(&objective, via, &hits, skip, more));
    }
    if page > 1 {
        return Ok(format!("No more results: page {page} is past the last. Try different queries."));
    }
    Ok("No search results found. Try different queries.".into())
}

/// Auto only goes out to the other providers when Google cannot fill the
/// requested page. Keep the Google prefix intact, then add distinct pages.
fn search_ranked(
    provider: Provider,
    want: usize,
    key: Option<&str>,
    google: impl FnOnce(&str) -> Result<(Vec<Hit>, bool), String>,
    other: impl FnOnce() -> Result<Vec<Hit>, String>,
) -> Result<(Vec<Hit>, &'static str, bool), String> {
    if !matches!(provider, Provider::Auto | Provider::Google) {
        return other().map(|hits| (hits, provider.label(), false));
    }
    let Some(key) = key else {
        return if provider == Provider::Google {
            Err("Google search requires SERPER_API_KEY. Omit provider or use meta-search for keyless search.".into())
        } else {
            other().map(|hits| (hits, Provider::MetaSearch.label(), false))
        };
    };
    let (mut first, more, google_error) = match google(key) {
        Ok((hits, more)) if provider == Provider::Google || hits.len() >= want => return Ok((hits, Provider::Google.label(), more)),
        Ok((hits, more)) => (hits, more, None),
        Err(e) if provider == Provider::Google => return Err(format!("Google search failed: {e}")),
        Err(e) => (vec![], false, Some(e)),
    };
    match other() {
        Ok(hits) if first.is_empty() => Ok((hits, Provider::MetaSearch.label(), false)),
        Ok(hits) => {
            let mut seen: HashSet<_> = first.iter().map(|h| page_key(&h.url)).collect();
            let original = first.len();
            first.extend(hits.into_iter().filter(|h| seen.insert(page_key(&h.url))));
            Ok((first, if seen.len() > original { "Google + meta-search" } else { Provider::Google.label() }, more))
        }
        Err(_) if !first.is_empty() => Ok((first, Provider::Google.label(), more)),
        Err(e) => Err(match google_error { Some(g) => format!("Google search failed: {g}; {e}"), None => e }),
    }
}

fn rank_engines(engines: &[Engine], objective: &str, queries: &[String], per_query: usize, recency: Option<Recency>, sites: &[String], first_page: bool) -> Result<Vec<Hit>, String> {
    let runs: Vec<(Engine, EngineRuns)> = std::thread::scope(|s| {
        let (objective, queries) = (&objective, &queries);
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
    let mut failures = vec![];
    let mut any_ok = false;
    for (engine, res) in runs {
        match res {
            Ok(mut engine_runs) => {
                any_ok = true;
                if !sites.is_empty() {
                    engine_runs.iter_mut().for_each(|run| run.retain(|h| on_site(&h.url, &sites)));
                }
                lists.extend(distinct_runs(engine_runs));
            }
            Err(e) => failures.push(format!("{}: {e}", engine.name())),
        }
    }
    if !any_ok {
        return Err(format!("Search failed ({})", failures.join("; ")));
    }
    let merged = merge_ranked(lists);
    if first_page && merged.is_empty() && !failures.is_empty() {
        return Err(format!("Search failed ({})", failures.join("; ")));
    }
    Ok(merged)
}

/// An engine's lists for the queries, each list once: an engine that
/// answers several queries with the same list (Bing does, when it reads
/// only their common first word) would otherwise count it once per query
/// and lift it above the other engines' answers.
fn distinct_runs(runs: Vec<Vec<Hit>>) -> Vec<Vec<Hit>> {
    let mut seen = HashSet::new();
    runs.into_iter().filter(|run| run.is_empty() || seen.insert(run.iter().map(|h| page_key(&h.url)).collect::<Vec<_>>())).collect()
}

/// One engine's results: a list per query (Parallel ranks all the queries
/// at once, so it answers with one). Some queries answering is enough;
/// only when every query fails is it an error.
fn engine_search(engine: Engine, objective: &str, queries: &[String], want: usize, recency: Option<Recency>) -> EngineRuns {
    if engine == Engine::Parallel {
        return parallel(objective, queries, recency).map(|hits| vec![hits]);
    }
    query_runs(queries, |q| match engine {
        Engine::Bing => bing(q, want, recency),
        Engine::Ddg => ddg(q, want, recency),
        Engine::Brave => brave(q, want, recency),
        Engine::Parallel => unreachable!(),
    })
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
///    https://example.com/page
///    2024-05-01, A sentence or two about the page.
/// ```
///
/// `skip`: how many results came before these (on earlier pages), so the
/// numbers carry on; `more`: the page to ask for next, when there may be one.
pub fn format_results(objective: &str, provider: &str, hits: &[Hit], skip: usize, more: Option<usize>) -> String {
    let mut out = if skip == 0 {
        format!("{} result{} for \"{}\" (via {provider}):\n", hits.len(), crate::plural(hits.len()), one_line(objective))
    } else {
        format!("Results {}-{} for \"{}\" (via {provider}):\n", skip + 1, skip + hits.len(), one_line(objective))
    };
    for (i, h) in hits.iter().enumerate() {
        out.push_str(&format!("\n{}. {}\n   {}\n", skip + i + 1, one_line(&h.title), h.url));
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
        out.push_str(&format!("For more results, call SEARCH again with page={page}. "));
    }
    out.push_str(FOOTER);
    out
}

/// A result list read back (for the transcript): (title, url, summary).
pub fn parse_results(text: &str) -> Option<Vec<(String, String, String)>> {
    if !text.trim_end().ends_with(FOOTER) {
        return None;
    }
    let mut hits = vec![];
    for block in text.split("\n\n").skip(1) {
        let mut lines = block.lines();
        let Some((n, title)) = lines.next().and_then(|l| l.split_once(". ")) else { continue };
        if n.parse::<usize>().is_err() {
            continue;
        }
        let Some(url) = lines.next().map(str::trim).filter(|u| u.starts_with("http")) else { continue };
        let summary = lines.map(str::trim).collect::<Vec<_>>().join(" ");
        hits.push((title.to_string(), url.to_string(), summary));
    }
    Some(hits)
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
                if h.summary.len() > e.hit.summary.len() {
                    e.hit.summary = h.summary.clone();
                }
                if e.hit.published.is_none() {
                    e.hit.published = h.published.clone();
                }
            } else {
                at.insert(key, order.len());
                order.push(Entry { hit: h.clone(), score: weight });
            }
        }
    }
    order.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    order.into_iter().map(|e| e.hit).collect()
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
    Some(Hit { url: url.to_string(), summary: summarize(text, &title), title, published: published.and_then(day) })
}

// ------------------------------------------------------------- engines

pub(super) fn serper_key() -> Option<String> {
    std::env::var("SERPER_API_KEY").ok().filter(|k| !k.trim().is_empty())
}

/// Shared by Google's web and image searches. Don't follow redirects with
/// the account's API key in a custom header.
pub(super) fn serper_call(kind: &str, body: Value, key: &str, timeout: Duration) -> Result<Value, String> {
    static CLIENT: std::sync::LazyLock<Result<reqwest::blocking::Client, reqwest::Error>> =
        std::sync::LazyLock::new(|| crate::api::client_builder().redirect(reqwest::redirect::Policy::none()).user_agent("oak/0.1").build());
    let resp = CLIENT.as_ref().map_err(|_| "couldn't start HTTP client")?
        .post(format!("https://google.serper.dev/{kind}"))
        .header("X-API-KEY", key.trim())
        .timeout(timeout)
        .json(&body)
        .send()
        .map_err(|e| if e.is_timeout() { "timed out".into() } else { e.to_string() })?;
    if !resp.status().is_success() {
        return Err(http_error(resp.status()));
    }
    resp.json().map_err(|e| if e.is_timeout() { "timed out".into() } else { "invalid JSON response".into() })
}

fn google_search(key: &str, queries: &[String], want: usize, recency: Option<Recency>, sites: &[String]) -> Result<(Vec<Hit>, bool), String> {
    // One request per query for the usual first page. Bound the wait
    // before falling back, even when a second Google page is requested.
    let start = Instant::now();
    let budget = Duration::from_secs(5);
    let runs = query_runs(queries, |query| {
        let request = |page| {
            let left = budget.checked_sub(start.elapsed()).filter(|d| !d.is_zero()).ok_or("timed out")?;
            let mut body = json!({"q": query, "page": page});
            if let Some(r) = recency {
                body["tbs"] = json!(format!("qdr:{}", r.ddg()));
            }
            serper_call("search", body, key, left).and_then(|v| parse_google(&v))
        };
        let mut hits = request(1)?;
        let more = hits.len() >= 10 && want <= 10;
        if want > 10 && !hits.is_empty() {
            hits.extend(request(2).unwrap_or_default());
        }
        let mut seen = HashSet::new();
        hits.retain(|h| (sites.is_empty() || on_site(&h.url, sites)) && seen.insert(page_key(&h.url)));
        hits.truncate(PER_ENGINE);
        Ok((hits, more))
    })?;
    let more = runs.iter().any(|(hits, more)| *more && !hits.is_empty());
    Ok((merge_ranked(runs.into_iter().map(|(hits, _)| hits).collect()), more))
}

fn parse_google(v: &Value) -> Result<Vec<Hit>, String> {
    let Some(rows) = v["organic"].as_array() else {
        return if v["searchParameters"].is_object() && v["organic"].is_null() { Ok(vec![]) } else { Err("unexpected search response".into()) };
    };
    Ok(rows.iter().filter_map(|r| {
        let url = r["link"].as_str()?.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) || url.contains(char::is_whitespace) {
            return None;
        }
        hit(url, r["title"].as_str(), r["snippet"].as_str().unwrap_or(""), r["date"].as_str())
    }).collect())
}

/// One client for every request Oak makes from search and images: a
/// clone shares its connection pool, so a search soon after another to
/// the same host skips the new connection and TLS handshake.
pub(super) fn client() -> reqwest::blocking::Client {
    static CLIENT: std::sync::LazyLock<reqwest::blocking::Client> =
        std::sync::LazyLock::new(|| crate::api::client_builder().timeout(TIMEOUT).user_agent("oak/0.1").build().unwrap_or_default());
    CLIENT.clone()
}

/// The browser-like client for the engines' HTML pages.
fn browser_client() -> reqwest::blocking::Client {
    static CLIENT: std::sync::LazyLock<reqwest::blocking::Client> =
        std::sync::LazyLock::new(|| crate::api::client_builder().timeout(TIMEOUT).user_agent(AGENT).build().unwrap_or_default());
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
/// posting `form` when given. Curl, not Oak's client, for engines that
/// turn a non-browser TLS handshake away (Brave does).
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

fn curl_get(url: &str) -> Result<(u16, String), String> {
    curl(url, AGENT, &[])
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

/// Reads one balanced `{...}` or `[...]` (JavaScript, with quoted strings
/// whose brackets and quotes do not count) and returns it with what
/// follows.
fn take_balanced(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut quote = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                quote = false;
            }
        } else {
            match b {
                b'"' => quote = true,
                b'{' | b'[' | b'(' => depth += 1,
                b'}' | b']' | b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some((&s[..i + 1], &s[i + 1..]));
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// A JavaScript string's value, from just after its opening quote, and
/// what follows its closing quote.
fn js_string(s: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &s[i + 1..])),
            '\\' => match chars.next()?.1 {
                'n' | 'r' | 't' => out.push(' '),
                'u' => {
                    let hex: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                    out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
                }
                'x' => {
                    let hex: String = chars.by_ref().take(2).map(|(_, c)| c).collect();
                    out.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// Skips one JavaScript value at the start of `s`; returns what follows.
fn skip_js_value(s: &str) -> &str {
    let t = s.trim_start();
    if let Some(rest) = t.strip_prefix('"') {
        return js_string(rest).map_or("", |(_, tail)| tail);
    }
    if t.starts_with('{') || t.starts_with('[') {
        return take_balanced(t).map_or("", |(_, tail)| tail);
    }
    match t.find(',') {
        Some(i) => &t[i..],
        None => "",
    }
}

/// Bing: its results page, ten to a query. The links there are Bing's own
/// click redirects, whose `u=a1<base64>` parameter is the real URL.
fn bing(query: &str, want: usize, recency: Option<Recency>) -> Result<Vec<Hit>, String> {
    if want == 0 {
        return Ok(vec![]);
    }
    let mut url = format!("https://www.bing.com/search?q={}", crate::web::percent(query));
    if let Some(r) = recency {
        url.push_str(&format!("&filters=ex1%3A%22{}%22", r.bing()));
    }
    let resp = browser_client()
        .get(&url)
        .header("Accept-Language", "en-US,en;q=0.9")
        .send()
        .map_err(|e| if e.is_timeout() { "timed out".to_string() } else { e.to_string() })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(http_error(status));
    }
    let html = resp.text().map_err(|e| e.to_string())?;
    let mut hits = parse_bing(&html);
    hits.truncate(want);
    Ok(hits)
}

fn parse_bing(html: &str) -> Vec<Hit> {
    let mut out = vec![];
    for block in html.split("<li class=\"b_algo").skip(1) {
        let Some(h2_start) = block.find("<h2") else { continue };
        let rest = &block[h2_start..];
        let Some(h2_end) = rest.find("</h2>") else { continue };
        let h2 = &rest[..h2_end];
        let Some(a_start) = h2.find("<a") else { continue };
        let a_tag = &h2[a_start..];
        let Some(gt) = tag_gt(a_tag) else { continue };
        let Some(href) = attr(&a_tag[..=gt], "href") else { continue };
        let Some(url) = bing_url(&href) else { continue };
        let title = strip_tags(&a_tag[gt + 1..]);
        let snippet = bing_snippet(block);
        if let Some(h) = hit(&url, Some(&title), &snippet, None) {
            out.push(h);
        }
    }
    out
}

/// Bing's snippet for a result: the paragraph with the line-clamp class.
fn bing_snippet(block: &str) -> String {
    for marker in ["class=\"b_lineclamp", "class=\"b_caption", "class=\"b_snippet"] {
        if let Some(at) = block.find(marker) {
            let rest = &block[at..];
            if let Some(gt) = rest.find('>') {
                let text = &rest[gt + 1..];
                let end = text.find("</p>").or_else(|| text.find("</div>")).unwrap_or(text.len().min(2000));
                // The line-clamp paragraph can end with Bing's "…Read more" link text.
                let mut s = strip_tags(&text[..end]);
                if let Some(t) = s.strip_suffix("Read more") {
                    s = t.trim_end_matches([' ', '…', '.', '·']).to_string();
                }
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    String::new()
}

/// The real URL of a Bing result link: the `u=a1<base64url>` parameter of
/// its click redirect, or the link itself when it goes straight there.
fn bing_url(href: &str) -> Option<String> {
    if !href.contains("bing.com/ck/a") {
        return href.starts_with("http").then_some(href.to_string());
    }
    let query = href.split_once('?')?.1;
    let value = query.split('&').find_map(|p| p.strip_prefix("u="))?;
    let b64 = value.strip_prefix("a1").unwrap_or(value).trim_end_matches('=');
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(b64.as_bytes()).ok()?;
    let url = String::from_utf8_lossy(&bytes).into_owned();
    url.starts_with("http").then_some(url)
}

/// DuckDuckGo: its HTML endpoint, which wants a POST (a GET gets a
/// challenge), from a text browser (see TEXT_AGENT). Ten results a page;
/// the second is what the first page's Next form posts (its `s=10` alone
/// gets the first page again, or a 403), and asking for a third gets a
/// challenge, so two are its most.
fn ddg(query: &str, want: usize, recency: Option<Recency>) -> Result<Vec<Hit>, String> {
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

struct RawBrave {
    title: String,
    url: String,
    description: String,
    age: Option<String>,
}

/// Brave: its results page carries the results as a JavaScript object
/// (`web:{type:"search",results:[...]}`); each link there is a `/go/v1/`
/// redirect whose page states the destination. Brave answers curl, not
/// Oak's own client, so the page and the redirects are fetched with curl.
fn brave(query: &str, want: usize, recency: Option<Recency>) -> Result<Vec<Hit>, String> {
    if want == 0 {
        return Ok(vec![]);
    }
    let mut url = format!("https://search.brave.com/search?q={}", crate::web::percent(query));
    if let Some(r) = recency {
        url.push_str(&format!("&tf={}", r.brave()));
    }
    let (status, html) = curl_get(&url)?;
    if status == 429 {
        return Err("rate limited".into());
    }
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    if html.contains("<title>Captcha") {
        return Err("captcha".into());
    }
    let raw = parse_brave(&html);
    if raw.is_empty() {
        return Ok(vec![]);
    }
    let take = want.min(raw.len());
    let urls: Vec<Option<String>> = std::thread::scope(|s| {
        let jobs: Vec<_> = raw[..take].iter().map(|r| s.spawn(move || brave_target(&r.url))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(None)).collect()
    });
    let mut out = vec![];
    for (r, url) in raw.into_iter().zip(urls) {
        let Some(url) = url else { continue };
        if let Some(h) = hit(&url, Some(&r.title), &r.description, r.age.as_deref()) {
            out.push(h);
        }
    }
    Ok(out)
}

/// The page a Brave result link goes to: a direct URL, or the destination
/// named on Brave's `/go/v1/` redirect page.
fn brave_target(url: &str) -> Option<String> {
    if url.starts_with("http://") || url.starts_with("https://") {
        return Some(url.to_string());
    }
    if !url.starts_with("/go/") {
        return None;
    }
    let (status, html) = curl_get(&format!("https://search.brave.com{url}")).ok()?;
    if !(200..300).contains(&status) {
        return None;
    }
    let at = html.find("class=\"destination")?;
    let tag_start = html[..at].rfind("<a")?;
    let gt = tag_start + html[tag_start..].find('>')?;
    let href = attr(&html[tag_start..=gt], "href")?;
    href.starts_with("http").then_some(href)
}

/// The web results in Brave's page.
fn parse_brave(html: &str) -> Vec<RawBrave> {
    let mut out = vec![];
    let Some(web) = html.find("web:{type:\"search\"") else { return out };
    let rest = &html[web..];
    let Some(at) = rest.find("results:[") else { return out };
    let mut s = &rest[at + "results:[".len()..];
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if !s.starts_with('{') {
            break;
        }
        let Some((obj, tail)) = take_balanced(s) else { break };
        if let Some(r) = parse_brave_result(obj) {
            out.push(r);
        }
        s = tail;
    }
    out
}

/// One object of Brave's `web.results` array: its top-level string fields,
/// skipping the nested objects (`profile`, `deep_results`, …).
fn parse_brave_result(obj: &str) -> Option<RawBrave> {
    let inner = obj.strip_prefix('{')?.strip_suffix('}')?;
    let (mut title, mut url, mut description, mut age) = (None, None, String::new(), None);
    let mut s = inner;
    loop {
        s = s.trim_start_matches(|c: char| c.is_whitespace() || c == ',');
        if s.is_empty() {
            break;
        }
        let Some(colon) = s.find(':') else { break };
        let key = &s[..colon];
        let value = s[colon + 1..].trim_start();
        let (text, tail): (Option<String>, &str) = if let Some(rest) = value.strip_prefix('"') {
            match js_string(rest) {
                Some((v, after)) => (Some(v), after),
                None => break,
            }
        } else {
            (None, skip_js_value(value))
        };
        match key.trim() {
            "title" => title = text,
            "url" => url = text,
            "description" => description = text.map(|t| strip_tags(&t)).unwrap_or_default(),
            "page_age" => age = text,
            _ => {}
        }
        s = tail;
        if !s.trim_start().starts_with(',') {
            break;
        }
    }
    let (title, url) = (title?, url?);
    Some(RawBrave { title: strip_tags(&title), url, description, age })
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
        return Err(e["message"].as_str().unwrap_or("unknown error").to_string());
    }
    let result = msg["result"].clone();
    if result["isError"].as_bool() == Some(true) {
        return Err(brief(&mcp_text(&result)));
    }
    Ok(result)
}

/// A provider's error as one short line: its first line only. The rest is
/// the provider's advice to whoever reads it (sign up here, tell the user
/// this, stop the task), which is not for the model to act on.
fn brief(error: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn h(url: &str) -> Hit {
        Hit { url: url.into(), title: url.into(), summary: String::new(), published: None }
    }

    #[test]
    fn summaries_are_short_prose() {
        // Parallel's excerpts: navigation, headings and code around prose.
        let ex = "Skip to main content ## ClientBuilder\nreqwest :: blocking\n\nStruct Client Builder Copy item path\n\nSource\npub struct ClientBuilder {  /* private fields */  }\nAvailable on non-WebAssembly and crate feature blocking only. Expand description\nA [`ClientBuilder`](struct.ClientBuilder.html) can be used to create a `Client` with custom configuration.\n\n```\nlet c = 1;\n```\n";
        let s = summarize(ex, "ClientBuilder in reqwest::blocking");
        assert_eq!(s, "A ClientBuilder can be used to create a Client with custom configuration.");
        // Long text is cut at a word.
        let long = "This sentence keeps going and going with plenty of words in it. ".repeat(30);
        let s = summarize(&long, "");
        assert!(s.len() <= SUMMARY_CHARS + 3 && s.ends_with('…') && !s.contains("  "), "{s}");
        // Escapes, emphasis and images; names with underscores stay.
        assert_eq!(plain("**Bold** use connect\\_timeout and snake_case ![img](x.png) [...] [docs](https://x)"), "Bold use connect_timeout and snake_case docs");
        // Nothing but a menu: the menu, rather than nothing.
        assert_eq!(summarize("Home\nDocs\nBlog", "t"), "Home Docs Blog");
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

    #[test]
    fn an_engine_repeating_one_list_counts_it_once() {
        let same = vec![h("https://a.com/"), h("https://b.com/")];
        let other = vec![h("https://c.com/")];
        let runs = distinct_runs(vec![same.clone(), same.clone(), other.clone(), vec![h("https://www.a.com"), h("https://b.com/?utm_source=x")]]);
        assert_eq!(runs, [same, other]);
    }

    #[test]
    fn engines_parse() {
        let bing = r#"<ol id="b_results"><li class="b_algo" data-id iid=SERP.1><div class="b_tpcn"><a class="tilk" href="https://www.bing.com/ck/a?!&&p=x&amp;u=a1aHR0cHM6Ly9ydXN0LWxhbmcub3JnLw&amp;ntb=1"></a></div><h2><a target="_blank" href="https://www.bing.com/ck/a?!&&p=x&amp;u=a1aHR0cHM6Ly9ydXN0LWxhbmcub3JnLw&amp;ntb=1"><strong>Rust Programming Language</strong></a></h2><div class="b_caption"><p class="b_lineclamp2" data-rslinkclamp-iid="">A language empowering everyone to build reliable software.</p></div></li></ol>"#;
        let got = parse_bing(bing);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].url, "https://rust-lang.org/");
        assert_eq!(got[0].title, "Rust Programming Language");
        assert_eq!(got[0].summary, "A language empowering everyone to build reliable software.");
        assert_eq!(bing_url("https://www.bing.com/ck/a?!&&p=x&u=a1aHR0cHM6Ly9ydXN0LWxhbmcub3JnLw&ntb=1").as_deref(), Some("https://rust-lang.org/"));
        assert_eq!(bing_url("https://x.example/page").as_deref(), Some("https://x.example/page"));

        let ddg = r#"<div class="result"><h2 class="result__title"><a rel="nofollow" class="result__a" href="https://docs.rs/x">X - <b>Rust</b></a></h2><a class="result__snippet" href="https://docs.rs/x">Sets a <b>timeout</b> for the whole request.</a></div><div class="result"><h2 class="result__title"><a rel="nofollow" class="result__a" href="//two.example/a">Two</a></h2><a class="result__snippet" href="//two.example/a">Second result here.</a></div>"#;
        let got = parse_ddg(ddg);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].url.as_str(), got[0].title.as_str(), got[0].summary.as_str()), ("https://docs.rs/x", "X - Rust", "Sets a timeout for the whole request."));
        assert_eq!(got[1].url, "https://two.example/a");

        let brave = r#"<script>window.__data={mixed:{type:"mixed"},web:{type:"search",choice:void 0,results:[{title:"Page One",url:"/go/v1/abc",full_title:void 0,description:"<strong>First</strong> page &#x27;quoted&#x27;",page_age:"2024-03-05T10:00:00.000Z",profile:{name:"X",long_name:"x.example"},deep_results:{buttons:[{type:"button_result",title:"History",url:"https://x.example/h"}]}},{title:"Second",url:"https://two.example/",description:"Short.",page_age:void 0}]},ads:void 0}</script>"#;
        let got = parse_brave(brave);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].title.as_str(), got[0].url.as_str(), got[0].description.as_str()), ("Page One", "/go/v1/abc", "First page 'quoted'"));
        assert_eq!(got[0].age.as_deref(), Some("2024-03-05T10:00:00.000Z"));
        assert_eq!((got[1].title.as_str(), got[1].url.as_str(), got[1].age.is_none()), ("Second", "https://two.example/", true));

        let par = json!({"structuredContent": {"results": [{"url": "https://p.example", "title": "P", "publish_date": null, "excerpts": ["## P\nA page about the thing, with enough words to read as a sentence."]}]}});
        assert_eq!(parse_parallel(&par)[0].summary, "A page about the thing, with enough words to read as a sentence.");
    }

    /// DuckDuckGo's second page is its Next form's fields, `vqd` and all;
    /// the last page has no Next form.
    #[test]
    fn ddg_next_page_posts_the_next_form() {
        let page = r#"<div class="nav-link"><form action="/html/" method="post"><input type="submit" class='btn btn--alt' value="Next" />
            <input type="hidden" name="q" value="reqwest &amp; timeout" /><input type="hidden" name="s" value="10" /><input type="hidden" name="nextParams" value="" />
            <input type="hidden" name="dc" value="11" /><input type="hidden" name="vqd" value="4-1468908" /><input name="kl" value="wt-wt" type="hidden" /></form></div>
            <form action="/html/" method="post"><input type="hidden" name="q" value="other" /></form>"#;
        let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(ddg_next(page).unwrap(), [kv("q", "reqwest & timeout"), kv("s", "10"), kv("nextParams", ""), kv("dc", "11"), kv("vqd", "4-1468908"), kv("kl", "wt-wt")]);
        assert!(ddg_next(r#"<form action="/html/" method="post"><input type="hidden" name="q" value="x" /></form>"#).is_none());
        // Not a browser's agent: DuckDuckGo answers curl as Chrome with its anomaly page.
        assert!(!TEXT_AGENT.contains("Mozilla"));
    }

    /// DuckDuckGo for real, two pages: `cargo test live_ddg -- --ignored`.
    #[test]
    #[ignore = "searches DuckDuckGo"]
    fn live_ddg() {
        let hits = ddg("reqwest blocking client timeout", 20, None).unwrap();
        assert!(hits.len() > 10, "{} hits: {hits:?}", hits.len());
        assert!(hits.iter().any(|h| h.url.contains("docs.rs")), "{hits:?}");
    }

    #[test]
    fn provider_names_parse() {
        assert_eq!(Provider::parse(""), Some(Provider::Auto));
        assert_eq!(Provider::parse("auto"), Some(Provider::Auto));
        assert_eq!(Provider::parse("meta-search"), Some(Provider::MetaSearch));
        assert_eq!(Provider::parse("DDG"), Some(Provider::Ddg));
        assert_eq!(Provider::parse("duckduckgo"), Some(Provider::Ddg));
        assert_eq!(Provider::parse("bing"), Some(Provider::Bing));
        assert_eq!(Provider::parse("parallel"), Some(Provider::Parallel));
        assert_eq!(Provider::parse("brave"), Some(Provider::Brave));
        assert_eq!(Provider::parse("google"), Some(Provider::Google));
        assert!(search(&json!({"objective": "x", "queries": ["x"], "provider": "unknown"})).unwrap_err().contains("Unknown provider"));
        assert!(search(&json!({"objective": "x", "queries": ["x"], "recency": "fortnight"})).unwrap_err().contains("Unknown recency"));
    }

    #[test]
    fn google_organic_and_auto_fallback() {
        let google = parse_google(&json!({
            "organic": [
                {"link": "https://z.example/", "title": "First", "snippet": "A useful description.", "date": "2026-12-01"},
                {"link": "https://a.example/", "title": "Second"},
                {"link": "javascript:alert(1)", "title": "Invalid"}
            ],
            "ads": [{"link": "https://ad.example/"}]
        })).unwrap();
        assert_eq!(google.iter().map(|h| h.title.as_str()).collect::<Vec<_>>(), ["First", "Second"]);
        assert_eq!(google[0].summary, "A useful description.");
        assert_eq!(google[0].published.as_deref(), Some("2026-12-01"));
        assert!(parse_google(&json!({"message": "error"})).is_err());
        assert!(parse_google(&json!({"searchParameters": {"q": "x"}})).unwrap().is_empty());

        let meta = vec![hit("https://z.example?utm_medium=test", None, "", None).unwrap(), hit("https://b.example/", None, "", None).unwrap()];
        let (ranked, via, _) = search_ranked(Provider::Auto, 3, Some("key"), |_| Ok((google.clone(), false)), || Ok(meta.clone())).unwrap();
        assert_eq!(via, "Google + meta-search");
        assert_eq!(&ranked[..2], google.as_slice());
        assert_eq!(ranked[2].url, "https://b.example/");
        let (ranked, via, more) = search_ranked(Provider::Auto, 2, Some("key"), |_| Ok((google.clone(), true)), || panic!("Google filled the page")).unwrap();
        assert_eq!((ranked, via, more), (google.clone(), "Google", true));
        let (_, via, _) = search_ranked(Provider::Auto, 2, Some("key"), |_| Err("HTTP 429".into()), || Ok(meta.clone())).unwrap();
        assert_eq!(via, "meta-search");
        let (_, via, _) = search_ranked(Provider::Auto, 2, None, |_| panic!("no API key"), || Ok(meta)).unwrap();
        assert_eq!(via, "meta-search");
        assert!(search_ranked(Provider::Google, 2, None, |_| panic!("no API key"), || panic!("no fallback")).unwrap_err().contains("SERPER_API_KEY"));
        assert!(search_ranked(Provider::Google, 2, Some("key"), |_| Err("timed out".into()), || panic!("no fallback")).unwrap_err().contains("timed out"));
    }

    #[test]
    fn recency_maps_per_engine() {
        assert_eq!((Recency::Day.ddg(), Recency::Week.ddg(), Recency::Month.ddg(), Recency::Year.ddg()), ("d", "w", "m", "y"));
        assert_eq!((Recency::Day.brave(), Recency::Week.brave(), Recency::Month.brave(), Recency::Year.brave()), ("pd", "pw", "pm", "py"));
        assert_eq!((Recency::Day.bing(), Recency::Week.bing(), Recency::Month.bing()), ("ez1".into(), "ez2".into(), "ez3".into()));
        let year = Recency::Year.bing();
        assert!(year.starts_with("ez5_") && year.split('_').count() == 3, "{year}");
        assert!(Recency::parse("Week") == Some(Recency::Week) && Recency::parse("24h") == Some(Recency::Day) && Recency::parse("all").is_none());
    }

    #[test]
    #[ignore = "requires a Serper account and uses a search credit"]
    fn live_google_search() {
        assert!(serper_key().is_some(), "set SERPER_API_KEY in the environment");
        let result = search(&json!({"queries": ["Rust programming language official book"], "provider": "google"})).unwrap();
        assert!(result.contains("(via Google)") && result.contains("doc.rust-lang.org/book"), "{result}");
    }

    /// Each keyless engine, for real: `cargo test live_search -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_search() {
        let queries = vec!["reqwest blocking client timeout".to_string(), "reqwest ClientBuilder timeout".to_string()];
        for p in [Provider::Bing, Provider::Ddg, Provider::Parallel, Provider::Brave, Provider::MetaSearch] {
            let input = json!({"objective": "How to set a timeout on a reqwest blocking client", "queries": queries, "provider": p.label()});
            match search(&input) {
                Ok(text) => println!("===== {} =====\n{text}\n[{} chars]\n", p.label(), text.len()),
                Err(e) => println!("===== {} ===== ERROR: {e}\n", p.label()),
            }
        }
        // A second page, a recency filter and queries kept to a site.
        for input in [
            json!({"objective": "rust news", "queries": ["rust programming language"], "recency": "week", "max_results": 5}),
            json!({"objective": "reqwest timeout", "queries": ["site:docs.rs reqwest timeout"], "max_results": 5}),
            json!({"objective": "reqwest timeout", "queries": ["reqwest blocking timeout"], "max_results": 5, "page": 2}),
        ] {
            println!("{}\n", search(&input).unwrap_or_else(|e| e));
        }
    }

    #[test]
    fn results_round_trip() {
        let hits = vec![
            Hit { url: "https://a.example/x".into(), title: "A\ntitle".into(), summary: "About A.".into(), published: Some("2024-01-02".into()) },
            Hit { url: "https://b.example".into(), title: "B".into(), summary: String::new(), published: None },
        ];
        let text = format_results("find things", "Brave", &hits, 0, None);
        assert!(text.starts_with("2 results for \"find things\" (via Brave):\n\n1. A title\n   https://a.example/x\n   2024-01-02, About A.\n\n2. B\n"), "{text}");
        assert_eq!(
            parse_results(&text).unwrap(),
            [("A title".to_string(), "https://a.example/x".to_string(), "2024-01-02, About A.".to_string()), ("B".into(), "https://b.example".into(), String::new())]
        );
        assert!(parse_results("No search results found.").is_none());
        // A later page: the numbers carry on, and the footer says how to read on.
        let text = format_results("find things", "Parallel", &hits, 10, Some(3));
        assert!(text.starts_with("Results 11-12 for \"find things\" (via Parallel):\n\n11. A title\n"), "{text}");
        assert!(text.ends_with(&format!("\n\nFor more results, call SEARCH again with page=3. {FOOTER}")), "{text}");
        assert_eq!(parse_results(&text).unwrap().len(), 2);
    }

    #[test]
    fn site_queries_keep_to_their_sites() {
        let q = |s: &str| s.to_string();
        assert_eq!(sites(&[q("site:docs.rs reqwest timeout"), q("timeout site:www.GitHub.com/seanmonstar")]), ["docs.rs", "github.com"]);
        // One query without a site: nothing is filtered.
        assert!(sites(&[q("site:docs.rs reqwest"), q("reqwest timeout")]).is_empty());
        let s = vec![q("docs.rs"), q("github.com")];
        assert!(on_site("https://docs.rs/reqwest", &s) && on_site("http://gist.github.com:443/x", &s));
        assert!(!on_site("https://notgithub.com/x", &s) && !on_site("https://example.com/docs.rs", &s));
    }
}
