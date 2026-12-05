//! Settings as a portable text (#1891): Options → Export / Import... (and the phone's Settings →
//! Export and import) write them to a file or copy them as text, and read either back. One
//! format for both, readable JSON that survives a chat or a mail:
//!
//! ```json
//! { "mdm_settings": 1, "mdm_version": "0.6.0", "settings": { "max_connections": 16, ... } }
//! ```
//!
//! Never in it ([`LEFT_OUT`]): the passwords and sign-ins (they stay in the system's keychain),
//! the download list (it has its own export), and what belongs to one computer (window places,
//! histories, what was asked once). Install IDs and crash-report state aren't settings at all
//! (crash.rs keeps them in files of their own), so nothing here can carry them.
//!
//! Reading is never applying: [`read`] takes the text apart, [`review`] works out what would
//! change (each setting, its value now and the new one), off the window's thread because it
//! looks at the disk (a folder on a network drive that is gone can take seconds), and the
//! person applies the list or not. Settings from a newer MDM are read as far as this one
//! understands them; keys it doesn't know are kept in the settings (`Settings::extra`), so they
//! are there once MDM is updated, and a value it can't read is left as it is.

use std::path::Path;

use serde_json::{Map, Value};

use crate::settings::Settings;

/// The format written now: `"mdm_settings": 1`. A text with a higher number is read as far as
/// it goes.
pub const FORMAT: u64 = 1;
/// The key that says a text is MDM's settings, its format's number.
const TAG: &str = "mdm_settings";
/// The settings file's name when it is saved (Export).
pub const FILE_NAME: &str = "mdm-settings.json";
/// The largest settings file read: a real one is some kilobytes.
pub const MAX_BYTES: u64 = 1 << 20;

/// Why a setting is never exported or imported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// A password, a sign-in, a token: kept in the system's keychain, never in a text.
    Secret,
    /// This computer's or this window's own: places, sizes, what was asked once, histories.
    Machine,
}

/// The settings never exported or imported, by their key, and why. A new setting that holds a
/// secret goes here (`a_secret_like_setting_is_never_exported` fails until it is listed, or
/// listed in [`NOT_SECRET`] with the reason it is not one).
pub const LEFT_OUT: &[(&str, Left)] = &[
    // Secrets: in the system's keychain on disk (secrets.rs), never in an export.
    ("proxy_pass", Left::Secret),
    ("archive_passwords", Left::Secret),
    ("aria2_token", Left::Secret),
    ("site_logins", Left::Secret),
    ("debrid_accounts", Left::Secret),
    // The windows as they were left on this computer's screens.
    ("window", Left::Machine),
    ("window_maximized", Left::Machine),
    ("categories_width", Left::Machine),
    ("show_categories", Left::Machine),
    ("branches", Left::Machine),
    ("view", Left::Machine),
    ("preview_width", Left::Machine),
    ("drop_target", Left::Machine),
    ("drop_target_pos", Left::Machine),
    ("grabber_size", Left::Machine),
    // How this computer draws MDM (its graphics, its desktop session).
    ("renderer", Left::Machine),
    ("window_system", Left::Machine),
    // What this copy asked once, its snooze and its last update check.
    ("language_asked", Left::Machine),
    ("helpers_asked", Left::Machine),
    ("extension_never_ask", Left::Machine),
    ("software_renderer_asked", Left::Machine),
    ("private_notice_shown", Left::Machine),
    ("complete_snoozed_until", Left::Machine),
    ("update_checked", Left::Machine),
    // The system's own registration of .torrent files and magnet links (Torrent settings set
    // it up on this computer; a value alone would only make the box say what isn't so).
    ("torrent_handler", Left::Machine),
    ("torrent_associations", Left::Machine),
    // The addresses and folders used here: the list's, not settings.
    ("url_history", Left::Machine),
    ("folder_history", Left::Machine),
];

/// Keys whose names look like a secret's and aren't, and why.
pub const NOT_SECRET: &[(&str, &str)] = &[
    ("show_hide_hotkey", "a keyboard shortcut"),
    (
        "video_cookies",
        "the name of the browser yt-dlp reads cookies from",
    ),
    (
        "video_cookies_profile",
        "that browser's profile name or folder",
    ),
    ("proxy_user", "the proxy's user name, never its password"),
    ("ftp_passive", "FTP's passive mode, on or off"),
];

use crate::settings::RETIRED;

/// Whether a key's name looks like it holds a secret.
pub fn secret_like(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    [
        "pass",
        "secret",
        "token",
        "credential",
        "cookie",
        "login",
        "auth",
        "key",
        "session",
    ]
    .iter()
    .any(|w| k.contains(w))
}

fn left_out(key: &str) -> bool {
    LEFT_OUT.iter().any(|(k, _)| *k == key) || RETIRED.contains(&key)
}

/// A key that goes into a text and comes out of one: none left out, and an unknown key (a newer
/// MDM's) only when its name doesn't look like a secret's.
fn carried(key: &str, known: bool) -> bool {
    !left_out(key) && (known || !secret_like(key) || NOT_SECRET.iter().any(|(k, _)| *k == key))
}

/// The settings' keys this version knows (every field, by its name in the file).
fn known_keys() -> std::collections::HashSet<String> {
    let mut s = Settings {
        complete_snoozed_until: Some(0),
        window_system: Some(crate::settings::WindowSystemPick::X11),
        interface_font: Some("font".into()),
        ..Default::default()
    };
    s.extra.clear();
    let mut keys: std::collections::HashSet<String> = crate::secrets::prepared(|| {
        serde_json::to_value(&s)
            .ok()
            .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect()))
            .unwrap_or_default()
    });
    // Read only, under its old name.
    keys.insert("torrent_associations".into());
    keys
}

