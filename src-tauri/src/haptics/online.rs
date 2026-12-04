//! Looking for scripts online. FapTap's public search finds videos with a script by title; the
//! script itself needs the user's own FapTap sign-in, so this only finds and points. Off unless
//! the user turns it on: every lookup tells FapTap a title. See "Online lookup" in
//! `docs/plans/2026-12-04-device-sync.md`.

use std::collections::HashMap;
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

/// The least time between two requests to a site.
const GAP: Duration = Duration::from_millis(700);
/// The most of an answer read.
const MAX_ANSWER: u64 = 4 * 1024 * 1024;

#[derive(Default)]
pub struct Online {
    /// Answers by search, for this session.
    cache: Mutex<HashMap<String, Arc<Vec<Found>>>>,
    /// When the last request went out; held while one is under way, so they go one at a time.
    gate: Mutex<Option<Instant>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Online {
    pub fn clear(&self) {
        lock(&self.cache).clear();
    }

    /// What is already known for `title`, without asking.
    pub fn known(&self, title: &str) -> Option<Arc<Vec<Found>>> {
        lock(&self.cache).get(&matching::query(title, 8)).cloned()
    }

    /// Scripts online for a video titled `title`, through the app's proxy at `proxy_url`.
    /// Blocks while it asks.
    pub fn lookup(&self, proxy_url: &str, title: &str) -> Result<Arc<Vec<Found>>, String> {
        let query = matching::query(title, 8);
        if query.split(' ').count() < 2 {
            return Ok(Arc::default());
        }
        if let Some(known) = lock(&self.cache).get(&query) {
            return Ok(known.clone());
        }
        let json = {
            let mut gate = lock(&self.gate);
            if let Some(wait) = gate.and_then(|last| GAP.checked_sub(last.elapsed())) {
                thread::sleep(wait);
            }
            let result = ask_faptap(proxy_url, &query);
            *gate = Some(Instant::now());
            result?
        };
        let found = Arc::new(parse_faptap(&json, title));
        lock(&self.cache).insert(query, found.clone());
        Ok(found)
    }
}

fn ask_faptap(proxy_url: &str, query: &str) -> Result<String, String> {
    let proxy = ureq::Proxy::new(proxy_url).map_err(|e| e.to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(Some(proxy))
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into();
    agent
        .get("https://faptap.net/api/videos")
        .query("q", query)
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
        assert_eq!(online.lookup("http://127.0.0.1:9", "HD 1080p").map(|f| f.len()), Ok(0));
    }
}
