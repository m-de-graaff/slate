//! The `media` scheme of the app's own window: saved videos and posters, decrypted one range
//! at a time. Served on Windows as `http://media.localhost/`.

use tauri::http::{header, Response, StatusCode};
use tauri::{AppHandle, Manager};

use crate::capture::library;
use crate::media::MediaStore;
use crate::state::AppState;

pub use crate::mediapath::{parse_path, range, Asked, MAX_RANGE};

fn plain(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Vec::new())
        .unwrap_or_default()
}

/// The answer for `path` with the `Range` header `asked_range`.
pub fn respond(app: &AppHandle, path: &str, asked_range: Option<&str>) -> Response<Vec<u8>> {
    let Some(asked) = parse_path(path) else { return plain(StatusCode::NOT_FOUND) };
    let id = match asked {
        Asked::Video(id) | Asked::Poster(id) => id,
    };
    // Out of the session lock before reading: a large read must not hold up other commands.
    let found = app.state::<AppState>().with_session(|session| {
        let stored = library::stored(session.db(), id)?;
        Ok(stored.map(|stored| (session.media().clone(), stored)))
    });
    let Ok(Some((store, stored))) = found else { return plain(StatusCode::NOT_FOUND) };
    match asked {
        Asked::Poster(_) => match stored.thumb.as_deref().and_then(|thumb| whole(&store, thumb)) {
            Some(jpeg) => Response::builder()
                .header(header::CONTENT_TYPE, "image/jpeg")
                .header(header::CACHE_CONTROL, "no-store")
                .body(jpeg)
                .unwrap_or_default(),
            None => plain(StatusCode::NOT_FOUND),
        },
        Asked::Video(_) => {
            let Ok(len) = store.len(&stored.blob) else { return plain(StatusCode::NOT_FOUND) };
            let Some((start, end)) = range(asked_range, len) else {
                return Response::builder()
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                    .body(Vec::new())
                    .unwrap_or_default();
            };
            let Ok(bytes) = store.read_range(&stored.blob, start, (end - start) as usize) else {
                return plain(StatusCode::INTERNAL_SERVER_ERROR);
            };
            let mime = stored.mime.split(';').next().unwrap_or("video/mp4").trim().to_string();
            Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_RANGE, format!("bytes {start}-{}/{len}", end - 1))
                .header(header::CACHE_CONTROL, "no-store")
                .body(bytes)
                .unwrap_or_default()
        }
    }
}

fn whole(store: &MediaStore, blob: &str) -> Option<Vec<u8>> {
    let len = store.len(blob).ok()?;
    store.read_range(blob, 0, len as usize).ok()
}
