//! A fake MEGA for the engine's tests (#2740), on MEGA's host names (`HOSTS`, resolved to the lab
//! server by the tests): the API that says a file's size, encrypted name and storage address, the
//! list of a shared folder, and a storage server that takes the part wanted at the address's end
//! (`/dl/<token>/<from>-<to>`) and answers 200 with it, encrypted. It encrypts with
//! this crate's own cipher library (AWS-LC, not the engine's), so the two check each other's
//! cipher. The protocol itself is what the engine expects: only a real link can prove that.
//!
//! A file's id says what it is: its size, padded with `-` to 7, then a letter ([`file`]).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aws_lc_rs::cipher::{AES_128, EncryptingKey, EncryptionContext, UnboundCipherKey};
use aws_lc_rs::iv::FixedLength;
use axum::body::Body;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::server::{LogEntry, Shared, unix_ms};

/// The site, its API and one of its storage servers.
pub const SITE: &str = "mega.nz";
pub const API: &str = "g.api.mega.co.nz";
pub const STORAGE: &str = "gfs1.userstorage.mega.co.nz";
/// The host names the fake MEGA answers on: resolve them to the lab server.
pub const HOSTS: [&str; 3] = [SITE, API, STORAGE];

/// The name a file shared on its own has.
pub const FILE_NAME: &str = "Lab größe 1.bin";
/// The shared folder's id and name.
pub const FOLDER: &str = "LabFoldr";
pub const FOLDER_NAME: &str = "Lab folder";
/// A folder in it, and that one's name.
pub const INNER: &str = "DirInner";
pub const INNER_NAME: &str = "inner: 2024";
/// The shared folder as an item of its own list.
const ROOT: &str = "DirRoot_";
/// The bytes the limited file gives before the limit, and how long that lasts.
const ALLOWED: u64 = 1 << 20;
const LIMITED_MS: u64 = 1500;

/// What a file does, the last letter of its id.
pub mod kind {
    /// Nothing special.
    pub const PLAIN: char = 'a';
    /// Its storage address works for under a second, and it comes slowly.
    pub const SHORT_LIVED: char = 's';
    /// It comes slowly.
    pub const SLOW: char = 'p';
    /// The transfer limit is reached after 1 MiB, for a second and a half.
    pub const LIMITED: char = 'q';
    /// The API itself says the limit is reached, for two hours.
    pub const LIMITED_API: char = 'l';
    /// One bit of what is stored is wrong, and it comes slowly.
    pub const DAMAGED: char = 'x';
    /// The API says "try again" twice.
    pub const BUSY: char = 'b';
    /// It was deleted, or taken down.
    pub const DELETED: char = 'd';
    pub const TAKEN_DOWN: char = 't';
}

/// What the fake MEGA remembers of each file: how often the API was asked, the bytes sent, when
/// its limit ends.
#[derive(Default)]
pub(crate) struct Seen(Mutex<HashMap<String, FileSeen>>);

#[derive(Default)]
struct FileSeen {
    asked: u32,
    sent: u64,
    limited_until: Option<u64>,
}

/// The id of a file of `size` (`4M`, `100001`) that behaves as `kind` says.
pub fn file(size: &str, kind: char) -> String {
    assert!(size.len() <= 7, "{size}");
    format!("{size:-<7}{kind}")
}

fn parse(id: &str) -> Option<(u64, char)> {
    let kind = id.chars().next_back()?;
    let size = id.get(..id.len() - kind.len_utf8())?;
    (id.len() == 8).then_some(())?;
    Some((
        crate::content::parse_size(size.trim_end_matches('-'))?,
        kind,
    ))
}

/// The content seed of the file `id` (`content::fill`).
pub fn seed(id: &str) -> u64 {
    crate::wetransfer::seed(id)
}

fn hash(of: &str) -> [u8; 32] {
    Sha256::digest(of.as_bytes()).into()
}

fn sixteen(from: &[u8]) -> [u8; 16] {
    from[..16].try_into().expect("16 bytes")
}

fn unbound(key: &[u8; 16]) -> UnboundCipherKey {
    UnboundCipherKey::new(&AES_128, key).expect("an AES-128 key")
}

/// `data`, whole blocks, in CBC mode from `iv`.
fn cbc(key: &[u8; 16], iv: [u8; 16], data: &mut [u8]) {
    EncryptingKey::cbc(unbound(key))
        .and_then(|k| k.less_safe_encrypt(data, EncryptionContext::Iv128(FixedLength::from(iv))))
        .expect("whole blocks");
}

