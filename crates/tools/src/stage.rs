//! Videos saved into a folder reached through a document provider (#2736): on Android, a folder
//! picked on an SD card or a USB drive can be written only through the access the picker granted
//! ([`mdm_engine::docs`]), and yt-dlp, ffmpeg and MDM's engine's streams work by path. Such a
//! video is made in a folder of its own in MDM's storage ([`Stage`]), where every step works and a
//! Stop resumes as anywhere, then copied into the folder chosen: each file first as MDM's part file
//! there, named once all are whole. When the copy can't be made (the drive is full or gone) the
//! finished video stays in the stage, noted, and starting again only copies it.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use mdm_engine::{docs, naming};
use serde::{Deserialize, Serialize};

/// The note of a finished video in its stage. Its name can't be a video's: yt-dlp's and MDM's
/// files there all begin with the video's name and a dot, a space or a dash.
const NOTE: &str = "finished.mdm";

/// The record of a copy under way into the video's folder ([`Copying`]).
const COPYING: &str = "copying.mdm";

/// A stage no row in the list has any more is kept this long after its last change: the list may
/// be an older one than the videos (one put back from its backup).
const KEPT: Duration = Duration::from_secs(14 * 24 * 3600);

/// One video's own folder in MDM's storage.
#[derive(Debug, Clone)]
pub struct Stage {
    /// Where it is made.
    pub dir: PathBuf,
    /// Where it goes, and its name there, without an extension.
    folder: PathBuf,
    stem: String,
    /// What was chosen (the page's address, the quality, the subtitles, the part, the container), in one text: a
    /// finished video is copied as it is only for the same choice.
    choice: String,
}

/// A finished video: its file, and the files of its chapters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finished {
    pub file: PathBuf,
    pub chapters: Vec<PathBuf>,
}

/// The finished video as its stage's note says it.
#[derive(Serialize, Deserialize)]
struct Note {
    choice: String,
    video: Finished,
}

/// The files a copy makes in the video's folder, written down before each is made: what a copy
/// cut short left there is known by this record only, never by its name.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Copying {
    parts: Vec<PathBuf>,
}

/// Why a finished video isn't in its folder; it is still whole in its stage.
#[derive(Debug, PartialEq)]
pub enum Unplaced {
    Stopped,
    Failed(String),
}

/// The folder that holds the stages, in MDM's data folder.
fn root() -> Option<PathBuf> {
    mdm_ipc::data_dir().map(|d| d.join("videos"))
}

/// The stage's folder in `root` for the video `stem` saved in `folder`, letter case aside (as a
/// drive's names are).
fn dir_in(root: &Path, folder: &Path, stem: &str) -> PathBuf {
    use sha2::Digest;
    let place = folder.join(stem).to_string_lossy().to_lowercase();
    let hash = sha2::Sha256::digest(place.as_bytes());
    root.join(
        hash[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
}

/// The stage's folder in `root` of the video that is to be `dest`.
fn dir_of(root: &Path, dest: &Path) -> PathBuf {
    let folder = dest.parent().unwrap_or(Path::new(""));
    dir_in(root, folder, &stem_of(dest))
}

fn stem_of(dest: &Path) -> String {
    (dest.file_stem().unwrap_or_default().to_string_lossy()).into_owned()
}

/// The name of a file of the video `old` once the video is called `new`; None when it stays. One
/// renamed already (a move cut short that is gone on with) isn't renamed again.
fn renamed(name: &str, old: &str, new: &str) -> Option<String> {
    if old == new || new.starts_with(old) && name.starts_with(new) {
        return None;
    }
    name.strip_prefix(old).map(|rest| format!("{new}{rest}"))
}

/// The unfinished or not yet copied video that was to be `old` is to be `new`: its stage goes
/// along, whichever folder that is. False when it has none.
pub fn move_to(old: &Path, new: &Path) -> io::Result<bool> {
    root().map_or(Ok(false), |root| move_in(&root, old, new))
}

fn move_in(root: &Path, old: &Path, new: &Path) -> io::Result<bool> {
    let (from, to) = (dir_of(root, old), dir_of(root, new));
    if from != to && from.is_dir() {
        if !files_in(&to).is_empty() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        // An empty one gives way; anything else in it keeps it, and the rename fails.
        let _ = std::fs::remove_dir(&to);
        std::fs::rename(&from, &to)?;
    }
    if !to.is_dir() {
        return Ok(false);
    }
    let (was, is) = (stem_of(old), stem_of(new));
    for file in files_in(&to) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if let Some(name) = renamed(&name, &was, &is) {
            std::fs::rename(&file, to.join(name))?;
        }
    }
    if let Some(mut note) = read_note(&to) {
        let here = |p: &Path| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            to.join(renamed(&name, &was, &is).unwrap_or_else(|| name.clone().into_owned()))
        };
        note.video = Finished {
            file: here(&note.video.file),
            chapters: note.video.chapters.iter().map(|c| here(c)).collect(),
        };
        craft_atomic::atomic_write(&to.join(NOTE), &serde_json::to_vec(&note)?)?;
    }
    Ok(true)
}

