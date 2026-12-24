//! Folders reached through a document provider instead of by path (#3243). On Android 11 and
//! later a folder picked on a removable drive (an SD card, a USB drive) can be written only
//! through the access the system's folder picker granted (the Storage Access Framework), never by
//! its path, whatever the picker said. The app gives the engine such a provider once, at its start
//! ([`set`]). Every file operation on a download's own files (its folder, its part file, its
//! finished file) goes through the functions here: the provider's for a path it covers, the file
//! system's for any other, unchanged.
//!
//! The provider never replaces a file: making a name that is taken and renaming onto one fail
//! with `AlreadyExists`, so a failure can't overwrite a file that was there. A file the person
//! chose to replace is set aside first, and put back when the new one can't take its place
//! ([`rename`]).

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

/// What is at a path, as a provider says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// A file, this many bytes long.
    File(u64),
    /// A folder.
    Dir,
}

/// A document provider's operations, each on a path [`Folders::covers`].
pub trait Folders: Send + Sync + 'static {
    /// Whether `path` is in a folder reached through the provider.
    fn covers(&self, path: &Path) -> bool;
    /// What is at `path`; None when nothing is.
    fn stat(&self, path: &Path) -> io::Result<Option<Entry>>;
    /// The folder `dir` made, with any folder above it that is missing.
    fn make_dirs(&self, dir: &Path) -> io::Result<()>;
    /// A new, empty file at `path`, open to read and write. `AlreadyExists` when the name is
    /// taken: never another name instead.
    fn create_new(&self, path: &Path) -> io::Result<File>;
    /// The file at `path`, open to read, and to write too with `write`.
    fn open(&self, path: &Path, write: bool) -> io::Result<File>;
    /// The file at `from` renamed to `to`'s name (in the same folder), never over another file:
    /// `AlreadyExists` when `to` is taken. Where the file is now.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<PathBuf>;
    /// The file at `from` moved into the folder `dir` under the name it has, without copying it.
    /// An error when the provider can't (another drive, a name taken there), as one that never
    /// can: the caller copies.
    fn move_into(&self, _from: &Path, _dir: &Path) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The file at `path` deleted.
    fn remove(&self, path: &Path) -> io::Result<()>;
}

static FOLDERS: OnceLock<Box<dyn Folders>> = OnceLock::new();

/// The provider for this process, given once, before any download starts. False when one was
/// given already (the first stays).
pub fn set(folders: Box<dyn Folders>) -> bool {
    FOLDERS.set(folders).is_ok()
}

/// The provider that covers `path`, if any.
fn route(path: &Path) -> Option<&'static dyn Folders> {
    FOLDERS.get().map(|f| f.as_ref()).filter(|f| f.covers(path))
}

/// Whether `path` is reached through the provider rather than by its path.
pub fn covered(path: &Path) -> bool {
    route(path).is_some()
}

/// Whether something is at `path`. A provider that can't tell says no: nothing it makes or
/// renames can replace what is there anyway.
pub fn exists(path: &Path) -> bool {
    match route(path) {
        Some(f) => matches!(f.stat(path), Ok(Some(_))),
        None => path.exists(),
    }
}

/// Whether `path` is a folder.
pub fn is_dir(path: &Path) -> bool {
    match route(path) {
        Some(f) => matches!(f.stat(path), Ok(Some(Entry::Dir))),
        None => path.is_dir(),
    }
}

/// Whether `path` is a file.
pub fn is_file(path: &Path) -> bool {
    match route(path) {
        Some(f) => matches!(f.stat(path), Ok(Some(Entry::File(_)))),
        None => path.is_file(),
    }
}

/// The length of the file at `path`, and when it was last written if the system says. An error
/// for a folder.
pub fn look(path: &Path) -> io::Result<(u64, Option<SystemTime>)> {
    // Through the provider the open file says it: its own answer has no such fine time.
    let meta = match route(path) {
        Some(f) => f.open(path, false)?.metadata()?,
        None => std::fs::metadata(path)?,
    };
    if !meta.is_file() {
        return Err(io::Error::other("not a file"));
    }
    Ok((meta.len(), meta.modified().ok()))
}

