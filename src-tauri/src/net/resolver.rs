//! Turns site names into addresses without asking Windows: over HTTPS, from a provider the
//! user chooses. Answers are kept in memory only and forgotten on every lock.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver as Lookup};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::net::dnsmsg::{self, TYPE_A, TYPE_AAAA};

/// Who looks site names up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dns {
    Cloudflare,
    AdGuard,
    DnsSb,
    /// Windows' own lookups: not encrypted, and Windows remembers the names.
    System,
}

impl Dns {
    pub const ALL: [Dns; 4] = [Dns::Cloudflare, Dns::AdGuard, Dns::DnsSb, Dns::System];

    /// The name this choice has in `settings.json`.
    pub fn as_setting(self) -> &'static str {
        match self {
            Dns::Cloudflare => "cloudflare",
            Dns::AdGuard => "adguard",
            Dns::DnsSb => "dnssb",
            Dns::System => "system",
        }
    }

    pub fn parse(text: &str) -> Option<Dns> {
        Dns::ALL.into_iter().find(|dns| dns.as_setting() == text)
    }

    /// Where the provider is asked, and the addresses it is reached at. The addresses are
    /// fixed so that reaching the provider needs no lookup of its own.
    fn endpoint(self) -> Option<(&'static str, [Ipv4Addr; 2])> {
        match self {
            Dns::Cloudflare => Some((
                "https://cloudflare-dns.com/dns-query",
                [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(1, 0, 0, 1)],
            )),
            Dns::AdGuard => Some((
                "https://unfiltered.adguard-dns.com/dns-query",
                [Ipv4Addr::new(94, 140, 14, 140), Ipv4Addr::new(94, 140, 14, 141)],
            )),
            Dns::DnsSb => Some((
                "https://doh.dns.sb/dns-query",
                [Ipv4Addr::new(185, 222, 222, 222), Ipv4Addr::new(45, 11, 45, 11)],
            )),
            Dns::System => None,
        }
    }
}

/// Sends one DNS question to a provider and returns the raw answer.
pub type Fetch = Box<dyn Fn(Dns, &[u8]) -> Result<Vec<u8>, ()> + Send + Sync>;

#[derive(Debug, PartialEq)]
pub enum ResolveError {
    /// The name has no address.
    NotFound,
    /// The provider could not be asked. Never answered by Windows instead.
    Unreachable,
}

const MIN_KEEP: u64 = 60;
const MAX_KEEP: u64 = 3600;
/// How long "no such name" is remembered.
const KEEP_MISSING: u64 = 30;
const MAX_REMEMBERED: usize = 2048;

struct Remembered {
    addrs: Vec<IpAddr>,
    until: Instant,
}

pub struct Resolver {
    dns: Mutex<Dns>,
    remembered: Mutex<HashMap<String, Remembered>>,
    fetch: Fetch,
    failures: AtomicU64,
    #[cfg(debug_assertions)]
    test_hosts: Mutex<HashMap<String, IpAddr>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Names of machines on the user's own network. No public provider knows them.
fn is_own_network_name(host: &str) -> bool {
    !host.contains('.') || [".local", ".lan", ".home.arpa"].iter().any(|end| host.ends_with(end))
}

fn system_lookup(host: &str) -> Result<Vec<IpAddr>, ResolveError> {
    let found = (host, 0).to_socket_addrs().map_err(|_| ResolveError::NotFound)?;
    let mut addrs: Vec<IpAddr> = found.map(|addr| addr.ip()).collect();
    addrs.sort_by_key(|ip| ip.is_ipv6());
    addrs.dedup();
    if addrs.is_empty() {
        Err(ResolveError::NotFound)
    } else {
        Ok(addrs)
    }
}

/// Answers every lookup `ureq` makes with fixed addresses.
#[derive(Debug)]
struct Pinned(Vec<IpAddr>);

impl Lookup for Pinned {
    fn resolve(&self, uri: &Uri, _config: &Config, _timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let port = uri.port_u16().unwrap_or(443);
        let mut addrs = self.empty();
        for ip in &self.0 {
            addrs.push(SocketAddr::new(*ip, port));
        }
        Ok(addrs)
    }
}

/// The real thing: one kept-alive HTTPS connection per provider.
fn over_https() -> Fetch {
    let agents: HashMap<Dns, (&'static str, ureq::Agent)> = Dns::ALL
        .into_iter()
        .filter_map(|dns| {
            let (url, ips) = dns.endpoint()?;
            // `proxy(None)`: by default ureq would take a proxy from the environment.
            let config = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(5)))
                .proxy(None)
                .build();
            let pinned = Pinned(ips.into_iter().map(IpAddr::V4).collect());
            Some((dns, (url, ureq::Agent::with_parts(config, DefaultConnector::default(), pinned))))
        })
        .collect();
    Box::new(move |dns, question| {
        let (url, agent) = agents.get(&dns).ok_or(())?;
        let mut response = agent
            .post(*url)
            .header("content-type", "application/dns-message")
            .header("accept", "application/dns-message")
            .send(question)
            .map_err(|_| ())?;
        response.body_mut().read_to_vec().map_err(|_| ())
    })
}

