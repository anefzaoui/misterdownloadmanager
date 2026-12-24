//! Downloads the browser add-on hands the phone's MDM (#2743). A phone's browser has no native
//! messaging, so the add-on opens a link Android gives to MDM alone (`LINK`, in the app's
//! manifest), and what it says travels sealed in it:
//!
//! * A code MDM shows once ([`Browsers::code`]) is typed or pasted into the add-on. The add-on
//!   answers with a hello sealed with a key made from it, which carries a key of its own; from
//!   then on only that one counts, and the code is worth nothing.
//! * Each hand-over is sealed (AES-256-GCM) with that browser's key: a web page, another add-on
//!   or another app can't make one, and the browser that carries it can't read it.
//! * Each is taken once, and only while it is fresh: a link Android gives MDM again (the app
//!   reopened from the recent ones) or one kept by somebody adds nothing.
//!
//! `extension/phone.js` is the other half; `testdata/addon.json` is what both are tested against.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::devices::{clean_name, now, random};

/// The link's scheme and host: `mdm-addon://handoff/<sealed>`.
pub const LINK: &str = "mdm-addon://handoff/";
/// How long a code can be used, in seconds.
pub const CODE_LIFE: i64 = 600;
/// How old a hand-over may be, in seconds: the person may take a while over the browser's
/// "open in another app" question.
const FRESH: i64 = 600;
/// How far ahead its time may be (the clock set back between the two).
const AHEAD: i64 = 300;
/// How long a hand-over is remembered, and how many past those that could still be taken: one
/// Android gives again days later is known, not told as a new one that came late.
const REMEMBERED: i64 = 30 * 24 * 3600;
const MAX_REMEMBERED: usize = 500;
/// The most browsers connected at once.
pub const MAX_BROWSERS: usize = 8;
/// The longest sealed text read (Firefox cuts a link at 25,000 characters).
const MAX_SEALED: usize = 64 * 1024;

const VERSION: u8 = 1;
const NONCE: usize = 12;
/// What each sealed text is tied to, besides its key.
const ABOUT: &[u8] = b"mdm-addon/1";
/// A code's letters: no I, L, O or U, so none is read as a digit or another letter.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

type Key = [u8; 32];

/// One connected browser.
#[derive(Clone, Serialize, Deserialize)]
pub struct Browser {
    /// A short id of its own (the settings' Disconnect names it).
    pub id: u32,
    /// The browser's name ("Firefox").
    pub name: String,
    /// When it was connected and last handed something over, Unix seconds.
    pub added: i64,
    pub seen: i64,
    #[serde(with = "hex_key")]
    key: Key,
}

/// The code shown now.
#[derive(Clone, Serialize, Deserialize)]
struct Code {
    #[serde(with = "hex_key")]
    seed: [u8; 16],
    until: i64,
    /// Its hello came: not shown any more, nor good for another browser.
    #[serde(default)]
    used: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    browsers: Vec<Browser>,
    code: Option<Code>,
    /// The hand-overs seen: nonce and time.
    taken: Vec<(String, i64)>,
}

/// The connected browsers, kept in a file of their own that only the app reads.
pub struct Browsers {
    path: Option<PathBuf>,
    kept: Kept,
}

/// What a hand-over says, once opened.
#[derive(Debug, PartialEq)]
pub enum Said {
    /// The add-on of this browser is connected now.
    Connected(String),
    /// From the browser of this name: what it hands over (its own JSON).
    Items(String, Vec<serde_json::Value>),
}

/// Why a hand-over isn't taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Sealed by no browser connected here, or not a hand-over at all.
    Unknown,
    /// Seen before.
    Again,
    /// Its code connected a browser already.
    Used,
    /// Too old (or its clock is wrong).
    Old,
    /// The code it was made with has run out.
    Expired,
    /// Sealed right, with something in it this version doesn't read.
    Unread,
    /// As many browsers as there can be are connected.
    Full,
}

#[derive(Deserialize)]
struct Letter {
    /// When it was sealed, Unix milliseconds.
    at: f64,
    #[serde(default)]
    app: String,
    /// A hello's: the key the add-on seals with from now on.
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    items: Vec<serde_json::Value>,
}

