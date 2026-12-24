//! The videos of a page, found by the phone's browser from what the page itself loads (#2743,
//! #2737), for the sites yt-dlp has no reader for: HLS and DASH streams, and plain video files,
//! each with its qualities, sizes and length.
//!
//! The browser's side (`PageVideos.kt`, the full edition's) notes the addresses of the playlists
//! and video files a page asks for and the players it has, and asks nothing of any site. Only
//! once the person taps Video found does [`find`] read those playlists again, and the length of
//! those files:
//!
//! - with the Referer and Origin the page itself sent, and only to a host the page used: a
//!   playlist's own list on another host, or a redirect to one, gets neither;
//! - with the page's cookies only on the page's own site, for the address the browser gave them
//!   for, and only when that site asked (the request's own Referer says so): the browser sends no
//!   cookies with what a frame of another site asks for, so neither does this;
//! - never at an address on this phone or its network, unless the page is there itself: such an
//!   address isn't offered either.
//!
//! A video protected by DRM is listed with that said, and nothing to tap: MDM never works around
//! it. Clips of a moment, an advertisement's short film beside a long video and a site's silent
//! loops are left out ([`tidy`]).
//!
//! The chosen quality opens Download video on the stream ([`take`]), as a stream's address typed
//! in Add a link does; a file goes to the engine at once.
//!
//! Android only: it reads what WebView tells the app about its own pages. On a computer the
//! browser extension does this. Not in the Google Play edition (`cfg(page_video)`, build.rs):
//! neither its code nor its texts are in that app, which `tools/android/update_lab.py
//! no-page-video` checks in the APKs.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::i18n::{fmt, ltr, t, tc};

/// Everything one tap may take: what isn't read by then is offered without its qualities.
const BUDGET: Duration = Duration::from_secs(12);
/// One address, its redirects included.
const EACH: Duration = Duration::from_secs(5);
/// The most of a playlist read, and how many playlists and files are asked about.
const MAX_TEXT: usize = 2 * 1024 * 1024;
const MAX_READ: usize = 12;
const MAX_REDIRECTS: usize = 5;
/// The most addresses taken from one playlist, for its qualities and for its other tracks each,
/// and the longest address of a playlist read: a list can name a hundred thousand, each made
/// whole with its own.
const MAX_LISTED: usize = 200;
const MAX_ADDRESS: usize = 8 * 1024;
/// The most qualities and videos listed.
const MAX_QUALITIES: usize = 24;
const MAX_VIDEOS: usize = 40;
/// A clip shorter than this (seconds), or a file smaller (bytes), is no video to keep.
const TINY_SECONDS: f64 = 3.0;
const TINY_FILE: u64 = 100 * 1024;
/// A file only a script fetched, with no player for it, is one from this size (the browser
/// extension's rule too).
const TINY_FETCHED: u64 = 1024 * 1024;
/// An advertisement's length at most, and how many times longer the video beside it is.
const AD_SECONDS: f64 = 75.0;
const AD_TIMES: f64 = 4.0;

/// What the browser noted on a page.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Page {
    page: String,
    title: String,
    user_agent: String,
    private: bool,
    /// The hosts the page's requests went to.
    hosts: Vec<String>,
    asks: Vec<Ask>,
    players: Vec<Player>,
}

/// An address the page asked for.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Ask {
    url: String,
    kind: Kind,
    /// As the request had them.
    referer: Option<String>,
    origin: Option<String>,
    /// The browser's cookies for this address.
    cookies: Option<String>,
    /// Asked by a script, not by a `<video>` itself.
    fetched: bool,
    /// Known only from what the page's own script says, never seen as a request; its `referer`
    /// is then the frame that said it (WebView names it).
    claimed: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    /// A playlist by its address (`.m3u8`, `.mpd`).
    Stream,
    #[default]
    File,
    /// An address that may be a playlist's, with no type in it.
    Maybe,
}

/// A `<video>` of the page.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Player {
    sources: Vec<Source>,
    /// Fed by a script (a `blob:` address), as a stream's is.
    streamed: bool,
    height: u32,
    /// Seconds; 0 when not known.
    length: f64,
    /// It asked for a DRM key.
    keys: bool,
    /// Silent and looping: a site's decoration.
    quiet: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Source {
    url: String,
    /// The page's own word for its quality ("720p"), or empty.
    label: String,
}

/// What the browser's sheet shows.
#[derive(Debug, Default, Serialize)]
pub struct Found {
    videos: Vec<Offer>,
}

#[derive(Debug, Serialize)]
struct Offer {
    title: String,
    detail: Option<String>,
    protected: bool,
    rows: Vec<Row>,
}

