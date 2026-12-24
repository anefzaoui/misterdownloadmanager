//! Videos saved into a folder reached through a document provider (#2736): on Android, a folder
//! picked on an SD card or a USB drive can be written only through the access the picker granted
//! ([`mdm_engine::docs`]), and yt-dlp, ffmpeg and MDM's engine's streams work by path. Such a
//! video is made in a folder of its own in MDM's storage ([`Stage`]), where every step works and a
//! Stop resumes as anywhere, then copied into the folder chosen: each file first as MDM's part file
//! there, named once all are whole. When the copy can't be made (the drive is full or gone) the
//! finished video stays in the stage, noted, and starting again only copies it.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use mdm_engine::{docs, naming};
use serde::{Deserialize, Serialize};

/// The note of a finished video in its stage. Its name can't be a video's: yt-dlp's and MDM's
/// files there all begin with the video's name and a dot, a space or a dash.
const NOTE: &str = "finished.mdm";

/// One video's own folder in MDM's storage.
#[derive(Debug, Clone)]
pub struct Stage {
    /// Where it is made.
    pub dir: PathBuf,
    /// Where it goes, and its name there, without an extension.
    folder: PathBuf,
    stem: String,
    /// What was chosen (the quality, the subtitles, the part, the container), in one text: a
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
/// files takes from MDM's storage. None for a folder written by path.
pub fn files(folder: &Path, stem: &str) -> Vec<PathBuf> {
    match root() {
        Some(root) if docs::covered(folder) => files_in(&dir_in(&root, folder, stem)),
        _ => Vec::new(),
    }
}

/// The stages of no video in the list removed (`listed`: each one's folder and name): nobody
/// sees them, and a video can be large. At the start, before any download; how many went.
pub fn sweep<'a>(listed: impl IntoIterator<Item = (&'a Path, &'a str)>) -> usize {
    root().map_or(0, |root| sweep_in(&root, listed))
}

fn sweep_in<'a>(root: &Path, listed: impl IntoIterator<Item = (&'a Path, &'a str)>) -> usize {
    let kept: std::collections::HashSet<PathBuf> = listed
        .into_iter()
        .map(|(folder, stem)| dir_in(root, folder, stem))
        .collect();
    (std::fs::read_dir(root).into_iter().flatten())
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !kept.contains(&e.path()))
        .filter(|e| std::fs::remove_dir_all(e.path()).is_ok())
        .count()
}

impl Stage {
    /// The stage of the video `stem` that goes into `folder`; None when `folder` is written by
    /// path, where the video is made in place.
    pub fn of(folder: &Path, stem: &str, choice: String) -> Option<Stage> {
        if !docs::covered(folder) {
            return None;
        }
        Some(Stage {
            dir: dir_in(&root()?, folder, stem),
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
        std::fs::write(self.dir.join(NOTE), serde_json::to_vec(&note)?)
    }

    /// The video an earlier run finished here and couldn't copy, when it is what is asked for.
    pub fn finished(&self) -> Option<Finished> {
        let note: Note = serde_json::from_slice(&std::fs::read(self.dir.join(NOTE)).ok()?).ok()?;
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
                "The video is downloaded, but it couldn't be saved in {}: {e}. Resume saves it without downloading it again",
                self.folder.display()
            ))
        };
        let unfinished = crate::video::own_files(&self.dir, &self.stem, false);
        let from: Vec<PathBuf> = files_in(&self.dir)
            .into_iter()
            .filter(|f| !unfinished.contains(f) && f.file_name() != Some(NOTE.as_ref()))
            .collect();
        docs::create_dir_all(&self.folder).map_err(failed)?;
        // Beside a name that is free, its part file may be this video's (a copy cut short); beside
        // a numbered one it may be another download's, so that name is passed over.
        let (to, parts) = (0u32..1000)
            .find_map(|n| {
                let stem = match n {
                    0 => self.stem.clone(),
                    n => format!("{} ({n})", self.stem),
                };
                let to: Vec<PathBuf> = (from.iter())
                    .map(|f| f.file_name().unwrap_or_default().to_string_lossy())
                    .map(|name| self.folder.join(self.named(&name, &stem)))
                    .collect();
                let parts: Vec<PathBuf> = to.iter().map(|p| naming::part_path(p)).collect();
                let taken = to.iter().any(|p| docs::exists(p))
                    || (n > 0 && parts.iter().any(|p| docs::exists(p)));
                (!taken).then_some((to, parts))
            })
            .ok_or_else(|| failed(io::ErrorKind::AlreadyExists.into()))?;
        let mut named = 0;
        let mut copy_all = || {
            for (f, part) in from.iter().zip(&parts) {
                if !copy(f, part, stopped).map_err(failed)? {
                    return Err(Unplaced::Stopped);
                }
            }
            for (part, to) in parts.iter().zip(&to) {
                let renamed = docs::rename_new(part, to)
                    .unwrap_or_else(|| Err(io::ErrorKind::PermissionDenied.into()));
                let at = renamed.map_err(failed)?;
                if at != *to {
                    // Named otherwise by the drive: not the file said to be there.
                    let _ = docs::remove_file(&at);
                    return Err(failed(io::ErrorKind::AlreadyExists.into()));
                }
                named += 1;
            }
            Ok(())
        };
        if let Err(e) = copy_all() {
            // Only what was made here: the names given, the part files not yet named.
            for made in to[..named].iter().chain(&parts[named..]) {
                let _ = docs::remove_file(made);
            }
            return Err(e);
        }
        if let Err(e) = std::fs::remove_dir_all(&self.dir) {
            tracing::warn!("a saved video's working folder stays: {e}");
        }
        Ok(from.into_iter().zip(to).collect())
    }
}

/// `from` copied to the part file `to`, whole and on the disk when it returns; false when
/// `stopped` said so on the way.
fn copy(from: &Path, to: &Path, stopped: &dyn Fn() -> bool) -> io::Result<bool> {
    let mut read = std::fs::File::open(from)?;
    let mut write = docs::create_truncate(to)?;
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
    write.sync_all()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The provider of these tests: it covers the folders whose name begins with `ROOT` (in the
    /// temporary folder), and can't write a file called `....full` (the drive is full).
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
            std::fs::rename(from, to)?;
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
    /// a number whose part file is another download's; its own part file, of a copy cut short, is
    /// made anew.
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

        let (_own, _drive, stage) = staged(&["Talk.mp4"]);
        std::fs::create_dir_all(&stage.folder).unwrap();
        std::fs::write(stage.folder.join("Talk.mp4.mdm.part"), "a longer copy cut").unwrap();
        stage.place(&|| false).unwrap();
        assert_eq!(names(&stage.folder), ["Talk.mp4"]);
        assert_eq!(
            std::fs::read(stage.folder.join("Talk.mp4")).unwrap(),
            b"Talk.mp4"
        );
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
        assert_eq!(files_in(&stage.dir).len(), 3);
    }

    /// Only the stages of no listed video go; a name's letter case doesn't matter.
    #[test]
    fn a_stage_of_no_video_in_the_list_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let folder = Path::new("/storage/4A60-E415/Films");
        for stem in ["Talk", "Gone"] {
            let dir = dir_in(root.path(), folder, stem);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("a.part"), b"x").unwrap();
        }
        assert_eq!(sweep_in(root.path(), [(folder, "TALK")]), 1);
        assert!(dir_in(root.path(), folder, "Talk").is_dir());
        assert!(!dir_in(root.path(), folder, "Gone").exists());
    }
}