mod hex_key {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(k: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(k))
    }

    pub fn deserialize<'de, D: Deserializer<'de>, const N: usize>(
        d: D,
    ) -> Result<[u8; N], D::Error> {
        // Never the text itself in the error.
        let text = String::deserialize(d)?;
        let mut k = [0u8; N];
        hex::decode_to_slice(text, &mut k).map_err(|_| D::Error::custom("not a key"))?;
        Ok(k)
    }
}

/// The key a code makes.
fn code_key(seed: &[u8]) -> Key {
    let mut h = sha2::Sha256::new();
    h.update(b"mdm-addon code 1\0");
    h.update(seed);
    h.finalize().into()
}

/// The code as it is shown: 16 random bytes and 12 bits that catch a mistyped letter, 28
/// letters in groups of four.
fn code_text(seed: &[u8; 16]) -> String {
    let mut h = sha2::Sha256::new();
    h.update(b"mdm-addon check 1\0");
    h.update(seed);
    let check = h.finalize();
    let mut bytes = seed.to_vec();
    bytes.extend([check[0], check[1]]);
    let mut out = String::with_capacity(34);
    for i in 0..28 {
        if i > 0 && i % 4 == 0 {
            out.push('-');
        }
        // Bits i*5 .. i*5+5, from the most significant one on.
        let letter = (0..5).fold(0usize, |v, b| {
            let bit = i * 5 + b;
            (v << 1) | usize::from((bytes[bit / 8] >> (7 - bit % 8)) & 1)
        });
        out.push(char::from(LETTERS[letter]));
    }
    out
}

/// `sealed`'s first bytes (the nonce) and what it says, if `key` sealed it.
fn unseal(key: &Key, bytes: &[u8]) -> Option<Vec<u8>> {
    use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
    let (nonce, rest) = bytes.get(1..)?.split_at_checked(NONCE)?;
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    let mut buf = rest.to_vec();
    let n = key
        .open_in_place(nonce, Aad::from(ABOUT), &mut buf)
        .ok()?
        .len();
    buf.truncate(n);
    Some(buf)
}

