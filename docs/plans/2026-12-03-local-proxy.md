# Slate piece 2d: local proxy (encrypted lookups, WebSocket blocking, engine services)

> **For the executing session:** load `toolkit:executing-plans` and follow this file task by
> task. Each task ends in a commit. Where a step says **STOP**, stop and report instead of
> improvising. Do not merge or push; the owner does that.

**Goal:** every connection a tab makes goes through a small proxy inside the app. The proxy
(1) looks site names up over HTTPS instead of asking Windows, (2) refuses connections to hosts
the filter lists block entirely, which is what finally blocks WebSockets, and (3) refuses the
browser engine's own calls to Microsoft. The app's own window is cut off from the internet
altogether.

**Why it matters for the threat model ("someone using my PC"):** today every site name a tab
visits lands in Windows' DNS cache, where `ipconfig /displaydns` shows it to anyone at the
keyboard. After this plan the names never reach Windows.

**Architecture:** a new `net` module, independent of Tauri and WebView2:

```
tab (WebView2) ──CONNECT host:port──▶ net::proxy ──▶ net::gate      refuse or allow (host only)
                 or GET http://…                 ──▶ net::resolver  name → addresses, over HTTPS
                                                 ──▶ the site
browser::engine request hook ──"this host is wanted"──▶ net::gate
```

The proxy sees only a host name. The request hook from piece 2b sees whole addresses and has
already decided about every ordinary request, so it *vouches* for the host of every request it
lets through. The proxy refuses a host only when nothing vouched for it in the last minute
**and** it is either a browser-engine service host or a host the lists block entirely. What
arrives at the proxy without a voucher is exactly what the hook cannot see: WebSockets,
preconnects, and the engine's own traffic.

**Tech stack:** unchanged. No new crates: `ureq` 3 (already a dependency) carries the DNS
queries; the DNS message format is written by hand (about 80 lines); the proxy is blocking
`std::net` with two threads per connection.

**Starting point:** branch `main` at `f6f6f57` (pieces 2a to 2c merged, working tree clean).
Baseline: 129 unit tests + 1 integration test, 68 frontend tests, self-test 107 PASS.

---

## Scope

In:

- DNS over HTTPS with a choice of provider (Cloudflare by default, AdGuard, DNS.SB) or
  Windows' own lookups as an explicit, labelled fallback.
- Refusing unvouched connections to hosts the filter lists block entirely (WebSockets).
- Refusing unvouched connections to browser-engine service hosts.
- The app's filter-list download goes through the same proxy.
- The app's own window (the Tauri UI) can reach nothing but this machine.
- A "Network" block in the settings view.

Out, on purpose:

- Removing the cross-site `Referer` inside HTTPS. The proxy relays encrypted bytes; it cannot.
- Hiding which sites are visited from the network. The TLS handshake still names the site.
  That needs a tunnel, which the owner ruled out.
- Quad9 and Mullvad as providers (see "What is already known").
- A search-engine setting, cosmetic filtering, history page. Not proxy work.

## What is already known

Measured, not assumed:

1. **The spike** (branch `spike/webview-risks`, never merged): WebSockets do not reach
   `WebResourceRequested` and ignore CDP's block list. A loopback CONNECT proxy set with
   `--proxy-server=http://127.0.0.1:<port>` refused them per host. The same proxy saw WebView2
   itself asking for `config.edge.skype.com`.
2. **DNS over HTTPS with `ureq` 3.5.2**, checked on 2026-12-03 with a scratch program:
   - `POST` of an `application/dns-message` body to `https://cloudflare-dns.com/dns-query`,
     `https://unfiltered.adguard-dns.com/dns-query` and `https://doh.dns.sb/dns-query`
     answered `200` with a valid DNS message, for A and AAAA questions.
   - `https://dns.quad9.net/dns-query` answered `505` and `https://dns.mullvad.net/dns-query`
     an unparseable reply: both insist on HTTP/2, which `ureq` does not speak. They are out.
   - A custom `ureq::unversioned::resolver::Resolver` handed to `ureq::Agent::with_parts`
     pins a provider's name to fixed addresses, so reaching the provider needs no lookup.
     The first address of each provider below was tested; the second is from their
     documentation.
   - This is a real answer for `example.com` from Cloudflare (61 bytes), used as a test vector
     in Task 1: two A records, `172.66.147.243` and `104.20.23.154`, lifetime 151 seconds.
3. **`ureq` and proxies:** `ureq::Proxy::new("http://127.0.0.1:<port>")` with
   `config_builder().proxy(Some(proxy))` compiles; for an HTTP proxy `ureq` sends the host
   name to the proxy and does not look it up itself. By default `ureq` reads proxy settings
   from the environment, so the DNS agents set `.proxy(None)` explicitly.
4. **`wry`** (the library behind the Tauri window) passes
   `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection` unless the window config
   gives its own arguments, in which case those replace the default entirely.
5. **Chromium behaviour relied on** (standard, but not yet seen in this app; the self-test
   proves each):
   - With an HTTP proxy, `https://` and all WebSockets (`ws://` too) arrive as
     `CONNECT host:port`; plain `http://` arrives as `GET http://host/path`.
   - Chromium does not look names up itself when a proxy is set.
   - Loopback addresses and `*.localhost` bypass a proxy unless the bypass list contains
     `<-loopback>`.
6. **The `net` module below already ran.** The five files of Tasks 1 to 4, exactly as printed
   here, were extracted from this document into a scratch crate together with the repository's
   `blocker.rs` and the two bundled filter lists, on 2026-12-03:
   - all 32 new tests of Tasks 1 to 4 passed, in debug, and the crate builds without warnings
     in debug and release;
   - `blocks_host` on the real lists refuses `googleads.g.doubleclick.net` and none of 22
     ordinary hosts tried (YouTube, Reddit, Discord's gateway, Twitch chat, common CDNs, two
     adult sites, `easylist.to`);
   - a real run: `example.com` looked up through each provider (Cloudflare 64 ms cold, 16 ms
     for the next name; AdGuard the same; DNS.SB 466 ms and 150 ms), `https://example.com/`
     and `http://example.com/` fetched through the proxy with `ureq::Proxy`, a 1.5 MB filter
     list downloaded through it, `config.edge.skype.com` refused with `403`, a missing name
     answered `502`.

   So a failure in Tasks 1 to 4 means the code was not copied exactly, or a dependency moved.
   What has **not** run anywhere yet is everything that involves WebView2: Tasks 5, 6 and 8.
7. **A limit that comes with any proxy:** Chromium opens at most 32 connections at a time to
   one proxy. HTTP/2 sites use one connection each, so this is rarely felt; Task 9 measures it.

## Global Constraints

- All rules from pieces 2a to 2c still hold. In particular: COM only on the main thread; never
  hold the `ENGINE` mutex across `wait_with_pump`; event handlers touch only `Browser` state,
  the main-thread blocker, counters and `emit`; no Tauri webview for remote content; nothing
  that reveals what the app is used for in `settings.json`.
- **Fail closed.** A lookup that fails over HTTPS fails. It is never retried through Windows.
  If the proxy cannot start, the app does not start.
- **Nothing about sites on disk.** Looked-up names, vouched-for hosts and refusal logs live in
  memory only and are forgotten on every lock. No log file, no `eprintln!` of host names.
- `net` does not import `tauri`, `webview2_com` or `windows`. It may import
  `crate::browser::blocker` (pure) and nothing else from `browser`.
- Lock order: no `net` lock is held while calling into `Browser`, and none while doing
  network I/O. `Gate::check` releases the `wanted` lock before it asks anything else.
- The self-test never needs the internet. The three online checks run only with
  `SLATE_SELFTEST_ONLINE=1`.
- Commit messages: imperative subject, no `Co-Authored-By` trailer of any kind.
- If a step's expected output does not appear, do not change an assertion to make it pass.
  Find out why. If the plan is wrong, say so in the verification file under "Deviations".

## File map

| File | Change |
|---|---|
| `src-tauri/src/net/mod.rs` | new: `Net`, `NetworkStatus` |
| `src-tauri/src/net/dnsmsg.rs` | new: DNS wire format, pure |
| `src-tauri/src/net/resolver.rs` | new: providers, cache, lookups |
| `src-tauri/src/net/gate.rs` | new: vouchers, engine hosts, verdicts |
| `src-tauri/src/net/proxy.rs` | new: the proxy |
| `src-tauri/src/lib.rs` | `pub mod net`, start the proxy, two commands, UI self-test switch |
| `src-tauri/src/settings.rs` | `dns` field |
| `src-tauri/src/commands.rs` | `network_status`, `network_set_dns`, `set_settings` keeps `dns`, debug flag |
| `src-tauri/src/browser/blocker.rs` | `Blocker::blocks_host` |
| `src-tauri/src/browser/filters.rs` | download through the proxy |
| `src-tauri/src/browser/engine.rs` | browser arguments, vouching in the request hook |
| `src-tauri/src/browser/mod.rs` | install the proxy's engine, forget on shutdown, `blocking_off_in_a_tab` |
| `src-tauri/src/browser/selftest.rs` | new checks, online block, UI check |
| `src-tauri/tauri.conf.json` | browser arguments for the app's own window |
| `src/api.ts`, `src/browser/api.ts` | `dns` in `Settings`; `NetworkStatus`, two calls |
| `src/browser/NetworkSettings.tsx` (+ test) | new |
| `src/screens/Browser.tsx`, `src/styles.css` | show it |
| `src/screens/Browser.test.tsx`, `src/screens/Home.test.tsx` | fixtures |
| `docs/verification/2026-12-03-local-proxy.md` | new, Task 9 |

