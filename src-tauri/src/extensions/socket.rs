//! The local socket block: a web socket to a program on this computer, and nowhere else.
//!
//! The contract is `extensions/api/slate.d.ts` (`slate.socket`); every call needs ``local-socket``.
//!
//! The connection does not pass the proxy, so it must not leave the machine: the address is
//! one of three ways to write this computer, and the connection is made to this computer's
//! own address whatever a name would resolve to.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use slate_core::extensions::{Installed, Permission};
use tauri::AppHandle;
use tungstenite::{Message, WebSocket};

use crate::error::AppError;

/// The most sockets one extension holds open at a time.
const MAX_OPEN: usize = 4;
/// How long a socket's thread waits for the program to say something before it looks at what
/// the extension wants sent.
const POLL: Duration = Duration::from_millis(10);

/// What the extension asks of an open socket.
enum Out {
    Text(String),
    Close,
}

/// An open socket, or one being opened: whose it is, and the way to its thread.
struct Held {
    owner: String,
    out: Sender<Out>,
}

#[derive(Default)]
struct Inner {
    /// The number the last socket got. Numbers are not used again, so a number an extension
    /// kept from a closed socket never means another one's.
    last: u32,
    open: HashMap<u32, Held>,
}

/// Every open socket of every extension.
#[derive(Clone, Default)]
struct Sockets(Arc<Mutex<Inner>>);

static SOCKETS: LazyLock<Sockets> = LazyLock::new(Sockets::default);

/// How a socket's thread tells its extension's pages that something happened.
type Tell = Box<dyn Fn(&str, Value) + Send>;

/// Answers `method` (one of `socket.*`) for extension `ext`.
pub fn call(app: &AppHandle, ext: &Installed, method: &str, args: &Value) -> Result<Value, AppError> {
    if !ext.manifest.allows(&Permission::LocalSocket) {
        return Err(AppError::NotAllowed);
    }
    let id = ext.manifest.id.as_str();
    let text = |name: &str| args.get(name).and_then(Value::as_str).ok_or(AppError::NotAllowed);
    let socket = || args.get("socket").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or(AppError::NotAllowed);
    match method {
        "socket.open" => {
            let (app, to) = (app.clone(), id.to_string());
            let tell: Tell = Box::new(move |name, data| crate::extensions::emit(&app, &to, name, data));
            Ok(json!(SOCKETS.open(id, text("address")?, tell)?))
        }
        "socket.send" => SOCKETS.send(id, socket()?, text("text")?).map(|()| Value::Null),
        "socket.close" => SOCKETS.close(id, socket()?).map(|()| Value::Null),
        _ => Err(AppError::NotAllowed),
    }
}

/// Lets go of what extension `id` holds here, or of everything when `None`.
pub fn stop(_app: &AppHandle, id: Option<&str>) {
    SOCKETS.stop(id);
}

/// Where the web socket at `address` is, if the address is one of the three ways to write
/// this computer: `ws://127.0.0.1`, `ws://localhost` or `ws://[::1]`, with a port. `localhost`
/// is not looked up: a name can be made to point anywhere, these addresses cannot.
fn loopback(address: &str) -> Option<Vec<SocketAddr>> {
    let url = url::Url::parse(address).ok()?;
    if url.scheme() != "ws" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let port = url.port_or_known_default()?;
    let (v4, v6) = (SocketAddr::from((Ipv4Addr::LOCALHOST, port)), SocketAddr::from((Ipv6Addr::LOCALHOST, port)));
    match url.host()? {
        url::Host::Ipv4(ip) if ip == Ipv4Addr::LOCALHOST => Some(vec![v4]),
        url::Host::Ipv6(ip) if ip == Ipv6Addr::LOCALHOST => Some(vec![v6]),
        url::Host::Domain("localhost") => Some(vec![v4, v6]),
        _ => None,
    }
}

/// Connects to the first of `targets` that answers and greets it as a web socket.
fn connect(address: &str, targets: &[SocketAddr]) -> Result<WebSocket<TcpStream>, String> {
    let stream = targets
        .iter()
        .find_map(|target| TcpStream::connect_timeout(target, Duration::from_secs(3)).ok())
        .ok_or("Nothing is answering at that address. Is the program running with its server started?")?;
    stream.set_nodelay(true).ok();
    // A program that takes the connection and then says nothing does not hold the call forever.
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let (socket, _) = tungstenite::client(address, stream).map_err(|e| format!("The program at that address refused the connection: {e}"))?;
    socket.get_ref().set_read_timeout(Some(POLL)).ok();
    Ok(socket)
}