impl Browsers {
    /// The list kept at `path` (None: in memory only, for tests).
    pub fn load(path: Option<PathBuf>) -> Browsers {
        let kept = match path.as_ref().map(std::fs::read) {
            Some(Ok(b)) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                // Its place only: the file holds keys.
                tracing::warn!("the connected browsers can't be read (line {})", e.line());
                Kept::default()
            }),
            _ => Kept::default(),
        };
        Browsers { path, kept }
    }

    /// Written now; false when it couldn't be (said in the log).
    fn save(&self) -> bool {
        let Some(path) = &self.path else {
            return true;
        };
        let written = serde_json::to_vec_pretty(&self.kept)
            .map_err(std::io::Error::from)
            .and_then(|json| {
                if let Some(dir) = path.parent() {
                    mdm_ipc::private_dir(dir)?;
                }
                mdm_ipc::private_write(path, &json)
            });
        if let Err(e) = &written {
            tracing::warn!("the connected browsers could not be saved: {e}");
        }
        written.is_ok()
    }

    pub fn list(&self) -> &[Browser] {
        &self.kept.browsers
    }

    /// The code to show, while there is one, and the seconds it has left.
    pub fn shown_code(&self) -> Option<(String, i64)> {
        self.code_at(now())
    }

    fn code_at(&self, now: i64) -> Option<(String, i64)> {
        let c = self.kept.code.as_ref().filter(|c| !c.used)?;
        let left = c.until - now;
        (1..=CODE_LIFE)
            .contains(&left)
            .then(|| (code_text(&c.seed), left))
    }

    /// Make a new code (the one before it is worth nothing from now on). None: as many browsers
    /// as there can be are connected.
    pub fn new_code(&mut self) -> Option<String> {
        if self.kept.browsers.len() >= MAX_BROWSERS {
            return None;
        }
        let mut seed = [0u8; 16];
        seed.copy_from_slice(&random(16));
        self.kept.code = Some(Code {
            seed,
            until: now() + CODE_LIFE,
            used: false,
        });
        self.save();
        Some(code_text(&seed))
    }

    /// The code shown isn't wanted any more.
    pub fn drop_code(&mut self) {
        if self.kept.code.take().is_some() {
            self.save();
        }
    }

    /// Disconnect browser `id`; true when it was there.
    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.kept.browsers.len();
        self.kept.browsers.retain(|b| b.id != id);
        let removed = self.kept.browsers.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    /// What `sealed` (the link's last part) says, if a connected browser, or the one the code
    /// was given to, sealed it, and it is taken for the first time.
    pub fn take(&mut self, sealed: &str) -> Result<Said, Refused> {
        self.take_at(sealed, now())
    }

    fn take_at(&mut self, sealed: &str, now: i64) -> Result<Said, Refused> {
        if sealed.len() > MAX_SEALED {
            return Err(Refused::Unknown);
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(sealed)
            .map_err(|_| Refused::Unknown)?;
        if bytes.first() != Some(&VERSION) {
            return Err(Refused::Unknown);
        }
        let from = self
            .kept
            .browsers
            .iter()
            .enumerate()
            .find_map(|(i, b)| Some((Some(i), unseal(&b.key, &bytes)?)));
        let (from, text) = match from {
            Some(f) => f,
            None => {
                let c = self.kept.code.as_ref().ok_or(Refused::Unknown)?;
                let text = unseal(&code_key(&c.seed), &bytes).ok_or(Refused::Unknown)?;
                (None, text)
            }
        };
        let nonce = hex::encode(&bytes[1..=NONCE]);
        if self.kept.taken.iter().any(|(n, _)| *n == nonce) {
            return Err(Refused::Again);
        }
        let code = self.kept.code.as_ref().filter(|_| from.is_none());
        if code.is_some_and(|c| c.used) {
            return self.refuse(nonce, now, Refused::Used);
        }
        if code.is_some_and(|c| now >= c.until) {
            return self.refuse(nonce, now, Refused::Expired);
        }
        let letter: Letter = serde_json::from_slice(&text).map_err(|_| Refused::Unread)?;
        let at = (letter.at / 1000.0) as i64;
        if at < now - FRESH || at > now + AHEAD {
            return self.refuse(nonce, now, Refused::Old);
        }
        let name = match clean_name(&letter.app) {
            n if n.is_empty() => "?".to_owned(),
            n => n,
        };
        let said = match from {
            Some(i) => {
                if letter.items.is_empty() {
                    return Err(Refused::Unread);
                }
                let b = &mut self.kept.browsers[i];
                b.seen = now;
                Said::Items(b.name.clone(), letter.items)
            }
            None => {
                let key: Key = letter
                    .key
                    .and_then(|k| URL_SAFE_NO_PAD.decode(k).ok())
                    .and_then(|k| k.try_into().ok())
                    .ok_or(Refused::Unread)?;
                if self.kept.browsers.len() >= MAX_BROWSERS {
                    return Err(Refused::Full);
                }
                let id = (1..)
                    .find(|n| self.kept.browsers.iter().all(|b| b.id != *n))
                    .unwrap_or(0);
                self.kept.browsers.push(Browser {
                    id,
                    name: name.clone(),
                    added: now,
                    seen: now,
                    key,
                });
                if let Some(c) = &mut self.kept.code {
                    c.used = true;
                }
                Said::Connected(name)
            }
        };
        self.remember(nonce, at.max(now), now);
        Ok(said)
    }

    /// `why`, said once: the same hand-over again is `Again`.
    fn refuse(&mut self, nonce: String, now: i64, why: Refused) -> Result<Said, Refused> {
        self.remember(nonce, now, now);
        Err(why)
    }

    /// The hand-over `nonce`, of the time `at`, isn't taken again, a restart between included. The
    /// oldest go when there are many, never one that could still be taken.
    fn remember(&mut self, nonce: String, at: i64, now: i64) {
        let taken = &mut self.kept.taken;
        taken.retain(|(_, t)| *t >= now - REMEMBERED);
        let mut over = (taken.len() + 1).saturating_sub(MAX_REMEMBERED);
        taken.retain(|(_, t)| {
            let goes = over > 0 && *t < now - FRESH - AHEAD;
            over -= usize::from(goes);
            !goes
        });
        taken.push((nonce, at));
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seal `text` with `key`, as phone.js does.
    fn seal(key: &Key, text: &str) -> String {
        use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
        let nonce = random(NONCE);
        let mut buf = text.as_bytes().to_vec();
        LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).unwrap())
            .seal_in_place_append_tag(
                Nonce::try_assume_unique_for_key(&nonce).unwrap(),
                Aad::from(ABOUT),
                &mut buf,
            )
            .unwrap();
        let mut all = vec![VERSION];
        all.extend(nonce);
        all.extend(buf);
        URL_SAFE_NO_PAD.encode(all)
    }

    const KEY: Key = [7; 32];

    fn hello(b: &Browsers, app: &str, key: Key) -> String {
        let seed = b.kept.code.as_ref().unwrap().seed;
        let text = serde_json::json!({
            "at": now() * 1000, "app": app, "key": URL_SAFE_NO_PAD.encode(key),
        });
        seal(&code_key(&seed), &text.to_string())
    }

    fn items(at: i64) -> String {
        let text = serde_json::json!({
            "at": at * 1000, "items": [{ "kind": "file", "url": "https://files.example/a.zip" }],
        });
        seal(&KEY, &text.to_string())
    }

    fn connected(path: Option<PathBuf>) -> Browsers {
        let mut b = Browsers::load(path);
        b.new_code().unwrap();
        let h = hello(&b, "Firefox", KEY);
        assert_eq!(b.take(&h), Ok(Said::Connected("Firefox".into())));
        b
    }

    #[test]
    fn the_add_on_and_mdm_agree() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../testdata/addon.json")).unwrap();
        let text = |k: &str| v[k].as_str().unwrap();
        let seed: [u8; 16] = hex::decode(text("seed")).unwrap().try_into().unwrap();
        assert_eq!(code_text(&seed), text("code"));
        assert_eq!(hex::encode(code_key(&seed)), text("key"));
        let bytes = URL_SAFE_NO_PAD.decode(text("sealed")).unwrap();
        let said = unseal(&code_key(&seed), &bytes).unwrap();
        assert_eq!(String::from_utf8(said).unwrap(), text("text"));
    }

    #[test]
    fn a_browser_connects_with_the_code_once() {
        let mut b = Browsers::load(None);
        assert!(b.shown_code().is_none());
        let code = b.new_code().unwrap();
        assert_eq!(b.shown_code().unwrap().0, code);
        assert_eq!(code.len(), 28 + 6);
        let h = hello(&b, "Fire\nfox", KEY);
        assert_eq!(b.take(&h), Ok(Said::Connected("Firefox".into())));
        assert!(b.shown_code().is_none(), "used: not shown any more");
        // The same link again, and another browser with the same code.
        assert_eq!(b.take(&h), Err(Refused::Again));
        let other = hello(&b, "Other", [9; 32]);
        assert_eq!(b.take(&other), Err(Refused::Used));
        assert_eq!(b.take(&other), Err(Refused::Again), "said once");
        assert_eq!(b.list().len(), 1);
    }

    #[test]
    fn a_code_ends_with_its_time_or_a_newer_one() {
        let mut b = Browsers::load(None);
        b.new_code().unwrap();
        let h = hello(&b, "Firefox", KEY);
        assert_eq!(b.take_at(&h, now() + CODE_LIFE + 1), Err(Refused::Expired));
        assert!(b.code_at(now() + CODE_LIFE + 1).is_none());
        b.new_code().unwrap();
        assert_eq!(b.take(&h), Err(Refused::Unknown));
        b.drop_code();
        assert!(b.shown_code().is_none() && b.list().is_empty());
    }

    #[test]
    fn a_hand_over_is_taken_once_even_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("addon").join("browsers.json");
        let mut b = connected(Some(path.clone()));
        let one = items(now());
        let Ok(Said::Items(name, list)) = b.take(&one) else {
            panic!("not taken")
        };
        assert_eq!((name.as_str(), list.len()), ("Firefox", 1));
        assert_eq!(b.take(&one), Err(Refused::Again));
        let mut b = Browsers::load(Some(path));
        assert_eq!(b.list().len(), 1, "still connected");
        assert_eq!(b.take(&one), Err(Refused::Again), "after a restart too");
        assert!(b.take(&items(now())).is_ok());
    }

    #[test]
    fn an_old_one_and_one_from_ahead_are_refused() {
        let mut b = connected(None);
        assert_eq!(b.take(&items(now() - FRESH - 5)), Err(Refused::Old));
        assert_eq!(b.take(&items(now() + AHEAD + 5)), Err(Refused::Old));
        assert!(b.take(&items(now() - FRESH + 5)).is_ok());
        // One taken stays refused for as long as its time would let it in.
        let ahead = items(now() + AHEAD - 5);
        assert!(b.take(&ahead).is_ok());
        for later in [FRESH, FRESH + AHEAD - 10] {
            let _ = b.take_at(&items(now() + later), now() + later);
            assert_eq!(b.take_at(&ahead, now() + later), Err(Refused::Again));
        }
    }

    #[test]
    fn one_from_long_ago_is_told_from_one_taken_long_ago() {
        let mut b = connected(None);
        let start = now();
        let one = items(start);
        assert!(b.take(&one).is_ok());
        let late = items(start);
        assert_eq!(b.take_at(&late, start + FRESH + 5), Err(Refused::Old));
        // Android gives both again, days later.
        for text in [&one, &late] {
            assert_eq!(b.take_at(text, start + 5 * 24 * 3600), Err(Refused::Again));
        }
        // Many since: the oldest are forgotten, and nothing is taken for that.
        let later = start + 6 * 24 * 3600;
        for i in 0..MAX_REMEMBERED {
            b.remember(format!("n{i}"), later, later);
        }
        assert_eq!(b.kept.taken.len(), MAX_REMEMBERED);
        assert_eq!(b.take_at(&one, later), Err(Refused::Old));
    }

    #[test]
    fn nobody_else_can_hand_over() {
        let mut b = connected(None);
        let good = items(now());
        let mut bent = URL_SAFE_NO_PAD.decode(&good).unwrap();
        let last = bent.len() - 1;
        bent[last] ^= 1;
        for bad in [
            String::new(),
            "A".into(),
            "not base64 !".into(),
            URL_SAFE_NO_PAD.encode([VERSION; 5]),
            URL_SAFE_NO_PAD.encode([2; 80]),
            URL_SAFE_NO_PAD.encode(&bent),
            seal(&[8; 32], r#"{"at":0,"items":[{}]}"#),
            "A".repeat(MAX_SEALED + 4),
        ] {
            assert_eq!(b.take(&bad), Err(Refused::Unknown));
        }
        for unread in ["[]", "{}", r#"{"at":"x"}"#] {
            assert_eq!(b.take(&seal(&KEY, unread)), Err(Refused::Unread));
        }
        let none = format!(r#"{{"at":{}}}"#, now() * 1000);
        assert_eq!(b.take(&seal(&KEY, &none)), Err(Refused::Unread));
        assert!(b.take(&good).is_ok(), "the refused ones used nothing up");
        let id = b.list()[0].id;
        assert!(b.remove(id) && !b.remove(id));
        assert_eq!(b.take(&items(now())), Err(Refused::Unknown));
    }

    #[test]
    fn only_so_many_browsers() {
        let mut b = Browsers::load(None);
        for i in 0..MAX_BROWSERS {
            b.new_code().unwrap();
            let h = hello(&b, &format!("Browser {i}"), [i as u8 + 1; 32]);
            assert!(b.take(&h).is_ok());
        }
        assert!(b.new_code().is_none());
        let id = b.list()[0].id;
        b.remove(id);
        assert!(b.new_code().is_some());
    }

    #[test]
    fn a_file_that_does_not_read_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browsers.json");
        for bad in ["", "{", r#"{"browsers":[{"key":"zz"}]}"#] {
            std::fs::write(&path, bad).unwrap();
            assert!(Browsers::load(Some(path.clone())).list().is_empty());
        }
    }
}