/// The length of the file at `path`.
pub fn len(path: &Path) -> io::Result<u64> {
    match route(path) {
        Some(f) => match f.stat(path)? {
            Some(Entry::File(n)) => Ok(n),
            Some(Entry::Dir) => Err(io::Error::other("a folder, not a file")),
            None => Err(io::ErrorKind::NotFound.into()),
        },
        None => std::fs::metadata(path).map(|m| m.len()),
    }
}

/// `dir` made, with any missing folder above it (`std::fs::create_dir_all`). A folder another
/// download made meanwhile (two starting together into a folder not there yet) is taken, as
/// `std::fs::create_dir_all` takes it; a file there is not.
pub fn create_dir_all(dir: &Path) -> io::Result<()> {
    match route(dir) {
        Some(f) => {
            if matches!(f.stat(dir)?, Some(Entry::Dir)) {
                return Ok(());
            }
            // Made meanwhile, whatever the provider said of ours (numbered: `AlreadyExists`;
            // Android 17's "Failed to mkdir"): the folder there is taken.
            f.make_dirs(dir).or_else(|e| match f.stat(dir) {
                Ok(Some(Entry::Dir)) => Ok(()),
                _ => Err(e),
            })
        }
        None => std::fs::create_dir_all(dir),
    }
}

/// A new file at `path`, open to read and write; `AlreadyExists` when one is there.
pub fn create_new(path: &Path) -> io::Result<File> {
    match route(path) {
        Some(f) => f.create_new(path),
        None => std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path),
    }
}

/// The file at `path` open to read and write, made if missing and emptied if not (a download's
/// own part file, saved to a place the user named).
pub fn create_truncate(path: &Path) -> io::Result<File> {
    match route(path) {
        Some(f) => {
            let file = match f.create_new(path) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => f.open(path, true)?,
                other => other?,
            };
            file.set_len(0)?;
            Ok(file)
        }
        None => std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path),
    }
}

/// The file at `path` open to read and write.
pub fn open_rw(path: &Path) -> io::Result<File> {
    match route(path) {
        Some(f) => f.open(path, true),
        None => std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path),
    }
}

/// The file at `path` open to read.
pub fn open_read(path: &Path) -> io::Result<File> {
    match route(path) {
        Some(f) => f.open(path, false),
        None => File::open(path),
    }
}

/// The file at `from` renamed to `to` through the provider, never over another file
/// (`AlreadyExists` then); where it is now. None when the provider doesn't cover `from`: the
/// caller renames it as it does by path.
pub fn rename_new(from: &Path, to: &Path) -> Option<io::Result<PathBuf>> {
    let f = route(from)?;
    Some(if only_case_differs(from, to) {
        rename_case(f, from, to).map(|()| to.to_owned())
    } else if exists(to) {
        Err(io::ErrorKind::AlreadyExists.into())
    } else {
        f.rename(from, to)
    })
}

/// [`rename_new`] to `to`'s very name: a file the provider named otherwise (something took `to`
/// meanwhile) goes back under its own, and the answer is `AlreadyExists`.
pub fn rename_exact(from: &Path, to: &Path) -> Option<io::Result<()>> {
    let f = route(from)?;
    Some(rename_new(from, to)?.and_then(|at| named(f, from, to, at)))
}

/// Whether `from` and `to`, in a folder reached through the provider, are one name written with
/// other letters' case: one file, on the file systems such drives have (FAT, exFAT).
pub fn only_case_differs(from: &Path, to: &Path) -> bool {
    let low = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    from != to && from.parent() == to.parent() && low(from) == low(to) && covered(from)
}

