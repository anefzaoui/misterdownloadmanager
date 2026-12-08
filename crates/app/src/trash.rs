//! A deleted download's finished file goes to the system's bin (#2661 in #2739): the Recycle Bin
//! on Windows, the Trash on macOS and Linux, so it can be had back. Only the finished file: a
//! download's resume state, part file and leftovers are its own working data, and go for good as
//! before ([`crate::deleter`]).
//!
//! Where a drive has no bin (a network share, a drive Windows keeps none on, a Linux drive other
//! than the home folder's), [`has_bin`] says so before anything goes, and the file is deleted for
//! good as before; the delete question says which (`dialogs::ConfirmDelete`).

use std::io;
use std::path::Path;

/// The bin's name in the delete question: "Recycle Bin" on Windows, "Trash" elsewhere.
pub fn bin_name() -> &'static str {
    if cfg!(windows) {
        // i18n: Windows' Recycle Bin, where a deleted download's file goes (as Windows names it)
        crate::i18n::mark("Recycle Bin")
    } else {
        // i18n: the Trash on macOS and Linux, where a deleted download's file goes
        crate::i18n::mark("Trash")
    }
}

/// Whether `file`'s drive has a bin to send it to: Windows keeps one on its fixed drives only (a
/// network share, a USB stick and a CD have none, and a file sent there would go for good);
/// Linux's Trash is the home folder's, for files on the same file system; macOS has one on every
/// drive. None on Android.
pub fn has_bin(file: &Path) -> bool {
    bin_on(file)
}

#[cfg(windows)]
fn bin_on(file: &Path) -> bool {
    windows::fixed_drive(file)
}

#[cfg(target_os = "macos")]
fn bin_on(_file: &Path) -> bool {
    true
}

#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
fn bin_on(file: &Path) -> bool {
    freedesktop::home_trash().is_some_and(|t| freedesktop::same_device(file, &t))
}

#[cfg(not(any(windows, unix)))]
fn bin_on(_file: &Path) -> bool {
    false
}

#[cfg(target_os = "android")]
fn bin_on(_file: &Path) -> bool {
    false
}

/// Send `file` to the bin. A file already gone is `NotFound`, as a delete says it; one that
/// can't go stays where it is (never deleted for good instead), and the error says why.
pub fn to_bin(file: &Path) -> io::Result<()> {
    if !file.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    send(file)
}

#[cfg(windows)]
fn send(file: &Path) -> io::Result<()> {
    windows::recycle(file)
}

#[cfg(target_os = "macos")]
fn send(file: &Path) -> io::Result<()> {
    macos::trash(file)
}

#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
fn send(file: &Path) -> io::Result<()> {
    match freedesktop::home_trash() {
        Some(t) => freedesktop::trash_in(&t, file, chrono::Local::now().naive_local()),
        None => Err(io::Error::other("no Trash folder")),
    }
}

#[cfg(any(not(any(windows, unix)), target_os = "android"))]
fn send(_file: &Path) -> io::Result<()> {
    Err(io::Error::other("no bin here"))
}

#[cfg(windows)]
mod windows {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Path};

    /// Whether `file` is on a fixed drive (`C:\`), the drives Windows keeps a Recycle Bin on.
    pub fn fixed_drive(file: &Path) -> bool {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        const DRIVE_FIXED: u32 = 3;
        // Its drive's root, `C:\`; a network path (`\\server\share`) or none: no bin.
        let Some(Component::Prefix(p)) = file.components().next() else {
            return false;
        };
        if !matches!(
            p.kind(),
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        ) {
            return false;
        }
        let root: Vec<u16> = p
            .as_os_str()
            .encode_wide()
            .chain("\\".encode_utf16())
            .chain(Some(0))
            .collect();
        // SAFETY: a NUL-terminated wide string that lives through the call.
        unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
    }

    /// The shell's own delete with Undo: the Recycle Bin, without asking or showing progress.
    pub fn recycle(file: &Path) -> io::Result<()> {
        use windows_sys::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
            SHFILEOPSTRUCTW, SHFileOperationW,
        };
        let path = std::path::absolute(file)?;
        // A list of paths ends with two NULs.
        let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
        // SAFETY: plain data; every field it reads is set below or left zero, as the shell
        // takes it.
        let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
        op.wFunc = FO_DELETE;
        op.pFrom = from.as_ptr();
        op.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as _;
        // SAFETY: `op` and the path list it points to live through the call.
        let code = unsafe { SHFileOperationW(&mut op) };
        if code != 0 || op.fAnyOperationsAborted != 0 || file.exists() {
            return Err(io::Error::other(format!(
                "the Recycle Bin didn't take it (code {code})"
            )));
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::io;
    use std::path::Path;

    /// Foundation's own: the file goes to the Trash of its volume.
    pub fn trash(file: &Path) -> io::Result<()> {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let path = std::path::absolute(file)?;
        let path = NSString::from_str(&path.to_string_lossy());
        #[allow(unused_unsafe)]
        // SAFETY: a file URL made from a path, and the default file manager, on this thread.
        let done = unsafe {
            let url = NSURL::fileURLWithPath(&path);
            NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None)
        };
        done.map_err(|e| io::Error::other(e.localizedDescription().to_string()))
    }
}

