//! Many videos in one command: the addresses in a file (`video-get --from-file`) and a list's
//! (`playlist-get`). Each is said as it ends, one that fails never stops the rest, and the end
//! says how many worked, and which didn't and why.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;
use mdm_tools::video::{Progress, State, SubReason};
use serde_json::{Value, json};

use crate::{Reported, emit};

/// Some of what was asked for was saved, not all of it: exit code 3 (1: nothing was).
#[derive(Debug)]
pub(crate) struct Partial;

impl std::fmt::Display for Partial {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("not everything was saved")
    }
}

impl std::error::Error for Partial {}

/// The most of a file of addresses that is read (a line is an address of 2,000 letters at most).
const FILE_MAX: u64 = 64 * 1024 * 1024;

/// The addresses in `file` (`-`: standard input), as [`addresses`] reads them.
pub(crate) fn read_addresses(file: &Path) -> anyhow::Result<Vec<String>> {
    let mut bytes = Vec::new();
    if file == Path::new("-") {
        std::io::stdin()
            .take(FILE_MAX)
            .read_to_end(&mut bytes)
            .context("the addresses on standard input can't be read")?;
    } else {
        std::fs::File::open(file)
            .and_then(|f| f.take(FILE_MAX).read_to_end(&mut bytes))
            .with_context(|| format!("{} can't be read", file.display()))?;
    }
    let found = addresses(&bytes);
    if found.is_empty() {
        anyhow::bail!("no address in {} (one on each line)", file.display());
    }
    Ok(found)
}

/// One address a line; empty lines and those starting with `#` are skipped. UTF-8, or UTF-16
/// with its mark (what Windows PowerShell's `>` writes).
fn addresses(bytes: &[u8]) -> Vec<String> {
    let wide = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| unit(*c))
            .collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// A video of the list, as it is named to the person.
#[derive(Clone, Debug)]
pub(crate) struct Item {
    /// Its place, from 1.
    pub index: u64,
    pub url: String,
    pub title: Option<String>,
}

impl Item {
    fn name(&self) -> String {
        match &self.title {
            Some(t) => format!("{}  {t}", self.url),
            None => self.url.clone(),
        }
    }

    fn json(&self) -> Value {
        json!({ "index": self.index, "url": self.url, "title": self.title })
    }
}

/// `item`, and `why` in brackets.
fn named(item: &Item, why: Option<&str>) -> String {
    let why = why.map_or(String::new(), |w| format!("  ({w})"));
    format!("{}{why}", item.name())
}

/// How one video of the list ended.
#[derive(Debug)]
pub(crate) enum Ended {
    Saved {
        path: PathBuf,
        side_files: Vec<PathBuf>,
        problems: Vec<mdm_tools::video::SubProblem>,
    },
    /// Saved by an earlier run of the same command, and still there.
    AlreadySaved(PathBuf),
    /// It has none of those asked for; why, when more is known.
    NoSubtitles(Option<String>),
    Failed(String),
    /// Its site refuses requests for now: not asked.
    NotTried,
}

/// How a download of [`Item`] ended, from its job's last word. `subs_only`: of its subtitles.
pub(crate) fn ended(p: Progress, subs_only: bool) -> Ended {
    let failure = p.failure();
    match p.state {
        State::Done(path) => Ended::Saved {
            path,
            side_files: p.side_files,
            problems: p.sub_problems,
        },
        State::Failed(e) if subs_only && e == mdm_tools::video::NO_SUBTITLES => {
            Ended::NoSubtitles(None)
        }
        State::Failed(e) if subs_only && e.contains(mdm_tools::video::NONE_OWN) => {
            let why = p.sub_problems.first().map_or(e, why);
            Ended::NoSubtitles(Some(why))
        }
        other => Ended::Failed(failure.unwrap_or_else(|| format!("{other:?}"))),
    }
}

/// Whether `url`'s site refuses requests for now, after every wait: asking it for the next video
/// would only make that last longer.
pub(crate) fn given_up(url: &str) -> bool {
    mdm_tools::subs::gave_up(&mdm_tools::subs::site_of(url))
}

