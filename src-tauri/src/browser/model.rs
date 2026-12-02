use serde::Serialize;

pub const MAX_TABS: usize = 50;
pub const NEW_TAB_TITLE: &str = "New tab";

/// A plain-HTTP load that is being retried over HTTPS.
#[derive(Clone, Debug, PartialEq)]
pub struct Upgrade {
    /// The address the page or the user asked for.
    pub http_url: String,
    /// The engine's id of the HTTPS load, once it has started.
    pub nav_id: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TabInfo {
    pub id: u32,
    /// Empty until the tab has been told to load something (it then shows the start page).
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub audible: bool,
    /// The registrable domain of `url`, or empty. What the blocking switch applies to.
    pub site: String,
    /// Requests blocked since this tab last started loading a page.
    pub blocked: u32,
    /// Set when the secure version of this address could not be loaded: the plain-HTTP
    /// address the user may choose to continue to.
    pub http_warning: Option<String>,
    /// The address of the top-level load in progress, without fragment. Tells the request
    /// hook which document request is the page itself.
    #[serde(skip)]
    pub main_nav: String,
    #[serde(skip)]
    pub upgrade: Option<Upgrade>,
    /// A video is playing, possibly muted. Only used to pause the idle lock.
    #[serde(skip)]
    pub playing: bool,
}

impl TabInfo {
    /// A plain-HTTP load was cancelled; its HTTPS twin is about to be started.
    pub fn upgrade_started(&mut self, http_url: &str) {
        self.upgrade = Some(Upgrade { http_url: http_url.to_string(), nav_id: None });
        self.http_warning = None;
    }

    /// A load that was not cancelled is starting (or being redirected) under id `nav_id`.
    pub fn navigation_started(&mut self, nav_id: u64) {
        self.http_warning = None;
        let keep = match &mut self.upgrade {
            Some(upgrade) if upgrade.nav_id.is_none() => {
                upgrade.nav_id = Some(nav_id);
                true
            }
            Some(upgrade) => upgrade.nav_id == Some(nav_id),
            None => false,
        };
        if !keep {
            self.upgrade = None;
        }
    }

    /// True if `nav_id` is the HTTPS twin of a plain-HTTP load.
    pub fn is_upgraded_load(&self, nav_id: u64) -> bool {
        self.upgrade.as_ref().is_some_and(|upgrade| upgrade.nav_id == Some(nav_id))
    }

    /// True between cancelling a plain-HTTP load and the start of its HTTPS twin.
    pub fn awaiting_upgrade(&self) -> bool {
        self.upgrade.as_ref().is_some_and(|upgrade| upgrade.nav_id.is_none())
    }

    /// The HTTPS twin cannot be used: ask the user about the plain address.
    pub fn upgrade_failed(&mut self) {
        if let Some(upgrade) = self.upgrade.take() {
            self.http_warning = Some(upgrade.http_url);
        }
    }