/// [`move_to`] cut short by MDM's end, at the next start: gone on with when it had begun. Where
/// the video is to be now.
pub fn settle(old: &Path, new: &Path) -> PathBuf {
    let Some(root) = root() else {
        return old.to_owned();
    };
    let begun = !dir_of(&root, old).is_dir() || dir_of(&root, old) == dir_of(&root, new);
    if begun && matches!(move_in(&root, old, new), Ok(true)) {
        new.to_owned()
    } else {
        old.to_owned()
    }
}

fn read_note(dir: &Path) -> Option<Note> {
    serde_json::from_slice(&std::fs::read(dir.join(NOTE)).ok()?).ok()
}

/// The files in `dir`; none when it isn't there.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = (std::fs::read_dir(dir).into_iter().flatten())
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

/// Everything made so far of the video `stem` that goes into `folder`: what deleting it with its
/// files takes from MDM's storage. None for a video made in its folder.
pub fn files(folder: &Path, stem: &str) -> Vec<PathBuf> {
    root().map_or(Vec::new(), |root| files_in(&dir_in(&root, folder, stem)))
}

/// The unfinished stages of no video in the list removed (`listed`: each one's place) once they
/// are [`KEPT`] long: nobody sees them, and they can be large. A finished video stays. At the
/// start, before any download; how many went.
pub fn sweep<'a>(listed: impl IntoIterator<Item = &'a Path>) -> usize {
    root().map_or(0, |root| sweep_in(&root, listed, KEPT))
}

fn sweep_in<'a>(root: &Path, listed: impl IntoIterator<Item = &'a Path>, kept: Duration) -> usize {
    let theirs: std::collections::HashSet<PathBuf> =
        listed.into_iter().map(|dest| dir_of(root, dest)).collect();
    // A time that can't be read, or is still to come, isn't old.
    let old = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age >= kept))
    };
    let mut gone = 0;
    for dir in (std::fs::read_dir(root).into_iter().flatten())
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|dir| !theirs.contains(dir))
    {
        if dir.join(NOTE).exists() {
            tracing::info!("a finished video of no row in the list stays in MDM's storage");
        } else if old(&dir)
            && files_in(&dir).iter().all(|f| old(f))
            && std::fs::remove_dir_all(&dir).is_ok()
        {
            gone += 1;
        }
    }
    gone
}

impl Stage {
    /// The stage of the video `stem` that goes into `folder`; None when `folder` is written by
    /// path, where the video is made in place, unless it was begun in a stage and moved there
    /// since ([`move_to`]).
    pub fn of(folder: &Path, stem: &str, choice: String) -> Option<Stage> {
        let dir = dir_in(&root()?, folder, stem);
        if !docs::covered(folder) && files_in(&dir).is_empty() {
            return None;
        }
        Some(Stage {
            dir,
            folder: folder.to_owned(),
            stem: stem.to_owned(),
            choice,
        })
    }

