//! An encrypted, authenticated connection between the desktop and a phone, keyed by a secret
//! both already hold: the one-time key from the pairing QR code, or a paired device's key.
//!
//! Handshake: the phone sends `MAGIC`, a mode byte, for a paired device its 16-byte id, and a
//! 32-byte nonce; the desktop answers with its own 32-byte nonce. Each direction then has its
//! own key, `HKDF(secret, salt = phone nonce ‖ desktop nonce)`. Every frame after that is a
//! 4-byte length and an XChaCha20-Poly1305 box whose nonce is the frame's number in its
//! direction, so frames cannot be dropped, reordered, replayed or moved to another connection
//! without the next one failing to open.

use std::io::{self, Read, Write};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::crypto::{self, Key, KEY_LEN};

pub const MAGIC: &[u8; 4] = b"SLS1";
/// The largest frame either side accepts.
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
const NONCE_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// First contact, with the key from the QR code.
    Pair,
    /// A paired device, with the key it was given when it paired.
    Device([u8; 16]),
}

fn bad(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.to_string())
}

pub struct Channel<S> {
    stream: S,
    send_key: XChaCha20Poly1305,
    recv_key: XChaCha20Poly1305,
    sent: u64,
    received: u64,
}

fn derive(secret: &Key, phone: &[u8], desktop: &[u8], info: &str) -> XChaCha20Poly1305 {
    let mut salt = phone.to_vec();
    salt.extend_from_slice(desktop);
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    // A 32-byte output is always within HKDF's limit.
    let _ = Hkdf::<Sha256>::new(Some(&salt), &secret[..]).expand(info.as_bytes(), &mut key[..]);
    XChaCha20Poly1305::new(key.as_slice().into())
}

fn nonce(counter: u64) -> XNonce {
    let mut bytes = [0u8; 24];
    bytes[16..].copy_from_slice(&counter.to_be_bytes());
    bytes.into()
}

/// The phone's side of the handshake.
pub fn connect<S: Read + Write>(mut stream: S, mode: Mode, secret: &Key) -> io::Result<Channel<S>> {
    let mine = crypto::random_bytes::<NONCE_BYTES>();
    let mut hello = MAGIC.to_vec();
    match mode {
        Mode::Pair => hello.push(0),
        Mode::Device(id) => {
            hello.push(1);
            hello.extend_from_slice(&id);
        }
    }
    hello.extend_from_slice(&mine);
    stream.write_all(&hello)?;
    stream.flush()?;
    let mut theirs = [0u8; NONCE_BYTES];
    stream.read_exact(&mut theirs)?;
    Ok(Channel {
        send_key: derive(secret, &mine, &theirs, "slate/sync/phone-to-desktop"),
        recv_key: derive(secret, &mine, &theirs, "slate/sync/desktop-to-phone"),
        stream,
        sent: 0,
        received: 0,
    })
}

/// The desktop's side: reads which secret the phone claims to have, asks `secret_for` for it,
/// and answers. `None` from `secret_for` ends the connection before anything is sent back.
pub fn accept<S: Read + Write>(mut stream: S, secret_for: impl FnOnce(Mode) -> Option<Key>) -> io::Result<(Channel<S>, Mode)> {
    let mut head = [0u8; 5];
    stream.read_exact(&mut head)?;
    if &head[..4] != MAGIC {
        return Err(bad("not a Slate phone"));
    }
    let mode = match head[4] {
        0 => Mode::Pair,
        1 => {
            let mut id = [0u8; 16];
            stream.read_exact(&mut id)?;
            Mode::Device(id)
        }
        _ => return Err(bad("unknown mode")),
    };
    let mut theirs = [0u8; NONCE_BYTES];
    stream.read_exact(&mut theirs)?;
    let secret = secret_for(mode).ok_or_else(|| bad("no key for this phone"))?;
    let mine = crypto::random_bytes::<NONCE_BYTES>();
    stream.write_all(&mine)?;
    stream.flush()?;
    Ok((
        Channel {
            send_key: derive(&secret, &theirs, &mine, "slate/sync/desktop-to-phone"),
            recv_key: derive(&secret, &theirs, &mine, "slate/sync/phone-to-desktop"),
            stream,
            sent: 0,
            received: 0,
        },
        mode,
    ))
}

impl<S: Read + Write> Channel<S> {
    pub fn send(&mut self, plain: &[u8]) -> io::Result<()> {
        if plain.len() > MAX_FRAME {
            return Err(bad("frame too large"));
        }
        let sealed = self.send_key.encrypt(&nonce(self.sent), plain).map_err(|_| bad("seal failed"))?;
        self.sent += 1;
        self.stream.write_all(&(sealed.len() as u32).to_be_bytes())?;
        self.stream.write_all(&sealed)?;
        self.stream.flush()
    }

