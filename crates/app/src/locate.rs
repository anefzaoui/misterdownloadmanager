//! Locate file... (#3474): a finished download whose file was moved outside MDM finds it again.
//!
//! The person points at the file (a torrent's or a gallery's folder; one folder for several
//! downloads selected together). What was picked is looked at beside the window:
//!
//! - The same size and type (a torrent: its files, in their sizes): the download follows it.
//!   Anything else asks first, with **No** as the default.
//! - Then the list's other missing files are looked for the same way on: what moved from
//!   `D:\Downloads\Video` to `E:\Old\Video` says that `D:\Downloads` went to `E:\Old`. Only
//!   files with their own name and size are taken there, so nothing is asked about them.
//!
//! Only the list changes: no file is written, moved or deleted, and a torrent's files stay
//! apart from those MDM may delete until it has checked them at their new place.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use mdm_engine::docs;

use super::*;
use crate::dialogs::{grow_extra, grow_to, question};
use crate::winui::{ButtonKind, r};

/// The system dialog's key ([`winui::start_pick`]).
const PICK: &str = "app-locate";

/// The question's window.
const ASK: &str = "locate-other-file";

/// What a finished download's place should hold.
#[derive(Clone, Debug)]
enum Holds {
    File,
    /// A torrent's folder: its chosen files (None: all), as its kept .torrent lists them.
    Torrent {
        hash: String,
        files: Option<Vec<usize>>,
    },
    /// A folder MDM wrote these files in (relative to it; none: not known, an older gallery).
    Folder(Vec<PathBuf>),
}

/// A finished download to find.
#[derive(Clone, Debug)]
struct Want {
    id: u64,
    from: PathBuf,
    size: Option<u64>,
    holds: Holds,
    /// A folder that goes whole with Remove with files (a debrid service's files): one that
    /// holds other things too is asked about.
    whole: bool,
}

impl Want {
    fn of(i: &Item) -> Want {
        let written: Vec<PathBuf> = (i.written_files.iter().flatten())
            .filter_map(|p| p.strip_prefix(&i.dest).ok())
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_owned)
            .collect();
        let holds = match &i.torrent {
            Some(t) if t.folder == i.dest => Holds::Torrent {
                hash: t.hash.clone(),
                files: t.files.clone(),
            },
            _ if i.gallery.is_some() || i.zip.is_some() || !written.is_empty() => {
                Holds::Folder(written)
            }
            _ => Holds::File,
        };
        Want {
            id: i.id,
            from: i.dest.clone(),
            size: i.size,
            holds,
            whole: i.remote.is_some(),
        }
    }

    fn folder(&self) -> bool {
        !matches!(self.holds, Holds::File)
    }
}

/// How what is at a place differs from what the download saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Unlike {
    /// Its size as it finished, and this one's.
    size: Option<(u64, u64)>,
    /// Another type (extension).
    kind: bool,
    /// A folder: how many of the files are there in their size, of how many.
    files: Option<(usize, usize)>,
    /// A folder that would be deleted whole with the download ([`Want::whole`]) holds others'
    /// files too.
    mixed: bool,
    /// A folder, not a file.
    folder: bool,
}

/// What a place holds for a download ([`Want::at`]).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Seen {
    /// No file there (or a folder for a file, or the other way round).
    Nothing,
    Same,
    Other(Unlike),
}

fn extension(p: &Path) -> Option<String> {
    p.extension().map(|e| e.to_string_lossy().to_lowercase())
}