/// What a site rule's request header named so may hold: a sign-in.
fn secret_header(name: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    n == "cookie" || n == "authorization" || n == "proxy-authorization" || secret_like(&n)
}

/// A web address with a user name or password in it (`socks5://me:pw@host`), without them.
fn without_login(text: &str) -> Option<String> {
    if !text.contains('@') || !text.contains("://") {
        return None;
    }
    let mut url = url::Url::parse(text.trim()).ok()?;
    if url.username().is_empty() && url.password().is_none() {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    Some(url.to_string())
}

/// Every string in `v` that is an address with a login, without it.
fn scrub_logins(v: &mut Value) {
    match v {
        Value::String(s) => {
            if let Some(clean) = without_login(s) {
                *s = clean;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(scrub_logins),
        Value::Object(o) => o.values_mut().for_each(scrub_logins),
        _ => {}
    }
}

/// The settings' object as it may be carried: the keys left out gone, site rules without their
/// proxy password and secret headers, no address with a login in it. Both ways: what is written,
/// and what is read (a hand-edited text that holds a password never brings it in).
fn carried_object(
    mut o: Map<String, Value>,
    known: &std::collections::HashSet<String>,
) -> Map<String, Value> {
    o.retain(|k, _| carried(k, known.contains(k)));
    if let Some(Value::Array(rules)) = o.get_mut("site_rules") {
        for rule in rules.iter_mut().filter_map(Value::as_object_mut) {
            rule.remove("proxy_pass");
            if let Some(Value::Array(headers)) = rule.get_mut("headers") {
                headers.retain(|h| !h.get(0).and_then(Value::as_str).is_some_and(secret_header));
            }
        }
    }
    let mut v = Value::Object(o);
    scrub_logins(&mut v);
    match v {
        Value::Object(o) => o,
        _ => Map::new(),
    }
}

/// `s` with every secret emptied: what is serialized for an export is never sealed or
/// referenced anywhere (the keys are dropped as well, [`carried_object`]).
fn without_secrets(s: &Settings) -> Settings {
    let mut s = s.clone();
    s.proxy_pass.clear();
    s.archive_passwords.clear();
    s.aria2_token.clear();
    s.site_logins.clear();
    s.debrid_accounts.clear();
    for rule in &mut s.site_rules {
        rule.proxy_pass.clear();
    }
    s
}

/// The settings as an export carries them (the object under `"settings"`).
fn exported_object(s: &Settings) -> Map<String, Value> {
    let known = known_keys();
    let object = serde_json::to_value(without_secrets(s))
        .ok()
        .and_then(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        })
        .unwrap_or_default();
    carried_object(object, &known)
}

/// The settings as the text Export writes and Copy as text copies.
pub fn export(s: &Settings) -> String {
    let mut top = Map::new();
    top.insert(TAG.into(), Value::from(FORMAT));
    top.insert("mdm_version".into(), Value::from(env!("CARGO_PKG_VERSION")));
    top.insert("settings".into(), Value::Object(exported_object(s)));
    let mut text = serde_json::to_string_pretty(&Value::Object(top)).unwrap_or_default();
    text.push('\n');
    text
}

/// A text that was read as MDM's settings ([`read`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    /// Its format's number.
    pub format: u64,
    /// The MDM that wrote it, as it says.
    pub version: Option<String>,
    /// Its settings, by key (those left out already gone).
    pub values: Map<String, Value>,
}

impl Incoming {
    /// Whether a newer MDM wrote it: a newer format, or a newer version.
    pub fn newer(&self) -> bool {
        self.format > FORMAT
            || self
                .version
                .as_deref()
                .is_some_and(|v| newer_version(v, env!("CARGO_PKG_VERSION")))
    }
}

/// Whether version `a` (`0.6.1`, `0.7.0-beta.2`) is newer than `b`, by its numbers.
fn newer_version(a: &str, b: &str) -> bool {
    let numbers = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split(['-', '+'])
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    numbers(a) > numbers(b)
}

/// Why a text isn't read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing in it.
    Empty,
    /// Something else than MDM's settings.
    NotSettings,
}

impl Refused {
    /// What to tell the person.
    pub fn text(self) -> &'static str {
        match self {
            // i18n: Options → Export / Import settings: Paste text or Import from a file found nothing to read
            Refused::Empty => crate::i18n::t("There is nothing to import: the text is empty."),
            // i18n: Options → Export / Import settings: what was pasted or picked is something else than settings copied or exported from Mister Download Manager
            Refused::NotSettings => crate::i18n::t(
                "This isn't Mister Download Manager settings. Copy them with Copy as text, or save them with Export to a file, in the other MDM.",
            ),
        }
    }
}

