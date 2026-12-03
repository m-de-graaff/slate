//! Decides which connections the proxy refuses.
//!
//! The proxy sees a host name and nothing else. The request hook in `browser::engine` sees
//! whole addresses and has already decided about every ordinary request, so it vouches for the
//! host of each request it lets through (`want`). What reaches the proxy with no voucher is
//! what the hook cannot see: WebSockets, preconnects, and the browser engine's own traffic.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::browser::blocker::Blocker;

/// How long a voucher lasts.
pub const WANTED_FOR: Duration = Duration::from_secs(60);
const MAX_WANTED: usize = 4096;
const MAX_KNOWN: usize = 4096;

/// Hosts the browser engine contacts on its own account: experiment configuration, component
/// updates, SmartScreen, telemetry, the new-tab feed. Each entry covers its subdomains.
pub const ENGINE_HOSTS: [&str; 13] = [
    "config.edge.skype.com",
    "edge.microsoft.com",
    "msedge.api.cdp.microsoft.com",
    "smartscreen.microsoft.com",
    "events.data.microsoft.com",
    "pipe.aria.microsoft.com",
    "events.data.msn.com",
    "ntp.msn.com",
    "edgeassetservice.azureedge.net",
    "msedge.b.tlu.dl.delivery.mp.microsoft.com",
    "msedgeextensions.sf.tlu.dl.delivery.mp.microsoft.com",
    "edge-enterprise.activity.windows.com",
    "nelreports.net",
];

pub fn is_engine_host(host: &str) -> bool {
    ENGINE_HOSTS
        .iter()
        .any(|entry| host == *entry || host.strip_suffix(entry).is_some_and(|rest| rest.ends_with('.')))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    Allow,
    /// A browser-engine service host nobody vouched for.
    RefuseService,
    /// A host the lists block entirely and nobody vouched for.
    RefuseFilter,
}

/// The whole decision. `listed` and `relaxed` are only asked when they matter.
pub fn decide(
    wanted: bool,
    engine_host: bool,
    listed: impl FnOnce() -> bool,
    relaxed: impl FnOnce() -> bool,
) -> Verdict {
    if wanted {
        Verdict::Allow
    } else if engine_host {
        Verdict::RefuseService
    } else if listed() && !relaxed() {
        Verdict::RefuseFilter
    } else {
        Verdict::Allow
    }
}

enum Ask {
    Install(Vec<u8>),
    Listed(String, mpsc::Sender<bool>),
    Forget,
}

type Relaxed = Box<dyn Fn() -> bool + Send + Sync>;

