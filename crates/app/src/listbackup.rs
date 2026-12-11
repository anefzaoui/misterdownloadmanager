//! The download list as one file (#2723): Tasks → Export → Download list backup... writes every
//! download (its address, folder, file name, category, queue, state and sizes), the queues, the
//! user's categories and the settings to a file; Tasks → Import → Download list backup... reads
//! one back, here or on another computer.
//!
//! ```json
//! { "mdm_list_backup": 1, "mdm_version": "0.6.0", "saved": "Dec 11 23:10:00 2026",
//!   "list_version": 2, "items": [...], "queues": [...], "categories": [...],
//!   "settings": { "mdm_settings": 1, ... } }
//! ```
//!
//! Never in it: a password, a sign-in or a token. The settings go as Options' own export writes
//! them (settingsio.rs: the keychain's secrets and what belongs to one computer left out), and
//! each download goes without a sign-in in its addresses or a header that carries one
//! ([`scrub_item`]). A download's "Use authorization" login and its browser's cookies are never
//! written anywhere (memory only, model.rs).
//!
//! An import only adds: the downloads not in the list yet (the same address saved to the same
//! file is the same download), each stopped and with an id of its own; the queues and
//! categories this list doesn't have, by name. Nothing in the list changes, a running download
//! least of all, and nothing is removed. The settings come in only when the person ticks
//! "Also import the settings", and then through Options' own import review, each change seen
//! before it is made. A backup from a newer MDM is read as far as this one understands it; one
//! it can't read at all says so.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::model::{Category, CustomCategory, Item, Status};
use crate::queue::Queue;
use crate::settings::Settings;

/// The format written now: `"mdm_list_backup": 1`. A file with a higher number is read as far as
/// it goes.
pub const FORMAT: u64 = 1;
/// The key that says a file is MDM's list backup, its format's number.
const TAG: &str = "mdm_list_backup";
/// The file's name proposed by Export.
pub const FILE_NAME: &str = "mdm-download-list.json";
/// The largest backup read: a list of 100 000 downloads with their logs is some 100 MB.
pub const MAX_BYTES: u64 = 512 << 20;

/// The file pickers' keys (`winui::start_pick`).
pub const PICK_EXPORT: &str = "app-export-list";
pub const PICK_IMPORT: &str = "app-import-list";

/// The download as a backup keeps it: no sign-in in any of its addresses (`https://me:pw@host`,
/// its own proxy's), and none of its own request headers that carry one (Cookie, Authorization).
fn scrub_item(v: &mut Value) {
    if let Some(own) = v.get_mut("own").and_then(Value::as_object_mut) {
        if let Some(Value::Array(headers)) = own.get_mut("headers") {
            headers.retain(|h| {
                !h.get(0)
                    .and_then(Value::as_str)
                    .is_some_and(crate::settingsio::secret_header)
            });
        }
        if let Some(proxy) = own.get_mut("proxy") {
            crate::settingsio::scrub_logins(proxy, true);
        }
    }
    crate::settingsio::scrub_logins(v, false);
}

/// The backup's text: `items` (those a private window added only when the list keeps them, as
/// the list file does), `queues`, and `settings` without a secret.
pub fn export(items: &[Item], queues: &[Queue], settings: &Settings) -> String {
    let keep_private = settings.keep_private_downloads;
    let rows: Vec<Value> = items
        .iter()
        .filter(|i| keep_private || !i.context.private)
        .filter_map(|i| {
            let mut v = serde_json::to_value(i).ok()?;
            // Running here; there it waits for its Start (its data stays on this computer).
            if i.status == Status::Downloading {
                v["status"] = serde_json::to_value(Status::Stopped).ok()?;
            }
            scrub_item(&mut v);
            Some(v)
        })
        .collect();
    let queues: Vec<Value> = queues
        .iter()
        .filter_map(|q| serde_json::to_value(q).ok())
        .collect();
    let categories: Vec<Value> = settings
        .custom_categories
        .iter()
        .filter_map(|c| serde_json::to_value(c).ok())
        .collect();
    let settings: Value =
        serde_json::from_str(&crate::settingsio::export(settings)).unwrap_or(Value::Null);
    let mut top = Map::new();
    top.insert(TAG.into(), Value::from(FORMAT));
    top.insert("mdm_version".into(), Value::from(env!("CARGO_PKG_VERSION")));
    top.insert("saved".into(), Value::from(crate::model::now_stamp()));
    top.insert("list_version".into(), Value::from(crate::store::VERSION));
    top.insert("items".into(), Value::Array(rows));
    top.insert("queues".into(), Value::Array(queues));
    top.insert("categories".into(), Value::Array(categories));
    top.insert("settings".into(), settings);
    let mut text = serde_json::to_string_pretty(&Value::Object(top)).unwrap_or_default();
    text.push('\n');
    text
}