/// The freedesktop.org Trash, as the desktops and their file managers keep it: the home
/// folder's, `$XDG_DATA_HOME/Trash` (`~/.local/share/Trash`), its files in `files/` and what to
/// restore them as in `info/<name>.trashinfo`.
#[cfg(any(all(unix, not(target_os = "macos"), not(target_os = "android")), test))]
mod freedesktop {
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};

    /// The home folder's Trash, made if need be. None without a home.
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
    pub fn home_trash() -> Option<PathBuf> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
        let trash = data.join("Trash");
        std::fs::create_dir_all(trash.join("files")).ok()?;
        std::fs::create_dir_all(trash.join("info")).ok()?;
        Some(trash)
    }

    /// Whether `file` and `trash` are on the same file system: the home Trash takes only those
    /// (a move there is a rename, never a copy).
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
    pub fn same_device(file: &Path, trash: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
        let at = file.parent().filter(|p| !p.as_os_str().is_empty());
        at.and_then(dev).is_some_and(|d| Some(d) == dev(trash))
    }

    /// Move `file` into `trash` (deleted at `when`): its record first (`info/`, made new so no
    /// other file's is taken), then the file under the same name (`files/`); a name the Trash
    /// already holds is numbered (`name.2`, `name.3`).
    pub fn trash_in(trash: &Path, file: &Path, when: chrono::NaiveDateTime) -> io::Result<()> {
        let path = std::path::absolute(file)?;
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("no file name"))?
            .to_string_lossy()
            .into_owned();
        let record = format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            encode(&path.to_string_lossy()),
            when.format("%Y-%m-%dT%H:%M:%S")
        );
        for n in 1..10_000 {
            let held = if n == 1 {
                name.clone()
            } else {
                format!("{name}.{n}")
            };
            let info = trash.join("info").join(format!("{held}.trashinfo"));
            let mut f = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            let at = trash.join("files").join(&held);
            if at.exists() {
                drop(f);
                let _ = std::fs::remove_file(&info);
                continue;
            }
            let moved = f
                .write_all(record.as_bytes())
                .and_then(|()| std::fs::rename(&path, &at));
            if moved.is_err() {
                let _ = std::fs::remove_file(&info);
            }
            return moved;
        }
        Err(io::Error::other(
            "the Trash has too many files of that name",
        ))
    }

    /// A path as a `.trashinfo` writes it: percent-encoded, its slashes kept.
    fn encode(path: &str) -> String {
        let mut out = String::new();
        for b in path.bytes() {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// #2661: the file moves into the Trash's `files/`, a record of where it was and when
        /// beside it in `info/`; a second of the same name is numbered, never put over it.
        #[test]
        fn a_file_goes_to_the_trash_with_its_record() {
            let dir = tempfile::tempdir().unwrap();
            let trash = dir.path().join("Trash");
            std::fs::create_dir_all(trash.join("files")).unwrap();
            std::fs::create_dir_all(trash.join("info")).unwrap();
            let when = chrono::NaiveDate::from_ymd_opt(2026, 12, 8)
                .unwrap()
                .and_hms_opt(14, 5, 9)
                .unwrap();
            for round in 0..2 {
                let file = dir.path().join("My film #1.mkv");
                std::fs::write(&file, format!("film {round}")).unwrap();
                trash_in(&trash, &file, when).unwrap();
                assert!(!file.exists());
            }
            let first = trash.join("files").join("My film #1.mkv");
            let second = trash.join("files").join("My film #1.mkv.2");
            assert_eq!(std::fs::read_to_string(first).unwrap(), "film 0");
            assert_eq!(std::fs::read_to_string(second).unwrap(), "film 1");
            let info = std::fs::read_to_string(trash.join("info").join("My film #1.mkv.trashinfo"))
                .unwrap();
            assert!(info.starts_with("[Trash Info]\nPath="), "{info}");
            assert!(info.contains("My%20film%20%231.mkv\n"), "{info}");
            assert!(
                info.ends_with("DeletionDate=2026-12-08T14:05:09\n"),
                "{info}"
            );
        }

        #[test]
        fn paths_are_percent_encoded_slashes_kept() {
            assert_eq!(encode("/home/a b/ü.zip"), "/home/a%20b/%C3%BC.zip");
        }
    }
}

#[cfg(test)]
mod tests {
    /// #2661: a file that isn't there is `NotFound`, as a delete says it, and nothing else
    /// happens.
    #[test]
    fn a_file_already_gone_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone.zip");
        assert_eq!(
            super::to_bin(&gone).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }

    /// Windows keeps no Recycle Bin on a network share: such a file is said to go for good.
    #[cfg(windows)]
    #[test]
    fn a_network_share_has_no_recycle_bin() {
        assert!(!super::has_bin(std::path::Path::new(
            r"\\server\share\a.zip"
        )));
    }
}
