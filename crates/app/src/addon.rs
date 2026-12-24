//! What the browser add-on on a phone hands MDM (#2743): the connected browsers
//! (`mdm_remote::addon`, which opens and checks each hand-over) and what each thing handed over
//! becomes in the app. Every one opens the sheet or page that asks about it: nothing starts, and
//! nothing is added, before the person's answer.
//!
//! The add-on is the person's own, connected with a code; the addresses, names and headers in
//! what it says still come from web pages, so each is checked as a stranger's.
//!
//! What came is logged by kind and count, never by value.

use std::sync::Mutex;

use mdm_remote::addon::{Browsers, Refused, Said};
use serde::Deserialize;

/// The longest of each part taken, in bytes.
const MAX_ADDRESS: usize = 16 * 1024;
const MAX_NAME: usize = 1024;
const MAX_TITLE: usize = 300;
const MAX_USER_AGENT: usize = 1024;
const MAX_COOKIES: usize = 16 * 1024;
/// The most things taken from one hand-over, and the most links in one of them.
const MAX_ITEMS: usize = 20;
const MAX_LINKS: usize = 2000;

static BROWSERS: Mutex<Option<Browsers>> = Mutex::new(None);

/// The sealed texts that came before the app could open them.
struct Early {
    ready: bool,
    waiting: Vec<String>,
}

/// The most of them kept: a browser opens one at a time.
const MAX_EARLY: usize = 20;

static EARLY: Mutex<Early> = Mutex::new(Early::new());

impl Early {
    const fn new() -> Early {
        Early {
            ready: false,
            waiting: Vec::new(),
        }
    }

    /// `sealed` when it can be opened now; else it waits for [`Early::ready`].
    fn came(&mut self, sealed: &str) -> Option<String> {
        if self.ready {
            return Some(sealed.to_owned());
        }
        if self.waiting.len() < MAX_EARLY {
            self.waiting.push(sealed.to_owned());
        }
        None
    }

    /// From here on each is opened as it comes; those that waited, in the order they came.
    fn ready(&mut self) -> Vec<String> {
        self.ready = true;
        std::mem::take(&mut self.waiting)
    }
}

/// `sealed` came: given back when the app runs, else kept until [`ready`]. A link starts MDM when
/// it is closed, and comes before the data folder is known (the connected browsers would read as
/// none), the log has begun and the language is set.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn came(sealed: &str) -> Option<String> {
    EARLY.lock().unwrap_or_else(|e| e.into_inner()).came(sealed)
}

/// The app runs: what came before it.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn ready() -> Vec<String> {
    EARLY.lock().unwrap_or_else(|e| e.into_inner()).ready()
}

/// The connected browsers, read from their own file the first time.
pub(crate) fn browsers<R>(f: impl FnOnce(&mut Browsers) -> R) -> R {
    let mut kept = BROWSERS.lock().unwrap_or_else(|e| e.into_inner());
    f(kept.get_or_insert_with(|| {
        Browsers::load(mdm_ipc::data_dir().map(|d| d.join("addon").join("browsers.json")))
    }))
}

/// One thing handed over: the add-on's message for MDM on a computer, with the parts a phone
/// has no use for left out (phone.js `item`).
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Item {
    /// `file`, `video` or `links`.
    kind: String,
    url: String,
    final_url: Option<String>,
    referrer: Option<String>,
    origin: Option<String>,
    page_url: Option<String>,
    filename: Option<String>,
    name_guessed: bool,
    title: Option<String>,
    size: Option<u64>,
    mime: Option<String>,
    cookies: Option<String>,
    cookie_jar: Vec<mdm_ipc::BrowserCookie>,
    user_agent: Option<String>,
    /// A video's own file or stream, and whether it is a plain file.
    src: Option<String>,
    direct: bool,
    links: Vec<String>,
    page_images: Vec<String>,
}

/// `s` when it can be a header's value: on one line, not blank, at most `max` bytes.
fn header(s: Option<String>, max: usize) -> Option<String> {
    s.filter(|v| v.len() <= max && !v.trim().is_empty() && !v.chars().any(char::is_control))
}

/// `s` when it is a web address with a host.
fn web(s: Option<String>) -> Option<String> {
    header(s, MAX_ADDRESS).filter(|a| {
        url::Url::parse(a).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
    })
}