/// One socket's life after it opened: sends what the extension asks and tells it what arrives.
/// How it ended, to be told once; `None` when the way to it is gone, which is how an extension
/// that was stopped lets go, and nobody is left to tell.
fn run(mut socket: WebSocket<TcpStream>, number: u32, inbox: Receiver<Out>, tell: &Tell) -> Option<&'static str> {
    loop {
        loop {
            match inbox.try_recv() {
                Ok(Out::Text(text)) => {
                    if socket.send(Message::text(text)).is_err() {
                        return Some("The connection was lost.");
                    }
                }
                Ok(Out::Close) => {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    return Some("Closed.");
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = socket.close(None);
                    let _ = socket.flush();
                    return None;
                }
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => tell("socket.message", json!({ "socket": number, "text": text.as_str() })),
            Ok(Message::Close(_)) => return Some("The program closed the connection."),
            // Only text is passed on; pings are answered by the library.
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return Some("The connection was lost."),
        }
    }
}

impl Sockets {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Opens a socket for extension `owner`; its number once it is open. A place is taken
    /// before connecting, so that opening several at once does not get past the most allowed.
    fn open(&self, owner: &str, address: &str, tell: Tell) -> Result<u32, AppError> {
        let targets = loopback(address).ok_or(AppError::NotAllowed)?;
        let (out, inbox) = mpsc::channel();
        let number = {
            let mut inner = self.lock();
            if inner.open.values().filter(|held| held.owner == owner).count() >= MAX_OPEN {
                return Err(AppError::NotAllowed);
            }
            inner.last += 1;
            let number = inner.last;
            inner.open.insert(number, Held { owner: owner.to_string(), out });
            number
        };
        match connect(address, &targets) {
            Ok(socket) => {
                let all = self.clone();
                thread::spawn(move || {
                    let ended = run(socket, number, inbox, &tell);
                    // Gone before it is said to be: once a page hears of the end, the number means nothing.
                    all.lock().open.remove(&number);
                    if let Some(reason) = ended {
                        tell("socket.closed", json!({ "socket": number, "reason": reason }));
                    }
                });
                Ok(number)
            }
            Err(why) => {
                self.lock().open.remove(&number);
                Err(AppError::Internal(why))
            }
        }
    }

    /// The way to socket `number`, if it is open and `owner`'s. Another extension's socket is
    /// as much there as none at all.
    fn held(&self, owner: &str, number: u32) -> Result<Sender<Out>, AppError> {
        self.lock().open.get(&number).filter(|held| held.owner == owner).map(|held| held.out.clone()).ok_or(AppError::NotAllowed)
    }

    fn send(&self, owner: &str, number: u32, text: &str) -> Result<(), AppError> {
        self.held(owner, number)?.send(Out::Text(text.to_string())).map_err(|_| AppError::NotAllowed)
    }

    fn close(&self, owner: &str, number: u32) -> Result<(), AppError> {
        let out = self.held(owner, number)?;
        self.lock().open.remove(&number);
        let _ = out.send(Out::Close);
        Ok(())
    }