    /// Its folder, made.
    pub fn make(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)
    }

    /// The video is finished: noted, for a start again after a copy that failed.
    pub fn note(&self, video: &Finished) -> io::Result<()> {
        let note = Note {
            choice: self.choice.clone(),
            video: video.clone(),
        };
        craft_atomic::atomic_write(&self.dir.join(NOTE), &serde_json::to_vec(&note)?)
    }

    /// The video an earlier run finished here and couldn't copy, when it is what is asked for.
    pub fn finished(&self) -> Option<Finished> {
        let note = read_note(&self.dir)?;
        let here = note.choice == self.choice
            && note.video.file.parent() == Some(&self.dir)
            && note.video.file.is_file();
        here.then_some(note.video)
    }

    /// `name` for the video called `stem` there instead of its own.
    fn named(&self, name: &str, stem: &str) -> String {
        match name.strip_prefix(&self.stem) {
            Some(rest) => format!("{stem}{rest}"),
            None if stem == self.stem => name.to_owned(),
            None => format!("{stem} {name}"),
        }
    }

    /// Copy the finished video and every file saved with it (subtitles, chapters, a recording
    /// kept aside) into its folder, and remove the stage. A taken name is never written over: all
    /// of them are numbered alike. `stopped` is asked as the bytes go. Where each file is now, by
    /// where it was; on any error nothing of it is left in the folder.
    pub fn place(&self, stopped: &dyn Fn() -> bool) -> Result<Vec<(PathBuf, PathBuf)>, Unplaced> {
        let failed = |e: io::Error| {
            Unplaced::Failed(format!(
                "The video is downloaded, but it couldn't be saved in {}: {e}. Resume saves it without downloading it again, in another folder if you move it there first",
                self.folder.display()
            ))
        };
        let unfinished = crate::video::own_files(&self.dir, &self.stem, false);
        let from: Vec<PathBuf> = files_in(&self.dir)
            .into_iter()
            .filter(|f| {
                let name = f.file_name().unwrap_or_default();
                !unfinished.contains(f) && name != NOTE && name != COPYING
            })
            .collect();
        docs::create_dir_all(&self.folder).map_err(failed)?;
        let mut copying = self.cut_short();
        // A name is free when nothing is there, no part file or resume state of another download
        // is beside it, and nothing of MDM holds it: held from here until the files have it.
        let free = |p: &Path| {
            !docs::exists(p)
                && !docs::exists(&naming::part_path(p))
                && !docs::exists(&mdm_engine::state::state_path(p))
        };
        let (to, _held) = (0u32..1000)
            .find_map(|n| {
                let stem = match n {
                    0 => self.stem.clone(),
                    n => format!("{} ({n})", self.stem),
                };
                let to: Vec<PathBuf> = (from.iter())
                    .map(|f| f.file_name().unwrap_or_default().to_string_lossy())
                    .map(|name| self.folder.join(self.named(&name, &stem)))
                    .collect();
                let held: Option<Vec<_>> = to.iter().map(|p| naming::reserve(p)).collect();
                (to.iter().all(|p| free(p))).then_some((to, held?))
            })
            .ok_or_else(|| failed(io::ErrorKind::AlreadyExists.into()))?;
        // What this copy has made there: taken back when it isn't done whole.
        let mut made: Vec<PathBuf> = Vec::new();
        let mut copy_all = || {
            for (f, to) in from.iter().zip(&to) {
                let part = naming::part_path(to);
                copying.parts.push(part.clone());
                self.note_copying(&copying).map_err(failed)?;
                let write = docs::create_new(&part).map_err(|e| {
                    // Not made by this copy: whatever is there isn't its to delete, ever.
                    copying.parts.pop();
                    failed(e)
                })?;
                made.push(part);
                if !copy(f, write, stopped).map_err(failed)? {
                    return Err(Unplaced::Stopped);
                }
            }
            for (f, part) in from.iter().zip(&made) {
                if docs::len(f).ok() != docs::len(part).ok() {
                    return Err(failed(io::ErrorKind::UnexpectedEof.into()));
                }
            }
            for (part, to) in made.iter_mut().zip(&to) {
                let len = docs::len(part).map_err(failed)?;
                let at = match rename_new(part, to) {
                    // Done all the same: the part file is gone, and the file is there whole.
                    Err(_) if !docs::exists(part) && docs::len(to).is_ok_and(|n| n == len) => {
                        to.clone()
                    }
                    done => done.map_err(failed)?,
                };
                *part = at;
                if part != to {
                    // Named otherwise by the drive: not the file said to be there.
                    return Err(failed(io::ErrorKind::AlreadyExists.into()));
                }
            }
            Ok(())
        };
        let done = copy_all();
        if let Err(e) = done {
            for file in &made {
                let _ = docs::remove_file(file);
            }
            copying.parts.retain(|p| docs::exists(p));
            let _ = self.note_copying(&copying);
            return Err(e);
        }
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            tracing::warn!("a saved video's working folder stays: {e}");
        }
        Ok(from.into_iter().zip(to).collect())
    }

    /// The part files an earlier copy was cut short in, by its record, removed; what couldn't be
    /// stays in the record.
    fn cut_short(&self) -> Copying {
        let mut copying: Copying = (std::fs::read(self.dir.join(COPYING)).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        copying.parts.retain(|part| {
            docs::remove_file(part).is_err_and(|e| e.kind() != io::ErrorKind::NotFound)
        });
        copying
    }

    /// The record as it is now; none when no part file is left.
    fn note_copying(&self, copying: &Copying) -> io::Result<()> {
        let record = self.dir.join(COPYING);
        if copying.parts.is_empty() {
            return match std::fs::remove_file(&record) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        craft_atomic::atomic_write(&record, &serde_json::to_vec(copying)?)
    }
}

/// The part file `part` named `to`, which is free: through the folder's access or by path. Where
/// it is now.
fn rename_new(part: &Path, to: &Path) -> io::Result<PathBuf> {
    docs::rename_new(part, to).unwrap_or_else(|| {
        if to.exists() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        std::fs::rename(part, to).map(|()| to.to_owned())
    })
}

/// `from` copied into the new file `write`, whole and on the disk when it returns; false when
/// `stopped` said so on the way.
fn copy(from: &Path, mut write: std::fs::File, stopped: &dyn Fn() -> bool) -> io::Result<bool> {
    let mut read = std::fs::File::open(from)?;
    let mut block = vec![0u8; 1 << 20];
    loop {
        if stopped() {
            return Ok(false);
        }
        match read.read(&mut block) {
            Ok(0) => break,
            Ok(n) => write.write_all(&block[..n])?,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    mdm_engine::disk::flush(&write)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The provider of these tests: it covers the folders whose name begins with `ROOT` (in the
    /// temporary folder), can't write a file called `....full` (the drive is full), says a rename
    /// of `....fails` failed though it was done, and is killed renaming `....killed`.
    struct Drive;
    const ROOT: &str = "mdm-stage-test-";

    impl docs::Folders for Drive {
        fn covers(&self, path: &Path) -> bool {
            path.components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with(ROOT))
        }
        fn stat(&self, path: &Path) -> io::Result<Option<docs::Entry>> {
            Ok(std::fs::metadata(path).ok().map(|m| match m.is_dir() {
                true => docs::Entry::Dir,
                false => docs::Entry::File(m.len()),
            }))
        }
        fn make_dirs(&self, dir: &Path) -> io::Result<()> {
            std::fs::create_dir_all(dir)
        }
        fn create_new(&self, path: &Path) -> io::Result<std::fs::File> {
            if path.to_string_lossy().contains(".full") {
                return Err(io::ErrorKind::StorageFull.into());
            }
            std::fs::File::create_new(path)
        }
        fn open(&self, path: &Path, write: bool) -> io::Result<std::fs::File> {
            (std::fs::OpenOptions::new().read(true).write(write)).open(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<PathBuf> {
            let name = from.to_string_lossy();
            assert!(!name.contains(".killed"), "killed");
            std::fs::rename(from, to)?;
            if name.contains(".fails") {
                return Err(io::Error::other("said to have failed"));
            }
            Ok(to.to_owned())
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            std::fs::remove_file(path)
        }
    }

    /// A stage holding `made` for the video `Talk`, and the folder it goes into.
    fn staged(made: &[&str]) -> (tempfile::TempDir, tempfile::TempDir, Stage) {
        docs::set(Box::new(Drive));
        let own = tempfile::tempdir().unwrap();
        let drive = tempfile::Builder::new().prefix(ROOT).tempdir().unwrap();
        let stage = Stage {
            dir: own.path().join("stage"),
            folder: drive.path().join("Films"),
            stem: "Talk".into(),
            choice: "b".into(),
        };
        stage.make().unwrap();
        for name in made {
            std::fs::write(stage.dir.join(name), name).unwrap();
        }
        (own, drive, stage)
    }

    fn names(dir: &Path) -> Vec<String> {
        (files_in(dir).iter())
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    /// The video and what was saved with it go into the folder; an unfinished stream and the note
    /// don't, and the stage is gone.
    #[test]
    fn a_finished_video_goes_into_its_folder_with_its_files() {
        let (_own, _drive, stage) = staged(&[
            "Talk.mp4",
            "Talk.en.srt",
            "Talk - 001 Intro.mp4",
            "Talk (recording 1).ts",
            "Talk.f137.mp4.part",
        ]);
        let video = Finished {
            file: stage.dir.join("Talk.mp4"),
            chapters: vec![stage.dir.join("Talk - 001 Intro.mp4")],
        };
        stage.note(&video).unwrap();
        assert_eq!(stage.finished(), Some(video));
        let placed = stage.place(&|| false).unwrap();
        assert_eq!(
            names(&stage.folder),
            [
                "Talk (recording 1).ts",
                "Talk - 001 Intro.mp4",
                "Talk.en.srt",
                "Talk.mp4"
            ]
        );
        assert!(placed.contains(&(stage.dir.join("Talk.mp4"), stage.folder.join("Talk.mp4"))));
        assert_eq!(
            std::fs::read(stage.folder.join("Talk.en.srt")).unwrap(),
            b"Talk.en.srt"
        );
        assert!(!stage.dir.exists());
    }

    /// A name taken there is never written over: every file of the video is numbered alike, past
    /// a number whose part file is another download's.
    #[test]
    fn a_taken_name_is_numbered_for_all_the_files() {
        let (_own, _drive, stage) = staged(&["Talk.mp4", "Talk.en.srt"]);
        std::fs::create_dir_all(&stage.folder).unwrap();
        let there = |name: &str| stage.folder.join(name);
        std::fs::write(there("Talk.en.srt"), "the user's").unwrap();
        std::fs::write(there("Talk (1).mp4.mdm.part"), "another's").unwrap();
        stage.place(&|| false).unwrap();
        assert_eq!(
            names(&stage.folder),
            [
                "Talk (1).mp4.mdm.part",
                "Talk (2).en.srt",
                "Talk (2).mp4",
                "Talk.en.srt"
            ]
        );
        assert_eq!(std::fs::read(there("Talk.en.srt")).unwrap(), b"the user's");
    }

    /// A part file of the same name that no record says is the copy's is somebody's: neither
    /// written over nor deleted. One of a copy MDM was killed in goes, by its record.
    #[test]
    fn only_a_recorded_part_file_is_the_copys() {
        let (_own, _drive, stage) = staged(&["Talk.mp4"]);
        std::fs::create_dir_all(&stage.folder).unwrap();
        std::fs::write(stage.folder.join("Talk.mp4.mdm.part"), "another's").unwrap();
        stage.place(&|| false).unwrap();
        assert_eq!(names(&stage.folder), ["Talk (1).mp4", "Talk.mp4.mdm.part"]);

        let (_own, _drive, stage) = staged(&["Talk.en.srt", "Talk.killed.mp4"]);
        let killed = std::panic::AssertUnwindSafe(|| stage.place(&|| false));
        assert!(std::panic::catch_unwind(killed).is_err());
        assert_eq!(
            names(&stage.folder),
            ["Talk.en.srt", "Talk.killed.mp4.mdm.part"]
        );
        let went = stage.cut_short();
        assert!(went.parts.is_empty());
        assert_eq!(names(&stage.folder), ["Talk.en.srt"]);
        assert_eq!(
            files_in(&stage.dir).len(),
            3,
            "the video is whole in its stage"
        );
    }

    /// A name something else of MDM holds (an engine download about to begin) is passed over.
    #[test]
    fn a_name_held_by_another_download_is_passed_over() {
        let (_own, _drive, stage) = staged(&["Talk.mp4"]);
        let held = naming::reserve(&stage.folder.join("Talk.mp4")).unwrap();
        stage.place(&|| false).unwrap();
        drop(held);
        assert_eq!(names(&stage.folder), ["Talk (1).mp4"]);
    }

    /// The drive says the rename failed though it was done: the video is there, and counts.
    #[test]
    fn a_rename_done_but_said_to_have_failed_counts() {
        let (_own, _drive, stage) = staged(&["Talk.fails.mp4"]);
        stage.place(&|| false).unwrap();
        assert_eq!(names(&stage.folder), ["Talk.fails.mp4"]);
        assert!(!stage.dir.exists());
    }

    /// A finished video its drive has no room for goes along to another folder, under another
    /// name, and is copied there; an unfinished one keeps what is downloaded.
    #[test]
    fn a_video_that_cant_be_copied_moves_to_another_folder() {
        let root = tempfile::tempdir().unwrap();
        let phone = tempfile::tempdir().unwrap();
        let old = Path::new("/storage/4A60-E415/Films/Talk.mp4");
        let new = phone.path().join("Talk (1).mp4");
        let made = |dest: &Path| Stage {
            dir: dir_of(root.path(), dest),
            folder: dest.parent().unwrap().to_owned(),
            stem: stem_of(dest),
            choice: "b".into(),
        };
        let stage = made(old);
        stage.make().unwrap();
        for name in [
            "Talk.mp4",
            "Talk.en.srt",
            "Talk - 001 Intro.mp4",
            "Talk.f137.mp4.part",
        ] {
            std::fs::write(stage.dir.join(name), name).unwrap();
        }
        let video = Finished {
            file: stage.dir.join("Talk.mp4"),
            chapters: vec![stage.dir.join("Talk - 001 Intro.mp4")],
        };
        stage.note(&video).unwrap();
        assert!(move_in(root.path(), old, &new).unwrap());
        assert!(!stage.dir.exists());
        // Gone on with after a start: nothing is renamed twice.
        assert!(move_in(root.path(), old, &new).unwrap());
        let there = made(&new);
        assert!(there.dir.join("Talk (1).f137.mp4.part").is_file());
        let video = there.finished().expect("still finished");
        assert_eq!(video.file, there.dir.join("Talk (1).mp4"));
        assert_eq!(video.chapters, [there.dir.join("Talk (1) - 001 Intro.mp4")]);
        there.place(&|| false).unwrap();
        assert_eq!(
            names(phone.path()),
            [
                "Talk (1) - 001 Intro.mp4",
                "Talk (1).en.srt",
                "Talk (1).mp4"
            ]
        );
        assert_eq!(std::fs::read(&new).unwrap(), b"Talk.mp4");
        assert!(!move_in(root.path(), old, &new).unwrap(), "nothing left");
    }

    /// A copy that fails or is stopped leaves nothing in the folder and everything in the stage,
    /// noted as finished: for the same choice only.
    #[test]
    fn a_copy_that_fails_or_stops_keeps_the_video() {
        let (_own, _drive, stage) = staged(&["Talk.en.srt", "Talk.full.mp4"]);
        let video = Finished {
            file: stage.dir.join("Talk.full.mp4"),
            chapters: Vec::new(),
        };
        stage.note(&video).unwrap();
        match stage.place(&|| false) {
            Err(Unplaced::Failed(why)) => assert!(why.contains("Films"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert!(names(&stage.folder).is_empty());
        // Stopped once its first bytes are there.
        let asked = Mutex::new(0);
        let stop = || {
            *asked.lock().unwrap() += 1;
            *asked.lock().unwrap() > 1
        };
        assert_eq!(stage.place(&stop), Err(Unplaced::Stopped));
        assert!(names(&stage.folder).is_empty());
        assert_eq!(stage.finished(), Some(video));
        let other = Stage {
            choice: "ba".into(),
            ..stage.clone()
        };
        assert_eq!(other.finished(), None);
        assert_eq!(
            names(&stage.dir),
            ["Talk.en.srt", "Talk.full.mp4", NOTE],
            "no record of a copy stays once nothing of it is left in the folder"
        );
    }

    /// Only an unfinished stage of no listed video goes, and only once it is old; a name's letter
    /// case doesn't matter.
    #[test]
    fn an_old_stage_of_no_video_in_the_list_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let folder = Path::new("/storage/4A60-E415/Films");
        let dir = |stem: &str| dir_in(root.path(), folder, stem);
        for (stem, file) in [("Talk", "a.part"), ("Gone", "a.part"), ("Whole", NOTE)] {
            std::fs::create_dir_all(dir(stem)).unwrap();
            std::fs::write(dir(stem).join(file), b"x").unwrap();
        }
        let listed = folder.join("TALK.mp4");
        assert_eq!(sweep_in(root.path(), [listed.as_path()], KEPT), 0);
        assert!(dir("Gone").is_dir(), "kept some days");
        assert_eq!(sweep_in(root.path(), [listed.as_path()], Duration::ZERO), 1);
        assert!(dir("Talk").is_dir());
        assert!(!dir("Gone").exists());
        assert!(dir("Whole").is_dir(), "a finished video stays");
    }
}
