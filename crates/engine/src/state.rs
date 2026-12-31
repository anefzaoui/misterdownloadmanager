//! Resume state: `<file>.mdm.json` beside the part file (notes/ENGINE.md §3), and its second
//! slot `<file>.mdm.alt`, saves going to each in turn.
//!
//! Request headers (cookies, authorization) are deliberately not stored: whoever resumes the
//! download supplies them again, so no credentials sit in the download folder.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::planner::SavedSegment;

/// The resume state's format (`ResumeState::version`); another is refused.
pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeState {
    pub version: u32,
    /// The URL the user asked for.
    pub url: Url,
    /// The URL after redirects; segments are fetched from here.
    pub final_url: Url,
    /// The finished file's path (the part file is `naming::part_path(dest)`).
    pub dest: PathBuf,
    pub size: u64,
    /// What identifies the version of the file the data so far was fetched under.
    #[serde(default)]
    pub validators: Validators,
    /// Before `validators`: the one `If-Range` value used (read once, then migrated).
    #[serde(default, rename = "validator", skip_serializing)]
    legacy_validator: Option<String>,
    /// Bytes `[start, cursor)` of each segment are on disk.
    pub segments: Vec<SavedSegment>,
    /// The `Content-Type` the file was first served with (an HTML answer to a file that wasn't
    /// HTML is a sign-in wall, not data).
    #[serde(default)]
    pub content_type: Option<String>,
    /// The `Content-Encoding` it was first served with (#2643): its coded bytes are fetched, and
    /// the coding undone once every byte is in (`coding::plan`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_encoding: Option<String>,
    /// The hash the finished file is checked against (the user's, a published one, or the
    /// server's, which only warns: `Hash::origin`), if known. One saved without its origin is
    /// the server's (`verify::state_hash`).
    #[serde(default, deserialize_with = "crate::verify::state_hash::deserialize")]
    pub checksum: Option<crate::verify::Hash>,
    /// The first run got past a refusal by asking with `Options::agent_fallback` instead of the
    /// browser's User-Agent (#372): a resume asks the same way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked_as_mdm: bool,
    /// Only MDM's own name (`Options::own_agent`) got past the site's bot check (#1422): a
    /// resume asks under it too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked_as_own: bool,
    /// A POST download (`Options::post`, its body not stored) whose redirects turned it into
    /// a GET (301, 302, 303): `final_url` is asked with GET.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub final_get: bool,
    /// Only the browser-like connection got past the site's bot check (#668): a resume goes on
    /// through it, on one connection.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub browser_like: bool,
    /// The link was refused, and `final_url` is where the browser's own download of it ended
    /// (`Options::browser_final`): a resume, in another session too, asks there with the headers
    /// the browser sent (its Referer), as the download did (#3298).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub at_browser_final: bool,
    /// The file's host is asked over one IP family only, IPv4 (true) or IPv6: it refused the
    /// link with 403 over the other one (#1660, a link signed for one family's address). A
    /// resume in another session asks over it too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipv4: Option<bool>,
    /// The file is asked for in pieces of at most this many bytes (`Options::request_cap`):
    /// its server refused anything else (#2996), so a resume, which may come in another
    /// session, asks so too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_cap: Option<u64>,
    /// The way to `final_url` was HTTPS somewhere: a resume, which asks there at once, keeps a
    /// site rule's sign-in from plain HTTP as the first run did (`ruleheaders::for_connection`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub came_over_https: bool,
    /// Where the bytes on disk came from, or whose copy was found to be theirs: the address that
    /// answered, after redirects. Whoever gives the download a new address changes `url` and
    /// `final_url` and leaves this: a resume then knows the copy there hasn't been told for the
    /// same file yet (`Ctx::vouched`). None in a state from before it was kept: not known either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_from: Option<Url>,
}

impl ResumeState {
    pub fn new(url: Url, final_url: Url, dest: PathBuf, size: u64, validators: Validators) -> Self {
        ResumeState {
            version: VERSION,
            url,
            bytes_from: Some(final_url.clone()),
            final_url,
            dest,
            size,
            validators,
            legacy_validator: None,
            segments: Vec::new(),
            content_type: None,
            content_encoding: None,
            checksum: None,
            asked_as_mdm: false,
            asked_as_own: false,
            final_get: false,
            browser_like: false,
            at_browser_final: false,
            ipv4: None,
            request_cap: None,
            came_over_https: false,
        }
    }

    /// The newest whole state of the two slots, `path` (the first) and its [`alt_of`]; a torn
    /// one is never taken, the other then is. A second slot that is there but can't be read is an
    /// error: it may hold the newer save, and going on from the older one fetches again what came
    /// between them.
    pub fn load(path: &Path) -> Result<Self, String> {
        let s0 = read_if_there(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let alt = alt_of(path);
        // Without a first slot there is no state, whatever the second is.
        let s1 = match s0 {
            Some(_) => read_second(&alt).map_err(|e| format!("{}: {e}", alt.display()))?,
            None => Second::Absent,
        };
        let (at, mut s) = pick(path, s0, s1)?;
        if let Some(v) = s.legacy_validator.take()
            && s.validators == Validators::default()
        {
            s.validators = Validators::migrate(&v, s.final_url.host_str());
        }
        if s.version != VERSION {
            return Err(format!(
                "{}: unsupported version {}",
                path.display(),
                s.version
            ));
        }
        // What was just read replaces what this process knew: something else may have saved since
        // its own last save (the CLI's `resume`), or torn the slot it wrote. The next save then
        // needn't read both slots again, a whole read followed by a write, which is what
        // anti-ransomware tools count.
        newest().insert(path.to_owned(), at);
        Ok(s)
    }

    /// Persist with `segments`. `part` is flushed first, so the saved positions never claim
    /// bytes that are not on disk yet — even across a power loss.
    pub fn save(
        &mut self,
        path: &Path,
        segments: Vec<SavedSegment>,
        part: &File,
    ) -> io::Result<()> {
        crate::disk::flush_data(part)?;
        self.segments = segments;
        self.write(path)
    }

    /// Write as is (its segments must already be on disk), into the slot not holding the
    /// newest state, so a save cut short leaves that one whole: `path` (the first slot) or its
    /// [`alt_of`]. With no whole state there, the save goes to the first, after removing a second
    /// slot an earlier download left. Where the second can't be used (a file of someone else's has
    /// its name, or it can't be opened), the first is replaced whole instead. A new download over a
    /// whole state still there goes on from its save number: its callers make sure none is (a free
    /// name, [`crate::naming::unique_path`]; a state taken up only for its own URL; a stream
    /// removing the state first).
    ///
    /// Over a state from before slots, which wins over any second slot, both are written, the
    /// second first: the save counts once this returns, and one cut short leaves the old state or
    /// this one.
    ///
    /// One writer per path: the slot this process read or wrote last is taken as the newest, so
    /// two writing one download's state at once may each write over the other's newest.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        if self.write_next(path)? {
            self.write_first(path)?;
        }
        Ok(())
    }

    /// This state, as [`ResumeState::write`] last wrote it, in the first slot too, when that save
    /// went to the second: an MDM from before slots reads only the first, and one going back to
    /// it then goes on from this save, not the one before.
    pub fn write_first(&self, path: &Path) -> io::Result<()> {
        if newest().get(path).is_some_and(|n| n.slot == 1) {
            self.write_next(path)?;
        }
        Ok(())
    }

    /// One save of [`ResumeState::write`], into one slot: true when the newest state before it
    /// was from before slots, which still wins over a second slot.
    fn write_next(&self, path: &Path) -> io::Result<bool> {
        // The states' own folder (Android's), made again if something removed it since.
        if let Some(dir) = states_dir()
            && path.parent() == Some(dir)
            && !dir.is_dir()
        {
            std::fs::create_dir_all(dir)?;
        }
        let alt = alt_of(path);
        let known = newest().get(path).copied();
        let now = match known {
            // Unless something removed that slot unseen since, or the first, without which the
            // second is no state: a new download there must not count it as its own.
            Some(n) if path.exists() && (n.slot == 0 || alt.exists()) => Some(n),
            _ => pick(path, read_if_there(path)?, read_second(&alt)?)
                .ok()
                .map(|(n, _)| n),
        };
        let seq = now.map_or(1, |n| n.seq + 1);
        let bytes = encode_slot(self, seq)?;
        let slot = match now {
            None => {
                // An earlier download's: its save number must not win over this one's.
                remove_own_alt(&alt)?;
                put(path, &bytes)?;
                0
            }
            Some(n) if n.slot == 1 => {
                put(path, &bytes)?;
                0
            }
            Some(_) => {
                let second = match alt_there(&alt) {
                    Ok(Some(false)) => Err(io::Error::other("a file MDM didn't make")),
                    Ok(_) => put(&alt, &bytes),
                    Err(e) => Err(e),
                };
                match second {
                    Ok(()) => 1,
                    // The first slot holds the newest state, so it is never written in place:
                    // replaced whole, it holds that one or this one at any moment.
                    Err(_) => {
                        craft_atomic::atomic_write(path, &bytes)?;
                        0
                    }
                }
            }
        };
        let saved = Newest {
            slot,
            seq,
            legacy: false,
        };
        newest().insert(path.to_owned(), saved);
        Ok(now.is_some_and(|n| n.legacy))
    }

    /// The download goes on from `url`, another address of the same file: how the old one was
    /// reached says nothing about it.
    pub fn go_on_from(&mut self, url: Url) {
        self.final_url = url.clone();
        self.url = url;
        self.came_over_https = false;
    }

    /// Bytes already on disk.
    pub fn downloaded(&self) -> u64 {
        // A damaged state may hold a cursor before its segment's start (the planner refuses
        // it): nothing of that segment is on disk, and the count must not wrap or panic first.
        self.segments
            .iter()
            .map(|s| s.cursor.saturating_sub(s.start))
            .sum()
    }
}