/// A quality to tap.
#[derive(Debug, Serialize)]
struct Row {
    title: String,
    detail: Option<String>,
    take: Take,
}

/// What a tapped row hands back to [`take`], as it was given.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
struct Take {
    url: String,
    /// A stream (Download video) or a file (the engine).
    stream: bool,
    height: Option<u32>,
    name: Option<String>,
    size: Option<u64>,
    referer: Option<String>,
    origin: Option<String>,
    cookies: Option<String>,
    title: String,
    page: String,
    user_agent: String,
    private: bool,
    /// The captions of the page's player, as the browser noted them; put in by the sheet when a
    /// row is tapped (`PageVideos.kt`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    captions: Vec<serde_json::Value>,
}

/// The sheet's own words, for the Kotlin side (`PageVideos.kt`), in the interface's language.
pub fn texts_json() -> String {
    serde_json::json!({
        // i18n: the phone's browser: Video found's sheet, while MDM reads which qualities the page's videos have
        "looking": tc("page video", "Looking at this page's videos…"),
    })
    .to_string()
}

/// Whether yt-dlp has a reader for this page: it then finds the video, with every quality and
/// name the site gives.
pub fn known(page: &str) -> bool {
    web(page).is_some_and(|u| mdm_tools::pages::is_video_page(&u))
}

/// The videos of the page `json` describes ([`Page`]), as JSON ([`Found`]). It asks the page's
/// servers, for [`BUDGET`] at most: called off the browser's main thread, after a tap.
pub fn find(json: &str) -> Result<String, String> {
    let page: Page = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let found = rt.block_on(look(&page, crate::settings::own_net()));
    let protected = found.videos.iter().filter(|v| v.protected).count();
    // Counts only: no address of a page is logged.
    tracing::info!(
        "page videos: {} found, {protected} of them protected, from {} addresses",
        found.videos.len(),
        page.asks.len()
    );
    serde_json::to_string(&found).map_err(|e| e.to_string())
}