/// `data`, whole blocks, each on its own.
fn ecb(key: &[u8; 16], data: &mut [u8]) {
    EncryptingKey::ecb(unbound(key))
        .and_then(|k| k.less_safe_encrypt(data, EncryptionContext::None))
        .expect("whole blocks");
}

/// A file's AES key and the start of its counter blocks.
fn secrets(id: &str) -> ([u8; 16], [u8; 8]) {
    let h = hash(id);
    (sixteen(&h), h[16..24].try_into().expect("8 bytes"))
}

/// The file's bytes `[from, from + len)`, encrypted.
fn stored(id: &str, from: u64, len: usize) -> Vec<u8> {
    let (key, nonce) = secrets(id);
    let skip = (from % 16) as usize;
    let mut data = vec![0; skip + len];
    crate::content::fill(seed(id), from, &mut data[skip..]);
    let mut iv = [0; 16];
    iv[..8].copy_from_slice(&nonce);
    iv[8..].copy_from_slice(&(from / 16).to_be_bytes());
    EncryptingKey::ctr(unbound(&key))
        .and_then(|k| {
            k.less_safe_encrypt(&mut data, EncryptionContext::Iv128(FixedLength::from(iv)))
        })
        .expect("any length");
    data.split_off(skip)
}

fn padded(mut data: Vec<u8>) -> Vec<u8> {
    data.resize(data.len().next_multiple_of(16), 0);
    data
}

/// The file's whole key: the AES key XORed with the rest, the counter's start, the check value of
/// its content.
fn file_key(id: &str) -> [u8; 32] {
    let (key, nonce) = secrets(id);
    let size = parse(id).map_or(0, |(size, _)| size);
    let mut iv = [0; 16];
    iv[..8].copy_from_slice(&nonce);
    iv[8..].copy_from_slice(&nonce);
    let mut macs = Vec::new();
    let (mut at, mut chunk) = (0, 128 << 10);
    while at < size {
        let n = chunk.min(size - at);
        let mut data = vec![0; n as usize];
        crate::content::fill(seed(id), at, &mut data);
        let mut data = padded(data);
        cbc(&key, iv, &mut data);
        macs.extend_from_slice(&data[data.len() - 16..]);
        at += n;
        chunk = (chunk + (128 << 10)).min(1 << 20);
    }
    let mut whole = [0; 16];
    if !macs.is_empty() {
        cbc(&key, [0; 16], &mut macs);
        whole = sixteen(&macs[macs.len() - 16..]);
    }
    let mut out = [0; 32];
    out[16..24].copy_from_slice(&nonce);
    for i in 0..4 {
        out[24 + i] = whole[i] ^ whole[4 + i];
        out[28 + i] = whole[8 + i] ^ whole[12 + i];
    }
    for i in 0..16 {
        out[i] = key[i] ^ out[16 + i];
    }
    out
}

/// A name as MEGA stores it.
fn attributes(key: &[u8; 16], name: &str) -> String {
    let mut data = padded(format!("MEGA{}", json!({ "n": name })).into_bytes());
    cbc(key, [0; 16], &mut data);
    URL_SAFE_NO_PAD.encode(data)
}

fn folder_key() -> [u8; 16] {
    sixteen(&hash("the folder's key"))
}

/// The key in the link of the file `id`, and in the shared folder's.
pub fn key(id: &str) -> String {
    URL_SAFE_NO_PAD.encode(file_key(id))
}

pub fn key_of_folder() -> String {
    URL_SAFE_NO_PAD.encode(folder_key())
}

/// The link to the file `id` on the lab's `port`, and the same as MEGA wrote it before.
pub fn link(port: u16, id: &str) -> String {
    format!("http://{SITE}:{port}/file/{id}#{}", key(id))
}

pub fn older_link(port: u16, id: &str) -> String {
    format!("http://{SITE}:{port}/#!{id}!{}", key(id))
}

/// The shared folder's link.
pub fn folder(port: u16) -> String {
    format!("http://{SITE}:{port}/folder/{FOLDER}#{}", key_of_folder())
}

/// The files of the shared folder: each one's id, the item it is in, its name.
fn files() -> Vec<(String, &'static str, &'static str)> {
    vec![
        (file("1M", kind::PLAIN), ROOT, "one.bin"),
        (file("300001", kind::PLAIN), INNER, "zwei & drei.txt"),
        (file("70000", kind::PLAIN), INNER, "..\\..\\evil.exe"),
        // A name that is only dots can't be one.
        (file("5", kind::PLAIN), ROOT, ".."),
    ]
}