impl Want {
    /// What is at `at` for this download. Looks at the disk: never on the window's thread.
    fn at(&self, at: &Path) -> Seen {
        if docs::is_dir(at) != self.folder() || !docs::exists(at) {
            return Seen::Nothing;
        }
        match &self.holds {
            Holds::File => {
                let Ok(now) = docs::len(at) else {
                    return Seen::Nothing;
                };
                let other = Unlike {
                    size: self.size.filter(|was| *was != now).map(|was| (was, now)),
                    kind: extension(&self.from) != extension(at),
                    ..Default::default()
                };
                if other == Unlike::default() {
                    Seen::Same
                } else {
                    Seen::Other(other)
                }
            }
            Holds::Torrent { hash, files } => match torrent_files(hash, files.as_deref()) {
                Some(list) if !list.is_empty() => Self::counted(
                    list.iter()
                        .filter(|(p, size)| docs::len(&at.join(p)).is_ok_and(|n| n == *size))
                        .count(),
                    list.len(),
                ),
                _ => self.by_name(at),
            },
            Holds::Folder(list) if !list.is_empty() => {
                let seen = Self::counted(
                    list.iter().filter(|p| docs::exists(&at.join(p))).count(),
                    list.len(),
                );
                let ours: Vec<PathBuf> = list.iter().map(|p| at.join(p)).collect();
                if !self.whole
                    || seen == Seen::Nothing
                    || !crate::deferred_rename::folder_has_untracked_files(at, &ours)
                {
                    return seen;
                }
                let other = match seen {
                    Seen::Other(u) => u,
                    _ => Unlike::default(),
                };
                Seen::Other(Unlike {
                    mixed: true,
                    folder: true,
                    ..other
                })
            }
            Holds::Folder(_) => self.by_name(at),
        }
    }

    fn counted(have: usize, of: usize) -> Seen {
        if have == of {
            Seen::Same
        } else if have == 0 {
            // None of them: another folder altogether.
            Seen::Nothing
        } else {
            Seen::Other(Unlike {
                files: Some((have, of)),
                folder: true,
                ..Default::default()
            })
        }
    }

    /// A folder whose files aren't known: the same when it has its name.
    fn by_name(&self, at: &Path) -> Seen {
        if at.file_name() == self.from.file_name() {
            Seen::Same
        } else {
            Seen::Other(Unlike {
                folder: true,
                mixed: self.whole,
                ..Default::default()
            })
        }
    }

    /// Where the download is for the pick `picked`: that very place, or, a folder, the
    /// download's own place in it, as deep as its last folders (`Video/film.mkv` in the folder
    /// picked). One like it first, else the first that isn't.
    fn near(&self, picked: &Path) -> Option<(PathBuf, Seen)> {
        let mut places = Vec::new();
        if self.folder() || !docs::is_dir(picked) {
            places.push(picked.to_owned());
        }
        let parts: Vec<_> = (self.from.components())
            .filter(|c| matches!(c, std::path::Component::Normal(_)))
            .collect();
        for deep in 1..=parts.len().min(4) {
            places.push(picked.join(parts[parts.len() - deep..].iter().collect::<PathBuf>()));
        }
        let mut other: Option<(PathBuf, Seen)> = None;
        for at in places {
            match self.at(&at) {
                Seen::Same => return Some((at, Seen::Same)),
                seen @ Seen::Other(_) => {
                    // Of two folders with some of the files, the one with more.
                    let have = |s: &Seen| match s {
                        Seen::Other(u) => u.files.map_or(0, |(have, _)| have),
                        _ => 0,
                    };
                    if other.as_ref().is_none_or(|(_, o)| have(&seen) > have(o)) {
                        other = Some((at, seen));
                    }
                }
                Seen::Nothing => {}
            }
        }
        other
    }
}

/// The files torrent `hash` was to save, with their sizes, at the names they have now. None when
/// its kept .torrent can't be read.
fn torrent_files(hash: &str, chosen: Option<&[usize]>) -> Option<Vec<(PathBuf, u64)>> {
    crate::torrent_rename::ensure_loaded();
    let bytes = std::fs::read(crate::torrents::torrent_file(hash)?).ok()?;
    let list = mdm_torrent::files_from_bytes(&bytes).ok()?;
    Some(
        list.into_iter()
            .enumerate()
            .filter(|(i, f)| !f.padding && chosen.is_none_or(|c| c.contains(i)))
            .map(|(_, f)| (f.path, f.size))
            .collect(),
    )
}