/// `text` read as MDM's settings: the whole text, or the one object in it (pasted from a chat or
/// a mail with words around it, or in a code block).
pub fn read(text: &str) -> Result<Incoming, Refused> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(Refused::Empty);
    }
    let value: Value = serde_json::from_str(text)
        .or_else(|_| {
            let (from, to) = (text.find('{'), text.rfind('}'));
            match (from, to) {
                (Some(a), Some(b)) if a < b => serde_json::from_str(&text[a..=b]),
                _ => serde_json::from_str(""),
            }
        })
        .map_err(|_| Refused::NotSettings)?;
    let top = value.as_object().ok_or(Refused::NotSettings)?;
    let format = top
        .get(TAG)
        .and_then(Value::as_u64)
        .filter(|f| *f >= 1)
        .ok_or(Refused::NotSettings)?;
    let settings = top
        .get("settings")
        .and_then(Value::as_object)
        .ok_or(Refused::NotSettings)?;
    let known = known_keys();
    Ok(Incoming {
        format,
        version: top
            .get("mdm_version")
            .and_then(Value::as_str)
            .map(str::to_owned),
        values: carried_object(settings.clone(), &known),
    })
}

/// What a change in the review says besides its values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    None,
    /// Folders or files it names that this computer doesn't have (they may be made later: a
    /// download's folder is). Applied all the same.
    Missing(Vec<String>),
    /// A key this version doesn't know (a newer MDM's): kept for when MDM is updated.
    Kept,
    /// A value this version can't read: left as it is, not applied.
    NotRead,
}

/// One setting the import changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Its key, as the file names it.
    pub key: String,
    /// Its value now and the new one, as text ([`shown`]).
    pub now: String,
    pub new: String,
    pub note: Note,
}

/// What an import would change ([`review`]).
#[derive(Clone, Debug)]
pub struct Review {
    pub changes: Vec<Change>,
    /// Written by a newer MDM.
    pub newer: bool,
    /// The settings with every change applied (the changes that couldn't be read left out).
    pub settings: Settings,
    /// The settings it was worked out from: what changed since stays
    /// ([`Settings::merge_changes`]).
    pub base: Settings,
}

impl Review {
    /// How many changes Apply makes.
    pub fn applied(&self) -> usize {
        self.changes
            .iter()
            .filter(|c| c.note != Note::NotRead)
            .count()
    }
}

/// What the review asks of this computer: whether a path is there, a theme is.
pub struct Here {
    pub exists: fn(&Path) -> bool,
    pub theme: fn(&str) -> bool,
}

impl Here {
    /// This computer, as it is (asked off the window's thread: a network folder may not answer
    /// at once).
    pub fn this_computer() -> Here {
        Here {
            exists: |p| p.exists(),
            theme: |id| {
                id.is_empty()
                    || id == "classic"
                    || id == "native"
                    || crate::themefile::list().iter().any(|e| e.id == id)
            },
        }
    }
}

/// The paths a setting's value names that `here` doesn't have.
fn missing(key: &str, v: &Value, here: &Here) -> Vec<String> {
    let path =
        |s: &str| (!s.trim().is_empty() && !(here.exists)(Path::new(s))).then(|| s.to_owned());
    let mut out = Vec::new();
    match key {
        "interface_font" | "seven_zip_path" => out.extend(v.as_str().and_then(path)),
        // Its profile may be a name rather than a folder: only a full path is looked for.
        "video_cookies_profile" => out.extend(
            v.as_str()
                .filter(|s| Path::new(s).is_absolute())
                .and_then(path),
        ),
        // [category, folder] pairs.
        "category_dirs" => {
            for pair in v.as_array().into_iter().flatten() {
                out.extend(pair.get(1).and_then(Value::as_str).and_then(path));
            }
        }
        // [on, sound file].
        "sounds" => {
            for pair in v.as_array().into_iter().flatten() {
                out.extend(pair.get(1).and_then(Value::as_str).and_then(path));
            }
        }
        "custom_categories" => {
            for c in v.as_array().into_iter().flatten() {
                out.extend(c.get("folder").and_then(Value::as_str).and_then(path));
            }
        }
        "theme" => {
            if let Some(id) = v.as_str().filter(|id| !(here.theme)(id)) {
                out.push(id.to_owned());
            }
        }
        _ => {}
    }
    out
}

/// What importing `incoming` into `current` would change, and the settings it would make.
/// Keys `incoming` doesn't have stay as they are (an older MDM's text has fewer).
pub fn review(current: &Settings, incoming: &Incoming, here: &Here) -> Review {
    let known = known_keys();
    // In memory only, with the secrets as they are (prepared: neither sealed nor looked up),
    // so the settings made keep this computer's passwords. What is shown and compared is the
    // carried form, which has none.
    crate::secrets::prepared(|| {
        let full = serde_json::to_value(current)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let shown_now = carried_object(full.clone(), &known);
        let mut made = full.clone();
        let mut changes = Vec::new();
        for (key, new) in &incoming.values {
            let now = shown_now.get(key);
            if now == Some(new) {
                continue;
            }
            if !known.contains(key) {
                made.insert(key.clone(), new.clone());
                changes.push(Change {
                    key: key.clone(),
                    now: shown(now.unwrap_or(&Value::Null)),
                    new: shown(new),
                    note: Note::Kept,
                });
                continue;
            }
            // One key at a time: a value of the wrong kind (a newer MDM changed what it holds)
            // is left out alone, not the whole import.
            let mut trial = made.clone();
            trial.insert(key.clone(), new.clone());
            if key == "site_rules" {
                keep_rule_secrets(&mut trial, &full);
            }
            match serde_json::from_value::<Settings>(Value::Object(trial.clone())) {
                Ok(s) => {
                    // As this version reads it (a value it takes in another form compares in
                    // that form).
                    let read_back = serde_json::to_value(&s)
                        .ok()
                        .and_then(|v| v.as_object().cloned())
                        .map(|o| carried_object(o, &known))
                        .and_then(|o| o.get(key).cloned());
                    let read_back = read_back.unwrap_or(Value::Null);
                    if now == Some(&read_back) || (now.is_none() && read_back.is_null()) {
                        continue;
                    }
                    made = trial;
                    let lost = missing(key, &read_back, here);
                    changes.push(Change {
                        key: key.clone(),
                        now: shown(now.unwrap_or(&Value::Null)),
                        new: shown(&read_back),
                        note: if lost.is_empty() {
                            Note::None
                        } else {
                            Note::Missing(lost)
                        },
                    });
                }
                Err(e) => {
                    tracing::info!("settings import: {key} not read ({e})");
                    changes.push(Change {
                        key: key.clone(),
                        now: shown(now.unwrap_or(&Value::Null)),
                        new: shown(new),
                        note: Note::NotRead,
                    });
                }
            }
        }
        let mut settings: Settings =
            serde_json::from_value(Value::Object(made)).unwrap_or_else(|_| current.clone());
        // As a list read at start is (store::load_from).
        settings.list_known_browsers();
        Review {
            changes,
            newer: incoming.newer(),
            settings,
            base: current.clone(),
        }
    })
}