/// A new part file for `dest`, `size` bytes long, for a download whose data so far comes from
/// elsewhere (an unfinished download imported from another computer, #2698): made only where
/// none is (never over another's), sparse first as the engine makes its own, so writing far into
/// it doesn't make NTFS fill everything before with zeros.
pub fn create_part(dest: &Path, size: u64) -> io::Result<File> {
    let file = crate::docs::create_new(&crate::naming::part_path(dest))?;
    if size >= crate::sparse::MIN_SIZE {
        crate::sparse::set(&file, true);
    }
    file.set_len(size)?;
    Ok(file)
}

/// What identifies a version of the file, for `If-Range` (RFC 9110 §13.1.5).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Validators {
    /// A strong ETag, and the host that issued it (CDN nodes may each have their own).
    pub etag: Option<String>,
    pub etag_host: Option<String>,
    /// Last-Modified, kept only when it is a strong validator (`Date` at least 1 s later).
    pub last_modified: Option<String>,
    /// The whole file's digests the server sends with every answer, whatever its range
    /// (`x-oss-hash-crc64ecma: …`, as `name=value`, `download::digests_of`): the same on every
    /// copy of the file, another for another file.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub digests: Vec<String>,
    /// The copies behind the address differ in ETag and date but not in their digests (one file
    /// on several origins behind one CDN, #1577): ranges are asked without `If-Range`, which
    /// another copy answers with the whole file, and each answer must carry the same digest.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub by_digest: bool,
    /// The dates of the other copies behind the address whose bytes were compared with the
    /// download's own copy's and found the same (#2730: a CDN whose origins each keep their own
    /// copy of an upload, made seconds apart, and no ETag). Ranges are then asked without
    /// `If-Range`, and an answer is taken only under one of these dates or `last_modified`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub same_dates: Vec<String>,
    /// The same for copies under ETags of their own (#3486, #3535: a CDN whose edge servers each
    /// keep their own copy, with an ETag and a date of its own): their bytes were compared with
    /// the download's own copy's and found the same. An answer under one of these is taken.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub same_etags: Vec<String>,
}

impl Validators {
    /// The validators a response offers. A weak or malformed ETag means none at all: the
    /// server says its bytes may differ between equivalent versions, and a date may then not
    /// stand in for the ETag.
    pub fn from_response(
        etag: Option<&str>,
        last_modified: Option<&str>,
        date: Option<&str>,
        host: Option<&str>,
    ) -> Self {
        let etag = match etag.map(str::trim) {
            Some(e) if is_strong_etag(e) => Some(e.to_owned()),
            Some(_) => return Validators::default(),
            None => None,
        };
        let last_modified = last_modified
            .filter(|lm| is_strong_date(lm, date))
            .map(str::to_owned);
        Validators {
            etag_host: etag.as_ref().and(host.map(str::to_owned)),
            etag,
            last_modified,
            ..Validators::default()
        }
    }

    /// Whether an answer carrying `theirs` (its digests, `name=value`) is this file: Some(true)
    /// when they share a digest and none of the same name differs, Some(false) when one
    /// differs, None when there is nothing to compare.
    pub fn same_digest(&self, theirs: &[String]) -> Option<bool> {
        let name = |d: &str| d.split_once('=').map_or("", |(n, _)| n).to_owned();
        let mut same = None;
        for ours in &self.digests {
            for t in theirs.iter().filter(|t| name(t) == name(ours)) {
                if t != ours {
                    return Some(false);
                }
                same = Some(true);
            }
        }
        same
    }

    /// Whether the marks of two answers say one copy: the same digest, else the same ETag, else
    /// the same date when one of the two has no ETag. Marks that aren't there say nothing.
    pub(crate) fn same_copy(&self, theirs: &Validators) -> bool {
        if let Some(same) = self.same_digest(&theirs.digests) {
            return same;
        }
        match (&self.etag, &theirs.etag) {
            (Some(a), Some(b)) => a == b,
            _ => self.last_modified.is_some() && self.last_modified == theirs.last_modified,
        }
    }

    /// The `If-Range` value for a request to `host`: the ETag only to the host that issued it,
    /// else the date; none once copies under other validators are known to be the same file
    /// (`same_dates`, `same_etags`), which an `If-Range` by one of them would have answered in
    /// full.
    pub fn if_range(&self, host: Option<&str>) -> Option<&str> {
        if self.by_copies() {
            return None;
        }
        self.own_validator(host)
    }

    /// The validator of the download's own copy for a request to `host`, as [`Self::if_range`]
    /// would send it before any other copy was found the same.
    pub fn own_validator(&self, host: Option<&str>) -> Option<&str> {
        self.etag
            .as_deref()
            .filter(|_| self.etag_host.as_deref() == host)
            .or(self.last_modified.as_deref())
    }

    /// Whether other copies of the file were found the same by their bytes: ranges are then
    /// asked without `If-Range`, and an answer is taken only from a known copy.
    pub fn by_copies(&self) -> bool {
        !self.same_dates.is_empty() || !self.same_etags.is_empty()
    }

    /// Whether `etag` is the download's own copy's or one of the copies found the same
    /// (`same_etags`).
    pub fn knows_etag(&self, etag: &str) -> bool {
        let etag = etag.trim();
        self.etag.as_deref() == Some(etag) || self.same_etags.iter().any(|e| e == etag)
    }

    /// Whether `date` (a Last-Modified) is the download's own copy's or one of the copies found
    /// the same (`same_dates`): compared as times, whatever way each is written.
    pub fn knows_date(&self, date: &str) -> bool {
        let at = |d: &str| httpdate::parse_http_date(d.trim()).ok();
        let theirs = at(date);
        self.last_modified
            .iter()
            .chain(&self.same_dates)
            .any(|d| d.trim() == date.trim() || (theirs.is_some() && at(d) == theirs))
    }

    /// From the single value older versions stored.
    fn migrate(v: &str, host: Option<&str>) -> Self {
        if is_strong_etag(v) {
            Validators {
                etag: Some(v.to_owned()),
                etag_host: host.map(str::to_owned),
                ..Validators::default()
            }
        } else {
            Validators {
                last_modified: httpdate::parse_http_date(v).is_ok().then(|| v.to_owned()),
                ..Validators::default()
            }
        }
    }
}

/// `"…"` without inner quotes (a weak `W/"…"` or an unquoted value is not).
pub(crate) fn is_strong_etag(e: &str) -> bool {
    e.len() >= 2 && e.starts_with('"') && e.ends_with('"') && !e[1..e.len() - 1].contains('"')
}

/// A Last-Modified is strong only if the response's `Date` is at least a second later (RFC
/// 9110 §8.8.2.2): a file modified within the second it was served may change again unseen.
fn is_strong_date(last_modified: &str, date: Option<&str>) -> bool {
    let (Ok(lm), Some(Ok(date))) = (
        httpdate::parse_http_date(last_modified),
        date.map(httpdate::parse_http_date),
    ) else {
        return false;
    };
    date >= lm + std::time::Duration::from_secs(1)
}

/// Where a download's resume state is: `<dest>.mdm.json` beside it, or in the folder
/// [`keep_states_in`] named (Android's), as [`state_path_in`] says.
pub fn state_path(dest: &Path) -> PathBuf {
    state_path_in(states_dir(), dest)
}

/// The second place a state is kept, beside the first: `<dest>.mdm.json` becomes
/// `<dest>.mdm.alt` (a name without that ending gets `.mdm.alt` after it).
pub fn alt_of(state_file: &Path) -> PathBuf {
    let name = state_file.to_string_lossy();
    let stem = name.strip_suffix(".mdm.json").unwrap_or(&name);
    PathBuf::from(format!("{stem}.mdm.alt"))
}

/// The first slot whose second is `alt` (the inverse of [`alt_of`]): `<x>.mdm.alt` becomes
/// `<x>.mdm.json`. None for a name not ending in `.mdm.alt` (in that letter case).
pub fn state_of_alt(alt: &Path) -> Option<PathBuf> {
    alt.to_string_lossy()
        .strip_suffix(".mdm.alt")
        .map(|stem| PathBuf::from(format!("{stem}.mdm.json")))
}

/// What a slot's checksum member starts with; the checksum covers every byte before it.
const CHECK_MARK: &[u8] = b",\n  \"check\": \"";

/// The start of a slot written by [`encode_slot`].
const SLOT_START: &[u8] = b"{\n  \"seq\": ";

/// What one slot file holds.
#[derive(Debug)]
enum Slot {
    /// Written whole by [`encode_slot`]: its save number and state.
    Valid { seq: u64, state: ResumeState },
    /// A state from before slots, with no save number or checksum.
    Legacy(ResumeState),
    /// Torn, damaged or unreadable, and why.
    Bad(String),
}

/// The first 16 bytes of the SHA-256 of `bytes`, in hex.
fn slot_check(bytes: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(&sha2::Sha256::digest(bytes)[..16])
}