/// A row tapped (its [`Take`] as JSON): a stream to Download video, at the quality chosen, MDM in
/// front; a file to the engine at once.
pub fn take(json: &str) -> Result<(), String> {
    let take: Take = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if web(&take.url).is_none() || web(&take.page).is_none() {
        return Err("not a web address".into());
    }
    tracing::info!(
        "page videos: {} chosen, height {:?}",
        if take.stream { "a stream" } else { "a file" },
        take.height
    );
    if take.stream {
        crate::phonebrowser::FROM_BROWSER.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    crate::android::hand_command(take.command());
    Ok(())
}

impl Take {
    fn command(self) -> mdm_ipc::Command {
        let blank = |s: String| (!s.trim().is_empty()).then_some(s);
        let mut cmd = mdm_ipc::Command {
            page_url: Some(self.page),
            referer: self.referer,
            cookies: self.cookies,
            user_agent: blank(self.user_agent),
            private: self.private,
            ..Default::default()
        };
        if self.stream {
            cmd.video_page = Some(self.url);
            cmd.video_title = blank(self.title);
            cmd.video_height = self.height;
            cmd.origin = self.origin;
            // `self.captions` go here as `external_subs`, by the rules `phonebrowser` has for them.
        } else {
            cmd.url = Some(self.url);
            cmd.name = self.name;
            cmd.size = self.size;
            cmd.silent = true;
        }
        cmd
    }
}

/// `address` when it is the web's.
fn web(address: &str) -> Option<Url> {
    Url::parse(address)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

/// A video as it is put together, before its words.
#[derive(Debug, Default)]
struct Video {
    /// A file's name; a stream has the page's title.
    name: Option<String>,
    qualities: Vec<Quality>,
    length: Option<f64>,
    live: bool,
    protected: bool,
    quiet: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Quality {
    height: Option<u32>,
    /// The page's own word, where the height isn't known.
    label: String,
    /// Bits a second.
    rate: Option<u64>,
    size: Option<u64>,
    take: Take,
}

async fn look(page: &Page, opts: mdm_engine::Options) -> Found {
    let Some(at) = web(&page.page) else {
        return Found::default();
    };
    let reader = Reader::new(page, at, opts);
    let mut videos = streams(&reader).await;
    let streamed = !videos.is_empty() || page.players.iter().any(|p| p.streamed);
    videos.extend(files(&reader, streamed).await);
    // A player that asked for a DRM key, and no playlist to say what it plays.
    if videos.is_empty() && page.players.iter().any(|p| p.keys) {
        videos.push(Video {
            protected: true,
            ..Default::default()
        });
    }
    offers(page, tidy(videos))
}

/// The page's streams: each playlist it asked for read once, a quality's own playlist folded into
/// the one that lists it.
async fn streams(reader: &Reader<'_>) -> Vec<Video> {
    let page = reader.page;
    let players: Vec<&Player> = page.players.iter().filter(|p| p.streamed).collect();
    let mut children: HashSet<String> = HashSet::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut read: Vec<(Url, Video)> = Vec::new();
    let mut left = MAX_READ;
    for ask in &page.asks {
        // An address with no type is asked about only while a player plays from a script.
        if ask.kind == Kind::File || (ask.kind == Kind::Maybe && players.is_empty()) {
            continue;
        }
        let Some(url) = web(&ask.url) else { continue };
        if !reader.allowed(&url) {
            continue;
        }
        if children.contains(url.as_str()) || !seen.insert(url.to_string()) || left == 0 {
            continue;
        }
        left -= 1;
        let take = reader.taken(ask, &url, true);
        let text = match reader.get(ask, &url, Want::Text).await {
            Some(got) => got.text.map(|text| (got.at, text)),
            None => None,
        };
        let playlist = text.as_ref().and_then(|(at, text)| read_playlist(text, at));
        let mut video = match playlist {
            Some(Playlist::Video(video, listed)) => {
                children.extend(listed.iter().map(Url::to_string));
                let mut video = *video;
                if video.length.is_none() && !video.live && !video.protected && !listed.is_empty() {
                    reader.length_of(&mut video, ask, &listed).await;
                }
                video
            }
            // Only sound, or a list with nothing in it.
            Some(Playlist::Nothing) => continue,
            // The page's player reads it and MDM couldn't: Download video tries it.
            None if ask.kind == Kind::Stream => Video {
                qualities: vec![Quality::default()],
                ..Default::default()
            },
            None => continue,
        };
        for q in &mut video.qualities {
            q.take = Take {
                height: q.height,
                ..take.clone()
            };
        }
        read.push((url, video));
    }
    // A quality's playlist asked for before the one that lists it.
    read.retain(|(url, _)| !children.contains(url.as_str()));
    // The same playlist under another address (a new token in its query).
    let mut kept: Vec<(Url, Video)> = Vec::new();
    for (url, video) in read {
        let same = kept.iter().any(|(u, v)| {
            u.path() == url.path()
                && u.host_str() == url.host_str()
                && heights(v) == heights(&video)
                && seconds(v.length) == seconds(video.length)
                && (video.length.is_some() || u.query().is_none())
        });
        if !same {
            kept.push((url, video));
        }
    }
    let mut videos: Vec<Video> = kept.into_iter().map(|(_, v)| v).collect();
    let alone = videos.len() == 1 && players.len() == 1;
    for video in &mut videos {
        let player = players
            .iter()
            .find(|p| alone || same_length(video.length, p.length));
        if let Some(p) = player {
            if video.length.is_none() && !video.live && p.length > 0.0 && p.length.is_finite() {
                video.length = Some(p.length);
            }
            if let [only] = video.qualities.as_mut_slice()
                && only.height.is_none()
                && p.height > 0
            {
                // Read off the picture: shown, not asked of the stream.
                only.height = Some(p.height);
            }
            video.quiet = p.quiet;
            video.protected |= p.keys;
        } else if players.iter().any(|p| p.keys) && players.iter().all(|p| p.keys) {
            video.protected = true;
        }
    }
    videos
}

fn heights(v: &Video) -> Vec<Option<u32>> {
    v.qualities.iter().map(|q| q.height).collect()
}

fn seconds(length: Option<f64>) -> Option<i64> {
    length.map(|l| l.round() as i64)
}

fn same_length(length: Option<f64>, player: f64) -> bool {
    length.is_some_and(|l| player > 0.0 && (l - player).abs() <= (l * 0.02).max(2.0))
}

/// The page's plain video files: each player's own, its sources as its qualities, then the ones a
/// player isn't seen for. `streamed`: the page plays a stream, so a file a script fetched is a
/// piece of it.
async fn files(reader: &Reader<'_>, streamed: bool) -> Vec<Video> {
    let page = reader.page;
    let mut seen: HashSet<String> = HashSet::new();
    let mut left = MAX_READ;
    let mut videos = Vec::new();
    // An address and its label (a quality's name).
    type Source = (Ask, String);
    let mut groups: Vec<(Option<&Player>, Vec<Source>)> = Vec::new();
    for player in &page.players {
        let own: Vec<Source> = player
            .sources
            .iter()
            .filter(|s| seen.insert(s.url.clone()))
            .filter_map(|s| {
                let ask = page.asks.iter().find(|a| a.url == s.url)?;
                (ask.kind == Kind::File).then(|| (ask.clone(), s.label.clone()))
            })
            .collect();
        groups.push((Some(player), own));
    }
    for ask in &page.asks {
        if ask.kind == Kind::File && !(ask.fetched && streamed) && seen.insert(ask.url.clone()) {
            groups.push((None, vec![(ask.clone(), String::new())]));
        }
    }
    for (player, own) in groups {
        let mut video = Video {
            length: player
                .map(|p| p.length)
                .filter(|l| *l > 0.0 && l.is_finite()),
            protected: player.is_some_and(|p| p.keys),
            quiet: player.is_some_and(|p| p.quiet),
            ..Default::default()
        };
        let single = own.len() == 1;
        for (ask, label) in own {
            let Some(url) = web(&ask.url).filter(|u| reader.allowed(u)) else {
                continue;
            };
            let mut take = reader.taken(&ask, &url, false);
            let got = if left > 0 && !video.protected {
                left -= 1;
                reader.get(&ask, &url, Want::Size).await
            } else {
                None
            };
            let (mut size, mut kind, mut disposition) = (None, None, None);
            if let Some(got) = got {
                if got.refused || got.kind.as_deref().is_some_and(not_a_video) {
                    continue;
                }
                (size, kind, disposition) = (got.size, got.kind, got.disposition);
            }
            let least = if ask.fetched { TINY_FETCHED } else { TINY_FILE };
            if size.is_some_and(|s| s < least) {
                continue;
            }
            let name = mdm_engine::naming::answer_name(
                &url,
                &mdm_engine::naming::Answer {
                    disposition: disposition.as_deref(),
                    content_type: kind.as_deref(),
                    sniffed: None,
                    title: Some(&page.title)
                        .filter(|t| !t.trim().is_empty())
                        .map(String::as_str),
                },
            );
            let name = crate::phonebrowser::plain_name(&name);
            take.size = size;
            take.name = (!name.is_empty()).then(|| name.clone());
            if video.name.is_none() {
                video.name = Some(name).filter(|n| !n.is_empty());
            }
            let height = height_in(&label)
                .or_else(|| player.filter(|p| single && p.height > 0).map(|p| p.height));
            video.qualities.push(Quality {
                height,
                label,
                rate: None,
                size,
                take,
            });
        }
        if !video.qualities.is_empty() {
            videos.push(video);
        }
    }
    videos
}

/// Whether a server's type says the address holds no video (a sign-in page, an error's text).
fn not_a_video(kind: &str) -> bool {
    let kind = kind
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    kind.starts_with("text/")
        || kind.starts_with("image/")
        || kind.starts_with("audio/")
        || matches!(kind.as_str(), "application/json" | "application/xhtml+xml")
}

/// The height a page's word for a quality says: "720p", "1080", "HD 720".
fn height_in(label: &str) -> Option<u32> {
    label
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|n| n.parse::<u32>().ok())
        .find(|n| (100..=8640).contains(n))
}

/// The videos worth offering: no clip of a moment, no advertisement beside the page's video (a
/// short film next to one several times longer), no silent loop beside a real one. Longest first,
/// the protected ones after what can be downloaded.
fn tidy(mut videos: Vec<Video>) -> Vec<Video> {
    videos.retain(|v| v.live || v.length.is_none_or(|l| l >= TINY_SECONDS));
    let longest = videos.iter().filter_map(|v| v.length).fold(0.0, f64::max);
    videos.retain(|v| {
        v.live
            || v.length
                .is_none_or(|l| l > AD_SECONDS || longest < l * AD_TIMES)
    });
    if videos.iter().any(|v| !v.quiet) {
        videos.retain(|v| !v.quiet);
    }
    let rank = |v: &Video| (v.protected, std::cmp::Reverse(seconds(v.length)));
    videos.sort_by_key(rank);
    videos.truncate(MAX_VIDEOS);
    videos
}

/// The sheet's words for `videos`.
fn offers(page: &Page, videos: Vec<Video>) -> Found {
    let title = page.title.trim();
    let title = if title.is_empty() {
        web(&page.page)
            .and_then(|u| u.host_str().map(ltr))
            .unwrap_or_default()
    } else {
        title.to_owned()
    };
    let mut streams = 0;
    let videos = videos
        .into_iter()
        .map(|v| {
            let shown = match &v.name {
                Some(name) => name.clone(),
                None => {
                    streams += 1;
                    if streams > 1 {
                        format!("{title} ({streams})")
                    } else {
                        title.clone()
                    }
                }
            };
            if v.protected {
                return Offer {
                    title: shown,
                    // i18n: the phone's browser: Video found's sheet, under a video that can't be downloaded; DRM is the copy protection film services use
                    detail: Some(tc("page video", "Protected by DRM: only its own site or app can play it. MDM can't download it.").to_owned()),
                    protected: true,
                    rows: Vec::new(),
                };
            }
            let length = v.length.map(|l| l.round().clamp(0.0, 359_999.0) as u32);
            Offer {
                detail: if v.live {
                    // i18n: the phone's browser: Video found's sheet, under a video that is being broadcast now, where another says its length
                    Some(tc("page video", "Live").to_owned())
                } else {
                    length.map(|l| ltr(&mdm_tools::part::clock(l, false)))
                },
                protected: false,
                rows: rows(&shown, v),
                title: shown,
            }
        })
        .collect();
    Found { videos }
}

fn rows(shown: &str, v: Video) -> Vec<Row> {
    let length = v.length;
    v.qualities
        .into_iter()
        .map(|q| {
            let about = q
                .rate
                .zip(length)
                .map(|(rate, l)| (rate as f64 / 8.0 * l) as u64)
                .filter(|s| *s > 0);
            Row {
                title: match q.height {
                    Some(h) => ltr(&format!("{h}p")),
                    None if !q.label.trim().is_empty() => q.label.trim().to_owned(),
                    // i18n: the phone's browser: Video found's sheet: a video to tap, whose quality isn't known
                    None => tc("page video", "Download this video").to_owned(),
                },
                detail: q.size.map(|s| ltr(&crate::model::size(s))).or_else(|| {
                    about.map(|s| fmt(t("about {size}"), &[("size", &ltr(&crate::model::size(s)))]))
                }),
                take: Take {
                    title: if q.take.stream {
                        shown.to_owned()
                    } else {
                        q.take.title
                    },
                    ..q.take
                },
            }
        })
        .collect()
}

/// What to ask of an address.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    /// Its text, when it is a playlist's.
    Text,
    /// Its size and type: its first byte.
    Size,
}

/// An answer.
struct Got {
    at: Url,
    /// The server says there is nothing here for the page.
    refused: bool,
    size: Option<u64>,
    kind: Option<String>,
    disposition: Option<String>,
    text: Option<String>,
}

/// The requests of one tap, each as the page would send it (the module's rules).
struct Reader<'a> {
    page: &'a Page,
    at: Url,
    /// The hosts the page itself used.
    hosts: HashSet<String>,
    opts: mdm_engine::Options,
    until: Instant,
}