/// `s`'s why, in words.
pub(crate) fn why(s: &mdm_tools::video::SubProblem) -> String {
    match &s.reason {
        SubReason::TooManyRequests => "the site refused (too many requests)".to_owned(),
        SubReason::Other(w) => w.clone(),
    }
}

/// The languages the site refused, as `--json` gives them.
pub(crate) fn problems_json(problems: &[mdm_tools::video::SubProblem]) -> Vec<Value> {
    problems
        .iter()
        .map(|p| json!({ "code": p.code, "name": p.name, "reason": why(p), "beside": p.beside }))
        .collect()
}

/// What became of the list so far.
#[derive(Default)]
pub(crate) struct Tally {
    json: bool,
    /// How many there are.
    of: usize,
    said: usize,
    saved: usize,
    already: usize,
    without: Vec<(Item, Option<String>)>,
    failed: Vec<(Item, String)>,
    not_tried: Vec<Item>,
    /// Saved without a language the site refused.
    incomplete: Vec<(Item, String)>,
    /// Listed, but private, deleted or for members only: never asked for, and no failure.
    left_out: Vec<Item>,
}

impl Tally {
    pub(crate) fn new(json: bool, of: usize) -> Self {
        Tally {
            json,
            of,
            ..Default::default()
        }
    }

    pub(crate) fn failures(&self) -> usize {
        self.failed.len()
    }

    pub(crate) fn leave_out(&mut self, item: Item) {
        self.left_out.push(item);
    }

    /// `item` ended: said at once, and kept for the end.
    pub(crate) fn add(&mut self, item: Item, ended: Ended) {
        self.said += 1;
        let at = format!("[{}/{}]", self.said, self.of);
        let (event, more, text) = match &ended {
            Ended::Saved {
                path,
                side_files,
                problems,
            } => (
                "done",
                json!({
                    "path": path,
                    "subtitles": side_files,
                    "subtitle_problems": problems_json(problems),
                }),
                Some(format!("{at} saved {}", path.display())),
            ),
            Ended::AlreadySaved(path) => (
                "skipped",
                json!({ "path": path }),
                Some(format!("{at} already saved: {}", path.display())),
            ),
            Ended::NoSubtitles(why) => (
                "no_subtitles",
                json!({ "error": why }),
                Some(format!(
                    "{at} no subtitles: {}",
                    named(&item, why.as_deref())
                )),
            ),
            Ended::Failed(e) => {
                let name = item.title.as_deref().unwrap_or(&item.url);
                (
                    "failed",
                    json!({ "error": e }),
                    Some(format!("{at} failed: {name} ({e})")),
                )
            }
            // Named at the end, together.
            Ended::NotTried => ("not_tried", json!({}), None),
        };
        if self.json {
            let mut line = item.json();
            line["event"] = event.into();
            if let (Some(line), Some(more)) = (line.as_object_mut(), more.as_object()) {
                line.extend(more.clone());
            }
            emit(line);
        } else if let Some(text) = text {
            println!("{text}");
        }
        match ended {
            Ended::Saved {
                side_files,
                problems,
                ..
            } => {
                self.saved += 1;
                if !self.json {
                    for f in side_files {
                        println!("{at} saved {}", f.display());
                    }
                }
                let refused: Vec<String> = problems
                    .iter()
                    .filter(|p| !p.beside)
                    .map(|p| format!("{} ({}): {}", p.name, p.code, why(p)))
                    .collect();
                if !refused.is_empty() {
                    self.incomplete.push((item, refused.join("; ")));
                }
            }
            Ended::AlreadySaved(_) => self.already += 1,
            Ended::NoSubtitles(why) => self.without.push((item, why)),
            Ended::Failed(e) => self.failed.push((item, e)),
            Ended::NotTried => self.not_tried.push(item),
        }
    }