/// The folders a move went between: `old` was found at `new`, and the last folders the two have
/// in common moved along (`D:\Downloads\Video\a.mkv` at `E:\Old\Video\a.mkv`: `D:\Downloads`
/// went to `E:\Old`).
fn roots(old: &Path, new: &Path) -> Option<(PathBuf, PathBuf)> {
    let (mut old, mut new) = (old.parent()?, new.parent()?);
    while let (Some(a), Some(b)) = (old.file_name(), new.file_name())
        && a == b
        && let (Some(up_old), Some(up_new)) = (old.parent(), new.parent())
    {
        (old, new) = (up_old, up_new);
    }
    (old != new).then(|| (old.to_owned(), new.to_owned()))
}

/// A download found: where it was in the list, and where its file is.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    id: u64,
    from: PathBuf,
    to: PathBuf,
    /// Its size now, when it isn't the one it finished with.
    size: Option<u64>,
}

/// The other downloads of `rest` found the way `from` went to `to`: only those whose file is at
/// its new place with its own name and size, and no longer at its old one.
fn along(from: &Path, to: &Path, rest: &[Want], claims: &Claimed) -> Vec<Place> {
    let Some((old, new)) = roots(from, to) else {
        return Vec::new();
    };
    let mut taken: HashMap<PathBuf, PathBuf> = HashMap::from([(to.to_owned(), from.to_owned())]);
    let mut found = Vec::new();
    for w in rest {
        let Ok(rel) = w.from.strip_prefix(&old) else {
            continue;
        };
        let at = new.join(rel);
        // The new place first: the old drive may be asleep, or gone.
        if claims.has(&at)
            || taken.get(&at).is_some_and(|by| *by != w.from)
            || (w.size.is_none() && !w.folder())
            || w.at(&at) != Seen::Same
            || docs::exists(&w.from)
        {
            continue;
        }
        taken.insert(at.clone(), w.from.clone());
        found.push(Place {
            id: w.id,
            from: w.from.clone(),
            to: at,
            size: None,
        });
    }
    found
}

/// The places the list's downloads have, for a file that is another's already.
struct Claimed(std::collections::HashSet<PathBuf>);

impl Claimed {
    /// As the system tells two paths apart: Windows and macOS don't by their case.
    fn key(p: &Path) -> PathBuf {
        if cfg!(any(windows, target_os = "macos")) {
            PathBuf::from(p.to_string_lossy().to_lowercase())
        } else {
            p.to_owned()
        }
    }

    fn of(items: &[Item]) -> Claimed {
        Claimed(items.iter().map(|i| Self::key(&i.dest)).collect())
    }

    fn has(&self, p: &Path) -> bool {
        self.0.contains(&Self::key(p))
    }
}

/// What a look beside the window found.
#[derive(Debug, Default, PartialEq, Eq)]
struct Answer {
    /// The downloads asked about that were found, then the others found along the way.
    found: Vec<Place>,
    /// How many of `found` weren't asked about.
    more: usize,
    /// How many were asked about, those back at their old place left out.
    asked: usize,
    /// Several were asked about: how many were found is said.
    several: bool,
    /// One download, its pick another file than it saved: asked first.
    other: Option<(Place, Unlike)>,
    /// One download, and nothing of it where the pick is: the name to say.
    nothing: Option<PathBuf>,
    /// One download, its pick already another download's.
    claimed: Option<PathBuf>,
    /// One download whose file is at its old place again.
    back: Option<PathBuf>,
}

