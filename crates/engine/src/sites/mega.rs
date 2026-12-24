//! MEGA's public links (#2740): `mega.nz/file/<id>#<key>`, a folder's `mega.nz/folder/<id>#<key>`
//! (alone, or with `/file/<node>` or `/folder/<node>` in it) and the older `mega.nz/#!<id>!<key>`
//! and `#F!<id>!<key>!<node>`.
//!
//! MEGA stores files encrypted, and the key is in the link's `#` part, which no browser sends to
//! a server; MDM doesn't either. MEGA's API, asked with the link's id alone, says the file's size,
//! its encrypted name and an address on a storage server that lasts for a while. The storage
//! server takes the part wanted at the address's end (`<address>/<from>-<to>`) and answers 200
//! with that part, encrypted; `download::Ctx::mega` decrypts it as it arrives and checks the
//! finished file against the key's own check value ([`FileKey`]).
//!
//! What MEGA refuses stays refused: a free visitor's transfer limit is told, with the time MEGA
//! gives until it ends, and waited out.
//!
//! The link's parts are secret but for its id: nothing here prints a key ([`Link`]'s `Debug`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use reqwest::StatusCode;
use reqwest::header::{self, HeaderMap, HeaderValue};
use serde_json::{Value, json};
use url::Url;

use super::Refusal;
pub(crate) use super::megacipher::Decipher;
pub use super::megacipher::FileKey;
use super::megacipher::{open_attributes, unwrap_key};
use crate::download::{Error, Options, asking_client, build, retry_after};

/// Its name, as errors and the event log write it.
pub(crate) const NAME: &str = "MEGA";
/// The host names its links are on.
const HOSTS: &[&str] = &["mega.nz", "mega.co.nz", "mega.app"];
/// Its API's host.
const API: &str = "g.api.mega.co.nz";
/// The most connections one file gets, MDM's own choice: enough to fill an ordinary line, few
/// enough to be a modest visitor on servers that serve it for free.
pub(crate) const CONNECTIONS: u32 = 6;
/// The most of an API answer read: a file's is under a kilobyte, a folder's has every item in it.
const ANSWER_MAX: usize = 64 << 20;
/// How many times a "try again" from the API is followed at once, the wait doubling each time.
const TRIES: u32 = 5;
/// How long a folder's list is good for the files downloaded from it.
const LIST_FOR: Duration = Duration::from_secs(600);
/// The deepest folder listed.
const DEPTH: usize = 60;
/// The longest time until the transfer limit ends that is believed.
const LIMIT_MAX: Duration = Duration::from_secs(7 * 24 * 3600);

/// Base64 as its links and answers write it: `-` and `_`, no `=`, the last letter's spare bits
/// whatever they are.
const B64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::URL_SAFE,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// What a MEGA link leads to.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Link {
    /// A file shared on its own: its id, and the key's text when the link has it.
    File { id: String, key: Option<String> },
    /// A folder, or a folder or file in it.
    Folder {
        id: String,
        key: Option<String>,
        inside: Inside,
    },
}

/// What of a folder a link names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Inside {
    All,
    Folder(String),
    File(String),
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Link::File { id, .. } => write!(f, "File({id})"),
            Link::Folder { id, inside, .. } => write!(f, "Folder({id}, {inside:?})"),
        }
    }
}

/// An id as MEGA writes one: 8 letters, digits, `-` or `_`.
fn id(s: &str) -> Option<String> {
    (s.len() == 8 && s.bytes().all(letter)).then(|| s.to_owned())
}

fn letter(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

/// The key `text` starts with: `len` letters (what a page or a mail glued after it is left out).
fn key(text: &str, len: usize) -> Option<String> {
    let n = text.bytes().take_while(|b| letter(*b)).count();
    (n >= len).then(|| text[..len].to_owned())
}

const FILE_KEY: usize = 43;
const FOLDER_KEY: usize = 22;

fn decoded<const N: usize>(text: &str) -> Option<[u8; N]> {
    B64.decode(text).ok()?.try_into().ok()
}

/// `url`'s host is MEGA's site.
fn is_site(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|h| {
            let h = h.to_ascii_lowercase();
            HOSTS.contains(&h.strip_prefix("www.").unwrap_or(&h))
        })
}