    /// The end of the list: how many worked, which didn't and why. An error when not all did:
    /// [`Partial`], or [`Reported`] when none did.
    pub(crate) fn finish(self) -> anyhow::Result<()> {
        let items = |of: &[Item]| of.iter().map(Item::json).collect::<Vec<_>>();
        let whys = |of: &[(Item, String)]| {
            of.iter()
                .map(|(i, why)| {
                    let mut v = i.json();
                    v["error"] = why.as_str().into();
                    v
                })
                .collect::<Vec<_>>()
        };
        if self.json {
            emit(json!({
                "event": "finished",
                "saved": self.saved,
                "skipped": self.already,
                "no_subtitles": self
                    .without
                    .iter()
                    .map(|(i, why)| {
                        let mut v = i.json();
                        v["error"] = why.as_deref().into();
                        v
                    })
                    .collect::<Vec<_>>(),
                "failed": whys(&self.failed),
                "not_tried": items(&self.not_tried),
                "incomplete": whys(&self.incomplete),
                "left_out": items(&self.left_out),
            }));
        } else {
            print!("{}", self.words());
        }
        let short =
            self.without.len() + self.failed.len() + self.not_tried.len() + self.incomplete.len();
        match (short, self.saved + self.already) {
            (0, _) => Ok(()),
            (_, 0) => anyhow::bail!(Reported),
            _ => anyhow::bail!(Partial),
        }
    }

    fn words(&self) -> String {
        let mut counts = vec![format!("{} saved", self.saved)];
        for (n, what) in [
            (self.already, "already saved"),
            (self.without.len(), "without subtitles"),
            (self.failed.len(), "failed"),
            (self.not_tried.len(), "not tried"),
        ] {
            if n > 0 {
                counts.push(format!("{n} {what}"));
            }
        }
        let mut out = format!("\n{} of {}\n", counts.join(", "), self.of);
        let mut part = |title: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                out.push_str(&format!("{title}:\n"));
                for l in lines {
                    out.push_str(&format!("  {l}\n"));
                }
            }
        };
        let whys = |of: &[(Item, String)]| of.iter().map(|(i, why)| named(i, Some(why))).collect();
        part(
            "Without subtitles",
            self.without
                .iter()
                .map(|(i, why)| named(i, why.as_deref()))
                .collect(),
        );
        part("Failed", whys(&self.failed));
        part("Saved without a language", whys(&self.incomplete));
        part(
            "Not tried, as the site refuses more for now; run the same command again later",
            self.not_tried.iter().map(Item::name).collect(),
        );
        part(
            "Left out: private, deleted or for members only",
            self.left_out.iter().map(Item::name).collect(),
        );
        out
    }
}

/// What earlier runs saved, so that the same command started again goes on where it stopped.
/// Two videos can share a title, so the files' names alone can't tell: a file in MDM's data
/// folder does, one JSON object a line, added to as each video starts and ends.
pub(crate) struct Saved {
    file: Option<PathBuf>,
    folder: String,
    /// What is asked of each video (its quality, its subtitles): asked otherwise, it is saved
    /// again.
    want: String,
    pages: HashMap<String, Page>,
    /// By name: the page that had it last.
    names: HashMap<String, String>,
    /// The file's last line was cut short by a stop: the next one starts below it.
    cut: bool,
}

/// What [`Saved`] knows of a page.
struct Page {
    /// The name it was given.
    name: String,
    /// Its files, once it was saved whole.
    files: Option<Vec<String>>,
    /// Until then: what there was of it when last noted.
    begun: Vec<Begun>,
}

/// A file of a video not saved whole yet. A finished one (a language's subtitles) is known again
/// by its size and time; one still being written by its name alone.
#[derive(Clone, Debug, PartialEq)]
struct Begun {
    file: String,
    /// Its size, and when it was written (milliseconds since 1970).
    finished: Option<(u64, u64)>,
}

impl Begun {
    fn to_json(&self) -> Value {
        let (size, time) = self.finished.unzip();
        json!({ "file": self.file, "size": size, "time": time })
    }

    fn of_json(v: &Value) -> Option<Begun> {
        Some(Begun {
            file: v["file"].as_str()?.to_owned(),
            finished: v["size"].as_u64().zip(v["time"].as_u64()),
        })
    }
}

