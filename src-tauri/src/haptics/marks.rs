//! Marks on web pages: video links that a script in the user's own folder fits get a small
//! "Script" badge, and the page can be narrowed to only those. Off unless the user turns it on:
//! the page can see the marks, though never the scripts' names.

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
/// the text of the card it sits in.
pub const SCAN: &str = "(() => {
  const out = [];
  let next = window.__slateMarkNext || 0;
  for (const a of document.querySelectorAll('a[href]')) {
    if (out.length >= 300) break;
    if (a.dataset.slateSeen !== undefined) continue;
    const pic = a.querySelector('img, video, picture');
    if (!pic) continue;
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

/// The script that badges links `ids` and narrows the page to them while `only` is on.
/// Returns how many links on the page are marked.
pub fn mark_script(ids: &[u32], only: bool) -> String {
    let ids = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    format!(
        "((ids, only) => {{
  if (!document.getElementById('slate-marks')) {{
    const s = document.createElement('style');
    s.id = 'slate-marks';
    s.textContent = '.slate-mark{{position:absolute;top:6px;left:6px;z-index:2147483646;padding:1px 7px;border-radius:5px;background:rgba(10,10,12,.85);color:#9aa2f5;font:600 11px/17px system-ui,sans-serif;letter-spacing:.01em;pointer-events:none}}html.slate-only [data-slate-card]:not([data-slate-match]){{display:none!important}}';
    (document.head || document.documentElement).append(s);
  }}
  const cardOf = (a) => a.closest('li, article') || a.parentElement || a;
  for (const id of ids) {{
    const a = document.querySelector('a[data-slate-seen=\"' + id + '\"]');
    if (!a) continue;
    cardOf(a).dataset.slateMatch = '1';
    const pic = a.querySelector('img, video, picture');
    const host = (pic && pic.parentElement) || a;
    if (host.querySelector(':scope > .slate-mark')) continue;
    if (getComputedStyle(host).position === 'static') host.style.position = 'relative';
    const mark = document.createElement('span');
    mark.className = 'slate-mark';
    mark.textContent = 'Script';
    host.append(mark);
  }}
  for (const a of document.querySelectorAll('a[data-slate-seen]')) cardOf(a).dataset.slateCard = '1';
  document.documentElement.classList.toggle('slate-only', only);
  return document.querySelectorAll('[data-slate-match]').length;
}})({ids}, {only})"
    )
}

/// What is marked on the page in front.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageMarks {
    pub tab: u32,
    pub page: String,
    pub count: usize,
    pub only: bool,
}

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
        crate::browser::run_script(app, tab, mark_script(&[], only), |_| {});
    }

    /// Starts looking at pages, unless already looking. Stops by itself once the user turns
    /// marks off or no folder is set.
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
                if !prefs.mark_pages || prefs.folder.trim().is_empty() {
                    haptics.marks.running.store(false, Ordering::SeqCst);
                    return;
                }
                look_once(&app, &haptics, &prefs.folder);
                thread::sleep(EVERY);
            }
        });
    }
}

/// Marks what is new on the page in front.
fn look_once(app: &AppHandle, haptics: &Haptics, folder: &str) {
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
    let entries = haptics.folder.entries(folder);
    let matched: Vec<u32> = links
        .into_iter()
        .filter(|(_, text)| matching::best(text, entries.iter().map(|e| (e.words(), ()))).is_some())
        .map(|(id, _)| id)
        .collect();
    let (tx, rx) = mpsc::channel();
    crate::browser::run_script(app, tab, mark_script(&matched, only), move |result| {
        let _ = tx.send(result);
    });
    if let Ok(Some(count)) = rx.recv_timeout(Duration::from_secs(5)) {
        let mut marks = lock(&haptics.marks.page);
        if marks.tab == tab && marks.page == page {
            marks.count = count.trim().parse().unwrap_or(marks.count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_script_carries_only_numbers_and_a_switch() {
        let script = mark_script(&[3, 17], true);
        assert!(script.ends_with("})([3,17], true)"));
        assert!(mark_script(&[], false).ends_with("})([], false)"));
        assert!(!script.contains("funscript"), "nothing of the user's scripts reaches the page");
    }
}
