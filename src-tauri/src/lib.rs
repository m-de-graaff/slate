pub mod crypto;
pub mod db;
pub mod error;
pub mod media;
pub mod names;
pub mod session;
pub mod settings;
pub mod state;
pub mod vault;

pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Slate");
}

#[cfg(test)]
mod tests {
    #[test]
    fn sqlcipher_is_linked() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let version: String = conn
            .query_row("PRAGMA cipher_version", [], |row| row.get(0))
            .unwrap();
        assert!(!version.is_empty());
    }
}