/// `s` when it is an address MDM downloads: a web or FTP one, or a magnet link.
fn downloadable(s: String) -> Option<String> {
    let other = |a: &String| {
        url::Url::parse(a).is_ok_and(|u| {
            u.scheme() == "magnet" || (matches!(u.scheme(), "ftp" | "ftps") && u.has_host())
        })
    };
    web(Some(s.clone())).or_else(|| header(Some(s), MAX_ADDRESS).filter(other))
}

fn clean(c: &mdm_ipc::BrowserCookie) -> bool {
    let whole = |s: &str| s.len() <= MAX_COOKIES && !s.chars().any(char::is_control);
    !c.domain.is_empty()
        && [&c.name, &c.value, &c.domain, &c.path]
            .iter()
            .all(|s| whole(s))
}

impl Item {
    /// The command that asks about it; None when there is nothing in it MDM takes.
    fn command(self) -> Option<mdm_ipc::Command> {
        let title = self
            .title
            .as_deref()
            .map(|t| t.chars().filter(|c| !c.is_control()).take(MAX_TITLE))
            .map(|t| t.collect::<String>().trim().to_owned())
            .filter(|t| !t.is_empty());
        let common = mdm_ipc::Command {
            referer: web(self.referrer),
            origin: web(self.origin),
            page_url: web(self.page_url),
            cookies: header(self.cookies, MAX_COOKIES),
            cookie_jar: self.cookie_jar.into_iter().filter(clean).collect(),
            user_agent: header(self.user_agent, MAX_USER_AGENT),
            ask_first: true,
            ..Default::default()
        };
        let src = web(self.src);
        match self.kind.as_str() {
            "links" => {
                let links: Vec<String> = self
                    .links
                    .into_iter()
                    .take(MAX_LINKS)
                    .filter_map(downloadable)
                    .collect();
                let page_images = self
                    .page_images
                    .into_iter()
                    .filter(|i| links.contains(i))
                    .collect();
                (!links.is_empty()).then_some(mdm_ipc::Command {
                    links,
                    page_images,
                    ..common
                })
            }
            // A video that plays a plain file is that file: asked about as any.
            "video" if !(self.direct && src.is_some()) => Some(mdm_ipc::Command {
                video_page: Some(match src {
                    Some(s) => s,
                    None => web(Some(self.url))?,
                }),
                video_title: title,
                ..common
            }),
            "file" | "video" => {
                let url = match src {
                    Some(s) => s,
                    None => downloadable(self.url)?,
                };
                Some(mdm_ipc::Command {
                    final_url: web(self.final_url).filter(|f| *f != url),
                    url: Some(url),
                    name: self
                        .filename
                        .filter(|n| !self.name_guessed && n.len() <= MAX_NAME)
                        .and_then(|n| mdm_engine::naming::single_file_name(&n)),
                    video_title: title,
                    size: self.size.filter(|s| *s > 0),
                    mime: header(self.mime, MAX_NAME),
                    ..common
                })
            }
            _ => None,
        }
    }
}

fn commands(items: Vec<serde_json::Value>) -> Vec<mdm_ipc::Command> {
    items
        .into_iter()
        .take(MAX_ITEMS)
        .filter_map(|i| serde_json::from_value::<Item>(i).ok()?.command())
        .collect()
}