/// What `url` names on MEGA; None for any other address, MEGA's own pages among them.
pub(crate) fn parse(url: &Url) -> Option<Link> {
    if !is_site(url) {
        return None;
    }
    let path: Vec<&str> = url.path().split('/').filter(|s| !s.is_empty()).collect();
    // Some pages and mails write the older form's `!` as `%21`.
    let hash = url.fragment().unwrap_or("").replace("%21", "!");
    match path.as_slice() {
        // An `embed` link is the file's player on another site's page.
        ["file" | "embed", file] => Some(Link::File {
            id: id(file)?,
            key: key(&hash, FILE_KEY),
        }),
        ["folder", folder] => {
            let mut parts = hash.split('/');
            let key = key(parts.next().unwrap_or(""), FOLDER_KEY);
            let inside = match (parts.next(), parts.next().and_then(id)) {
                (Some("file"), Some(node)) => Inside::File(node),
                (Some("folder"), Some(node)) => Inside::Folder(node),
                _ => Inside::All,
            };
            Some(Link::Folder {
                id: id(folder)?,
                key,
                inside,
            })
        }
        [] => older(&hash),
        _ => None,
    }
}

/// The older links, all in the `#` part: `!<id>!<key>` a file, `F!<id>!<key>` a folder, with
/// `!<node>` a folder and `?<node>` a file in it.
fn older(hash: &str) -> Option<Link> {
    if let Some(rest) = hash.strip_prefix("F!") {
        let (folder, rest) = rest.split_once('!').unwrap_or((rest, ""));
        let key = key(rest, FOLDER_KEY);
        let inside = key
            .as_ref()
            .and_then(|k| {
                let node = &rest[k.len()..];
                let (mark, node) = (node.get(..1)?, id(node.get(1..9)?)?);
                match mark {
                    "!" => Some(Inside::Folder(node)),
                    "?" => Some(Inside::File(node)),
                    _ => None,
                }
            })
            .unwrap_or(Inside::All);
        return Some(Link::Folder {
            id: id(folder)?,
            key,
            inside,
        });
    }
    let (file, rest) = {
        let rest = hash.strip_prefix('!')?;
        rest.split_once('!').unwrap_or((rest, ""))
    };
    Some(Link::File {
        id: id(file)?,
        key: key(rest, FILE_KEY),
    })
}

impl Link {
    /// A file, downloaded as one (a folder is a list: [`crate::hub`]).
    pub(crate) fn is_file(&self) -> bool {
        matches!(
            self,
            Link::File { .. }
                | Link::Folder {
                    inside: Inside::File(_),
                    ..
                }
        )
    }

    /// Its address in the form MEGA gives today, on `site` (the link's own scheme, host and
    /// port): one link, however it was written. `secret`: with its key.
    pub(crate) fn address(&self, site: &Url, secret: bool) -> Url {
        let (kind, id, key, inside) = match self {
            Link::File { id, key } => ("file", id, key, String::new()),
            Link::Folder { id, key, inside } => {
                let inside = match inside {
                    Inside::All => String::new(),
                    Inside::Folder(n) => format!("/folder/{n}"),
                    Inside::File(n) => format!("/file/{n}"),
                };
                ("folder", id, key, inside)
            }
        };
        let mut url = site.clone();
        url.set_query(None);
        url.set_path(&format!("/{kind}/{id}"));
        let hash = format!(
            "{}{inside}",
            key.as_deref().filter(|_| secret).unwrap_or("")
        );
        url.set_fragment((!hash.is_empty()).then_some(hash.as_str()));
        url
    }
}

/// `url`, a folder's link or one in it, without its key: that opens everything in the folder, not
/// only the file downloaded. None for any other address, a file's own link among them, whose key
/// opens that file alone.
pub(crate) fn without_folder_key(url: &Url) -> Option<Url> {
    match parse(url)? {
        link @ Link::Folder { key: Some(_), .. } => Some(link.address(url, false)),
        _ => None,
    }
}

