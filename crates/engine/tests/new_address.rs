//! A download that goes on from a new address (Refresh download address, a link the browser hands
//! over, a redirect that leads elsewhere now) never ends as a file made of two copies. When
//! nothing the server says tells the copy there for the download's own, what is on the disk is
//! compared with it first: all of it up to `kept::WHOLE`, places spread over it beyond that.
//! Another copy that differs in a few bytes only had passed for the same file: the check before
//! each part looked at 64 bytes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mdm_engine::planner::SavedSegment;
use mdm_engine::state::{ResumeState, Validators, state_path};
use mdm_engine::{Destination, Download, Error, Options, Outcome, Request};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MIB: u64 = 1 << 20;
/// The bytes each part re-reads before it goes on (`Options::verify_overlap`).
const OVERLAP: u64 = 64;
const PATIENCE: Duration = Duration::from_secs(60);
const DATED: &str = "Wed, 21 Oct 2015 07:20:00 GMT";
const DATED_LATER: &str = "Wed, 21 Oct 2015 07:21:00 GMT";

/// What a path of the server answers with.
#[derive(Clone, Default)]
struct Copy {
    data: Arc<Vec<u8>>,
    etag: Option<&'static str>,
    dated: Option<&'static str>,
    /// It answers a `Range` with the whole file.
    no_ranges: bool,
    /// It answers a part whatever `If-Range` says.
    ignores_if_range: bool,
    /// It redirects there instead.
    leads_to: Option<&'static str>,
    /// Bytes a second, each answer.
    rate: Option<u64>,
    /// It answers 403 from now on, its answers under way cut.
    gone: bool,
}

#[derive(Clone, Debug)]
struct Asked {
    path: String,
    /// `[from, to)` of a `Range`.
    range: Option<(u64, u64)>,
    status: u16,
}

#[derive(Default)]
struct Shared {
    copies: HashMap<&'static str, Copy>,
    log: Vec<Asked>,
    /// Answers it gives at once; more get a 503.
    limit: Option<usize>,
    answering: usize,
}

struct Server {
    port: u16,
    shared: Arc<Mutex<Shared>>,
}

impl Server {
    async fn start(copies: &[(&'static str, Copy)]) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let shared = Arc::new(Mutex::new(Shared {
            copies: copies.iter().cloned().collect(),
            ..Shared::default()
        }));
        let s = shared.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(answer_all(stream, s.clone()));
            }
        });
        Server { port, shared }
    }

    fn url(&self, path: &str) -> reqwest::Url {
        format!("http://127.0.0.1:{}{path}", self.port)
            .parse()
            .unwrap()
    }

    fn change(&self, path: &str, f: impl FnOnce(&mut Copy)) {
        f(self.shared.lock().unwrap().copies.get_mut(path).unwrap());
    }

    /// The parts asked of `path`, as answered.
    fn asked(&self, path: &str) -> Vec<Asked> {
        let log = &self.shared.lock().unwrap().log;
        log.iter().filter(|a| a.path == path).cloned().collect()
    }
}

/// One of the server's answers, counted until it ends.
struct Answering(Arc<Mutex<Shared>>);

impl Drop for Answering {
    fn drop(&mut self) {
        self.0.lock().unwrap().answering -= 1;
    }
}

async fn answer_all(mut stream: TcpStream, shared: Arc<Mutex<Shared>>) {
    let mut read = Vec::new();
    loop {
        let end = loop {
            if let Some(at) = read.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
            let mut buf = [0; 4096];
            match stream.read(&mut buf).await {
                Ok(n) if n > 0 => read.extend_from_slice(&buf[..n]),
                _ => return,
            }
        };
        let head = String::from_utf8_lossy(&read[..end]).into_owned();
        read.drain(..end);
        if answer(&mut stream, &shared, &head).await.is_none() {
            return;
        }
    }
}