/// What a hand-over's outcome tells the person; None: nothing to say.
fn answer(outcome: &Result<Said, Refused>, taken: usize) -> Option<String> {
    use crate::i18n::{fmt, isolate, t};
    Some(match outcome {
        Ok(Said::Connected(name)) => fmt(
            // i18n: the phone's message once a browser's add-on is connected; {browser} is a name such as Firefox
            t(
                "{browser} is connected. Downloads its add-on sends open here, and Mister Download Manager asks before each one.",
            ),
            &[("browser", &isolate(name))],
        ),
        Ok(Said::Items(name, _)) if taken == 0 => fmt(
            // i18n: the phone's message when what the browser's add-on sent has no address MDM can download; {browser} is a name such as Firefox
            t("{browser} sent nothing Mister Download Manager can download."),
            &[("browser", &isolate(name))],
        ),
        Ok(Said::Items(..)) => return None,
        Err(Refused::Unknown) => {
            // i18n: the phone's message when a download came from a browser add-on that isn't connected (any more); "Browser add-on" is the name of the page in Settings
            t("A browser add-on that isn't connected tried to send a download, so nothing was added. To connect it, open Settings, then Browser add-on.").to_owned()
        }
        Err(Refused::Expired) => {
            // i18n: the phone's message when a browser's add-on was given a code from MDM that is too old; "Browser add-on" is the name of the page in Settings
            t("That code has run out, so the browser isn't connected. Make a new one in Settings, then Browser add-on.").to_owned()
        }
        Err(Refused::Unread) => {
            // i18n: the phone's message when the browser's add-on is newer than the app and sent something it can't read
            t("The browser add-on sent something this version can't read. Update Mister Download Manager and the add-on.").to_owned()
        }
        Err(Refused::Full) => {
            // i18n: the phone's message when a browser's add-on can't be connected because the most allowed already are
            t("Too many browsers are connected. Disconnect one in Settings, then Browser add-on.")
                .to_owned()
        }
        Err(Refused::Used) => {
            // i18n: the phone's message when a code from MDM is given to a second browser add-on; "Browser add-on" is the name of the page in Settings
            t("That code has connected a browser already. If yours isn't listed in Settings, Browser add-on, make a new code there.").to_owned()
        }
        Err(Refused::Old) => {
            // i18n: the phone's message when what a browser's add-on sent came too late to be taken; "Send again" is a button in the add-on
            t("What the browser add-on sent is more than ten minutes old, or the phone's clock has changed, so nothing was added. Open the add-on in the browser and tap Send again.").to_owned()
        }
        // The same link given again: Android does this by itself when it reopens the app, so
        // there is nothing to say.
        Err(Refused::Again) => return None,
    })
}

