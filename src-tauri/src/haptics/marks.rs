//! Marks on web pages: video links that a script in the user's own folder fits get a small
//! "Script" badge, and the page can be narrowed to only those. Off unless the user turns it on:
//! the page can see the marks, though never the scripts' names. With looking online on too,
//! the other links are looked up online (FapTap, and EroScripts while the user is signed in to
//! it), a few at a time, on any site, and the ones found get a badge naming the site.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use slate_core::{matching, scripts};
use tauri::{AppHandle, Manager};

use super::Haptics;

/// How often the page in front is looked at again: pages load more videos as they scroll.
const EVERY: Duration = Duration::from_millis(2500);

/// Finds links with a picture in them (video thumbnails) not seen before, numbers them, and
/// returns each number with the words around it: the link's title, the picture's alt text, or
/// the text of the card it sits in. Links not shown (in a closed menu, say) are left for later:
/// a match there would be invisible, and narrowing to it would hide everything.
pub const SCAN: &str = "(() => {
  const out = [];
  let next = window.__slateMarkNext || 0;
  for (const a of document.querySelectorAll('a[href]')) {
    if (out.length >= 300) break;
    if (a.dataset.slateSeen !== undefined) continue;
    const pic = a.querySelector('img, video, picture');
    if (!pic || a.getClientRects().length === 0) continue;
    a.dataset.slateSeen = String(next);
    const card = a.closest('li, article') || a.parentElement || a;
    const text = [a.getAttribute('title'), a.getAttribute('aria-label'), pic.getAttribute('alt'), (card.innerText || '').slice(0, 200)]
      .filter(Boolean).join(' ').trim().slice(0, 400);
    if (text.length > 3) out.push([next, text]);
    next++;
  }
  window.__slateMarkNext = next;
  return out;
})()";

/// The script that badges links `ids` (a script in the folder) and `online` (one on the site
/// named with it) and narrows the page to them while `only` is on. Narrowing hides only cards
/// in lists of videos (three cards or more side by side), never a lone picture link like the
/// site's logo, nor a card holding a marked one. Returns how many links are marked.
pub fn mark_script(ids: &[u32], online: &[(u32, &'static str)], only: bool) -> String {
    let ids = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    let online = serde_json::to_string(online).unwrap_or_else(|_| "[]".into());
    format!(
        "((ids, online, only) => {{
  if (!document.getElementById('slate-marks')) {{
    const s = document.createElement('style');
    s.id = 'slate-marks';
    s.textContent = '.slate-mark{{position:absolute;top:6px;left:6px;z-index:2147483646;padding:1px 7px;border-radius:5px;background:rgba(10,10,12,.85);color:#9aa2f5;font:600 11px/17px system-ui,sans-serif;letter-spacing:.01em;pointer-events:none}}html.slate-only [data-slate-card]:not([data-slate-match]):not(:has([data-slate-match])){{display:none!important}}';
    (document.head || document.documentElement).append(s);
  }}
  const cardOf = (a) => a.closest('li, article') || a.parentElement || a;
  const badge = (id, label) => {{
    const a = document.querySelector('a[data-slate-seen=\"' + id + '\"]');
    if (!a) return;
    cardOf(a).dataset.slateMatch = '1';
    const pic = a.querySelector('img, video, picture');
    const host = (pic && pic.parentElement) || a;
    if (host.querySelector(':scope > .slate-mark')) return;
    if (getComputedStyle(host).position === 'static') host.style.position = 'relative';
    const mark = document.createElement('span');
    mark.className = 'slate-mark';
    mark.textContent = label;
    host.append(mark);
  }};
  for (const id of ids) badge(id, 'Script');
  for (const [id, site] of online) badge(id, site);
  const lists = new Map();
  for (const a of document.querySelectorAll('a[data-slate-seen]')) {{
    const card = cardOf(a);
    const list = card.parentElement;
    if (!list) continue;
    if (!lists.has(list)) lists.set(list, new Set());
    lists.get(list).add(card);
  }}
  for (const cards of lists.values()) if (cards.size >= 3) for (const card of cards) card.dataset.slateCard = '1';
  document.documentElement.classList.toggle('slate-only', only);
  return document.querySelectorAll('[data-slate-match]').length;
}})({ids}, {online}, {only})"
    )
}

