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
use std::sync::{Arc, Mutex, MutexGuard};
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
pub fn script_categories(site_json: &str) -> HashSet<u64> {
    let Ok(site) = serde_json::from_str::<Site>(site_json) else { return HashSet::new() };
    let text = |c: &Category| format!("{} {}", c.slug, c.name).to_lowercase();
    let unwanted = |c: &Category| {
        let t = text(c);
        t.contains("review") || t.contains("request")
    };
    let mut ids: HashSet<u64> = site.categories.iter().filter(|c| text(c).contains("script") && !unwanted(c)).map(|c| c.id).collect();
    let children: Vec<u64> = site
        .categories
        .iter()
        .filter(|c| c.parent_category_id.is_some_and(|p| ids.contains(&p)) && !unwanted(c))
        .map(|c| c.id)
        .collect();
    ids.extend(children);
    ids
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

/// The least time between two requests to FapTap.
const GAP: Duration = Duration::from_millis(700);
/// The same for EroScripts, whose forum limits how often a member may search.
const ERO_GAP: Duration = Duration::from_millis(2500);
/// How long the browser's EroScripts sign-in is taken as read, before reading it again.
const SESSION_FOR: Duration = Duration::from_secs(60);
/// The most of an answer read.
const MAX_ANSWER: u64 = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Online {
    /// Answers by search, for this session.
    cache: Mutex<HashMap<String, Arc<Vec<Found>>>>,
    /// When the last request went out to each site; held while one is under way, so they go
    /// one at a time.
    gate: Mutex<Option<Instant>>,
    ero_gate: Mutex<Option<Instant>>,
    /// EroScripts' script categories, as seen with the sign-in cookie they were read with.
    ero_categories: Mutex<Option<(String, Arc<HashSet<u64>>)>>,
    /// The browser's EroScripts sign-in, and when it was read.
    ero_session: Mutex<Option<(Instant, Option<EroSession>)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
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

fn cache_key(query: &str, ero: bool) -> String {
    format!("{}{query}", if ero { "e:" } else { "f:" })
}

impl Online {
    pub fn clear(&self) {
        lock(&self.cache).clear();
        *lock(&self.ero_categories) = None;
        *lock(&self.ero_session) = None;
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
    /// An error only if no site answered.
    pub fn lookup(&self, proxy_url: &str, ero: Option<&EroSession>, title: &str) -> Result<Arc<Vec<Found>>, String> {
        let query = matching::query(title, 8);
        if query.split(' ').count() < 2 {
            return Ok(Arc::default());
        }
        let key = cache_key(&query, ero.is_some());
        if let Some(known) = lock(&self.cache).get(&key) {
            return Ok(known.clone());
        }
        let faptap = gated(&self.gate, GAP, || ask(proxy_url, "https://faptap.net/api/videos", &query, None)).map(|json| parse_faptap(&json, title));
        let eroscripts = ero.map(|session| self.search_eroscripts(proxy_url, session, title));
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

    fn search_eroscripts(&self, proxy_url: &str, session: &EroSession, title: &str) -> Result<Vec<Found>, String> {
        let categories = self.ero_categories(proxy_url, session)?;
        if categories.is_empty() {
            // Signed out, or the forum no longer names its script categories: nothing to find.
            return Ok(Vec::new());
        }
        // The forum wants every word of a search: fewer words, so a long title still finds.
        let query = matching::query(title, 5);
        let json = gated(&self.ero_gate, ERO_GAP, || ask(proxy_url, &format!("{EROSCRIPTS}search.json"), &query, Some(session)))?;
        Ok(parse_eroscripts(&json, title, &categories))
    }

    fn ero_categories(&self, proxy_url: &str, session: &EroSession) -> Result<Arc<HashSet<u64>>, String> {
        if let Some((cookie, categories)) = lock(&self.ero_categories).as_ref() {
            if *cookie == session.cookie {
                return Ok(categories.clone());
            }
        }
        let json = gated(&self.ero_gate, ERO_GAP, || ask(proxy_url, &format!("{EROSCRIPTS}site.json"), "", Some(session)))?;
        let categories = Arc::new(script_categories(&json));
        *lock(&self.ero_categories) = Some((session.cookie.clone(), categories.clone()));
        Ok(categories)
    }
}

/// GETs `url` (with `?q=query` unless empty), as the signed-in browser if `session` is given.
fn ask(proxy_url: &str, url: &str, query: &str, session: Option<&EroSession>) -> Result<String, String> {
    let proxy = ureq::Proxy::new(proxy_url).map_err(|e| e.to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(Some(proxy))
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    let mut request = agent.get(url).header("Accept", "application/json");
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
        .map_err(|e| e.to_string())?
        .body_mut()
        .with_config()
        .limit(MAX_ANSWER)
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
        assert_eq!(online.lookup("http://127.0.0.1:9", None, "HD 1080p").map(|f| f.len()), Ok(0));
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
        let mut ids: Vec<u64> = script_categories(SITE).into_iter().collect();
        ids.sort();
        assert_eq!(ids, [7, 11, 13]);
        assert!(script_categories("<html>").is_empty());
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
