//! Which of the files under a video's name are that download's own.
//!
//! A video that failed or was stopped goes on under the name it had, from what it left there.
//! Another program (or a download no longer listed) can have saved a file of that name since:
//! yt-dlp writes over the subtitles there, and takes a finished `<stem>.mp4` for its own. So a
//! download notes, as it ends, what there is of it, and asks before it goes on
//! ([`OwnFiles::theirs`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// A file of a download, by what follows `<stem>.` in its name (lower case): it is still its own
/// after the download was renamed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnFile {
    pub rest: String,
    /// A finished file's size, and when it was written (milliseconds since 1970): another file
    /// in its place is told by them. None for one still being written, known by its name alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<(u64, u64)>,
}

/// The files in `dir` that a video saved as `stem` writes or would take for its own: those an
/// unfinished run leaves, and the finished ones. Not every `<stem>.*`: "Talk 1" is not the start
/// of "Talk 1.5 live".
pub fn found(dir: &Path, stem: &str) -> Vec<OwnFile> {
    let working = crate::video::own_files(dir, stem, false);
    let outputs = crate::video::own_files(dir, stem, true);
    let prefix = format!("{}.", stem.to_lowercase());
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut found: Vec<OwnFile> = entries
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            let rest = name.strip_prefix(&prefix)?.to_owned();
            let path = e.path();
            if working.contains(&path) {
                return Some(OwnFile {
                    rest,
                    finished: None,
                });
            }
            if rest.contains('.') && !outputs.contains(&path) {
                return None;
            }
            // Asked of the file, not of the folder's list, which Windows brings up to date late.
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let time = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH);
            let time = time.map_or(0, |t| t.as_millis() as u64);
            Some(OwnFile {
                rest,
                finished: Some((meta.len(), time)),
            })
        })
        .collect();
    found.sort_by(|a, b| a.rest.cmp(&b.rest));
    found
}

/// Whether all that is there now is what the download itself had left (`own`): each finished file
/// as it left it; and of the unfinished ones at least one it had, since MDM gives no other video
/// a name that has files.
pub fn all_own(now: &[OwnFile], own: &[OwnFile]) -> bool {
    let finished_known = now
        .iter()
        .filter(|f| f.finished.is_some())
        .all(|f| own.contains(f));
    let mut parts = now.iter().filter(|f| f.finished.is_none()).peekable();
    finished_known && (parts.peek().is_none() || parts.any(|f| own.contains(f)))
}

/// What a download left under its name, noted as its job ends: shared by the job, which notes it
/// on its own thread, and the row, which keeps it in the list.
#[derive(Clone, Debug, Default)]
pub struct OwnFiles(Arc<(Mutex<Noted>, Condvar)>);

#[derive(Debug, Default)]
struct Noted {
    /// Its job hasn't ended.
    running: bool,
    /// None: not known (never run, or the program ended before its job did).
    files: Option<Vec<OwnFile>>,
}

impl OwnFiles {
    /// For a job that starts now: [`Ending`] notes the files when it is dropped.
    pub(crate) fn starting(dir: &Path, stem: &str) -> (OwnFiles, Ending) {
        let own = OwnFiles::default();
        own.lock().running = true;
        let ending = Ending {
            own: own.clone(),
            dir: dir.to_owned(),
            stem: stem.to_owned(),
        };
        (own, ending)
    }

    fn lock(&self) -> MutexGuard<'_, Noted> {
        self.0.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Nothing noted: not written in the list.
    pub fn is_unknown(&self) -> bool {
        self.lock().files.is_none()
    }

    /// Whether `dir` holds a file under `stem` that this download didn't leave there. `kept`: its
    /// own whatever is noted. Reads the folder, and waits a moment for a job that is ending:
    /// never on the window's thread.
    ///
    /// When nothing is noted (a list of an older version, a power cut), unfinished files are
    /// taken for its own, and subtitles beside them, which yt-dlp saves first; a finished video,
    /// or subtitles alone, are not.
    pub fn theirs(&self, dir: &Path, stem: &str, kept: &[PathBuf]) -> bool {
        let (_, ended) = &*self.0;
        let noted = ended
            .wait_timeout_while(self.lock(), Duration::from_secs(10), |n| n.running)
            .unwrap_or_else(|e| e.into_inner())
            .0
            .files
            .clone();
        let kept: Vec<String> = kept
            .iter()
            .filter(|k| k.parent() == Some(dir))
            .filter_map(|k| Some(k.file_name()?.to_string_lossy().to_lowercase()))
            .collect();
        let mut now = found(dir, stem);
        let stem = stem.to_lowercase();
        now.retain(|f| !kept.contains(&format!("{stem}.{}", f.rest)));
        match noted {
            Some(own) => !all_own(&now, &own),
            None => {
                let part_way = now.iter().any(|f| f.finished.is_none());
                now.iter()
                    .any(|f| f.finished.is_some() && !(part_way && f.rest.contains('.')))
            }
        }
    }
}