/// The refusal of a MEGA address that isn't a file's before anything is asked: a folder, a link
/// that came without its key, one protected by a password (its page opens it).
pub(crate) fn not_a_file(url: &Url) -> Option<Refusal> {
    let site = || NAME.to_owned();
    match parse(url) {
        Some(Link::File { key: None, .. } | Link::Folder { key: None, .. }) => {
            Some(Refusal::NoKey { site: site() })
        }
        Some(link) if !link.is_file() => Some(Refusal::FolderOf { site: site() }),
        Some(_) => None,
        None => (is_site(url) && url.fragment().is_some_and(|f| f.starts_with("P!")))
            .then(|| Refusal::NeedsBrowser { site: site() }),
    }
}

/// The name shown for a link before MEGA said the file's: its id. The address has nothing else
/// that names it.
pub(crate) fn name_in_address(url: &Url) -> Option<String> {
    match parse(url)? {
        Link::File { id, .. } | Link::Folder { id, .. } => Some(format!("{NAME} {id}")),
    }
}

/// A file as the API gives it for now.
pub(crate) struct Given {
    /// Its address on a storage server, for a while.
    pub(crate) url: Url,
    pub(crate) size: u64,
    /// Its name, as its owner wrote it (not yet safe as a file's name).
    pub(crate) name: Option<String>,
    pub(crate) key: FileKey,
}

/// A download from MEGA: what gives its address again, and decrypts it (`download::Ctx::mega`).
pub(crate) struct Source {
    pub(crate) link: Link,
    /// The link as the user gave it: its scheme and port are the API's.
    pub(crate) site: Url,
    pub(crate) key: FileKey,
    /// Why the API last gave no new address: what the download says when it stops for that.
    pub(crate) refused: std::sync::Mutex<Option<Error>>,
}

impl Source {
    /// What a download says when it stops for `e`, its address refused and no new one given:
    /// why MEGA gave none, when it said.
    pub(crate) fn why(&self, e: Error) -> Error {
        match self.refused.lock().unwrap().clone() {
            Some(said) => said,
            None if matches!(e, Error::Status(_)) => not_taken(),
            None => e,
        }
    }
}

fn refused(r: Refusal) -> Error {
    Error::Refused(r)
}

fn no_key() -> Error {
    refused(Refusal::NoKey {
        site: NAME.to_owned(),
    })
}

fn not_taken() -> Error {
    refused(Refusal::NotTaken {
        site: NAME.to_owned(),
    })
}

/// The transfer limit, over in `wait` seconds when MEGA said so.
fn limit(wait: Option<u64>) -> Error {
    refused(Refusal::Limit {
        site: NAME.to_owned(),
        wait: wait
            .filter(|s| *s > 0)
            .map(|s| Duration::from_secs(s).min(LIMIT_MAX)),
    })
}

/// A storage server's refusal of a part: the transfer limit (its own status, 509, with the
/// seconds left in a header). None: the engine reads the status as any server's.
pub(crate) fn storage_refusal(status: StatusCode, headers: &HeaderMap) -> Option<Error> {
    (status.as_u16() == 509).then(|| {
        limit(
            headers
                .get("x-mega-time-left")
                .and_then(|v| v.to_str().ok()?.trim().parse().ok()),
        )
    })
}

/// The part `[from, to)` of the file at `address`, as its storage server is asked for one.
pub(crate) fn part(address: &Url, from: u64, to: u64) -> Url {
    let mut url = address.clone();
    let path = format!("{}/{from}-{}", url.path().trim_end_matches('/'), to - 1);
    url.set_path(&path);
    url
}

/// The API's address for a link on `site`: MEGA's own; a link with a port (the tests' server) has
/// it on that port, by the link's scheme.
fn api_address(site: &Url, folder: Option<&str>) -> Option<Url> {
    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let mut url = match site.port() {
        Some(port) => Url::parse(&format!("{}://{API}:{port}/cs", site.scheme())).ok()?,
        None => Url::parse(&format!("https://{API}/cs")).ok()?,
    };
    let n = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    url.query_pairs_mut().append_pair("id", &n.to_string());
    if let Some(folder) = folder {
        url.query_pairs_mut().append_pair("n", folder);
    }
    Some(url)
}

/// What the API's answer to one command is: its object, "try again", or the error it means.
enum Said {
    Object(Value),
    Again,
    Error(Error),
}