/// The files in `folder` that a video saved as `name` writes or would take for its own: those an
/// unfinished run leaves, and the finished ones. Not every `<name>.*`: "Talk 1" is not the start
/// of "Talk 1.5 live".
fn files_of(folder: &Path, name: &str) -> Vec<Begun> {
    let working = mdm_tools::video::own_files(folder, name, false);
    let outputs = mdm_tools::video::own_files(folder, name, true);
    let prefix = format!("{}.", name.to_lowercase());
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut found: Vec<Begun> = entries
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let lower = file.to_lowercase();
            let rest = lower.strip_prefix(&prefix)?;
            let path = e.path();
            if working.contains(&path) {
                return Some(Begun {
                    file,
                    finished: None,
                });
            }
            if rest.contains('.') && !outputs.contains(&path) {
                return None;
            }
            // Asked of the file, not of the folder's list, which Windows brings up to date late.
            let meta = std::fs::metadata(&path).ok()?;
            let time = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH);
            let time = time.map_or(0, |t| t.as_millis() as u64);
            Some(Begun {
                file,
                finished: Some((meta.len(), time)),
            })
        })
        .collect();
    found.sort_by(|a, b| a.file.cmp(&b.file));
    found
}

/// Whether all that is there now (`now`) is what the video itself had begun (`begun`): each
/// finished file as it left it; and of the unfinished ones at least one it had, since MDM gives
/// no other video a name that has files.
fn all_its_own(now: &[Begun], begun: &[Begun]) -> bool {
    let unfinished = |b: &&Begun| b.finished.is_none();
    let finished_known = now
        .iter()
        .filter(|b| b.finished.is_some())
        .all(|b| begun.contains(b));
    let mut parts = now.iter().filter(unfinished).peekable();
    finished_known && (parts.peek().is_none() || parts.any(|b| begun.contains(b)))
}

/// The file of [`Saved`] in the data folder.
const SAVED_FILE: &str = "video-lists.jsonl";
/// Past this many lines, only the newest half is kept.
const SAVED_LINES: usize = 100_000;

impl Saved {
    pub(crate) fn open(data: Option<PathBuf>, folder: &Path, want: String) -> Saved {
        let mut saved = Saved {
            file: data.map(|d| d.join(SAVED_FILE)),
            folder: mdm_tools::workdir::absolute(folder)
                .to_string_lossy()
                .into_owned(),
            want,
            pages: HashMap::new(),
            names: HashMap::new(),
            cut: false,
        };
        let text = saved
            .file
            .as_deref()
            .and_then(|f| std::fs::read(f).ok())
            .unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        saved.cut = !text.is_empty() && !text.ends_with('\n');
        for line in text.lines() {
            // A line cut short by a stop is no line.
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let said = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
            if said("folder") != saved.folder {
                continue;
            }
            let (page, name) = (said("page"), said("name"));
            saved
                .names
                .insert(name.clone(), format!("{} {page}", said("want")));
            if said("want") == saved.want {
                let files = v["files"].as_array().map(|f| {
                    f.iter()
                        .filter_map(|f| f.as_str().map(str::to_owned))
                        .collect()
                });
                let begun = v["begun"].as_array().into_iter().flatten();
                let begun = begun.filter_map(Begun::of_json).collect();
                saved.pages.insert(page, Page { name, files, begun });
            }
        }
        let lines = text.lines().count();
        if lines > SAVED_LINES
            && let Some(file) = &saved.file
        {
            let kept: String = text
                .lines()
                .skip(lines - SAVED_LINES / 2)
                .flat_map(|l| [l, "\n"])
                .collect();
            let beside = file.with_extension("new");
            let _ = std::fs::write(&beside, kept).and_then(|()| std::fs::rename(&beside, file));
        }
        saved
    }

    /// `page`'s first file when an earlier run saved it whole and every file is still there.
    pub(crate) fn there(&self, page: &str) -> Option<PathBuf> {
        let files = self.pages.get(page)?.files.as_ref()?;
        let folder = Path::new(&self.folder);
        let paths: Vec<PathBuf> = files.iter().map(|f| folder.join(f)).collect();
        paths
            .iter()
            .all(|p| p.is_file())
            .then(|| paths.first().cloned())
            .flatten()
    }

    /// The name an earlier run gave `page` and didn't finish: what is there of it is its own,
    /// and is gone on from. None once another video took the name, in a list or not: the files
    /// there are then another's, which this one would write over or take for its own.
    pub(crate) fn begun(&self, page: &str) -> Option<&str> {
        let p = self.pages.get(page)?;
        let owner = self.names.get(&p.name)?;
        (p.files.is_none()
            && *owner == format!("{} {page}", self.want)
            && all_its_own(&files_of(Path::new(&self.folder), &p.name), &p.begun))
        .then_some(p.name.as_str())
    }

