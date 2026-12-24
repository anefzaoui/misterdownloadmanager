//! The addresses the torrent session doesn't talk to: those of the blocklist (Torrent settings),
//! and those that kept sending bad pieces in this session (#2738). Peers, both ways, and
//! trackers are held to it (`Torrents::start`), and both may change while the session runs.
//! The peers banned by hand (`Torrents::set_banned`) are apart.
//!
//! An address is banned by itself only on proof: the engine says a piece was bad when it failed
//! its check and the same piece then came right from another address (`librqbit::PieceVerdict`),
//! never on the failure alone, which a fault of this computer's disk or memory gives too. Even
//! so one bad piece bans nobody: it takes [`BAD_PIECES`], and more than one in [`GOOD_PER_BAD`]
//! of what the address sent since the first.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::SystemTime;

use librqbit::PieceVerdict;

/// The bad pieces it takes to ban an address.
const BAD_PIECES: u32 = 3;

/// An address with this many good pieces for each bad one is kept: a large download from one
/// good peer whose line or memory flips a bit now and then.
const GOOD_PER_BAD: u32 = 20;

/// The most addresses whose bad pieces are counted, and the most banned by themselves: past
/// it, the one with the fewest bad pieces, or the oldest ban, makes room.
const MOST: usize = 1024;

/// The first and last address of a range, both in it, as numbers.
type Range = (u128, u128);

/// Address ranges, in order and apart, so an address is looked up by halving.
#[derive(Default)]
struct Ranges {
    v4: Vec<Range>,
    v6: Vec<Range>,
}

impl Ranges {
    /// The ranges of a list `blocklist::convert` wrote.
    fn read(text: &str) -> Ranges {
        let mut out = Ranges::default();
        for (start, end) in text
            .lines()
            .filter_map(|l| crate::blocklist::range(l.trim()))
            .flatten()
        {
            match (start, end) {
                (IpAddr::V4(a), IpAddr::V4(b)) => {
                    out.v4.push((a.to_bits().into(), b.to_bits().into()));
                }
                (IpAddr::V6(a), IpAddr::V6(b)) => out.v6.push((a.to_bits(), b.to_bits())),
                _ => {}
            }
        }
        for list in [&mut out.v4, &mut out.v6] {
            list.sort_unstable();
            list.dedup_by(|next, kept| {
                let meet = next.0 <= kept.1;
                if meet {
                    kept.1 = kept.1.max(next.1);
                }
                meet
            });
            list.shrink_to_fit();
        }
        out
    }

    /// Whether `ip` (canonical) is in one of them.
    fn contains(&self, ip: IpAddr) -> bool {
        let (list, n) = match ip {
            IpAddr::V4(a) => (&self.v4, a.to_bits().into()),
            IpAddr::V6(a) => (&self.v6, a.to_bits()),
        };
        let after = list.partition_point(|r| r.0 <= n);
        after > 0 && n <= list[after - 1].1
    }
}

/// What an address sent since its first bad piece.
#[derive(Default)]
struct Sent {
    bad: u32,
    good: u32,
}

/// An address banned by itself, and the torrent its last bad piece was of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoBan {
    pub ip: IpAddr,
    /// The torrent's info hash (40 hex digits).
    pub hash: String,
}

/// The addresses that sent bad pieces.
#[derive(Default)]
struct Bad {
    sent: HashMap<IpAddr, Sent>,
    /// Oldest first.
    banned: Vec<IpAddr>,
    /// The bans nobody was told of yet ([`Refused::take_news`]).
    news: Vec<AutoBan>,
}

/// Which list was read: its file, when that was written and how long it was.
type Stamp = Option<(PathBuf, SystemTime, u64)>;

/// See the module.
#[derive(Default)]
pub(crate) struct Refused {
    ranges: RwLock<Ranges>,
    read: Mutex<Stamp>,
    /// A list is being read ([`Refused::follow`]).
    reading: AtomicBool,
    bad: RwLock<Bad>,
    /// The names of trackers and web seeds that led only to the list's addresses when they were
    /// last looked up.
    names: Mutex<HashSet<String>>,
}