/// None: the connection is over.
async fn answer(stream: &mut TcpStream, shared: &Arc<Mutex<Shared>>, head: &str) -> Option<()> {
    let path = head.split(' ').nth(1)?.to_owned();
    let field = |name: &str| {
        head.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim().to_owned())
        })
    };
    let (copy, _answering, busy) = {
        let mut s = shared.lock().unwrap();
        s.answering += 1;
        let busy = s.limit.is_some_and(|n| s.answering > n);
        let copy = s.copies.get(path.as_str()).cloned();
        (copy, Answering(shared.clone()), busy)
    };
    let size = copy.as_ref().map_or(0, |c| c.data.len() as u64);
    let range = field("range").and_then(|r| {
        let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
        let to = b.parse::<u64>().map_or(size, |b| (b + 1).min(size));
        Some((a.parse::<u64>().ok()?, to))
    });
    let holds = |c: &Copy| {
        c.ignores_if_range
            || field("if-range").is_none_or(|v| Some(&*v) == c.etag || Some(&*v) == c.dated)
    };
    let (status, part) = match &copy {
        _ if busy => (503, (0, 0)),
        None => (404, (0, 0)),
        Some(c) if c.gone => (403, (0, 0)),
        Some(c) if c.leads_to.is_some() => (302, (0, 0)),
        Some(c) => match range {
            Some(r) if !c.no_ranges && holds(c) => (206, r),
            _ => (200, (0, size)),
        },
    };
    shared.lock().unwrap().log.push(Asked {
        path: path.clone(),
        range,
        status,
    });
    let mut out = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nDate: Wed, 21 Oct 2026 07:20:00 GMT\r\n",
        part.1 - part.0
    );
    let copy = copy.unwrap_or_default();
    if let Some(to) = copy.leads_to.filter(|_| status == 302) {
        out += &format!("Location: {to}\r\n");
    }
    if matches!(status, 200 | 206) {
        out += "Content-Type: application/octet-stream\r\n";
        if !copy.no_ranges {
            out += "Accept-Ranges: bytes\r\n";
        }
        if let Some(e) = copy.etag {
            out += &format!("ETag: {e}\r\n");
        }
        if let Some(d) = copy.dated {
            out += &format!("Last-Modified: {d}\r\n");
        }
    }
    if status == 206 {
        out += &format!("Content-Range: bytes {}-{}/{size}\r\n", part.0, part.1 - 1);
    }
    stream.write_all((out + "\r\n").as_bytes()).await.ok()?;
    let step = copy.rate.map_or(256 << 10, |r| r / 50) as usize;
    for piece in copy.data[part.0 as usize..part.1 as usize].chunks(step) {
        if copy.rate.is_some() {
            // sleep-ok: the server's pace
            tokio::time::sleep(Duration::from_millis(20)).await;
            let s = shared.lock().unwrap();
            if s.copies.get(path.as_str()).is_some_and(|c| c.gone) {
                return None;
            }
        }
        stream.write_all(piece).await.ok()?;
    }
    Some(())
}

/// The first copy: `size` bytes of the lab's generator.
fn first(size: u64) -> Arc<Vec<u8>> {
    let mut data = vec![0; size as usize];
    mdm_labserver::content::fill(7, 0, &mut data);
    Arc::new(data)
}

/// The second copy: the first with one byte of every MiB changed, half a MiB into it.
fn few_bytes_differ(of: &[u8]) -> Arc<Vec<u8>> {
    let mut data = of.to_vec();
    for at in (MIB as usize / 2..data.len()).step_by(MIB as usize) {
        data[at] ^= 0xff;
    }
    Arc::new(data)
}

fn plain(data: &Arc<Vec<u8>>) -> Copy {
    Copy {
        data: data.clone(),
        ..Copy::default()
    }
}

/// A download of `/old` stopped with `each` bytes of each of its 8 parts on the disk, under
/// `marks`, whose address was then changed to `/new`, as the app does it (`rewrite_state`).
struct Stopped {
    _dir: tempfile::TempDir,
    state: PathBuf,
    dest: PathBuf,
    saved: ResumeState,
}