/// A backup that was read ([`read`]).
pub struct Incoming {
    /// Its format's number.
    pub format: u64,
    /// The MDM that wrote it, as it says.
    pub version: Option<String>,
    pub items: Vec<Item>,
    pub queues: Vec<Queue>,
    pub categories: Vec<CustomCategory>,
    /// Its settings as Options' export writes them (a text for Options' import review); None
    /// when it has none.
    pub settings: Option<String>,
    /// Rows this MDM couldn't read (a newer MDM's): left out.
    pub unread: usize,
}

impl Incoming {
    /// Whether a newer MDM wrote it: a newer format, or a newer version.
    pub fn newer(&self) -> bool {
        self.format > FORMAT
            || self
                .version
                .as_deref()
                .is_some_and(|v| crate::settingsio::newer_version(v, env!("CARGO_PKG_VERSION")))
    }
}

/// Why a file isn't read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Nothing in it.
    Empty,
    /// Something else than MDM's list backup.
    NotBackup,
    /// Larger than a backup could be ([`MAX_BYTES`]).
    TooLarge,
    /// A newer MDM's, and none of its downloads reads here: that MDM's version, as it says.
    Newer(String),
}

impl Refused {
    /// What to tell the person.
    pub fn text(&self) -> String {
        match self {
            // i18n: Import download list: the file picked is empty
            Refused::Empty => crate::i18n::t("There is nothing to import: the file is empty.").into(),
            // i18n: Import download list: the file picked is something else than a download list saved with Tasks → Export → Download list backup...
            Refused::NotBackup => crate::i18n::t(
                "This file isn't a Mister Download Manager download list. Save one with Tasks → Export → Download list backup... in the other MDM.",
            )
            .into(),
            // i18n: Import download list: the file picked is far larger than a download list could be (over 512 MB)
            Refused::TooLarge => {
                crate::i18n::t("This file is too large to be a download list.").into()
            }
            Refused::Newer(version) => crate::i18n::fmt(
                // i18n: Import download list: the file was saved by a newer version of MDM whose list this one can't read; {version} = that version, like 0.9.0
                crate::i18n::t(
                    "This download list was saved by a newer Mister Download Manager ({version}), and this version can't read its downloads. Update MDM, then import it again.",
                ),
                &[("version", &crate::i18n::ltr(version))],
            ),
        }
    }
}

/// `text` read as a list backup.
pub fn read(text: &str) -> Result<Incoming, Refused> {
    if text.len() as u64 > MAX_BYTES {
        return Err(Refused::TooLarge);
    }
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(Refused::Empty);
    }
    let value: Value = serde_json::from_str(text).map_err(|_| Refused::NotBackup)?;
    let top = value.as_object().ok_or(Refused::NotBackup)?;
    let format = top
        .get(TAG)
        .and_then(Value::as_u64)
        .filter(|f| *f >= 1)
        .ok_or(Refused::NotBackup)?;
    let version = top
        .get("mdm_version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let list = |key: &str| -> &[Value] {
        top.get(key)
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };
    let rows = list("items");
    let mut unread = 0;
    let items: Vec<Item> = rows
        .iter()
        .filter_map(|v| {
            // A row that brings a sign-in by hand gets none in (the same scrub as Export's).
            let mut v = v.clone();
            scrub_item(&mut v);
            let read = serde_json::from_value::<Item>(v).ok();
            unread += usize::from(read.is_none());
            read
        })
        .collect();
    let incoming = Incoming {
        format,
        items,
        queues: list("queues")
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect(),
        categories: list("categories")
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect(),
        settings: top
            .get("settings")
            .filter(|s| s.is_object())
            .map(Value::to_string),
        unread,
        version,
    };
    if incoming.items.is_empty() && incoming.unread > 0 && incoming.newer() {
        return Err(Refused::Newer(
            incoming
                .version
                .clone()
                .unwrap_or_else(|| format.to_string()),
        ));
    }
    Ok(incoming)
}