impl Resolver {
    pub fn new(dns: Dns) -> Self {
        Self::with_fetch(dns, over_https())
    }

    pub fn with_fetch(dns: Dns, fetch: Fetch) -> Self {
        Self {
            dns: Mutex::new(dns),
            remembered: Mutex::new(HashMap::new()),
            fetch,
            failures: AtomicU64::new(0),
            #[cfg(debug_assertions)]
            test_hosts: Mutex::new(HashMap::new()),
        }
    }

    pub fn dns(&self) -> Dns {
        *lock(&self.dns)
    }

    /// Changes who is asked. What one provider answered is not reused for another.
    pub fn set_dns(&self, dns: Dns) {
        *lock(&self.dns) = dns;
        self.clear();
    }

    /// Forgets every remembered name.
    pub fn clear(&self) {
        lock(&self.remembered).clear();
    }

    /// Lookups that failed because the provider could not be asked.
    pub fn failures(&self) -> u64 {
        self.failures.load(Ordering::Relaxed)
    }

    /// Debug builds only: a name the self-test's site answers to. No real resolver knows it,
    /// so a page that loads from it proves the lookup happened here.
    #[cfg(debug_assertions)]
    pub fn set_test_host(&self, name: &str, ip: IpAddr) {
        lock(&self.test_hosts).insert(name.to_ascii_lowercase(), ip);
    }