fn stopped(s: &Server, data: &[u8], each: u64, marks: Validators) -> Stopped {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("big.bin");
    let size = data.len() as u64;
    let old = s.url("/old");
    let mut saved = ResumeState::new(old.clone(), old, dest.clone(), size, marks);
    let part = size / 8;
    saved.segments = (0..8)
        .map(|i| SavedSegment {
            start: i * part,
            cursor: i * part + each,
            end: (i + 1) * part,
        })
        .collect();
    let mut on_disk = vec![0; data.len()];
    for g in &saved.segments {
        let r = g.start as usize..g.cursor as usize;
        on_disk[r.clone()].copy_from_slice(&data[r]);
    }
    std::fs::write(mdm_engine::naming::part_path(&dest), on_disk).unwrap();
    let state = state_path(&dest);
    saved.write(&state).unwrap();
    let mut s2 = ResumeState::load(&state).unwrap();
    s2.url = s.url("/new");
    s2.final_url = s.url("/new");
    s2.write(&state).unwrap();
    Stopped {
        _dir: dir,
        state,
        dest,
        saved,
    }
}

impl Stopped {
    async fn resume(&self) -> (Result<Outcome, Error>, Vec<String>) {
        let opts = Options {
            max_connections: 8,
            retry_delay: Duration::from_millis(20),
            max_retries: 3,
            ..Options::default()
        };
        ended(Download::resume(self.state.clone(), Default::default(), opts).unwrap()).await
    }

    fn part(&self) -> Vec<u8> {
        std::fs::read(mdm_engine::naming::part_path(&self.dest)).unwrap()
    }

    /// Bytes asked of what the disk had, by the parts in `asked`.
    fn again(&self, asked: &[Asked]) -> u64 {
        asked.iter().map(|a| self.kept_in(a)).sum()
    }

    fn kept_in(&self, a: &Asked) -> u64 {
        let (from, to) = a.range.unwrap_or((0, self.saved.size));
        self.saved
            .segments
            .iter()
            .map(|g| to.min(g.cursor).saturating_sub(from.max(g.start)))
            .sum()
    }
}