impl<'a> Reader<'a> {
    fn new(page: &'a Page, at: Url, mut opts: mdm_engine::Options) -> Self {
        if !page.user_agent.trim().is_empty() {
            opts.user_agent = page.user_agent.clone();
        }
        let hosts = page
            .hosts
            .iter()
            .map(|h| h.to_ascii_lowercase())
            .chain(
                page.asks
                    .iter()
                    .filter_map(|a| web(&a.url)?.host_str().map(str::to_owned)),
            )
            .chain(at.host_str().map(str::to_owned))
            .collect();
        Reader {
            page,
            at,
            hosts,
            opts,
            until: Instant::now() + BUDGET,
        }
    }

    /// Whether the page may name `url`: one on this phone or its network only from a page there.
    fn allowed(&self, url: &Url) -> bool {
        mdm_ipc::capture::local_allowed(url, Some(&self.at))
    }

    /// The Referer for `url`: the one its request had, else what a browser sends by default (the
    /// page's address on its own site, its origin elsewhere, nothing from https to http).
    fn referer(&self, ask: &Ask, url: &Url) -> Option<String> {
        if let Some(from) = ask.referer.as_deref().and_then(web) {
            // As it was sent, to where it was sent; elsewhere (a redirect, a quality's own
            // playlist) the origin alone, as a browser does.
            let there = web(&ask.url).is_some_and(|a| a.origin() == url.origin());
            return Some(if there || from.origin() == url.origin() {
                from.into()
            } else {
                format!("{}/", from.origin().ascii_serialization())
            });
        }
        if self.at.scheme() == "https" && url.scheme() == "http" {
            return None;
        }
        if self.at.origin() == url.origin() {
            let mut page = self.at.clone();
            page.set_fragment(None);
            return Some(page.into());
        }
        Some(format!("{}/", self.at.origin().ascii_serialization()))
    }

