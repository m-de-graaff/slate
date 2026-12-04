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
use slate_core::scriptindex::Seen;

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
    /// Slate can fetch the script and play it here. EroScripts' free scripts can; FapTap's only
    /// when their maker allows downloads, which most do not: those play on FapTap alone.
    pub downloadable: bool,
    /// The key of the video the script was made for, on its own site, when the site says.
    #[serde(skip)]
    pub made_for: Option<String>,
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
    #[serde(default)]
    downloadable: bool,
    /// The video the script was made for, on its own site.
    #[serde(default)]
    stream_url: Option<String>,
}

#[derive(Deserialize)]
struct ScriptInfo {
    total_actions: Option<u64>,
}

/// Every video with a script in FapTap's answer, unscored.
pub fn faptap_items(json: &str) -> Vec<Found> {
    let Ok(answer) = serde_json::from_str::<Answer>(json) else { return Vec::new() };
    answer
        .data
        .videos
        .into_iter()
        .filter(|item| item.id.chars().all(|c| c.is_ascii_digit()) && !item.id.is_empty() && item.id.len() <= 20)
        .filter_map(|item| {
            let actions = item.script.as_ref().and_then(|s| s.total_actions).unwrap_or(0);
            (actions > 0).then(|| Found {
                site: "FapTap",
                url: format!("https://faptap.net/v/{}", item.id),
                title: item.name,
                actions,
                duration_ms: (item.duration.max(0.0) * 1000.0) as u64,
                score: 0.0,
                downloadable: item.downloadable,
                made_for: item.stream_url.as_deref().and_then(video_key),
            })
        })
        .collect()
}

/// Those of `items` that fit `title`, scored, best first, five at most.
pub fn fitting(items: impl IntoIterator<Item = Found>, title: &str) -> Vec<Found> {
    let wanted = matching::words(title);
    let mut found: Vec<Found> = items
        .into_iter()
        .filter_map(|mut item| {
            item.score = matching::score(&matching::words(&item.title), &wanted);
            (item.score >= matching::GOOD_ENOUGH).then_some(item)
        })
        .collect();
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found.truncate(5);
    found
}