/// Look for `wants` at `picked`, then for `rest` the same way on.
fn look(wants: &[Want], picked: &Path, rest: &[Want], claims: &Claimed) -> Answer {
    let mut a = Answer {
        asked: wants.len(),
        several: wants.len() > 1,
        ..Default::default()
    };
    if let [one] = wants {
        if docs::exists(&one.from) {
            a.back = Some(one.from.clone());
            return a;
        }
        let Some((at, seen)) = one.near(picked) else {
            a.nothing = Some(one.from.clone());
            return a;
        };
        if claims.has(&at) {
            a.claimed = Some(at);
            return a;
        }
        let mut place = Place {
            id: one.id,
            from: one.from.clone(),
            to: at,
            size: None,
        };
        if let Seen::Other(unlike) = seen {
            place.size = unlike.size.map(|(_, now)| now);
            a.other = Some((place, unlike));
            return a;
        }
        a.found.push(place);
    } else {
        let mut taken: HashMap<PathBuf, &Path> = HashMap::new();
        for w in wants {
            // One back at its old place needs nothing.
            if docs::exists(&w.from) {
                a.asked -= 1;
                continue;
            }
            if let Some((at, Seen::Same)) = w.near(picked)
                && !claims.has(&at)
                && taken.get(&at).is_none_or(|by| *by == w.from)
            {
                taken.insert(at.clone(), &w.from);
                a.found.push(Place {
                    id: w.id,
                    from: w.from.clone(),
                    to: at,
                    size: None,
                });
            }
        }
    }
    if let Some(first) = a.found.first() {
        let more = along(&first.from, &first.to, rest, claims);
        let new: Vec<Place> = (more.into_iter())
            .filter(|p| !a.found.iter().any(|f| f.id == p.id || f.to == p.to))
            .collect();
        a.more = new.len();
        a.found.extend(new);
    }
    a
}

/// A file unlike the one saved: whether the download takes it.
struct AskOther {
    place: Place,
    unlike: Unlike,
}

impl AskOther {
    fn prompt(&self) -> String {
        let name = |p: &Path| {
            crate::i18n::isolate(&p.file_name().unwrap_or(p.as_os_str()).to_string_lossy())
        };
        let mut says = vec![crate::i18n::fmt(
            // i18n: Locate file: the file picked isn't like the one the download saved (its size or type differs, said next); {file} = its name
            crate::i18n::t("{file} doesn't look like what this download saved."),
            &[("file", &name(&self.place.to))],
        )];
        if let Some((was, now)) = self.unlike.size {
            let whole = |n: u64| {
                crate::i18n::fmt(
                    crate::i18n::t("{size} ({bytes} bytes)"),
                    &[
                        ("size", &crate::i18n::ltr(&model::size(n))),
                        ("bytes", &crate::i18n::integer(n)),
                    ],
                )
            };
            says.push(crate::i18n::fmt(
                // i18n: Locate file's question: {was} = the size the download had when it finished, {now} = the size of the file picked, like "28.61 MB (30,000,000 bytes)"
                crate::i18n::t("The download was {was}; this one is {now}."),
                &[("was", &whole(was)), ("now", &whole(now))],
            ));
        }
        if self.unlike.kind {
            says.push(crate::i18n::fmt(
                // i18n: Locate file's question: the file picked has another extension than the download's; {file} = the download's file name
                crate::i18n::t("It is another type of file than {file}."),
                &[("file", &name(&self.place.from))],
            ));
        }
        if let Some((have, of)) = self.unlike.files {
            says.push(crate::i18n::fmt(
                // i18n: Locate file's question about a folder (a torrent's, a gallery's): {have} and {total} = numbers of files
                crate::i18n::t("It holds {have} of the download's {total} files."),
                &[
                    ("have", &crate::i18n::integer(have as u64)),
                    ("total", &crate::i18n::integer(of as u64)),
                ],
            ));
        }
        if self.unlike.mixed {
            says.push(
                // i18n: Locate file's question about a folder: it holds files that aren't this download's; Remove with files is a command of its right-click menu
                crate::i18n::t(
                    "It holds other files too, and Remove with files deletes the whole folder.",
                )
                .to_owned(),
            );
        }
        says.push(if self.unlike.folder {
            // i18n: Locate file's question: Yes makes the folder picked this download's folder
            crate::i18n::t("Use it anyway? It becomes this download's folder.").to_owned()
        } else {
            // i18n: Locate file's question: Yes makes the file picked this download's file; Redownload and Remove with files are commands of its right-click menu
            crate::i18n::t("Use it anyway? It becomes this download's file: Redownload replaces it, and Remove with files deletes it.")
                .to_owned()
        });
        says.join("\n\n")
    }