/// A state as a slot: its save number first, then its members, then a checksum of all
/// before it, so a half-written or mixed-up file never reads as whole.
fn encode_slot(state: &ResumeState, seq: u64) -> io::Result<Vec<u8>> {
    let json = serde_json::to_vec_pretty(state).map_err(io::Error::other)?;
    let members = json
        .strip_prefix(b"{\n")
        .and_then(|j| j.strip_suffix(b"\n}"))
        .ok_or_else(|| io::Error::other("a state is not an object"))?;
    let mut out = format!("{{\n  \"seq\": {seq},\n").into_bytes();
    out.extend_from_slice(members);
    let check = slot_check(&out);
    out.extend_from_slice(CHECK_MARK);
    out.extend_from_slice(check.as_bytes());
    out.extend_from_slice(b"\"\n}\n");
    Ok(out)
}

/// Read a slot: one without a save number and checksum is a state from before slots; one with
/// either must have both, and the checksum must match.
fn decode_slot(bytes: &[u8]) -> Slot {
    #[derive(Deserialize)]
    struct Meta {
        seq: Option<u64>,
        check: Option<String>,
    }
    let (state, meta) = match (
        serde_json::from_slice::<ResumeState>(bytes),
        serde_json::from_slice::<Meta>(bytes),
    ) {
        (Ok(state), Ok(meta)) => (state, meta),
        (Err(e), _) | (_, Err(e)) => return Slot::Bad(e.to_string()),
    };
    let mark = bytes
        .windows(CHECK_MARK.len())
        .rposition(|w| w == CHECK_MARK);
    match (meta.seq, meta.check, mark) {
        (Some(seq), Some(check), Some(at)) if slot_check(&bytes[..at]) == check => {
            Slot::Valid { seq, state }
        }
        // No save number and no checksum mark: from before slots.
        (None, _, None) => Slot::Legacy(state),
        _ => Slot::Bad("checksum".into()),
    }
}

/// Where a download's newest state is, by its first slot's path: as this process last read
/// ([`ResumeState::load`]) or wrote it. The next save goes to the other slot; without an entry, it
/// reads both slots first.
static NEWEST: LazyLock<Mutex<HashMap<PathBuf, Newest>>> = LazyLock::new(Default::default);

/// The slot holding a download's newest state.
#[derive(Clone, Copy, Debug)]
struct Newest {
    /// 0 for the first slot (`.mdm.json`), 1 for the second (`.mdm.alt`).
    slot: u8,
    /// Its save number; for a state from before slots, which has none, the second slot's (0
    /// without one), so the next save's is higher than both.
    seq: u64,
    /// A state from before slots, in the first slot.
    legacy: bool,
}

fn newest() -> MutexGuard<'static, HashMap<PathBuf, Newest>> {
    NEWEST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `f`, tried again a few times while another program holds the file a moment (a sync client, a
/// scanner; Windows), as the rename that replaced a state was.
fn while_held<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut got = None;
    craft_atomic::retry_rename(craft_atomic::RenameRetry::platform(), || {
        got = Some(f()?);
        Ok(())
    })?;
    got.ok_or_else(|| io::Error::other("nothing read"))
}