    /// The next frame. Fails if it was not sealed with this connection's key, in this order.
    pub fn recv(&mut self) -> io::Result<Zeroizing<Vec<u8>>> {
        let mut len = [0u8; 4];
        self.stream.read_exact(&mut len)?;
        let len = u32::from_be_bytes(len) as usize;
        if len > MAX_FRAME + 16 {
            return Err(bad("frame too large"));
        }
        let mut sealed = vec![0u8; len];
        self.stream.read_exact(&mut sealed)?;
        let plain = self.recv_key.decrypt(&nonce(self.received), sealed.as_slice()).map_err(|_| bad("frame did not open"))?;
        self.received += 1;
        Ok(Zeroizing::new(plain))
    }

    pub fn get_ref(&self) -> &S {
        &self.stream
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let phone = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (desktop, _) = listener.accept().unwrap();
        (phone, desktop)
    }

    #[test]
    fn both_sides_talk_once_they_hold_the_same_secret() {
        let (phone, desktop) = pair();
        let secret = crypto::random_key();
        let theirs = secret.clone();
        let server = thread::spawn(move || {
            let (mut channel, mode) = accept(desktop, |mode| (mode == Mode::Pair).then_some(theirs)).unwrap();
            assert_eq!(mode, Mode::Pair);
            let asked = channel.recv().unwrap();
            channel.send(&[asked.as_slice(), b" back"].concat()).unwrap();
            channel.send(&vec![7u8; MAX_FRAME]).unwrap();
        });
        let mut channel = connect(phone, Mode::Pair, &secret).unwrap();
        channel.send(b"hello").unwrap();
        assert_eq!(channel.recv().unwrap().as_slice(), b"hello back");
        assert_eq!(channel.recv().unwrap().len(), MAX_FRAME);
        server.join().unwrap();
    }

    #[test]
    fn a_wrong_secret_opens_nothing() {
        let (phone, desktop) = pair();
        let server = thread::spawn(move || {
            let (mut channel, _) = accept(desktop, |_| Some(crypto::random_key())).unwrap();
            assert!(channel.recv().is_err());
        });
        let mut channel = connect(phone, Mode::Pair, &crypto::random_key()).unwrap();
        channel.send(b"hello").unwrap();
        server.join().unwrap();
    }

    #[test]
    fn a_device_id_is_passed_and_an_unknown_one_is_refused() {
        let (phone, desktop) = pair();
        let server = thread::spawn(move || {
            let result = accept(desktop, |mode| {
                assert_eq!(mode, Mode::Device([9; 16]));
                None
            });
            assert!(result.is_err());
        });
        let secret = crypto::random_key();
        // The desktop closes without answering, so the phone's handshake fails.
        assert!(connect(phone, Mode::Device([9; 16]), &secret).is_err());
        server.join().unwrap();
    }

    #[test]
    fn a_frame_changed_on_the_way_or_sent_twice_is_refused() {
        // Records what the phone sends, so it can be altered and replayed.
        struct Tap {
            inner: TcpStream,
            log: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
        }
        impl Read for Tap {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.inner.read(buf)
            }
        }
        impl Write for Tap {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.log.lock().unwrap().extend_from_slice(buf);
                self.inner.write(buf)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.inner.flush()
            }
        }
        let (phone, desktop) = pair();
        let secret = crypto::random_key();
        let theirs = secret.clone();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut desktop_side = desktop.try_clone().unwrap();
        let server = thread::spawn(move || {
            let (mut channel, _) = accept(desktop, |_| Some(theirs)).unwrap();
            assert_eq!(channel.recv().unwrap().as_slice(), b"first");
            // The same frame again: its number is wrong now.
            assert!(channel.recv().is_err());
        });
        let mut channel = connect(Tap { inner: phone, log: log.clone() }, Mode::Pair, &secret).unwrap();
        channel.send(b"first").unwrap();
        let sent = log.lock().unwrap().clone();
        let frame = &sent[MAGIC.len() + 1 + NONCE_BYTES..];
        thread::sleep(std::time::Duration::from_millis(50));
        desktop_side.flush().unwrap();
        channel.get_ref().inner.try_clone().unwrap().write_all(frame).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn something_that_is_not_a_phone_is_turned_away() {
        let (mut phone, desktop) = pair();
        phone.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        assert!(accept(desktop, |_| Some(crypto::random_key())).is_err());
    }
}