    /// Load `nav_id` ended. `cancelled` means it was stopped, not that the site failed.
    pub fn navigation_completed(&mut self, nav_id: u64, success: bool, cancelled: bool) {
        if !self.is_upgraded_load(nav_id) {
            return;
        }
        if success || cancelled {
            self.upgrade = None;
        } else {
            self.upgrade_failed();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TabsSnapshot {
    pub tabs: Vec<TabInfo>,
    pub active: Option<u32>,
}

/// A rectangle in physical pixels, relative to the window's client area.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub fn to_physical(x: f64, y: f64, width: f64, height: f64, scale: f64) -> Rect {
    Rect {
        x: (x * scale).round() as i32,
        y: (y * scale).round() as i32,
        width: (width * scale).round().max(0.0) as i32,
        height: (height * scale).round().max(0.0) as i32,
    }
}

#[derive(Default)]
pub struct TabList {
    tabs: Vec<TabInfo>,
    active: Option<u32>,
    last_id: u32,
}

impl TabList {
    pub fn open(&mut self, activate: bool) -> Option<u32> {
        if self.tabs.len() >= MAX_TABS {
            return None;
        }
        self.last_id += 1;
        let id = self.last_id;
        self.tabs.push(TabInfo {
            id,
            url: String::new(),
            title: NEW_TAB_TITLE.to_string(),
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            audible: false,
            site: String::new(),
            blocked: 0,
            http_warning: None,
            main_nav: String::new(),
            upgrade: None,
            playing: false,
        });
        if activate || self.active.is_none() {
            self.active = Some(id);
        }
        Some(id)
    }

    pub fn close(&mut self, id: u32) -> bool {
        let Some(position) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tabs.remove(position);
        if self.active == Some(id) {
            let next = self.tabs.get(position).map(|t| t.id);
            let previous = position.checked_sub(1).and_then(|p| self.tabs.get(p)).map(|t| t.id);
            self.active = next.or(previous);
        }
        true
    }

    pub fn activate(&mut self, id: u32) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    pub fn cycle(&mut self, forward: bool) -> Option<u32> {
        let count = self.tabs.len();
        if count == 0 {
            return None;
        }
        let current = self
            .active
            .and_then(|id| self.tabs.iter().position(|t| t.id == id))
            .unwrap_or(0);
        let next = if forward { (current + 1) % count } else { (current + count - 1) % count };
        self.active = Some(self.tabs[next].id);
        self.active
    }

    pub fn update(&mut self, id: u32, f: impl FnOnce(&mut TabInfo)) -> bool {
        match self.tabs.iter_mut().find(|t| t.id == id) {
            Some(tab) => {
                f(tab);
                true
            }
            None => false,
        }
    }

    pub fn get(&self, id: u32) -> Option<&TabInfo> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn active(&self) -> Option<u32> {
        self.active
    }

    pub fn media_active(&self) -> bool {
        self.tabs.iter().any(|t| t.audible || t.playing)
    }

    pub fn snapshot(&self) -> TabsSnapshot {
        TabsSnapshot { tabs: self.tabs.clone(), active: self.active }
    }

    pub fn clear(&mut self) {
        self.tabs.clear();
        self.active = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_tab_becomes_active_even_if_not_asked() {
        let mut list = TabList::default();
        let a = list.open(false).unwrap();
        assert_eq!(list.active(), Some(a));
        let tab = list.get(a).unwrap();
        assert_eq!(tab.title, NEW_TAB_TITLE);
        assert_eq!(tab.url, "");
        assert!(!tab.loading);
    }

    #[test]
    fn background_tabs_do_not_steal_focus_and_ids_are_never_reused() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(false).unwrap();
        assert_eq!(list.active(), Some(a));
        assert!(list.close(b));
        let c = list.open(true).unwrap();
        assert_ne!(c, b);
        assert_eq!(list.active(), Some(c));
    }

    #[test]
    fn closing_the_active_tab_activates_the_next_then_the_previous() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(true).unwrap();
        let c = list.open(true).unwrap();
        list.activate(b);
        assert!(list.close(b));
        assert_eq!(list.active(), Some(c));
        assert!(list.close(c));
        assert_eq!(list.active(), Some(a));
        assert!(list.close(a));
        assert_eq!(list.active(), None);
        assert!(!list.close(a));
    }

    #[test]
    fn closing_a_background_tab_keeps_the_active_one() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(true).unwrap();
        assert!(list.close(a));
        assert_eq!(list.active(), Some(b));
    }

    #[test]
    fn activate_rejects_unknown_ids() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        assert!(!list.activate(a + 100));
        assert_eq!(list.active(), Some(a));
    }

    #[test]
    fn cycle_wraps_both_ways() {
        let mut list = TabList::default();
        assert_eq!(list.cycle(true), None);
        let a = list.open(true).unwrap();
        let b = list.open(false).unwrap();
        let c = list.open(false).unwrap();
        assert_eq!(list.cycle(true), Some(b));
        assert_eq!(list.cycle(true), Some(c));
        assert_eq!(list.cycle(true), Some(a));
        assert_eq!(list.cycle(false), Some(c));
    }

    #[test]
    fn the_tab_limit_is_enforced() {
        let mut list = TabList::default();
        for _ in 0..MAX_TABS {
            assert!(list.open(false).is_some());
        }
        assert_eq!(list.open(false), None);
    }