/// Reads an API answer: a list with the one command's result, or an error's number alone.
fn read(body: &[u8]) -> Said {
    let Ok(answer) = serde_json::from_slice::<Value>(body) else {
        return Said::Error(not_taken());
    };
    let first = match answer {
        Value::Array(mut list) if !list.is_empty() => list.swap_remove(0),
        other => other,
    };
    let code = first
        .as_i64()
        .or_else(|| first.get("e").and_then(Value::as_i64));
    match code {
        None if first.is_object() => Said::Object(first),
        // Try again; too many requests; too many at once (two codes); not available for now.
        Some(-3 | -4 | -6 | -18 | -19) => Said::Again,
        Some(-17 | -24) => Said::Error(limit(first.get("tl").and_then(Value::as_u64))),
        // An id that isn't one, expired, no such file, no access any more, taken down.
        Some(-2 | -8 | -9 | -11 | -16) => Said::Error(refused(Refusal::Expired {
            site: NAME.to_owned(),
        })),
        Some(-14) => Said::Error(no_key()),
        _ => Said::Error(not_taken()),
    }
}

/// One command to the API about `folder` or a file of its own, asked again (a few times, a little
/// later each time) while it says so.
async fn command(
    site: &Url,
    folder: Option<&str>,
    command: &Value,
    opts: &Options,
) -> Result<Value, Error> {
    let body = bytes::Bytes::from(json!([command]).to_string());
    let mut wait = opts.retry_delay;
    for tried in 1.. {
        let url = api_address(site, folder).ok_or_else(not_taken)?;
        let client = asking_client(opts, &url)?;
        let mut resp = build(&client, url, Some(&body), &HeaderMap::new(), false, None)
            .header(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            )
            .send()
            .await?;
        match resp.status() {
            StatusCode::OK => {}
            s @ (StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE) => {
                return Err(Error::Throttled(s, retry_after(resp.headers())));
            }
            // It asks for a proof of work first, which MDM doesn't do.
            StatusCode::PAYMENT_REQUIRED => return Err(not_taken()),
            s => return Err(Error::Status(s)),
        }
        let mut answer = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            if answer.len() + chunk.len() > ANSWER_MAX {
                return Err(not_taken());
            }
            answer.extend_from_slice(&chunk);
        }
        match read(&answer) {
            Said::Object(o) => return Ok(o),
            Said::Error(e) => return Err(e),
            Said::Again if tried == TRIES => break,
            Said::Again => {
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(Duration::from_secs(10));
            }
        }
    }
    Err(Error::Throttled(StatusCode::SERVICE_UNAVAILABLE, None))
}

/// Asks the API for the file `link` names: its size, its name, an address to download it from.
/// Dropping the future stops it.
pub(crate) async fn ask(link: &Link, site: &Url, opts: &Options) -> Result<Given, Error> {
    let (folder, id, key) = match link {
        Link::File { id, key } => {
            let raw = key.as_deref().and_then(decoded::<32>).ok_or_else(no_key)?;
            (None, id, FileKey::new(&raw))
        }
        Link::Folder {
            id: folder,
            inside: Inside::File(node),
            ..
        } => {
            let list = list(link, site, opts).await?;
            let item = list.items.iter().find(|i| i.id == *node);
            let Some(Kind::File { key, .. }) = item.map(|i| &i.kind) else {
                return Err(refused(Refusal::Expired {
                    site: NAME.to_owned(),
                }));
            };
            (Some(folder.as_str()), node, *key)
        }
        Link::Folder { .. } => {
            return Err(refused(Refusal::FolderOf {
                site: NAME.to_owned(),
            }));
        }
    };
    let which = if folder.is_some() { "n" } else { "p" };
    let ask = json!({"a": "g", "g": 1, "ssl": 2, which: id});
    let answer = command(site, folder, &ask, opts).await?;
    given(&answer, key)
}

/// The API's answer about a file, read with its `key`.
fn given(answer: &Value, key: FileKey) -> Result<Given, Error> {
    let size = answer
        .get("s")
        .and_then(Value::as_u64)
        .ok_or_else(not_taken)?;
    let name = match answer.get("at").and_then(Value::as_str) {
        // A name that doesn't open: the key isn't this file's.
        Some(at) => attributes(at, key.aes()).ok_or_else(no_key)?,
        None => None,
    };
    let url = answer
        .get("g")
        .and_then(Value::as_str)
        .and_then(|g| Url::parse(g).ok())
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
        .ok_or_else(not_taken)?;
    Ok(Given {
        url,
        size,
        name,
        key,
    })
}