---

## Task 0: Preflight

- [ ] `git log --oneline -1` shows `f6f6f57` (or a later commit on `main` that only adds
      documents), and `git status` shows nothing except, possibly, this plan file as untracked.
      Otherwise **STOP**.
- [ ] `git switch -c local-proxy`
- [ ] If this plan file is untracked, commit it alone: `Add the local proxy plan`
- [ ] Baseline, all three must match the numbers under "Starting point":

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
```

```powershell
pnpm test
```

```powershell
$env:SLATE_SELFTEST = "1"; cargo run --manifest-path src-tauri/Cargo.toml; $code = $LASTEXITCODE; Remove-Item Env:SLATE_SELFTEST; Get-Content "$env:TEMP\slate-selftest.log"; $code
```

      If the baseline differs, **STOP**.

---

## Task 1: DNS messages

**Files:** create `src-tauri/src/net/mod.rs`, `src-tauri/src/net/dnsmsg.rs`; edit `src-tauri/src/lib.rs`.

**Interfaces**

- Consumes: nothing.
- Produces: `dnsmsg::query(name, qtype) -> Result<Vec<u8>, DnsError>`,
  `dnsmsg::parse(&[u8]) -> Result<Answer, DnsError>`, `Answer { addrs, ttl }`, `TYPE_A`,
  `TYPE_AAAA`.

**Steps**

- [ ] In `lib.rs` add `pub mod net;` after `pub mod names;`.
- [ ] Create `net/mod.rs` with only:

```rust
//! Everything between a tab and the network: a loopback proxy that every tab is pointed at.
//! Independent of Tauri and WebView2.

pub mod dnsmsg;
```

- [ ] Create `net/dnsmsg.rs` with the tests and stubs (`query` and `parse` returning
      `Err(DnsError::Malformed)`), run `cargo test --manifest-path src-tauri/Cargo.toml dnsmsg`
      and see the six tests fail. Then put in the implementation below.

```rust
//! Pure: DNS questions and answers in the form sent over HTTPS (RFC 1035 messages, RFC 8484).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const TYPE_A: u16 = 1;
pub const TYPE_AAAA: u16 = 28;

#[derive(Debug, PartialEq)]
pub enum DnsError {
    /// Not a name that can be asked about.
    BadName,
    /// Not a well-formed DNS response.
    Malformed,
    /// The server answered with this error code.
    Failed(u8),
}

/// The addresses in an answer and how long they may be kept, in seconds. No addresses means
/// the name has none of the kind asked for, or does not exist.
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub addrs: Vec<IpAddr>,
    pub ttl: u32,
}

/// A question for the addresses of `name`.
pub fn query(name: &str, qtype: u16) -> Result<Vec<u8>, DnsError> {
    let name = name.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 {
        return Err(DnsError::BadName);
    }
    // Header: id 0 (as RFC 8484 asks), recursion desired, one question.
    let mut message = vec![0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        let plain = label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if label.is_empty() || label.len() > 63 || !plain {
            return Err(DnsError::BadName);
        }
        message.push(label.len() as u8);
        message.extend_from_slice(label.as_bytes());
    }
    message.push(0);
    message.extend_from_slice(&qtype.to_be_bytes());
    message.extend_from_slice(&[0, 1]);
    Ok(message)
}

fn number(message: &[u8], at: usize) -> Result<u16, DnsError> {
    match message.get(at..at + 2) {
        Some(bytes) => Ok(u16::from_be_bytes([bytes[0], bytes[1]])),
        None => Err(DnsError::Malformed),
    }
}

/// The position after the name that starts at `at`. Names are skipped, never followed, so a
/// hostile answer cannot send this in circles.
fn skip_name(message: &[u8], mut at: usize) -> Result<usize, DnsError> {
    loop {
        let length = *message.get(at).ok_or(DnsError::Malformed)? as usize;
        if length & 0xC0 == 0xC0 {
            return Ok(at + 2);
        }
        if length == 0 {
            return Ok(at + 1);
        }
        if length > 63 {
            return Err(DnsError::Malformed);
        }
        at += 1 + length;
    }
}

/// Reads the addresses out of a response. Records of other kinds (aliases) are skipped.
pub fn parse(message: &[u8]) -> Result<Answer, DnsError> {
    if message.len() < 12 || message[2] & 0x80 == 0 {
        return Err(DnsError::Malformed);
    }
    match message[3] & 0x0F {
        0 => {}
        // "No such name" is an answer, not a failure.
        3 => return Ok(Answer { addrs: Vec::new(), ttl: 0 }),
        code => return Err(DnsError::Failed(code)),
    }
    let (questions, answers) = (number(message, 4)?, number(message, 6)?);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(message, at)? + 4;
    }
    let mut addrs = Vec::new();
    let mut ttl = u32::MAX;
    for _ in 0..answers {
        at = skip_name(message, at)?;
        let kind = number(message, at)?;
        let seconds = ((number(message, at + 4)? as u32) << 16) | number(message, at + 6)? as u32;
        let length = number(message, at + 8)? as usize;
        let data = message.get(at + 10..at + 10 + length).ok_or(DnsError::Malformed)?;
        let addr = match (kind, length) {
            (TYPE_A, 4) => Some(IpAddr::V4(Ipv4Addr::new(data[0], data[1], data[2], data[3]))),
            (TYPE_AAAA, 16) => {
                let mut bytes = [0u8; 16];
                bytes.copy_from_slice(data);
                Some(IpAddr::V6(Ipv6Addr::from(bytes)))
            }
            _ => None,
        };
        if let Some(addr) = addr {
            addrs.push(addr);
            ttl = ttl.min(seconds);
        }
        at += 10 + length;
    }
    if addrs.is_empty() {
        ttl = 0;
    }
    Ok(Answer { addrs, ttl })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Cloudflare answered for `example.com` on 2026-12-03.
    const REAL: [u8; 61] = [
        0, 0, 129, 128, 0, 1, 0, 2, 0, 0, 0, 0, 7, 101, 120, 97, 109, 112, 108, 101, 3, 99, 111,
        109, 0, 0, 1, 0, 1, 192, 12, 0, 1, 0, 1, 0, 0, 0, 151, 0, 4, 172, 66, 147, 243, 192, 12,
        0, 1, 0, 1, 0, 0, 0, 151, 0, 4, 104, 20, 23, 154,
    ];

    fn record(kind: u16, ttl: u32, data: &[u8]) -> Vec<u8> {
        let mut record = vec![0xC0, 12];
        record.extend_from_slice(&kind.to_be_bytes());
        record.extend_from_slice(&[0, 1]);
        record.extend_from_slice(&ttl.to_be_bytes());
        record.extend_from_slice(&(data.len() as u16).to_be_bytes());
        record.extend_from_slice(data);
        record
    }

    #[test]
    fn a_question_is_built_as_the_wire_format_asks() {
        // The question is the first 29 bytes of the real answer, with the answer's flags and
        // counts replaced by a question's.
        let mut expected = REAL[..29].to_vec();
        expected[2..8].copy_from_slice(&[1, 0, 0, 1, 0, 0]);
        assert_eq!(query("example.com", TYPE_A).unwrap(), expected);
        assert_eq!(query("example.com.", TYPE_A).unwrap(), expected);
        let v6 = query("example.com", TYPE_AAAA).unwrap();
        assert_eq!(&v6[v6.len() - 4..], &[0, 28, 0, 1]);
    }

    #[test]
    fn names_that_cannot_be_asked_about_are_refused() {
        for name in ["", ".", "a..b", "has space.example", "bad/char.example", &"a".repeat(64), &"a.".repeat(130)] {
            assert_eq!(query(name, TYPE_A), Err(DnsError::BadName), "{name:?}");
        }
        assert!(query("_dmarc.xn--bcher-kva.example", TYPE_A).is_ok());
    }

    #[test]
    fn a_real_answer_gives_its_addresses_and_lifetime() {
        let answer = parse(&REAL).unwrap();
        let expected: Vec<IpAddr> = vec!["172.66.147.243".parse().unwrap(), "104.20.23.154".parse().unwrap()];
        assert_eq!(answer, Answer { addrs: expected, ttl: 151 });
    }

    #[test]
    fn a_cut_off_answer_is_malformed() {
        for cut in 0..REAL.len() {
            assert_eq!(parse(&REAL[..cut]), Err(DnsError::Malformed), "cut at {cut}");
        }
    }

    #[test]
    fn an_alias_is_skipped_and_ipv6_is_read() {
        let mut message = REAL[..29].to_vec();
        let v6: Ipv6Addr = "2606:4700::1111".parse().unwrap();
        // An alias with a long lifetime, then the address with a short one.
        message.extend(record(5, 9000, &[0xC0, 12]));
        message.extend(record(TYPE_AAAA, 60, &v6.octets()));
        // A record that claims to be an address but has the wrong size is ignored.
        message.extend(record(TYPE_A, 5, &[1, 2, 3]));
        message[7] = 3;
        assert_eq!(parse(&message).unwrap(), Answer { addrs: vec![IpAddr::V6(v6)], ttl: 60 });
    }

    #[test]
    fn errors_and_missing_names_are_told_apart() {
        let mut missing = REAL[..29].to_vec();
        missing[3] = 0x83;
        missing[7] = 0;
        assert_eq!(parse(&missing).unwrap(), Answer { addrs: Vec::new(), ttl: 0 });
        let mut failed = missing.clone();
        failed[3] = 0x82;
        assert_eq!(parse(&failed), Err(DnsError::Failed(2)));
        // A question is not an answer.
        assert_eq!(parse(&query("example.com", TYPE_A).unwrap()), Err(DnsError::Malformed));
        // An answer with no records at all.
        let mut empty = REAL[..29].to_vec();
        empty[7] = 0;
        assert_eq!(parse(&empty).unwrap(), Answer { addrs: Vec::new(), ttl: 0 });
    }
}
```

- [ ] `cargo test --manifest-path src-tauri/Cargo.toml` → **135 passed** (+6).
- [ ] Commit: `Add DNS message encoding and decoding`

---

## Task 2: The resolver

**Files:** create `src-tauri/src/net/resolver.rs`; edit `src-tauri/src/net/mod.rs`.

**Interfaces**

- Consumes: `dnsmsg`.
- Produces: `Dns { Cloudflare, AdGuard, DnsSb, System }` with `Dns::ALL`, `as_setting`,
  `parse`; `Resolver::new(dns)`, `Resolver::with_fetch(dns, fetch)`, `dns()`, `set_dns(dns)`,
  `clear()`, `failures()`, `resolve(host) -> Result<Vec<IpAddr>, ResolveError>`;
  `ResolveError { NotFound, Unreachable }`; `Fetch`; debug only `set_test_host(name, ip)`.

**Rules the code implements**

| Name | Answered by |
|---|---|
| an address (`1.2.3.4`, `[::1]`) | itself |
| `localhost`, `*.localhost` | `127.0.0.1`, never asked anywhere |
| `*.invalid` | "not found", never asked anywhere |
| no dot, `*.local`, `*.lan`, `*.home.arpa` | Windows (machines on the own network) |
| anything else | the chosen provider over HTTPS; Windows only if the user chose "Windows" |

**Steps**

- [ ] Add `pub mod resolver;` to `net/mod.rs`.
- [ ] Create `net/resolver.rs` with the tests and a `resolve` that returns
      `Err(ResolveError::Unreachable)`; run `cargo test --manifest-path src-tauri/Cargo.toml resolver`;
      see failures. Then the implementation:

```rust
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
```

- [ ] `cargo test --manifest-path src-tauri/Cargo.toml` → **143 passed** (+8).
- [ ] Commit: `Look site names up over HTTPS`

> **Uncertain point 2a.** This file compiled and passed against `ureq` 3.5.2. If `Cargo.lock`
> has since moved and a `ureq::unversioned` path no longer compiles, read the crate's
> `src/unversioned/resolver.rs` for the current trait and adapt `Pinned` only. Do not swap in
> another HTTP client.

---

## Task 3: The gate

**Files:** create `src-tauri/src/net/gate.rs`; edit `src-tauri/src/net/mod.rs`,
`src-tauri/src/browser/blocker.rs`, `src-tauri/src/browser/filters.rs`.

**Interfaces**

- Consumes: `browser::blocker::Blocker`.
- Produces: `Blocker::blocks_host(host) -> bool`; `gate::Verdict { Allow, RefuseService, RefuseFilter }`;
  `gate::decide(..)`; `gate::is_engine_host(host)`; `Gate::new()`, `want(host)`,
  `install(bytes)`, `set_relaxed(f)`, `forget()`, `check(host) -> Verdict`,
  `counts() -> (u64, u64)` (service, filter); debug only `unvouched()`, `vouched()`.

**The decision, in order**

1. A page request to this host was let through in the last 60 seconds → **allow**.
2. The host is a browser-engine service host → **refuse**.
3. The lists block the whole host, and no open tab shows a site with blocking switched off →
   **refuse**.
4. Otherwise → **allow**.

Why "no open tab shows a site with blocking switched off": the proxy cannot tell which tab a
connection belongs to. The switch exists to unbreak a site, so while such a site is open the
proxy stands back for everyone. The request hook keeps blocking per tab as before.

**Steps**

- [ ] In `blocker.rs`, inside `impl Blocker`, after `should_block`:

```rust
    /// Whether the lists block everything another site could ask `host` for. This is the
    /// question the proxy asks, which sees a host name and nothing else. Rules for one path or
    /// one kind of file do not count; rules for the whole host do, also when they are limited
    /// to other sites or to WebSockets.
    pub fn blocks_host(&self, host: &str) -> bool {
        self.should_block(&format!("https://{host}/"), "https://another-site.invalid/", Kind::Websocket)
    }
