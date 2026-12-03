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