/// The file's bytes; None when there is none.
fn read_if_there(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match while_held(|| std::fs::read(path)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// What is at the second slot's name.
enum Second {
    Absent,
    /// A file MDM didn't make, or no plain file.
    NotOurs,
    /// A slot's bytes, whole or torn.
    Slot(Vec<u8>),
}

fn read_second(alt: &Path) -> io::Result<Second> {
    Ok(match alt_there(alt)? {
        None => Second::Absent,
        Some(false) => Second::NotOurs,
        Some(true) => read_if_there(alt)?.map_or(Second::Absent, Second::Slot),
    })
}

/// More zeros than a slot has bytes (about 100 KB for 1,000 parts).
const ZEROS_MAX: u64 = 1 << 20;

/// Whether a file is at the second slot's name `alt`, and if so whether MDM made it: a plain file
/// that starts as [`encode_slot`] writes it, whole or torn, or that is empty or all zeros, as a
/// power cut leaves a new one on a drive that didn't flush it. A link is not MDM's, whatever it
/// names. Only its first bytes are read, unless they are zeros.
fn alt_there(alt: &Path) -> io::Result<Option<bool>> {
    match std::fs::symlink_metadata(alt) {
        Ok(m) if !m.is_file() => return Ok(Some(false)),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let ours = while_held(|| {
        let mut file = File::open(alt)?;
        let mut head = Vec::new();
        (&mut file)
            .take(SLOT_START.len() as u64)
            .read_to_end(&mut head)?;
        if head.starts_with(SLOT_START) {
            return Ok(true);
        }
        if head.iter().any(|b| *b != 0) {
            return Ok(false);
        }
        let mut rest = Vec::new();
        file.take(ZEROS_MAX).read_to_end(&mut rest)?;
        Ok((rest.len() as u64) < ZEROS_MAX && rest.iter().all(|b| *b == 0))
    });
    match ours {
        Ok(ours) => Ok(Some(ours)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Remove the second slot `alt` when MDM made it; one that isn't there is no error.
fn remove_own_alt(alt: &Path) -> io::Result<()> {
    if alt_there(alt)? != Some(true) {
        return Ok(());
    }
    match std::fs::remove_file(alt) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Remove a second slot MDM made that has no first beside it: an MDM from before slots finished
/// or deleted its download, and knew only the first. Without a first it is no state.
pub fn clear_lone_alt(state_file: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(state_file).is_ok() {
        return Ok(());
    }
    remove_own_alt(&alt_of(state_file))
}

/// The newest state of the two slots, `path` (`s0`, its bytes) and its [`alt_of`] (`s1`), and
/// where it is. The first is the anchor: without it there is no state, whatever the second
/// holds. A state from before slots in the first is newer than the second, whatever its save
/// number (an older version saved last); else the whole slot with the higher save number.
fn pick(path: &Path, s0: Option<Vec<u8>>, s1: Second) -> Result<(Newest, ResumeState), String> {
    let Some(s0) = s0 else {
        return Err(format!("{}: not found", path.display()));
    };
    let foreign = matches!(s1, Second::NotOurs);
    let s1 = match s1 {
        Second::Slot(b) => Some(decode_slot(&b)),
        Second::Absent | Second::NotOurs => None,
    };
    let at = |slot, seq, legacy| Newest { slot, seq, legacy };
    match (decode_slot(&s0), s1) {
        (Slot::Legacy(state), Some(Slot::Valid { seq, .. })) => Ok((at(0, seq, true), state)),
        (Slot::Legacy(state), _) => Ok((at(0, 0, true), state)),
        (Slot::Valid { seq, .. }, Some(Slot::Valid { seq: seq1, state })) if seq1 > seq => {
            Ok((at(1, seq1, false), state))
        }
        (Slot::Valid { seq, state }, _) => Ok((at(0, seq, false), state)),
        (Slot::Bad(_), Some(Slot::Valid { seq, state })) => Ok((at(1, seq, false), state)),
        (Slot::Bad(why), _) if foreign => Err(format!(
            "{}: {why}; {}: not a file MDM made",
            path.display(),
            alt_of(path).display()
        )),
        (Slot::Bad(why), _) => Err(format!("{}: {why}", path.display())),
    }
}

/// `bytes` as the whole of the slot file at `path`: written into the file itself when it is
/// there (no new file renamed over it, which anti-ransomware tools count against MDM), else
/// made whole under its name at once, so a crash never leaves half of a new file. A first slot
/// that is a link isn't written through in place: the file it names is replaced whole, as before
/// slots. One another program holds a moment is tried again ([`while_held`]).
fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return craft_atomic::atomic_write(path, bytes);
    }
    match while_held(|| std::fs::OpenOptions::new().write(true).open(path)) {
        Ok(mut file) => {
            file.write_all(bytes)?;
            file.set_len(bytes.len() as u64)?;
            craft_atomic::sync_file(&file)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => craft_atomic::atomic_write(path, bytes),
        Err(e) => Err(e),
    }
}

/// Remove a download's resume state: its first slot, and its second when MDM made it (a file
/// of someone else's of that name stays). One that isn't there is no error.
pub fn remove_state(state_file: &Path) {
    forget_cached(state_file);
    let _ = remove_state_with(state_file, |f| std::fs::remove_file(f));
}

/// [`remove_state`] through `remove` (a test's disk): the first slot, then the second only when
/// MDM made it, both tried, the first error returned; one that isn't there is no error. Once
/// both are gone, which of them held the newest save is forgotten ([`forget_cached`]), so a state
/// written there later starts afresh.
pub fn remove_state_with(
    state_file: &Path,
    remove: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let gone = |f: &Path| match remove(f) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let first = gone(state_file);
    let second = if alt_is_ours(state_file) {
        gone(&alt_of(state_file))
    } else {
        Ok(())
    };
    first.and(second)?;
    forget_cached(state_file);
    Ok(())
}

/// Forget which slot of `state_file` this process wrote last (the files stay): the next save
/// reads both slots first.
pub fn forget_cached(state_file: &Path) {
    newest().remove(state_file);
}

/// Whether the second slot beside `state_file` is there and MDM made it (whole or torn).
pub fn alt_is_ours(state_file: &Path) -> bool {
    matches!(alt_there(&alt_of(state_file)), Ok(Some(true)))
}

/// Whether either slot's name is taken (by a file of someone else's too), so a new download
/// can't have this state's place. A second slot MDM made, with no first beside it, takes none: it
/// is no state, and goes before the new download's first save ([`clear_lone_alt`]).
pub fn state_taken(state_file: &Path) -> bool {
    std::fs::symlink_metadata(state_file).is_ok()
        || (std::fs::symlink_metadata(alt_of(state_file)).is_ok() && !alt_is_ours(state_file))
}

/// Whether the download at `dest` has a resume state's name taken ([`state_taken`]).
pub fn place_has_state(dest: &Path) -> bool {
    state_taken(&state_path(dest))
}

/// The folder resume states are kept in instead of beside their downloads, once set.
static STATES: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Keep every resume state in `dir` (the app's own storage) instead of beside its download,
/// from now on in this process: set once, at the start, before any download. Android's (the
/// app's `android.rs`): its downloads are in the phone's shared storage (`Download/`), where
/// MediaProvider's file system (FUSE, Android 11 and later) keeps a database row for every file
/// and can fail a rename over a file that is there (`UNIQUE constraint failed: files._data`),
/// which is how a state was replaced, crash-safe, before slots; the app's own storage is a
/// plain file system, where that rename is atomic, and no other app sees the states there. The
/// folder is made here; an error if it can't be, or another folder was set already.
pub fn keep_states_in(dir: PathBuf) -> io::Result<()> {
    std::fs::create_dir_all(&dir)?;
    if STATES.get_or_init(|| dir.clone()) != &dir {
        return Err(io::Error::other("another folder holds the resume states"));
    }
    Ok(())
}

/// The folder [`keep_states_in`] set, if any.
pub fn states_dir() -> Option<&'static Path> {
    STATES.get().map(PathBuf::as_path)
}

/// How much of the download's name a state's own name keeps ([`state_path_in`]), in bytes: with
/// the hash and `.mdm.json` (26 bytes) it stays under file systems' 255 bytes for a name, whatever
/// its script (a Chinese or Japanese character takes 3 bytes in UTF-8, an emoji 4).
const NAME_BYTES: usize = 200;

/// `dest`'s resume state: `<dest>.mdm.json` beside it, or with `dir`, in that folder as
/// `<name>.<hash>.mdm.json`: the name (its first [`NAME_BYTES`] bytes, cut between two
/// characters) for a person looking, and 16 hex digits of the SHA-256 of `dest`'s whole path
/// ([`path_key`]), so two downloads of one name in two folders never share a state.
pub fn state_path_in(dir: Option<&Path>, dest: &Path) -> PathBuf {
    let Some(dir) = dir else {
        let mut s = dest.as_os_str().to_owned();
        s.push(".mdm.json");
        return PathBuf::from(s);
    };
    use sha2::Digest;
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut cut = 0;
    for (i, c) in name.char_indices() {
        if i + c.len_utf8() > NAME_BYTES {
            break;
        }
        cut = i + c.len_utf8();
    }
    let digest = sha2::Sha256::digest(path_key(dest).as_bytes());
    dir.join(format!(
        "{}.{}.mdm.json",
        &name[..cut],
        hex::encode(&digest[..8])
    ))
}

/// `dest` as one text for every way Android names the same place: the shared storage's other
/// names (`/sdcard`, `/storage/self/primary`) as `/storage/emulated/0`, and `.` and repeated `/`
/// left out. Text only: [`state_path`] is asked by the window's thread too, which makes no file
/// calls (#1292), so links aren't followed.
fn path_key(dest: &Path) -> String {
    let whole = dest.to_string_lossy();
    let parts: Vec<&str> = whole
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    let text = format!(
        "{}{}",
        if whole.starts_with('/') { "/" } else { "" },
        parts.join("/")
    );
    for other in ["/sdcard", "/storage/self/primary", "/mnt/sdcard"] {
        if let Some(rest) = text.strip_prefix(other)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("/storage/emulated/0{rest}");
        }
    }
    text
}

/// A state an earlier build kept beside the download (`<dest>.mdm.json`, in the phone's shared
/// storage) moved into the states' folder ([`keep_states_in`]), so the download goes on from
/// where it was: only a state that reads as one, of this download, and only when the folder
/// has none for it yet. True when one was moved.
pub fn adopt_beside(dest: &Path) -> bool {
    states_dir().is_some_and(|dir| adopt_beside_in(dir, dest))
}

/// [`adopt_beside`] into `dir`.
fn adopt_beside_in(dir: &Path, dest: &Path) -> bool {
    let (beside, kept) = (state_path_in(None, dest), state_path_in(Some(dir), dest));
    if kept.exists() || !beside.is_file() {
        return false;
    }
    let Ok(state) = ResumeState::load(&beside) else {
        return false;
    };
    if path_key(&state.dest) != path_key(dest) {
        return false;
    }
    if state.write(&kept).is_err() {
        return false;
    }
    remove_state(&beside);
    true
}

/// Downloads started under the app's former codename keep `<dest>.idmnext.json` and
/// `<dest>.idmnext.part`: rename them to today's names (only if those don't exist yet), so
/// they resume. Returns true when something was renamed.
pub fn migrate_legacy(dest: &Path) -> bool {
    let legacy = |suffix: &str| {
        let mut s = dest.as_os_str().to_owned();
        s.push(suffix);
        PathBuf::from(s)
    };
    let (old_state, old_part) = (legacy(".idmnext.json"), legacy(".idmnext.part"));
    let (new_state, new_part) = (state_path(dest), crate::naming::part_path(dest));
    if !old_state.exists() || new_state.exists() || new_part.exists() {
        return false;
    }
    // Part first: a state file without its part would be rejected on resume anyway.
    if old_part.exists() && std::fs::rename(&old_part, &new_part).is_err() {
        return false;
    }
    std::fs::rename(&old_state, &new_state).is_ok()
}

#[cfg(test)]
mod place_tests {
    use super::*;

    /// Beside the download by default; in the states' folder (Android's) by name and path, two
    /// downloads of one name in two folders apart, and a long name kept under 255 bytes.
    #[test]
    fn a_state_is_beside_its_download_or_in_the_states_folder() {
        let dest = Path::new("dl").join("Compressed").join("a.zip");
        assert_eq!(
            state_path_in(None, &dest),
            Path::new("dl").join("Compressed").join("a.zip.mdm.json")
        );
        let dir = Path::new("data").join("states");
        let kept = state_path_in(Some(&dir), &dest);
        assert_eq!(kept.parent(), Some(dir.as_path()));
        let name = kept.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with("a.zip.") && name.ends_with(".mdm.json"),
            "{name}"
        );
        assert_eq!(name.len(), "a.zip.".len() + 16 + ".mdm.json".len());
        assert_eq!(
            kept,
            state_path_in(Some(&dir), &dest),
            "the same every time"
        );
        let other = Path::new("dl").join("Other").join("a.zip");
        assert_ne!(kept, state_path_in(Some(&dir), &other));
        let long = Path::new("dl").join(format!("{}.bin", "\u{e9}".repeat(200)));
        let long = state_path_in(Some(&dir), &long);
        assert!(long.file_name().unwrap().len() <= 255);
    }

    /// A long name in any script keeps the state's name under 255 bytes, cut between two
    /// characters: Chinese (3 bytes each), emoji (4), a mix, at the limit and over it.
    #[test]
    fn a_long_name_in_any_script_fits() {
        let dir = Path::new("data").join("states");
        let bytes = |n: &str| {
            let p = state_path_in(Some(&dir), &Path::new("dl").join(n));
            let name = p.file_name().unwrap().to_str().unwrap().to_owned();
            assert!(name.len() <= 255, "{} bytes: {name}", name.len());
            assert!(name.ends_with(".mdm.json"));
            name
        };
        for name in [
            "\u{4e2d}".repeat(66) + ".zip",        // 202 bytes: just over
            "\u{4e2d}".repeat(84) + ".mp4",        // 256 bytes: the most a file name has
            "\u{1f600}".repeat(63) + ".bin",       // 256 bytes
            "\u{1f600}".repeat(50),                // 200 bytes: at the limit
            "a\u{4e2d}\u{1f600}\u{e9}".repeat(25), // 250 bytes, every width
        ] {
            let kept = bytes(&name);
            let prefix = kept.rsplitn(4, '.').last().unwrap().to_owned();
            assert!(prefix.len() <= NAME_BYTES);
            assert!(
                name.starts_with(&prefix),
                "cut between characters: {prefix}"
            );
        }
        // 200 bytes fit whole.
        let at = "\u{1f600}".repeat(50);
        assert!(bytes(&at).starts_with(&at));
    }

    /// A state an earlier build left beside its download moves into the states' folder once,
    /// whole; not one of another download, not over one already there, nor a file that isn't a
    /// state.
    #[test]
    fn a_state_beside_its_download_moves_in_once() {
        let dir = tempfile::tempdir().unwrap();
        let states = dir.path().join("states");
        std::fs::create_dir_all(&states).unwrap();
        let dest = dir.path().join("a.bin");
        let url = Url::parse("http://x/a.bin").unwrap();
        let mut s = ResumeState::new(url.clone(), url, dest.clone(), 10, Validators::default());
        s.write(&state_path_in(None, &dest)).unwrap();
        assert!(adopt_beside_in(&states, &dest));
        let kept = state_path_in(Some(&states), &dest);
        assert_eq!(ResumeState::load(&kept).unwrap(), s);
        assert!(!state_path_in(None, &dest).exists(), "moved, not copied");
        assert!(!adopt_beside_in(&states, &dest), "once");
        // One already in the folder stays as it is.
        s.size = 99;
        s.write(&state_path_in(None, &dest)).unwrap();
        assert!(!adopt_beside_in(&states, &dest));
        assert_eq!(ResumeState::load(&kept).unwrap().size, 10);
        // Another download's state, or a file that isn't one, stays where it is.
        let other = dir.path().join("b.bin");
        s.dest = dir.path().join("c.bin");
        s.write(&state_path_in(None, &other)).unwrap();
        assert!(!adopt_beside_in(&states, &other));
        let junk = dir.path().join("d.bin");
        std::fs::write(state_path_in(None, &junk), b"not a state").unwrap();
        assert!(!adopt_beside_in(&states, &junk));
        assert!(state_path_in(None, &junk).exists());
    }

    /// The shared storage's other names are the same place: the same state.
    #[test]
    fn the_shared_storage_by_any_name_is_one_place() {
        let dir = Path::new("data").join("states");
        let at = |p: &str| state_path_in(Some(&dir), Path::new(p));
        let real = at("/storage/emulated/0/Download/MisterDownloadManager/a.zip");
        assert_eq!(at("/sdcard/Download/MisterDownloadManager/a.zip"), real);
        assert_eq!(
            at("/storage/self/primary/Download/MisterDownloadManager/a.zip"),
            real
        );
        assert_eq!(
            at("/storage/emulated/0/Download/./MisterDownloadManager//a.zip"),
            real
        );
        assert_ne!(at("/sdcardx/Download/MisterDownloadManager/a.zip"), real);
    }

    /// A state written in the states' folder is read back from there, the next save going to
    /// its second slot beside it, no staging file left.
    #[test]
    fn a_state_in_the_states_folder_is_saved_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let states = dir.path().join("states");
        std::fs::create_dir_all(&states).unwrap();
        let dest = dir.path().join("a.bin");
        let at = state_path_in(Some(&states), &dest);
        let url = Url::parse("http://x/a.bin").unwrap();
        let mut s = ResumeState::new(url.clone(), url, dest, 10, Validators::default());
        s.write(&at).unwrap();
        s.size = 20;
        s.write(&at).unwrap();
        assert_eq!(ResumeState::load(&at).unwrap().size, 20);
        let mut names: Vec<PathBuf> = std::fs::read_dir(&states)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        let mut want = vec![at.clone(), alt_of(&at)];
        want.sort();
        assert_eq!(names, want);
    }
}

#[cfg(test)]
mod migrate_tests {
    use super::*;

    #[test]
    fn legacy_files_are_renamed_once() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a.zip");
        std::fs::write(dir.path().join("a.zip.idmnext.json"), b"{}").unwrap();
        std::fs::write(dir.path().join("a.zip.idmnext.part"), b"data").unwrap();
        assert!(migrate_legacy(&dest));
        assert!(state_path(&dest).exists());
        assert_eq!(
            std::fs::read(crate::naming::part_path(&dest)).unwrap(),
            b"data"
        );
        assert!(!dir.path().join("a.zip.idmnext.json").exists());
        assert!(!migrate_legacy(&dest), "nothing left to migrate");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A download of 1000 bytes with 400 of them written and none claimed yet, its progress saved
    /// while the disk answers a flush with the system's error `code`: what saving said, what the
    /// state in memory claims, and what the resume file on the disk claims (None: not written).
    fn saved_when_a_flush_answers(code: i32) -> (io::Result<()>, u64, Option<u64>) {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("file.zip");
        let part = create_part(&dest, 1000).unwrap();
        let url = Url::parse("http://127.0.0.1/file.zip").unwrap();
        let mut state =
            ResumeState::new(url.clone(), url, dest.clone(), 1000, Validators::default());
        let progress = vec![SavedSegment {
            start: 0,
            cursor: 400,
            end: 1000,
        }];
        let path = state_path(&dest);
        let said = crate::disk::refused::with(code, || state.save(&path, progress, &part));
        let on_disk = path
            .exists()
            .then(|| ResumeState::load(&path).unwrap().downloaded());
        (said, state.downloaded(), on_disk)
    }

    /// #3252: an SMB share on macOS answers the full flush (F_FULLFSYNC) with ENOTSUP, 45. The
    /// share's own plain flush is used and the progress is saved, instead of the download
    /// stopping with "Operation not supported".
    #[cfg(target_vendor = "apple")]
    #[test]
    fn a_share_without_the_full_flush_still_saves_progress() {
        let (said, claimed, on_disk) = saved_when_a_flush_answers(45);
        said.expect("the plain flush worked, so progress is saved");
        assert_eq!((claimed, on_disk), (400, Some(400)));
    }

    /// A disk that really fails (EIO, 5) or is full (28 on Unix) still stops the download, and
    /// nothing claims the bytes that never reached it: not the state in memory, nor its file.
    #[test]
    fn a_failed_flush_records_no_progress() {
        for code in [5, 28] {
            let (said, claimed, on_disk) = saved_when_a_flush_answers(code);
            assert_eq!(
                said.expect_err("the flush failed").raw_os_error(),
                Some(code)
            );
            assert_eq!((claimed, on_disk), (0, None), "error {code}");
        }
    }

    /// #1577: an answer is this file by its digests when they share one and none of the same
    /// name differs; another value of the same digest is another file.
    #[test]
    fn same_digest_needs_one_in_common_and_none_different() {
        let v = Validators {
            digests: vec!["x-oss-hash-crc64ecma=1".into(), "x-linked-etag=ab".into()],
            ..Validators::default()
        };
        let d = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(v.same_digest(&d(&["x-oss-hash-crc64ecma=1"])), Some(true));
        assert_eq!(
            v.same_digest(&d(&["x-oss-hash-crc64ecma=1", "x-linked-etag=cd"])),
            Some(false)
        );
        assert_eq!(v.same_digest(&d(&["x-oss-hash-crc64ecma=2"])), Some(false));
        assert_eq!(v.same_digest(&d(&["x-goog-hash:md5=1"])), None);
        assert_eq!(v.same_digest(&[]), None);
        assert_eq!(
            Validators::default().same_digest(&d(&["x-linked-etag=ab"])),
            None
        );
    }

    /// Whether the download went on from the browser's address is kept; a state without it (0.6.1's
    /// and older) loads, and one that didn't writes nothing new (#3298).
    #[test]
    fn the_browsers_address_is_kept_and_older_states_load() {
        let link: Url = "https://site.test/d/7".parse().unwrap();
        let end: Url = "https://files.test/a.zip".parse().unwrap();
        let mut s = ResumeState::new(link, end, "a.zip".into(), 10, Validators::default());
        let older = serde_json::to_value(&s).unwrap();
        assert!(older.get("at_browser_final").is_none());
        let back: ResumeState = serde_json::from_value(older).unwrap();
        assert!(!back.at_browser_final);
        s.at_browser_final = true;
        let back: ResumeState = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert!(back.at_browser_final);
    }

    /// A state saved before digests (or without one) reads as before, and one saved with them
    /// keeps them.
    #[test]
    fn digests_are_kept_in_the_state() {
        let old: Validators = serde_json::from_str(r#"{"etag":"\"a\"","etag_host":"h"}"#).unwrap();
        assert!(old.digests.is_empty() && !old.by_digest);
        let v = Validators {
            digests: vec!["x-oss-hash-crc64ecma=1".into()],
            by_digest: true,
            ..Validators::default()
        };
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<Validators>(&json).unwrap(), v);
        assert!(!serde_json::to_string(&old).unwrap().contains("digest"));
    }

    #[test]
    fn save_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a.bin");
        let part = File::create(dir.path().join("a.bin.part")).unwrap();
        let url: Url = "http://x/a.bin".parse().unwrap();
        let v = Validators::from_response(Some("\"e\""), None, None, Some("x"));
        let mut s = ResumeState::new(url.clone(), url, dest.clone(), 100, v);
        let segs = vec![
            SavedSegment {
                start: 0,
                cursor: 10,
                end: 50,
            },
            SavedSegment {
                start: 50,
                cursor: 60,
                end: 100,
            },
        ];
        s.save(&state_path(&dest), segs, &part).unwrap();
        let loaded = ResumeState::load(&state_path(&dest)).unwrap();
        assert_eq!(loaded, s);
        assert_eq!(loaded.downloaded(), 20);
    }

    const LM: &str = "Wed, 21 Oct 2015 07:28:00 GMT";
    const LATER: &str = "Wed, 21 Oct 2015 07:28:01 GMT";

    #[test]
    fn a_weak_or_malformed_etag_means_no_validator() {
        for etag in ["W/\"x\"", "unquoted", "\"a\"b\""] {
            let v = Validators::from_response(Some(etag), Some(LM), Some(LATER), Some("h"));
            assert_eq!(v, Validators::default(), "{etag}");
        }
    }

    #[test]
    fn a_date_counts_only_when_served_a_second_later() {
        let strong = Validators::from_response(None, Some(LM), Some(LATER), Some("h"));
        assert_eq!(strong.if_range(Some("h")), Some(LM));
        let same_second = Validators::from_response(None, Some(LM), Some(LM), Some("h"));
        assert_eq!(same_second.if_range(Some("h")), None);
        let no_date = Validators::from_response(None, Some(LM), None, Some("h"));
        assert_eq!(no_date.if_range(Some("h")), None);
    }

    /// #2730: copies under other dates found the same are known by their time however it is
    /// written; once there are any, ranges go without `If-Range`, and they are kept.
    #[test]
    fn dates_of_copies_found_the_same() {
        let mut v = Validators::from_response(None, Some(LM), Some(LATER), Some("h"));
        assert!(v.knows_date(LM) && v.knows_date(" Wed, 21 Oct 2015 07:28:00 GMT "));
        assert!(!v.knows_date(LATER) && !v.knows_date("not a date"));
        assert_eq!(v.if_range(Some("h")), Some(LM));
        v.same_dates.push(LATER.to_owned());
        assert!(v.knows_date(LATER));
        assert!(
            v.knows_date("Wednesday, 21-Oct-15 07:28:01 GMT"),
            "RFC 850's form"
        );
        assert_eq!(v.if_range(Some("h")), None);
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<Validators>(&json).unwrap(), v);
        let plain = serde_json::to_string(&Validators::default()).unwrap();
        assert!(!plain.contains("same_dates"), "{plain}");
    }

    /// #3486: copies under ETags of their own found the same are known by their ETag; once there
    /// are any, ranges go without `If-Range` (the own copy's validator is still there to compare
    /// with), and they are kept; an older state without them reads as before.
    #[test]
    fn etags_of_copies_found_the_same() {
        let mut v = Validators::from_response(Some("\"a\""), Some(LM), Some(LATER), Some("h"));
        assert!(v.knows_etag("\"a\"") && v.knows_etag(" \"a\" "));
        assert!(!v.knows_etag("\"b\""));
        assert_eq!(v.if_range(Some("h")), Some("\"a\""));
        v.same_etags.push("\"b\"".to_owned());
        assert!(v.knows_etag("\"b\"") && v.by_copies());
        assert_eq!(v.if_range(Some("h")), None);
        assert_eq!(v.own_validator(Some("h")), Some("\"a\""));
        assert_eq!(v.own_validator(Some("other")), Some(LM));
        let json = serde_json::to_string(&v).unwrap();
        assert_eq!(serde_json::from_str::<Validators>(&json).unwrap(), v);
        let plain = serde_json::to_string(&Validators::default()).unwrap();
        assert!(!plain.contains("same_etags"), "{plain}");
        let old: Validators = serde_json::from_str(r#"{"etag":"\"a\"","etag_host":"h"}"#).unwrap();
        assert!(old.same_etags.is_empty() && !old.by_copies());
    }

    #[test]
    fn the_etag_goes_only_to_its_host() {
        let v = Validators::from_response(Some("\"e\""), Some(LM), Some(LATER), Some("cdn1"));
        assert_eq!(v.if_range(Some("cdn1")), Some("\"e\""));
        assert_eq!(v.if_range(Some("cdn2")), Some(LM));
    }

    #[test]
    fn the_old_single_validator_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.bin.mdm.json");
        let old = r#"{"version":1,"url":"http://x/a","final_url":"http://cdn/a","dest":"a.bin",
            "size":5,"validator":"\"e\"","segments":[]}"#;
        std::fs::write(&p, old).unwrap();
        let s = ResumeState::load(&p).unwrap();
        assert_eq!(s.validators.if_range(Some("cdn")), Some("\"e\""));
    }

    #[test]
    fn rejects_garbage_and_other_versions() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.json");
        std::fs::write(&p, b"{not json").unwrap();
        assert!(ResumeState::load(&p).is_err());
        std::fs::write(&p, br#"{"version":99}"#).unwrap();
        assert!(ResumeState::load(&p).is_err());
    }

    /// A damaged state whose segment ends before it starts (the planner refuses it) is counted
    /// as no bytes: the count is made before that check, and must neither panic nor wrap.
    #[test]
    fn a_segment_that_goes_backwards_holds_no_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.bin.mdm.json");
        std::fs::write(
            &p,
            br#"{"version":1,"url":"http://x/a","final_url":"http://x/a","dest":"a.bin",
                 "size":100,"segments":[{"start":60,"cursor":10,"end":100}]}"#,
        )
        .unwrap();
        let s = ResumeState::load(&p).unwrap();
        assert_eq!(
            s.downloaded(),
            0,
            "nothing before a segment's start is on disk"
        );
        assert!(
            crate::planner::Planner::resume(s.size, 1, &s.segments).is_err(),
            "the state is refused, not counted as progress"
        );
    }
}

