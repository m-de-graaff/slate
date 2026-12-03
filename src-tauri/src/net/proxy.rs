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