    #[test]
    fn update_changes_one_tab_and_reports_unknown_ids() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        assert!(list.update(a, |t| t.title = "Hello".into()));
        assert_eq!(list.get(a).unwrap().title, "Hello");
        assert!(!list.update(a + 1, |t| t.title = "x".into()));
    }

    #[test]
    fn media_is_active_when_any_tab_is_audible_or_playing() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        let b = list.open(false).unwrap();
        assert!(!list.media_active());
        list.update(b, |t| t.playing = true);
        assert!(list.media_active());
        list.update(b, |t| t.playing = false);
        list.update(a, |t| t.audible = true);
        assert!(list.media_active());
        list.close(a);
        assert!(!list.media_active());
    }

    #[test]
    fn snapshot_serialises_without_the_playing_flag() {
        let mut list = TabList::default();
        let a = list.open(true).unwrap();
        list.update(a, |t| t.playing = true);
        let json = serde_json::to_value(list.snapshot()).unwrap();
        assert_eq!(json["active"], a);
        assert_eq!(json["tabs"][0]["title"], NEW_TAB_TITLE);
        assert!(json["tabs"][0].get("playing").is_none());
        assert_eq!(json["tabs"][0]["audible"], false);
    }

    #[test]
    fn a_new_tab_has_nothing_blocked_and_no_warning() {
        let mut list = TabList::default();
        let id = list.open(true).unwrap();
        let tab = list.get(id).unwrap();
        assert_eq!((tab.site.as_str(), tab.blocked, &tab.http_warning), ("", 0, &None));
        let json = serde_json::to_value(tab).unwrap();
        assert_eq!(json["blocked"], 0);
        assert_eq!(json["site"], "");
        assert!(json["http_warning"].is_null());
        assert!(json.get("main_nav").is_none(), "internal field leaked to the UI");
    }

    fn tab() -> TabInfo {
        let mut list = TabList::default();
        let id = list.open(true).unwrap();
        list.get(id).unwrap().clone()
    }

    #[test]
    fn a_failed_secure_load_asks_about_the_plain_address() {
        let mut tab = tab();
        tab.upgrade_started("http://example.com/");
        tab.navigation_completed(1, false, true); // the cancelled plain load ends
        assert_eq!(tab.http_warning, None);
        tab.navigation_started(2); // the secure load begins
        assert!(tab.is_upgraded_load(2) && !tab.is_upgraded_load(1));
        tab.navigation_started(2); // a redirect inside the same load
        tab.navigation_completed(2, false, false);
        assert_eq!(tab.http_warning.as_deref(), Some("http://example.com/"));
        assert_eq!(tab.upgrade, None);
    }

    #[test]
    fn a_successful_or_stopped_secure_load_asks_nothing() {
        for (success, cancelled) in [(true, false), (false, true)] {
            let mut tab = tab();
            tab.upgrade_started("http://example.com/");
            tab.navigation_started(2);
            tab.navigation_completed(2, success, cancelled);
            assert_eq!((tab.http_warning.clone(), tab.upgrade.clone()), (None, None));
        }
    }

    #[test]
    fn a_secure_load_sent_back_to_plain_http_asks() {
        let mut tab = tab();
        tab.upgrade_started("http://example.com/");
        tab.navigation_started(2);
        tab.upgrade_failed();
        assert_eq!(tab.http_warning.as_deref(), Some("http://example.com/"));
        assert!(!tab.is_upgraded_load(2));
    }

    #[test]
    fn another_navigation_replaces_the_upgrade_and_clears_the_warning() {
        let mut tab = tab();
        tab.upgrade_started("http://example.com/");
        tab.navigation_started(2);
        tab.navigation_started(3); // the user went somewhere else
        tab.navigation_completed(2, false, false);
        assert_eq!((tab.http_warning.clone(), tab.upgrade.clone()), (None, None));
        tab.http_warning = Some("http://old.example/".into());
        tab.navigation_started(4);
        assert_eq!(tab.http_warning, None);
    }

    #[test]
    fn a_tab_waits_while_its_secure_load_has_not_begun() {
        let mut tab = tab();
        assert!(!tab.awaiting_upgrade());
        tab.upgrade_started("http://example.com/");
        assert!(tab.awaiting_upgrade());
        tab.navigation_started(2);
        assert!(!tab.awaiting_upgrade());
    }

    #[test]
    fn clear_empties_the_list() {
        let mut list = TabList::default();
        list.open(true).unwrap();
        list.clear();
        assert_eq!(list.snapshot(), TabsSnapshot { tabs: vec![], active: None });
    }

    #[test]
    fn css_rectangles_scale_to_physical_pixels() {
        assert_eq!(to_physical(10.0, 20.0, 300.0, 200.0, 1.0), Rect { x: 10, y: 20, width: 300, height: 200 });
        assert_eq!(to_physical(10.0, 20.0, 300.0, 200.0, 1.5), Rect { x: 15, y: 30, width: 450, height: 300 });
        assert_eq!(to_physical(0.4, 0.6, 99.5, 0.0, 1.0), Rect { x: 0, y: 1, width: 100, height: 0 });
        assert_eq!(to_physical(-5.0, 0.0, -1.0, 10.0, 2.0), Rect { x: -10, y: 0, width: 0, height: 20 });
    }
}