/// The file at `from` moved to `to`, without copying it, a file at `to` replaced: as
/// `std::fs::rename`, whichever of the two is reached through the provider. `CrossesDevices` when
/// only one is, or when it would take two steps (another folder and another name), which a crash
/// could cut in the middle: the caller copies.
///
/// The provider replaces nothing, so the file at `to` is renamed aside (`<name>.mdm.old`),
/// deleted once `from` is in its place, and put back when it can't be. Stopped in between (a
/// crash, a drive pulled), both files are on the drive.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let Some(f) = route(from) else {
        return if covered(to) {
            Err(io::ErrorKind::CrossesDevices.into())
        } else {
            std::fs::rename(from, to)
        };
    };
    if from == to {
        return Ok(());
    }
    if only_case_differs(from, to) {
        return rename_case(f, from, to);
    }
    let same_folder = from.parent() == to.parent();
    if !same_folder && (from.file_name() != to.file_name() || !covered(to)) {
        return Err(io::ErrorKind::CrossesDevices.into());
    }
    // Nothing to put there: the file at `to` isn't touched.
    if f.stat(from)?.is_none() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let put = || {
        if same_folder {
            f.rename(from, to).and_then(|at| named(f, from, to, at))
        } else {
            f.move_into(from, to.parent().unwrap_or(Path::new("")))
        }
    };
    let aside = match f.stat(to)? {
        None => return put(),
        Some(Entry::Dir) => return Err(io::ErrorKind::IsADirectory.into()),
        Some(Entry::File(_)) => set_aside(f, to)?,
    };
    match put() {
        // One that can't be deleted now stays under MDM's name for it: the new file is in place.
        Ok(()) => {
            let _ = f.remove(&aside);
            Ok(())
        }
        Err(e) => Err(match f.rename(&aside, to) {
            Ok(at) if at == to => e,
            Ok(at) => left(&e, &at),
            Err(_) => left(&e, &aside),
        }),
    }
}

/// `e`, saying where the file that was to be replaced is now.
fn left(e: &io::Error, at: &Path) -> io::Error {
    io::Error::new(
        e.kind(),
        format!("{e}; the file that was there is {}", at.display()),
    )
}

/// The provider named `from` `at` when asked for `to`: Ok when it is `to`, else back under its
/// own name.
fn named(f: &dyn Folders, from: &Path, to: &Path, at: PathBuf) -> io::Result<()> {
    if at == to {
        return Ok(());
    }
    match f.rename(&at, from) {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) => Err(io::Error::other(format!("it is at {} ({e})", at.display()))),
    }
}

