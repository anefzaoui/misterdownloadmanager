//! Tests: a finished or unfinished download moved, renamed and replaced in a folder reached
//! through a document provider (Android's folder picked on an SD card or a USB drive, #3243). The
//! fake provider here stands in for Android's: a folder's path (`<temp>/granted/...`) is never on
//! the disk, its files live in `<temp>/backing/...`, so whatever goes by path finds nothing. It
//! makes and renames as Android's does: a taken name gets `name (n).ext` instead.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Once;

use mdm_engine::docs::{Entry, Folders};
use mdm_engine::naming::part_path;

use crate::relocate::{Disk, Gate, move_file, move_unfinished, settle};

/// The start of a test's temporary folder's name: only paths in such a folder are the fake's.
const ROOT: &str = "mdm-granted-test-";

struct Fake;

/// Where the files of `path` are: `<temp>/backing/...` for `<temp>/granted/...`, None elsewhere.
fn backing(path: &Path) -> Option<PathBuf> {
    let parts: Vec<_> = path.components().collect();
    let at = parts.windows(2).position(|w| {
        w[0].as_os_str().to_string_lossy().starts_with(ROOT) && w[1].as_os_str() == "granted"
    })? + 1;
    let mut out: PathBuf = parts[..at].iter().collect();
    out.push("backing");
    out.extend(&parts[at + 1..]);
    Some(out)
}

/// The file of `path` on the disk, letter case aside as on FAT and exFAT, whatever the disk of
/// the tests does; `path` as it is written where nothing is.
fn real(path: &Path) -> io::Result<PathBuf> {
    let at = backing(path).ok_or(io::ErrorKind::PermissionDenied)?;
    let root = at
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "backing"))
        .unwrap();
    let mut out = root.to_owned();
    for name in at.strip_prefix(root).unwrap() {
        let low = name.to_string_lossy().to_lowercase();
        let there = std::fs::read_dir(&out).into_iter().flatten().flatten();
        let named = there
            .map(|e| e.file_name())
            .find(|n| n.to_string_lossy().to_lowercase() == low);
        out.push(named.as_deref().unwrap_or(name));
    }
    Ok(out)
}

/// `done`, or an error all the same for a file with `fails` in its name: a provider that did what
/// it says it couldn't.
fn said(path: &Path, done: io::Result<()>) -> io::Result<()> {
    done?;
    if path.to_string_lossy().contains("fails") {
        return Err(io::Error::other("said to have failed"));
    }
    Ok(())
}

/// `to`, or the provider's free `name (n).ext` beside it.
fn unique(to: &Path) -> PathBuf {
    let name = to.file_name().unwrap().to_string_lossy().into_owned();
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name.as_str(), ""),
    };
    std::iter::once(to.to_owned())
        .chain((1u32..).map(|n| to.with_file_name(format!("{stem} ({n}){ext}"))))
        .find(|p| !p.exists())
        .unwrap()
}

