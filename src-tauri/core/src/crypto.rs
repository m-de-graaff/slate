use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

pub const KEY_LEN: usize = 32;
pub const SALT_LEN: usize = 16;
pub const NONCE_LEN: usize = 24;
pub const PREFIX_LEN: usize = 16;
pub const TAG_LEN: usize = 16;

pub type Key = Zeroizing<[u8; KEY_LEN]>;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum CryptoError {
    #[error("decryption failed")]
    Decrypt,
    #[error("key derivation failed")]
    Kdf,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    pub const PRODUCTION: Self = Self { m_cost_kib: 65536, t_cost: 3, p_cost: 1 };
    pub const TEST: Self = Self { m_cost_kib: 8, t_cost: 1, p_cost: 1 };
}

pub struct WrappedKey {
    pub nonce: [u8; NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn random_key() -> Key {
    Zeroizing::new(random_bytes::<KEY_LEN>())
}

pub fn derive_kek(
    passcode: &str,
    salt: &[u8; SALT_LEN],
    params: KdfParams,
) -> Result<Key, CryptoError> {
    let params = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(KEY_LEN))
        .map_err(|_| CryptoError::Kdf)?;
    let mut out: Key = Zeroizing::new([0u8; KEY_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passcode.as_bytes(), salt, &mut out[..])
        .map_err(|_| CryptoError::Kdf)?;
    Ok(out)
}

fn cipher(key: &Key) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new_from_slice(&key[..]).expect("key is 32 bytes")
}

pub fn wrap_key(kek: &Key, master: &Key) -> WrappedKey {
    let nonce = random_bytes::<NONCE_LEN>();
    let ciphertext = cipher(kek)
        .encrypt(XNonce::from_slice(&nonce), &master[..])
        .expect("encryption cannot fail for in-memory buffers");
    WrappedKey { nonce, ciphertext }
}

pub fn unwrap_key(kek: &Key, wrapped: &WrappedKey) -> Result<Key, CryptoError> {
    let plain = Zeroizing::new(
        cipher(kek)
            .decrypt(XNonce::from_slice(&wrapped.nonce), wrapped.ciphertext.as_slice())
            .map_err(|_| CryptoError::Decrypt)?,
    );
    if plain.len() != KEY_LEN {
        return Err(CryptoError::Decrypt);
    }
    let mut key: Key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&plain);
    Ok(key)
}

pub fn subkey(master: &Key, info: &str) -> Key {
    let mut out: Key = Zeroizing::new([0u8; KEY_LEN]);
    Hkdf::<Sha256>::new(None, &master[..])
        .expand(info.as_bytes(), &mut out[..])
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// Nonce = 16-byte per-file prefix, 4-byte big-endian chunk index, 1 byte last-flag, 3 zero bytes.
/// Binding index and last-flag into the nonce makes reordered or truncated files fail to open.
fn chunk_nonce(prefix: &[u8; PREFIX_LEN], index: u32, last: bool) -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    nonce[..PREFIX_LEN].copy_from_slice(prefix);
    nonce[PREFIX_LEN..PREFIX_LEN + 4].copy_from_slice(&index.to_be_bytes());
    nonce[PREFIX_LEN + 4] = last as u8;
    nonce
}

pub fn seal_chunk(
    key: &Key,
    prefix: &[u8; PREFIX_LEN],
    index: u32,
    last: bool,
    plaintext: &[u8],
) -> Vec<u8> {
    cipher(key)
        .encrypt(XNonce::from_slice(&chunk_nonce(prefix, index, last)), plaintext)
        .expect("encryption cannot fail for in-memory buffers")
}

pub fn open_chunk(
    key: &Key,
    prefix: &[u8; PREFIX_LEN],
    index: u32,
    last: bool,
    sealed: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    cipher(key)
        .decrypt(XNonce::from_slice(&chunk_nonce(prefix, index, last)), sealed)
        .map_err(|_| CryptoError::Decrypt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kek_is_deterministic_and_salted() {
        let a = derive_kek("1234", &[1u8; SALT_LEN], KdfParams::TEST).unwrap();
        let b = derive_kek("1234", &[1u8; SALT_LEN], KdfParams::TEST).unwrap();
        let c = derive_kek("1234", &[2u8; SALT_LEN], KdfParams::TEST).unwrap();
        let d = derive_kek("1235", &[1u8; SALT_LEN], KdfParams::TEST).unwrap();
        assert_eq!(*a, *b);
        assert_ne!(*a, *c);
        assert_ne!(*a, *d);
    }

    #[test]
    fn wrap_then_unwrap_returns_the_master_key() {
        let kek = random_key();
        let master = random_key();
        let wrapped = wrap_key(&kek, &master);
        assert_eq!(*unwrap_key(&kek, &wrapped).unwrap(), *master);
    }

    #[test]
    fn unwrap_with_wrong_kek_fails() {
        let wrapped = wrap_key(&random_key(), &random_key());
        assert_eq!(unwrap_key(&random_key(), &wrapped).unwrap_err(), CryptoError::Decrypt);
    }

    #[test]
    fn unwrap_of_tampered_ciphertext_fails() {
        let kek = random_key();
        let mut wrapped = wrap_key(&kek, &random_key());
        wrapped.ciphertext[0] ^= 1;
        assert_eq!(unwrap_key(&kek, &wrapped).unwrap_err(), CryptoError::Decrypt);
    }

    #[test]
    fn subkeys_differ_by_info_and_are_stable() {
        let master = random_key();
        assert_eq!(*subkey(&master, "slate/db/v1"), *subkey(&master, "slate/db/v1"));
        assert_ne!(*subkey(&master, "slate/db/v1"), *subkey(&master, "slate/media/v1"));
        assert_ne!(*subkey(&master, "slate/db/v1"), *master);
    }

    #[test]
    fn chunk_round_trip() {
        let key = random_key();
        let prefix = [7u8; PREFIX_LEN];
        let sealed = seal_chunk(&key, &prefix, 3, false, b"hello");
        assert_eq!(sealed.len(), 5 + TAG_LEN);
        assert_eq!(open_chunk(&key, &prefix, 3, false, &sealed).unwrap(), b"hello");
    }

    #[test]
    fn chunk_is_bound_to_its_index_and_last_flag() {
        let key = random_key();
        let prefix = [7u8; PREFIX_LEN];
        let sealed = seal_chunk(&key, &prefix, 3, false, b"hello");
        assert_eq!(open_chunk(&key, &prefix, 4, false, &sealed).unwrap_err(), CryptoError::Decrypt);
        assert_eq!(open_chunk(&key, &prefix, 3, true, &sealed).unwrap_err(), CryptoError::Decrypt);
        assert_eq!(
            open_chunk(&key, &[8u8; PREFIX_LEN], 3, false, &sealed).unwrap_err(),
            CryptoError::Decrypt
        );
    }
}