/// The site rules in `made` keep what this computer has for the same rule (site, proxy and
/// user) that a text never carries: its proxy password, its sign-in headers.
fn keep_rule_secrets(made: &mut Map<String, Value>, full: &Map<String, Value>) {
    let ours: Vec<&Map<String, Value>> = full
        .get("site_rules")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect();
    let same = |a: &Map<String, Value>, b: &Map<String, Value>| {
        ["site", "proxy", "proxy_user"]
            .iter()
            .all(|k| a.get(*k) == b.get(*k))
    };
    if let Some(Value::Array(rules)) = made.get_mut("site_rules") {
        for rule in rules.iter_mut().filter_map(Value::as_object_mut) {
            let Some(mine) = ours.iter().find(|o| same(o, rule)) else {
                continue;
            };
            if let Some(pass) = mine.get("proxy_pass") {
                rule.insert("proxy_pass".into(), pass.clone());
            }
            let name = |h: &Value| {
                h.get(0)
                    .and_then(Value::as_str)
                    .map(str::to_ascii_lowercase)
            };
            let kept: Vec<Value> = mine
                .get("headers")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|h| name(h).is_some_and(|n| secret_header(&n)))
                .cloned()
                .collect();
            if kept.is_empty() {
                continue;
            }
            let headers = rule
                .entry("headers")
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(headers) = headers {
                for h in kept {
                    if !headers.iter().any(|x| name(x) == name(&h)) {
                        headers.push(h);
                    }
                }
            }
        }
    }
}

/// The longest value text shown in the review (the whole on hover).
const SHOWN_MAX: usize = 200;

/// A setting's value as the review shows it: On / Off, a number, a text, a list's entries.
pub fn shown(v: &Value) -> String {
    let text = match v {
        Value::Array(a) if a.is_empty() => {
            // i18n: Import settings: a list setting that holds nothing (no folders, no sites)
            crate::i18n::t("(none)").to_owned()
        }
        Value::Array(a) => a.iter().map(entry).collect::<Vec<_>>().join("; "),
        other => entry(other),
    };
    if text.chars().count() > SHOWN_MAX {
        let mut cut: String = text.chars().take(SHOWN_MAX).collect();
        cut.push('…');
        cut
    } else {
        text
    }
}

