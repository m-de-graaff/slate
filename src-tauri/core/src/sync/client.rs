//! The phone's side, in Rust: what the Android app runs, and what the tests drive the
//! desktop with.

use std::io;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use zeroize::Zeroizing;

use crate::crypto::{Key, KEY_LEN};
use crate::sync::channel::{self, Channel, Mode};
use crate::sync::protocol::{read_frame, Answer, Info, Reply, Request};

/// What a phone keeps after pairing, to come back without a QR code.
#[derive(Clone)]
pub struct Credentials {
    pub device_id: [u8; 16],
    pub device_key: Key,
}

/// What the pairing QR code says: `slate-pair:1?h=<address>&k=<key in hex>`.
pub fn pairing_text(addr: SocketAddr, key: &Key) -> String {
    format!("slate-pair:1?h={addr}&k={}", hex::encode(&key[..]))
}

pub fn parse_pairing(text: &str) -> Option<(SocketAddr, Key)> {
    let query = text.strip_prefix("slate-pair:1?")?;
    let (mut host, mut key) = (None, None);
    for part in query.split('&') {
        match part.split_once('=')? {
            ("h", value) => host = value.parse::<SocketAddr>().ok(),
            ("k", value) => {
                let bytes = Zeroizing::new(hex::decode(value).ok()?);
                let mut out: Key = Zeroizing::new([0u8; KEY_LEN]);
                if bytes.len() != KEY_LEN {
                    return None;
                }
                out.copy_from_slice(&bytes);
                key = Some(out);
            }
            _ => {}
        }
    }
    Some((host?, key?))
}

fn bad(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.to_string())
}

pub struct Client {
    channel: Channel<TcpStream>,
    pub profile: String,
}

fn open(addr: SocketAddr, mode: Mode, key: &Key) -> io::Result<Channel<TcpStream>> {
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_nodelay(true)?;
    channel::connect(stream, mode, key)
}

impl Client {
    /// First contact, with what the QR code said. Returns the credentials to keep.
    pub fn pair(addr: SocketAddr, key: &Key, name: &str) -> io::Result<(Self, Credentials)> {
        let mut channel = open(addr, Mode::Pair, key)?;
        match ask(&mut channel, &Request::Hello { name: name.into() })? {
            Answer::Reply(Reply::Paired { device_id, device_key, profile }) => {
                let id: [u8; 16] = hex::decode(&device_id).ok().and_then(|v| v.try_into().ok()).ok_or_else(|| bad("bad id"))?;
                let bytes = Zeroizing::new(hex::decode(&device_key).map_err(|_| bad("bad key"))?);
                if bytes.len() != KEY_LEN {
                    return Err(bad("bad key"));
                }
                let mut key: Key = Zeroizing::new([0u8; KEY_LEN]);
                key.copy_from_slice(&bytes);
                Ok((Self { channel, profile }, Credentials { device_id: id, device_key: key }))
            }
            other => Err(bad(&format!("pairing refused: {other:?}"))),
        }
    }

    /// A paired phone coming back.
    pub fn connect(addr: SocketAddr, credentials: &Credentials, name: &str) -> io::Result<Self> {
        let mut channel = open(addr, Mode::Device(credentials.device_id), &credentials.device_key)?;
        match ask(&mut channel, &Request::Hello { name: name.into() })? {
            Answer::Reply(Reply::Welcome { profile }) => Ok(Self { channel, profile }),
            other => Err(bad(&format!("refused: {other:?}"))),
        }
    }

    pub fn request(&mut self, request: &Request) -> io::Result<Answer> {
        ask(&mut self.channel, request)
    }

    pub fn info(&mut self, id: i64) -> io::Result<Info> {
        match self.request(&Request::Info { id })? {
            Answer::Reply(Reply::Info { info }) => Ok(info),
            other => Err(bad(&format!("{other:?}"))),
        }
    }

    pub fn read(&mut self, id: i64, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        match self.request(&Request::Read { id, offset, len })? {
            Answer::Bytes(bytes) => Ok(bytes),
            other => Err(bad(&format!("{other:?}"))),
        }
    }
}

fn ask(channel: &mut Channel<TcpStream>, request: &Request) -> io::Result<Answer> {
    channel.send(&serde_json::to_vec(request).map_err(|_| bad("encode"))?)?;
    let frame = channel.recv()?;
    read_frame(&frame).ok_or_else(|| bad("bad answer"))
}