impl Folders for Fake {
    fn covers(&self, path: &Path) -> bool {
        backing(path).is_some()
    }
    fn stat(&self, path: &Path) -> io::Result<Option<Entry>> {
        Ok(std::fs::metadata(real(path)?).ok().map(|m| {
            if m.is_dir() {
                Entry::Dir
            } else {
                Entry::File(m.len())
            }
        }))
    }
    fn make_dirs(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(real(dir)?)
    }
    fn create_new(&self, path: &Path) -> io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(real(path)?)
    }
    fn open(&self, path: &Path, write: bool) -> io::Result<File> {
        std::fs::OpenOptions::new()
            .read(true)
            .write(write)
            .open(real(path)?)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<PathBuf> {
        let mut at = real(to)?;
        at.set_file_name(to.file_name().unwrap());
        // Taken in any letters' case.
        if real(to)?.exists() {
            at = unique(&real(to)?);
        }
        said(from, std::fs::rename(real(from)?, &at))?;
        Ok(to.with_file_name(at.file_name().unwrap()))
    }
    fn move_into(&self, from: &Path, dir: &Path) -> io::Result<()> {
        let to = real(dir)?.join(from.file_name().unwrap());
        if to.exists() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        said(from, std::fs::rename(real(from)?, to))
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        said(path, std::fs::remove_file(real(path)?))
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<(String, Entry)>> {
        (std::fs::read_dir(real(dir)?)?)
            .map(|e| {
                let e = e?;
                let what = if e.file_type()?.is_dir() {
                    Entry::Dir
                } else {
                    Entry::File(e.metadata()?.len())
                };
                Ok((e.file_name().to_string_lossy().into_owned(), what))
            })
            .collect()
    }
}

/// A temporary folder, its `granted` folder reached through the fake provider only, and an
/// ordinary folder `phone` beside it: (the temporary folder, granted, backing, phone).
fn folders() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        assert!(mdm_engine::docs::set(Box::new(Fake)));
        // Beside the test program: it goes with the build.
        let build = std::env::current_exe().unwrap();
        let steps = format!("mdm-granted-steps-{}", std::process::id());
        assert!(mdm_engine::docs::keep_steps_in(build.with_file_name(steps)));
    });
    let tmp = tempfile::Builder::new().prefix(ROOT).tempdir().unwrap();
    let at = |name: &str| tmp.path().join(name);
    let (granted, backing, phone) = (at("granted"), at("backing"), at("phone"));
    std::fs::create_dir_all(&backing).unwrap();
    std::fs::create_dir_all(&phone).unwrap();
    (tmp, granted, backing, phone)
}

/// The names in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn move_there(from: &Path, to: &Path) {
    move_file(from, to, &Disk::REAL, &Gate::default())
        .unwrap_or_else(|e| panic!("{} didn't move: {e}", from.display()));
}

#[test]
fn a_finished_file_moves_into_out_of_and_within_a_granted_folder() {
    let (_tmp, granted, backing, phone) = folders();
    std::fs::write(phone.join("a.zip"), b"whole").unwrap();
    // Onto the drive, into a folder not made yet.
    move_there(&phone.join("a.zip"), &granted.join("Zips").join("a.zip"));
    assert_eq!(std::fs::read(backing.join("Zips/a.zip")).unwrap(), b"whole");
    assert_eq!(names(&phone), [""; 0]);
    // To another folder there, then to one under another name.
    move_there(&granted.join("Zips/a.zip"), &granted.join("Old/a.zip"));
    assert_eq!(names(&backing.join("Zips")), [""; 0]);
    move_there(&granted.join("Old/a.zip"), &granted.join("Zips/b.zip"));
    assert_eq!(names(&backing.join("Old")), [""; 0]);
    assert_eq!(names(&backing.join("Zips")), ["b.zip"]);
    // Back to the phone.
    move_there(&granted.join("Zips/b.zip"), &phone.join("b.zip"));
    assert_eq!(std::fs::read(phone.join("b.zip")).unwrap(), b"whole");
    assert_eq!(names(&backing.join("Zips")), [""; 0]);
    assert!(!granted.exists(), "nothing was made by path");
}

/// Move/Rename onto a file the person agreed to replace: it is replaced, in the same folder and
/// from another, and nothing else is left.
#[test]
fn a_move_replaces_the_file_chosen_there() {
    let (_tmp, granted, backing, phone) = folders();
    std::fs::write(backing.join("new.txt"), b"new").unwrap();
    std::fs::write(backing.join("old.txt"), b"old").unwrap();
    move_there(&granted.join("new.txt"), &granted.join("old.txt"));
    assert_eq!(names(&backing), ["old.txt"]);
    assert_eq!(std::fs::read(backing.join("old.txt")).unwrap(), b"new");
    std::fs::write(phone.join("newer.txt"), b"newer").unwrap();
    move_there(&phone.join("newer.txt"), &granted.join("old.txt"));
    assert_eq!(names(&backing), ["old.txt"]);
    assert_eq!(std::fs::read(backing.join("old.txt")).unwrap(), b"newer");
}

/// A name that differs only in its letters' case is the same file on such a drive (FAT, exFAT):
/// it is renamed, never replaced by itself.
#[test]
fn a_rename_of_the_letters_case_keeps_the_file() {
    let (_tmp, granted, backing, _) = folders();
    std::fs::write(backing.join("film.mkv"), b"film").unwrap();
    move_there(&granted.join("film.mkv"), &granted.join("Film.mkv"));
    assert_eq!(names(&backing), ["Film.mkv"]);
    assert_eq!(std::fs::read(backing.join("Film.mkv")).unwrap(), b"film");
}

