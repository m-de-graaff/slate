use std::fs;
use std::path::Path;

use slate_lib::crypto::KdfParams;
use slate_lib::db;
use slate_lib::session::Session;
use slate_lib::vault::Vault;

const NAME: &str = "CANARY-PROFILE-NAME-5d1c";
const VALUE: &str = "CANARY-DB-VALUE-8e2f";
const MEDIA: &[u8] = b"CANARY-MEDIA-BYTES-a94b";
const PASSCODE: &str = "CANARY-PASSCODE-77c0";

fn assert_clean(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let file_name = path.file_name().unwrap().to_string_lossy().to_string();
        assert!(!file_name.contains("CANARY"), "file name leaks: {file_name}");
        if path.is_dir() {
            assert_clean(&path);
            continue;
        }
        let raw = fs::read(&path).unwrap();
        for needle in [NAME.as_bytes(), VALUE.as_bytes(), MEDIA, PASSCODE.as_bytes()] {
            assert!(
                !raw.windows(needle.len()).any(|w| w == needle),
                "{} contains {}",
                path.display(),
                String::from_utf8_lossy(needle)
            );
        }
    }
}

#[test]
fn nothing_readable_is_left_on_disk_after_a_session_closes() {
    let root = tempfile::tempdir().unwrap();
    let vault = Vault::new(root.path().to_path_buf(), KdfParams::TEST);

    let session = Session::open(vault.create_profile(PASSCODE).unwrap()).unwrap();
    session.rename(NAME).unwrap();
    db::set_meta(session.db(), "note", VALUE).unwrap();
    let blob = session.media().put(MEDIA.repeat(5000).as_slice()).unwrap();
    drop(session);

    assert_clean(root.path());

    let session = Session::open(vault.unlock(PASSCODE).unwrap()).unwrap();
    assert_eq!(session.info().unwrap().name, NAME);
    assert_eq!(db::get_meta(session.db(), "note").unwrap().as_deref(), Some(VALUE));
    assert_eq!(session.media().read_range(&blob, 0, MEDIA.len()).unwrap(), MEDIA);
}