/// The backup file at `path`, as text: no more than a backup could be and one byte, so a larger
/// file is said to be too large ([`read`]).
pub fn read_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The same download: the same address saved to the same file (a path's letters compared as the
/// system compares them: Windows' and macOS' file names ignore case).
fn key(i: &Item) -> (String, String) {
    let dest = i.dest.to_string_lossy().replace('\\', "/");
    let dest = if cfg!(any(windows, target_os = "macos")) {
        dest.to_lowercase()
    } else {
        dest
    };
    (i.url.as_str().to_owned(), dest)
}

/// Row `i` as written and read back: every saved field, nothing of the memory-only ones.
fn copy(i: &Item) -> Option<Item> {
    serde_json::to_value(i)
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
}

/// What an import does to the list now.
#[derive(Default)]
pub struct Plan {
    /// The downloads added, each with its new id.
    pub add: Vec<Item>,
    /// The backup's downloads already in the list (or twice in the backup): left as they are.
    pub same: usize,
    /// The queues after the import: those here, a queue of the same name with the backup's
    /// downloads added at its end, then the backup's other queues.
    pub queues: Vec<Queue>,
    /// How many queues are new.
    pub new_queues: usize,
    /// The user's categories after the import: those here, then the backup's other ones (by
    /// name).
    pub categories: Vec<CustomCategory>,
    /// How many categories are new.
    pub new_categories: usize,
    /// The next id after them.
    pub next_id: u64,
}

/// What importing `incoming` into the list now (`items`, `queues`, `categories`, the next free
/// id `next_id`) adds. Nothing there changes but by addition.
pub fn plan(
    incoming: &Incoming,
    items: &[Item],
    queues: &[Queue],
    categories: &[CustomCategory],
    next_id: u64,
) -> Plan {
    // The categories: the backup's by name to this list's, each one this list lacks added with
    // an id free here.
    let mut cats = categories.to_vec();
    let mut new_categories = 0;
    let mut cat_of: HashMap<u32, u32> = HashMap::new();
    for c in &incoming.categories {
        let name = c.name.trim().to_lowercase();
        let here = cats
            .iter()
            .find(|h| h.name.trim().to_lowercase() == name)
            .map(|h| h.id);
        let id = here.unwrap_or_else(|| {
            // Its own id when that is free here (its Save to folder is kept by it), else a new one.
            let free = c.id > 0 && cats.iter().all(|h| h.id != c.id);
            let id = if free {
                c.id
            } else {
                cats.iter().map(|h| h.id + 1).max().unwrap_or(1)
            };
            cats.push(CustomCategory { id, ..c.clone() });
            new_categories += 1;
            id
        });
        cat_of.insert(c.id, id);
    }
    // The downloads: those not here yet, each with a new id.
    let mut seen: HashSet<(String, String)> = items.iter().map(key).collect();
    let mut next = next_id.max(items.iter().map(|i| i.id + 1).max().unwrap_or(1));
    let mut id_of: HashMap<u64, u64> = HashMap::new();
    let mut add = Vec::new();
    let mut same = 0;
    for i in &incoming.items {
        if !seen.insert(key(i)) {
            same += 1;
            continue;
        }
        // A copy of the row as the file has it (a list's row is never cloned in memory: its
        // running state is its own).
        let Some(mut i) = copy(i) else {
            continue;
        };
        id_of.insert(i.id, next);
        i.id = next;
        next += 1;
        if i.status == Status::Downloading {
            i.status = Status::Stopped;
        }
        // Another list's: its summary group and its aria2 GID are that list's numbers.
        i.group = None;
        i.aria2 = None;
        if let Category::Custom(c) = i.category {
            i.category = cat_of
                .get(&c)
                .map_or(Category::General, |c| Category::Custom(*c));
        }
        add.push(i);
    }
    // The queues: the backup's downloads that were added, in their queue's order.
    let mut qs = queues.to_vec();
    let mut new_queues = 0;
    for q in &incoming.queues {
        let members: Vec<u64> = q
            .items
            .iter()
            .filter_map(|id| id_of.get(id).copied())
            .collect();
        match qs.iter_mut().find(|h| h.name == q.name) {
            Some(here) => here.items.extend(members),
            None => {
                qs.push(Queue {
                    items: members,
                    running: false,
                    ..q.clone()
                });
                new_queues += 1;
            }
        }
    }
    Plan {
        add,
        same,
        queues: qs,
        new_queues,
        categories: cats,
        new_categories,
        next_id: next,
    }
}

/// A backup being written or read beside the window's thread.
#[derive(Default)]
pub struct Work {
    saving: Option<std::sync::mpsc::Receiver<(PathBuf, usize, std::io::Result<()>)>>,
    reading: Option<std::sync::mpsc::Receiver<(PathBuf, Result<Incoming, String>)>>,
}

/// What came of a write or a read.
pub enum Done {
    /// Written to the file: how many downloads, or why it couldn't be.
    Saved(PathBuf, usize, std::io::Result<()>),
    /// Read from the file: the backup, or why it isn't one.
    Read(PathBuf, Result<Incoming, String>),
}

impl Work {
    /// Export, the file chosen: the list written there beside the window's thread (a large list
    /// on a slow drive takes its time).
    pub fn save(
        &mut self,
        ctx: &egui::Context,
        path: PathBuf,
        items: &[Item],
        queues: &[Queue],
        settings: &Settings,
    ) {
        let text = export(items, queues, settings);
        let n = items
            .iter()
            .filter(|i| settings.keep_private_downloads || !i.context.private)
            .count();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        crate::launch::spawn("list backup", move || {
            let r = std::fs::write(&path, text);
            let _ = tx.send((path, n, r));
            ctx.request_repaint();
        });
        self.saving = Some(rx);
    }

    /// Import, the file chosen: read beside the window's thread.
    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        crate::launch::spawn("list backup", move || {
            let out = read_file(&path)
                .map_err(|e| {
                    crate::i18n::fmt(
                        // i18n: Import download list couldn't open or read the file picked; {error} is the system's reason
                        crate::i18n::t("The file could not be read: {error}"),
                        &[("error", &e.to_string())],
                    )
                })
                .and_then(|t| read(&t).map_err(|r| r.text()));
            let _ = tx.send((path, out));
            ctx.request_repaint();
        });
        self.reading = Some(rx);
    }

    /// What finished since the last frame.
    pub fn poll(&mut self) -> Vec<Done> {
        let mut out = Vec::new();
        if let Some(rx) = &self.saving
            && let Ok((p, n, r)) = rx.try_recv()
        {
            self.saving = None;
            out.push(Done::Saved(p, n, r));
        }
        if let Some(rx) = &self.reading
            && let Ok((p, r)) = rx.try_recv()
        {
            self.reading = None;
            out.push(Done::Read(p, r));
        }
        out
    }
}