    /// Closes the sockets of extension `id`, or all of them. Their threads find the way to
    /// them gone and close the connections.
    fn stop(&self, id: Option<&str>) {
        self.lock().open.retain(|_, held| id.is_some_and(|id| held.owner != id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    /// A program on this computer: answers every text with "echo: " and the text, and closes
    /// when told "bye". Its address, and the number of connections it has at the moment.
    fn program() -> (String, Arc<Mutex<i32>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("ws://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let connected = Arc::new(Mutex::new(0));
        let count = connected.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let count = count.clone();
                thread::spawn(move || {
                    let mut socket = tungstenite::accept(stream).unwrap();
                    *count.lock().unwrap() += 1;
                    while let Ok(message) = socket.read() {
                        let Message::Text(text) = message else { continue };
                        if text.as_str() == "bye" {
                            let _ = socket.close(None);
                        } else if socket.send(Message::text(format!("echo: {text}"))).is_err() {
                            break;
                        }
                    }
                    *count.lock().unwrap() -= 1;
                });
            }
        });
        (address, connected)
    }

    /// A way to tell, and what was told.
    fn told() -> (Tell, Receiver<(String, Value)>) {
        let (sender, receiver) = mpsc::channel();
        (Box::new(move |name, data| drop(sender.send((name.to_string(), data)))), receiver)
    }

    fn silent() -> Tell {
        Box::new(|_, _| {})
    }

    fn next(heard: &Receiver<(String, Value)>) -> (String, Value) {
        heard.recv_timeout(Duration::from_secs(5)).expect("nothing was told")
    }

    fn wait(mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if done() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn only_this_computer_is_accepted() {
        let port = |address: &str| loopback(address).map(|targets| targets.iter().map(|t| (t.ip().is_loopback(), t.port())).collect::<Vec<_>>());
        assert_eq!(port("ws://127.0.0.1:12345"), Some(vec![(true, 12345)]));
        assert_eq!(port("ws://[::1]:12345/path"), Some(vec![(true, 12345)]));
        assert_eq!(port("ws://localhost:12345"), Some(vec![(true, 12345), (true, 12345)]), "both of this computer's addresses, without looking the name up");
        for refused in [
            "ws://192.168.1.5:12345",
            "wss://127.0.0.1:12345",
            "http://127.0.0.1:12345",
            "ws://example.com:12345",
            "ws://127.0.0.1.example.com:12345",
            "ws://localhost.example.com:12345",
            "ws://127.0.0.2:12345",
            "ws://0.0.0.0:12345",
            "ws://[::ffff:192.168.1.5]:12345",
            "ws://127.0.0.1@example.com:12345",
            "ws://user@127.0.0.1:12345",
            "ws://example.com:12345/#@127.0.0.1",
            "127.0.0.1:12345",
            "",
        ] {
            assert_eq!(loopback(refused), None, "{refused}");
            assert!(matches!(Sockets::default().open("one", refused, silent()), Err(AppError::NotAllowed)), "{refused}");
        }
    }

    #[test]
    fn a_program_that_is_not_there_is_said_in_plain_words() {
        // A port that was just free.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let sockets = Sockets::default();
        match sockets.open("one", &format!("ws://127.0.0.1:{port}"), silent()) {
            Err(AppError::Internal(why)) => assert!(why.contains("Nothing is answering"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert!(sockets.lock().open.is_empty(), "the place it took is given back");
    }

    #[test]
    fn text_goes_to_the_program_and_its_answers_come_back() {
        let (address, _) = program();
        let sockets = Sockets::default();
        let (tell, heard) = told();
        let socket = sockets.open("one", &address, tell).unwrap();
        sockets.send("one", socket, "hello").unwrap();
        assert_eq!(next(&heard), ("socket.message".to_string(), json!({ "socket": socket, "text": "echo: hello" })));
        sockets.send("one", socket, "again").unwrap();
        assert_eq!(next(&heard).1["text"], "echo: again");

        // The program ends the connection: said once, and the socket is no more.
        sockets.send("one", socket, "bye").unwrap();
        assert_eq!(next(&heard), ("socket.closed".to_string(), json!({ "socket": socket, "reason": "The program closed the connection." })));
        assert!(sockets.send("one", socket, "anyone?").is_err());
        assert!(sockets.close("one", socket).is_err());

        // The extension ends it: said too, and the program sees it go.
        let (tell, heard) = told();
        let (address, connected) = program();
        let socket = sockets.open("one", &address, tell).unwrap();
        assert!(wait(|| *connected.lock().unwrap() == 1));
        sockets.close("one", socket).unwrap();
        assert_eq!(next(&heard), ("socket.closed".to_string(), json!({ "socket": socket, "reason": "Closed." })));
        assert!(sockets.send("one", socket, "hello").is_err());
        assert!(wait(|| *connected.lock().unwrap() == 0), "the program was left connected");
    }

    #[test]
    fn a_socket_is_only_its_own_extensions() {
        let (address, _) = program();
        let sockets = Sockets::default();
        let (tell, heard) = told();
        let socket = sockets.open("one", &address, tell).unwrap();
        assert!(matches!(sockets.send("two", socket, "mine now"), Err(AppError::NotAllowed)));
        assert!(matches!(sockets.close("two", socket), Err(AppError::NotAllowed)));
        assert!(matches!(sockets.send("two", socket + 1, "none"), Err(AppError::NotAllowed)), "the same answer as for no socket at all");
        sockets.send("one", socket, "still mine").unwrap();
        assert_eq!(next(&heard).1["text"], "echo: still mine", "and nothing of the other's went out before it");
    }

    #[test]
    fn an_extension_holds_only_so_many_and_lets_go_of_them_when_stopped() {
        let (address, connected) = program();
        let sockets = Sockets::default();
        let (tell, heard) = told();
        let mine: Vec<u32> = (0..MAX_OPEN).map(|_| sockets.open("one", &address, silent()).unwrap()).collect();
        assert!(matches!(sockets.open("one", &address, silent()), Err(AppError::NotAllowed)), "one too many");
        let other = sockets.open("two", &address, tell).unwrap();
        assert!(wait(|| *connected.lock().unwrap() == MAX_OPEN as i32 + 1));

        sockets.close("one", mine[0]).unwrap();
        let again = sockets.open("one", &address, silent()).unwrap();
        assert!(!mine.contains(&again) && again != other, "a number is not used twice");

        sockets.stop(Some("one"));
        assert!(wait(|| *connected.lock().unwrap() == 1), "the stopped extension's connections are closed");
        assert!(sockets.send("one", again, "hello").is_err());
        sockets.send("two", other, "hello").unwrap();
        assert_eq!(next(&heard).1["text"], "echo: hello", "the other extension's is untouched");

        sockets.stop(None);
        assert!(wait(|| *connected.lock().unwrap() == 0));
        assert!(sockets.send("two", other, "hello").is_err());
    }
}