/// A folder written in other letters' case is the folder the file is in: the file isn't copied
/// over itself and then deleted.
#[test]
fn a_move_to_its_own_folder_in_other_letters_keeps_the_file() {
    let (_tmp, granted, backing, _) = folders();
    std::fs::create_dir_all(backing.join("Films")).unwrap();
    std::fs::write(backing.join("Films/a.mkv"), b"film").unwrap();
    let from = granted.join("Films/a.mkv");
    move_there(&from, &granted.join("FILMS/a.mkv"));
    assert_eq!(names(&backing), ["Films"]);
    assert_eq!(names(&backing.join("Films")), ["a.mkv"]);
    // Its name in other letters too.
    move_there(&from, &granted.join("films/A.mkv"));
    assert_eq!(names(&backing.join("Films")), ["A.mkv"]);
    assert_eq!(std::fs::read(backing.join("Films/A.mkv")).unwrap(), b"film");
    // A rename the drive refuses isn't tried as a copy.
    let refused = Disk {
        rename: |_, _| Err(io::Error::other("refused")),
        ..Disk::REAL
    };
    let to = granted.join("FILMS/a.mkv");
    assert!(move_file(&from, &to, &refused, &Gate::default()).is_err());
    assert_eq!(std::fs::read(backing.join("Films/A.mkv")).unwrap(), b"film");
}

/// The provider says the original couldn't be deleted though it is gone: the copy is the only
/// one, and stays.
#[test]
fn the_only_copy_is_never_taken_back() {
    let (_tmp, granted, backing, phone) = folders();
    std::fs::write(backing.join("fails.bin"), b"whole").unwrap();
    move_there(&granted.join("fails.bin"), &phone.join("a.bin"));
    assert_eq!(names(&backing), [""; 0]);
    assert_eq!(std::fs::read(phone.join("a.bin")).unwrap(), b"whole");
    // The same of a rename and of a move within the drive: done.
    std::fs::write(backing.join("fails.bin"), b"whole").unwrap();
    std::fs::write(backing.join("old.bin"), b"old").unwrap();
    move_there(&granted.join("fails.bin"), &granted.join("old.bin"));
    assert_eq!(names(&backing), ["old.bin"]);
    assert_eq!(std::fs::read(backing.join("old.bin")).unwrap(), b"whole");
}

/// A copy that came out short, though nothing said so: the original stays and the copy goes.
#[test]
fn a_short_copy_never_costs_the_original() {
    let (_tmp, granted, backing, phone) = folders();
    std::fs::write(phone.join("a.bin"), b"whole").unwrap();
    let short = Disk {
        copy: |_, to| {
            use std::io::Write as _;
            mdm_engine::docs::create_new(to)?.write_all(b"who")
        },
        ..Disk::REAL
    };
    let (from, to) = (phone.join("a.bin"), granted.join("a.bin"));
    assert!(move_file(&from, &to, &short, &Gate::default()).is_err());
    assert_eq!(std::fs::read(&from).unwrap(), b"whole");
    assert_eq!(names(&backing), [""; 0]);
}

/// Somebody's file that has the name MDM's copy would take is neither written over nor deleted.
#[test]
fn a_file_named_as_the_copy_would_be_is_left_alone() {
    let (_tmp, granted, backing, phone) = folders();
    std::fs::write(phone.join("a.bin"), b"whole").unwrap();
    std::fs::write(backing.join("a.bin.mdm.part"), b"theirs").unwrap();
    let (from, to) = (phone.join("a.bin"), granted.join("a.bin"));
    assert!(move_file(&from, &to, &Disk::REAL, &Gate::default()).is_err());
    assert_eq!(names(&backing), ["a.bin.mdm.part"]);
    assert_eq!(
        std::fs::read(backing.join("a.bin.mdm.part")).unwrap(),
        b"theirs"
    );
    assert_eq!(std::fs::read(&from).unwrap(), b"whole");
}