/// The Import download list window: what the file holds and what the import adds, "Also import
/// the settings", Import and Cancel.
pub struct ImportWindow {
    pub file: PathBuf,
    pub incoming: Incoming,
    /// What Import adds, as worked out when the file was read (worked out again at Import, with
    /// the list as it is then).
    pub plan: Plan,
    /// "Also import the settings": off until the person ticks it.
    pub settings: bool,
}

/// What the window's buttons did.
pub enum Answer {
    /// Import, with the settings or not.
    Import {
        settings: bool,
    },
    Cancel,
}

impl ImportWindow {
    pub fn new(file: PathBuf, incoming: Incoming, plan: Plan) -> Self {
        ImportWindow {
            file,
            incoming,
            plan,
            settings: false,
        }
    }

    /// The window's lines: what the file is, then what Import does with `plan`.
    pub fn lines(&self, plan: &Plan) -> Vec<String> {
        use crate::i18n::{fmt, isolate, ltr, t, tn};
        let name = self
            .file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let total = self.incoming.items.len() as u64;
        let holds = tn(
            total,
            // i18n: Import download list: what the file holds; {file} = its name; {version} = the MDM that saved it (like 0.6.0); {n} = how many downloads
            "{file} was saved by Mister Download Manager {version} and holds {n} download.",
            "{file} was saved by Mister Download Manager {version} and holds {n} downloads.",
        );
        let mut out = vec![fmt(
            &holds,
            &[
                ("file", &isolate(&name)),
                (
                    "version",
                    &ltr(self.incoming.version.as_deref().unwrap_or("?")),
                ),
            ],
        )];
        if plan.add.is_empty() {
            // i18n: Import download list: every download of the file is in the list already (same address, same file), so there is nothing to add
            out.push(t("Every download in this file is in your list already.").into());
        } else {
            out.push(tn(
                plan.add.len() as u64,
                // i18n: Import download list: how many downloads Import adds to the list; the unfinished ones wait until the user or their queue starts them
                "Import adds {n} download to the list. If it is unfinished it waits until you or its queue start it.",
                "Import adds {n} downloads to the list. The unfinished ones wait until you or their queue start them.",
            ));
        }
        if plan.same > 0 && !plan.add.is_empty() {
            out.push(tn(
                plan.same as u64,
                // i18n: Import download list: downloads of the file that are already in the list (same address, same file): not added again
                "{n} download is in the list already and stays as it is.",
                "{n} downloads are in the list already and stay as they are.",
            ));
        }
        if plan.new_queues + plan.new_categories > 0 {
            out.push(fmt(
                // i18n: Import download list: the queues and categories Import adds; {queues} and {categories} are counts
                t("New queues: {queues}. New categories: {categories}."),
                &[
                    ("queues", &crate::i18n::integer(plan.new_queues as u64)),
                    (
                        "categories",
                        &crate::i18n::integer(plan.new_categories as u64),
                    ),
                ],
            ));
        }
        if self.incoming.unread > 0 {
            out.push(tn(
                self.incoming.unread as u64,
                // i18n: Import download list: rows of a newer MDM's list this version can't read: left out
                "{n} download was saved by a newer MDM in a way this version can't read: it is left out.",
                "{n} downloads were saved by a newer MDM in a way this version can't read: they are left out.",
            ));
        }
        // i18n: Import download list: what an import never does
        out.push(t("Nothing in your list is changed or removed. Passwords and sign-ins are never in the file.").into());
        out
    }