/// What is marked on the page in front.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageMarks {
    pub tab: u32,
    pub page: String,
    pub count: usize,
    pub only: bool,
    /// Video links seen on the page.
    pub links: usize,
    /// Links the folder had nothing for, still to be looked up online.
    waiting: Vec<(u32, String)>,
    /// Lookups made for this page.
    pub asked: usize,
    /// Links matched so far, here or online, with or without a script.
    pub checked: usize,
    /// The page's wide searches were made.
    broadened: bool,
}

impl PageMarks {
    /// Links still to be looked up online, as far as the page's limit goes.
    pub fn pending(&self) -> usize {
        self.waiting.len().min(ASK_PER_PAGE.saturating_sub(self.asked))
    }
}

/// Lookups online per look at a page, and per page in all.
const ASK_PER_LOOK: usize = 8;
const ASK_PER_PAGE: usize = 40;

#[derive(Default)]
pub struct Marks {
    page: Mutex<PageMarks>,
    running: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Marks {
    /// The marks on the page tab `tab` shows now, if they are known.
    pub fn of(&self, tab: u32, page: &str) -> Option<PageMarks> {
        let marks = lock(&self.page);
        (marks.tab == tab && marks.page == page).then(|| marks.clone())
    }

    pub fn clear(&self) {
        *lock(&self.page) = PageMarks::default();
    }

    /// Shows only the marked videos on the page tab `tab` shows, or everything again.
    pub fn set_only(&self, app: &AppHandle, tab: u32, page: &str, only: bool) {
        {
            let mut marks = lock(&self.page);
            if marks.tab != tab || marks.page != page {
                *marks = PageMarks { tab, page: page.to_string(), ..PageMarks::default() };
            }
            marks.only = only;
        }
        crate::browser::run_script(app, tab, mark_script(&[], &[], only), |_| {});
    }

    /// Starts looking at pages, unless already looking. Stops by itself once the user turns
    /// marks off, or has neither a folder nor looking online.
    pub fn start(app: &AppHandle) {
        let haptics = app.state::<Haptics>();
        if haptics.marks.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        thread::spawn(move || {
            let haptics = app.state::<Haptics>();
            loop {
                let prefs = super::lock(&haptics.prefs).clone();
                if !prefs.mark_pages || (prefs.folder.trim().is_empty() && !prefs.online) {
                    haptics.marks.running.store(false, Ordering::SeqCst);
                    return;
                }
                look_once(&app, &haptics, &prefs);
                thread::sleep(EVERY);
            }
        });
    }
}

/// Marks what is new on the page in front.
fn look_once(app: &AppHandle, haptics: &Haptics, prefs: &super::Prefs) {
    let Some(tab) = crate::browser::active_tab(app) else { return };
    let Some(url) = crate::browser::tab_url(app, tab).filter(|u| u.starts_with("https://") || u.starts_with("http://")) else {
        return;
    };
    let page = scripts::page_key(&url);
    let only = {
        let mut marks = lock(&haptics.marks.page);
        if marks.tab != tab || marks.page != page {
            *marks = PageMarks { tab, page: page.clone(), ..PageMarks::default() };
        }
        marks.only
    };
    let (tx, rx) = mpsc::channel();
    crate::browser::run_script(app, tab, SCAN.to_string(), move |result| {
        let _ = tx.send(result);
    });
    let Ok(Some(result)) = rx.recv_timeout(Duration::from_secs(5)) else { return };
    let links: Vec<(u32, String)> = serde_json::from_str(&result).unwrap_or_default();
    {
        let mut marks = lock(&haptics.marks.page);
        if marks.tab == tab && marks.page == page {
            marks.links += links.len();
        }
    }
    let entries = if prefs.folder.trim().is_empty() { Default::default() } else { haptics.folder.entries(&prefs.folder) };
    let (matched, rest): (Vec<_>, Vec<_>) =
        links.into_iter().partition(|(_, text)| matching::best(text, entries.iter().map(|e| (e.words(), ()))).is_some());
    let matched: Vec<u32> = matched.into_iter().map(|(id, _)| id).collect();
    let found = if prefs.online { look_online(app, haptics, tab, &page, rest) } else { Vec::new() };
    let (tx, rx) = mpsc::channel();
    crate::browser::run_script(app, tab, mark_script(&matched, &found, only), move |result| {
        let _ = tx.send(result);
    });
    if let Ok(Some(count)) = rx.recv_timeout(Duration::from_secs(5)) {
        let mut marks = lock(&haptics.marks.page);
        if marks.tab == tab && marks.page == page {
            marks.count = count.trim().parse().unwrap_or(marks.count);
        }
    }
}

/// Queues `links` for page `page` in tab `tab` and looks up the next few online. Returns the
/// links found, each with the site that has the best match.
fn look_online(app: &AppHandle, haptics: &Haptics, tab: u32, page: &str, links: Vec<(u32, String)>) -> Vec<(u32, &'static str)> {
    let titles: Option<Vec<String>> = {
        let mut marks = lock(&haptics.marks.page);
        if marks.tab != tab || marks.page != page {
            return Vec::new();
        }
        marks.waiting.extend(links);
        if marks.waiting.is_empty() {
            return Vec::new();
        }
        (!marks.broadened).then(|| {
            marks.broadened = true;
            marks.waiting.iter().map(|(_, text)| text.clone()).collect()
        })
    };
    let proxy_url = app.state::<crate::net::Net>().proxy_url();
    let ero = super::eroscripts_session(app);
    let (proxy_url, ero) = (proxy_url.as_str(), ero.as_ref());
    super::sync_index(app);
    // A page of one performer's videos: one wide search for them fills the index, and the
    // page is then matched here instead of one search per video.
    if let Some(titles) = titles {
        let broad = super::online::broad_queries(&titles);
        thread::scope(|scope| {
            for query in &broad {
                scope.spawn(move || haptics.online.browse(proxy_url, ero, query));
            }
        });
        super::sync_index(app);
    }
    let mut found: Vec<(u32, &'static str)> = Vec::new();
    let next: Vec<(u32, String)> = {
        let mut marks = lock(&haptics.marks.page);
        if marks.tab != tab || marks.page != page {
            return Vec::new();
        }
        let before = marks.waiting.len();
        marks.waiting.retain(|(id, text)| match haptics.online.known(text, ero.is_some()).into_iter().find(|f| f.downloadable) {
            Some(best) => {
                found.push((*id, best.site));
                false
            }
            None => true,
        });
        marks.checked += before - marks.waiting.len();
        let take = ASK_PER_LOOK.min(ASK_PER_PAGE.saturating_sub(marks.asked)).min(marks.waiting.len());
        marks.asked += take;
        marks.waiting.drain(..take).collect()
    };
    if next.is_empty() {
        return found;
    }
    let asked = next.len();
    // Side by side: each lookup waits mostly on the network.
    thread::scope(|scope| {
        let handles: Vec<_> = next
            .into_iter()
            .map(|(id, text)| {
                scope.spawn(move || {
                    // FapTap only, side by side: EroScripts takes one search at a time, so on a
                    // list it is searched once for the page (above), not once per video.
                    let found = haptics.online.lookup(proxy_url, None, &text, None, false).ok()?;
                    // Only what Slate can play here: a script that plays on its own site alone is
                    // no use on this page.
                    found.iter().find(|f| f.downloadable).map(|best| (id, best.site))
                })
            })
            .collect();
        found.extend(handles.into_iter().filter_map(|handle| handle.join().ok().flatten()));
    });
    {
        let mut marks = lock(&haptics.marks.page);
        if marks.tab == tab && marks.page == page {
            marks.checked += asked;
        }
    }
    super::sync_index(app);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_script_carries_only_numbers_and_a_switch() {
        let script = mark_script(&[3, 17], &[(5, "FapTap"), (8, "EroScripts")], true);
        assert!(script.ends_with(r#"})([3,17], [[5,"FapTap"],[8,"EroScripts"]], true)"#), "{script}");
        assert!(mark_script(&[], &[], false).ends_with("})([], [], false)"));
        assert!(!script.contains("funscript"), "nothing of the user's scripts reaches the page");
    }
}