    /// No is the default (Enter, Esc): the download stays as it is.
    fn show(&self, ctx: &egui::Context) -> Outcome<()> {
        let text = self.prompt();
        // i18n: title of Locate file's question: the file picked isn't like the one the download saved
        let title = crate::i18n::mark("Use this file?");
        if phone::active(ctx) {
            use crate::phonekit::{Dialog, DialogOut, dialog};
            let mut d = Dialog::confirm(
                crate::i18n::t(title),
                &text,
                // i18n: button, verb: take the file picked as the download's file
                crate::i18n::t("Use it"),
                false,
            );
            return match dialog(ctx, egui::Id::unique("locate-other-phone"), &mut d) {
                DialogOut::Confirmed => Outcome::Done(()),
                DialogOut::Cancelled => Outcome::Closed,
                _ => Outcome::Open,
            };
        }
        const LINES: usize = 8;
        let extra = grow_extra(ctx, ASK);
        let (wide, tall) = (420.0, 60.0 + 13.0 * LINES as f32);
        question(
            ctx,
            ASK,
            title,
            [wide, tall + extra],
            false,
            winui::LIGHT_BG(),
            |ui, o| {
                let lines = winui::paragraph(
                    &ui.painter().clone(),
                    o.x + 11.0,
                    o.y + 21.0,
                    &text,
                    winui::LIGHT_TEXT(),
                    o.x + wide - 12.0,
                    13.0,
                );
                grow_to(ui.ctx(), ASK, lines, LINES);
                let y = tall - 33.0 + extra;
                let mut button = |x: f32, label: &str, kind| {
                    winui::button_light(ui, r(o, x, y, 73.0, 21.0), label, kind, false).clicked()
                };
                let yes = button(130.0, "Yes", ButtonKind::Normal);
                let no = button(217.0, "No", ButtonKind::Default);
                if yes {
                    Outcome::Done(())
                } else if no || winui::escape_pressed(ui) || winui::enter_pressed(ui) {
                    Outcome::Closed
                } else {
                    Outcome::Open
                }
            },
        )
    }
}

/// Locate file's state in the app: the system dialog's downloads, the looks under way, and the
/// questions waiting.
pub(crate) struct Locate {
    /// The downloads the dialog that answered was opened for: set as it answers, so a second
    /// Locate file while one is open can't change whose answer it is.
    picked_for: Arc<Mutex<Option<Vec<u64>>>>,
    found: (mpsc::Sender<Answer>, mpsc::Receiver<Answer>),
    asks: VecDeque<AskOther>,
}

impl Default for Locate {
    fn default() -> Self {
        Locate {
            picked_for: Default::default(),
            found: mpsc::channel(),
            asks: VecDeque::new(),
        }
    }
}

impl Locate {
    /// Whether its question is open.
    pub(crate) fn asking(&self) -> bool {
        !self.asks.is_empty()
    }
}

impl App {
    /// Whether Locate file has something to look for (#3474), as last seen: a finished download
    /// whose file or whole folder is gone, or whose file was dragged out where MDM couldn't
    /// learn. Not while MDM moves it, nor while something is under way with its torrent.
    pub(super) fn can_locate(&self, i: &Item) -> bool {
        i.status == Status::Complete
            && i.live.is_none()
            && (i.moved_away || self.missing.can_locate(&i.dest))
            && !self.mover.is_moving(i.id)
            && !(i.torrent.as_ref()).is_some_and(|t| self.torrent_host.busy(&t.hash))
    }