    /// The window over the main one.
    pub fn show(&mut self, ctx: &egui::Context) -> crate::dialogs::Outcome<Answer> {
        use crate::dialogs::{Outcome, grow_extra, grow_to, question};
        use crate::winui::{self, ButtonKind, r};
        const W: f32 = 460.0;
        const ID: &str = "list-import";
        let plan = &self.plan;
        let text = self.lines(plan).join("\n\n");
        let extra = grow_extra(ctx, ID);
        let has_settings = self.incoming.settings.is_some();
        let ticked = &mut self.settings;
        let can_add = !plan.add.is_empty() || plan.new_queues + plan.new_categories > 0;
        question(
            ctx,
            ID,
            // i18n: title of the window that shows what a download list file holds before it is imported
            crate::i18n::mark("Import download list"),
            [W, 100.0 + extra],
            false,
            winui::BG(),
            |ui, o| {
                let p = ui.painter().clone();
                let lines = winui::paragraph(
                    &p,
                    o.x + 12.0,
                    o.y + 22.0,
                    &text,
                    winui::TEXT(),
                    o.x + W - 12.0,
                    13.0,
                );
                grow_to(ui.ctx(), ID, lines, 1);
                let o = o + egui::vec2(0.0, extra);
                // i18n: Import download list: tick to bring the file's settings too; Options' import review then shows each change before it is made
                let caption = crate::i18n::mark(
                    "Also import the settings (you see each change before it is made)",
                );
                winui::checkbox(
                    ui,
                    o + egui::vec2(12.0, 40.0),
                    ticked,
                    caption,
                    has_settings,
                );
                // i18n: button of the Import download list window: adds the file's downloads to the list
                let import = crate::i18n::mark("Import");
                let row = [(import, 80.0), ("Cancel", 80.0)];
                let at = winui::buttons_to_right(&p, W - 12.0, 8.0, &row, 200.0);
                let mut out = Outcome::Open;
                for (k, ((label, _), (x, bw))) in row.iter().zip(at).enumerate() {
                    let kind = match (k, can_add || *ticked) {
                        (0, true) => ButtonKind::Default,
                        (0, false) => ButtonKind::Disabled,
                        _ => ButtonKind::Normal,
                    };
                    if winui::button(ui, r(o, x, 68.0, bw, 23.0), label, kind, false, None)
                        .clicked()
                    {
                        out = if k == 0 {
                            Outcome::Done(Answer::Import { settings: *ticked })
                        } else {
                            Outcome::Done(Answer::Cancel)
                        };
                    }
                }
                if matches!(out, Outcome::Open) && (can_add || *ticked) && winui::enter_pressed(ui)
                {
                    out = Outcome::Done(Answer::Import { settings: *ticked });
                }
                if winui::escape_pressed(ui) {
                    out = Outcome::Closed;
                }
                out
            },
        )
    }
}

