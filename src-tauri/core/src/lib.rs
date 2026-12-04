//! What the desktop app and the phone app share: the vault and its profiles, encrypted
//! storage, the saved-video library, and the encrypted channel a phone talks to the desktop
//! over. Nothing here depends on Windows, a webview or Tauri.

pub mod copies;
pub mod crypto;
pub mod db;
pub mod error;
pub mod extensions;
pub mod fmp4;
pub mod kept;
pub mod matching;
pub mod media;
pub mod mediapath;
pub mod motion;
pub mod names;
pub mod places;
pub mod playlists;
pub mod scriptindex;
pub mod scripts;
pub mod session;
pub mod settings;
pub mod state;
pub mod vault;
pub mod videos;

/// The phone's channel to the desktop: handshake, frames, requests, and the phone's client.
pub mod sync {
    pub mod channel;
    pub mod client;
    pub mod devices;
    pub mod protocol;
}