fn folder_list() -> Value {
    let share = folder_key();
    let directory = |id: &str, parent: &str, name: &str| {
        let own = sixteen(&hash(id));
        let mut wrapped = own;
        ecb(&share, &mut wrapped);
        json!({"h": id, "p": parent, "u": "LabOwner123", "t": 1, "a": attributes(&own, name),
               "k": format!("{ROOT}:{}", URL_SAFE_NO_PAD.encode(wrapped)), "ts": 1_700_000_000})
    };
    let mut list = vec![
        directory(ROOT, "Unlisted", FOLDER_NAME),
        directory(INNER, ROOT, INNER_NAME),
        // An item whose key is another folder's.
        json!({"h": "OtherKey", "p": ROOT, "t": 0, "s": 5, "a": "AAAAAAAAAAAAAAAAAAAAAA",
               "k": format!("{ROOT}:{}", URL_SAFE_NO_PAD.encode([7; 32]))}),
    ];
    for (id, parent, name) in files() {
        let mut wrapped = file_key(&id);
        ecb(&share, &mut wrapped);
        let wrapped = URL_SAFE_NO_PAD.encode(wrapped);
        list.push(json!({
            "h": id, "p": parent, "u": "LabOwner123", "t": 0,
            "a": attributes(&secrets(&id).0, name),
            // Shared twice: the first key is for someone else.
            "k": format!("Someone1:{}/{ROOT}:{wrapped}", URL_SAFE_NO_PAD.encode([9; 32])),
            "s": parse(&id).map(|(size, _)| size), "ts": 1_700_000_000,
        }));
    }
    json!({ "f": list, "sn": "AAAAAAAAAAA", "noc": 1 })
}

/// Every request on MEGA's host names (`server::by_host`), `body` the request's.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle(
    shared: Arc<Shared>,
    peer: SocketAddr,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: &[u8],
    host: &str,
    port: &str,
) -> Response {
    let path = uri.path().to_owned();
    let query = uri.query().map(str::to_owned);
    let entry = shared.begin(peer, &method, path.clone(), query.clone(), &headers, body);
    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (host, segs.as_slice()) {
        (API, ["cs"]) if method == Method::POST => {
            let folder = query
                .as_deref()
                .unwrap_or("")
                .split('&')
                .find_map(|q| q.strip_prefix("n="));
            let said = api(&shared, body, folder, port);
            answer(shared, entry, StatusCode::OK, &said.to_string())
        }
        (STORAGE, ["dl", token, rest @ ..]) => storage(shared, entry, token, rest.first()),
        // The site: an app that needs its scripts.
        (SITE, _) => answer(
            shared,
            entry,
            StatusCode::OK,
            "<!DOCTYPE html><html><head><title>MEGA</title></head><body></body></html>",
        ),
        _ => answer(shared, entry, StatusCode::NOT_FOUND, ""),
    }
}

fn answer(shared: Arc<Shared>, mut entry: LogEntry, status: StatusCode, body: &str) -> Response {
    entry.body_len = body.len() as u64;
    entry.bytes_sent = body.len() as u64;
    let kind = if body.starts_with('<') {
        "text/html"
    } else {
        "application/json"
    };
    shared.record(entry, status.as_u16(), "api");
    (status, [(header::CONTENT_TYPE, kind)], body.to_owned()).into_response()
}

fn api(shared: &Shared, body: &[u8], folder: Option<&str>, port: &str) -> Value {
    let asked: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let text = |k: &str| asked[0][k].as_str().unwrap_or("").to_owned();
    match (text("a").as_str(), folder) {
        ("f", Some(FOLDER)) => json!([folder_list()]),
        ("f", _) => json!(-9),
        ("g", _) => {
            // A folder's file is asked by its item, with the folder; a shared file by its link.
            let id = match folder {
                Some(FOLDER) => text("n"),
                Some(_) => return json!(-9),
                None => text("p"),
            };
            let Some((size, does)) = parse(&id) else {
                return json!([-9]);
            };
            let asked = {
                let mut seen = shared.mega.0.lock().unwrap();
                let seen = seen.entry(id.clone()).or_default();
                seen.asked += 1;
                seen.asked
            };
            match does {
                kind::DELETED => return json!([-9]),
                kind::TAKEN_DOWN => return json!([{ "e": -16 }]),
                kind::LIMITED_API => return json!([{ "e": -17, "tl": 7200 }]),
                kind::BUSY if asked <= 2 => return json!(-3),
                _ => {}
            }
            let lasts = if does == kind::SHORT_LIVED {
                700
            } else {
                600_000
            };
            let name = files()
                .iter()
                .find(|(f, ..)| folder.is_some() && *f == id)
                .map_or(FILE_NAME, |(.., name)| name);
            json!([{
                "s": size,
                "at": attributes(&secrets(&id).0, name),
                "msd": 1,
                "g": format!("http://{STORAGE}:{port}/dl/{}.{asked}.{id}", unix_ms() + lasts),
            }])
        }
        _ => json!(-2),
    }
}