/// The matches in FapTap's answer that fit `title`, best first, five at most.
pub fn parse_faptap(json: &str, title: &str) -> Vec<Found> {
    fitting(faptap_items(json), title)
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
/// theirs, but not reviews of scripts, requests for them, or paid ones: only free scripts.
pub fn script_categories(site_json: &str) -> ScriptCategories {
    let Ok(site) = serde_json::from_str::<Site>(site_json) else { return ScriptCategories::default() };
    let text = |c: &Category| format!("{} {}", c.slug, c.name).to_lowercase();
    let unwanted = |c: &Category| {
        let t = text(c);
        t.contains("review") || t.contains("request") || t.contains("paid")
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
    let all = matching::query(title, 10);
    let words: Vec<&str> = all.split(' ').filter(|w| !w.is_empty()).collect();
    if words.len() < 2 {
        return Vec::new();
    }
    // The words that name the scene first ("piss lana rhoades" from "you got Piss all over my
    // Ass! Lana Rhoades Tells Stepbro"), then the title as it starts.
    let naming: Vec<&str> = words.iter().copied().filter(|w| matching::names(w)).collect();
    let mut queries = Vec::new();
    if naming.len() >= 2 {
        queries.push(naming[..naming.len().min(4)].join(" "));
        queries.push(naming[..naming.len().min(3)].join(" "));
    }
    queries.push(words[..words.len().min(5)].join(" "));
    queries.push(words[..words.len().min(3)].join(" "));
    let mut seen = HashSet::new();
    queries.retain(|q| seen.insert(q.clone()));
    queries.truncate(2);
    if thorough {
        queries.extend(naming.windows(2).map(|pair| pair.join(" ")));
        queries.push(words[..words.len().min(5)].join(" "));
    }
    let mut once = HashSet::new();
    queries.retain(|q| once.insert(q.clone()));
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
    links_in(page.post_stream.posts.iter().map(|post| post.cooked.as_str()))
}

/// The `.funscript` files attached in one post (its `posts/by_number/...json`).
pub fn post_script_links(post_json: &str) -> Vec<(String, String)> {
    let Ok(post) = serde_json::from_str::<Post>(post_json) else { return Vec::new() };
    links_in([post.cooked.as_str()])
}

fn links_in<'a>(posts: impl IntoIterator<Item = &'a str>) -> Vec<(String, String)> {
    let mut links: Vec<(String, String)> = Vec::new();
    for cooked in posts {
        let mut rest = cooked;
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
    #[serde(default)]
    posts: Vec<SearchPost>,
}

#[derive(Deserialize)]
struct SearchPost {
    topic_id: u64,
    #[serde(default)]
    post_number: u64,
    /// The post's text around what was searched for, its heading first when that matched.
    #[serde(default)]
    blurb: String,
}

/// How much of a title a post must have to be offered.
const POST_COVERS: f64 = 0.5;

/// Posts in EroScripts' search answer, in `categories`, that describe the video titled
/// `title`: collections and archives keep many scripts in one topic, one post each, so the
/// topic's title says nothing of them. A post fits if its first words (its heading) name the
/// video, as a performer's name does, and its text has most of the title. Scored below a
/// topic that fits by its own title, and never sure enough to skip asking.
pub fn eroscripts_posts(json: &str, title: &str, categories: &HashSet<u64>) -> Vec<Found> {
    let mut found: Vec<Found> = post_candidates(json, title, categories)
        .into_iter()
        .filter(|(_, covers)| *covers >= POST_COVERS)
        .map(|(mut post, covers)| {
            post.score = post_score(covers);
            post
        })
        .collect();
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    found.truncate(3);
    found
}

fn post_score(covers: f64) -> f64 {
    0.6 + 0.2 * covers
}

/// Below this, a post whose heading names the video is not worth reading in full.
const POST_MAYBE: f64 = 0.3;

/// Posts whose heading names the video, with how much of the title their blurb has. The
/// blurb is only the start of a post, so one that has some of it may have the rest further on.
fn post_candidates(json: &str, title: &str, categories: &HashSet<u64>) -> Vec<(Found, f64)> {
    let Ok(search) = serde_json::from_str::<Search>(json) else { return Vec::new() };
    let wanted = matching::words(title);
    let topics: HashMap<u64, &Topic> = search.topics.iter().filter(|t| t.category_id.is_some_and(|c| categories.contains(&c))).map(|t| (t.id, t)).collect();
    let mut found: Vec<(Found, f64)> = search
        .posts
        .iter()
        .filter_map(|post| {
            let topic = topics.get(&post.topic_id)?;
            let heading: String = post.blurb.chars().take(100).collect();
            if post.post_number == 0 || matching::naming_shared(&wanted, &matching::words(&heading)) < 2 {
                return None;
            }
            let covers = matching::covered(&wanted, &matching::words(&post.blurb));
            let post = Found {
                site: "EroScripts",
                url: format!("{}/{}", topic_url(topic), post.post_number),
                title: post_heading(&post.blurb),
                actions: 0,
                duration_ms: 0,
                score: 0.0,
                downloadable: true,
                made_for: None,
            };
            (covers >= POST_MAYBE).then_some((post, covers))
        })
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found
}

/// How much of `title` one post (its `posts/by_number/...json`) has, all of its text.
fn post_covers(post_json: &str, title: &str) -> f64 {
    let Ok(post) = serde_json::from_str::<Post>(post_json) else { return 0.0 };
    matching::covered(&matching::words(title), &matching::words(&without_tags(&post.cooked)))
}

/// A post's heading, as far as the blurb shows it: up to its first sentence.
fn post_heading(blurb: &str) -> String {
    let mut text = blurb.trim_start_matches(|c: char| !c.is_alphanumeric());
    // A label before the heading: "(Launch) LANA RHOADES - ...".
    if let Some(close) = text.find(')').filter(|&at| at <= 12) {
        text = text[close + 1..].trim_start();
    }
    let text = &text[..text.find(". ").unwrap_or(text.len())];
    if text.chars().count() <= 60 {
        return text.trim().to_string();
    }
    let cut: String = text.chars().take(60).collect();
    let cut = cut.rsplit_once(' ').map(|(head, _)| head).unwrap_or(&cut);
    format!("{}\u{2026}", cut.trim_end())
}

fn topic_url(topic: &Topic) -> String {
    let slug = if is_slug(&topic.slug) { topic.slug.as_str() } else { "topic" };
    format!("{EROSCRIPTS}t/{slug}/{}", topic.id)
}

/// Every topic and post in EroScripts' answer, in `categories`, as sure matches: for a search
/// by the video's own key on its site, which a post has only if it links that video.
pub fn eroscripts_by_key(json: &str, categories: &HashSet<u64>) -> Vec<Found> {
    let Ok(search) = serde_json::from_str::<Search>(json) else { return Vec::new() };
    let topics: HashMap<u64, &Topic> = search.topics.iter().filter(|t| t.category_id.is_some_and(|c| categories.contains(&c))).map(|t| (t.id, t)).collect();
    let mut found: Vec<Found> = Vec::new();
    for post in &search.posts {
        let Some(topic) = topics.get(&post.topic_id) else { continue };
        let (url, title) = if post.post_number <= 1 {
            (topic_url(topic), topic.title.clone())
        } else {
            (format!("{}/{}", topic_url(topic), post.post_number), post_heading(&post.blurb))
        };
        merge(&mut found, [Found { site: "EroScripts", url, title, actions: 0, duration_ms: 0, score: 1.0, downloadable: true, made_for: None }]);
    }
    found.truncate(3);
    found
}

/// The video's own key on its site, which script posts often link: Pornhub's viewkey,
/// xvideos' number. Searched for first, as it is exact.
pub fn video_key(page: &str) -> Option<String> {
    let host = page.split("://").nth(1)?.split('/').next()?.to_ascii_lowercase();
    let plain = |key: &str| (4..=24).contains(&key.len()) && key.chars().all(|c| c.is_ascii_alphanumeric());
    if host.ends_with("pornhub.com") {
        let key = page.split(['?', '&']).find_map(|part| part.strip_prefix("viewkey="))?.split('#').next()?;
        return plain(key).then(|| key.to_string());
    }
    if host.ends_with("xvideos.com") {
        let segment = page.split("://").nth(1)?.split('/').nth(1)?;
        let key = segment.strip_prefix("video.").or_else(|| segment.strip_prefix("video"))?;
        return plain(key).then(|| key.to_string());
    }
    None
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
    fitting(eroscripts_items(json, categories), title)
}

/// Every topic in EroScripts' search answer that is in `categories`, unscored.
pub fn eroscripts_items(json: &str, categories: &HashSet<u64>) -> Vec<Found> {
    let Ok(search) = serde_json::from_str::<Search>(json) else { return Vec::new() };
    search
        .topics
        .into_iter()
        .filter(|topic| topic.category_id.is_some_and(|c| categories.contains(&c)))
        .map(|topic| {
            let slug = if is_slug(&topic.slug) { topic.slug } else { "topic".to_string() };
            Found { site: "EroScripts", url: format!("{EROSCRIPTS}t/{slug}/{}", topic.id), title: topic.title, actions: 0, duration_ms: 0, score: 0.0, downloadable: true, made_for: None }
        })
        .collect()
}

fn is_slug(slug: &str) -> bool {
    !slug.is_empty() && slug.len() <= 200 && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// An EroScripts topic or post address, the way this module writes one: the topic's number,
/// and the post's within it if it is one post.
fn eroscripts_place(url: &str) -> Option<(u64, Option<u64>)> {
    let rest = url.strip_prefix(EROSCRIPTS)?.strip_prefix("t/")?;
    let number = |s: &str| (!s.is_empty() && s.len() <= 12 && s.chars().all(|c| c.is_ascii_digit())).then(|| s.parse::<u64>().ok()).flatten();
    let mut parts = rest.split('/');
    let (slug, topic, post, extra) = (parts.next()?, parts.next()?, parts.next(), parts.next());
    if !is_slug(slug) || extra.is_some() {
        return None;
    }
    let topic = number(topic)?;
    match post {
        None => Some((topic, None)),
        Some(post) => Some((topic, Some(number(post)?))),
    }
}

/// True if `url` is an EroScripts topic or a post in one, the way this module writes them.
pub fn is_eroscripts_topic(url: &str) -> bool {
    eroscripts_place(url).is_some()
}

/// True if `url` is a FapTap video page, the way `parse_faptap` writes one.
pub fn is_faptap_video(url: &str) -> bool {
    url.strip_prefix("https://faptap.net/v/").is_some_and(|id| !id.is_empty() && id.len() <= 20 && id.chars().all(|c| c.is_ascii_digit()))
}

/// Wide searches for a page of video titles: pairs of neighbouring words that name a video
/// (a performer, a studio, not common words or numbers) and that three titles or more share,
/// the most shared first, two at most.
pub fn broad_queries(titles: &[String]) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for title in titles {
        let query = matching::query(title, 10);
        let words: Vec<&str> = query.split(' ').filter(|w| !w.is_empty()).collect();
        let naming = |w: &str| !matching::is_common(w) && !w.chars().any(|c| c.is_ascii_digit());
        let pairs: HashSet<String> = words.windows(2).filter(|p| naming(p[0]) && naming(p[1])).map(|p| p.join(" ")).collect();
        for pair in pairs {
            *counts.entry(pair).or_default() += 1;
        }
    }
    let mut shared: Vec<(String, usize)> = counts.into_iter().filter(|(_, n)| *n >= 3).collect();
    shared.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    shared.into_iter().take(2).map(|(query, _)| query).collect()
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

/// A match from the index this good is taken without asking the sites.
const SURE: f64 = 0.8;

/// The site names `Found` carries.
fn site_name(site: &str) -> Option<&'static str> {
    match site {
        "FapTap" => Some("FapTap"),
        "EroScripts" => Some("EroScripts"),
        _ => None,
    }
}

/// Where an index entry is filed: the first three letters of each word that names a video
/// (not a common one). A title's words find their candidates there, so a title is scored
/// against a few hundred entries, not all of them.
fn keys(words: &HashSet<String>) -> impl Iterator<Item = String> + '_ {
    words.iter().filter(|w| !matching::is_common(w)).map(|w| w.chars().take(3).collect())
}

/// Scripts seen online, in memory, to match titles against before asking anyone.
#[derive(Default)]
struct Index {
    /// Read from the profile since it was opened.
    loaded: bool,
    entries: Vec<(Found, HashSet<String>)>,
    by_url: HashMap<String, usize>,
    by_key: HashMap<String, Vec<usize>>,
    /// Added since last saved.
    unsaved: Vec<Seen>,
}

impl Index {
    fn add(&mut self, mut found: Found, save: bool) {
        found.score = 0.0;
        if save {
            self.unsaved.push(Seen {
                url: found.url.clone(),
                site: found.site.to_string(),
                title: found.title.clone(),
                actions: found.actions,
                duration_ms: found.duration_ms,
            });
        }
        if let Some(&at) = self.by_url.get(&found.url) {
            let known = &mut self.entries[at].0;
            known.actions = known.actions.max(found.actions);
            known.duration_ms = known.duration_ms.max(found.duration_ms);
            return;
        }
        let words = matching::words(&found.title);
        let at = self.entries.len();
        for key in keys(&words) {
            let filed = self.by_key.entry(key).or_default();
            if filed.last() != Some(&at) {
                filed.push(at);
            }
        }
        self.by_url.insert(found.url.clone(), at);
        self.entries.push((found, words));
    }

    /// What fits `title`, best first, five at most; EroScripts' only if `ero`.
    fn matches(&self, title: &str, ero: bool) -> Vec<Found> {
        let wanted = matching::words(title);
        let mut candidates: Vec<usize> = keys(&wanted).filter_map(|key| self.by_key.get(&key)).flatten().copied().collect();
        candidates.sort_unstable();
        candidates.dedup();
        let mut found: Vec<Found> = candidates
            .into_iter()
            .filter_map(|at| {
                let (item, words) = &self.entries[at];
                if item.site == "EroScripts" && !ero {
                    return None;
                }
                let score = matching::score(words, &wanted);
                (score >= matching::GOOD_ENOUGH).then(|| Found { score, ..item.clone() })
            })
            .collect();
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        found.truncate(5);
        found
    }
}

/// Adds `more` to `found`, leaving out what it already has.
fn merge(found: &mut Vec<Found>, more: impl IntoIterator<Item = Found>) {
    for item in more {
        if !found.iter().any(|known| known.url == item.url) {
            found.push(item);
        }
    }
}

#[derive(Default)]
pub struct Online {
    /// Answers by search, for this session.
    cache: Mutex<HashMap<String, Arc<Vec<Found>>>>,
    /// Every script the sites have listed, kept in the profile.
    index: Mutex<Index>,
    /// Broad searches made this session, to fill the index.
    browsed: Mutex<HashSet<String>>,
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
        *lock(&self.index) = Index::default();
        lock(&self.browsed).clear();
        *lock(&self.ero_categories) = None;
        *lock(&self.ero_session) = None;
        *lock(&self.ero_note) = None;
    }

    /// Forgets the answers kept for this session; the index stays.
    pub fn forget_answers(&self) {
        lock(&self.cache).clear();
        lock(&self.browsed).clear();
    }

    /// How many scripts the index holds.
    pub fn index_size(&self) -> usize {
        lock(&self.index).entries.len()
    }

    /// True once the index has been read from the profile.
    pub fn index_loaded(&self) -> bool {
        lock(&self.index).loaded
    }

    /// Fills the index with what the profile kept.
    pub fn load_index(&self, seen: Vec<Seen>) {
        let mut index = lock(&self.index);
        for s in seen {
            let Some(site) = site_name(&s.site) else { continue };
            index.add(Found { site, title: s.title, url: s.url, actions: s.actions, duration_ms: s.duration_ms, score: 0.0, downloadable: site == "EroScripts", made_for: None }, false);
        }
        index.loaded = true;
    }

    /// What the index gained since this was last asked, to keep in the profile.
    pub fn take_unsaved(&self) -> Vec<Seen> {
        std::mem::take(&mut lock(&self.index).unsaved)
    }

    fn remember(&self, items: &[Found]) {
        let mut index = lock(&self.index);
        for item in items {
            index.add(item.clone(), true);
        }
    }

    /// What the index already has for `title`, without asking anyone.
    pub fn known(&self, title: &str, ero: bool) -> Vec<Found> {
        lock(&self.index).matches(title, ero)
    }

    /// One wide search on each site for `query` (a performer's name, a studio), once a session,
    /// to fill the index: a page full of one performer's videos is then matched here.
    pub fn browse(&self, proxy_url: &str, ero: Option<&EroSession>, query: &str) {
        if query.split(' ').count() < 2 || !lock(&self.browsed).insert(query.to_string()) {
            return;
        }
        thread::scope(|scope| {
            if let Some(session) = ero {
                scope.spawn(move || {
                    let Ok(categories) = self.ero_categories(proxy_url, session) else { return };
                    let within = match categories.top.as_slice() {
                        [only] => format!(" #{only}"),
                        _ => String::new(),
                    };
                    // The forum answers fifty at a time: a performer with more scripts than
                    // that gets a second page, and no more.
                    for page in ["", "?page=2"] {
                        let url = format!("{EROSCRIPTS}search.json{page}");
                        let Ok(json) = self.ero_get(proxy_url, &url, &format!("{query}{within}"), session, "application/json", MAX_ANSWER) else { break };
                        let items = eroscripts_items(&json, &categories.ids);
                        self.remember(&items);
                        if !json.contains("\"more_full_page_results\":true") {
                            break;
                        }
                    }
                });
            }
            if let Ok(json) = self.faptap_slots.run(FAPTAP_AT_ONCE, || ask(proxy_url, FAPTAP, query, None)) {
                self.remember(&faptap_items(&json));
            }
        });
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
        if let Some((at, session)) = lock(&self.ero_session).as_ref() {
            if at.elapsed() < SESSION_FOR {
                return session.clone();
            }
        }
        // Read without holding the lock: reading waits on the browser, and locking the app
        // must not wait behind it.
        let session = read();
        *lock(&self.ero_session) = Some((Instant::now(), session.clone()));
        session
    }

    /// Scripts online for a video titled `title`, through the app's proxy at `proxy_url`:
    /// FapTap's, and EroScripts' too with the user's sign-in `ero`. Blocks while it asks.
    /// `thorough` tries more searches on EroScripts: for the one video the user is looking at,
    /// not for every thumbnail on a page. An error only if no site answered.
    /// `page` is the video's page, if known: its key on its site is searched for first.
    pub fn lookup(&self, proxy_url: &str, ero: Option<&EroSession>, title: &str, page: Option<&str>, thorough: bool) -> Result<Arc<Vec<Found>>, String> {
        let query = matching::query(title, 8);
        if query.split(' ').count() < 2 {
            return Ok(Arc::default());
        }
        let video = page.and_then(video_key);
        let key = format!("{}|{}", cache_key(&query, ero.is_some(), thorough), video.as_deref().unwrap_or(""));
        if let Some(known) = lock(&self.cache).get(&key) {
            return Ok(known.clone());
        }
        // Seen before, under this title or one close to it: no need to ask.
        let known = self.known(title, ero.is_some());
        if known.first().is_some_and(|best| best.score >= SURE) {
            return Ok(Arc::new(known));
        }
        // Both sites at once: the slower one sets the time a lookup takes.
        let (faptap, eroscripts) = thread::scope(|scope| {
            let video = video.as_deref();
            let eroscripts = ero.map(|session| scope.spawn(move || self.search_eroscripts(proxy_url, session, title, video, thorough)));
            let faptap = self.search_faptap(proxy_url, title, video, thorough);
            (faptap, eroscripts.map(|handle| handle.join().unwrap_or_else(|_| Err("the lookup failed".to_string()))))
        });
        let (mut found, keep) = match (faptap, eroscripts) {
            (Ok(mut a), Some(Ok(b))) => {
                merge(&mut a, b);
                (a, true)
            }
            (Ok(a), None) => (a, true),
            // One site failed: what the other found is shown, but not kept, so it is asked again.
            (Ok(a), Some(Err(_))) | (Err(_), Some(Ok(a))) => (a, false),
            (Err(e), _) if known.is_empty() => return Err(e),
            (Err(_), _) => (Vec::new(), false),
        };
        merge(&mut found, known);
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
        if !keep {
            found.truncate(6);
            return Ok(Arc::new(found));
        }
        found.truncate(6);
        let found = Arc::new(found);
        lock(&self.cache).insert(key, found.clone());
        Ok(found)
    }

    /// FapTap's matches for `title`, its searches side by side. An error only if all failed.
    fn search_faptap(&self, proxy_url: &str, title: &str, video: Option<&str>, thorough: bool) -> Result<Vec<Found>, String> {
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
                    let items = faptap_items(&json);
                    self.remember(&items);
                    // Made for this very video, as FapTap says: sure, whatever the titles.
                    let exact: Vec<Found> = items
                        .iter()
                        .filter(|item| video.is_some() && item.made_for.as_deref() == video)
                        .map(|item| Found { score: 1.0, ..item.clone() })
                        .collect();
                    merge(&mut found, exact);
                    merge(&mut found, fitting(items, title));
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

    fn search_eroscripts(&self, proxy_url: &str, session: &EroSession, title: &str, video: Option<&str>, thorough: bool) -> Result<Vec<Found>, String> {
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
        let search = format!("{EROSCRIPTS}search.json");
        // A post that links this very video: exact, so nothing else is asked.
        if let Some(video) = video {
            if let Ok(json) = self.ero_get(proxy_url, &search, video, session, "application/json", MAX_ANSWER) {
                let found = eroscripts_by_key(&json, &categories.ids);
                if let Some(best) = found.first() {
                    note(format!("found “{}”, which links this video", best.title));
                    return Ok(found);
                }
            }
        }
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
            let items = eroscripts_items(&json, &categories.ids);
            self.remember(&items);
            merge(&mut found, fitting(items, title));
            // Posts inside collections, unless their topic already fits as a whole.
            let mut posts = eroscripts_posts(&json, title, &categories.ids);
            if posts.is_empty() && thorough {
                // The blurb may stop short of the rest of the title: read the likeliest two.
                for (mut post, _) in post_candidates(&json, title, &categories.ids).into_iter().take(2) {
                    let Some((number, Some(n))) = eroscripts_place(&post.url) else { continue };
                    let url = format!("{EROSCRIPTS}posts/by_number/{number}/{n}.json");
                    let Ok(text) = self.ero_get(proxy_url, &url, "", session, "application/json", MAX_ANSWER) else { break };
                    let covers = post_covers(&text, title);
                    if covers >= POST_COVERS {
                        post.score = post_score(covers);
                        posts.push(post);
                    }
                }
            }
            let posts: Vec<Found> = posts.into_iter().filter(|p| !found.iter().any(|f| p.url.starts_with(&format!("{}/", f.url)))).collect();
            merge(&mut found, posts);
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
        let Some((number, post)) = eroscripts_place(topic) else { return Err("not an EroScripts topic".to_string()) };
        // One post in a collection: only its own files, not the rest of the collection's.
        let links = match post {
            Some(post) => post_script_links(&self.ero_get(proxy_url, &format!("{EROSCRIPTS}posts/by_number/{number}/{post}.json"), "", session, "application/json", MAX_ANSWER)?),
            None => script_links(&self.ero_get(proxy_url, &format!("{topic}.json"), "", session, "application/json", MAX_ANSWER)?),
        };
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
    fn faptap_says_whether_a_script_may_be_downloaded_and_which_video_it_was_made_for() {
        let json = r#"{"data":{"videos":[
            {"id":"1","name":"Skylar Vox","duration":841,"script":{"total_actions":2097},"downloadable":false,
             "stream_url":"https://www.pornhub.com/view_video.php?viewkey=665f321092361"},
            {"id":"2","name":"Other","duration":60,"script":{"total_actions":9},"downloadable":true}]}}"#;
        let items = faptap_items(json);
        assert!(!items[0].downloadable);
        assert_eq!(items[0].made_for, video_key("https://www.pornhub.com/view_video.php?viewkey=665f321092361"));
        assert!(items[0].made_for.is_some());
        assert!(items[1].downloadable && items[1].made_for.is_none());
        // What is sent to the app says whether it can play here; which video stays inside.
        let sent = serde_json::to_value(&items[0]).unwrap();
        assert_eq!(sent["downloadable"], false);
        assert!(sent.get("made_for").is_none());
    }

    #[test]
    fn a_title_too_plain_to_search_asks_nobody() {
        let online = Online::default();
        // No proxy is running: had it asked, this would be an error.
        assert_eq!(online.lookup("http://127.0.0.1:9", None, "HD 1080p", None, true).map(|f| f.len()), Ok(0));
    }

    const SITE: &str = r#"{"categories":[
        {"id":2,"slug":"site-feedback","name":"Site Feedback"},
        {"id":7,"slug":"scripts","name":"Scripts"},
        {"id":11,"slug":"free-scripts","name":"Free Scripts","parent_category_id":7},
        {"id":13,"slug":"paid","name":"Paid","parent_category_id":7},
        {"id":14,"slug":"script-requests","name":"Script Requests"},
        {"id":34,"slug":"review-scripts","name":"Script Reviews","parent_category_id":32}]}"#;

    #[test]
    fn script_categories_leave_out_reviews_requests_and_paid_scripts() {
        let categories = script_categories(SITE);
        let mut ids: Vec<u64> = categories.ids.into_iter().collect();
        ids.sort();
        assert_eq!(ids, [7, 11], "paid scripts are left out");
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
        assert_eq!(quick[0], "lana rhoades bouncing", "the words that name the scene, not stepsis or S5:E2");
        let piss = ero_queries("\"you got Piss all over my Ass!\" Lana Rhoades Tells Stepbro - S5:E2 - Pornhub.com", false);
        assert_eq!(piss[0], "piss lana rhoades", "{piss:?}");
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
        assert!(is_eroscripts_topic("https://discuss.eroscripts.com/t/a-b/42/7"), "one post in a topic");
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com/t/a-b/42/7/8"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com/t/a-b/42/x"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com/t/A/42"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com.evil.example/t/a/42"));
        assert!(!is_eroscripts_topic("https://discuss.eroscripts.com/u/someone"));
        assert!(is_faptap_video("https://faptap.net/v/123"));
        assert!(!is_faptap_video("https://faptap.net/v/12a"));
        assert!(!is_faptap_video("https://faptap.net/v/"));
    }

    fn item(site: &'static str, url: &str, title: &str) -> Found {
        Found { site, title: title.into(), url: url.into(), actions: 100, duration_ms: 0, score: 0.0, downloadable: site == "EroScripts", made_for: None }
    }

    #[test]
    fn the_index_matches_a_title_another_site_wrote_differently() {
        let online = Online::default();
        online.remember(&[
            item("FapTap", "https://faptap.net/v/1", "Step Sis - Lana Rhoades Big Ass Bouncing On My Cock S5:E2"),
            item("FapTap", "https://faptap.net/v/2", "Lana Rhoades - Pool Party Threesome"),
            item("EroScripts", "https://discuss.eroscripts.com/t/x/3", "Riley Reid - Morning Swim"),
        ]);
        let found = online.known("Lana Rhodes - Stepsister bounces her big ass on my cock", false);
        assert_eq!(found.iter().map(|f| f.url.as_str()).collect::<Vec<_>>(), ["https://faptap.net/v/1"]);
        assert!(online.known("Riley Reid Morning Swim", false).is_empty(), "EroScripts only with its sign-in");
        assert_eq!(online.known("Riley Reid Morning Swim", true).len(), 1);
        // Sure enough: no site is asked (no proxy runs, so asking would fail).
        let looked = online.lookup("http://127.0.0.1:9", None, "Step Sis Lana Rhoades Big Ass Bouncing On My Cock S5:E2", None, false).unwrap();
        assert_eq!(looked[0].url, "https://faptap.net/v/1");
        let unsaved = online.take_unsaved();
        assert_eq!(unsaved.len(), 3);
        assert!(online.take_unsaved().is_empty());
        let fresh = Online::default();
        fresh.load_index(unsaved);
        assert!(fresh.index_loaded() && fresh.take_unsaved().is_empty(), "what was read is not saved again");
        assert_eq!(fresh.known("Lana Rhoades Pool Party Threesome", false).len(), 1);
    }

    #[test]
    fn a_page_of_one_performer_gets_one_wide_search_for_them() {
        let titles: Vec<String> = [
            "Step Sis - Lana Rhoades Big Ass Bouncing On My Cock S5:E2",
            "Lana Rhoades Gets Fucked Hard By Her Boyfriend",
            "Brazzers - Lana Rhoades Big Tits at Work",
            "Lana Rhoades POV compilation",
            "Riley Reid Morning Swim",
        ]
        .map(String::from)
        .into();
        assert_eq!(broad_queries(&titles), ["lana rhoades"]);
        assert!(broad_queries(&titles[3..]).is_empty(), "two titles share nothing worth a search");
    }

    /// Shaped as the forum answered "lana rhoades stepsis": the scene is one post in an
    /// archive topic whose title says nothing of it.
    const POSTS: &str = r#"{"topics":[
        {"id":14556,"title":"Script posts from infrequent posters on RTS","slug":"script-posts-from-infrequent-posters-on-rts","category_id":20},
        {"id":15099,"title":"My realsync scripts...public release (28 scripts)","slug":"my-realsync-scripts","category_id":13},
        {"id":777,"title":"Lana Rhoades paid pack","slug":"paid-pack","category_id":15}],
      "posts":[
        {"topic_id":14556,"post_number":186,"blurb":"??(Launch) LANA RHOADES - BRATTY SIS - danda Lana Rhoades is annoyed that her stepbrother Tony pissed all over the toilet seat. She demands that he clean the pee up, including what's on her big ass. He is totally turned on by his stepsister's bottom. While Lana's back is turned, he starts jacking..."},
        {"topic_id":15099,"post_number":1,"blurb":"It was great being a part of of the realsync team, and they are a bunch of great guys. BUY THEIR STUFF. Anyway, I am releasing my scripts publicly."},
        {"topic_id":777,"post_number":3,"blurb":"Lana Rhoades - Bratty Sis - stepbrother pissed all over the toilet seat, big ass"}]}"#;

    #[test]
    fn a_scene_kept_in_a_collection_is_found_by_its_post() {
        let free: HashSet<u64> = [5, 13, 14, 20, 21].into();
        let found = eroscripts_posts(POSTS, "\"you got Piss all over my Ass!\" Lana Rhoades Tells Stepbro - S5:E2 - Pornhub.com", &free);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].url, "https://discuss.eroscripts.com/t/script-posts-from-infrequent-posters-on-rts/14556/186");
        assert!(found[0].title.starts_with("LANA RHOADES - BRATTY SIS"), "{}", found[0].title);
        assert!(found[0].score >= matching::GOOD_ENOUGH && found[0].score < SURE, "offered, never sure");
        assert!(eroscripts_posts(POSTS, "Lana Rhoades Pool Party Threesome", &free).is_empty(), "another scene of hers");
        assert!(eroscripts_items(POSTS, &free).iter().all(|t| !t.url.contains("paid-pack")), "paid is not in the categories");
    }

    #[test]
    fn a_video_s_own_key_finds_the_post_that_links_it() {
        assert_eq!(video_key("https://www.pornhub.com/view_video.php?viewkey=ph5dd53c6cbe2e4").as_deref(), Some("ph5dd53c6cbe2e4"));
        assert_eq!(video_key("https://www.pornhub.com/view_video.php?pkey=1&viewkey=645b1c998a806#x").as_deref(), Some("645b1c998a806"));
        assert_eq!(video_key("https://www.xvideos.com/video.otkfmab4a01/some_title").as_deref(), Some("otkfmab4a01"));
        assert_eq!(video_key("https://www.xvideos.com/video12345678/some_title").as_deref(), Some("12345678"));
        assert_eq!(video_key("https://www.pornhub.com/video/search?search=lana+rhoades"), None);
        assert_eq!(video_key("https://evil.example/?viewkey=ph1234"), None);
        let json = r#"{"topics":[{"id":179432,"title":"Lana Rhoades still Lets Him FUCK(104)","slug":"lana-rhoades-still","category_id":14}],
            "posts":[{"topic_id":179432,"post_number":1,"blurb":"https://www.pornhub.com/view_video.php?viewkey=ph5dd53c6cbe2e4"}]}"#;
        let found = eroscripts_by_key(json, &[14].into());
        assert_eq!((found[0].url.as_str(), found[0].score), ("https://discuss.eroscripts.com/t/lana-rhoades-still/179432", 1.0));
        assert!(eroscripts_by_key(json, &[15].into()).is_empty());
    }

    #[test]
    fn one_post_s_script_files_are_read_from_it_alone() {
        let json = r#"{"id":31908,"cooked":"<h2>LANA RHOADES - BRATTY SIS</h2><p><strong><a href=\"/uploads/short-url/vKQ.funscript\">BrattySis Lana Rhoades - Pornhubcom.funscript</a></strong></p>"}"#;
        assert_eq!(post_script_links(json), [("https://discuss.eroscripts.com/uploads/short-url/vKQ.funscript".to_string(), "BrattySis Lana Rhoades - Pornhubcom.funscript".to_string())]);
        assert_eq!(eroscripts_place("https://discuss.eroscripts.com/t/x/14556/186"), Some((14556, Some(186))));
        assert_eq!(eroscripts_place("https://discuss.eroscripts.com/t/x/14556"), Some((14556, None)));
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