    /// While `page` is being saved, and once it failed: what there is of it now, noted when a
    /// next run couldn't tell it by what was noted before.
    pub(crate) fn note_begun(&mut self, page: &str) {
        let Some(p) = self.pages.get(page) else {
            return;
        };
        let now = files_of(Path::new(&self.folder), &p.name);
        if p.files.is_none() && !all_its_own(&now, &p.begun) {
            let name = p.name.clone();
            self.note(page, &name, None);
        }
    }

    /// `page` starts under `name` (all there is of that name is its own), or (`files`) was saved
    /// whole.
    pub(crate) fn note(&mut self, page: &str, name: &str, files: Option<&[PathBuf]>) {
        let files: Option<Vec<String>> = files.map(|f| {
            f.iter()
                .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
                .collect()
        });
        let begun = match &files {
            Some(_) => Vec::new(),
            None => files_of(Path::new(&self.folder), name),
        };
        let line = json!({
            "folder": self.folder, "want": self.want, "page": page, "name": name, "files": files,
            "begun": begun.iter().map(Begun::to_json).collect::<Vec<_>>(),
        });
        self.names
            .insert(name.to_owned(), format!("{} {page}", self.want));
        let name = name.to_owned();
        self.pages
            .insert(page.to_owned(), Page { name, files, begun });
        let Some(file) = &self.file else { return };
        let above = if std::mem::take(&mut self.cut) {
            "\n"
        } else {
            ""
        };
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(file)
            })
            .and_then(|mut f| f.write_all(format!("{above}{line}\n").as_bytes()));
        if let Err(e) = written {
            eprintln!(
                "what is saved can't be noted for the next run ({}: {e})",
                file.display()
            );
            self.file = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_addresses_is_read_a_line_each() {
        let text = "# talks\r\nhttps://v.example/1\r\n\r\n  https://v.example/2  \n#https://no\n";
        let want = ["https://v.example/1", "https://v.example/2"];
        assert_eq!(addresses(text.as_bytes()), want);
        assert_eq!(addresses(format!("\u{feff}{text}").as_bytes()), want);
        let wide = |mark: [u8; 2], unit: fn(u16) -> [u8; 2]| {
            let mut out = mark.to_vec();
            out.extend(text.encode_utf16().flat_map(unit));
            out
        };
        assert_eq!(addresses(&wide([0xFF, 0xFE], u16::to_le_bytes)), want);
        assert_eq!(addresses(&wide([0xFE, 0xFF], u16::to_be_bytes)), want);
        assert!(addresses(b"").is_empty());
        assert!(addresses(b"\xFF\xFE").is_empty());
    }

    fn item(n: u64) -> Item {
        Item {
            index: n,
            url: format!("https://v.example/{n}"),
            title: None,
        }
    }

    fn done() -> Ended {
        Ended::Saved {
            path: "a.srt".into(),
            side_files: Vec::new(),
            problems: Vec::new(),
        }
    }

    #[test]
    fn the_end_names_what_didnt_work_and_the_error_says_how_much() {
        let mut t = Tally::new(false, 5);
        t.add(item(1), done());
        let own = "none in the video's own language (ur)";
        t.add(item(2), Ended::NoSubtitles(Some(own.into())));
        t.add(item(3), Ended::Failed("gone".into()));
        t.add(
            item(4),
            Ended::Failed("No subtitles were saved: the site refused (too many requests)".into()),
        );
        t.add(item(5), Ended::NotTried);
        let words = t.words();
        assert!(
            words.contains("1 saved, 1 without subtitles, 2 failed, 1 not tried of 5"),
            "{words}"
        );
        for part in [
            "  https://v.example/2  (none in the video's own language (ur))\n",
            "  https://v.example/3  (gone)\n",
        ] {
            assert!(words.contains(part), "{words}");
        }
        assert!(t.finish().unwrap_err().is::<Partial>());

        let mut all = Tally::new(false, 2);
        all.add(item(1), done());
        all.add(item(2), Ended::AlreadySaved("b.srt".into()));
        assert!(all.finish().is_ok());
        let mut none = Tally::new(false, 1);
        none.add(item(1), Ended::NoSubtitles(None));
        assert!(none.finish().unwrap_err().is::<Reported>());
    }

    #[test]
    fn the_same_command_again_goes_on_where_it_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("out");
        std::fs::create_dir_all(&folder).unwrap();
        let open = |want: &str| Saved::open(Some(dir.path().into()), &folder, want.into());
        let mut s = open("subs: en");
        s.note("p1", "Talk", None);
        std::fs::write(folder.join("Talk.en.srt"), "1").unwrap();
        s.note("p1", "Talk", Some(&[folder.join("Talk.en.srt")]));
        // The same title: begun under a name of its own, not finished.
        s.note("p2", "Talk (2)", None);

        let s = open("subs: en");
        assert_eq!(s.there("p1"), Some(folder.join("Talk.en.srt")));
        assert_eq!(s.there("p2"), None);
        assert_eq!(s.begun("p2"), Some("Talk (2)"));
        assert_eq!(s.begun("p1"), None, "it was finished");
        // Asked for something else, or into another folder: nothing is there yet.
        assert_eq!(open("subs: fr").there("p1"), None);
        let other = Saved::open(Some(dir.path().into()), dir.path(), "subs: en".into());
        assert_eq!(other.there("p1"), None);
        // Another video took the name since: it isn't this one's any more.
        open("subs: fr").note("p9", "Talk (2)", None);
        assert_eq!(open("subs: en").begun("p2"), None);
        // Deleted: saved again. A line cut short is passed over.
        std::fs::remove_file(folder.join("Talk.en.srt")).unwrap();
        let file = dir.path().join(SAVED_FILE);
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push_str("{\"folder\": \"");
        std::fs::write(&file, text).unwrap();
        let mut s = open("subs: en");
        assert_eq!(s.there("p1"), None);
        s.note("p3", "Other", None);
        assert_eq!(open("subs: en").begun("p3"), Some("Other"));
    }

    /// A run that ended before it saved a video, and another video of the same title saved into
    /// the folder since (from the window, which this list doesn't know of).
    #[test]
    fn an_unfinished_name_is_taken_up_only_when_its_files_are_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("out");
        std::fs::create_dir_all(&folder).unwrap();
        let open = || Saved::open(Some(dir.path().into()), &folder, "best".into());
        let put = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        let away = |name: &str| std::fs::remove_file(folder.join(name)).unwrap();
        open().note("p", "Talk", None);
        assert_eq!(open().begun("p"), Some("Talk"), "nothing is there");
        // Finished files, another download's parts: not this video's.
        for other in [
            "Talk.mp4",
            "Talk.en.srt",
            "talk.jpg",
            "Talk.f137.mp4.mdm.part",
        ] {
            put(other, "another video's");
            assert_eq!(open().begun("p"), None, "{other}");
            away(other);
        }
        put("Talk.5 live.srt", "another title");
        assert_eq!(open().begun("p"), Some("Talk"));

        // Stopped halfway, with a language saved and a stream under way: gone on from, also when
        // more pieces came after the last note.
        let mut s = open();
        s.note("p", "Talk", None);
        put("Talk.en.srt", "its own");
        put("Talk.f137.mp4.part", "its own");
        s.note_begun("p");
        put("Talk.f137.mp4.part", "its own, and more");
        put("Talk.f251.webm.part", "its own");
        assert_eq!(open().begun("p"), Some("Talk"));
        // Nothing new to tell: nothing written.
        let noted = || std::fs::read_to_string(dir.path().join(SAVED_FILE)).unwrap();
        let before = noted();
        s.note_begun("p");
        assert_eq!(noted(), before);
        // Gone on from, and stopped again before anything more was noted.
        open().note("p", "Talk", None);
        assert_eq!(open().begun("p"), Some("Talk"));
        // A finished file it didn't leave there, beside its own.
        put("Talk.mp4", "another video's");
        assert_eq!(open().begun("p"), None);
        away("Talk.mp4");
        put("Talk.en.srt", "another video's, in its place");
        assert_eq!(open().begun("p"), None);
    }
}