```

      and in its `tests` module:

```rust
    #[test]
    fn a_host_is_refused_only_by_rules_for_the_whole_host() {
        let blocker = Blocker::from_lists(&[
            "||ads.example.com^\n||other-sites.example^$third-party\n||sockets.example^$websocket\n\
             ||scripts.example^$script\n||paths.example/banner/\n||excused.example^\n@@||excused.example^",
        ]);
        for host in ["ads.example.com", "sub.ads.example.com", "other-sites.example", "sockets.example"] {
            assert!(blocker.blocks_host(host), "{host}");
        }
        for host in ["scripts.example", "paths.example", "excused.example", "example.org", "notads.example.com"] {
            assert!(!blocker.blocks_host(host), "{host}");
        }
    }
```

- [ ] In `filters.rs` `tests`:

```rust
    #[test]
    fn the_bundled_lists_refuse_a_known_ad_host_and_no_ordinary_one() {
        let lists: Vec<&str> = BUNDLED.iter().map(|(_, text)| *text).collect();
        let blocker = Blocker::from_lists(&lists);
        assert!(blocker.blocks_host("googleads.g.doubleclick.net"));
        for host in ["news.example.org", "www.youtube.com", "cdn.jsdelivr.net"] {
            assert!(!blocker.blocks_host(host), "{host}");
        }
    }
```

> **Uncertain point 3a.** This test passed against the lists bundled on 2026-12-03. If the
> lists were refreshed since and the `doubleclick` line fails, find a host the bundled EasyList
> blocks with a bare `||name^` line (no `$` options) and use that. If one of the three ordinary
> hosts fails, **STOP**: a common host refused at the proxy is a design problem, not a test
> problem.

- [ ] Add `pub mod gate;` to `net/mod.rs` and create `net/gate.rs` (tests first, with `decide`
      returning `Verdict::Allow` and `is_engine_host` returning `false`; see them fail; then):

```rust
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
```

- [ ] `cargo test --manifest-path src-tauri/Cargo.toml` → **153 passed** (+10: 8 gate, 1 blocker, 1 filters).
- [ ] Commit: `Decide which connections the proxy refuses`

---

## Task 4: The proxy

**Files:** create `src-tauri/src/net/proxy.rs`; edit `src-tauri/src/net/mod.rs`.

**Interfaces**

- Consumes: `Gate`, `Resolver`.
- Produces: `proxy::Shared { gate, resolver }` with `Shared::new(gate, resolver)` and
  `connections()`; `proxy::listen(Arc<Shared>) -> io::Result<u16>`; pure
  `split_authority`, `parse_head`, `Target`. In `net/mod.rs`: `Net::start(dns)`, `port()`,
  `proxy_url()`, `gate()`, `resolver()`, `connections()`, `forget()`, `status()`,
  `NetworkStatus { dns, refused_service, refused_filter }`.

**How a connection is handled**

1. Read the request head (at most 64 KiB, 30 seconds).
2. `CONNECT host:port` is a tunnel. `GET http://host/path` (any method) is a plain request:
   its first line is rewritten to `GET /path`, hop headers are dropped, `Connection: close` is
   added, so each plain request gets a connection of its own. Anything else: `400`.
3. Ask the gate. Refused: `403`, before any lookup.
4. Look the name up. Fails: `502`.
5. Connect (first address that answers within 10 seconds, at most four tried). Fails: `502`.
6. Relay bytes both ways until either side closes.

**Steps**

- [ ] Replace `net/mod.rs` with:

```rust
//! Everything between a tab and the network: a loopback proxy that every tab is pointed at.
//! Independent of Tauri and WebView2.

pub mod dnsmsg;
pub mod gate;
pub mod proxy;
pub mod resolver;

use std::io;
use std::sync::Arc;

use serde::Serialize;

use gate::Gate;
use proxy::Shared;
use resolver::{Dns, Resolver};

/// What the settings view shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NetworkStatus {
    /// Who looks site names up: a `Dns::as_setting` name.
    pub dns: String,
    /// Connections refused since launch.
    pub refused_service: u64,
    pub refused_filter: u64,
}

/// The running proxy. One for the whole run of the app.
pub struct Net {
    shared: Arc<Shared>,
    port: u16,
}

impl Net {
    /// Starts the proxy on a free loopback port.
    pub fn start(dns: Dns) -> io::Result<Net> {
        let shared = Arc::new(Shared::new(Gate::new(), Resolver::new(dns)));
        let port = proxy::listen(shared.clone())?;
        Ok(Net { shared, port })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn gate(&self) -> &Gate {
        &self.shared.gate
    }

    pub fn resolver(&self) -> &Resolver {
        &self.shared.resolver
    }

    /// Connections accepted since launch.
    pub fn connections(&self) -> u64 {
        self.shared.connections()
    }

    /// Forgets everything remembered about sites. Called on every lock.
    pub fn forget(&self) {
        self.shared.resolver.clear();
        self.shared.gate.forget();
    }

    pub fn status(&self) -> NetworkStatus {
        let (refused_service, refused_filter) = self.shared.gate.counts();
        NetworkStatus { dns: self.shared.resolver.dns().as_setting().to_string(), refused_service, refused_filter }
    }
}
```

