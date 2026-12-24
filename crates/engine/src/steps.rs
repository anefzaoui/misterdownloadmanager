//! What MDM is in the middle of doing to a file of the user's, written down before it does it
//! (#2736): a file set aside while another takes its name, a copy under way. MDM killed, or a
//! drive pulled, in between: the next start finishes or undoes each by what its record says
//! ([`Steps::finish`]). Nothing is ever found, moved or deleted by its name alone: a file called
//! `....mdm.old` or `....mdm.part` without a record is somebody's.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::docs::{Entry, Folders};

/// One thing under way, as it is written down.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Step {
    /// The file `old` (of `old_len` bytes), which the user chose to replace, is renamed `aside`
    /// so that `new` (of `new_len` bytes) takes its name; then `aside` is deleted.
    Replace {
        new: PathBuf,
        new_len: u64,
        old: PathBuf,
        old_len: u64,
        aside: PathBuf,
    },
    /// The file `from` gets the name `to`, the same in other letters' case, by way of `aside`.
    Case {
        from: PathBuf,
        to: PathBuf,
        aside: PathBuf,
    },
    /// A file is copied into `part`, which wasn't there before.
    Copy { part: PathBuf },
}

/// The folder the records are kept in, one file each.
#[derive(Debug, Clone)]
pub struct Steps {
    dir: PathBuf,
}

/// A step's record, there until the step is over ([`Noted::done`]). Dropped without it, the
/// record stays, and the next start settles the step.
#[derive(Debug)]
#[must_use = "the record stays until `done`"]
pub struct Noted(PathBuf);

impl Noted {
    /// The step is over: finished, or undone whole.
    pub fn done(self) {
        // One that can't go is settled again at the next start, which finds nothing left to do.
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Steps {
    pub fn new(dir: PathBuf) -> Steps {
        Steps { dir }
    }

    /// `step` on the disk before it begins. An error: it must not begin.
    pub fn note(&self, step: &Step) -> io::Result<Noted> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(&self.dir)?;
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let name = format!(
            "{:x}-{:x}.json",
            since.map_or(0, |d| d.as_nanos()),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let file = self.dir.join(name);
        craft_atomic::atomic_write(&file, &serde_json::to_vec(step)?)?;
        Ok(Noted(file))
    }

    /// At the start, before anything moves or downloads: every step an earlier run left
    /// unfinished is finished or undone. `at`: how a path is reached. `claimed`: a part file is a
    /// download's in the list, so not the copy's any more. A step whose drive isn't there now
    /// waits for a later start. How many are settled.
    pub fn finish<'a>(
        &self,
        at: &dyn Fn(&Path) -> &'a dyn Folders,
        claimed: &dyn Fn(&Path) -> bool,
    ) -> usize {
        let mut settled = 0;
        for e in (std::fs::read_dir(&self.dir).into_iter().flatten()).filter_map(Result::ok) {
            let file = e.path();
            let step = (std::fs::read(&file).ok())
                .and_then(|bytes| serde_json::from_slice::<Step>(&bytes).ok());
            // Not a record (or one that doesn't read): it says nothing about any file.
            let Some(step) = step else { continue };
            if settle(&step, at, claimed).unwrap_or(false) {
                Noted(file).done();
                settled += 1;
            }
        }
        settled
    }
}

/// `step` finished or undone; false when its drive isn't there (or doesn't answer) now.
fn settle<'a>(
    step: &Step,
    at: &dyn Fn(&Path) -> &'a dyn Folders,
    claimed: &dyn Fn(&Path) -> bool,
) -> io::Result<bool> {
    match step {
        Step::Copy { part } => {
            let f = at(part);
            Ok(match f.stat(part)? {
                None => reachable(f, part),
                Some(Entry::File(_)) if !claimed(part) => delete(f, part),
                Some(_) => true,
            })
        }
        Step::Replace {
            new,
            new_len,
            old,
            old_len,
            aside,
        } => {
            let f = at(old);
            match f.stat(aside)? {
                // Not set aside yet, or deleted already.
                None => return Ok(reachable(f, aside)),
                Some(Entry::File(n)) if n == *old_len => {}
                // Not the file that was set aside.
                Some(_) => return Ok(true),
            }
            let from = at(new);
            let came = f.stat(old)? == Some(Entry::File(*new_len))
                && from.stat(new)?.is_none()
                && reachable(from, new);
            Ok(if came {
                delete(f, aside)
            } else {
                back(f, aside, &[old])
            })
        }
        // The list still has its first name.
        Step::Case { from, to, aside } => {
            let f = at(from);
            Ok(match f.stat(aside)? {
                Some(Entry::File(_)) => back(f, aside, &[from, to]),
                Some(Entry::Dir) => true,
                None => reachable(f, aside),
            })
        }
    }
}

