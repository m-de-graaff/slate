//! Everything between a tab and the network: a loopback proxy that every tab is pointed at.
//! Independent of Tauri and WebView2.

pub mod dnsmsg;
pub mod resolver;
pub mod gate;