    /// The Origin a script's request to another origin has; none for a file a `<video>` asks for.
    fn origin(&self, ask: &Ask, url: &Url) -> Option<String> {
        if let Some(o) = ask.origin.as_deref().filter(|o| web(o).is_some()) {
            return Some(o.to_owned());
        }
        if ask.kind == Kind::File {
            return None;
        }
        let from = web(&self.referer(ask, url)?)?.origin();
        (from != url.origin()).then(|| from.ascii_serialization())
    }

    /// The page's cookies for `url`: on the page's own site only, and only for what that site
    /// asked for itself, by the Referer of its request. A frame of another site can ask for any
    /// address of this one, which the browser sends without cookies; a request that doesn't say
    /// who asked gets none either. An address only a script named gets them where that script's
    /// own frame is.
    fn cookies(&self, ask: &Ask, url: &Url) -> Option<String> {
        let cookies = ask.cookies.as_deref().filter(|c| !c.trim().is_empty())?;
        let asked = web(&ask.url)?;
        if asked.origin() != url.origin() || !same_site(url, &self.at) {
            return None;
        }
        let from = ask.referer.as_deref().and_then(web)?;
        if !same_site(&from, url) || (ask.claimed && from.origin() != url.origin()) {
            return None;
        }
        Some(cookies.to_owned())
    }