/// Whether the folder of `path` answers: without it, a file that isn't there says nothing.
fn reachable(f: &dyn Folders, path: &Path) -> bool {
    path.parent()
        .is_some_and(|dir| matches!(f.stat(dir), Ok(Some(Entry::Dir))))
}

fn delete(f: &dyn Folders, path: &Path) -> bool {
    f.remove(path).is_ok() || matches!(f.stat(path), Ok(None)) && reachable(f, path)
}

/// The user's file at `aside` under the first of `names` that is free, else numbered beside the
/// first.
fn back(f: &dyn Folders, aside: &Path, names: &[&PathBuf]) -> bool {
    let first = names[0];
    let stem = first.file_stem().unwrap_or_default().to_string_lossy();
    let ext = first
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let numbered = (1..1000).map(|n| first.with_file_name(format!("{stem} ({n}){ext}")));
    let names = names.iter().map(|p| p.to_path_buf()).chain(numbered);
    for name in names {
        match f.stat(&name) {
            Ok(None) => {}
            Ok(Some(_)) => continue,
            Err(_) => return false,
        }
        if f.rename(aside, &name).is_ok() || matches!(f.stat(aside), Ok(None)) {
            return true;
        }
        return false;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs::{copy_note_in, rename_in};
    use std::collections::BTreeMap;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Mutex;

    /// What happens to the change number `at` of a [`Drive`].
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Fault {
        /// MDM is killed before it, or right after it.
        KilledBefore,
        KilledAfter,
        /// It isn't done, or it is, and the provider says it failed.
        Refused,
        DoneButError,
    }

    /// A drive in memory as Android's provider shows one: letter case doesn't count, a taken name
    /// is numbered, and one change goes wrong.
    #[derive(Default)]
    struct Drive {
        /// By lowercase path: the path as it is, and a file's bytes (None: a folder).
        files: Mutex<BTreeMap<String, (PathBuf, Option<&'static str>)>>,
        fault: Mutex<Option<(usize, Fault)>>,
        changes: Mutex<usize>,
        away: Mutex<bool>,
    }

    fn low(p: &Path) -> String {
        p.to_string_lossy().replace('\\', "/").to_lowercase()
    }

    impl Drive {
        fn with(files: &[(&str, &'static str)]) -> Drive {
            let d = Drive::default();
            for dir in ["/d", "/d/sub"] {
                (d.files.lock().unwrap()).insert(dir.into(), (dir.into(), None));
            }
            for (path, bytes) in files {
                d.put(path, bytes);
            }
            d
        }
        fn put(&self, path: &str, bytes: &'static str) {
            let mut files = self.files.lock().unwrap();
            files.insert(low(Path::new(path)), (path.into(), Some(bytes)));
        }
        /// Every file: its path as it is written, and its bytes.
        fn all(&self) -> Vec<(String, &'static str)> {
            (self.files.lock().unwrap().values())
                .filter_map(|(p, b)| Some((p.to_string_lossy().replace('\\', "/"), (*b)?)))
                .collect()
        }
        fn change<T>(&self, work: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
            let n = {
                let mut n = self.changes.lock().unwrap();
                *n += 1;
                *n - 1
            };
            let fault = *self.fault.lock().unwrap();
            match fault.filter(|(at, _)| *at == n).map(|(_, f)| f) {
                None => work(),
                Some(Fault::KilledBefore) => panic!("killed"),
                Some(Fault::KilledAfter) => {
                    let _ = work();
                    panic!("killed")
                }
                Some(Fault::Refused) => Err(io::Error::other("refused")),
                Some(Fault::DoneButError) => {
                    work()?;
                    Err(io::Error::other("said to have failed"))
                }
            }
        }
        fn shift(&self, from: &Path, to: &Path) -> io::Result<()> {
            let mut files = self.files.lock().unwrap();
            let (_, bytes) = files
                .remove(&low(from))
                .ok_or(io::Error::from(io::ErrorKind::NotFound))?;
            files.insert(low(to), (to.to_owned(), bytes));
            Ok(())
        }
    }

    impl Folders for Drive {
        fn covers(&self, _: &Path) -> bool {
            true
        }
        fn stat(&self, path: &Path) -> io::Result<Option<Entry>> {
            if *self.away.lock().unwrap() {
                return Ok(None);
            }
            Ok(
                (self.files.lock().unwrap().get(&low(path))).map(|(_, b)| match b {
                    Some(b) => Entry::File(b.len() as u64),
                    None => Entry::Dir,
                }),
            )
        }
        fn make_dirs(&self, _: &Path) -> io::Result<()> {
            Ok(())
        }
        fn create_new(&self, _: &Path) -> io::Result<std::fs::File> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn open(&self, _: &Path, _: bool) -> io::Result<std::fs::File> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<PathBuf> {
            self.change(|| {
                let mut at = to.to_owned();
                while self.stat(&at)?.is_some() {
                    at.set_file_name(format!("{} (1)", at.file_name().unwrap().to_string_lossy()));
                }
                self.shift(from, &at)?;
                Ok(at)
            })
        }
        fn move_into(&self, from: &Path, dir: &Path) -> io::Result<()> {
            self.change(|| {
                let to = dir.join(from.file_name().unwrap());
                if self.stat(&to)?.is_some() {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                self.shift(from, &to)
            })
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            self.change(|| match self.files.lock().unwrap().remove(&low(path)) {
                Some(_) => Ok(()),
                None => Err(io::ErrorKind::NotFound.into()),
            })
        }
    }

    fn start(steps: &Steps, drive: &Drive) -> usize {
        *drive.fault.lock().unwrap() = None;
        steps.finish(&|_| drive as &dyn Folders, &|_| false)
    }

    /// Whatever change of a replace or a rename of the letters' case goes wrong, and however: no
    /// file is lost. After the next start both are there under names of the user's, or the new
    /// one is in the old one's place; nothing of MDM's is left, and no record.
    #[test]
    fn whatever_goes_wrong_no_file_is_lost() {
        let cases = [
            ("/d/new.bin", "/d/old.bin", true),
            ("/d/a.bin", "/d/sub/a.bin", true),
            ("/d/film.mkv", "/d/Film.mkv", false),
            ("/d/sub/film.mkv", "/d/SUB/film.mkv", false),
        ];
        for (from, to, replaces) in cases {
            for at in 0..8 {
                for fault in [
                    Fault::KilledBefore,
                    Fault::KilledAfter,
                    Fault::Refused,
                    Fault::DoneButError,
                ] {
                    let what = format!("{from} to {to}, change {at}: {fault:?}");
                    let kept = tempfile::tempdir().unwrap();
                    let steps = Steps::new(kept.path().to_owned());
                    let drive = Drive::with(&[(from, "the new one")]);
                    if replaces {
                        drive.put(to, "old");
                    }
                    *drive.fault.lock().unwrap() = Some((at, fault));
                    let done = catch_unwind(AssertUnwindSafe(|| {
                        rename_in(&drive, Some(&steps), Path::new(from), Path::new(to))
                    }));
                    start(&steps, &drive);
                    let all = drive.all();
                    let has = |b: &str| all.iter().filter(|(_, x)| *x == b).count();
                    assert_eq!(has("the new one"), 1, "{what}: {all:?}");
                    let finished = all.iter().any(|(p, b)| {
                        low(Path::new(p)) == to.to_lowercase() && *b == "the new one"
                    });
                    if replaces {
                        assert!(has("old") == 1 || finished, "{what}: {all:?}");
                    }
                    if matches!(done, Ok(Ok(()))) {
                        assert!(finished, "{what}: said done: {all:?}");
                    }
                    if matches!(done, Ok(Err(_))) {
                        assert!(!replaces || has("old") == 1, "{what}: {all:?}");
                    }
                    assert!(
                        all.iter().all(|(p, _)| !p.contains(".mdm.")),
                        "{what}: {all:?}"
                    );
                    let left = std::fs::read_dir(kept.path()).unwrap().count();
                    assert_eq!(left, 0, "{what}: a record is left");
                }
            }
        }
    }

    /// The drive isn't there at the next start: the record waits, and the start after it settles
    /// the step.
    #[test]
    fn a_step_waits_for_its_drive() {
        let kept = tempfile::tempdir().unwrap();
        let steps = Steps::new(kept.path().to_owned());
        let drive = Drive::with(&[("/d/new.bin", "the new one"), ("/d/old.bin", "old")]);
        *drive.fault.lock().unwrap() = Some((0, Fault::KilledAfter));
        let (from, to) = (Path::new("/d/new.bin"), Path::new("/d/old.bin"));
        let killed = AssertUnwindSafe(|| rename_in(&drive, Some(&steps), from, to));
        assert!(catch_unwind(killed).is_err());
        *drive.away.lock().unwrap() = true;
        assert_eq!(start(&steps, &drive), 0);
        *drive.away.lock().unwrap() = false;
        assert_eq!(start(&steps, &drive), 1);
        assert!(drive.all().contains(&("/d/old.bin".into(), "old")));
    }

    /// Without a record nothing is set aside, and a file that only has such a name is left alone.
    #[test]
    fn nothing_is_done_by_a_name_alone() {
        let kept = tempfile::tempdir().unwrap();
        let steps = Steps::new(kept.path().to_owned());
        let files = [
            ("/d/new.bin", "the new one"),
            ("/d/old.bin", "old"),
            ("/d/theirs.bin.mdm.old", "theirs"),
            ("/d/theirs.bin.mdm.part", "theirs too"),
        ];
        let drive = Drive::with(&files);
        let before = drive.all();
        let (from, to) = (Path::new("/d/new.bin"), Path::new("/d/old.bin"));
        assert!(rename_in(&drive, None, from, to).is_err());
        assert_eq!(start(&steps, &drive), 0);
        assert_eq!(drive.all(), before);
    }

    /// A copy cut short: the part file it was written down with goes, unless a download in the
    /// list has it by now.
    #[test]
    fn a_copy_cut_short_leaves_only_what_is_a_downloads() {
        for claimed in [false, true] {
            let kept = tempfile::tempdir().unwrap();
            let steps = Steps::new(kept.path().to_owned());
            let drive = Drive::with(&[]);
            let part = Path::new("/d/a.bin.mdm.part");
            let noted = copy_note_in(&drive, &steps, part).unwrap();
            drive.put("/d/a.bin.mdm.part", "half");
            // One that is there already is somebody's: no copy begins.
            assert!(copy_note_in(&drive, &steps, part).is_err());
            drop(noted);
            assert_eq!(steps.finish(&|_| &drive as &dyn Folders, &|_| claimed), 1);
            assert_eq!(drive.all().len(), usize::from(claimed));
        }
    }
}
