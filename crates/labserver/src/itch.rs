//! A fake itch.io for the engine's tests. Its host names are told apart by the `Host` header (the
//! tests resolve them to the lab server, `HOSTS`), and each answers as itch.io does: a game's page
//! and its download page hold no address of a file, only the token its button sends back
//! (`POST /<game>/file/<file>`), which answers one on the storage host that lasts a while (from
//! its first request) and is refused 403 after. The pages are written here, not copied.
//!
//! A game's name says how long an address lasts and whether it was bought ([`game`]): a bought
//! game gives its file for the key in its download page alone. A file's number is its size.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::{Bytes, HttpBody};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};

use crate::rapidgator::expiry;
use crate::server::{LogEntry, Shared, serve, unix_ms};

/// A maker's host, and the storage its files' addresses lead to.
pub const SITE: &str = "lab-maker.itch.io";
pub const FILES: &str = "itchio-mirror.lab.r2.cloudflarestorage.com";
/// The host names the fake itch.io answers on: resolve them to the lab server.
pub const HOSTS: [&str; 2] = [SITE, FILES];
/// The name its files are served under.
pub const FILE_NAME: &str = "Lab Game.zip";
/// The key of every purchase, in its download page only.
const KEY: &str = "lab/key=";

/// A game whose files' addresses last `ttl_ms` (`free700`, `bought700`).
pub fn game(ttl_ms: u64, bought: bool) -> String {
    format!("{}{ttl_ms}", if bought { "bought" } else { "free" })
}

fn parse(game: &str) -> Option<(u64, bool)> {
    let (ttl, bought) = match game.strip_prefix("bought") {
        Some(ttl) => (ttl, true),
        None => (game.strip_prefix("free")?, false),
    };
    Some((ttl.parse().ok()?, bought))
}

/// The page of `game` its download was started from, at the lab's `port`: its download page.
pub fn page(port: u16, game: &str) -> String {
    format!("http://{SITE}:{port}/{game}/download/lab-visit")
}

static LINKS: AtomicU64 = AtomicU64::new(0);

/// A new address of a file of `size` bytes, good for `ttl_ms` from its first request (0: expired).
pub fn link(port: u16, ttl_ms: u64, size: usize) -> String {
    let n = LINKS.fetch_add(1, Ordering::SeqCst);
    format!(
        "http://{FILES}:{port}/upload2/game/7/{size}?X-Amz-Expires=60&X-Amz-Signature=f{ttl_ms}-itch-{n}"
    )
}

/// Every request on itch.io's host names (`server::by_host`).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle(
    shared: Arc<Shared>,
    peer: SocketAddr,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: &Bytes,
    host: &str,
    port: &str,
) -> Response {
    let path = uri.path().to_owned();
    let query: Vec<(String, String)> =
        serde_urlencoded::from_str(uri.query().unwrap_or_default()).unwrap_or_default();
    let asked = |n: &str| query.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
    let entry = shared.begin(
        peer,
        &method,
        path.clone(),
        uri.query().map(str::to_owned),
        &headers,
        &[],
    );
    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (host, segs.as_slice()) {
        (SITE, [name, "file", size]) if method == Method::POST => {
            let form: Vec<(String, String)> =
                serde_urlencoded::from_bytes(body).unwrap_or_default();
            let token = form.iter().find(|(k, _)| k == "csrf_token");
            // The page's token, with the cookie the page set beside it.
            let known = token.is_some_and(|(_, t)| {
                let cookie = format!("itchio_token={t}");
                headers
                    .get_all(header::COOKIE)
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .flat_map(|v| v.split(';'))
                    .any(|c| c.trim() == cookie)
            });
            let answer = match (parse(name), size.parse::<usize>()) {
                (Some((_, true)), _) if asked("key") != Some(KEY) => {
                    r#"{"errors":["invalid key"]}"#.to_owned()
                }
                (Some((ttl, _)), Ok(size)) if known => {
                    let url = link(port.parse().unwrap_or(80), ttl, size);
                    format!(r#"{{"url":"{url}","external":false}}"#)
                }
                _ => r#"{"errors":["invalid request"]}"#.to_owned(),
            };
            let resp = ([(header::CONTENT_TYPE, "application/json")], answer).into_response();
            sent(resp, shared, entry, "api")
        }
        (SITE, [name, rest @ ..]) if parse(name).is_some() => {
            let n = LINKS.fetch_add(1, Ordering::SeqCst);
            let bought = parse(name).is_some_and(|(_, b)| b) && rest.first() == Some(&"download");
            let key = match bought {
                true => format!(r#""key":"{KEY}","#),
                false => String::new(),
            };
            let html = format!(
                "<!DOCTYPE html><html><head><title>Lab Game</title>\
                 <meta name=\"csrf_token\" value=\"lab-{n}\" /></head><body>\n\
                 <a class=\"button download_btn\" href=\"javascript:void(0);\">Download</a>\n\
                 <script>init_GameDownload('#game_download_1', {{{key}\"game\":{{\"id\":7}}}});\
                 </script>\n</body></html>"
            );
            let cookie = format!("itchio_token=lab-{n}; Path=/; HttpOnly");
            let resp = ([(header::SET_COOKIE, cookie)], Html(html)).into_response();
            sent(resp, shared, entry, "page")
        }
        // The file, while its address lasts; refused after, as the storage does.
        (FILES, ["upload2", "game", _, size]) => {
            let token = asked("X-Amz-Signature").unwrap_or_default();
            let until = token.split('-').next().and_then(|e| expiry(token, e));
            if until.is_none_or(|until| unix_ms() >= until) {
                let resp = (
                    StatusCode::FORBIDDEN,
                    "<Error><Code>ExpiredRequest</Code></Error>",
                );
                return sent(resp.into_response(), shared, entry, "expired");
            }
            serve(shared, entry, &method, size, Some(FILE_NAME), "").await
        }
        _ => sent(
            StatusCode::NOT_FOUND.into_response(),
            shared,
            entry,
            "error",
        ),
    }
}

fn sent(resp: Response, shared: Arc<Shared>, mut entry: LogEntry, outcome: &str) -> Response {
    let len = resp.body().size_hint().exact().unwrap_or(0);
    entry.body_len = len;
    entry.bytes_sent = len;
    shared.record(entry, resp.status().as_u16(), outcome);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_games_name_says_its_addresses_life_and_whether_it_was_bought() {
        assert_eq!(parse(&game(700, false)), Some((700, false)));
        assert_eq!(parse(&game(60_000, true)), Some((60_000, true)));
        assert_eq!(parse("ui-pack"), None);
    }
}
