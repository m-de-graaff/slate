//! The phone's `media` scheme: a copy on the phone, decrypted one range at a time, or the
//! desktop's video streamed through the paired channel.

use tauri::http::{header, Response, StatusCode};

use super::Phone;
use crate::mediapath::{parse_path, range, Asked};
use slate_core::sync::protocol::{Answer, Request};

fn plain(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(status).header(header::CACHE_CONTROL, "no-store").body(Vec::new()).unwrap_or_default()
}

fn jpeg(bytes: Vec<u8>) -> Response<Vec<u8>> {
    Response::builder()
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::CACHE_CONTROL, "no-store")
        .body(bytes)
        .unwrap_or_default()
}

fn partial(mime: &str, start: u64, end: u64, len: u64, bytes: Vec<u8>) -> Response<Vec<u8>> {
    let mime = mime.split(';').next().unwrap_or("video/mp4").trim().to_string();
    Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_RANGE, format!("bytes {start}-{}/{len}", start + bytes.len() as u64 - 1))
        .header(header::CONTENT_LENGTH, (end - start).to_string())
        .header(header::CACHE_CONTROL, "no-store")
        .body(bytes)
        .unwrap_or_default()
}

fn unsatisfiable(len: u64) -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_RANGE, format!("bytes */{len}"))
        .body(Vec::new())
        .unwrap_or_default()
}

/// The answer for `path` with the `Range` header `asked_range`.
pub fn respond(phone: &Phone, path: &str, asked_range: Option<&str>) -> Response<Vec<u8>> {
    let Some(asked) = parse_path(path) else { return plain(StatusCode::NOT_FOUND) };
    let id = match asked {
        Asked::Video(id) | Asked::Poster(id) => id,
    };
    let Ok(kept) = phone.kept(id) else { return plain(StatusCode::NOT_FOUND) };
    match (asked, kept) {
        (Asked::Poster(_), Some((store, copy))) => {
            let Some(thumb) = copy.thumb else { return plain(StatusCode::NOT_FOUND) };
            let whole = store.len(&thumb).and_then(|len| store.read_range(&thumb, 0, len as usize));
            whole.map_or_else(|_| plain(StatusCode::NOT_FOUND), jpeg)
        }
        (Asked::Poster(_), None) => match phone.ask(|client| client.request(&Request::Poster { id })) {
            Ok(Answer::Bytes(bytes)) if !bytes.is_empty() => jpeg(bytes),
            _ => plain(StatusCode::NOT_FOUND),
        },
        (Asked::Video(_), Some((store, copy))) => {
            let Ok(len) = store.len(&copy.blob) else { return plain(StatusCode::NOT_FOUND) };
            let Some((start, end)) = range(asked_range, len) else { return unsatisfiable(len) };
            match store.read_range(&copy.blob, start, (end - start) as usize) {
                Ok(bytes) if bytes.len() as u64 == end - start => partial(&copy.mime, start, end, len, bytes),
                _ => plain(StatusCode::INTERNAL_SERVER_ERROR),
            }
        }
        (Asked::Video(_), None) => {
            let Ok(info) = phone.info(id) else { return plain(StatusCode::BAD_GATEWAY) };
            let Some((start, end)) = range(asked_range, info.len) else { return unsatisfiable(info.len) };
            match phone.ask(|client| client.read(id, start, end - start)) {
                Ok(bytes) if bytes.len() as u64 == end - start => partial(&info.mime, start, end, info.len, bytes),
                _ => plain(StatusCode::BAD_GATEWAY),
            }
        }
    }
}