/// The file at `path` under a free name of MDM's beside it (`<name>.mdm.old`): where it is now.
fn set_aside(f: &dyn Folders, path: &Path) -> io::Result<PathBuf> {
    for n in 0..100u32 {
        let mut name = path.as_os_str().to_owned();
        name.push(".mdm.old");
        if n > 0 {
            name.push(n.to_string());
        }
        let aside = PathBuf::from(name);
        if f.stat(&aside)?.is_some() {
            continue;
        }
        match f.rename(path, &aside) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            done => return done,
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// `from` renamed to `to`, the same name in other letters' case: the drive finds `to` taken (by
/// the file itself), so by way of a name of MDM's. A drive that tells the two apart may have
/// another file at `to`: then nothing changes.
fn rename_case(f: &dyn Folders, from: &Path, to: &Path) -> io::Result<()> {
    let hop = set_aside(f, from)?;
    let done = match f.stat(to) {
        Ok(None) => f.rename(&hop, to).and_then(|at| named(f, &hop, to, at)),
        Ok(Some(_)) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(e) => Err(e),
    };
    done.map_err(|e| match f.rename(&hop, from) {
        Ok(at) if at == from => e,
        Ok(at) => left(&e, &at),
        Err(_) => left(&e, &hop),
    })
}

/// `from`'s bytes copied to the new file `to` (a file of MDM's own there is written over) and
/// flushed, whichever of the two is reached through the provider: a power cut after the original
/// is deleted must not leave a copy whose bytes were still in the cache.
pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
    if !covered(from) && !covered(to) {
        std::fs::copy(from, to)?;
        return crate::disk::flush(&std::fs::OpenOptions::new().write(true).open(to)?);
    }
    let mut out = create_truncate(to)?;
    io::copy(&mut open_read(from)?, &mut out)?;
    crate::disk::flush(&out)
}

/// A download's own file `from` put in the place of its own file `to` (the uncompressed part
/// file in the place of the part file it was made from): `to` deleted first, as a provider
/// renames over nothing. Both are the download's; no other file is touched. When it fails,
/// `from` is still there (under its own name), holding the data: the caller keeps it whenever
/// `to` is gone.
pub fn replace_own(from: &Path, to: &Path) -> io::Result<()> {
    match route(from) {
        Some(f) => {
            match f.remove(to) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            let at = f.rename(from, to)?;
            if at == to {
                return Ok(());
            }
            // Named otherwise by the provider (something took `to` meanwhile): back under its
            // own name, so no numbered part file is left behind.
            let back = f.rename(&at, from);
            Err(io::Error::other(match back {
                Ok(_) => format!("the uncompressed file couldn't be named {}", to.display()),
                Err(e) => format!("the uncompressed file is at {} ({e})", at.display()),
            }))
        }
        None => std::fs::rename(from, to),
    }
}

/// The file at `path` deleted.
pub fn remove_file(path: &Path) -> io::Result<()> {
    match route(path) {
        Some(f) => f.remove(path),
        None => std::fs::remove_file(path),
    }
}

/// A provider for tests: the folders whose name starts with [`test::ROOT`], kept on the disk as
/// Android's external storage provider keeps them, with its rules. A name it is asked to make
/// that is taken gets the next free `name (n).ext` (as the provider does), and so does a rename
/// onto a taken name; the functions above must turn both into `AlreadyExists`. Every call is
/// counted, so a test sees the provider was used.
#[cfg(test)]
pub mod test {
    use super::*;
    use std::sync::Mutex;

    /// The start of a covered folder's name.
    pub const ROOT: &str = "mdm-docs-test-";

    /// Calls the provider answered, by kind.
    pub static CALLS: Mutex<Vec<(&'static str, PathBuf)>> = Mutex::new(Vec::new());

    struct Fake;

    fn covered_by_fake(path: &Path) -> bool {
        path.ancestors().any(|a| {
            a.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(ROOT))
        })
    }

    fn log(what: &'static str, path: &Path) {
        CALLS.lock().unwrap().push((what, path.to_owned()));
    }

    /// `name` in `dir`, or the provider's next free `name (n).ext`.
    fn unique(dir: &Path, name: &str) -> PathBuf {
        let first = dir.join(name);
        if !first.exists() {
            return first;
        }
        let (stem, ext) = match name.rfind('.') {
            Some(i) if i > 0 => (&name[..i], &name[i..]),
            _ => (name, ""),
        };
        (1u32..)
            .map(|n| dir.join(format!("{stem} ({n}){ext}")))
            .find(|p| !p.exists())
            .unwrap()
    }

    impl Folders for Fake {
        fn covers(&self, path: &Path) -> bool {
            covered_by_fake(path)
        }
        fn stat(&self, path: &Path) -> io::Result<Option<Entry>> {
            log("stat", path);
            Ok(std::fs::metadata(path).ok().map(|m| {
                if m.is_dir() {
                    Entry::Dir
                } else {
                    Entry::File(m.len())
                }
            }))
        }
        fn make_dirs(&self, dir: &Path) -> io::Result<()> {
            log("make_dirs", dir);
            std::fs::create_dir_all(dir)?;
            // A folder named `race...` was made meanwhile by another download: the provider
            // numbers the one asked for, which `Docs.kt` deletes and reports as taken; one named
            // `mkdir-race...` fails as Android 17's provider does ("Failed to mkdir").
            let name = dir.file_name().unwrap().to_string_lossy();
            if name.starts_with("race") {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            if name.starts_with("mkdir-race") {
                return Err(io::Error::other("Failed to mkdir"));
            }
            Ok(())
        }
        fn create_new(&self, path: &Path) -> io::Result<File> {
            log("create_new", path);
            let at = unique(
                path.parent().unwrap(),
                &path.file_name().unwrap().to_string_lossy(),
            );
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(&at)?;
            if at != path {
                // The provider made another name: the caller is told the name was taken.
                drop(file);
                std::fs::remove_file(&at)?;
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            Ok(file)
        }
        fn open(&self, path: &Path, write: bool) -> io::Result<File> {
            log("open", path);
            std::fs::OpenOptions::new()
                .read(true)
                .write(write)
                .open(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<PathBuf> {
            log("rename", from);
            let name = from.file_name().unwrap().to_string_lossy();
            // A file named `....refuse` the provider won't rename (the drive pulled meanwhile);
            // one named `....elsewhere` it renames to another name than the one asked for.
            if name.ends_with(".refuse") {
                return Err(io::Error::other("refused"));
            }
            if name.ends_with(".elsewhere") {
                let at =
                    to.with_file_name(format!("{} (1)", to.file_name().unwrap().to_string_lossy()));
                std::fs::rename(from, &at)?;
                return Ok(at);
            }
            let at = unique(
                to.parent().unwrap(),
                &to.file_name().unwrap().to_string_lossy(),
            );
            std::fs::rename(from, &at)?;
            Ok(at)
        }
        fn move_into(&self, from: &Path, dir: &Path) -> io::Result<()> {
            log("move_into", from);
            let to = dir.join(from.file_name().unwrap());
            if to.exists() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(from, to)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            log("remove", path);
            std::fs::remove_file(path)
        }
    }

    /// The fake provider, set for this test process (once; later calls do nothing).
    pub fn install() {
        static ONCE: OnceLock<()> = OnceLock::new();
        ONCE.get_or_init(|| {
            let _ = set(Box::new(Fake));
        });
    }

    /// A new covered folder.
    pub fn folder() -> tempfile::TempDir {
        install();
        tempfile::Builder::new().prefix(ROOT).tempdir().unwrap()
    }

    /// The calls of `what` on paths inside `dir`.
    pub fn calls(what: &str, dir: &Path) -> usize {
        CALLS
            .lock()
            .unwrap()
            .iter()
            .filter(|(w, p)| *w == what && p.starts_with(dir))
            .count()
    }

    #[test]
    fn a_taken_name_is_never_made_again_or_renamed_onto() {
        let dir = folder();
        let taken = dir.path().join("film.mkv");
        std::fs::write(&taken, b"the user's").unwrap();
        let err = super::create_new(&taken).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        let part = dir.path().join("film.mkv.mdm.part");
        std::fs::write(&part, b"new").unwrap();
        let err = super::rename_new(&part, &taken).unwrap().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&taken).unwrap(), b"the user's");
        assert_eq!(std::fs::read(&part).unwrap(), b"new");
        // Nothing the provider numbered is left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
        assert!(calls("create_new", dir.path()) >= 1);
    }

    /// Two downloads into a folder that isn't there yet, at once: the second finds it made by
    /// the first between its look and its make, and takes it (as `std::fs::create_dir_all`).
    #[test]
    fn a_folder_made_meanwhile_by_another_download_is_taken() {
        let dir = folder();
        let sub = dir.path().join("race-Video");
        super::create_dir_all(&sub).expect("the folder is there");
        assert!(super::is_dir(&sub));
        // Android 17's provider fails the second mkdir instead of numbering it.
        let sub = dir.path().join("mkdir-race-Compressed");
        super::create_dir_all(&sub).expect("the folder is there");
        assert!(super::is_dir(&sub));
        // A file where the folder is asked for is no folder.
        let file = dir.path().join("race-file");
        std::fs::write(&file, b"x").unwrap();
        assert!(super::create_dir_all(&file.join("sub")).is_err());
    }

    /// The uncompressed file can't take the part file's place: it is kept (the part file went
    /// first), never deleted with the download's data.
    #[test]
    fn a_failed_replace_keeps_the_uncompressed_file() {
        let dir = folder();
        let part = dir.path().join("a.bin.mdm.part");
        let temp = dir.path().join("a.bin.mdm.part.refuse");
        std::fs::write(&part, b"gzip").unwrap();
        std::fs::write(&temp, b"plain").unwrap();
        assert!(super::replace_own(&temp, &part).is_err());
        assert_eq!(std::fs::read(&temp).unwrap(), b"plain");
    }

    /// The new file can't take the place of the one the person chose to replace: that one is
    /// back under its name, with its bytes, and the new one is where it was.
    #[test]
    fn a_failed_replace_puts_the_old_file_back() {
        let dir = folder();
        let old = dir.path().join("film.mkv");
        // One the provider refuses to rename, one it names otherwise.
        for new in ["film.refuse", "film.elsewhere"] {
            let new = dir.path().join(new);
            std::fs::write(&old, b"old").unwrap();
            std::fs::write(&new, b"new").unwrap();
            assert!(super::rename(&new, &old).is_err());
            assert_eq!(std::fs::read(&old).unwrap(), b"old", "{}", new.display());
            assert_eq!(std::fs::read(&new).unwrap(), b"new");
            std::fs::remove_file(&new).unwrap();
        }
        // The new file isn't there at all (the drive pulled): the old one isn't touched.
        let asked = calls("rename", dir.path());
        assert!(super::rename(&dir.path().join("gone"), &old).is_err());
        assert_eq!(calls("rename", dir.path()), asked);
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// Another folder of the drive under the same name: moved, never copied. Another name too, or
    /// a place outside: left to the caller, which copies.
    #[test]
    fn a_move_on_the_drive_is_one_step_or_none() {
        let dir = folder();
        let (a, sub) = (dir.path().join("a.bin"), dir.path().join("sub"));
        std::fs::write(&a, b"new").unwrap();
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("a.bin"), b"old").unwrap();
        for to in [sub.join("b.bin"), std::env::temp_dir().join("a.bin")] {
            let e = super::rename(&a, &to).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::CrossesDevices, "{}", to.display());
        }
        super::rename(&a, &sub.join("a.bin")).unwrap();
        assert!(!a.exists());
        assert_eq!(std::fs::read(sub.join("a.bin")).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&sub).unwrap().count(), 1);
        assert_eq!(calls("move_into", dir.path()), 1);
    }

    /// The provider renames the uncompressed file to another name than the part file's: it goes
    /// back under its own name, and no numbered part file is left behind.
    #[test]
    fn a_replace_named_otherwise_leaves_no_stray_file() {
        let dir = folder();
        let part = dir.path().join("b.bin.mdm.part");
        let temp = dir.path().join("b.bin.mdm.part.elsewhere");
        std::fs::write(&part, b"gzip").unwrap();
        std::fs::write(&temp, b"plain").unwrap();
        assert!(super::replace_own(&temp, &part).is_err());
        assert_eq!(std::fs::read(&temp).unwrap(), b"plain");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, [temp.file_name().unwrap()]);
    }

    #[test]
    fn paths_outside_are_left_to_the_file_system() {
        install();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.bin");
        super::create_new(&file).unwrap();
        assert!(super::exists(&file));
        assert!(!super::covered(&file));
        assert_eq!(calls("create_new", dir.path()), 0);
        assert_eq!(calls("stat", dir.path()), 0);
    }

    #[test]
    fn folders_files_and_their_lengths() {
        let dir = folder();
        let sub = dir.path().join("Films").join("2026");
        super::create_dir_all(&sub).unwrap();
        assert!(super::is_dir(&sub));
        let f = sub.join("a.bin");
        let mut file = super::create_new(&f).unwrap();
        io::Write::write_all(&mut file, b"12345").unwrap();
        drop(file);
        assert_eq!(super::len(&f).unwrap(), 5);
        assert!(super::exists(&f) && !super::is_dir(&f));
        let t = super::create_truncate(&f).unwrap();
        assert_eq!(t.metadata().unwrap().len(), 0);
        super::remove_file(&f).unwrap();
        assert!(!super::exists(&f));
        assert!(calls("make_dirs", dir.path()) == 1);
    }
}