- [ ] Create `net/proxy.rs`. Write the tests first with `split_authority` and `parse_head`
      returning `None` and `handle` doing nothing; run
      `cargo test --manifest-path src-tauri/Cargo.toml proxy`; see nine failures; then:

```rust
//! The proxy every tab is pointed at. Loopback only. It relays bytes and never reads them:
//! HTTPS stays encrypted end to end between the page and the site.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::net::gate::{Gate, Verdict};
use crate::net::resolver::Resolver;

const HEAD_LIMIT: usize = 64 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const ESTABLISHED: &[u8] = b"HTTP/1.1 200 Connection Established\r\n\r\n";
/// Headers that belong to the hop between browser and proxy, not to the site.
const HOP_HEADERS: [&str; 4] = ["proxy-connection", "connection", "proxy-authorization", "keep-alive"];

pub struct Shared {
    pub gate: Gate,
    pub resolver: Resolver,
    connections: AtomicU64,
}

impl Shared {
    pub fn new(gate: Gate, resolver: Resolver) -> Self {
        Self { gate, resolver, connections: AtomicU64::new(0) }
    }

    pub fn connections(&self) -> u64 {
        self.connections.load(Ordering::Relaxed)
    }
}

/// What a request head asks the proxy to do.
#[derive(Debug, PartialEq)]
pub enum Target {
    /// `CONNECT host:port`: relay bytes untouched.
    Tunnel { host: String, port: u16 },
    /// A plain-HTTP request. `head` is the request as the site expects it.
    Forward { host: String, port: u16, head: Vec<u8> },
}

impl Target {
    fn host_port(&self) -> (&str, u16) {
        match self {
            Target::Tunnel { host, port } | Target::Forward { host, port, .. } => (host, *port),
        }
    }
}

/// Splits `host:port`, `[v6]:port` or `user@host`. The host comes back in lower case, without
/// brackets. `None` for anything that is not a plain host name or address.
pub fn split_authority(authority: &str, default_port: Option<u16>) -> Option<(String, u16)> {
    let authority = authority.rsplit('@').next()?;
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = if after.is_empty() { None } else { Some(after.strip_prefix(':')?) };
        (host, port)
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let port = match port {
        Some(text) => text.parse().ok()?,
        None => default_port?,
    };
    let plain = host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':'));
    if host.is_empty() || !plain {
        return None;
    }
    Some((host.to_ascii_lowercase(), port))
}

/// The lines of a request head, without their line ends.
fn lines<'a>(bytes: &'a [u8]) -> impl Iterator<Item = &'a [u8]> + 'a {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = rest.windows(2).position(|pair| pair == b"\r\n").unwrap_or(rest.len());
        let line = &rest[..end];
        rest = rest.get(end + 2..).unwrap_or(&[]);
        Some(line)
    })
}

/// Reads a request head as a browser sends it to a proxy.
pub fn parse_head(head: &[u8]) -> Option<Target> {
    let mut lines = lines(head);
    let request = std::str::from_utf8(lines.next()?).ok()?;
    let mut words = request.split(' ');
    let (method, target, version) = (words.next()?, words.next()?, words.next()?);
    if words.next().is_some() || method.is_empty() || !version.starts_with("HTTP/1.") {
        return None;
    }
    if method == "CONNECT" {
        let (host, port) = split_authority(target, None)?;
        return Some(Target::Tunnel { host, port });
    }
    if !target.get(..7)?.eq_ignore_ascii_case("http://") {
        return None;
    }
    let rest = &target[7..];
    let cut = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(cut);
    let (host, port) = split_authority(authority, Some(80))?;
    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut out = format!("{method} {slash}{path} {version}\r\n").into_bytes();
    for line in lines {
        if line.is_empty() {
            break;
        }
        let name = line.split(|b| *b == b':').next().unwrap_or(line);
        if HOP_HEADERS.iter().any(|hop| name.eq_ignore_ascii_case(hop.as_bytes())) {
            continue;
        }
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    // One request per connection: the site closes when it has answered, and so do we.
    out.extend_from_slice(b"Connection: close\r\n\r\n");
    Some(Target::Forward { host, port, head: out })
}

/// The request head, and whatever arrived after it.
fn read_head(client: &mut TcpStream) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = buffer.windows(4).position(|four| four == b"\r\n\r\n") {
            let rest = buffer.split_off(end + 4);
            return Some((buffer, rest));
        }
        if buffer.len() > HEAD_LIMIT {
            return None;
        }
        match client.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
        }
    }
}

fn refuse(client: &mut TcpStream, status: &str, body: &str) {
    let _ = write!(
        client,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn connect(addrs: &[IpAddr], port: u16) -> Option<TcpStream> {
    addrs
        .iter()
        .take(4)
        .find_map(|ip| TcpStream::connect_timeout(&SocketAddr::new(*ip, port), CONNECT_TIMEOUT).ok())
}

/// Copies until `from` ends. A clean end is passed on as a clean end; an error ends both.
fn pump(mut from: TcpStream, mut to: TcpStream) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match from.read(&mut buffer) {
            Ok(0) => {
                let _ = to.shutdown(Shutdown::Write);
                return;
            }
            Ok(read) if to.write_all(&buffer[..read]).is_ok() => {}
            _ => {
                let _ = from.shutdown(Shutdown::Both);
                let _ = to.shutdown(Shutdown::Both);
                return;
            }
        }
    }
}

fn relay(client: TcpStream, upstream: TcpStream) {
    let (Ok(client_side), Ok(upstream_side)) = (client.try_clone(), upstream.try_clone()) else { return };
    let upward = thread::spawn(move || pump(client_side, upstream_side));
    pump(upstream, client);
    let _ = upward.join();
}

fn handle(shared: &Shared, mut client: TcpStream) {
    shared.connections.fetch_add(1, Ordering::Relaxed);
    let _ = client.set_read_timeout(Some(HEAD_TIMEOUT));
    let _ = client.set_nodelay(true);
    let Some((head, rest)) = read_head(&mut client) else { return };
    let Some(target) = parse_head(&head) else {
        return refuse(&mut client, "400 Bad Request", "");
    };
    let (host, port) = target.host_port();
    if shared.gate.check(host) != Verdict::Allow {
        return refuse(&mut client, "403 Forbidden", "");
    }
    let Ok(addrs) = shared.resolver.resolve(host) else {
        return refuse(&mut client, "502 Bad Gateway", "This site could not be found.");
    };
    let Some(mut upstream) = connect(&addrs, port) else {
        return refuse(&mut client, "502 Bad Gateway", "This site could not be reached.");
    };
    let _ = upstream.set_nodelay(true);
    let started = match &target {
        Target::Tunnel { .. } => client.write_all(ESTABLISHED),
        Target::Forward { head, .. } => upstream.write_all(head),
    };
    if started.is_err() || upstream.write_all(&rest).is_err() {
        return;
    }
    let _ = client.set_read_timeout(None);
    relay(client, upstream);
}

/// Starts accepting connections on a free loopback port and returns the port.
pub fn listen(shared: Arc<Shared>) -> io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    thread::Builder::new().name("proxy".into()).spawn(move || {
        for client in listener.incoming().flatten() {
            let shared = shared.clone();
            let _ = thread::Builder::new().name("proxy-connection".into()).spawn(move || handle(&shared, client));
        }
    })?;
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::blocker::Blocker;
    use crate::net::resolver::{Dns, Fetch};
    use std::sync::mpsc;

    fn text(target: Option<Target>) -> (String, u16, String) {
        match target {
            Some(Target::Forward { host, port, head }) => (host, port, String::from_utf8(head).unwrap()),
            other => panic!("not a plain request: {other:?}"),
        }
    }

    #[test]
    fn authorities_are_split_into_host_and_port() {
        assert_eq!(split_authority("example.com:8080", None), Some(("example.com".into(), 8080)));
        assert_eq!(split_authority("Example.COM", Some(80)), Some(("example.com".into(), 80)));
        assert_eq!(split_authority("user:secret@example.com:81", Some(80)), Some(("example.com".into(), 81)));
        assert_eq!(split_authority("[2001:db8::1]", Some(80)), Some(("2001:db8::1".into(), 80)));
        assert_eq!(split_authority("[::1]:8443", None), Some(("::1".into(), 8443)));
        for bad in ["example.com:port", "example.com:99999", "", "exa mple.com", "[::1", "[::1]x", "a/b"] {
            assert_eq!(split_authority(bad, Some(80)), None, "{bad:?}");
        }
        assert_eq!(split_authority("example.com", None), None);
    }

    #[test]
    fn tunnel_requests_name_a_host_and_port() {
        assert_eq!(
            parse_head(b"CONNECT Example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n"),
            Some(Target::Tunnel { host: "example.com".into(), port: 443 })
        );
        assert_eq!(
            parse_head(b"CONNECT [::1]:8443 HTTP/1.1\r\n\r\n"),
            Some(Target::Tunnel { host: "::1".into(), port: 8443 })
        );
        assert_eq!(parse_head(b"CONNECT example.com HTTP/1.1\r\n\r\n"), None);
    }

    #[test]
    fn plain_requests_are_rewritten_for_the_site() {
        let head = b"GET http://Example.com:8080/a/b?c=d HTTP/1.1\r\nHost: example.com:8080\r\n\
                     Proxy-Connection: keep-alive\r\nconnection: keep-alive\r\nCookie: a=b\r\n\r\n";
        let (host, port, sent) = text(parse_head(head));
        assert_eq!((host.as_str(), port), ("example.com", 8080));
        assert_eq!(sent, "GET /a/b?c=d HTTP/1.1\r\nHost: example.com:8080\r\nCookie: a=b\r\nConnection: close\r\n\r\n");
    }

    #[test]
    fn a_request_without_a_path_asks_for_the_root() {
        let (host, port, sent) = text(parse_head(b"GET http://example.com HTTP/1.1\r\n\r\n"));
        assert_eq!((host.as_str(), port), ("example.com", 80));
        assert_eq!(sent, "GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
        let (_, _, sent) = text(parse_head(b"POST HTTP://example.com?x=1 HTTP/1.0\r\n\r\n"));
        assert_eq!(sent, "POST /?x=1 HTTP/1.0\r\nConnection: close\r\n\r\n");
    }

    #[test]
    fn anything_else_is_not_understood() {
        let heads: [&[u8]; 7] = [
            b"GET / HTTP/1.1\r\n\r\n",
            b"GET https://example.com/ HTTP/1.1\r\n\r\n",
            b"GET http://example.com/ HTTP/2\r\n\r\n",
            b"GET http://example.com/ HTTP/1.1 extra\r\n\r\n",
            b"nonsense\r\n\r\n",
            b"\xff\xfe http://example.com/ HTTP/1.1\r\n\r\n",
            b"",
        ];
        for head in heads {
            assert_eq!(parse_head(head), None, "{:?}", String::from_utf8_lossy(head));
        }
    }

    /// A site on loopback: answers every connection with `reply` and reports what it received.
    fn site(reply: &'static [u8]) -> (u16, mpsc::Receiver<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, received) = mpsc::channel();
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buffer = [0u8; 4096];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let _ = seen.send(buffer[..read].to_vec());
                let _ = stream.write_all(reply);
            }
        });
        (port, received)
    }

    /// A proxy whose resolver can reach no provider: only local names resolve.
    fn proxy() -> (u16, Arc<Shared>) {
        let fetch: Fetch = Box::new(|_, _| Err(()));
        let shared = Arc::new(Shared::new(Gate::new(), Resolver::with_fetch(Dns::Cloudflare, fetch)));
        (listen(shared.clone()).unwrap(), shared)
    }

    fn open(proxy_port: u16, request: &str) -> TcpStream {
        let mut client = TcpStream::connect(("127.0.0.1", proxy_port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        client.write_all(request.as_bytes()).unwrap();
        client
    }

    fn everything(mut client: TcpStream) -> String {
        let mut reply = Vec::new();
        let _ = client.read_to_end(&mut reply);
        String::from_utf8_lossy(&reply).to_string()
    }

    #[test]
    fn a_tunnel_carries_bytes_both_ways() {
        let (site_port, received) = site(b"pong");
        let (proxy_port, shared) = proxy();
        let mut client = open(proxy_port, &format!("CONNECT site.localhost:{site_port} HTTP/1.1\r\nHost: site.localhost\r\n\r\n"));
        let mut established = vec![0u8; ESTABLISHED.len()];
        client.read_exact(&mut established).unwrap();
        assert_eq!(established, ESTABLISHED);
        client.write_all(b"ping").unwrap();
        assert_eq!(everything(client), "pong");
        assert_eq!(received.recv_timeout(Duration::from_secs(5)).unwrap(), b"ping");
        assert_eq!(shared.connections(), 1);
    }

    #[test]
    fn a_plain_request_reaches_the_site_rewritten() {
        let (site_port, received) = site(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        let (proxy_port, _shared) = proxy();
        let client = open(
            proxy_port,
            &format!("GET http://site.localhost:{site_port}/hello?x=1 HTTP/1.1\r\nHost: site.localhost:{site_port}\r\nProxy-Connection: keep-alive\r\n\r\n"),
        );
        assert!(everything(client).ends_with("\r\n\r\nok"));
        let sent = String::from_utf8(received.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        assert!(sent.starts_with("GET /hello?x=1 HTTP/1.1\r\n"), "{sent}");
        assert!(sent.contains("Connection: close\r\n") && !sent.contains("Proxy-Connection"), "{sent}");
    }

    #[test]
    fn a_listed_host_is_refused_until_a_page_request_vouches_for_it() {
        let (site_port, received) = site(b"pong");
        let (proxy_port, shared) = proxy();
        shared.gate.install(Blocker::from_lists(&["||ads.localhost^"]).serialize());
        let request = format!("CONNECT ads.localhost:{site_port} HTTP/1.1\r\n\r\n");
        assert!(everything(open(proxy_port, &request)).starts_with("HTTP/1.1 403 "));
        assert!(received.recv_timeout(Duration::from_millis(300)).is_err(), "the site was contacted");
        // An engine service host is refused before its name is looked up: this resolver could
        // not look it up at all.
        assert!(everything(open(proxy_port, "CONNECT config.edge.skype.com:443 HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 403 "));
        shared.gate.want("ads.localhost");
        let mut client = open(proxy_port, &request);
        let mut established = vec![0u8; ESTABLISHED.len()];
        client.read_exact(&mut established).unwrap();
        assert_eq!(established, ESTABLISHED);
    }

    #[test]
    fn names_that_cannot_be_found_and_nonsense_get_an_error() {
        let (proxy_port, _shared) = proxy();
        assert!(everything(open(proxy_port, "CONNECT nothing.invalid:443 HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 502 "));
        // The provider cannot be reached, and Windows is not asked instead.
        assert!(everything(open(proxy_port, "CONNECT example.com:443 HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 502 "));
        assert!(everything(open(proxy_port, "HELLO\r\n\r\n")).starts_with("HTTP/1.1 400 "));
        // A request for a closed port.
        assert!(everything(open(proxy_port, "CONNECT 127.0.0.1:1 HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 502 "));
    }
}
```