impl Refused {
    /// Whether `ip` is in the list (not one banned by itself).
    pub(crate) fn listed(&self, ip: IpAddr) -> bool {
        self.ranges.read().unwrap().contains(ip.to_canonical())
    }

    /// `name` was looked up: whether it leads only to the list's addresses, so isn't asked.
    pub(crate) fn looked_up(&self, name: &str, not_asked: bool) {
        let mut names = self.names.lock().unwrap();
        if !not_asked {
            names.remove(name);
        } else if names.len() < MOST {
            names.insert(name.to_owned());
        }
    }

    /// Whether the list keeps the tracker or web seed at `url` from being asked, as far as is
    /// known: its address, or what its name led to when a web tracker or seed was last asked.
    pub(crate) fn keeps_from(&self, url: &url::Url) -> bool {
        match url.host() {
            Some(url::Host::Ipv4(ip)) => self.listed(ip.into()),
            Some(url::Host::Ipv6(ip)) => self.listed(ip.into()),
            // A `udp://` address's host may be an address as written.
            Some(url::Host::Domain(name)) => match name.parse() {
                Ok(ip) => self.listed(ip),
                Err(_) => {
                    let name = name.to_ascii_lowercase();
                    self.names.lock().unwrap().contains(&name)
                }
            },
            None => false,
        }
    }

    /// Whether the session doesn't talk to `ip`. Asked for each connection: never waits long.
    pub(crate) fn refuses(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.ranges.read().unwrap().contains(ip) || self.bad.read().unwrap().banned.contains(&ip)
    }

    /// What `list` is now, None without one there.
    fn stamp(list: Option<&Path>) -> Stamp {
        let list = list?;
        let meta = std::fs::metadata(list).ok().filter(|m| m.is_file())?;
        Some((list.to_owned(), meta.modified().ok()?, meta.len()))
    }

    /// Reads `list` (`blocklist::convert`'s lines) when it isn't the one read last: another
    /// file, or the same one fetched again; None, or none there, empties the ranges. One that
    /// can't be read leaves those of before. Whether they changed. Reads a file: not on a
    /// thread that must go on.
    pub(crate) fn follow(&self, list: Option<&Path>) -> bool {
        let now = Self::stamp(list);
        if *self.read.lock().unwrap() == now {
            return false;
        }
        let ranges = match &now {
            None => Ranges::default(),
            Some((path, ..)) => match std::fs::read_to_string(path) {
                Ok(text) => Ranges::read(&text),
                Err(e) => {
                    tracing::debug!("blocklist: can't be read, the one before stays: {e}");
                    return false;
                }
            },
        };
        *self.ranges.write().unwrap() = ranges;
        *self.read.lock().unwrap() = now;
        // Said of the list before.
        self.names.lock().unwrap().clear();
        true
    }

    /// Whether [`Refused::follow`] has something to read for `list`, and nobody is at it: the
    /// caller then reads it and says so with [`Refused::followed`].
    pub(crate) fn begin_follow(&self, list: Option<&Path>) -> bool {
        *self.read.lock().unwrap() != Self::stamp(list)
            && !self.reading.swap(true, Ordering::SeqCst)
    }

    /// The read [`Refused::begin_follow`] gave out is over.
    pub(crate) fn followed(&self) {
        self.reading.store(false, Ordering::SeqCst);
    }