    fn taken(&self, ask: &Ask, url: &Url, stream: bool) -> Take {
        Take {
            url: url.to_string(),
            stream,
            referer: self.referer(ask, url),
            origin: self.origin(ask, url),
            cookies: self.cookies(ask, url),
            title: self.page.title.trim().to_owned(),
            page: self.page.page.clone(),
            user_agent: self.page.user_agent.clone(),
            private: self.page.private,
            ..Default::default()
        }
    }

    /// `url`, asked as `ask` was. None: no answer in time, or an address it may not go to.
    async fn get(&self, ask: &Ask, url: &Url, want: Want) -> Option<Got> {
        let until = self.until.min(Instant::now() + EACH);
        tokio::time::timeout_at(until.into(), self.follow(ask, url.clone(), want))
            .await
            .ok()?
    }

    async fn follow(&self, ask: &Ask, mut url: Url, want: Want) -> Option<Got> {
        use reqwest::header;
        // Once a redirect left for a host the page never used, nothing of the page goes on.
        let mut ours = true;
        for _ in 0..=MAX_REDIRECTS {
            if !matches!(url.scheme(), "http" | "https") || !self.allowed(&url) {
                return None;
            }
            ours &= url.host_str().is_some_and(|h| self.hosts.contains(h));
            let client = mdm_engine::hop_client(&self.opts, &url).ok()?;
            let mut req = client.get(url.clone());
            if ours {
                if let Some(r) = self.referer(ask, &url) {
                    req = req.header(header::REFERER, r);
                }
                if let Some(o) = self.origin(ask, &url) {
                    req = req.header(header::ORIGIN, o);
                }
                if let Some(c) = self.cookies(ask, &url) {
                    req = req.header(header::COOKIE, c);
                }
            }
            if want == Want::Size {
                req = req.header(header::RANGE, "bytes=0-0");
            }
            let resp = req.send().await.ok()?;
            let status = resp.status();
            let said = |name: header::HeaderName| {
                resp.headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned)
            };
            if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                url = url.join(&said(header::LOCATION)?).ok()?;
                continue;
            }
            let size = match status.as_u16() {
                206 => said(header::CONTENT_RANGE)
                    .and_then(|r| r.rsplit_once('/')?.1.trim().parse().ok()),
                200 => said(header::CONTENT_LENGTH).and_then(|l| l.parse().ok()),
                _ => None,
            };
            let mut got = Got {
                at: url,
                refused: status.is_client_error() && status.as_u16() != 416,
                size,
                kind: said(header::CONTENT_TYPE),
                disposition: resp
                    .headers()
                    .get(header::CONTENT_DISPOSITION)
                    .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()),
                text: None,
            };
            if want == Want::Text && status.is_success() {
                got.text = playlist_text(resp).await;
            }
            return Some(got);
        }
        None
    }

    /// The length of the video whose qualities are the playlists `listed` (and whether it is live
    /// or protected, which only they may say): one of them, one the page asked for if it did.
    async fn length_of(&self, video: &mut Video, ask: &Ask, listed: &[Url]) {
        let own = self
            .page
            .asks
            .iter()
            .find(|a| listed.iter().any(|u| u.as_str() == a.url));
        let (ask, url) = match own {
            Some(a) => (a, web(&a.url)),
            None => (ask, listed.first().cloned()),
        };
        let Some(url) = url else { return };
        let Some(got) = self.get(ask, &url, Want::Text).await else {
            return;
        };
        if let Some(text) = got.text
            && let Some(Playlist::Video(part, _)) = read_playlist(&text, &got.at)
        {
            video.length = part.length;
            video.live = part.live;
            video.protected |= part.protected;
        }
    }
}

