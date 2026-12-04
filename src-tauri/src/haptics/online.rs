//! Looking for scripts online, by the video's title:
//! - FapTap's public search finds videos with a script; the script itself needs the user's own
//!   FapTap sign-in, so this only finds and points.
//! - EroScripts (a Discourse forum) shows its script categories only to members, so it is
//!   searched only while the user is signed in to it in the app's browser, with that sign-in.
//!   Its topics are pages where the user downloads the script.
//!
//! Off unless the user turns it on: every lookup tells these sites a title. See "Online lookup"
//! in `docs/plans/2026-12-04-device-sync.md`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use slate_core::matching;

/// A video on a script site whose title fits.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Found {
    pub site: &'static str,
    pub title: String,
    /// Its page on the site, where the user signs in and downloads the script.
    pub url: String,
    pub actions: u64,
    pub duration_ms: u64,
    pub score: f64,
}

#[derive(Deserialize)]
struct Answer {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    #[serde(default)]
    videos: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    name: String,
    #[serde(default)]
    duration: f64,
    script: Option<ScriptInfo>,
}

#[derive(Deserialize)]
struct ScriptInfo {
    total_actions: Option<u64>,
}

/// The matches in FapTap's answer that fit `title`, best first, five at most.
pub fn parse_faptap(json: &str, title: &str) -> Vec<Found> {
    let Ok(answer) = serde_json::from_str::<Answer>(json) else { return Vec::new() };
    let wanted = matching::words(title);
    let mut found: Vec<Found> = answer
        .data
        .videos
        .into_iter()
        .filter(|item| item.id.chars().all(|c| c.is_ascii_digit()) && !item.id.is_empty())
        .filter_map(|item| {
            let actions = item.script.as_ref().and_then(|s| s.total_actions).unwrap_or(0);
            let score = matching::score(&matching::words(&item.name), &wanted);
            (actions > 0 && score >= matching::GOOD_ENOUGH).then(|| Found {
                site: "FapTap",
                url: format!("https://faptap.net/v/{}", item.id),
                title: item.name,
                actions,
                duration_ms: (item.duration.max(0.0) * 1000.0) as u64,
                score,
            })
        })
        .collect();
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found.truncate(5);
    found
}

/// EroScripts' address. Its sign-in cookies are the ones the browser holds for it.
pub const EROSCRIPTS: &str = "https://discuss.eroscripts.com/";

/// True if `cookie` (a Cookie header for EroScripts) carries a Discourse sign-in.
pub fn signed_in(cookie: &str) -> bool {
    cookie.split("; ").any(|pair| pair.strip_prefix("_t=").is_some_and(|token| !token.is_empty()))
}

/// The user's EroScripts sign-in, as the browser would send it.
#[derive(Clone, Debug, PartialEq)]
pub struct EroSession {
    pub cookie: String,
    pub agent: Option<String>,
}

#[derive(Deserialize)]
struct Site {
    #[serde(default)]
    categories: Vec<Category>,
}

#[derive(Deserialize)]
struct Category {
    id: u64,
    #[serde(default)]
    slug: String,
    #[serde(default)]
    name: String,
    parent_category_id: Option<u64>,
}

/// The forum's categories that hold scripts, from its `site.json`: those named for scripts, and
/// theirs, but not reviews of scripts or requests for them.
pub fn script_categories(site_json: &str) -> ScriptCategories {
    let Ok(site) = serde_json::from_str::<Site>(site_json) else { return ScriptCategories::default() };
    let text = |c: &Category| format!("{} {}", c.slug, c.name).to_lowercase();
    let unwanted = |c: &Category| {
        let t = text(c);
        t.contains("review") || t.contains("request")
    };
    let mut ids: HashSet<u64> = site.categories.iter().filter(|c| text(c).contains("script") && !unwanted(c)).map(|c| c.id).collect();
    let mut top: Vec<String> = site
        .categories
        .iter()
        .filter(|c| ids.contains(&c.id) && !c.parent_category_id.is_some_and(|p| ids.contains(&p)) && is_slug(&c.slug))
        .map(|c| c.slug.clone())
        .collect();
    top.sort();
    let children: Vec<u64> = site
        .categories
        .iter()
        .filter(|c| c.parent_category_id.is_some_and(|p| ids.contains(&p)) && !unwanted(c))
        .map(|c| c.id)
        .collect();
    ids.extend(children);
    ScriptCategories { ids, top }
}