- [ ] `cargo test --manifest-path src-tauri/Cargo.toml` → **162 passed** (+9).
- [ ] Commit: `Add the loopback proxy`

---

## Task 5: Point the tabs at the proxy

**Files:** edit `src-tauri/src/settings.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/commands.rs`,
`src-tauri/src/browser/engine.rs`, `src-tauri/src/browser/mod.rs`,
`src-tauri/src/browser/filters.rs`.

**Interfaces**

- Consumes: `Net` (Task 4).
- Produces: `Settings.dns`; `Net` as Tauri managed state; `Browser::blocking_off_in_a_tab()`;
  `filters::update(data_root, proxy_url)`.

**Steps**

- [ ] `settings.rs`: add the field (after `lock_on_os_lock`), its default, and fix the tests.

```rust
    /// Who looks site names up: "cloudflare", "adguard", "dnssb" or "system". See `net::resolver::Dns`.
    pub dns: String,
```

      Default: `dns: "cloudflare".to_string(),`. In `default_values` add
      `assert_eq!(s.dns, "cloudflare");`. In `saved_settings_load_back` add `dns: "system".into(),`
      to the literal. New test:

```rust
    #[test]
    fn a_settings_file_from_before_the_dns_choice_gets_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"panic_hotkey":"Ctrl+Alt+K","idle_lock_secs":60,"lock_on_minimize":false,"lock_on_os_lock":false}"#).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.panic_hotkey, "Ctrl+Alt+K");
        assert_eq!(loaded.dns, "cloudflare");
    }
```

- [ ] `commands.rs`, first line of `set_settings`' body. The general settings form does not own
      the DNS choice and may hold a stale copy of it:

```rust
    let settings = Settings { dns: state.settings().dns, ..settings };
```

- [ ] `lib.rs` setup. Read the choice next to the hotkey and start the proxy after `Browser` is
      managed and **before** `browser::start_blocker`:

```rust
            let hotkey = state.settings().panic_hotkey;
            let dns = net::resolver::Dns::parse(&state.settings().dns).unwrap_or(net::resolver::Dns::Cloudflare);
            app.manage(state);
            app.manage(Browser::new(&data_root));
            // Every tab is pointed at this proxy. Without it nothing may load, so a proxy that
            // cannot start stops the app.
            app.manage(net::Net::start(dns)?);
            let handle = app.handle().clone();
            app.state::<net::Net>().gate().set_relaxed(move || handle.state::<Browser>().blocking_off_in_a_tab());
            browser::start_blocker(app.handle());
```

- [ ] `browser/mod.rs`:
  - `use crate::net::Net;`
  - In `impl Browser`, after `blocking_off_for`:

```rust
    /// True while any open tab shows a site the user switched blocking off for. The proxy,
    /// which cannot tell tabs apart, then refuses no listed host. The tab list and the set of
    /// sites are locked one after the other, never together.
    pub fn blocking_off_in_a_tab(&self) -> bool {
        let open: Vec<String> = self.snapshot().tabs.into_iter().map(|tab| tab.site).collect();
        locked(&self.sites_off).as_ref().is_some_and(|off| open.iter().any(|site| off.contains(site)))
    }
```

  - In `rebuild_blocker`, between `serialize()` and `on_main`:

```rust
    // The proxy keeps a filter engine of its own: an engine cannot be shared between threads.
    app.state::<Net>().gate().install(bytes.clone());
```

  - In `update_lists`, replace the `filters::update(&data_root)?;` line:

```rust
    // The download goes through the proxy like everything else: looked up over HTTPS, and
    // vouched for, because the app itself is asking.
    let net = app.state::<Net>();
    for (_, url) in filters::SOURCES {
        if let Some(host) = policy::host_of(url) {
            net.gate().want(&host);
        }
    }
    filters::update(&data_root, &net.proxy_url())?;
```

  - In `shutdown`, after the line that resets `history_on`:

```rust
    // What the proxy remembers about sites goes with the session.
    if let Some(net) = app.try_state::<Net>() {
        net.forget();
    }
```

  - In `tests`:

```rust
    #[test]
    fn blocking_counts_as_off_only_while_such_a_site_is_open() {
        let root = tempfile::tempdir().unwrap();
        let browser = Browser::new(root.path());
        *locked(&browser.sites_off) = Some(HashSet::from(["example.com".to_string()]));
        assert!(!browser.blocking_off_in_a_tab());
        let id = browser.with_list(|list| list.open(true)).unwrap();
        browser.with_list(|list| list.update(id, |tab| tab.site = "example.org".into()));
        assert!(!browser.blocking_off_in_a_tab());
        browser.with_list(|list| list.update(id, |tab| tab.site = "example.com".into()));
        assert!(browser.blocking_off_in_a_tab());
    }
```

- [ ] `browser/filters.rs`: `download` and `update` take the proxy.

```rust
fn download(proxy_url: &str, url: &str) -> Result<String, AppError> {
    let proxy = ureq::Proxy::new(proxy_url).map_err(|_| AppError::UpdateFailed)?;
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .proxy(Some(proxy))
        .build();
    let agent: ureq::Agent = config.into();
    agent
        .get(url)
        .call()
        .map_err(|_| AppError::UpdateFailed)?
        .body_mut()
        .read_to_string()
        .map_err(|_| AppError::UpdateFailed)
}

/// Fetches fresh lists from easylist.to through the app's proxy at `proxy_url`. Blocks for as
/// long as the downloads take.
pub fn update(data_root: &Path, proxy_url: &str) -> Result<(), AppError> {
    update_with(data_root, |url| download(proxy_url, url))
}
```

- [ ] `browser/engine.rs`:
  - `use crate::net::Net;`
  - Replace the `BROWSER_ARGS` constant and its comment with:

```rust
/// Edge features that contact Microsoft are switched off, WebRTC may not reveal local
/// addresses, and every connection goes to the app's proxy, loopback ones included: the proxy
/// looks names up and refuses hosts (see `net::gate`). Requests are filtered per tab in `wire`.
fn browser_args(proxy_port: u16) -> String {
    format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --force-webrtc-ip-handling-policy=disable_non_proxied_udp \
         --proxy-server=http://127.0.0.1:{proxy_port} --proxy-bypass-list=<-loopback>"
    )
}
```

  - `make_env` becomes `unsafe fn make_env(dir: &Path, args: &str)` and sets
    `options.set_additional_browser_arguments(args.to_string());`.
  - In `create`, the call becomes
    `let env = make_env(&dir, &browser_args(app.state::<Net>().port())).map_err(internal)?;`
  - In the `WebResourceRequested` handler, replace everything from
    `let Some(kind) = request_kind(...)` to the handler's final `Ok(())` (both included) with
    the following. The top of the handler, down to the `let Some((page, main_nav)) = ...`
    statement, stays as it is.

```rust
            let blocked = match request_kind(context, &url, &main_nav) {
                Some(kind) if !browser.blocking_off_for(&page) => {
                    with_blocker(|blocker| blocker.should_block(&url, &page, kind)).unwrap_or(false)
                }
                _ => false,
            };
            if !blocked {
                // Vouch for the host: this request was decided here, with its whole address,
                // so the proxy must not refuse its connection.
                if let Some(host) = policy::host_of(&url) {
                    handle.state::<Net>().gate().want(&host);
                }
                return Ok(());
            }
            let response = env.CreateWebResourceResponse(
                None::<&IStream>,
                403,
                &HSTRING::from("Blocked"),
                &HSTRING::from(""),
            )?;
            args.SetResponse(&response)?;
            browser.with_list(|list| list.update(id, |tab| tab.blocked += 1));
            browser::emit_tabs_soon(&handle);
            Ok(())
```
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml` → **164 passed** (+2).
- [ ] Run the self-test (command in Task 0). Expected: the same **107 PASS** as before, now
      with every page loaded through the proxy.

> **Uncertain point 5a: pages do not load at all.** If the first page check fails, the proxy
> arguments are wrong or the proxy is not answering. Check `cargo test proxy` still passes,
> then that `browser_args` output has no line break inside it. Do not remove `--proxy-server`.
> If it still fails, **STOP** and report the self-test log.
>
> **Uncertain point 5b: `<-loopback>`.** The self-test's site is on loopback. Task 6 adds a
> check that its pages really came through the proxy. If that check fails while pages load,
> Chromium ignored `<-loopback>`; **STOP** and report. Do not rewrite the self-test around it.
>
> **Uncertain point 5c: the plain-HTTP warning.** The existing check "failed secure load asks
> about plain HTTP" now fails over a refused tunnel (`502` from the proxy) instead of a failed
> lookup. It should still pass, because `navigation_completed` only needs the load to be
> unsuccessful. If exactly this check fails, log `WebErrorStatus` in the handler, report the
> value, and **STOP**.

- [ ] Commit: `Send every tab connection through the proxy`

---

## Task 6: Self-test for the proxy

**Files:** edit `src-tauri/src/browser/selftest.rs`.

**Interfaces**

- Consumes: `Net`, `Gate::unvouched`, `Gate::vouched`, `Resolver::set_test_host`.
- Produces: nine new checks (eight if `ipconfig` cannot be run), an optional online block.

**Steps**

- [ ] Imports: `use std::net::{IpAddr, Ipv4Addr};`, `use crate::net::gate::Verdict;`,
      `use crate::net::Net;`.
- [ ] In `run`, after `let browser = app.state::<Browser>();`:

```rust
    let net = app.state::<Net>();
    // A name no real resolver knows, answered by the self-test's own site.
    net.resolver().set_test_host("dns.slate-selftest.test", IpAddr::V4(Ipv4Addr::LOCALHOST));
    // Opens a WebSocket from the page in tab `id`. The site answers 200, not 101, so the
    // socket never opens; what counts is whether the request arrived.
    let socket = |id: u32, host: &str| {
        engine::eval(&app, id, &format!("new WebSocket('ws://{host}:{port}/socket'); 1"));
    };
```

- [ ] The test rules gain a second host. Replace the argument of `browser::rebuild_blocker`:
      `vec!["||ads.localhost^".to_string(), "||ws-ads.localhost^".to_string()]`.
- [ ] After the check `tab reports its url`:

```rust
    report.check("the first page came through the proxy", net.connections() > 0, net.connections());
```

- [ ] After the check `blocked requests are counted`:

```rust
    // WebSockets never pass the request hook. The proxy refuses the connection of a listed host.
    socket(a, "ws-ok.localhost");
    report.check(
        "a WebSocket to an unlisted host is connected",
        wait_for(10, || !seen("ws-ok.localhost", "/socket").is_empty()),
        "",
    );
    let refused_before = net.gate().counts().1;
    socket(a, "ws-ads.localhost");
    socket(a, "slate-selftest.smartscreen.microsoft.com");
    thread::sleep(Duration::from_millis(1500));
    report.check("a WebSocket to a listed host is refused", seen("ws-ads.localhost", "/socket").is_empty(), "");
    report.check("the refusal is counted", net.gate().counts().1 > refused_before, format!("{:?}", net.gate().counts()));
    let service = net.gate().unvouched().contains(&("slate-selftest.smartscreen.microsoft.com".to_string(), Verdict::RefuseService));
    report.check("a WebSocket to a browser-engine service host is refused", service, "");

    // Names are looked up by the proxy. Windows could not have answered this one, and must not
    // have been asked.
    engine::eval(&app, a, &format!("fetch('http://dns.slate-selftest.test:{port}/ok.png', {{mode: 'no-cors'}}); 1"));
    report.check(
        "site names are looked up by the proxy, not by Windows",
        wait_for(10, || !seen("dns.slate-selftest.test", "/ok.png").is_empty()),
        "",
    );
    match std::process::Command::new("ipconfig").arg("/displaydns").output() {
        Ok(output) if output.status.success() => {
            let listed = String::from_utf8_lossy(&output.stdout).contains("slate-selftest.test");
            report.check("the name is not in Windows' list of recent lookups", !listed, "");
        }
        other => report.info("Windows' list of recent lookups could not be read", format!("{:?}", other.map(|o| o.status))),
    }
```

- [ ] After the check `with blocking off the listed host is requested`:

```rust
    wait_for(30, || loaded(a, "Selftest Block"));
    socket(a, "ws-ads.localhost");
    report.check(
        "with blocking off a WebSocket to a listed host is connected",
        wait_for(10, || !seen("ws-ads.localhost", "/socket").is_empty()),
        "",
    );