/// An item's encrypted attributes, opened with its key: Some(its name, when they have one); None
/// when the key isn't theirs.
fn attributes(at: &str, key: &[u8; 16]) -> Option<Option<String>> {
    let open = open_attributes(key, &B64.decode(at).ok()?)?;
    let end = open.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
    let json = open[..end].strip_prefix(b"MEGA")?;
    let said: Value = serde_json::from_slice(json).ok()?;
    Some(said.get("n").and_then(Value::as_str).map(str::to_owned))
}

/// One item of a folder.
pub(crate) struct Item {
    pub(crate) id: String,
    /// Its name as its owner wrote it; None: it has none.
    pub(crate) name: Option<String>,
    /// The folders it is in from the shared one, which isn't among them: each one's id and name
    /// (its id again when it has none).
    pub(crate) folders: Vec<(String, String)>,
    pub(crate) kind: Kind,
}

pub(crate) enum Kind {
    Folder,
    File { key: FileKey, size: u64 },
}

/// A shared folder's list.
pub(crate) struct List {
    /// The shared folder's own name.
    pub(crate) name: Option<String>,
    /// Every folder and file in it, the shared folder itself not among them.
    pub(crate) items: Vec<Item>,
    /// Items left out: a key that isn't this folder's, or folders in circles.
    pub(crate) unread: usize,
}

/// The lists of the folders last asked about, by the API asked and the folder's id and key: a
/// folder's files, downloaded one after another, each need their own key from it.
type Lists = Vec<(String, Instant, Arc<List>)>;
static LISTS: tokio::sync::Mutex<Lists> = tokio::sync::Mutex::const_new(Vec::new());
/// How many are kept.
const LISTS_KEPT: usize = 4;

/// The list of the folder `link` is or is in: one asked for a moment ago, else the API's. One
/// question at a time: the others of the same folder then have its answer.
pub(crate) async fn list(link: &Link, site: &Url, opts: &Options) -> Result<Arc<List>, Error> {
    let Link::Folder { id, key, .. } = link else {
        return Err(not_taken());
    };
    let key = key.as_deref().ok_or_else(no_key)?;
    let raw = decoded::<16>(key).ok_or_else(no_key)?;
    let which = format!("{}/{id}/{key}", site.port().unwrap_or(0));
    let mut lists = LISTS.lock().await;
    lists.retain(|(_, at, _)| at.elapsed() < LIST_FOR);
    if let Some((_, _, list)) = lists.iter().find(|(w, ..)| *w == which) {
        return Ok(list.clone());
    }
    let ask = json!({"a": "f", "c": 1, "r": 1, "ca": 1});
    let answer = command(site, Some(id), &ask, opts).await?;
    let list = Arc::new(read_list(&answer, &raw)?);
    if lists.len() >= LISTS_KEPT {
        lists.remove(0);
    }
    lists.push((which, Instant::now(), list.clone()));
    Ok(list)
}

/// A folder link asked about again (Refresh, a new look): its last list isn't used.
pub(crate) async fn forget(link: &Link) {
    if let Link::Folder { id, .. } = link {
        let id = format!("/{id}/");
        LISTS.lock().await.retain(|(w, ..)| !w.contains(&id));
    }
}

/// The key of an item, from its `k` (`<whose>:<key>`, several with `/` between) and the folder's
/// key: the first that opens with it to `N` bytes and opens the item's attributes.
fn item_key<const N: usize>(
    k: &str,
    folder: &[u8; 16],
    opens: impl Fn(&[u8; N]) -> bool,
) -> Option<[u8; N]> {
    k.split('/').find_map(|one| {
        let text = one.rsplit(':').next()?;
        let raw = unwrap_key(folder, &B64.decode(text).ok()?)?;
        raw.try_into().ok().filter(|key| opens(key))
    })
}