/// The file of `token` (`<until>.<n>.<id>`), or the `part` (`<from>-<to>`) of it.
fn storage(shared: Arc<Shared>, mut entry: LogEntry, token: &str, part: Option<&&str>) -> Response {
    let mut fields = token.splitn(3, '.');
    let until = fields.next().and_then(|t| t.parse::<u64>().ok());
    let id = fields.nth(1).unwrap_or("").to_owned();
    let (Some(until), Some((size, does))) = (until, parse(&id)) else {
        return answer(shared, entry, StatusCode::NOT_FOUND, "");
    };
    if unix_ms() >= until {
        return answer(shared, entry, StatusCode::FORBIDDEN, "");
    }
    let asked = match part {
        Some(p) => p
            .split_once('-')
            .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()? + 1))),
        None => Some((0, size)),
    };
    let Some((from, to)) = asked.filter(|(a, b)| a < b && *b <= size) else {
        return answer(shared, entry, StatusCode::RANGE_NOT_SATISFIABLE, "");
    };
    if does == kind::LIMITED
        && let Some(left) = limit_left(&shared, &id)
    {
        shared.record(entry, 509, "limit");
        let status = StatusCode::from_u16(509).expect("a status");
        let left = left.div_ceil(1000).to_string();
        return (status, [("x-mega-time-left", left)]).into_response();
    }
    entry.body_len = to - from;
    let pace = match does {
        kind::SHORT_LIVED | kind::SLOW | kind::LIMITED | kind::DAMAGED => Duration::from_millis(20),
        _ => Duration::ZERO,
    };
    shared.record(entry, 200, "file");
    let sent = futures::stream::unfold(from, move |at| {
        let (shared, id) = (shared.clone(), id.clone());
        async move {
            if at >= to {
                return None;
            }
            tokio::time::sleep(pace).await;
            let n = (to - at).min(16 << 10);
            // Cut off: the next request is told why.
            if does == kind::SHORT_LIVED && unix_ms() >= until {
                return Some((Err(std::io::Error::other("the address expired")), to));
            }
            if does == kind::LIMITED && !allowed(&shared, &id, n) {
                return Some((Err(std::io::Error::other("the limit")), to));
            }
            let mut data = stored(&id, at, n as usize);
            if does == kind::DAMAGED && (at..at + n).contains(&(size / 2)) {
                data[(size / 2 - at) as usize] ^= 1;
            }
            Some((Ok(data), at + n))
        }
    });
    (
        StatusCode::OK,
        [
            (header::CONTENT_LENGTH, (to - from).to_string()),
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
        ],
        Body::from_stream(sent),
    )
        .into_response()
}

/// The time left of the file's limit, ms; None: not limited (yet, or any more).
fn limit_left(shared: &Shared, id: &str) -> Option<u64> {
    let mut seen = shared.mega.0.lock().unwrap();
    let until = seen.entry(id.to_owned()).or_default().limited_until?;
    until.checked_sub(unix_ms()).filter(|left| *left > 0)
}

/// Whether `n` more bytes of the file may go; the ones over [`ALLOWED`] start its limit.
fn allowed(shared: &Shared, id: &str, n: u64) -> bool {
    let mut seen = shared.mega.0.lock().unwrap();
    let seen = seen.entry(id.to_owned()).or_default();
    match seen.limited_until {
        Some(until) => unix_ms() >= until,
        None if seen.sent + n > ALLOWED => {
            seen.limited_until = Some(unix_ms() + LIMITED_MS);
            false
        }
        None => {
            seen.sent += n;
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_says_the_files_size_and_what_it_does() {
        assert_eq!(file("4M", kind::PLAIN), "4M-----a");
        assert_eq!(parse("4M-----a"), Some((4 << 20, 'a')));
        assert_eq!(parse("100001-x"), Some((100_001, 'x')));
        assert_eq!(parse("DirInner"), None);
    }

    /// What a part is doesn't depend on where it was asked from.
    #[test]
    fn a_part_is_the_same_wherever_it_starts() {
        let id = file("1000", kind::PLAIN);
        let whole = stored(&id, 0, 1000);
        for (from, len) in [(0, 1), (1, 40), (15, 2), (16, 16), (999, 1)] {
            assert_eq!(stored(&id, from, len), whole[from as usize..][..len]);
        }
    }
}