impl Serialize for OwnFiles {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.lock().files.serialize(s)
    }
}

impl<'de> Deserialize<'de> for OwnFiles {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let own = OwnFiles::default();
        own.lock().files = Deserialize::deserialize(d)?;
        Ok(own)
    }
}

/// Held by a job's thread to its end, however that comes.
pub(crate) struct Ending {
    own: OwnFiles,
    dir: PathBuf,
    stem: String,
}

impl Drop for Ending {
    fn drop(&mut self) {
        let files = found(&self.dir, &self.stem);
        let mut noted = self.own.lock();
        noted.files = Some(files);
        noted.running = false;
        self.own.0.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a job left is known again: also from the list, and under another name.
    #[test]
    fn what_a_job_left_is_its_own_and_nothing_else_is() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let put = |name: &str, text: &str| std::fs::write(d.join(name), text).unwrap();
        let away = |name: &str| std::fs::remove_file(d.join(name)).unwrap();
        // Failed before it wrote anything.
        let (own, ending) = OwnFiles::starting(d, "Talk");
        drop(ending);
        assert!(!own.theirs(d, "Talk", &[]), "nothing is there");
        for other in ["Talk.mp4", "talk.en.srt", "Talk.f137.mp4.mdm.part"] {
            put(other, "another's");
            assert!(own.theirs(d, "Talk", &[]), "{other}");
            away(other);
        }
        put("Talk.5 live.srt", "another title's");
        put("Talk.12 overview.en.srt", "another title's");
        assert!(!own.theirs(d, "Talk", &[]));

        // Stopped part-way, a language's subtitles saved.
        let (own, ending) = OwnFiles::starting(d, "Talk");
        put("Talk.en.srt", "its own");
        put("Talk.f137.mp4.mdm.part", "its own");
        drop(ending);
        let listed = serde_json::to_string(&own).unwrap();
        let own: OwnFiles = serde_json::from_str(&listed).unwrap();
        assert!(!own.is_unknown() && !own.theirs(d, "Talk", &[]));
        put("Talk.mp4", "another's");
        assert!(own.theirs(d, "Talk", &[]), "a finished file beside its own");
        assert!(!own.theirs(d, "Talk", &[d.join("Talk.mp4")]), "kept by it");
        away("Talk.mp4");
        put("Talk.en.srt", "another's, in its place");
        assert!(own.theirs(d, "Talk", &[]));
    }

    /// The job itself notes them, whatever ends it (here: no such yt-dlp).
    #[test]
    fn a_job_notes_what_it_left() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join("Talk.en.srt"), "its own, of an earlier run").unwrap();
        let job = crate::video::VideoJob::start(
            &d.join("no-such-yt-dlp"),
            "https://video.example/talk",
            "b",
            d,
            "Talk",
            None,
            None,
            None,
            &Default::default(),
            &Default::default(),
            None,
        )
        .unwrap();
        // Waits for its end.
        assert!(!job.own_files().theirs(d, "Talk", &[]));
        assert!(!job.own_files().is_unknown());
        std::fs::write(d.join("Talk.mp4"), "another's").unwrap();
        assert!(job.own_files().theirs(d, "Talk", &[]));
    }

    /// Nothing noted: what is unfinished goes on, a finished file isn't taken.
    #[test]
    fn with_nothing_noted_a_finished_file_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let put = |name: &str| std::fs::write(d.join(name), "x").unwrap();
        let own = OwnFiles::default();
        assert!(own.is_unknown() && !own.theirs(d, "Talk", &[]));
        put("Talk.en.srt");
        assert!(own.theirs(d, "Talk", &[]), "subtitles alone");
        put("Talk.f137.mp4.part");
        assert!(!own.theirs(d, "Talk", &[]), "a video part-way");
        put("Talk.mp4");
        assert!(own.theirs(d, "Talk", &[]), "a finished video");
    }
}