    /// Locate file... on `ids`: the system's dialog for the file (a folder for a torrent of
    /// several files or a gallery, and for several downloads), opened at the nearest folder of
    /// its old place that is still there.
    pub(super) fn locate_files(&mut self, ids: &[u64]) {
        let chosen: Vec<&Item> = (self.items.iter())
            .filter(|i| ids.contains(&i.id) && self.can_locate(i))
            .collect();
        let Some(first) = chosen.first() else {
            return;
        };
        let from = first.dest.clone();
        // Android's file picker hands over a copy of the file, not its place: there it is found
        // by its name and size in the folder picked.
        let folder = cfg!(target_os = "android") || chosen.len() > 1 || Want::of(first).folder();
        let title = if let [one] = chosen.as_slice() {
            crate::i18n::fmt(
                // i18n: title of the system's Open dialog: find where a download's file was moved to; {file} = its name
                crate::i18n::t("Locate {file}"),
                &[("file", &crate::i18n::isolate(&one.file_name))],
            )
        } else {
            // i18n: title of the system's folder dialog: find the folder several downloads' files were moved to
            crate::i18n::t("Locate the files' folder").to_owned()
        };
        let all = crate::i18n::t("All files");
        let ids: Vec<u64> = chosen.iter().map(|i| i.id).collect();
        let picked_for = self.locate.picked_for.clone();
        winui::start_pick(&self.ui_ctx, PICK, move || {
            let answer = if let Some(at) = std::env::var_os("MDM_TEST_LOCATE") {
                // Off-screen test runs have no dialog to answer.
                Some(PathBuf::from(at))
            } else {
                let mut dialog = winui::file_dialog(&title);
                if let Some(dir) = from.ancestors().skip(1).find(|d| docs::is_dir(d)) {
                    dialog = dialog.set_directory(dir);
                }
                if folder {
                    dialog.pick_folder()
                } else {
                    // The download's type first, as Save As has it (not on macOS: its panel
                    // shows no type list, and would let nothing else be picked).
                    if !cfg!(target_os = "macos")
                        && let Some(ext) = from.extension().and_then(|e| e.to_str())
                    {
                        dialog = dialog
                            .add_filter(ext.to_uppercase(), &[ext])
                            .add_filter(all, &["*"]);
                    }
                    dialog.pick_file()
                }
            };
            let picked = answer?;
            *picked_for.lock().unwrap_or_else(|e| e.into_inner()) = Some(ids);
            Some(picked)
        });
    }

    /// Each frame: the dialog's answer looked at beside the window, and what a look found.
    pub(super) fn poll_locate(&mut self, ctx: &egui::Context) {
        if let Some(picked) = winui::picked(ctx, PICK) {
            let ids = (self.locate.picked_for.lock())
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .unwrap_or_default();
            self.look_for(&ids, picked);
        }
        while let Ok(answer) = self.locate.found.1.try_recv() {
            self.located(answer);
        }
    }

    /// Look for `ids` at `picked`, beside the window, and for the list's other finished
    /// downloads the way the first of them went.
    fn look_for(&mut self, ids: &[u64], picked: PathBuf) {
        let finished = |i: &&Item| i.status == Status::Complete && i.live.is_none();
        let (wants, rest): (Vec<&Item>, Vec<&Item>) = (self.items.iter())
            .filter(finished)
            .partition(|i| ids.contains(&i.id));
        if wants.is_empty() {
            return;
        }
        let wants: Vec<Want> = wants.into_iter().map(Want::of).collect();
        let rest: Vec<Want> = rest.into_iter().map(Want::of).collect();
        let claims = Claimed::of(&self.items);
        let (tx, wake) = (self.locate.found.0.clone(), self.ui_ctx.clone());
        self.rt.spawn_blocking(move || {
            let _ = tx.send(look(&wants, &picked, &rest, &claims));
            wake.request_repaint();
        });
    }