/// The other volumes of a split archive are found through the provider: they can't be listed by
/// path there.
#[test]
fn a_split_archives_volumes_are_found_in_a_granted_folder() {
    use mdm_extract::volumes::{OnDisk, on_disk};
    let (_tmp, granted, backing, _) = folders();
    for n in ["a.7z.001", "a.7z.003"] {
        std::fs::write(backing.join(n), [0; 64]).unwrap();
    }
    let first = granted.join("a.7z.001");
    assert_eq!(on_disk(&first).unwrap(), OnDisk::Incomplete(2));
}

/// The name written in the download's window while it ran (Rename) is taken as it finishes,
/// numbered past a file that has it.
#[test]
fn a_rename_on_completion_works_in_a_granted_folder() {
    use crate::deferred_rename::{rename_reserved_or_number, reserve_target_path};
    let (_tmp, granted, backing, _) = folders();
    std::fs::write(backing.join("x9.mkv"), b"film").unwrap();
    std::fs::write(backing.join("Holiday.mkv"), b"another").unwrap();
    let from = granted.join("x9.mkv");
    let (to, hold) = reserve_target_path(&from, "Holiday", false).expect("a name");
    assert_eq!(to, granted.join("Holiday (1).mkv"));
    let to = rename_reserved_or_number(&from, to, hold, false).expect("renamed");
    assert_eq!(to, granted.join("Holiday (1).mkv"));
    assert_eq!(names(&backing), ["Holiday (1).mkv", "Holiday.mkv"]);
    assert_eq!(
        std::fs::read(backing.join("Holiday.mkv")).unwrap(),
        b"another"
    );
}

/// A part file goes along to the phone from a granted folder, and back: read, made and deleted
/// through the provider.
#[test]
fn an_unfinished_downloads_part_file_moves_through_the_provider() {
    let (_tmp, granted, backing, phone) = folders();
    let (there, here) = (granted.join("a.bin"), phone.join("a.bin"));
    // No resume state: Android keeps those in MDM's own storage, by path, not beside the file.
    std::fs::write(backing.join("a.bin.mdm.part"), b"0123456789").unwrap();
    move_unfinished(&there, &here, true, &Disk::REAL).expect("moved to the phone");
    assert_eq!(std::fs::read(part_path(&here)).unwrap(), b"0123456789");
    assert_eq!(names(&backing), [""; 0]);
    move_unfinished(&here, &there, true, &Disk::REAL).expect("moved back");
    assert_eq!(names(&backing), ["a.bin.mdm.part"]);
    assert_eq!(names(&phone), [""; 0]);
    // Cut short with the part file copied and no state there yet: the copy goes.
    std::fs::write(part_path(&here), b"01234").unwrap();
    assert_eq!(settle(&there, &here, &Disk::REAL), there);
    assert_eq!(names(&phone), [""; 0]);
    assert_eq!(names(&backing), ["a.bin.mdm.part"]);
    assert!(!granted.exists());
}

/// Repair starts with the archive's test: read through the provider, its damage placed, so only
/// that is downloaded again (`mdm_engine::repair`).
#[test]
fn a_damaged_archive_in_a_granted_folder_is_found_and_placed() {
    use mdm_extract::{Verdict, check};
    use std::io::Write as _;
    let (_tmp, granted, backing, _) = folders();
    let mut zip = zip::ZipWriter::new(File::create(backing.join("pack.zip")).unwrap());
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in ["a.txt", "b.txt"] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(&[7; 4000]).unwrap();
    }
    zip.finish().unwrap();
    let test = || {
        let how = check::Test {
            tool: None,
            cancel: None,
            progress: None,
        };
        check::test(&granted.join("pack.zip"), &how).expect("tested")
    };
    assert_eq!(test(), Verdict::Whole);
    let mut data = std::fs::read(backing.join("pack.zip")).unwrap();
    data[1000] = 8;
    std::fs::write(backing.join("pack.zip"), data).unwrap();
    let Verdict::Damaged(damage) = test() else {
        panic!("the damage wasn't found");
    };
    assert_eq!(damage.entries, ["a.txt"]);
    let ranges = damage.ranges.expect("placed");
    assert!(
        ranges.len() == 1 && ranges[0].0 <= 1000 && ranges[0].1 > 1000,
        "{ranges:?}"
    );
}