/// Whether two addresses are one site's, as cookies go (`cdn.example.com`, `www.example.com`), by
/// the public suffix list: two people's pages on `github.io` are two sites.
fn same_site(a: &Url, b: &Url) -> bool {
    let (Some(url::Host::Domain(x)), Some(url::Host::Domain(y))) = (a.host(), b.host()) else {
        return a.host() == b.host();
    };
    x == y || psl::domain_str(x).is_some_and(|site| psl::domain_str(y) == Some(site))
}

/// The answer's text when it starts as a playlist does; a file, a page or a script's data is let
/// go at its first bytes.
async fn playlist_text(mut resp: reqwest::Response) -> Option<String> {
    let mut body: Vec<u8> = Vec::new();
    let mut known = false;
    while let Some(chunk) = resp.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_TEXT {
            return None;
        }
        body.extend_from_slice(&chunk);
        if !known && body.len() >= 64 {
            known = true;
            if !starts_as_playlist(&body) {
                return None;
            }
        }
    }
    starts_as_playlist(&body).then(|| {
        String::from_utf8_lossy(&body)
            .trim_start_matches('\u{feff}')
            .trim_start()
            .to_owned()
    })
}

fn starts_as_playlist(body: &[u8]) -> bool {
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    let body = body.trim_ascii_start();
    body.starts_with(b"#EXTM3U") || body.starts_with(b"<?xml") || body.starts_with(b"<MPD")
}

/// A playlist's text, read.
#[derive(Debug)]
enum Playlist {
    /// The video it is, and the playlists it lists (a master playlist's).
    Video(Box<Video>, Vec<Url>),
    /// A playlist with no picture in it.
    Nothing,
}

/// The playlist `text` from `at`; None when it isn't one, or its address is too long to join
/// others to.
fn read_playlist(text: &str, at: &Url) -> Option<Playlist> {
    if at.as_str().len() > MAX_ADDRESS {
        return None;
    }
    if text.starts_with("#EXTM3U") {
        Some(read_hls(text, at))
    } else {
        read_dash(text)
    }
}

/// A tag's attributes (`KEY=VALUE,KEY="VALUE"`), quotes taken off.
fn attributes(rest: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = rest;
    while let Some((key, after)) = rest.split_once('=') {
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => match quoted.split_once('"') {
                Some((value, next)) => (value, next.trim_start_matches(',')),
                None => (quoted, ""),
            },
            None => after.split_once(',').unwrap_or((after, "")),
        };
        out.push((key.trim(), value.trim()));
        if out.len() >= 64 {
            break;
        }
        rest = next;
    }
    out
}

fn attribute<'a>(all: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    all.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Whether a key line asks for DRM: any key but plain AES-128, whose key is a file the site hands
/// its player as any other.
fn hls_drm(attrs: &[(&str, &str)]) -> bool {
    let method = attribute(attrs, "METHOD").unwrap_or("NONE");
    let format = attribute(attrs, "KEYFORMAT").unwrap_or("identity");
    method != "NONE" && (method.starts_with("SAMPLE-AES") || format != "identity")
}

fn read_hls(text: &str, at: &Url) -> Playlist {
    let mut video = Video::default();
    let mut listed: Vec<Url> = Vec::new();
    let mut others: Vec<Url> = Vec::new();
    let (mut length, mut pieces, mut ended, mut master) = (0.0f64, 0usize, false, false);
    let mut variant: Option<Vec<(&str, &str)>> = None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            master = true;
            variant = Some(attributes(rest));
        } else if let Some(rest) = line
            .strip_prefix("#EXT-X-MEDIA:")
            .or_else(|| line.strip_prefix("#EXT-X-I-FRAME-STREAM-INF:"))
        {
            master = true;
            if others.len() < MAX_LISTED
                && let Some(u) = attribute(&attributes(rest), "URI").and_then(|u| at.join(u).ok())
            {
                others.push(u);
            }
        } else if let Some(rest) = line
            .strip_prefix("#EXT-X-KEY:")
            .or_else(|| line.strip_prefix("#EXT-X-SESSION-KEY:"))
        {
            video.protected |= hls_drm(&attributes(rest));
        } else if line.starts_with("#EXT-X-FAXS-CM") {
            video.protected = true;
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pieces += 1;
            length += rest
                .split(',')
                .next()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .filter(|s| s.is_finite() && *s > 0.0)
                .unwrap_or(0.0);
        } else if line.starts_with("#EXT-X-ENDLIST") {
            ended = true;
        } else if !line.starts_with('#')
            && listed.len() < MAX_LISTED
            && let Some(attrs) = variant.take()
            && let Ok(url) = at.join(line)
        {
            let height = attribute(&attrs, "RESOLUTION")
                .and_then(|r| r.split_once(['x', 'X'])?.1.parse::<u32>().ok())
                .filter(|h| *h > 0);
            let rate = attribute(&attrs, "AVERAGE-BANDWIDTH")
                .or_else(|| attribute(&attrs, "BANDWIDTH"))
                .and_then(|b| b.parse().ok());
            let sound_only = height.is_none()
                && attribute(&attrs, "CODECS").is_some_and(|c| {
                    c.split(',').all(|c| {
                        ["mp4a", "ac-3", "ec-3", "opus", "flac"]
                            .iter()
                            .any(|s| c.trim().to_ascii_lowercase().starts_with(s))
                    })
                });
            if sound_only {
                if others.len() < MAX_LISTED {
                    others.push(url);
                }
                continue;
            }
            listed.push(url);
            quality(&mut video.qualities, height, rate);
        }
    }
    if master {
        if listed.is_empty() {
            return Playlist::Nothing;
        }
        highest_first(&mut video.qualities);
        listed.extend(others);
        return Playlist::Video(Box::new(video), listed);
    }
    if pieces == 0 {
        return Playlist::Nothing;
    }
    video.live = !ended;
    video.length = (ended && length > 0.0).then_some(length);
    video.qualities.push(Quality::default());
    Playlist::Video(Box::new(video), Vec::new())
}