/// The API's list of a folder, opened with the folder's `key`.
fn read_list(answer: &Value, key: &[u8; 16]) -> Result<List, Error> {
    struct Read {
        id: String,
        parent: String,
        name: Option<String>,
        kind: Kind,
    }
    let sent = answer
        .get("f")
        .and_then(Value::as_array)
        .ok_or_else(not_taken)?;
    let mut unread = 0;
    let mut nodes: Vec<Read> = Vec::with_capacity(sent.len());
    for n in sent {
        let text = |k: &str| n.get(k).and_then(Value::as_str).unwrap_or("");
        let (at, k) = (text("a"), text("k"));
        let mut name = None;
        let kind = match n.get("t").and_then(Value::as_u64) {
            Some(0) => {
                let raw = item_key::<32>(k, key, |raw| {
                    attributes(at, FileKey::new(raw).aes()).is_some()
                });
                raw.map(|raw| {
                    let key = FileKey::new(&raw);
                    name = attributes(at, key.aes()).flatten();
                    Kind::File {
                        key,
                        size: n.get("s").and_then(Value::as_u64).unwrap_or(0),
                    }
                })
            }
            Some(1) => {
                let raw = item_key::<16>(k, key, |raw| attributes(at, raw).is_some());
                raw.map(|raw| {
                    name = attributes(at, &raw).flatten();
                    Kind::Folder
                })
            }
            // Not an item (an account's own places, which a shared folder has none of).
            _ => continue,
        };
        match (id(text("h")), kind) {
            (Some(id), Some(kind)) => nodes.push(Read {
                id,
                parent: text("p").to_owned(),
                name,
                kind,
            }),
            _ => unread += 1,
        }
    }
    // Nothing opened: the key isn't this folder's.
    if nodes.is_empty() && unread > 0 {
        return Err(no_key());
    }
    let at: std::collections::HashMap<&str, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    // The shared folder: the one whose own folder isn't in the list.
    let root = nodes
        .iter()
        .position(|n| matches!(n.kind, Kind::Folder) && !at.contains_key(n.parent.as_str()));
    let mut placed = Vec::with_capacity(nodes.len());
    for (i, n) in nodes.iter().enumerate() {
        if Some(i) == root {
            placed.push(None);
            continue;
        }
        let mut folders = Vec::new();
        let mut up = at.get(n.parent.as_str()).copied();
        while let Some(p) = up.filter(|p| Some(*p) != root && folders.len() <= DEPTH) {
            let id = nodes[p].id.clone();
            let name = nodes[p].name.clone().unwrap_or_else(|| id.clone());
            folders.push((id, name));
            up = at.get(nodes[p].parent.as_str()).copied();
        }
        let whole = up.is_some() && up == root && folders.len() <= DEPTH;
        unread += usize::from(!whole);
        folders.reverse();
        placed.push(whole.then_some(folders));
    }
    let name = root.and_then(|r| nodes[r].name.clone());
    let items = nodes
        .into_iter()
        .zip(placed)
        .filter_map(|(n, folders)| {
            Some(Item {
                id: n.id,
                name: n.name,
                folders: folders?,
                kind: n.kind,
            })
        })
        .collect();
    Ok(List {
        name,
        items,
        unread,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The key 01 02 … 20; [`NAMED`] and [`WRAPPED`] were made with it by another implementation
    /// (OpenSSL, through Python's cryptography).
    const KEY: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA";
    /// `MEGA{"n": "größe.bin"}`, encrypted.
    const NAMED: &str = "ScOEq5lmGiYIYWebsFqL3q73jgJ4SnSXs276qQVhemo";
    /// A folder's key, and the file's key wrapped with it.
    const FOLDER: &str = "ZGVmZ2hpamtsbW5vcHFycw";
    const WRAPPED: &str = "GEYBqiVsqu3y6wlx_9s5MU04_GtO1GVQgTn-5FkDv8c";

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn file(key: Option<&str>) -> Link {
        Link::File {
            id: "AbCd_-12".into(),
            key: key.map(str::to_owned),
        }
    }

    fn folder(key: Option<&str>, inside: Inside) -> Link {
        Link::Folder {
            id: "FoLd_-12".into(),
            key: key.map(str::to_owned),
            inside,
        }
    }

    #[test]
    fn every_form_of_link_is_read() {
        for (link, want) in [
            (
                format!("https://mega.nz/file/AbCd_-12#{KEY}"),
                file(Some(KEY)),
            ),
            (
                format!("https://www.mega.nz/file/AbCd_-12#{KEY}"),
                file(Some(KEY)),
            ),
            (
                format!("https://mega.app/file/AbCd_-12#{KEY}"),
                file(Some(KEY)),
            ),
            (
                format!("https://mega.nz/embed/AbCd_-12#{KEY}!1a"),
                file(Some(KEY)),
            ),
            (format!("https://mega.nz/#!AbCd_-12!{KEY}"), file(Some(KEY))),
            (
                format!("https://mega.co.nz/#!AbCd_-12!{KEY}"),
                file(Some(KEY)),
            ),
            (
                format!("https://mega.nz/#%21AbCd_-12%21{KEY}"),
                file(Some(KEY)),
            ),
            // Without its key, or with only some of it.
            ("https://mega.nz/file/AbCd_-12".into(), file(None)),
            (
                format!("https://mega.nz/file/AbCd_-12#{}", &KEY[..42]),
                file(None),
            ),
            ("https://mega.nz/#!AbCd_-12".into(), file(None)),
            (
                format!("https://mega.nz/folder/FoLd_-12#{FOLDER}"),
                folder(Some(FOLDER), Inside::All),
            ),
            (
                format!("https://mega.nz/folder/FoLd_-12#{FOLDER}/file/NoDe_-12"),
                folder(Some(FOLDER), Inside::File("NoDe_-12".into())),
            ),
            (
                format!("https://mega.nz/folder/FoLd_-12#{FOLDER}/folder/NoDe_-12"),
                folder(Some(FOLDER), Inside::Folder("NoDe_-12".into())),
            ),
            (
                format!("https://mega.nz/#F!FoLd_-12!{FOLDER}"),
                folder(Some(FOLDER), Inside::All),
            ),
            (
                format!("https://mega.nz/#F!FoLd_-12!{FOLDER}!NoDe_-12"),
                folder(Some(FOLDER), Inside::Folder("NoDe_-12".into())),
            ),
            (
                format!("https://mega.nz/#F!FoLd_-12!{FOLDER}?NoDe_-12"),
                folder(Some(FOLDER), Inside::File("NoDe_-12".into())),
            ),
            (
                "https://mega.nz/folder/FoLd_-12".into(),
                folder(None, Inside::All),
            ),
        ] {
            assert!(parse(&url(&link)) == Some(want), "{link}");
        }
        for other in [
            "https://mega.nz/",
            "https://mega.nz/pricing",
            "https://mega.nz/file/short#x",
            "https://mega.nz/#P!AgAAAAAAAAAAAA",
            "https://mega.nz.example.org/file/AbCd_-12",
            "https://notmega.nz/file/AbCd_-12",
            "ftp://mega.nz/file/AbCd_-12",
        ] {
            assert!(parse(&url(other)).is_none(), "{other}");
        }
    }

    /// Written again in today's form, a link is the same link, and one address however it was
    /// written; without its key it has none.
    #[test]
    fn a_link_has_one_address() {
        let site = url("https://mega.nz/");
        for link in [
            file(Some(KEY)),
            file(None),
            folder(Some(FOLDER), Inside::All),
            folder(Some(FOLDER), Inside::File("NoDe_-12".into())),
            folder(Some(FOLDER), Inside::Folder("NoDe_-12".into())),
        ] {
            let address = link.address(&site, true);
            assert!(parse(&address) == Some(link.clone()), "{address}");
            let bare = link.address(&site, false);
            assert!(!bare.as_str().contains(KEY) && !bare.as_str().contains(FOLDER));
        }
        let mut older = url(&format!("https://mega.nz/#!AbCd_-12!{KEY}"));
        super::super::drop_fragment(&mut older);
        assert_eq!(
            older.as_str(),
            format!("https://mega.nz/file/AbCd_-12#{KEY}")
        );
        let mut other = url("https://example.org/a.zip#part");
        super::super::drop_fragment(&mut other);
        assert_eq!(other.as_str(), "https://example.org/a.zip");
    }

    #[test]
    fn what_isnt_a_file_is_refused_before_asking() {
        let says = |u: &str| not_a_file(&url(u));
        let site = || NAME.to_owned();
        assert_eq!(says(&format!("https://mega.nz/file/AbCd_-12#{KEY}")), None);
        assert_eq!(
            says("https://mega.nz/file/AbCd_-12"),
            Some(Refusal::NoKey { site: site() })
        );
        assert_eq!(
            says(&format!("https://mega.nz/folder/FoLd_-12#{FOLDER}")),
            Some(Refusal::FolderOf { site: site() })
        );
        assert_eq!(
            says("https://mega.nz/#P!AgAAAAAAAAAAAA"),
            Some(Refusal::NeedsBrowser { site: site() })
        );
        assert_eq!(says("https://mega.nz/pricing"), None);
    }

    fn error(body: &str) -> String {
        match read(body.as_bytes()) {
            Said::Object(_) => "object".into(),
            Said::Again => "again".into(),
            Said::Error(e) => format!("{e:?}"),
        }
    }

    #[test]
    fn the_apis_errors_are_told_apart() {
        for busy in ["-3", "[-3]", "[-4]", r#"[{"e":-18}]"#] {
            assert_eq!(error(busy), "again", "{busy}");
        }
        for gone in ["[-9]", "-9", "[-16]", r#"[{"e":-11}]"#] {
            assert!(error(gone).contains("Expired"), "{gone}");
        }
        assert!(error("[-14]").contains("NoKey"));
        assert!(error(r#"[{"e":-17,"tl":90}]"#).contains("wait: Some(90s)"));
        assert!(error("[-17]").contains("wait: None"));
        for odd in ["", "[]", "<html>", "[-99]", "null", "[\"x\"]"] {
            assert!(error(odd).contains("NotTaken"), "{odd}");
        }
        assert_eq!(error(r#"[{"s":1}]"#), "object");
    }

    #[test]
    fn a_files_answer_is_opened_with_its_key() {
        let key = FileKey::new(&decoded(KEY).unwrap());
        let answer = json!({"s": 7, "at": NAMED, "g": "https://gfs1.example.org/dl/x"});
        let got = given(&answer, key).ok().unwrap();
        assert_eq!((got.size, got.name.as_deref()), (7, Some("größe.bin")));
        let other = FileKey::new(&[9; 32]);
        assert!(matches!(
            given(&answer, other).err(),
            Some(Error::Refused(Refusal::NoKey { .. }))
        ));
        for bad in [
            json!({"at": NAMED, "g": "https://gfs1.example.org/dl/x"}),
            json!({"s": 7, "at": NAMED}),
            json!({"s": 7, "at": NAMED, "g": "file:///etc/passwd"}),
        ] {
            assert!(given(&bad, key).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_folders_items_are_opened_with_its_key() {
        let raw = decoded(FOLDER).unwrap();
        let item =
            |id: &str, k: String| json!({"h": id, "p": "none", "t": 0, "a": NAMED, "k": k, "s": 7});
        // No folder of its own in the list: its one file has no place in it.
        let list = read_list(
            &json!({"f": [item("AbCd_-12", format!("x:{WRAPPED}"))]}),
            &raw,
        );
        assert_eq!(list.ok().map(|l| (l.items.len(), l.unread)), Some((0, 1)));
        // Another folder's key opens nothing.
        let other = read_list(
            &json!({"f": [item("AbCd_-12", format!("x:{WRAPPED}"))]}),
            &[1; 16],
        );
        assert!(matches!(
            other.err(),
            Some(Error::Refused(Refusal::NoKey { .. }))
        ));
        // Shared under several keys: the one that opens it is found.
        let key = item_key::<32>(&format!("a:{FOLDER}/b:{WRAPPED}"), &raw, |_| true);
        assert_eq!(key, decoded(KEY));
    }

    #[test]
    fn a_part_is_asked_at_the_addresss_end() {
        let address = url("https://gfs1.example.org/dl/abc");
        assert_eq!(
            part(&address, 5, 21).as_str(),
            "https://gfs1.example.org/dl/abc/5-20"
        );
    }

    #[test]
    fn a_link_prints_without_its_key() {
        let link = folder(Some(FOLDER), Inside::All);
        assert!(!format!("{:?} {:?}", file(Some(KEY)), link).contains(FOLDER));
        assert!(!format!("{:?}", file(Some(KEY))).contains(KEY));
    }
}