/// A hand-over's sealed text: what the app is asked to open, and what it tells the person.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn take(sealed: &str) -> (Vec<mdm_ipc::Command>, Option<String>) {
    let mut outcome = browsers(|b| b.take(sealed));
    let list = match &mut outcome {
        Ok(Said::Items(_, items)) => commands(std::mem::take(items)),
        _ => Vec::new(),
    };
    match &outcome {
        Ok(Said::Connected(_)) => tracing::info!("the browser add-on: connected"),
        Ok(_) => tracing::info!("the browser add-on: {} to ask about", list.len()),
        Err(why) => tracing::warn!("the browser add-on: not taken ({why:?})"),
    }
    let said = answer(&outcome, list.len());
    (list, said)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "https://files.example/get?id=1";

    fn one(item: serde_json::Value) -> Option<mdm_ipc::Command> {
        commands(vec![item]).pop()
    }

    #[test]
    fn a_file_is_asked_about_with_all_it_came_with() {
        let cmd = one(serde_json::json!({
            "kind": "file", "url": FILE, "finalUrl": "https://cdn.example/a", "filename": "report.pdf",
            "referrer": "https://files.example/list", "pageUrl": "https://files.example/list",
            "size": 42, "mime": "application/pdf", "cookies": "sid=1", "userAgent": "Mozilla/5.0",
            "cookieJar": [{ "name": "sid", "value": "1", "domain": ".files.example", "hostOnly": false }],
        }))
        .unwrap();
        assert_eq!(cmd.url.as_deref(), Some(FILE));
        assert_eq!(cmd.final_url.as_deref(), Some("https://cdn.example/a"));
        assert_eq!(cmd.name.as_deref(), Some("report.pdf"));
        assert_eq!(cmd.referer, cmd.page_url);
        assert_eq!(
            (cmd.size, cmd.cookies.as_deref()),
            (Some(42), Some("sid=1"))
        );
        assert_eq!(cmd.cookie_jar.len(), 1);
        assert_eq!(cmd.user_agent.as_deref(), Some("Mozilla/5.0"));
        assert!(cmd.ask_first && !cmd.silent && !cmd.later);
    }

    #[test]
    fn a_video_opens_its_page_and_a_plain_file_the_link_sheet() {
        let page = "https://videos.example/watch";
        let v = one(serde_json::json!({ "kind": "video", "url": page, "title": " A film\n " }));
        let v = v.unwrap();
        assert_eq!(v.video_page.as_deref(), Some(page));
        assert_eq!(v.video_title.as_deref(), Some("A film"));
        assert!(v.url.is_none() && v.ask_first);
        let src = "https://cdn.example/a.m3u8";
        let v = one(serde_json::json!({ "kind": "video", "url": page, "src": src })).unwrap();
        assert_eq!(v.video_page.as_deref(), Some(src));
        // MDM's window for a plain file starts at once when Settings asks about none: not here.
        let v = one(serde_json::json!({
            "kind": "video", "url": page, "src": "https://cdn.example/a.mp4", "direct": true,
        }))
        .unwrap();
        assert_eq!(v.url.as_deref(), Some("https://cdn.example/a.mp4"));
        assert!(v.video_page.is_none() && !v.video_direct && v.ask_first);
    }

    #[test]
    fn a_page_s_links_go_to_link_grabber() {
        let cmd = one(serde_json::json!({
            "kind": "links", "referrer": "https://pics.example/",
            "links": ["https://pics.example/a.jpg", "javascript:alert(1)", "magnet:?xt=urn:btih:abc", "ftp://f.example/b"],
            "pageImages": ["https://pics.example/a.jpg", "https://pics.example/other.jpg"],
        }))
        .unwrap();
        assert_eq!(cmd.links.len(), 3);
        assert_eq!(cmd.page_images, ["https://pics.example/a.jpg"]);
        assert!(one(serde_json::json!({ "kind": "links", "links": ["file:///a"] })).is_none());
    }

    #[test]
    fn what_mdm_does_not_take_is_left_out() {
        for url in [
            "",
            "file:///sdcard/a",
            "content://a/1",
            "javascript:alert(1)",
            "https://files.example/a\r\nCookie: b",
            "https://",
        ] {
            for kind in ["file", "video"] {
                let item = serde_json::json!({ "kind": kind, "url": url });
                assert!(one(item).is_none(), "{kind} {url:?}");
            }
        }
        assert!(one(serde_json::json!({ "kind": "other", "url": FILE })).is_none());
        assert!(one(serde_json::json!("text")).is_none());
        let cmd = one(serde_json::json!({
            "kind": "file", "url": FILE, "filename": "../../databases/list.db",
            "cookies": "a=1\r\nX-Other: 1", "userAgent": "a\nb", "referrer": "android-app://a",
            "cookieJar": [{ "name": "a", "value": "1\n2", "domain": "files.example" }, { "name": "b" }],
        }))
        .unwrap();
        assert_eq!(cmd.name.as_deref(), Some("list.db"));
        assert!(cmd.cookies.is_none() && cmd.user_agent.is_none() && cmd.referer.is_none());
        assert!(cmd.cookie_jar.is_empty());
        // A name the browser only guessed from the address isn't its name.
        let guess = serde_json::json!({ "kind": "file", "url": FILE, "filename": "get", "nameGuessed": true });
        assert!(one(guess).unwrap().name.is_none());
    }

    #[test]
    fn only_so_many_at_once() {
        let item = serde_json::json!({ "kind": "file", "url": FILE });
        assert_eq!(commands(vec![item; MAX_ITEMS + 5]).len(), MAX_ITEMS);
    }

    #[test]
    fn the_person_is_told_what_they_can_act_on() {
        let said = |o: Result<Said, Refused>, n| answer(&o, n);
        assert!(
            said(Ok(Said::Connected("Firefox".into())), 0).is_some_and(|s| s.contains("Firefox"))
        );
        assert!(said(Ok(Said::Items("Firefox".into(), Vec::new())), 1).is_none());
        assert!(said(Ok(Said::Items("Firefox".into(), Vec::new())), 0).is_some());
        assert!(
            said(Err(Refused::Unknown), 0).is_some() && said(Err(Refused::Expired), 0).is_some()
        );
        assert!(said(Err(Refused::Used), 0).is_some() && said(Err(Refused::Old), 0).is_some());
        assert!(said(Err(Refused::Again), 0).is_none());
    }

    #[test]
    fn what_came_before_the_start_is_opened_after_it() {
        let mut early = Early::new();
        assert_eq!(early.came("one"), None);
        assert_eq!(early.came("two"), None);
        assert_eq!(early.ready(), ["one", "two"]);
        assert_eq!(early.came("three").as_deref(), Some("three"));
        assert!(early.ready().is_empty(), "each is opened once");
        let mut many = Early::new();
        for _ in 0..MAX_EARLY + 5 {
            assert_eq!(many.came("one"), None);
        }
        assert_eq!(many.ready().len(), MAX_EARLY);
    }
}