```

- [ ] At the very end, replace the last `lockwatch::lock_app(&app, false);` (the one that ends
      the ephemeral session, just before `RESULT`) with:

```rust
    // Opt-in checks that need the internet. Last, because they replace the test rules.
    if std::env::var_os("SLATE_SELFTEST_ONLINE").is_some() {
        let real = net.resolver().resolve("example.com");
        report.check("a real lookup over HTTPS answers", real.is_ok(), format!("{real:?}"));
        let site = browser::open_tab(&app, Some("https://example.com/"), true).unwrap_or(0);
        report.check("a real site loads through the proxy", wait_for(30, || loaded(site, "Example Domain")), format!("{:?}", title_of(site)));
        let updated = browser::update_lists(&app);
        report.check("the filter lists update through the proxy", updated.is_ok(), format!("{updated:?}"));
    }
    let mut unvouched: Vec<String> = net.gate().unvouched().into_iter().map(|(host, verdict)| format!("{host} {verdict:?}")).collect();
    unvouched.sort();
    unvouched.dedup();
    report.info("connections no page request asked for", format!("{unvouched:?}"));
    report.info("refused (engine services, listed hosts)", format!("{:?}", net.gate().counts()));
    report.info("lookups that could not reach the provider", net.resolver().failures());
    let vouched = net.gate().vouched();
    lockwatch::lock_app(&app, false);
    report.check(
        "locking forgets which hosts pages asked for",
        vouched > 0 && net.gate().vouched() == 0,
        format!("{vouched} -> {}", net.gate().vouched()),
    );
```

- [ ] **See it fail first.** Temporarily make `Gate::check` return `Verdict::Allow` as its
      first statement and run the self-test. Expected: `FAIL a WebSocket to a listed host is
      refused`, `FAIL the refusal is counted`, `FAIL a WebSocket to a browser-engine service
      host is refused`, everything else PASS, exit code 1. Remove the line.
- [ ] Run the self-test. Expected: **116 PASS, 0 FAIL** (115 plus one INFO if `ipconfig` could
      not be read), exit code 0. Read the INFO line "connections no page request asked for":
      copy it into your notes for Task 9.
- [ ] Run it once more with `$env:SLATE_SELFTEST_ONLINE = "1"` set as well (remove it
      afterwards). Expected: **119 PASS**. If the machine is offline, note that and move on.

> **Uncertain point 6a.** If "a WebSocket to an unlisted host is connected" fails, the
> WebSocket did not reach the site at all: look at the `unvouched` INFO line for
> `ws-ok.localhost`. Present with `Allow` means the proxy allowed it and the relay failed
> (debug `proxy.rs`); absent means Chromium did not send it to the proxy (**STOP**, see 5b).

- [ ] Commit: `Self-test the proxy: WebSockets, lookups, engine services`

---

## Task 7: Network settings

**Files:** edit `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src/api.ts`,
`src/browser/api.ts`, `src/screens/Browser.tsx`, `src/styles.css`,
`src/screens/Browser.test.tsx`, `src/screens/Home.test.tsx`; create
`src/browser/NetworkSettings.tsx`, `src/browser/NetworkSettings.test.tsx`.

**Interfaces**

- Consumes: `Net::status`, `Resolver::set_dns`, `AppState::update_settings`.
- Produces: commands `network_status`, `network_set_dns`; `browserApi.networkStatus()`,
  `browserApi.setDns(dns)`; `<NetworkSettings />`.

**Steps**

- [ ] `commands.rs` (add `use crate::net::resolver::Dns;` and `use crate::net::{Net, NetworkStatus};`):

```rust
#[tauri::command]
pub fn network_status(net: State<'_, Net>) -> NetworkStatus {
    net.status()
}

/// Changes who looks site names up, at once and for later runs.
#[tauri::command]
pub fn network_set_dns(net: State<'_, Net>, state: State<'_, AppState>, dns: String) -> CmdResult<NetworkStatus> {
    let choice = Dns::parse(&dns).ok_or_else(|| AppError::Internal("unknown dns choice".into()))?;
    state.update_settings(Settings { dns: choice.as_setting().to_string(), ..state.settings() })?;
    net.resolver().set_dns(choice);
    Ok(net.status())
}
```

      Register both in `lib.rs` after `commands::set_settings`.
- [ ] `src/api.ts`: add `dns: string;` to `Settings`.
- [ ] Fixtures: add `dns: "cloudflare",` to the `Settings` object in `src/screens/Home.test.tsx`
      and to the `getSettings` mock value in `src/screens/Browser.test.tsx`. Then
      `Select-String -Path src -Pattern "lock_on_os_lock" -Recurse` and make sure no other
      literal `Settings` object lacks it.
- [ ] `src/browser/api.ts`:

```ts
export type NetworkStatus = { dns: string; refused_service: number; refused_filter: number };
```

      and in `browserApi`, after `updateLists`:

```ts
  networkStatus: () => invoke<NetworkStatus>("network_status"),
  setDns: (dns: string) => invoke<NetworkStatus>("network_set_dns", { dns }),
```

- [ ] `src/browser/NetworkSettings.test.tsx` (write first, see four failures):

```tsx
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, test, vi } from "vitest";
import NetworkSettings from "./NetworkSettings";
import { browserApi } from "./api";

vi.mock("./api", () => ({
  browserApi: { networkStatus: vi.fn(), setDns: vi.fn() },
}));

const mocked = vi.mocked(browserApi);
const encrypted = { dns: "cloudflare", refused_service: 3, refused_filter: 12 };

beforeEach(() => {
  vi.clearAllMocks();
});

test("shows who looks site names up and what that means", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  render(<NetworkSettings />);
  expect(await screen.findByLabelText("Look up site names with")).toHaveValue("cloudflare");
  expect(screen.getByRole("heading", { name: "Network" })).toBeInTheDocument();
  expect(screen.getByText(/over an encrypted connection/)).toBeInTheDocument();
});

test("shows how many connections were refused", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  render(<NetworkSettings />);
  expect(
    await screen.findByText("Refused since the app started: 12 connections to listed hosts, 3 to services of the browser engine."),
  ).toBeInTheDocument();
});

test("choosing Windows saves the choice and says what it costs", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  mocked.setDns.mockResolvedValue({ ...encrypted, dns: "system" });
  render(<NetworkSettings />);
  await userEvent.selectOptions(await screen.findByLabelText("Look up site names with"), "system");
  expect(mocked.setDns).toHaveBeenCalledWith("system");
  expect(await screen.findByText(/Windows keeps a list of the names/)).toBeInTheDocument();
  expect(screen.getByLabelText("Look up site names with")).toHaveValue("system");
});

test("a choice that could not be saved is reported and not shown as made", async () => {
  mocked.networkStatus.mockResolvedValue(encrypted);
  mocked.setDns.mockRejectedValue("internal");
  render(<NetworkSettings />);
  await userEvent.selectOptions(await screen.findByLabelText("Look up site names with"), "adguard");
  expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
  expect(screen.getByLabelText("Look up site names with")).toHaveValue("cloudflare");
});
```

- [ ] `src/browser/NetworkSettings.tsx`:

```tsx
import { useEffect, useState } from "react";
import { errorMessage } from "../api";
import { browserApi, type NetworkStatus } from "./api";

const CHOICES = [
  { value: "cloudflare", label: "Cloudflare (encrypted)" },
  { value: "adguard", label: "AdGuard (encrypted)" },
  { value: "dnssb", label: "DNS.SB (encrypted)" },
  { value: "system", label: "Windows (not encrypted)" },
];