pub struct Gate {
    wanted: Mutex<HashMap<String, Instant>>,
    asks: mpsc::Sender<Ask>,
    relaxed: OnceLock<Relaxed>,
    refused_service: AtomicU64,
    refused_filter: AtomicU64,
    /// Debug builds only: every host that arrived with no voucher, for the self-test.
    #[cfg(debug_assertions)]
    unvouched: Mutex<Vec<(String, Verdict)>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The filter engine cannot move between threads, so the proxy's copy lives on a thread of its
/// own and is asked through a channel. Answers are remembered until the next install.
fn answer(asks: mpsc::Receiver<Ask>) {
    let mut blocker: Option<Blocker> = None;
    let mut known: HashMap<String, bool> = HashMap::new();
    for ask in asks {
        match ask {
            Ask::Install(bytes) => {
                blocker = Blocker::from_serialized(&bytes);
                known.clear();
            }
            Ask::Forget => known.clear(),
            Ask::Listed(host, reply) => {
                if known.len() >= MAX_KNOWN {
                    known.clear();
                }
                let listed = *known
                    .entry(host)
                    .or_insert_with_key(|host| blocker.as_ref().is_some_and(|blocker| blocker.blocks_host(host)));
                let _ = reply.send(listed);
            }
        }
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    pub fn new() -> Self {
        let (asks, receiver) = mpsc::channel();
        thread::spawn(move || answer(receiver));
        Self {
            wanted: Mutex::new(HashMap::new()),
            asks,
            relaxed: OnceLock::new(),
            refused_service: AtomicU64::new(0),
            refused_filter: AtomicU64::new(0),
            #[cfg(debug_assertions)]
            unvouched: Mutex::new(Vec::new()),
        }
    }

    /// Vouches for `host`: a page request to it was just let through.
    pub fn want(&self, host: &str) {
        self.want_at(host, Instant::now());
    }

    fn want_at(&self, host: &str, now: Instant) {
        let mut wanted = lock(&self.wanted);
        if wanted.len() >= MAX_WANTED {
            wanted.retain(|_, at| now.duration_since(*at) < WANTED_FOR);
        }
        wanted.insert(host.to_ascii_lowercase(), now);
    }

    fn is_wanted_at(&self, host: &str, now: Instant) -> bool {
        lock(&self.wanted).get(host).is_some_and(|at| now.duration_since(*at) < WANTED_FOR)
    }

    /// Gives the proxy's filter engine new lists, as `Blocker::serialize` wrote them.
    pub fn install(&self, bytes: Vec<u8>) {
        let _ = self.asks.send(Ask::Install(bytes));
    }

    /// Sets the question "is a site with blocking switched off open right now?". Once.
    pub fn set_relaxed(&self, relaxed: impl Fn() -> bool + Send + Sync + 'static) {
        let _ = self.relaxed.set(Box::new(relaxed));
    }

    /// Forgets every voucher and every host that was asked about. Called on every lock.
    pub fn forget(&self) {
        lock(&self.wanted).clear();
        let _ = self.asks.send(Ask::Forget);
        #[cfg(debug_assertions)]
        lock(&self.unvouched).clear();
    }

    fn listed(&self, host: &str) -> bool {
        let (reply, answer) = mpsc::channel();
        if self.asks.send(Ask::Listed(host.to_string(), reply)).is_err() {
            return false;
        }
        answer.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    }

    /// Whether a connection to `host` may be made. Counts refusals.
    pub fn check(&self, host: &str) -> Verdict {
        let host = host.to_ascii_lowercase();
        let wanted = self.is_wanted_at(&host, Instant::now());
        let verdict = decide(
            wanted,
            is_engine_host(&host),
            || self.listed(&host),
            || self.relaxed.get().is_some_and(|relaxed| relaxed()),
        );
        match verdict {
            Verdict::RefuseService => {
                self.refused_service.fetch_add(1, Ordering::Relaxed);
            }
            Verdict::RefuseFilter => {
                self.refused_filter.fetch_add(1, Ordering::Relaxed);
            }
            Verdict::Allow => {}
        }
        #[cfg(debug_assertions)]
        if !wanted {
            let mut log = lock(&self.unvouched);
            if log.len() < 1000 {
                log.push((host, verdict));
            }
        }
        verdict
    }

    /// Connections refused since launch: (to engine services, to listed hosts).
    pub fn counts(&self) -> (u64, u64) {
        (self.refused_service.load(Ordering::Relaxed), self.refused_filter.load(Ordering::Relaxed))
    }

    #[cfg(debug_assertions)]
    pub fn unvouched(&self) -> Vec<(String, Verdict)> {
        lock(&self.unvouched).clone()
    }

    #[cfg(debug_assertions)]
    pub fn vouched(&self) -> usize {
        lock(&self.wanted).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate_with(rules: &str) -> Gate {
        let gate = Gate::new();
        gate.install(Blocker::from_lists(&[rules]).serialize());
        gate
    }

    #[test]
    fn the_decision_is_taken_in_order() {
        let never = || -> bool { panic!("must not be asked") };
        assert_eq!(decide(true, true, never, never), Verdict::Allow);
        assert_eq!(decide(false, true, never, never), Verdict::RefuseService);
        assert_eq!(decide(false, false, || false, never), Verdict::Allow);
        assert_eq!(decide(false, false, || true, || false), Verdict::RefuseFilter);
        assert_eq!(decide(false, false, || true, || true), Verdict::Allow);
    }

    #[test]
    fn engine_hosts_cover_their_subdomains_and_nothing_else() {
        for host in ["config.edge.skype.com", "edge.microsoft.com", "nav.smartscreen.microsoft.com", "a.b.nelreports.net"] {
            assert!(is_engine_host(host), "{host}");
        }
        for host in ["www.microsoft.com", "notsmartscreen.microsoft.com", "edge.microsoft.com.example.org", "skype.com", ""] {
            assert!(!is_engine_host(host), "{host}");
        }
    }

    #[test]
    fn a_voucher_lasts_a_minute() {
        let gate = Gate::new();
        let start = Instant::now();
        gate.want_at("CDN.example.com", start);
        assert!(gate.is_wanted_at("cdn.example.com", start + Duration::from_secs(59)));
        assert!(!gate.is_wanted_at("cdn.example.com", start + Duration::from_secs(61)));
        assert!(!gate.is_wanted_at("other.example.com", start));
    }

    #[test]
    fn a_listed_host_is_refused_until_a_page_request_vouches_for_it() {
        let gate = gate_with("||ads.example.com^");
        assert_eq!(gate.check("ads.example.com"), Verdict::RefuseFilter);
        assert_eq!(gate.check("ADS.example.com"), Verdict::RefuseFilter);
        assert_eq!(gate.check("cdn.example.com"), Verdict::Allow);
        gate.want("ads.example.com");
        assert_eq!(gate.check("ads.example.com"), Verdict::Allow);
        assert_eq!(gate.counts(), (0, 2));
    }

    #[test]
    fn nothing_is_listed_before_lists_are_installed() {
        assert_eq!(Gate::new().check("ads.example.com"), Verdict::Allow);
    }

    #[test]
    fn an_engine_host_is_refused_unless_a_page_asked_for_it() {
        let gate = Gate::new();
        assert_eq!(gate.check("config.edge.skype.com"), Verdict::RefuseService);
        gate.want("config.edge.skype.com");
        assert_eq!(gate.check("config.edge.skype.com"), Verdict::Allow);
        assert_eq!(gate.counts(), (1, 0));
    }

    #[test]
    fn while_blocking_is_off_somewhere_listed_hosts_pass_but_engine_hosts_do_not() {
        let gate = gate_with("||ads.example.com^");
        gate.set_relaxed(|| true);
        assert_eq!(gate.check("ads.example.com"), Verdict::Allow);
        assert_eq!(gate.check("config.edge.skype.com"), Verdict::RefuseService);
    }

    #[test]
    fn forgetting_withdraws_every_voucher() {
        let gate = gate_with("||ads.example.com^");
        gate.want("ads.example.com");
        gate.forget();
        assert_eq!(gate.check("ads.example.com"), Verdict::RefuseFilter);
        // New lists replace remembered answers.
        gate.install(Blocker::from_lists(&["||other.example^"]).serialize());
        assert_eq!(gate.check("ads.example.com"), Verdict::Allow);
    }
}