/// The forum's script categories: their ids, and the slugs of the top ones, which a search can
/// be limited to (`#slug` takes in its subcategories).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptCategories {
    pub ids: HashSet<u64>,
    pub top: Vec<String>,
}

/// The searches tried on EroScripts for `title`, narrowest first. The forum wants every word
/// of a search, so a long title rarely finds anything; fewer words find more, and the scoring
/// keeps only what fits. `thorough` adds pairs of neighbouring words, which find a scene by
/// its performer's name ("lana rhoades") when the title's other words are not in the topic.
pub fn ero_queries(title: &str, thorough: bool) -> Vec<String> {
    let all = matching::query(title, 6);
    let words: Vec<&str> = all.split(' ').filter(|w| !w.is_empty()).collect();
    if words.len() < 2 {
        return Vec::new();
    }
    let mut queries = vec![words[..words.len().min(5)].join(" "), words[..words.len().min(3)].join(" ")];
    if thorough {
        queries.extend(words.windows(2).map(|pair| pair.join(" ")));
    }
    let mut seen = HashSet::new();
    queries.retain(|q| seen.insert(q.clone()));
    queries
}

#[derive(Deserialize)]
struct TopicPage {
    post_stream: PostStream,
}

#[derive(Deserialize)]
struct PostStream {
    #[serde(default)]
    posts: Vec<Post>,
}

#[derive(Deserialize)]
struct Post {
    #[serde(default)]
    cooked: String,
}

/// The `.funscript` files attached in a topic (its `.json`), first post first, as addresses on
/// the forum and names. Links to other sites are left out.
pub fn script_links(topic_json: &str) -> Vec<(String, String)> {
    let Ok(page) = serde_json::from_str::<TopicPage>(topic_json) else { return Vec::new() };
    let mut links: Vec<(String, String)> = Vec::new();
    for post in &page.post_stream.posts {
        let mut rest = post.cooked.as_str();
        while let Some(at) = rest.find("href=\"") {
            rest = &rest[at + 6..];
            let Some(end) = rest.find('"') else { break };
            let href = rest[..end].replace("&amp;", "&");
            rest = &rest[end..];
            let path = href.split(['?', '#']).next().unwrap_or("");
            if !path.to_ascii_lowercase().ends_with(".funscript") {
                continue;
            }
            let url = match href.strip_prefix('/') {
                Some(local) if !local.starts_with('/') => format!("{EROSCRIPTS}{local}"),
                Some(_) => continue,
                None if href.starts_with(EROSCRIPTS) => href.clone(),
                None => continue,
            };
            // The link's own text is the file's name; failing that, the address's last part.
            let text = rest.find('>').and_then(|gt| rest[gt + 1..].find("</a>").map(|e| without_tags(&rest[gt + 1..gt + 1 + e])));
            let name = match text {
                Some(text) if text.to_ascii_lowercase().ends_with(".funscript") => text,
                _ => path.rsplit('/').next().unwrap_or("script.funscript").to_string(),
            };
            if !links.iter().any(|(known, _)| *known == url) {
                links.push((url, name));
            }
        }
    }
    links
}

fn without_tags(html: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").trim().to_string()
}

/// Extra axes of a multi-axis script (`scene.roll.funscript`): the stroke is the main one.
fn is_extra_axis(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".funscript").unwrap_or(&lower);
    ["roll", "pitch", "twist", "surge", "sway", "suck", "valve", "lube", "vib", "vibe", "l1", "l2", "r0", "r1", "r2", "a1", "a2", "v0", "v1"]
        .iter()
        .any(|axis| stem.ends_with(&format!(".{axis}")))
}