export default function NetworkSettings() {
  const [status, setStatus] = useState<NetworkStatus | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    void browserApi.networkStatus().then((current) => {
      if (!cancelled) setStatus(current);
    });
    return () => {
      cancelled = true;
    };
  }, []);

  async function choose(dns: string) {
    setError("");
    try {
      setStatus(await browserApi.setDns(dns));
    } catch (e) {
      setError(errorMessage(e));
    }
  }

  return (
    <section className="network-settings">
      <h2>Network</h2>
      {status && (
        <>
          <label htmlFor="dns-choice">Look up site names with</label>
          <select id="dns-choice" value={status.dns} onChange={(e) => void choose(e.target.value)}>
            {CHOICES.map((choice) => (
              <option key={choice.value} value={choice.value}>
                {choice.label}
              </option>
            ))}
          </select>
          <p className="note">
            {status.dns === "system"
              ? "Windows looks site names up. They are sent unencrypted, and Windows keeps a list of the names it looked up recently."
              : "Site names are looked up over an encrypted connection and never reach Windows. The provider you choose sees the names. Your network can still see which sites you connect to."}
          </p>
          <p>
            Refused since the app started: {status.refused_filter} connections to listed hosts,{" "}
            {status.refused_service} to services of the browser engine.
          </p>
        </>
      )}
      {error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
```

- [ ] `src/screens/Browser.tsx`: import it and render `<NetworkSettings />` after
      `<BlockingSettings />`. `src/styles.css`, next to `.blocking-settings`:
      `.network-settings { max-width: 520px; margin-top: 24px; }`
- [ ] `src/screens/Browser.test.tsx`: in the `browserApi` mock add
      `networkStatus: vi.fn().mockResolvedValue({ dns: "cloudflare", refused_service: 0, refused_filter: 0 }),`
      and `setDns: vi.fn(),`; in `beforeEach`, next to the `blockingStatus` line, add
      `mockedBrowser.networkStatus.mockResolvedValue({ dns: "cloudflare", refused_service: 0, refused_filter: 0 });`
- [ ] `pnpm test` → **72 passed** (+4). `pnpm build` passes.
      `cargo test --manifest-path src-tauri/Cargo.toml` → still 164.
- [ ] Commit: `Add network settings: who looks site names up`

---

## Task 8: Quieten the engine, and cut the app's own window off

**Files:** edit `src-tauri/src/browser/engine.rs`, `src-tauri/tauri.conf.json`,
`src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/browser/selftest.rs`.

**Why:** refusing the engine's calls at the proxy is the guarantee. Asking the engine not to
make them is tidier, and the app's own window (a second WebView2, made by Tauri, that only ever
shows local files) has no proxy at all yet.

**Steps**

- [ ] `engine.rs`, `browser_args`: add one line to the format string, before `--proxy-server`:

```
         --disable-background-networking --disable-component-update --disable-domain-reliability --disable-quic \
```

- [ ] Run the self-test. Expected: 116 PASS. Compare the INFO line "connections no page request
      asked for" with the one noted in Task 6 and keep both for Task 9.

> **Uncertain point 8a.** If any check fails that passed in Task 6, remove the four switches
> one at a time (last first) until it passes again, keep the rest, and record which one broke
> what. The proxy's refusals do not depend on these switches.

- [ ] Commit: `Ask the browser engine not to make its own background connections`
- [ ] `tauri.conf.json`: in the `main` window object add

```json
        "additionalBrowserArgs": "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --proxy-server=http://127.0.0.1:9 --disable-background-networking --disable-component-update --disable-domain-reliability"
```

      Port 9 has no listener: every connection the window's engine tries to make beyond this
      machine fails at once. Loopback (the Vite dev server) and `tauri.localhost` (the built
      app's own files, answered inside the process) bypass a proxy by default, which is why
      this list has no `<-loopback>`.
- [ ] A way to prove the window still loads. `commands.rs`:

```rust
/// Debug builds only: set once the app's own interface has made its first call.
#[cfg(debug_assertions)]
pub static UI_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
```

      and as the first statement of `session_status`:

```rust
    #[cfg(debug_assertions)]
    UI_STARTED.store(true, std::sync::atomic::Ordering::Relaxed);
```

      `selftest.rs`, a second entry point:

```rust
/// A run of its own (`SLATE_SELFTEST_UI=1`): only checks that the app's own window loaded its
/// interface. Separate from `run`, because a live interface would open tabs of its own.
pub fn run_ui(app: AppHandle) {
    let mut report = Report { lines: Vec::new(), failed: false };
    let started = wait_for(60, || crate::commands::UI_STARTED.load(Ordering::Relaxed));
    report.check("the app's own window loaded its interface", started, "");
    report.lines.push(if report.failed { "RESULT FAIL".into() } else { "RESULT PASS".into() });
    let _ = fs::write(std::env::temp_dir().join("slate-selftest.log"), report.lines.join("\r\n"));
    app.exit(if report.failed { 1 } else { 0 });
}
```

      `lib.rs`, in the self-test block of `setup`, replace the `spawn` line:

```rust
                if std::env::var_os("SLATE_SELFTEST_UI").is_some() {
                    std::thread::spawn(move || browser::selftest::run_ui(handle));
                } else {
                    std::thread::spawn(move || browser::selftest::run(handle));
                }
```

- [ ] Prove it in the form users get (built files, no dev server):

```powershell
pnpm tauri build --debug --no-bundle
```

```powershell
$env:SLATE_SELFTEST = "1"; $env:SLATE_SELFTEST_UI = "1"; & "src-tauri\target\debug\slate.exe" | Out-Null; $code = $LASTEXITCODE; Remove-Item Env:SLATE_SELFTEST, Env:SLATE_SELFTEST_UI; Get-Content "$env:TEMP\slate-selftest.log"; $code
```

      Expected: `PASS the app's own window loaded its interface`, `RESULT PASS`, `0`.
- [ ] See the check fail, so that its PASS means something: temporarily remove the
      `UI_STARTED.store` line, rebuild with the same command, rerun. Expected: `FAIL the app's
      own window loaded its interface` after 60 seconds, exit code 1. Put the line back and
      rebuild.
- [ ] Run the ordinary self-test again (`cargo run`, Task 0 command): 116 PASS.

> **Uncertain point 8b.** If the window check fails with the store line in place, the window's
> engine did not accept the arguments or could not load its own files through them. Remove
> `--proxy-server=http://127.0.0.1:9` from `tauri.conf.json` only, rerun, and if it then
> passes, keep it removed and record under "Known gaps" that the app's own window is not cut
> off. If `pnpm tauri build --debug --no-bundle` itself is not available, do not invent
> another build: record the window check as "not verified" and list it for the owner.

- [ ] Commit: `Cut the app's own window off from the internet`

---

## Task 9: Verification

**Files:** create `docs/verification/2026-12-03-local-proxy.md`.

- [ ] Full run, fresh:

| Check | Expected |
|---|---|
| `cargo test --manifest-path src-tauri/Cargo.toml` | 164 unit + 1 integration |
| `pnpm test` | 72 |
| `pnpm build` | passes |
| Self-test, three times in a row | 116 PASS each (115 + INFO without `ipconfig`) |
| Self-test with `SLATE_SELFTEST_ONLINE=1`, once | 119 PASS |
| Window check (Task 8 commands) | PASS |
| Release build ignores `SLATE_SELFTEST` | no log file after 10 s (same method as piece 2c) |

- [ ] **Engine hosts.** From the online run's INFO line "connections no page request asked
      for", list every host with `Allow` that is not a self-test name. For each one decide: is
      it a service of Microsoft's browser engine (Edge, WebView2, SmartScreen, telemetry,
      component delivery)? If clearly yes, add it to `ENGINE_HOSTS` (update the array length
      and `engine_hosts_cover_their_subdomains_and_nothing_else`), rerun, and commit as
      `Refuse more browser-engine service hosts`. If unsure, do not add it; list it in the
      verification file for the owner. Never add a host that was not observed.
- [ ] **Measurements**, with one ephemeral session and `https://example.com/` open, where the
      online run allows: working-set memory of all `slate.exe` and `msedgewebview2.exe`
      processes at launch and with the tab (same method as piece 2c, which recorded about
      357 MB and 1,337 MB with a YouTube tab; say which page you used), and the thread count of
      `slate.exe` (`(Get-Process slate).Threads.Count`).
- [ ] Write `docs/verification/2026-12-03-local-proxy.md` in the shape of the earlier ones:
      results table, what each uncertain point (2a, 3a, 5a, 5b, 5c, 6a, 8a, 8b) turned out to
      be, the two INFO lines before and after Task 8, deviations, **not verified** (at least:
      anything with a real profile; real WebSocket-heavy sites; video sites under the
      32-connection limit; the "Windows" choice on a real network; the settings view by eye),
      and **known gaps** (copy the list below and correct it against what you observed).
- [ ] Commit: `Record local proxy verification results`

**Known gaps to carry into the verification file**

- The network still sees which sites are visited (the TLS handshake names them). Only the
  lookups are hidden.
- WebSocket blocking is by host, not by address: a rule for one path does not block a socket,
  and a socket to a listed host passes for a minute after any allowed request to that host.
- While a tab shows a site with blocking switched off, the proxy refuses no listed host for
  any tab.
- The engine no longer updates its components (certificate-revocation sets, the DRM module).
  They change only when Windows updates the WebView2 runtime itself.
- Chromium opens at most 32 connections at a time through the proxy.
- Any program on this PC can use the proxy while the app runs. It gives no access to anything
  of the app's.
- Quad9 and Mullvad cannot be offered without an HTTP/2 client.
- Unchanged from before: other sites get the origin as referrer; no cosmetic filtering; the
  search engine is fixed.

---

## Self-review (done while writing)

- **Counts.** Unit tests 129 → 135 → 143 → 153 → 162 → 164. Frontend 68 → 72. Self-test
  107 → 116 (+3 online). Each task's tests were counted from the code above.
- **Assertions were run, not only read.** Every test of Tasks 1 to 4 passed in a scratch crate
  built from this document (see "What is already known", point 6). The tests of Task 5
  (`settings`, `blocking_off_in_a_tab`) and Task 7 (frontend) were checked by hand only.
- **Code that has not been compiled:** the edits of Tasks 5 to 8 to existing files. They were
  written against the files as they are at `f6f6f57`, read in full for this plan.
- **Fixtures.** Both literal `Settings` objects in frontend tests are named in Task 7, with a
  search for any other. `src/App.test.tsx` mocks only what the launch and browser screens
  call; it does not open the settings view and needs no change.
- **Lock order.** `Gate::check` takes `wanted`, releases it, then may call `relaxed`, which
  takes the tab list and then `sites_off`, one after the other. The request hook calls
  `Gate::want` holding no `Browser` lock.
- **Blocking on the main thread.** `Gate::want` is a map insert. `Gate::install` is a channel
  send. Nothing in the request hook waits for the proxy.
- **Not covered by any automated check:** the `Dns::System` path on a real network, and
  `network_set_dns` end to end (its parts are unit-tested; the command is three lines).

## Open questions for the user

1. **Default provider.** Cloudflare is the default: measured here at 64 ms for a first lookup
   and 16 ms after, the same as AdGuard; DNS.SB took 466 ms and 150 ms. All three are one
   click apart in the settings. Say so if AdGuard should be the default instead.
2. **Quad9 / Mullvad.** Both need HTTP/2. That means a second, larger HTTP client in the app.
   Left out unless you want it.
3. **DRM video.** With component updates refused, the DRM module stays at whatever version the
   installed WebView2 runtime ships. Sites that insist on a newer one would not play protected
   video. Not expected to matter for this browser; say so if it does.
4. **Search-engine setting** is still not built. It is small and independent; it can be its
   own short plan or ride with piece 3.

## Handoff

Branch `local-proxy`, one commit per task, not pushed, not merged. The verification file says
what passed, what was not verified, and which hosts are waiting for a decision.