/// What the notice says once a backup was saved.
pub fn saved_text(path: &Path, n: usize) -> String {
    let saved = crate::i18n::tn(
        n as u64,
        // i18n: Export download list saved the file; {n} = how many downloads; {file} = the file's name
        "{n} download saved to {file}, with the queues, categories and settings (no passwords or sign-ins).",
        "{n} downloads saved to {file}, with the queues, categories and settings (no passwords or sign-ins).",
    );
    crate::i18n::fmt(
        &saved,
        // Its name, as Options' settings export says it: the person chose its place just now.
        &[(
            "file",
            &crate::i18n::isolate(
                &path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
        )],
    )
}

/// What the notice says once an import added `added` downloads (`same` were there already).
pub fn imported_text(added: usize, same: usize) -> String {
    let mut text = crate::i18n::tn(
        added as u64,
        // i18n: Import download list is done: how many downloads were added to the list
        "{n} download added to the list.",
        "{n} downloads added to the list.",
    );
    if same > 0 {
        text.push(' ');
        text.push_str(&crate::i18n::tn(
            same as u64,
            // i18n: Import download list is done: how many of the file's downloads were in the list already (not added twice)
            "{n} was in the list already.",
            "{n} were in the list already.",
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::Queue;

    /// What every made-up sign-in here holds: none may be found in a backup.
    const FAKE: &str = "S3CRET";

    /// `scheme://user:<made-up password>@rest`.
    fn signed_in(scheme: &str, user: &str, what: &str, rest: &str) -> String {
        [scheme, "://", user, ":", FAKE, "-", what, "@", rest].concat()
    }

    fn row(id: u64, url: &str, dest: &str, status: Status) -> Item {
        let mut i = Item::new(
            id,
            url::Url::parse(url).unwrap(),
            PathBuf::from(dest),
            Category::General,
        );
        i.status = status;
        i.size = Some(1000 + id);
        i.downloaded = if status == Status::Complete {
            1000 + id
        } else {
            id * 10
        };
        i
    }

    /// A list with a download in every state, the user's categories, queues, settings and every
    /// kind of sign-in MDM keeps.
    fn home() -> (Vec<Item>, Vec<Queue>, Settings) {
        let mut items = vec![
            row(
                1,
                "https://files.example.test/queued.zip",
                "/dl/queued.zip",
                Status::Queued,
            ),
            row(
                2,
                "https://files.example.test/running.iso",
                "/dl/running.iso",
                Status::Downloading,
            ),
            row(
                3,
                "https://files.example.test/stopped.mkv",
                "/dl/Video/stopped.mkv",
                Status::Stopped,
            ),
            row(
                4,
                "https://files.example.test/done.pdf",
                "/dl/Documents/done.pdf",
                Status::Complete,
            ),
            row(
                5,
                "https://files.example.test/failed.exe",
                "/dl/failed.exe",
                Status::Error,
            ),
        ];
        items[0].category = Category::Custom(7);
        items[1].description = "an image".into();
        items[4].error = Some("HTTP 404".into());
        // Sign-ins a download may carry: in its address, its own proxy and headers; and those
        // kept in memory only (Use authorization, the browser's cookies).
        let mut signed = row(
            6,
            &signed_in("https", "ann", "url", "files.example.test/signed.bin"),
            "/dl/signed.bin",
            Status::Stopped,
        );
        signed.own.proxy = Some(signed_in("http", "bob", "ownproxy", "127.0.0.1:3128"));
        signed.own.headers = vec![
            ("Authorization".into(), "Bearer S3CRET-header".into()),
            ("Cookie".into(), "sid=S3CRET-cookie".into()),
            ("Accept-Language".into(), "de".into()),
        ];
        signed.login = Some(("ann".into(), "S3CRET-login".into()));
        signed.context.cookies = Some("sid=S3CRET-browser".into());
        signed.referer = Some(signed_in("https", "ann", "referer", "pages.example.test/"));
        items.push(signed);
        let mut main = Queue::new("Main download queue", false);
        main.items = vec![1, 3];
        let mut night = Queue::new("Night", false);
        night.files_at_once = 2;
        night.items = vec![5, 6];
        let settings = Settings {
            max_connections: 12,
            proxy_pass: "S3CRET-proxy".into(),
            aria2_token: "S3CRET-aria2".into(),
            archive_passwords: "S3CRET-zip".into(),
            site_logins: vec![("a.test".into(), "me".into(), "S3CRET-site".into())],
            debrid_accounts: vec![crate::settings::DebridAccount {
                id: 1,
                user: "me".into(),
                secret: serde_json::json!({"kind": "token", "token": format!("{FAKE}-debrid")})
                    .to_string(),
                ..Default::default()
            }],
            custom_categories: vec![CustomCategory {
                id: 7,
                name: "Books".into(),
                types: "EPUB PDF".into(),
                sites: String::new(),
                folder: Some("/dl/Books".into()),
            }],
            ..Default::default()
        };
        (items, vec![main, night], settings)
    }

    fn incoming() -> Incoming {
        let (items, queues, settings) = home();
        read(&export(&items, &queues, &settings)).unwrap()
    }

    #[test]
    fn no_secret_or_keychain_reference_is_ever_in_the_file() {
        let (items, queues, mut settings) = home();
        let text = export(&items, &queues, &settings);
        assert!(!text.contains("S3CRET"), "{text}");
        // A secret the keychain couldn't open stays a reference in memory: never written.
        settings.proxy_pass = format!("{}{}/proxy", crate::secrets::REF, crate::secrets::SERVICE);
        let text = export(&items, &queues, &settings);
        assert!(!text.contains(crate::secrets::REF), "{text}");
        assert!(!text.contains("dpapi:"), "{text}");
        // What stays: the address without its sign-in, the header that isn't one.
        assert!(text.contains("https://files.example.test/signed.bin"));
        assert!(text.contains("Accept-Language"));
        // A file written by hand with sign-ins brings none in.
        let hand = text.replace(
            "https://files.example.test/signed.bin",
            &signed_in("https", "eve", "hand", "files.example.test/signed.bin"),
        );
        let back = read(&hand).unwrap();
        let signed = back.items.iter().find(|i| i.id == 6).unwrap();
        assert_eq!(signed.url.password(), None);
        assert!(signed.login.is_none() && signed.context.cookies.is_none());
    }

    #[test]
    fn every_row_comes_back_intact_into_an_empty_list() {
        let (items, _, settings) = home();
        let inc = incoming();
        assert_eq!(inc.items.len(), items.len());
        assert_eq!(inc.unread, 0);
        assert!(!inc.newer());
        let plan = plan(&inc, &[], &[], &[], 1);
        assert_eq!((plan.add.len(), plan.same), (items.len(), 0));
        for (a, b) in items.iter().zip(&plan.add) {
            assert_eq!(a.file_name, b.file_name);
            assert_eq!(a.dest, b.dest);
            assert_eq!(a.size, b.size);
            assert_eq!(a.downloaded, b.downloaded);
            assert_eq!(a.description, b.description);
            assert_eq!(a.error, b.error);
            // A running download comes in stopped; every other state as it was.
            let want = if a.status == Status::Downloading {
                Status::Stopped
            } else {
                a.status
            };
            assert_eq!(b.status, want, "{}", a.file_name);
        }
        // Addresses without sign-ins, else the same.
        assert_eq!(plan.add[0].url, items[0].url);
        assert_eq!(
            plan.add[5].url.as_str(),
            "https://files.example.test/signed.bin"
        );
        // The category by name, the queues with their downloads.
        assert_eq!(plan.categories, settings.custom_categories);
        assert_eq!(plan.add[0].category, Category::Custom(7));
        assert_eq!(plan.queues.len(), 2);
        assert_eq!(plan.queues[1].name, "Night");
        assert_eq!(plan.queues[1].files_at_once, 2);
        let ids: Vec<u64> = plan.add.iter().map(|i| i.id).collect();
        assert_eq!(plan.queues[0].items, vec![ids[0], ids[2]]);
        assert_eq!(plan.queues[1].items, vec![ids[4], ids[5]]);
        assert_eq!(plan.next_id, ids[5] + 1);
        // The settings: Options' own export, read by its import.
        let s = crate::settingsio::read(inc.settings.as_deref().unwrap()).unwrap();
        assert_eq!(s.values["max_connections"], serde_json::json!(12));
        assert!(!s.values.contains_key("proxy_pass"));
    }

    #[test]
    fn a_non_empty_list_gets_only_what_it_lacks_and_nothing_changes() {
        let inc = incoming();
        // Here: the running download already (running here too), another download, a queue of
        // the same name, a category named alike with another id.
        let mut here_running = row(
            40,
            "https://files.example.test/running.iso",
            "/dl/running.iso",
            Status::Downloading,
        );
        here_running.downloaded = 777;
        let other = row(
            41,
            "https://other.example.test/x.zip",
            "/dl/x.zip",
            Status::Complete,
        );
        let before = vec![copy(&here_running).unwrap(), other];
        let mut night = Queue::new("Night", false);
        night.items = vec![41];
        let books = CustomCategory {
            id: 3,
            name: "books".into(),
            types: "EPUB".into(),
            sites: String::new(),
            folder: None,
        };
        let plan = plan(&inc, &before, &[night], std::slice::from_ref(&books), 42);
        // The running one isn't added again, nor touched (the plan only adds).
        assert_eq!(plan.same, 1);
        assert_eq!(plan.add.len(), inc.items.len() - 1);
        assert!(
            plan.add
                .iter()
                .all(|i| i.url.as_str() != here_running.url.as_str())
        );
        assert!(plan.add.iter().all(|i| i.id >= 42));
        // Night keeps its own download first, then the backup's; Main is new.
        assert_eq!(plan.queues[0].name, "Night");
        assert_eq!(plan.queues[0].items[0], 41);
        assert_eq!(plan.queues[0].items.len(), 3);
        assert_eq!(plan.new_queues, 1);
        // "Books" is the category here (by name, any case): no second one.
        assert_eq!(plan.categories, vec![books]);
        assert_eq!(plan.new_categories, 0);
        let queued = plan
            .add
            .iter()
            .find(|i| i.file_name == "queued.zip")
            .unwrap();
        assert_eq!(queued.category, Category::Custom(3));
        // Imported twice: nothing more.
        let mut after: Vec<Item> = before.iter().filter_map(copy).collect();
        after.extend(plan.add.iter().filter_map(copy));
        let again = super::plan(&inc, &after, &plan.queues, &plan.categories, plan.next_id);
        assert!(again.add.is_empty());
        assert_eq!(again.same, inc.items.len());
        assert_eq!(again.queues, plan.queues);
    }

    #[test]
    fn a_newer_mdms_list_imports_what_it_can_or_says_why_not() {
        let (items, queues, settings) = home();
        let mut v: Value = serde_json::from_str(&export(&items, &queues, &settings)).unwrap();
        v[TAG] = Value::from(FORMAT + 1);
        v["mdm_version"] = Value::from("99.0.0");
        // A field this version doesn't know is fine; a row whose shape changed is left out.
        v["items"][0]["brand_new_field"] = Value::from(true);
        v["items"][1]["status"] = Value::from("Paused-in-a-new-way");
        let inc = read(&v.to_string()).unwrap();
        assert!(inc.newer());
        assert_eq!((inc.items.len(), inc.unread), (items.len() - 1, 1));
        // None of its rows reads: said, with its version.
        for r in v["items"].as_array_mut().unwrap() {
            r["status"] = Value::from("Paused-in-a-new-way");
        }
        assert_eq!(
            read(&v.to_string()).err().unwrap(),
            Refused::Newer("99.0.0".into())
        );
    }

    #[test]
    fn other_files_are_refused_with_a_reason() {
        assert_eq!(read("").err().unwrap(), Refused::Empty);
        assert_eq!(
            read("https://a.test/x.zip").err().unwrap(),
            Refused::NotBackup
        );
        // Options' settings export isn't a list.
        let s = crate::settingsio::export(&Settings::default());
        assert_eq!(read(&s).err().unwrap(), Refused::NotBackup);
        // A list file itself (downloads.json) isn't one either.
        assert_eq!(
            read(r#"{"version":2,"next_id":1,"items":[]}"#)
                .err()
                .unwrap(),
            Refused::NotBackup
        );
    }

    #[test]
    fn the_imported_list_saves_and_loads_as_any_list() {
        let inc = incoming();
        let plan = plan(&inc, &[], &[], &[], 1);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("downloads.json");
        let settings = Settings {
            custom_categories: plan.categories.clone(),
            ..Default::default()
        };
        crate::store::save_to(
            &p,
            plan.next_id,
            &plan.add,
            &crate::list::ListState::default().layout(),
            &settings,
            &plan.queues,
        )
        .unwrap();
        let empty = crate::store::Loaded {
            next_id: 1,
            items: Vec::new(),
            columns: None,
            settings: Settings::default(),
            queues: Vec::new(),
        };
        let back = crate::store::load_from(&p, empty);
        assert_eq!(back.items.len(), plan.add.len());
        for (a, b) in plan.add.iter().zip(&back.items) {
            assert_eq!(
                (&a.url, &a.dest, a.status, a.size),
                (&b.url, &b.dest, b.status, b.size)
            );
        }
        assert_eq!(back.queues, plan.queues);
        assert_eq!(back.next_id, plan.next_id);
    }
}