    /// What a look found: the downloads follow their files, and what the person has to know.
    fn located(&mut self, a: Answer) {
        let name = |p: &Path| {
            crate::i18n::isolate(&p.file_name().unwrap_or(p.as_os_str()).to_string_lossy())
        };
        let mut says = Vec::new();
        if let Some((place, unlike)) = a.other {
            self.locate.asks.push_back(AskOther { place, unlike });
        }
        if let Some(p) = a.back {
            self.missing
                .set_known(&[(p.clone(), crate::recent::Found::There)]);
            says.push(crate::i18n::fmt(
                // i18n: message after Locate file: the file is at its old place again (its drive was plugged back in), so the download stays as it was
                crate::i18n::t("{file} is back where it was saved."),
                &[("file", &name(&p))],
            ));
        }
        if let Some(p) = a.claimed {
            says.push(crate::i18n::fmt(
                // i18n: message after Locate file: the file picked is another download's in the list
                crate::i18n::t("{file} is another download's file already."),
                &[("file", &name(&p))],
            ));
        }
        if let Some(p) = a.nothing {
            says.push(crate::i18n::fmt(
                // i18n: message after Locate file: the download's file isn't in the folder picked
                crate::i18n::t("{file} isn't there."),
                &[("file", &name(&p))],
            ));
        }
        let asked = a.found.len() - a.more;
        if a.several && asked < a.asked {
            says.push(crate::i18n::fmt(
                // i18n: message after Locate file on several downloads: {n} of {total} files were found in the folder picked
                crate::i18n::t("Found {n} of {total} files. The others aren't in that folder, or their size changed."),
                &[
                    ("n", &crate::i18n::integer(asked as u64)),
                    ("total", &crate::i18n::integer(a.asked as u64)),
                ],
            ));
        }
        let mut more = 0;
        for (k, place) in a.found.iter().enumerate() {
            more += usize::from(self.follow(place) && k >= asked);
        }
        if more > 0 {
            // i18n: message after Locate file: other downloads whose files had moved the same way (the same folder) were found too
            says.push(crate::i18n::tn(
                more as u64,
                "{n} more download was found there too.",
                "{n} more downloads were found there too.",
            ));
        }
        if !says.is_empty() {
            // i18n: title of Locate file's messages
            self.notice = Some((crate::i18n::mark("Locate file"), says.join("\n\n")));
        }
    }

    /// The download follows its file to `place`, while it is still the one that was looked for
    /// (not started again, moved or taken off the list meanwhile). Whether it did.
    fn follow(&mut self, place: &Place) -> bool {
        let busy = |app: &App, i: &Item| {
            app.mover.is_moving(i.id)
                || (i.torrent.as_ref()).is_some_and(|t| app.torrent_host.busy(&t.hash))
        };
        let Some(item) = self.items.iter().find(|i| {
            i.id == place.id
                && i.dest == place.from
                && i.status == Status::Complete
                && i.live.is_none()
                && !busy(self, i)
        }) else {
            tracing::info!("locate: download {} changed meanwhile: left", place.id);
            return false;
        };
        if let Some(hash) = item.torrent.as_ref().map(|t| t.hash.clone()) {
            // The engine may only open files MDM has checked, at the place it checked: its next
            // start (sharing, Recheck files) checks the new one.
            crate::torrents::revoke_grant(&hash);
            if self.torrent_host.get().is_some_and(|t| t.has(&hash)) {
                self.release_torrents(vec![hash]);
            } else if self.settings.shares_finished() {
                // Not shared while its files were gone: now, as at MDM's start.
                self.share_pending = true;
            }
        }
        let folder = place.to.parent().unwrap_or(&place.to);
        let note = crate::i18n::fmt(
            // i18n: a download's event log: Locate file found its file, moved outside MDM, in {folder}
            crate::i18n::t("Its file was located in {folder}"),
            &[("folder", &crate::i18n::ltr(&folder.display().to_string()))],
        );
        let Some(item) = self.item(place.id) else {
            return false;
        };
        take_place(item, place.to.clone());
        if let Some(size) = place.size {
            // Another file than the one checked as it finished.
            item.size = Some(size);
            item.downloaded = size;
            item.damaged = false;
            item.checksum_warning = None;
        }
        item.note(note);
        tracing::info!("locate: download {} follows its file", place.id);
        self.missing.forget(&place.from);
        self.missing
            .set_known(&[(place.to.clone(), crate::recent::Found::There)]);
        for c in self.complete.iter_mut().filter(|c| c.id == place.id) {
            c.path = place.to.clone();
            c.moved_away = false;
        }
        self.dirty = true;
        true
    }

    /// The question about a file unlike the one saved, one at a time.
    pub(super) fn show_locate(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.locate.asks.front() else {
            return;
        };
        let answer = ask.show(ctx);
        if matches!(answer, Outcome::Open) {
            return;
        }
        if let Some(ask) = self.locate.asks.pop_front()
            && matches!(answer, Outcome::Done(()))
        {
            self.follow(&ask.place);
        }
    }
}

#[cfg(test)]
#[path = "locate_tests.rs"]
mod tests;