fn entry(v: &Value) -> String {
    match v {
        // i18n: Import settings: a setting that is not set (no font chosen, no limit)
        Value::Null => crate::i18n::t("(not set)").to_owned(),
        // i18n: Import settings: an on/off setting's value: on
        Value::Bool(true) => crate::i18n::t("On").to_owned(),
        // i18n: Import settings: an on/off setting's value: off
        Value::Bool(false) => crate::i18n::t("Off").to_owned(),
        Value::Number(n) => n.to_string(),
        // i18n: Import settings: a text setting that is empty
        Value::String(s) if s.is_empty() => crate::i18n::t("(empty)").to_owned(),
        Value::String(s) => s.clone(),
        // A pair or a few values (a category and its folder): "Music: D:\Music".
        Value::Array(a) => a.iter().map(entry).collect::<Vec<_>>().join(": "),
        Value::Object(o) => o
            .iter()
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| format!("{k}={}", compact(v)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn compact(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The note column's text for a change.
pub fn note_text(note: &Note) -> String {
    match note {
        Note::None => String::new(),
        Note::Missing(paths) => crate::i18n::fmt(
            // i18n: Import settings: the new value names a folder or file that this computer doesn't have; {path} is the first one. Applied all the same
            crate::i18n::t("Not found on this computer: {path}"),
            &[("path", &crate::i18n::ltr(&paths[0]))],
        ),
        // i18n: Import settings: a setting from a newer version of MDM that this version doesn't know; it is kept, and used once MDM is updated
        Note::Kept => crate::i18n::t("From a newer version: kept for later").to_owned(),
        // i18n: Import settings: a setting whose new value this version can't read; the setting stays as it is
        Note::NotRead => crate::i18n::t("Can't be read here: left as it is").to_owned(),
    }
}

/// The settings file at `path`, as text (no more than a settings file could be).
pub fn read_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// An import being read: the text taken apart and reviewed beside the window's thread.
pub type Pending = std::sync::mpsc::Receiver<Result<Review, String>>;

/// Review `text` (or the file at `path`, read first) against `current`, beside the window's
/// thread; the window is woken when it is done.
pub fn start_review(
    ctx: &egui::Context,
    current: &Settings,
    text: Option<String>,
    path: Option<std::path::PathBuf>,
) -> Pending {
    let (tx, rx) = std::sync::mpsc::channel();
    let current = current.clone();
    let ctx = ctx.clone();
    crate::launch::spawn("settings import", move || {
        let text = match (text, path) {
            (Some(t), _) => Ok(t),
            (None, Some(p)) => read_file(&p).map_err(|e| {
                crate::i18n::fmt(
                    crate::i18n::t("The file could not be read: {error}"),
                    &[("error", &e.to_string())],
                )
            }),
            (None, None) => Ok(String::new()),
        };
        let out = text.and_then(|t| {
            read(&t)
                .map(|incoming| review(&current, &incoming, &Here::this_computer()))
                .map_err(|r| r.text().to_owned())
        });
        let _ = tx.send(out);
        ctx.request_repaint();
    });
    rx
}

/// What Export / Import's window (and the phone's page) are doing: a file being picked, the
/// clipboard being read, an import being reviewed, and the last thing said.
#[derive(Default)]
pub struct Transfer {
    /// Paste text: the clipboard's read asked for.
    pub pasting: Option<crate::clipboard::Ask>,
    /// An import being read.
    pub pending: Option<Pending>,
    /// What the last action did (saved, copied) or why it couldn't.
    pub said: String,
    /// Whether `said` is a failure (shown as one).
    pub failed: bool,
}

/// The file pickers' keys (`winui::start_pick`).
pub const PICK_EXPORT: &str = "settings-export";
pub const PICK_IMPORT: &str = "settings-import";

impl Transfer {
    /// Export to a file...: the save dialog, the file's name proposed.
    pub fn pick_export(ctx: &egui::Context) {
        let title = crate::i18n::t("Export settings").to_owned();
        crate::winui::start_pick(ctx, PICK_EXPORT, move || {
            crate::winui::file_dialog(&title)
                .add_filter("JSON", &["json"])
                .set_file_name(FILE_NAME)
                .save_file()
        });
    }

    /// Import from a file...: the open dialog.
    pub fn pick_import(ctx: &egui::Context) {
        let title = crate::i18n::t("Import settings").to_owned();
        crate::winui::start_pick(ctx, PICK_IMPORT, move || {
            crate::winui::file_dialog(&title)
                .add_filter("JSON", &["json", "txt"])
                .add_filter(crate::i18n::t("All files"), &["*"])
                .pick_file()
        });
    }

    /// Copy as text.
    pub fn copy(&mut self, ctx: &egui::Context, s: &Settings) {
        crate::copy_text(ctx, export(s));
        // i18n: Options → Export / Import settings: Copy as text put them on the clipboard
        self.say(
            crate::i18n::t("Copied. Paste them in the other MDM with Paste text."),
            false,
        );
    }

    /// Paste text: the clipboard asked for its text (read beside the window's thread).
    pub fn paste(&mut self) {
        self.pasting = Some(crate::clipboard::ask());
        self.said.clear();
    }

    fn say(&mut self, text: &str, failed: bool) {
        self.said = text.to_owned();
        self.failed = failed;
    }

    /// Export to a file..., the file chosen: the settings written to it, and said so.
    pub fn export_to(&mut self, path: &Path, s: &Settings) {
        match std::fs::write(path, export(s)) {
            Ok(()) => self.say(
                &crate::i18n::fmt(
                    // i18n: Options → Export / Import settings: Export to a file saved them; {file} is the file's name
                    crate::i18n::t("Saved to {file}."),
                    &[(
                        "file",
                        &crate::i18n::ltr(
                            &path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                        ),
                    )],
                ),
                false,
            ),
            Err(e) => self.say(
                &crate::i18n::fmt(
                    // i18n: Options → Export / Import settings: Export to a file failed; {error} is the system's reason
                    crate::i18n::t("The settings could not be saved: {error}"),
                    &[("error", &e.to_string())],
                ),
                true,
            ),
        }
    }

    /// What came in this frame: a file picked to save or to read, the clipboard's text, a
    /// review done (returned, for the window to show).
    pub fn poll(&mut self, ctx: &egui::Context, s: &Settings) -> Option<Review> {
        if let Some(path) = crate::winui::picked(ctx, PICK_EXPORT) {
            self.export_to(&path, s);
        }
        if let Some(path) = crate::winui::picked(ctx, PICK_IMPORT) {
            self.said.clear();
            self.pending = Some(start_review(ctx, s, None, Some(path)));
        }
        if let Some(ask) = self.pasting {
            match crate::clipboard::answer(ask) {
                None => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
                Some(text) => {
                    self.pasting = None;
                    match text {
                        Some(t) => self.pending = Some(start_review(ctx, s, Some(t), None)),
                        None => self.say(
                            // i18n: Options → Export / Import settings: Paste text found no text on the clipboard
                            crate::i18n::t("The clipboard holds no text. Copy the settings first."),
                            true,
                        ),
                    }
                }
            }
        }
        let done = self.pending.as_ref().map(|rx| rx.try_recv());
        match done {
            Some(Ok(Ok(review))) => {
                self.pending = None;
                if review.changes.is_empty() {
                    // i18n: Options → Export / Import settings: the imported settings are the same as these
                    self.say(
                        crate::i18n::t("These settings are already the same here."),
                        false,
                    );
                    return None;
                }
                return Some(review);
            }
            Some(Ok(Err(why))) => {
                self.pending = None;
                self.say(&why, true);
            }
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => self.pending = None,
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            None => {}
        }
        None
    }

    /// Whether a read or a review is under way.
    pub fn busy(&self) -> bool {
        self.pasting.is_some() || self.pending.is_some()
    }
}

// The four commands, the same on the desktop and the phone.
// i18n: button (and the phone's row): Options → Export / Import settings: saves the settings in a file
pub const EXPORT_FILE: &str = crate::i18n::mark("Export to a file...");
// i18n: button (and the phone's row): Options → Export / Import settings: puts the settings on the clipboard as text, to paste in a message
pub const COPY_TEXT: &str = crate::i18n::mark("Copy as text");
// i18n: button (and the phone's row): Options → Export / Import settings: reads settings from a file, then shows what they change
pub const IMPORT_FILE: &str = crate::i18n::mark("Import from a file...");
// i18n: button (and the phone's row): Options → Export / Import settings: reads settings copied as text from the clipboard, then shows what they change
pub const PASTE_TEXT: &str = crate::i18n::mark("Paste text");

/// Never included, said under the buttons (desktop and phone).
// i18n: Options → Export / Import settings (and the phone's page): what the exported settings never hold
pub const NEVER_INCLUDED: &str = crate::i18n::mark(
    "Never included: passwords and sign-ins (they stay in the system's keychain), the download list, and what belongs to this computer, such as window positions.",
);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn here() -> Here {
        Here {
            exists: |p| !p.to_string_lossy().contains("missing"),
            theme: |id| id == "classic" || id == "dark-blue",
        }
    }

    fn import(current: &Settings, text: &str) -> Review {
        review(current, &read(text).expect("read"), &here())
    }

    /// Export, then import into a fresh copy: every carried setting arrives, the review lists
    /// each one that differs from the defaults, and a second import changes nothing.
    #[test]
    fn a_round_trip_carries_every_setting() {
        let mut home = Settings {
            max_connections: 16,
            speed_limit_kb: 750,
            theme: "dark-blue".into(),
            language: Some("de".into()),
            auto_types: "ZIP RAR ISO".into(),
            category_dirs: vec![("Music".into(), "D:/Media/Music".into())],
            torrent_extra_trackers: vec!["udp://tracker.example.test:1337/announce".into()],
            regional: crate::regional::Regional {
                custom: true,
                clock24: true,
                ..Default::default()
            },
            ..Default::default()
        };
        home.site_rules.push(mdm_ipc::siterules::SiteRule {
            site: "*.example.test".into(),
            user_agent: "Agent/1".into(),
            ..Default::default()
        });
        let text = export(&home);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v[TAG], json!(FORMAT));
        assert_eq!(v["mdm_version"], json!(env!("CARGO_PKG_VERSION")));
        let work = Settings::default();
        let r = import(&work, &text);
        let keys: Vec<&str> = r.changes.iter().map(|c| c.key.as_str()).collect();
        for k in [
            "max_connections",
            "speed_limit_kb",
            "theme",
            "language",
            "auto_types",
            "category_dirs",
            "torrent_extra_trackers",
            "regional",
            "site_rules",
        ] {
            assert!(keys.contains(&k), "{k} in {keys:?}");
        }
        assert!(r.changes.iter().all(|c| c.note == Note::None));
        let s = &r.settings;
        assert_eq!(s.max_connections, 16);
        assert_eq!(s.speed_limit_kb, 750);
        assert_eq!(s.theme, "dark-blue");
        assert_eq!(s.language.as_deref(), Some("de"));
        assert_eq!(s.category_dirs, home.category_dirs);
        assert_eq!(s.site_rules, home.site_rules);
        assert_eq!(s.regional, home.regional);
        // The change reads as the person knows it.
        let c = r
            .changes
            .iter()
            .find(|c| c.key == "max_connections")
            .unwrap();
        assert_eq!((c.now.as_str(), c.new.as_str()), ("8", "16"));
        // Imported again: nothing to change.
        assert!(import(s, &text).changes.is_empty());
        // And the export of the result is the same text.
        assert_eq!(export(s), text);
    }

    /// Secrets, the download list's and the window's own state, histories: never written, and a
    /// hand-edited text that holds them never brings them in. The computer's own passwords stay.
    #[test]
    fn secrets_and_this_computers_state_stay_out() {
        let mut home = Settings {
            proxy_pass: "S3CRET-proxy".into(),
            proxy_host: "socks5://ann:S3CRET-inline@proxy.example.test".into(),
            proxy_user: "ann".into(),
            archive_passwords: "S3CRET-zip".into(),
            aria2_token: "S3CRET-aria2-token".into(),
            site_logins: vec![("a.test".into(), "me".into(), "S3CRET-login".into())],
            debrid_accounts: vec![crate::settings::DebridAccount {
                id: 1,
                user: "me".into(),
                secret: r#"{"kind":"token","token":"S3CRET-debrid"}"#.into(),
                ..Default::default()
            }],
            window: Some([10, 20, 900, 600]),
            window_maximized: true,
            url_history: vec!["https://a.test/S3CRET-history".into()],
            complete_snoozed_until: Some(5),
            update_checked: 77,
            ..Default::default()
        };
        home.site_rules.push(mdm_ipc::siterules::SiteRule {
            site: "*.example.test".into(),
            proxy: Some("127.0.0.1:3128".into()),
            proxy_user: "bob".into(),
            proxy_pass: "S3CRET-rule".into(),
            headers: vec![
                ("Authorization".into(), "Bearer S3CRET-header".into()),
                ("Cookie".into(), "sid=S3CRET-cookie".into()),
                ("X-Api-Key".into(), "S3CRET-key".into()),
                ("Accept-Language".into(), "de".into()),
            ],
            ..Default::default()
        });
        let text = export(&home);
        assert!(!text.contains("S3CRET"), "{text}");
        assert!(
            !text.contains("dpapi:") && !text.contains("keychain:"),
            "{text}"
        );
        let v: Value = serde_json::from_str(&text).unwrap();
        let s = v["settings"].as_object().unwrap();
        for (k, _) in LEFT_OUT {
            assert!(!s.contains_key(*k), "{k} exported");
        }
        assert_eq!(s["proxy_user"], json!("ann"));
        assert_eq!(
            s["site_rules"][0]["headers"],
            json!([["Accept-Language", "de"]])
        );
        assert_eq!(s["proxy_host"], json!("socks5://proxy.example.test"));
        // A text that holds them anyway (written by hand) changes none of them.
        let work = Settings {
            proxy_pass: "mine".into(),
            window: Some([1, 2, 3, 4]),
            ..Default::default()
        };
        let mut hand = v.clone();
        let o = hand["settings"].as_object_mut().unwrap();
        o.insert("proxy_pass".into(), json!("S3CRET-hand"));
        o.insert("window".into(), json!([5, 6, 7, 8]));
        o.insert(
            "site_logins".into(),
            json!([["b.test", "u", "S3CRET-hand"]]),
        );
        o.insert("brand_new_token".into(), json!("S3CRET-newer"));
        let r = import(&work, &hand.to_string());
        assert_eq!(r.settings.proxy_pass, "mine");
        assert_eq!(r.settings.window, Some([1, 2, 3, 4]));
        assert!(r.settings.site_logins.is_empty());
        assert!(!r.settings.extra.contains_key("brand_new_token"));
        for c in &r.changes {
            assert!(
                !c.new.contains("S3CRET") && !c.now.contains("S3CRET"),
                "{c:?}"
            );
        }
        // The same site rule keeps this computer's password and sign-in header for it.
        let mut work = Settings {
            site_rules: home.site_rules.clone(),
            ..Default::default()
        };
        work.site_rules[0].headers = vec![("Authorization".into(), "Bearer S3CRET-mine".into())];
        let r = import(&work, &text);
        let rule = &r.settings.site_rules[0];
        assert_eq!(rule.proxy_pass, "S3CRET-rule");
        assert_eq!(
            rule.headers,
            vec![
                ("Accept-Language".to_owned(), "de".to_owned()),
                ("Authorization".to_owned(), "Bearer S3CRET-mine".to_owned()),
            ]
        );
    }

    /// Every setting is walked (each field set, so even one only written when set shows): a key
    /// whose name looks like a secret's must be left out (LEFT_OUT) or said not to be one
    /// (NOT_SECRET). A new secret field can't slip into exports unnoticed.
    #[test]
    fn a_secret_like_setting_is_never_exported() {
        let mut s = Settings {
            complete_snoozed_until: Some(1),
            window_system: Some(crate::settings::WindowSystemPick::X11),
            interface_font: Some("font.ttf".into()),
            ..Default::default()
        };
        s.site_rules.push(mdm_ipc::siterules::SiteRule {
            site: "a.test".into(),
            proxy: Some("p.test:1".into()),
            proxy_user: "u".into(),
            proxy_pass: "p".into(),
            ..Default::default()
        });
        s.debrid_accounts.push(Default::default());
        s.custom_categories.push(crate::model::CustomCategory {
            id: 1,
            name: "N".into(),
            types: "X".into(),
            sites: String::new(),
            folder: Some("f".into()),
        });
        let every = crate::secrets::prepared(|| serde_json::to_value(&s).unwrap());
        let mut unlisted = Vec::new();
        fn walk(v: &Value, path: &str, out: &mut Vec<String>) {
            match v {
                Value::Object(o) => {
                    for (k, v) in o {
                        let p = if path.is_empty() {
                            k.clone()
                        } else {
                            format!("{path}.{k}")
                        };
                        if secret_like(k) {
                            out.push(p.clone());
                        }
                        walk(v, &p, out);
                    }
                }
                Value::Array(a) => a.iter().for_each(|v| walk(v, &format!("{path}[]"), out)),
                _ => {}
            }
        }
        walk(&every, "", &mut unlisted);
        let exported = Value::Object(exported_object(&s));
        let mut out = Vec::new();
        walk(&exported, "", &mut out);
        let allowed = |p: &str| NOT_SECRET.iter().any(|(k, _)| *k == p);
        let leaked: Vec<&String> = out.iter().filter(|p| !allowed(p)).collect();
        assert!(
            leaked.is_empty(),
            "secret-like settings exported: {leaked:?}; list them in settingsio::LEFT_OUT \
             (or NOT_SECRET with the reason), and strip nested ones in carried_object"
        );
        // Every secret-like top-level field is in one of the two lists.
        for p in unlisted.iter().filter(|p| !p.contains(['.', '['])) {
            assert!(
                LEFT_OUT.iter().any(|(k, _)| k == p) || allowed(p),
                "{p}: secret-like, in neither LEFT_OUT nor NOT_SECRET"
            );
        }
    }

    /// A text from an older MDM has fewer settings: the others stay as they are (not reset to
    /// defaults), and its old forms are read as the list file's are.
    #[test]
    fn an_older_versions_settings_change_only_what_they_have() {
        let work = Settings {
            max_connections: 12,
            video_panel_scale: 120,
            ..Default::default()
        };
        let old = json!({
            "mdm_settings": 1,
            "mdm_version": "0.2.3",
            "settings": {
                "max_connections": 4,
                "user_agent": mdm_engine::agent::IE11_USER_AGENT,
                "keep_private_downloads": false,
                "ftp_pasv": false,
            }
        });
        let r = import(&work, &old.to_string());
        assert!(!r.newer);
        assert_eq!(r.settings.max_connections, 4);
        assert_eq!(r.settings.video_panel_scale, 120, "not in the text: kept");
        // IE 11's agent was the old default: read as the automatic one, unchanged here.
        assert!(r.settings.user_agent.is_empty());
        let keys: Vec<&str> = r.changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["max_connections"]);
    }

    /// A newer MDM's text: what this version knows is read, an unknown key is kept (in the
    /// settings, written again by the next export), and a value of a kind it can't read is left
    /// out alone.
    #[test]
    fn a_newer_versions_unknown_keys_are_kept() {
        let newer = json!({
            "mdm_settings": 2,
            "mdm_version": "99.0.0",
            "settings": {
                "max_connections": 6,
                "future_switch": true,
                "future_list": ["a", "b"],
                "speed_limit_kb": "fast",
            }
        });
        let r = import(&Settings::default(), &newer.to_string());
        assert!(r.newer);
        assert_eq!(r.settings.max_connections, 6);
        assert_eq!(
            r.settings.speed_limit_kb,
            Settings::default().speed_limit_kb
        );
        assert_eq!(r.settings.extra.get("future_switch"), Some(&json!(true)));
        let note = |k: &str| {
            r.changes
                .iter()
                .find(|c| c.key == k)
                .map(|c| c.note.clone())
        };
        assert_eq!(note("future_switch"), Some(Note::Kept));
        assert_eq!(note("future_list"), Some(Note::Kept));
        assert_eq!(note("speed_limit_kb"), Some(Note::NotRead));
        assert_eq!(r.applied(), 3);
        // Kept through the list file and the next export.
        let disk: Settings =
            serde_json::from_str(&serde_json::to_string(&r.settings).unwrap()).unwrap();
        assert_eq!(disk.extra.get("future_list"), Some(&json!(["a", "b"])));
        assert!(export(&disk).contains("future_switch"));
        // The version's numbers decide, not its letters.
        assert!(newer_version("0.10.0", "0.9.9"));
        assert!(!newer_version("0.6.0-beta.1", "0.6.0"));
    }

    /// Anything else is refused with a reason: not a crash, never a half import.
    #[test]
    fn garbage_is_not_settings() {
        for text in ["", "   \n", "\u{feff}"] {
            assert_eq!(read(text), Err(Refused::Empty));
        }
        for text in [
            "hello",
            "https://example.test/file.zip",
            "{",
            "[1, 2]",
            r#"{"settings": {"max_connections": 4}}"#,
            r#"{"mdm_settings": "one", "settings": {}}"#,
            r#"{"mdm_settings": 0, "settings": {}}"#,
            r#"{"mdm_settings": 1, "settings": [1]}"#,
            r#"{"next_id": 1, "items": [], "settings": {}}"#,
        ] {
            assert_eq!(read(text), Err(Refused::NotSettings), "{text}");
        }
        // Pasted from a chat, with words and a code block around it: read.
        let text = format!(
            "here you go:\n```json\n{}```\nbye",
            export(&Settings {
                max_connections: 3,
                ..Default::default()
            })
        );
        let r = import(&Settings::default(), &text);
        assert_eq!(r.settings.max_connections, 3);
    }

    /// Folders, files and themes this computer doesn't have are flagged, and still applied.
    #[test]
    fn missing_paths_are_flagged() {
        let home = Settings {
            category_dirs: vec![
                ("Music".into(), "/home/ann/missing/Music".into()),
                ("Video".into(), "/srv/Video".into()),
            ],
            seven_zip_path: "/opt/missing/7zz".into(),
            interface_font: Some("/fonts/here.ttf".into()),
            sounds: [
                (true, "/sounds/missing.wav".into()),
                (false, String::new()),
                (false, String::new()),
                (false, String::new()),
            ],
            theme: "gone-theme".into(),
            ..Default::default()
        };
        let r = import(&Settings::default(), &export(&home));
        let note = |k: &str| {
            r.changes
                .iter()
                .find(|c| c.key == k)
                .map(|c| c.note.clone())
        };
        assert_eq!(
            note("category_dirs"),
            Some(Note::Missing(vec!["/home/ann/missing/Music".into()]))
        );
        assert_eq!(
            note("seven_zip_path"),
            Some(Note::Missing(vec!["/opt/missing/7zz".into()]))
        );
        assert_eq!(
            note("sounds"),
            Some(Note::Missing(vec!["/sounds/missing.wav".into()]))
        );
        assert_eq!(
            note("theme"),
            Some(Note::Missing(vec!["gone-theme".into()]))
        );
        assert_eq!(note("interface_font"), Some(Note::None));
        assert_eq!(r.settings.seven_zip_path, "/opt/missing/7zz");
        assert!(note_text(&Note::Missing(vec!["x".into()])).contains('x'));
    }
}