    /// What the engine says of a piece `ip` sent of the torrent `hash`. True: `ip` is banned
    /// from now on, by this one.
    pub(crate) fn on_verdict(&self, hash: &str, ip: IpAddr, verdict: PieceVerdict) -> bool {
        let ip = ip.to_canonical();
        // Nearly every piece: a good one from an address nothing is held against.
        if verdict == PieceVerdict::Good && !self.bad.read().unwrap().sent.contains_key(&ip) {
            return false;
        }
        let mut bad = self.bad.write().unwrap();
        if verdict == PieceVerdict::Good {
            if let Some(sent) = bad.sent.get_mut(&ip) {
                sent.good = sent.good.saturating_add(1);
            }
            return false;
        }
        if bad.banned.contains(&ip) {
            return false;
        }
        if !bad.sent.contains_key(&ip) && bad.sent.len() >= MOST {
            let least = bad
                .sent
                .iter()
                .min_by_key(|(_, s)| s.bad)
                .map(|(ip, _)| *ip);
            if let Some(least) = least {
                bad.sent.remove(&least);
            }
        }
        let sent = bad.sent.entry(ip).or_default();
        sent.bad = sent.bad.saturating_add(1);
        if sent.bad < BAD_PIECES || sent.good >= sent.bad.saturating_mul(GOOD_PER_BAD) {
            return false;
        }
        bad.sent.remove(&ip);
        if bad.banned.len() >= MOST {
            bad.banned.remove(0);
        }
        bad.banned.push(ip);
        if bad.news.len() < MOST {
            bad.news.push(AutoBan {
                ip,
                hash: hash.to_owned(),
            });
        }
        true
    }

    /// The addresses banned by themselves, oldest first.
    pub(crate) fn auto_banned(&self) -> Vec<IpAddr> {
        self.bad.read().unwrap().banned.clone()
    }

    /// The bans made by themselves since last asked.
    pub(crate) fn take_news(&self) -> Vec<AutoBan> {
        if self.bad.read().unwrap().news.is_empty() {
            return Vec::new();
        }
        std::mem::take(&mut self.bad.write().unwrap().news)
    }

    /// Lifts every ban made by itself; their counts start again. Whether there was one.
    pub(crate) fn lift_auto_banned(&self) -> bool {
        !std::mem::take(&mut self.bad.write().unwrap().banned).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    /// Ranges out of order, touching, one inside another, both families; an address at each end
    /// is in, the one beside it isn't.
    #[test]
    fn an_address_is_found_in_the_ranges() {
        let r = Ranges::read(
            "mdm:9.0.0.0-9.0.0.255\nmdm:1.2.3.0-1.2.3.255\nmdm:1.2.3.10-1.2.3.20\n\
             mdm:1.2.3.200-1.2.4.5\nnot a range\nmdm:2001:db8::-2001:db8::ffff\n\
             mdm:255.255.255.255-255.255.255.255\nmdm:0.0.0.0-0.0.0.0\n",
        );
        assert_eq!((r.v4.len(), r.v6.len()), (4, 1));
        for inside in [
            "1.2.3.0",
            "1.2.3.15",
            "1.2.3.199",
            "1.2.4.5",
            "9.0.0.255",
            "2001:db8::",
            "2001:db8::ffff",
            "0.0.0.0",
            "255.255.255.255",
        ] {
            assert!(r.contains(ip(inside)), "{inside}");
        }
        for outside in [
            "1.2.2.255",
            "1.2.4.6",
            "8.255.255.255",
            "9.0.1.0",
            "0.0.0.1",
            "2001:db8::1:0",
            "2001:db7:ffff::",
        ] {
            assert!(!r.contains(ip(outside)), "{outside}");
        }
        assert!(!Ranges::default().contains(ip("1.2.3.4")));
    }

    /// The list is followed: read, read again once it was fetched again, kept when it can't be
    /// read, gone when there is none. An IPv4 address in IPv6's clothes is the same one.
    #[test]
    fn a_new_or_changed_list_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("list.p2p");
        let refused = Refused::default();
        assert!(!refused.follow(None), "none before, none now");
        assert!(!refused.begin_follow(Some(&list)), "not fetched yet");

        std::fs::write(&list, "mdm:1.2.3.0-1.2.3.255\n").unwrap();
        assert!(refused.begin_follow(Some(&list)));
        assert!(!refused.begin_follow(Some(&list)), "one at a time");
        assert!(refused.follow(Some(&list)));
        refused.followed();
        assert!(!refused.begin_follow(Some(&list)), "read already");
        assert!(!refused.follow(Some(&list)));
        assert!(refused.refuses(ip("1.2.3.4")));
        assert!(refused.refuses(ip("::ffff:1.2.3.4")));
        assert!(!refused.refuses(ip("5.6.7.8")));

        std::fs::write(&list, "mdm:5.6.7.0-5.6.7.255\nmdm:8.0.0.0-8.0.0.1\n").unwrap();
        assert!(refused.follow(Some(&list)));
        assert!(!refused.refuses(ip("1.2.3.4")));
        assert!(refused.refuses(ip("5.6.7.8")));

        // Not text: the one before stays.
        std::fs::write(&list, [0xff, 0xfe, 0x00]).unwrap();
        assert!(!refused.follow(Some(&list)));
        assert!(refused.refuses(ip("5.6.7.8")));

        refused.looked_up("tracker.example", true);
        let url = "https://tracker.example/announce".parse().unwrap();
        assert!(refused.keeps_from(&url));
        assert!(refused.follow(None));
        assert!(!refused.refuses(ip("5.6.7.8")));
        assert!(!refused.keeps_from(&url), "said of the list before");
    }