    /// The addresses of `host`, IPv4 first. Blocks while a provider is asked.
    pub fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ResolveError> {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if let Ok(ip) = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        if host == "localhost" || host.ends_with(".localhost") {
            return Ok(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]);
        }
        if host == "invalid" || host.ends_with(".invalid") {
            return Err(ResolveError::NotFound);
        }
        #[cfg(debug_assertions)]
        if let Some(ip) = lock(&self.test_hosts).get(&host) {
            return Ok(vec![*ip]);
        }
        let dns = self.dns();
        if dns == Dns::System || is_own_network_name(&host) {
            return system_lookup(&host);
        }
        if let Some(known) = lock(&self.remembered).get(&host) {
            if known.until > Instant::now() {
                return if known.addrs.is_empty() { Err(ResolveError::NotFound) } else { Ok(known.addrs.clone()) };
            }
        }
        let mut answer = self.ask(dns, &host, TYPE_A)?;
        if answer.addrs.is_empty() {
            answer = self.ask(dns, &host, TYPE_AAAA)?;
        }
        let keep = if answer.addrs.is_empty() { KEEP_MISSING } else { (answer.ttl as u64).clamp(MIN_KEEP, MAX_KEEP) };
        let mut remembered = lock(&self.remembered);
        if remembered.len() >= MAX_REMEMBERED {
            remembered.clear();
        }
        let until = Instant::now() + Duration::from_secs(keep);
        remembered.insert(host, Remembered { addrs: answer.addrs.clone(), until });
        if answer.addrs.is_empty() {
            Err(ResolveError::NotFound)
        } else {
            Ok(answer.addrs)
        }
    }

    fn ask(&self, dns: Dns, host: &str, kind: u16) -> Result<dnsmsg::Answer, ResolveError> {
        let question = dnsmsg::query(host, kind).map_err(|_| ResolveError::NotFound)?;
        // Twice: the provider may have closed the connection that was kept open.
        for _ in 0..2 {
            if let Ok(reply) = (self.fetch)(dns, &question) {
                if let Ok(answer) = dnsmsg::parse(&reply) {
                    return Ok(answer);
                }
            }
        }
        self.failures.fetch_add(1, Ordering::Relaxed);
        Err(ResolveError::Unreachable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    type Asked = Arc<Mutex<Vec<(Dns, u16)>>>;

    /// A DNS response holding `addrs`.
    fn reply(addrs: &[IpAddr], ttl: u32) -> Vec<u8> {
        let mut message = vec![0, 0, 0x81, 0x80, 0, 0, 0, addrs.len() as u8, 0, 0, 0, 0];
        for addr in addrs {
            let (kind, data) = match addr {
                IpAddr::V4(ip) => (TYPE_A, ip.octets().to_vec()),
                IpAddr::V6(ip) => (TYPE_AAAA, ip.octets().to_vec()),
            };
            message.push(0);
            message.extend_from_slice(&kind.to_be_bytes());
            message.extend_from_slice(&[0, 1]);
            message.extend_from_slice(&ttl.to_be_bytes());
            message.extend_from_slice(&(data.len() as u16).to_be_bytes());
            message.extend_from_slice(&data);
        }
        message
    }

    /// A resolver whose provider answers A questions with `v4` and AAAA questions with `v6`,
    /// and the list of questions it was asked.
    fn resolver(v4: Vec<IpAddr>, v6: Vec<IpAddr>) -> (Resolver, Asked) {
        let asked: Asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let fetch: Fetch = Box::new(move |dns, question| {
            let kind = u16::from_be_bytes([question[question.len() - 4], question[question.len() - 3]]);
            lock(&log).push((dns, kind));
            Ok(reply(if kind == TYPE_A { &v4 } else { &v6 }, 300))
        });
        (Resolver::with_fetch(Dns::Cloudflare, fetch), asked)
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn addresses_and_local_names_need_no_lookup() {
        let fetch: Fetch = Box::new(|_, _| panic!("nothing may be asked"));
        let resolver = Resolver::with_fetch(Dns::Cloudflare, fetch);
        assert_eq!(resolver.resolve("93.184.216.34"), Ok(vec![ip("93.184.216.34")]));
        assert_eq!(resolver.resolve("[::1]"), Ok(vec![ip("::1")]));
        assert_eq!(resolver.resolve("localhost"), Ok(vec![ip("127.0.0.1")]));
        assert_eq!(resolver.resolve("A.B.LOCALHOST."), Ok(vec![ip("127.0.0.1")]));
        assert_eq!(resolver.resolve("nothing.invalid"), Err(ResolveError::NotFound));
    }

    #[test]
    fn a_name_is_asked_once_and_then_remembered() {
        let (resolver, asked) = resolver(vec![ip("203.0.113.7"), ip("203.0.113.8")], vec![]);
        let first = resolver.resolve("Example.com");
        assert_eq!(first, Ok(vec![ip("203.0.113.7"), ip("203.0.113.8")]));
        assert_eq!(resolver.resolve("example.com."), first);
        assert_eq!(*lock(&asked), vec![(Dns::Cloudflare, TYPE_A)]);
    }

    #[test]
    fn a_name_with_no_ipv4_address_is_asked_for_ipv6() {
        let (resolver, asked) = resolver(vec![], vec![ip("2001:db8::7")]);
        assert_eq!(resolver.resolve("v6.example"), Ok(vec![ip("2001:db8::7")]));
        assert_eq!(*lock(&asked), vec![(Dns::Cloudflare, TYPE_A), (Dns::Cloudflare, TYPE_AAAA)]);
    }

    #[test]
    fn a_name_that_does_not_exist_is_not_found_and_not_asked_again_at_once() {
        let (resolver, asked) = resolver(vec![], vec![]);
        assert_eq!(resolver.resolve("missing.example"), Err(ResolveError::NotFound));
        assert_eq!(resolver.resolve("missing.example"), Err(ResolveError::NotFound));
        assert_eq!(lock(&asked).len(), 2);
    }

    #[test]
    fn when_the_provider_cannot_be_reached_the_lookup_fails() {
        let tries = Arc::new(AtomicU64::new(0));
        let count = tries.clone();
        let fetch: Fetch = Box::new(move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Err(())
        });
        let resolver = Resolver::with_fetch(Dns::Cloudflare, fetch);
        // `example.com` exists, so Windows would have answered. It must not be asked.
        assert_eq!(resolver.resolve("example.com"), Err(ResolveError::Unreachable));
        assert_eq!(tries.load(Ordering::Relaxed), 2);
        assert_eq!(resolver.failures(), 1);
    }

    #[test]
    fn changing_the_provider_forgets_what_was_remembered() {
        let (resolver, asked) = resolver(vec![ip("203.0.113.7")], vec![]);
        let _ = resolver.resolve("example.com");
        resolver.set_dns(Dns::AdGuard);
        assert_eq!(resolver.dns(), Dns::AdGuard);
        let _ = resolver.resolve("example.com");
        assert_eq!(*lock(&asked), vec![(Dns::Cloudflare, TYPE_A), (Dns::AdGuard, TYPE_A)]);
        resolver.clear();
        let _ = resolver.resolve("example.com");
        assert_eq!(lock(&asked).len(), 3);
    }

    #[test]
    fn setting_names_round_trip() {
        for dns in Dns::ALL {
            assert_eq!(Dns::parse(dns.as_setting()), Some(dns));
            assert_eq!(dns.endpoint().is_none(), dns == Dns::System);
        }
        assert_eq!(Dns::parse("quad9"), None);
        assert_eq!(Dns::parse(""), None);
    }

    #[test]
    fn names_of_the_own_network_are_left_to_windows() {
        for name in ["nas", "printer.local", "router.lan", "box.home.arpa"] {
            assert!(is_own_network_name(name), "{name}");
        }
        for name in ["example.com", "local.example.com", "lan.example"] {
            assert!(!is_own_network_name(name), "{name}");
        }
    }
}