async fn ended(dl: Download) -> (Result<Outcome, Error>, Vec<String>) {
    use mdm_engine::download::State;
    let events = tokio::time::timeout(PATIENCE, async {
        loop {
            let snap = dl.snapshot();
            if matches!(snap.state, State::Done | State::Failed | State::Cancelled) {
                break snap.events.iter().map(|e| e.text.clone()).collect();
            }
            // sleep-ok: a poll interval
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the download ends");
    (dl.wait().await, events)
}

/// How many MiB of `got` are the first copy's and how many the second's, by the byte they differ
/// in: what a mixed file is told by.
fn made_of(got: &[u8], a: &[u8], b: &[u8]) -> (usize, usize) {
    let at = (0..got.len()).filter(|i| a[*i] != b[*i]);
    at.fold((0, 0), |(x, y), i| {
        (
            x + usize::from(got[i] == a[i]),
            y + usize::from(got[i] == b[i]),
        )
    })
}

/// The copy is refused, nothing of it written.
#[track_caller]
fn refused(d: &Stopped, before: &[u8], r: Result<Outcome, Error>, log: &[String], b: &[u8]) {
    match r {
        Err(Error::FileChanged) => {}
        Err(e) => panic!("another error: {e}; {log:#?}"),
        Ok(o) => {
            let got = std::fs::read(&o.path).unwrap();
            let mut a = b.to_vec();
            for g in &d.saved.segments {
                let r = g.start as usize..g.cursor as usize;
                a[r.clone()].copy_from_slice(&before[r]);
            }
            panic!(
                "finished, its saved bytes that differ (old, new): {:?}; {log:#?}",
                made_of(&got, &a, b)
            );
        }
    }
    assert!(d.part() == before, "the part file is as it was");
    assert!(d.state.exists(), "kept, as any stopped download's");
}

/// The reproduction: 24 MiB, one byte of each MiB differs, 5.3 MB saved in 8 parts; no ETag, date
/// or digest from either. The bytes that differ are before and after each saved place, none in
/// the 64 bytes before it.
#[tokio::test]
async fn another_copy_that_differs_in_a_few_bytes_is_refused() {
    let a = first(24 * MIB);
    let b = few_bytes_differ(&a);
    let s = Server::start(&[("/old", plain(&a)), ("/new", plain(&b))]).await;
    let d = stopped(&s, &a, 700_000, Validators::default());
    for g in &d.saved.segments {
        let (from, at, to) = (g.start as usize, g.cursor as usize, g.end as usize);
        let same = at - OVERLAP as usize..at;
        assert!(a[from..at] != b[from..at] && a[at..to] != b[at..to]);
        assert!(a[same.clone()] == b[same]);
    }
    let before = d.part();
    let (r, log) = d.resume().await;
    refused(&d, &before, r, &log, &b);
}

/// The same with a state an earlier version wrote, which doesn't say where its bytes came from.
#[tokio::test]
async fn a_state_that_does_not_say_its_address_is_compared_too() {
    let a = first(24 * MIB);
    let b = few_bytes_differ(&a);
    let s = Server::start(&[("/old", plain(&a)), ("/new", plain(&b))]).await;
    let d = stopped(&s, &a, 700_000, Validators::default());
    let text = std::fs::read(&d.state).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&text).unwrap();
    json.as_object_mut().unwrap().remove("bytes_from");
    std::fs::write(&d.state, serde_json::to_vec(&json).unwrap()).unwrap();
    let before = d.part();
    let (r, log) = d.resume().await;
    refused(&d, &before, r, &log, &b);
}

/// The same file at the new address goes on: what it had (5.3 MB) is asked again once, for the
/// comparison, and no more than each part's few bytes after it.
#[tokio::test]
async fn the_same_file_at_a_new_address_goes_on() {
    let a = first(24 * MIB);
    let s = Server::start(&[("/old", plain(&a)), ("/new", plain(&a))]).await;
    let d = stopped(&s, &a, 700_000, Validators::default());
    let kept = d.saved.downloaded();
    let (r, log) = d.resume().await;
    let out = r.unwrap_or_else(|e| panic!("{e}: {log:#?}"));
    assert!(std::fs::read(&out.path).unwrap() == *a, "the file is whole");
    let asked = s.asked("/new");
    let compared: Vec<_> = asked.iter().filter(|x| d.kept_in(x) > OVERLAP).collect();
    let bytes: u64 = compared.iter().map(|x| d.kept_in(x)).sum();
    eprintln!(
        "compared {bytes} of {kept} saved bytes in {} requests",
        compared.len()
    );
    assert_eq!(bytes, kept, "each saved byte once: {compared:?}");
    assert_eq!(compared.len(), 8, "a request for each part: {compared:?}");
    assert!(s.asked("/old").is_empty(), "the old address isn't asked");
}

/// With much on the disk only places of it are compared: 4 MiB of 56 MiB, in 32 places.
#[tokio::test]
async fn a_big_download_is_compared_at_places_only() {
    let a = first(64 * MIB);
    let s = Server::start(&[("/old", plain(&a)), ("/new", plain(&a))]).await;
    let d = stopped(&s, &a, 7 * MIB, Validators::default());
    let (r, log) = d.resume().await;
    let out = r.unwrap_or_else(|e| panic!("{e}: {log:#?}"));
    assert!(std::fs::read(&out.path).unwrap() == *a, "the file is whole");
    let asked = s.asked("/new");
    let compared: Vec<_> = asked.iter().filter(|x| d.kept_in(x) > OVERLAP).collect();
    let bytes: u64 = compared.iter().map(|x| d.kept_in(x)).sum();
    eprintln!(
        "compared {bytes} of {} saved bytes in {} requests",
        d.saved.downloaded(),
        compared.len()
    );
    assert_eq!(bytes, 4 * MIB, "{compared:?}");
    // A place over the end of one part and the start of the next takes two requests.
    assert!((32..40).contains(&compared.len()), "{compared:?}");
}

/// Marks that say it is the same file: nothing is compared but each part's few bytes.
#[tokio::test]
async fn the_same_marks_at_a_new_address_cost_nothing() {
    let a = first(24 * MIB);
    let marked = |etag, dated| Copy {
        etag,
        dated,
        ..plain(&a)
    };
    for (etag, dated) in [(Some("\"v1\""), None), (None, Some(DATED))] {
        let s = Server::start(&[("/new", marked(etag, dated))]).await;
        let marks = Validators::from_response(
            etag,
            dated,
            Some("Wed, 21 Oct 2026 07:20:00 GMT"),
            Some("127.0.0.1"),
        );
        let d = stopped(&s, &a, 700_000, marks);
        let (r, log) = d.resume().await;
        let out = r.unwrap_or_else(|e| panic!("{e}: {log:#?}"));
        assert!(std::fs::read(&out.path).unwrap() == *a, "the file is whole");
        let asked = s.asked("/new");
        assert!(
            asked.iter().all(|x| d.kept_in(x) <= OVERLAP),
            "compared under {etag:?} {dated:?}: {asked:?}"
        );
    }
}

/// Other marks, or none any more: refused, whether the server heeds `If-Range` or not.
#[tokio::test]
async fn other_marks_never_mix_two_copies() {
    let a = first(24 * MIB);
    let b = few_bytes_differ(&a);
    let ours = || {
        Validators::from_response(
            Some("\"v1\""),
            Some(DATED),
            Some("Wed, 21 Oct 2026 07:20:00 GMT"),
            Some("127.0.0.1"),
        )
    };
    for (etag, dated) in [
        (Some("\"v2\""), Some(DATED_LATER)),
        (Some("W/\"v1\""), None),
        (None, None),
    ] {
        for ignores_if_range in [false, true] {
            let new = Copy {
                etag,
                dated,
                ignores_if_range,
                ..plain(&b)
            };
            let s = Server::start(&[("/new", new)]).await;
            let d = stopped(&s, &a, 700_000, ours());
            let before = d.part();
            let (r, mut log) = d.resume().await;
            log.push(format!(
                "{etag:?} {dated:?} ignores If-Range: {ignores_if_range}"
            ));
            refused(&d, &before, r, &log, &b);
        }
    }
}

/// Another file of the same size is refused at the first piece compared.
#[tokio::test]
async fn a_file_that_differs_everywhere_is_refused_at_once() {
    let a = first(24 * MIB);
    let b: Arc<Vec<u8>> = Arc::new(a.iter().map(|x| !x).collect());
    let s = Server::start(&[("/new", plain(&b))]).await;
    let d = stopped(&s, &a, 700_000, Validators::default());
    let before = d.part();
    let (r, log) = d.resume().await;
    refused(&d, &before, r, &log, &b);
    let again = d.again(&s.asked("/new"));
    assert!(again <= MIB, "{again} bytes asked again");
}

/// A new address without ranges can't go on: it fails, and nothing of it is written.
#[tokio::test]
async fn a_new_address_without_ranges_is_never_mixed_in() {
    let a = first(24 * MIB);
    let b = few_bytes_differ(&a);
    let new = Copy {
        no_ranges: true,
        ..plain(&b)
    };
    let s = Server::start(&[("/new", new)]).await;
    let d = stopped(&s, &a, 700_000, Validators::default());
    let before = d.part();
    let (r, log) = d.resume().await;
    assert!(r.is_err(), "{log:#?}");
    assert!(d.part() == before, "the part file is as it was");
}

/// A server that allows one connection isn't a reason to refuse: the comparison takes one, and
/// waits its turn when refused.
#[tokio::test]
async fn a_server_that_allows_one_connection_still_goes_on() {
    let a = first(24 * MIB);
    let s = Server::start(&[("/new", plain(&a))]).await;
    s.shared.lock().unwrap().limit = Some(1);
    let d = stopped(&s, &a, 700_000, Validators::default());
    let (r, log) = d.resume().await;
    let out = r.unwrap_or_else(|e| panic!("{e}: {log:#?}"));
    assert!(std::fs::read(&out.path).unwrap() == *a, "the file is whole");
    let kept = d.saved.downloaded();
    let served: Vec<_> = s
        .asked("/new")
        .into_iter()
        .filter(|x| x.status == 206 && d.kept_in(x) > OVERLAP)
        .collect();
    assert_eq!(d.again(&served), kept, "compared once: {served:?}");
}

/// Resumed at the address its bytes came from, a download without marks asks nothing more than
/// before.
#[tokio::test]
async fn the_same_address_is_not_compared() {
    let a = first(24 * MIB);
    let s = Server::start(&[("/old", plain(&a))]).await;
    let d = stopped(&s, &a, 700_000, Validators::default());
    d.saved.write(&d.state).unwrap();
    let (r, log) = d.resume().await;
    r.unwrap_or_else(|e| panic!("{e}: {log:#?}"));
    let asked = s.asked("/old");
    assert!(asked.iter().all(|x| d.kept_in(x) <= OVERLAP), "{asked:?}");
}

/// The address a redirect led to stops working while the download runs, and the redirect leads to
/// another address now, by itself: the copy there is compared as well.
#[tokio::test]
async fn a_redirect_that_leads_elsewhere_midway_is_compared() {
    let a = first(24 * MIB);
    let b = few_bytes_differ(&a);
    for same in [true, false] {
        let old = Copy {
            rate: Some(MIB),
            ..plain(&a)
        };
        let go = Copy {
            leads_to: Some("/old"),
            ..Copy::default()
        };
        let new = plain(if same { &a } else { &b });
        let s = Server::start(&[("/go", go), ("/old", old), ("/new", new)]).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("big.bin");
        let dl = Download::start(
            Request {
                url: s.url("/go"),
                headers: Default::default(),
                dest: Destination::File(dest.clone()),
            },
            Options {
                max_connections: 8,
                retry_delay: Duration::from_millis(20),
                ..Options::default()
            },
        );
        // Some of the bytes that differ are on the disk, more are to come.
        let far = |p: &Path| {
            std::fs::read(p).is_ok_and(|got| {
                let at = (0..24).map(|i| i * MIB as usize + MIB as usize / 2);
                at.filter(|i| got.get(*i..i + 64) == Some(&a[*i..i + 64]))
                    .count()
                    >= 4
            })
        };
        let part = mdm_engine::naming::part_path(&dest);
        tokio::time::timeout(PATIENCE, async {
            while !far(&part) {
                // sleep-ok: a poll interval
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the download gets under way");
        s.change("/go", |c| c.leads_to = Some("/new"));
        s.change("/old", |c| c.gone = true);
        let (r, log) = ended(dl).await;
        match (same, r) {
            (true, r) => {
                let out = r.unwrap_or_else(|e| panic!("{e}: {log:#?}"));
                assert!(std::fs::read(&out.path).unwrap() == *a, "the file is whole");
            }
            (false, Err(Error::FileChanged)) => assert!(!dest.exists()),
            (false, Err(e)) => panic!("{e}: {log:#?}"),
            (false, Ok(o)) => {
                let got = std::fs::read(&o.path).unwrap();
                panic!("mixed (old, new): {:?}; {log:#?}", made_of(&got, &a, &b));
            }
        }
    }
}