/// Which of a topic's scripts fits a video titled `title`: the main axis, the best name.
pub fn pick_script<'a>(links: &'a [(String, String)], title: &str) -> Option<&'a (String, String)> {
    let main: Vec<&(String, String)> = links.iter().filter(|(_, name)| !is_extra_axis(name)).collect();
    let pool = if main.is_empty() { links.iter().collect() } else { main };
    let wanted = matching::words(title);
    let mut best: Option<(&(String, String), f64)> = None;
    for link in pool {
        let score = matching::score(&matching::words(&link.1), &wanted);
        if best.is_none_or(|(_, top)| score > top) {
            best = Some((link, score));
        }
    }
    best.map(|(link, _)| link)
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    topics: Vec<Topic>,
}

#[derive(Deserialize)]
struct Topic {
    id: u64,
    title: String,
    #[serde(default)]
    slug: String,
    category_id: Option<u64>,
}

/// The topics in EroScripts' search answer that are in `categories` and fit `title`, best
/// first, five at most. The forum does not say how many moves a script has: `actions` is 0.
pub fn parse_eroscripts(json: &str, title: &str, categories: &HashSet<u64>) -> Vec<Found> {
    let Ok(search) = serde_json::from_str::<Search>(json) else { return Vec::new() };
    let wanted = matching::words(title);
    let mut found: Vec<Found> = search
        .topics
        .into_iter()
        .filter(|topic| topic.category_id.is_some_and(|c| categories.contains(&c)))
        .filter_map(|topic| {
            let score = matching::score(&matching::words(&topic.title), &wanted);
            let slug = if is_slug(&topic.slug) { topic.slug } else { "topic".to_string() };
            (score >= matching::GOOD_ENOUGH).then(|| Found {
                site: "EroScripts",
                url: format!("{EROSCRIPTS}t/{slug}/{}", topic.id),
                title: topic.title,
                actions: 0,
                duration_ms: 0,
                score,
            })
        })
        .collect();
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found.truncate(5);
    found
}