/// One line for each height, the best bitrate's.
fn quality(all: &mut Vec<Quality>, height: Option<u32>, rate: Option<u64>) {
    if let Some(q) = all.iter_mut().find(|q| q.height == height) {
        q.rate = q.rate.max(rate);
    } else if all.len() < MAX_LISTED {
        all.push(Quality {
            height,
            rate,
            ..Default::default()
        });
    }
}

/// Highest first, each once. A stream of known heights needs no line for the unknown one.
fn highest_first(all: &mut Vec<Quality>) {
    if all.iter().any(|q| q.height.is_some()) {
        all.retain(|q| q.height.is_some());
    }
    all.sort_by_key(|q| std::cmp::Reverse(q.height));
    all.truncate(MAX_QUALITIES);
}

fn read_dash(text: &str) -> Option<Playlist> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "MPD" {
        return None;
    }
    let mut video = Video {
        live: root.attribute("type") == Some("dynamic"),
        ..Default::default()
    };
    let mut sound: Option<u64> = None;
    let mut periods = 0.0;
    for node in root.descendants().filter(roxmltree::Node::is_element) {
        match node.tag_name().name() {
            "ContentProtection" => video.protected = true,
            "Period" => {
                periods += node
                    .attribute("duration")
                    .and_then(iso_seconds)
                    .unwrap_or(0.0);
            }
            "Representation" => {
                let set = node.parent_element();
                let said = |name: &str| {
                    node.attribute(name)
                        .or_else(|| set.and_then(|s| s.attribute(name)))
                };
                let rate = node.attribute("bandwidth").and_then(|b| b.parse().ok());
                let height = said("height")
                    .and_then(|h| h.parse::<u32>().ok())
                    .filter(|h| *h > 0);
                let kind = said("contentType")
                    .or_else(|| said("mimeType"))
                    .unwrap_or("");
                if kind.starts_with("audio") {
                    sound = sound.max(rate);
                } else if height.is_some() || kind.starts_with("video") {
                    quality(&mut video.qualities, height, rate);
                }
            }
            _ => {}
        }
    }
    if video.qualities.is_empty() {
        return Some(Playlist::Nothing);
    }
    for q in &mut video.qualities {
        q.rate = q.rate.map(|r| r.saturating_add(sound.unwrap_or(0)));
    }
    highest_first(&mut video.qualities);
    if !video.live {
        video.length = root
            .attribute("mediaPresentationDuration")
            .and_then(iso_seconds)
            .or(Some(periods))
            .filter(|l| *l > 0.0);
    }
    Some(Playlist::Video(Box::new(video), Vec::new()))
}

/// The seconds of an ISO 8601 length as manifests write it (`PT1H2M3.5S`, `P0DT12S`).
fn iso_seconds(s: &str) -> Option<f64> {
    let mut total = 0.0;
    let mut number = String::new();
    let mut time = false;
    for c in s.trim().strip_prefix('P')?.chars() {
        match c {
            'T' => time = true,
            '0'..='9' | '.' => number.push(c),
            _ => {
                let n: f64 = number.parse().ok()?;
                number.clear();
                total += n * match (c, time) {
                    ('D', false) => 86_400.0,
                    ('H', true) => 3_600.0,
                    ('M', true) => 60.0,
                    ('S', true) => 1.0,
                    // Years and months of a video: only ever 0.
                    ('Y' | 'M' | 'W', false) if n == 0.0 => 0.0,
                    _ => return None,
                };
            }
        }
    }
    total.is_finite().then_some(total)
}

#[cfg(test)]
mod tests;