    /// Bad pieces ban at the third, once, and only that address; the ban is told of once, and
    /// lifted, the address starts from nothing.
    #[test]
    fn an_address_that_keeps_sending_bad_pieces_is_banned() {
        let refused = Refused::default();
        let (a, b) = (ip("203.0.113.5"), ip("203.0.113.6"));
        assert!(!refused.on_verdict(HASH, a, PieceVerdict::Bad));
        assert!(!refused.on_verdict(HASH, a, PieceVerdict::Bad));
        assert!(!refused.on_verdict(HASH, b, PieceVerdict::Bad));
        assert!(!refused.refuses(a), "two bad pieces ban nobody");
        // The same address, as a socket for both families names it.
        assert!(refused.on_verdict(HASH, ip("::ffff:203.0.113.5"), PieceVerdict::Bad));
        assert!(refused.refuses(a) && !refused.refuses(b));
        assert!(!refused.on_verdict(HASH, a, PieceVerdict::Bad), "once");
        assert_eq!(refused.auto_banned(), [a]);
        let told = AutoBan {
            ip: a,
            hash: HASH.into(),
        };
        assert_eq!(refused.take_news(), [told]);
        assert!(refused.take_news().is_empty());

        assert!(refused.lift_auto_banned());
        assert!(!refused.lift_auto_banned());
        assert!(!refused.refuses(a));
        assert!(!refused.on_verdict(HASH, a, PieceVerdict::Bad));
        assert!(!refused.refuses(a));
    }

    /// A good peer that sends a bad piece now and then stays; once more than one in twenty are
    /// bad, it goes. What it sent before its first bad piece doesn't count.
    #[test]
    fn a_mostly_good_address_is_kept() {
        let refused = Refused::default();
        let a = ip("2001:db8::5");
        let good = |n: u32| {
            for _ in 0..n {
                assert!(!refused.on_verdict(HASH, a, PieceVerdict::Good));
            }
        };
        good(1000);
        for _ in 0..10 {
            assert!(!refused.on_verdict(HASH, a, PieceVerdict::Bad));
            good(GOOD_PER_BAD * 2);
        }
        // 10 bad, 400 good. At the 21st bad one, 400 is less than 20 for each.
        for _ in 0..10 {
            assert!(!refused.on_verdict(HASH, a, PieceVerdict::Bad));
        }
        assert!(refused.on_verdict(HASH, a, PieceVerdict::Bad));
    }

    /// Thousands of addresses sending bad pieces don't fill the memory.
    #[test]
    fn what_is_remembered_has_an_end() {
        let refused = Refused::default();
        for n in 0..(MOST as u32 + 50) {
            let a = IpAddr::from((0xcb00_0000 + n).to_be_bytes());
            for _ in 0..BAD_PIECES {
                refused.on_verdict(HASH, a, PieceVerdict::Bad);
            }
            let once = IpAddr::from((0x0a00_0000 + n).to_be_bytes());
            refused.on_verdict(HASH, once, PieceVerdict::Bad);
        }
        let bad = refused.bad.read().unwrap();
        assert_eq!(bad.banned.len(), MOST);
        assert!(bad.sent.len() <= MOST && bad.news.len() <= MOST);
        assert!(!bad.banned.contains(&ip("203.0.0.0")), "the oldest went");
    }
}