fn is_slug(slug: &str) -> bool {
    !slug.is_empty() && slug.len() <= 200 && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// True if `url` is an EroScripts topic, the way `parse_eroscripts` writes one.
pub fn is_eroscripts_topic(url: &str) -> bool {
    let Some(rest) = url.strip_prefix(EROSCRIPTS).and_then(|r| r.strip_prefix("t/")) else { return false };
    let mut parts = rest.split('/');
    matches!((parts.next(), parts.next(), parts.next()), (Some(slug), Some(id), None)
        if is_slug(slug) && !id.is_empty() && id.len() <= 12 && id.chars().all(|c| c.is_ascii_digit()))
}

/// True if `url` is a FapTap video page, the way `parse_faptap` writes one.
pub fn is_faptap_video(url: &str) -> bool {
    url.strip_prefix("https://faptap.net/v/").is_some_and(|id| !id.is_empty() && id.len() <= 20 && id.chars().all(|c| c.is_ascii_digit()))
}

/// FapTap's search address.
const FAPTAP: &str = "https://faptap.net/api/videos";
/// At most this many requests to FapTap at once, across every lookup.
const FAPTAP_AT_ONCE: usize = 4;
/// The least time between two requests to EroScripts, whose forum limits how often a member
/// may search: one at a time, and slower for a while each time it says "too many".
const ERO_GAP: Duration = Duration::from_millis(1000);
const ERO_GAP_MAX: Duration = Duration::from_secs(10);
/// What `get` says when a site answers 429, too many requests.
const TOO_MANY: &str = "too many requests";
/// How long the browser's EroScripts sign-in is taken as read, before reading it again.
const SESSION_FOR: Duration = Duration::from_secs(60);
/// The most of an answer read.
const MAX_ANSWER: u64 = 4 * 1024 * 1024;
/// The most of a script read: long scenes with many moves run to a few megabytes.
const MAX_SCRIPT: u64 = 16 * 1024 * 1024;

#[derive(Default)]
pub struct Online {
    /// Answers by search, for this session.
    cache: Mutex<HashMap<String, Arc<Vec<Found>>>>,
    /// Requests to FapTap under way.
    faptap_slots: Slots,
    /// When the last request went out to EroScripts; held while one is under way, so they go
    /// one at a time, and the gap kept between them now (at least `ERO_GAP`).
    ero_gate: Mutex<Option<Instant>>,
    ero_wait: Mutex<Duration>,
    /// EroScripts' script categories, as seen with the sign-in cookie they were read with.
    ero_categories: Mutex<Option<(String, Arc<ScriptCategories>)>>,
    /// What the last EroScripts lookup did, for settings to show.
    ero_note: Mutex<Option<String>>,
    /// The browser's EroScripts sign-in, and when it was read.
    ero_session: Mutex<Option<(Instant, Option<EroSession>)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// A limit on how many requests to one site run at once.
#[derive(Default)]
struct Slots {
    busy: Mutex<usize>,
    freed: Condvar,
}

impl Slots {
    fn run<T>(&self, max: usize, work: impl FnOnce() -> T) -> T {
        {
            let mut busy = lock(&self.busy);
            while *busy >= max {
                busy = self.freed.wait(busy).unwrap_or_else(|p| p.into_inner());
            }
            *busy += 1;
        }
        let out = work();
        *lock(&self.busy) -= 1;
        self.freed.notify_one();
        out
    }
}

/// The searches tried on FapTap for `title`: the title's first eight words, and when
/// `thorough` the narrower ones EroScripts gets too. They run side by side.
pub fn faptap_queries(title: &str, thorough: bool) -> Vec<String> {
    let mut queries = vec![matching::query(title, 8)];
    if thorough {
        queries.extend(ero_queries(title, true));
    }
    let mut seen = HashSet::new();
    queries.retain(|q| q.split(' ').count() >= 2 && seen.insert(q.clone()));
    queries
}

/// Waits for `gate`'s gap, runs `ask`, and notes when.
fn gated<T>(gate: &Mutex<Option<Instant>>, gap: Duration, ask: impl FnOnce() -> T) -> T {
    let mut gate = lock(gate);
    if let Some(wait) = gate.and_then(|last| gap.checked_sub(last.elapsed())) {
        thread::sleep(wait);
    }
    let result = ask();
    *gate = Some(Instant::now());
    result
}

fn cache_key(query: &str, ero: bool, thorough: bool) -> String {
    format!("{}{}:{query}", if ero { "e" } else { "f" }, if thorough { "t" } else { "q" })
}

impl Online {
    pub fn clear(&self) {
        lock(&self.cache).clear();
        *lock(&self.ero_categories) = None;
        *lock(&self.ero_session) = None;
        *lock(&self.ero_note) = None;
    }

    /// What the last EroScripts lookup did, if one was made.
    pub fn eroscripts_note(&self) -> Option<String> {
        lock(&self.ero_note).clone()
    }

    pub fn note_eroscripts(&self, note: String) {
        *lock(&self.ero_note) = Some(note);
    }

    /// The EroScripts sign-in, read with `read` at most once a minute.
    pub fn session(&self, read: impl FnOnce() -> Option<EroSession>) -> Option<EroSession> {
        let mut slot = lock(&self.ero_session);
        if let Some((at, session)) = slot.as_ref() {
            if at.elapsed() < SESSION_FOR {
                return session.clone();
            }
        }
        let session = read();
        *slot = Some((Instant::now(), session.clone()));
        session
    }

    /// Scripts online for a video titled `title`, through the app's proxy at `proxy_url`:
    /// FapTap's, and EroScripts' too with the user's sign-in `ero`. Blocks while it asks.
    /// `thorough` tries more searches on EroScripts: for the one video the user is looking at,
    /// not for every thumbnail on a page. An error only if no site answered.
    pub fn lookup(&self, proxy_url: &str, ero: Option<&EroSession>, title: &str, thorough: bool) -> Result<Arc<Vec<Found>>, String> {
        let query = matching::query(title, 8);
        if query.split(' ').count() < 2 {
            return Ok(Arc::default());
        }
        let key = cache_key(&query, ero.is_some(), thorough);
        if let Some(known) = lock(&self.cache).get(&key) {
            return Ok(known.clone());
        }
        // Both sites at once: the slower one sets the time a lookup takes.
        let (faptap, eroscripts) = thread::scope(|scope| {
            let eroscripts = ero.map(|session| scope.spawn(move || self.search_eroscripts(proxy_url, session, title, thorough)));
            let faptap = self.search_faptap(proxy_url, title, thorough);
            (faptap, eroscripts.map(|handle| handle.join().unwrap_or_else(|_| Err("the lookup failed".to_string()))))
        });
        let mut found = match (faptap, eroscripts) {
            (Ok(mut a), Some(Ok(b))) => {
                a.extend(b);
                a
            }
            (Ok(a), None) => a,
            // One site failed: what the other found is shown, but not kept, so it is asked again.
            (Ok(a), Some(Err(_))) | (Err(_), Some(Ok(a))) => return Ok(Arc::new(a)),
            (Err(e), _) => return Err(e),
        };
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        found.truncate(6);
        let found = Arc::new(found);
        lock(&self.cache).insert(key, found.clone());
        Ok(found)
    }

    /// FapTap's matches for `title`, its searches side by side. An error only if all failed.
    fn search_faptap(&self, proxy_url: &str, title: &str, thorough: bool) -> Result<Vec<Found>, String> {
        let queries = faptap_queries(title, thorough);
        let answers: Vec<Result<String, String>> = thread::scope(|scope| {
            let handles: Vec<_> = queries
                .iter()
                .map(|query| scope.spawn(move || self.faptap_slots.run(FAPTAP_AT_ONCE, || ask(proxy_url, FAPTAP, query, None))))
                .collect();
            handles.into_iter().map(|handle| handle.join().unwrap_or_else(|_| Err("the lookup failed".to_string()))).collect()
        });
        let mut found: Vec<Found> = Vec::new();
        let mut failed = None;
        let mut answered = false;
        for answer in answers {
            match answer {
                Ok(json) => {
                    answered = true;
                    for item in parse_faptap(&json, title) {
                        if !found.iter().any(|known| known.url == item.url) {
                            found.push(item);
                        }
                    }
                }
                Err(e) => failed = Some(e),
            }
        }
        match failed {
            Some(e) if !answered => Err(e),
            _ => Ok(found),
        }
    }

    /// A request to EroScripts, one at a time and spaced out; a "too many" answer slows the
    /// spacing down and is tried once more. Each answer that comes through eases it again.
    fn ero_get(&self, proxy_url: &str, url: &str, query: &str, session: &EroSession, accept: &str, limit: u64) -> Result<String, String> {
        let mut tries = 0;
        loop {
            let gap = (*lock(&self.ero_wait)).max(ERO_GAP);
            let result = gated(&self.ero_gate, gap, || get(proxy_url, url, query, Some(session), accept, limit));
            let mut wait = lock(&self.ero_wait);
            match result {
                Err(e) if e == TOO_MANY && tries == 0 => {
                    *wait = ((*wait).max(ERO_GAP) * 2).min(ERO_GAP_MAX);
                    tries += 1;
                }
                other => {
                    if other.is_ok() {
                        *wait = (*wait).saturating_sub(Duration::from_millis(250));
                    }
                    return other;
                }
            }
        }
    }

    fn search_eroscripts(&self, proxy_url: &str, session: &EroSession, title: &str, thorough: bool) -> Result<Vec<Found>, String> {
        let note = |text: String| *lock(&self.ero_note) = Some(text);
        let categories = match self.ero_categories(proxy_url, session) {
            Ok(categories) => categories,
            Err(e) => {
                note(format!("could not reach the forum ({e})"));
                return Err(e);
            }
        };
        if categories.ids.is_empty() {
            // Signed out after all, or the forum no longer names its script categories.
            note("signed in, but the forum showed this account no script categories".to_string());
            return Ok(Vec::new());
        }
        // One top category: searches stay inside it, so the forum's answer is all scripts.
        let within = match categories.top.as_slice() {
            [only] => format!(" #{only}"),
            _ => String::new(),
        };
        let mut found: Vec<Found> = Vec::new();
        let mut asked = 0;
        for query in ero_queries(title, thorough) {
            asked += 1;
            let json = self.ero_get(proxy_url, &format!("{EROSCRIPTS}search.json"), &format!("{query}{within}"), session, "application/json", MAX_ANSWER);
            let json = match json {
                Ok(json) => json,
                Err(e) if found.is_empty() => {
                    note(format!("a search failed ({e})"));
                    return Err(e);
                }
                Err(_) => break,
            };
            for item in parse_eroscripts(&json, title, &categories.ids) {
                if !found.iter().any(|known| known.url == item.url) {
                    found.push(item);
                }
            }
            if !found.is_empty() {
                break;
            }
        }
        note(match found.first() {
            Some(best) => format!("found \u{201c}{}\u{201d}", best.title),
            None => format!("nothing fitting in {asked} searches"),
        });
        Ok(found)
    }

    /// The script of EroScripts topic `topic`, for a video titled `title`: its name and text.
    /// Fails if the topic has no script file attached (a paid script, or one kept elsewhere).
    pub fn fetch_eroscripts(&self, proxy_url: &str, session: &EroSession, topic: &str, title: &str) -> Result<(String, String), String> {
        if !is_eroscripts_topic(topic) {
            return Err("not an EroScripts topic".to_string());
        }
        let json = self.ero_get(proxy_url, &format!("{topic}.json"), "", session, "application/json", MAX_ANSWER)?;
        let links = script_links(&json);
        let (url, name) = pick_script(&links, title).ok_or_else(|| "no script file is attached to that topic".to_string())?;
        let text = self.ero_get(proxy_url, url, "", session, "*/*", MAX_SCRIPT)?;
        Ok((name.clone(), text))
    }

    fn ero_categories(&self, proxy_url: &str, session: &EroSession) -> Result<Arc<ScriptCategories>, String> {
        if let Some((cookie, categories)) = lock(&self.ero_categories).as_ref() {
            if *cookie == session.cookie {
                return Ok(categories.clone());
            }
        }
        let json = self.ero_get(proxy_url, &format!("{EROSCRIPTS}site.json"), "", session, "application/json", MAX_ANSWER)?;
        let categories = Arc::new(script_categories(&json));
        *lock(&self.ero_categories) = Some((session.cookie.clone(), categories.clone()));
        Ok(categories)
    }
}

/// GETs `url` as JSON (with `?q=query` unless empty), as the signed-in browser if `session`
/// is given.
fn ask(proxy_url: &str, url: &str, query: &str, session: Option<&EroSession>) -> Result<String, String> {
    get(proxy_url, url, query, session, "application/json", MAX_ANSWER)
}

fn get(proxy_url: &str, url: &str, query: &str, session: Option<&EroSession>, accept: &str, limit: u64) -> Result<String, String> {
    let proxy = ureq::Proxy::new(proxy_url).map_err(|e| e.to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(Some(proxy))
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let mut request = agent.get(url).header("Accept", accept);
    if !query.is_empty() {
        request = request.query("q", query);
    }
    if let Some(session) = session {
        request = request.header("Cookie", &session.cookie);
        if let Some(user_agent) = &session.agent {
            request = request.header("User-Agent", user_agent);
        }
    }
    request
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(429) => TOO_MANY.to_string(),
            e => e.to_string(),
        })?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_string()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"ci_environment":"production","data":{"total":3,"videos":[
        {"id":"111","name":"[Studio] Jane Doe - Morning Swim","duration":600.5,"script":{"total_actions":1200},"user":{"id":"9"}},
        {"id":"222","name":"Evening Run","duration":300,"script":{"total_actions":400}},
        {"id":"333","name":"Morning Swim Jane Doe (no script yet)","duration":600,"script":{"total_actions":0}},
        {"id":"../x","name":"Jane Doe Morning Swim","duration":1,"script":{"total_actions":5}}]}}"#;

    #[test]
    fn only_fitting_videos_with_a_script_are_offered() {
        let found = parse_faptap(ANSWER, "Morning Swim with Jane Doe");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].url, "https://faptap.net/v/111");
        assert_eq!((found[0].actions, found[0].duration_ms), (1200, 600_500));
        assert!(parse_faptap("not json", "x").is_empty());
        assert!(parse_faptap(r#"{"data":{}}"#, "x").is_empty());
    }

    #[test]
    fn a_title_too_plain_to_search_asks_nobody() {
        let online = Online::default();
        // No proxy is running: had it asked, this would be an error.
        assert_eq!(online.lookup("http://127.0.0.1:9", None, "HD 1080p", true).map(|f| f.len()), Ok(0));
    }

    const SITE: &str = r#"{"categories":[
        {"id":2,"slug":"site-feedback","name":"Site Feedback"},
        {"id":7,"slug":"scripts","name":"Scripts"},
        {"id":11,"slug":"free-scripts","name":"Free Scripts","parent_category_id":7},
        {"id":13,"slug":"paid","name":"Paid","parent_category_id":7},
        {"id":14,"slug":"script-requests","name":"Script Requests"},
        {"id":34,"slug":"review-scripts","name":"Script Reviews","parent_category_id":32}]}"#;

    #[test]
    fn script_categories_leave_out_reviews_and_requests() {
        let categories = script_categories(SITE);
        let mut ids: Vec<u64> = categories.ids.into_iter().collect();
        ids.sort();
        assert_eq!(ids, [7, 11, 13]);
        assert_eq!(categories.top, ["scripts"], "subcategories are searched through their parent");
        assert_eq!(script_categories("<html>"), ScriptCategories::default());
    }

    #[test]
    fn faptap_gets_the_whole_title_and_when_thorough_the_narrower_searches_too() {
        let title = "Step Sis - Lana Rhoades Big Ass Bouncing On My Cock S5:E2";
        assert_eq!(faptap_queries(title, false), [matching::query(title, 8)]);
        let thorough = faptap_queries(title, true);
        assert!(thorough.len() > 2 && thorough.iter().any(|q| q == "lana rhoades"), "{thorough:?}");
        assert!(faptap_queries("HD", true).is_empty());
    }

    #[test]
    fn no_more_requests_run_at_once_than_allowed() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let slots = Slots::default();
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    slots.run(2, || {
                        let running = now.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(running, Ordering::SeqCst);
                        thread::sleep(Duration::from_millis(20));
                        now.fetch_sub(1, Ordering::SeqCst);
                    })
                });
            }
        });
        assert_eq!(most.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn searches_narrow_to_fewer_words_and_then_to_pairs() {
        let title = "Step Sis - Lana Rhoades Big Ass Bouncing On My Cock S5:E2";
        let quick = ero_queries(title, false);
        assert_eq!(quick.len(), 2, "{quick:?}");
        assert!(quick[0].split(' ').count() <= 5 && quick[1].split(' ').count() <= 3);
        let thorough = ero_queries(title, true);
        assert!(thorough.iter().any(|q| q == "lana rhoades"), "{thorough:?}");
        assert!(thorough.starts_with(&quick));
        assert!(ero_queries("HD", true).is_empty());
    }

    #[test]
    fn a_topics_script_files_are_found_and_the_main_one_picked() {
        let json = r#"{"post_stream":{"posts":[
            {"cooked":"<p>Enjoy!</p><p><a class=\"attachment\" href=\"/uploads/short-url/abc.funscript\">Bratty Sis - Lana Rhoades.roll.funscript</a> (2 KB)<br><a class=\"attachment\" href=\"/uploads/short-url/def.funscript?dl=1&amp;x=2\">Bratty Sis - <b>Lana Rhoades</b>.funscript</a> <a href=\"https://evil.example/x.funscript\">mirror</a> <a href=\"//evil.example/y.funscript\">y</a> <a href=\"https://www.pornhub.com/view_video.php?viewkey=1\">video</a></p>"},
            {"cooked":"<a href=\"/uploads/short-url/abc.funscript\">again</a>"}]}}"#;
        let links = script_links(json);
        assert_eq!(links.len(), 2, "{links:?}");
        assert_eq!(links[1], ("https://discuss.eroscripts.com/uploads/short-url/def.funscript?dl=1&x=2".to_string(), "Bratty Sis - Lana Rhoades.funscript".to_string()));
        let picked = pick_script(&links, "Step Sis - Lana Rhoades Big Ass Bouncing").unwrap();
        assert_eq!(picked.1, "Bratty Sis - Lana Rhoades.funscript", "the stroke, not the roll axis");
        assert!(script_links("{}").is_empty());
        assert!(pick_script(&[], "x").is_none());
    }

    #[test]
    fn eroscripts_topics_in_script_categories_are_offered() {
        let categories: HashSet<u64> = [7, 11].into();
        let json = r#"{"posts":[],"topics":[
            {"id":101,"title":"Jane Doe - Morning Swim [Studio]","slug":"jane-doe-morning-swim-studio","category_id":11,"tags":[{"name":"pov"}]},
            {"id":102,"title":"Jane Doe Morning Swim, anyone have it?","slug":"jane-doe-morning-swim","category_id":14},
            {"id":103,"title":"Jane Doe Morning Swim","slug":"../../evil","category_id":7},
            {"id":104,"title":"Something else entirely","slug":"x","category_id":7}]}"#;
        let found = parse_eroscripts(json, "Morning Swim with Jane Doe", &categories);
        assert_eq!(found.iter().map(|f| f.url.as_str()).collect::<Vec<_>>().len(), 2, "{found:?}");
        assert!(found.iter().any(|f| f.url == "https://discuss.eroscripts.com/t/jane-doe-morning-swim-studio/101"));
        assert!(found.iter().any(|f| f.url == "https://discuss.eroscripts.com/t/topic/103"), "a strange slug is replaced");
        assert!(found.iter().all(|f| f.site == "EroScripts" && f.actions == 0));
        assert!(found.iter().all(|f| is_eroscripts_topic(&f.url)));
        assert!(parse_eroscripts("{}", "Morning Swim with Jane Doe", &categories).is_empty());
    }

    #[test]
    fn only_script_site_pages_are_opened() {
        assert!(is_eroscripts_topic("https://discuss.eroscripts.com/t/a-b-1/42"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com/t/a-b/42/7"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com/t/A/42"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com.evil.example/t/a/42"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com/u/someone"));
        assert!(is_faptap_video("https://faptap.net/v/123"));
        assert!(!is_faptap_video("https://faptap.net/v/12a"));
        assert!(!is_faptap_video("https://faptap.net/v/"));
    }

    #[test]
    fn a_discourse_sign_in_is_recognised() {
        assert!(signed_in("_ga=1; _t=abc; _forum_session=x"));
        assert!(signed_in("_t=abc"));
        assert!(!signed_in("_forum_session=x; _t="));
        assert!(!signed_in("x_t=abc"));
    }

    #[test]
    fn the_sign_in_is_read_at_most_once_a_minute() {
        let online = Online::default();
        let session = EroSession { cookie: "_t=a".into(), agent: None };
        assert_eq!(online.session(|| Some(session.clone())), Some(session.clone()));
        assert_eq!(online.session(|| None), Some(session), "kept");
        online.clear();
        assert_eq!(online.session(|| None), None);
    }
}