#[cfg(test)]
mod slot_tests {
    use super::*;

    fn sample(cursor: u64) -> ResumeState {
        let url: Url = "http://x/a.bin".parse().unwrap();
        let mut s = ResumeState::new(
            url.clone(),
            url,
            PathBuf::from("a.bin"),
            1000,
            Validators::default(),
        );
        s.segments = (0..20)
            .map(|i| SavedSegment {
                start: i * 50,
                cursor: i * 50 + cursor,
                end: i * 50 + 50,
            })
            .collect();
        s
    }

    fn is_bad(bytes: &[u8]) -> bool {
        matches!(decode_slot(bytes), Slot::Bad(_))
    }

    /// Where a slot's checksum member starts.
    fn check_at(bytes: &[u8]) -> usize {
        bytes
            .windows(CHECK_MARK.len())
            .rposition(|w| w == CHECK_MARK)
            .unwrap()
    }

    /// A folder for a download's state, and its first slot's path there.
    fn slots() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.bin.mdm.json");
        (dir, p)
    }

    /// Two saves at `p` (the second in the second slot): what each saved.
    fn write_twice(p: &Path) -> (ResumeState, ResumeState) {
        let (s1, s2) = (sample(1), sample(2));
        s1.write(p).unwrap();
        s2.write(p).unwrap();
        (s1, s2)
    }

    fn assert_unloadable(p: &Path) {
        let got = ResumeState::load(p);
        assert!(got.is_err(), "{got:?}");
    }

    #[test]
    fn alt_sits_beside_the_state() {
        assert_eq!(
            alt_of(Path::new("C:/d/film.mkv.mdm.json")),
            PathBuf::from("C:/d/film.mkv.mdm.alt")
        );
        assert_eq!(
            alt_of(Path::new("/x/film.mkv.0123456789abcdef.mdm.json")),
            PathBuf::from("/x/film.mkv.0123456789abcdef.mdm.alt")
        );
        assert_eq!(alt_of(Path::new("/x/odd")), PathBuf::from("/x/odd.mdm.alt"));
    }

    #[test]
    fn a_slot_round_trips() {
        let s = sample(10);
        let bytes = encode_slot(&s, 7).unwrap();
        assert!(bytes.starts_with(b"{\n  \"seq\": 7,"));
        assert!(bytes.starts_with(SLOT_START));
        match decode_slot(&bytes) {
            Slot::Valid { seq, state } => {
                assert_eq!(seq, 7);
                assert_eq!(state, s);
            }
            other => panic!("not valid: {other:?}"),
        }
    }

    #[test]
    fn torn_slots_are_refused() {
        let a = encode_slot(&sample(10), 7).unwrap();
        let b = encode_slot(&sample(20), 8).unwrap();
        let show = |what: &str, bytes: &[u8]| {
            assert!(is_bad(bytes), "{what}: {:?}", decode_slot(bytes));
        };

        show("truncated", &b[..b.len() - 10]);

        let mut tail = b.clone();
        tail.extend_from_slice(&a[a.len() - 40..]);
        show("b then the end of a", &tail);

        for cut in [512, 64] {
            assert!(
                a.len() > cut && b.len() > cut,
                "samples of {} and {} bytes are too short to splice at {cut}",
                a.len(),
                b.len()
            );
            let mut mixed = b[..cut].to_vec();
            mixed.extend_from_slice(&a[cut..]);
            show(&format!("b's first {cut} bytes, then a"), &mixed);
        }

        let mut flipped = b.clone();
        let at = flipped
            .windows(10)
            .position(|w| w == b"\"cursor\": ")
            .unwrap()
            + 10;
        flipped[at] = if flipped[at] == b'9' { b'8' } else { b'9' };
        show("a changed digit", &flipped);
    }

    #[test]
    fn an_old_state_is_legacy() {
        let s = sample(10);
        let bytes = serde_json::to_vec_pretty(&s).unwrap();
        assert!(!bytes.starts_with(SLOT_START));
        match decode_slot(&bytes) {
            Slot::Legacy(got) => assert_eq!(got, s),
            other => panic!("not legacy: {other:?}"),
        }
    }

    #[test]
    fn an_unknown_member_still_verifies() {
        // Built here on its own, not with the module's helpers: it pins the format on disk.
        use sha2::Digest;
        let bytes = encode_slot(&sample(10), 3).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let cut = text.rfind(",\n  \"check\": \"").unwrap();
        let (head, _) = text.split_at(cut);
        let head = head.replacen("\"seq\": 3,\n", "\"seq\": 3,\n  \"later\": 1,\n", 1);
        assert!(head.contains("\"later\""), "{head}");
        let check = hex::encode(&sha2::Sha256::digest(head.as_bytes())[..16]);
        let edited = format!("{head},\n  \"check\": \"{check}\"\n}}\n");
        match decode_slot(edited.as_bytes()) {
            Slot::Valid { seq, .. } => assert_eq!(seq, 3),
            other => panic!("not valid: {other:?}"),
        }
    }

    /// A slot with a save number but no checksum, or a checksum but no save number, is torn,
    /// never a state from before slots, even when it is still whole JSON.
    #[test]
    fn a_seq_without_a_check_is_torn() {
        let bytes = encode_slot(&sample(10), 7).unwrap();
        let mut no_check = bytes[..check_at(&bytes)].to_vec();
        no_check.extend_from_slice(b"\n}\n");
        assert!(serde_json::from_slice::<serde_json::Value>(&no_check).is_ok());
        assert!(is_bad(&no_check), "{:?}", decode_slot(&no_check));

        let text = String::from_utf8(bytes).unwrap();
        let no_seq = text.replacen("\"seq\": 7,\n  ", "", 1);
        assert!(!no_seq.contains("\"seq\""), "{no_seq}");
        assert!(serde_json::from_str::<serde_json::Value>(&no_seq).is_ok());
        assert!(
            is_bad(no_seq.as_bytes()),
            "{:?}",
            decode_slot(no_seq.as_bytes())
        );
    }

    /// What the slot file at `path` holds, read and decoded.
    fn slot_at(path: &Path) -> Slot {
        match std::fs::read(path) {
            Ok(bytes) => decode_slot(&bytes),
            Err(e) => Slot::Bad(format!("{}: {e}", path.display())),
        }
    }

    fn assert_valid(path: &Path, want_seq: u64, want: &ResumeState) {
        match slot_at(path) {
            Slot::Valid { seq, state } if seq == want_seq && &state == want => {}
            other => panic!("{}: want seq {want_seq}, read {other:?}", path.display()),
        }
    }

    /// Cut the last `n` bytes off the file at `path`, as a save cut short leaves it; its whole
    /// bytes back.
    fn tear(path: &Path, n: usize) -> Vec<u8> {
        let whole = std::fs::read(path).unwrap();
        std::fs::write(path, &whole[..whole.len() - n]).unwrap();
        whole
    }

    #[test]
    fn saves_alternate_between_the_slots() {
        let (_dir, p) = slots();
        let alt = alt_of(&p);
        let (s1, s2, s3) = (sample(1), sample(2), sample(3));
        s1.write(&p).unwrap();
        assert_valid(&p, 1, &s1);
        assert!(!alt.exists(), "the first save makes only the first slot");
        s2.write(&p).unwrap();
        assert_valid(&alt, 2, &s2);
        assert_valid(&p, 1, &s1);
        s3.write(&p).unwrap();
        assert_valid(&p, 3, &s3);
        assert_valid(&alt, 2, &s2);
        assert_eq!(ResumeState::load(&p), Ok(s3));
    }

    #[test]
    fn a_torn_newest_slot_falls_back_to_the_other() {
        let (_dir, p) = slots();
        let alt = alt_of(&p);
        let (s1, s2) = write_twice(&p);
        let s3 = sample(3);
        let whole = tear(&alt, 10);
        assert_eq!(ResumeState::load(&p), Ok(s1));
        std::fs::write(&alt, whole).unwrap();
        assert_eq!(ResumeState::load(&p), Ok(s2.clone()));
        s3.write(&p).unwrap();
        assert_valid(&p, 3, &s3);
        tear(&p, 10);
        assert_eq!(ResumeState::load(&p), Ok(s2));
    }

    /// The slot this process saved last, torn since behind its back (a sync client, an
    /// antivirus): a look at the slots finds the other one newest, and the next save goes over
    /// the torn one, never over the only whole one.
    #[test]
    fn a_write_after_loading_a_torn_newest_slot_goes_to_the_torn_slot() {
        let (_dir, p) = slots();
        let alt = alt_of(&p);
        let (s1, _) = write_twice(&p);
        let s3 = sample(3);
        tear(&alt, 10);
        assert_eq!(ResumeState::load(&p), Ok(s1.clone()));
        s3.write(&p).unwrap();
        assert_valid(&p, 1, &s1);
        assert_valid(&alt, 2, &s3);
        assert_eq!(ResumeState::load(&p), Ok(s3));
    }

    /// A first slot that is torn beside a second that can't be read (here a folder of its
    /// name): the error says why the second couldn't be read.
    #[test]
    fn a_torn_first_slot_beside_an_unreadable_second_names_the_second() {
        let (_dir, p) = slots();
        sample(1).write(&p).unwrap();
        tear(&p, 10);
        std::fs::create_dir(alt_of(&p)).unwrap();
        let e = ResumeState::load(&p).unwrap_err();
        assert!(e.contains(&alt_of(&p).display().to_string()), "{e}");
    }

    /// A slot another program holds a moment without letting others write it (a sync client,
    /// a scanner) is saved once it lets go, as the save that replaced the file was.
    #[cfg(windows)]
    #[test]
    fn a_slot_held_a_moment_by_another_program_is_still_saved() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_dir, p) = slots();
        write_twice(&p);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&p)
            .unwrap();
        let other = std::thread::spawn(move || {
            // sleep-ok: the other program lets go of the slot only after the save has found it held.
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(held);
        });
        let s3 = sample(3);
        let saved = s3.write(&p);
        other.join().unwrap();
        saved.unwrap();
        assert_valid(&p, 3, &s3);
    }

    #[test]
    fn both_slots_bad_is_an_error() {
        let (_dir, p) = slots();
        write_twice(&p);
        tear(&p, 10);
        tear(&alt_of(&p), 10);
        assert_unloadable(&p);
    }

    /// `s` as an MDM from before slots wrote it.
    fn old_format(s: &ResumeState) -> Vec<u8> {
        serde_json::to_vec_pretty(s).unwrap()
    }

    /// A state from before slots in the first slot is newer than any second slot (an older
    /// version saved last), and this version's first save already counts over it: whoever
    /// updates, resumes and pauses goes on from there. It is in both files, so one cut short in
    /// the first is still found in the second.
    #[test]
    fn the_first_save_over_an_old_state_counts() {
        for stale in [None, Some(50)] {
            for loaded in [true, false] {
                let (_dir, p) = slots();
                let alt = alt_of(&p);
                let (old, new, next) = (sample(1), sample(3), sample(4));
                if let Some(seq) = stale {
                    std::fs::write(&alt, encode_slot(&sample(2), seq).unwrap()).unwrap();
                }
                std::fs::write(&p, old_format(&old)).unwrap();
                if loaded {
                    assert_eq!(ResumeState::load(&p), Ok(old));
                }
                new.write(&p).unwrap();
                let whole = std::fs::read(&p).unwrap();
                assert_eq!(ResumeState::load(&p), Ok(new.clone()), "{stale:?} {loaded}");
                tear(&p, 10);
                assert_eq!(ResumeState::load(&p), Ok(new), "{stale:?} {loaded}: torn");
                std::fs::write(&p, whole).unwrap();
                forget_cached(&p);
                next.write(&p).unwrap();
                assert_eq!(ResumeState::load(&p), Ok(next), "{stale:?} {loaded}: next");
            }
        }
    }

    /// The rule of every save: once it returns, a start finds it, whatever was there before and
    /// whether this process looks at the files between two saves or not.
    #[test]
    fn a_save_that_returned_is_the_one_a_start_finds() {
        let old = |p: &Path| std::fs::write(p, old_format(&sample(40))).unwrap();
        let alt = |p: &Path, bytes: &[u8]| std::fs::write(alt_of(p), bytes).unwrap();
        let slot = |seq| encode_slot(&sample(41), seq).unwrap();
        type Before<'a> = (&'a str, &'a dyn Fn(&Path));
        let befores: [Before; 8] = [
            ("nothing", &|_| {}),
            ("an old state", &old),
            ("an old state, a slot", &|p| {
                old(p);
                alt(p, &slot(7));
            }),
            ("an old state, a foreign file", &|p| {
                old(p);
                alt(p, b"my notes");
            }),
            ("one slot", &|p| std::fs::write(p, slot(5)).unwrap()),
            ("two slots", &|p| {
                std::fs::write(p, slot(5)).unwrap();
                alt(p, &slot(6));
            }),
            ("a slot, zeros", &|p| {
                std::fs::write(p, slot(5)).unwrap();
                alt(p, &[0; 5000]);
            }),
            ("a lone second slot", &|p| alt(p, &slot(9))),
        ];
        for (name, before) in befores {
            for looks in [false, true] {
                let (_dir, p) = slots();
                before(&p);
                for n in 1..=5 {
                    sample(n).write(&p).unwrap();
                    let known = newest().get(&p).copied();
                    assert_eq!(
                        ResumeState::load(&p),
                        Ok(sample(n)),
                        "over {name}, save {n}, looks: {looks}"
                    );
                    if !looks {
                        newest().insert(p.clone(), known.unwrap());
                    }
                }
            }
        }
    }

    /// The first save after a load knows from it which slot is newest, and doesn't read both in
    /// full again before it writes one. But only the last load: what another program (the CLI's
    /// `resume`) saved since this process's own save is seen by the load before the next one.
    #[test]
    fn a_load_says_which_slot_is_newest() {
        let (_dir, p) = slots();
        write_twice(&p);
        forget_cached(&p);
        ResumeState::load(&p).unwrap();
        let known = newest().get(&p).map(|n| (n.slot, n.seq, n.legacy));
        assert_eq!(known, Some((1, 2, false)));
        // Another program's save, which this process hasn't seen.
        std::fs::write(&p, encode_slot(&sample(7), 3).unwrap()).unwrap();
        assert_eq!(ResumeState::load(&p), Ok(sample(7)));
        sample(8).write(&p).unwrap();
        assert_valid(&p, 3, &sample(7));
        assert_valid(&alt_of(&p), 4, &sample(8));
    }

    /// An MDM from before slots reads the first slot alone.
    #[test]
    fn the_last_save_is_put_in_the_first_slot_too() {
        let (_dir, p) = slots();
        let (_, s2) = write_twice(&p);
        s2.write_first(&p).unwrap();
        assert_valid(&p, 3, &s2);
        assert_valid(&alt_of(&p), 2, &s2);
        let alone: ResumeState = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(alone, s2);
        s2.write_first(&p).unwrap();
        assert_valid(&p, 3, &s2);
    }

    /// The second slot held by another program: a moment, and a save and a load wait for it;
    /// longer, and a save goes to the first slot, while a load says so rather than going on from
    /// the older save there.
    #[cfg(windows)]
    #[test]
    fn a_second_slot_held_by_another_program() {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |p: &Path| {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(alt_of(p))
                .unwrap()
        };
        let let_go_soon = |held: File| {
            std::thread::spawn(move || {
                // sleep-ok: the other program lets go only after the slot has been found held.
                std::thread::sleep(std::time::Duration::from_millis(50));
                drop(held);
            })
        };
        let (_dir, p) = slots();
        let (_, s2) = write_twice(&p);
        let other = let_go_soon(hold(&p));
        let got = ResumeState::load(&p);
        other.join().unwrap();
        assert_eq!(got, Ok(s2));

        sample(3).write(&p).unwrap();
        let other = let_go_soon(hold(&p));
        let saved = sample(4).write(&p);
        other.join().unwrap();
        saved.unwrap();
        assert_valid(&alt_of(&p), 4, &sample(4));

        sample(5).write(&p).unwrap();
        let held = hold(&p);
        let saved = sample(6).write(&p);
        let unread = ResumeState::load(&p).map(|s| s.downloaded());
        drop(held);
        saved.unwrap();
        assert!(
            unread.as_ref().is_err_and(|e| e.contains(".mdm.alt")),
            "{unread:?}"
        );
        assert_eq!(ResumeState::load(&p), Ok(sample(6)));
    }

    /// The same where a file is closed to MDM by its permissions.
    #[cfg(unix)]
    #[test]
    fn a_second_slot_that_cant_be_read() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, p) = slots();
        let alt = alt_of(&p);
        let mode = |m| std::fs::set_permissions(&alt, PermissionsExt::from_mode(m)).unwrap();
        write_twice(&p);
        mode(0o000);
        if File::open(&alt).is_ok() {
            return; // Root reads everything.
        }
        let e = ResumeState::load(&p).map(|s| s.downloaded());
        assert!(e.as_ref().is_err_and(|e| e.contains(".mdm.alt")), "{e:?}");
        sample(3).write(&p).unwrap();
        // Its turn is the second slot's again: the first is replaced instead.
        sample(4).write(&p).unwrap();
        mode(0o600);
        assert_eq!(ResumeState::load(&p), Ok(sample(4)));
    }

    /// A second slot a power cut left as zeros is MDM's: it is saved over, and goes with the
    /// download. One that is damaged another way may be anyone's: it stays, and the saves go to
    /// the first slot.
    #[test]
    fn a_damaged_second_slot_never_stops_the_saves() {
        for (left, ours) in [(vec![0u8; 5000], true), (vec![0xa5u8; 5000], false)] {
            let (_dir, p) = slots();
            let alt = alt_of(&p);
            sample(1).write(&p).unwrap();
            std::fs::write(&alt, &left).unwrap();
            assert_eq!(alt_is_ours(&p), ours);
            for n in 2..=4 {
                assert_eq!(ResumeState::load(&p), Ok(sample(n - 1)));
                sample(n).write(&p).unwrap();
            }
            assert_eq!(ResumeState::load(&p), Ok(sample(4)));
            remove_state(&p);
            let stays = std::fs::read(&alt).ok();
            assert_eq!(stays, (!ours).then_some(left));
        }
    }

    /// A link at the second slot's name isn't followed: neither the file it names nor the link is
    /// written or removed, whatever that file holds.
    #[cfg(unix)]
    #[test]
    fn a_link_at_the_second_slots_name_is_never_followed() {
        let (dir, p) = slots();
        let alt = alt_of(&p);
        let theirs = dir.path().join("theirs");
        let held = encode_slot(&sample(9), 90).unwrap();
        std::fs::write(&theirs, &held).unwrap();
        std::os::unix::fs::symlink(&theirs, &alt).unwrap();
        for n in 1..=3 {
            sample(n).write(&p).unwrap();
            assert_eq!(ResumeState::load(&p), Ok(sample(n)));
        }
        remove_state(&p);
        assert_eq!(std::fs::read(&theirs).unwrap(), held);
        assert_eq!(std::fs::read_link(&alt).unwrap(), theirs);
    }

    #[test]
    fn an_orphan_alt_is_not_a_state() {
        let (_dir, p) = slots();
        std::fs::write(alt_of(&p), encode_slot(&sample(1), 5).unwrap()).unwrap();
        assert_unloadable(&p);
    }

    /// A second slot an earlier download left at the same place goes before a new download's
    /// first save, so its higher save number never wins.
    #[test]
    fn a_stale_alt_never_wins_over_a_new_download() {
        let (_dir, p) = slots();
        let alt = alt_of(&p);
        std::fs::write(&alt, encode_slot(&sample(9), 50).unwrap()).unwrap();
        let s1 = sample(1);
        s1.write(&p).unwrap();
        assert_eq!(ResumeState::load(&p), Ok(s1));
        assert!(!alt.exists(), "{:?}", slot_at(&alt));
    }

    /// A file of someone else's at the second slot's name is never written over or removed, and
    /// keeps the place taken. A download that has it beside it is saved all the same.
    #[test]
    fn a_foreign_alt_file_is_never_written_or_removed() {
        let (dir, p) = slots();
        // There before the first save, or since.
        for (n, before) in [("a", true), ("b", false)] {
            let p = p.with_file_name(format!("{n}.mdm.json"));
            let alt = alt_of(&p);
            if before {
                std::fs::write(&alt, b"my notes").unwrap();
                assert!(state_taken(&p));
            }
            sample(1).write(&p).unwrap();
            std::fs::write(&alt, b"my notes").unwrap();
            for n in 2..=4 {
                sample(n).write(&p).unwrap();
                assert_eq!(ResumeState::load(&p), Ok(sample(n)));
            }
            assert!(!alt_is_ours(&p));
            remove_state(&p);
            assert!(!p.exists() && state_taken(&p));
            assert_eq!(std::fs::read(&alt).unwrap(), b"my notes");
        }
        let left = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, 2, "only their two files");
    }

    #[test]
    fn remove_state_removes_both_slots() {
        let (_dir, p) = slots();
        let alt = alt_of(&p);
        assert!(!state_taken(&p) && !alt_is_ours(&p));
        write_twice(&p);
        assert!(state_taken(&p) && alt_is_ours(&p));
        remove_state(&p);
        assert!(!p.exists() && !alt.exists());
        assert!(!state_taken(&p));
        assert_unloadable(&p);
        remove_state(&p);

        // A torn or empty second slot is still one MDM made.
        for left in [&encode_slot(&sample(3), 4).unwrap()[..40], &b""[..]] {
            sample(1).write(&p).unwrap();
            std::fs::write(&alt, left).unwrap();
            assert!(alt_is_ours(&p), "{left:?}");
            remove_state(&p);
            assert!(!p.exists() && !alt.exists(), "{left:?}");
        }

        // A new download there starts again from the first slot.
        let s = sample(5);
        s.write(&p).unwrap();
        assert_valid(&p, 1, &s);
    }

    /// A save over a slot that is there writes into that file (no new file renamed over it),
    /// and leaves no staging file.
    #[test]
    fn rewriting_an_existing_slot_does_not_replace_the_file() {
        use std::io::{Read, Seek};
        let (dir, p) = slots();
        sample(1).write(&p).unwrap();
        // A file replaced by a rename keeps its old bytes behind this handle: the check on every
        // system.
        let mut held = File::open(&p).unwrap();
        sample(2).write(&p).unwrap();
        // On macOS a file renamed over another has a creation time of its own. Not on Windows,
        // where NTFS gives a file made under a name freed less than 15 s ago the old file's.
        #[cfg(target_os = "macos")]
        let born = {
            let born = std::fs::metadata(&p).unwrap().created().unwrap();
            // sleep-ok: a file made after this would have a later creation time than the one read.
            std::thread::sleep(std::time::Duration::from_millis(20));
            born
        };
        let s3 = sample(3);
        s3.write(&p).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(std::fs::metadata(&p).unwrap().created().unwrap(), born);
        let mut seen = Vec::new();
        held.rewind().unwrap();
        held.read_to_end(&mut seen).unwrap();
        match decode_slot(&seen) {
            Slot::Valid { seq: 3, state } if state == s3 => {}
            other => panic!("the file held open reads {other:?}"),
        }
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.ends_with("tmp")),
            "a staging file is left: {names:?}"
        );
        assert_eq!(names.len(), 2, "{names:?}");
    }

    /// Android's move into the states' folder takes the newest of the two slots beside the
    /// download and leaves neither behind.
    #[test]
    fn an_adopted_state_takes_the_newest_slot() {
        let dir = tempfile::tempdir().unwrap();
        let states = dir.path().join("states");
        std::fs::create_dir_all(&states).unwrap();
        let dest = dir.path().join("a.bin");
        let beside = state_path_in(None, &dest);
        let (mut s1, mut s2) = (sample(1), sample(2));
        s1.dest = dest.clone();
        s2.dest = dest.clone();
        s1.write(&beside).unwrap();
        s2.write(&beside).unwrap();
        assert!(adopt_beside_in(&states, &dest));
        assert_eq!(
            ResumeState::load(&state_path_in(Some(&states), &dest)),
            Ok(s2)
        );
        assert!(!beside.exists() && !alt_of(&beside).exists());
    }
}
