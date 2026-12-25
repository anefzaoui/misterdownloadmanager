//! MEGA links (#2740) against the lab's fake MEGA (`mdm_labserver::mega`), whose host names
//! resolve to the lab server: an API that gives a file's encrypted name and an address for a
//! while, and a storage server that gives parts of the encrypted file. The lab encrypts with
//! another library than the engine decrypts with.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mdm_engine::download::State;
use mdm_engine::hub::{self, Site, Source};
use mdm_engine::{Destination, Download, Error, Options, Outcome, Refusal, Request, Snapshot};
use mdm_labserver::mega::{self, kind};
use mdm_labserver::{Config, LabServer, LogEntry, content};
use url::Url;

async fn server() -> (LabServer, u16) {
    let s = LabServer::start(Config::default()).await.unwrap();
    let port = s.addr().port();
    (s, port)
}

/// MEGA's hosts at the lab server.
fn opts() -> Options {
    Options {
        hosts: mega::HOSTS
            .iter()
            .map(|h| (h.to_string(), vec!["127.0.0.1".parse().unwrap()]))
            .collect(),
        retry_delay: Duration::from_millis(50),
        save_interval: Duration::from_millis(100),
        ..Options::default()
    }
}

fn start(link: &str, dir: &Path) -> Download {
    Download::start(
        Request {
            url: link.parse().unwrap(),
            headers: Default::default(),
            dest: Destination::Dir(dir.to_owned()),
        },
        opts(),
    )
}

/// The file is the fake file `id`'s, byte for byte.
fn check(path: &Path, id: &str, size: usize) {
    let data = std::fs::read(path).unwrap();
    let mut want = vec![0; size];
    content::fill(mega::seed(id), 0, &mut want);
    assert_eq!(data.len(), size, "{}", path.display());
    assert!(data == want, "content mismatch: {}", path.display());
}

async fn log(s: &LabServer) -> Vec<LogEntry> {
    tokio::time::timeout(Duration::from_secs(20), s.settled())
        .await
        .expect("the lab server settles");
    s.log()
}

fn on(e: &LogEntry, host: &str) -> bool {
    e.host.as_deref().is_some_and(|h| h.starts_with(host))
}

/// The parts of the file asked of the storage server and given.
fn parts(log: &[LogEntry]) -> Vec<(u64, u64)> {
    log.iter()
        .filter(|e| on(e, mega::STORAGE) && e.status == 200)
        .map(|e| {
            let (from, to) = e.path.rsplit('/').next().unwrap().split_once('-').unwrap();
            (from.parse().unwrap(), to.parse::<u64>().unwrap() + 1)
        })
        .collect()
}

fn state_in(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().ends_with(".mdm.json"))
}

/// Ends `dl`, watching it: how it ended and the last look at it.
async fn ended(dl: Download) -> (Result<Outcome, Error>, Snapshot) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let snap = dl.snapshot();
        if matches!(snap.state, State::Done | State::Failed) {
            return (dl.wait().await, snap);
        }
        assert!(Instant::now() < deadline, "never ended: {:?}", snap.events);
        // sleep-ok: the pause between looks at the download, under a deadline.
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Starts `link` and stops it once `at` bytes are in: its resume state.
async fn stopped_at(link: &str, dir: &Path, at: u64) -> PathBuf {
    let dl = start(link, dir);
    let deadline = Instant::now() + Duration::from_secs(20);
    while dl.snapshot().downloaded < at {
        assert!(Instant::now() < deadline, "the download never came so far");
        // sleep-ok: the pause between looks at the download, under a deadline.
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    dl.cancel();
    assert!(matches!(dl.wait().await, Err(Error::Cancelled)));
    state_in(dir).expect("a resume state")
}

/// Both forms of a file's link give the file, decrypted, under its owner's name, over several
/// connections; the key stays here: not in a request, not in the event log.
#[tokio::test]
async fn a_link_gives_the_file_decrypted_and_checked() {
    let (s, port) = server().await;
    let id = mega::file("4M", kind::PLAIN);
    for link in [mega::link(port, &id), mega::older_link(port, &id)] {
        s.clear_log();
        let dir = tempfile::tempdir().unwrap();
        let (out, snap) = ended(start(&link, dir.path())).await;
        let out = out.unwrap();
        assert_eq!(out.path, dir.path().join(mega::FILE_NAME));
        check(&out.path, &id, 4 << 20);
        assert!(state_in(dir.path()).is_none(), "no state left");
        let log = log(&s).await;
        assert!(
            !log.iter().any(|e| on(e, mega::SITE)),
            "the site isn't asked"
        );
        assert_eq!(log.iter().filter(|e| on(e, mega::API)).count(), 1);
        assert!(parts(&log).len() >= 2, "several connections");
        let said: Vec<&str> = snap.events.iter().map(|e| e.text.as_str()).collect();
        assert!(
            said.iter().any(|t| t.contains("the file is whole")),
            "{said:?}"
        );
        let key = mega::key(&id);
        assert!(!said.iter().any(|t| t.contains(&key)), "{said:?}");
        let asked = serde_json::to_string(&log).unwrap();
        assert!(!asked.contains(&key), "the key reached a server");
    }
}

/// Files of no bytes, one byte, and around a block's and a chunk's end.
#[tokio::test]
async fn files_of_any_size_come_whole() {
    let (_s, port) = server().await;
    for size in ["0", "1", "15", "16", "17", "131072", "131073", "1000001"] {
        let id = mega::file(size, kind::PLAIN);
        let dir = tempfile::tempdir().unwrap();
        let out = start(&mega::link(port, &id), dir.path()).wait().await;
        let out = out.unwrap_or_else(|e| panic!("{size}: {e}"));
        check(&out.path, &id, size.parse().unwrap());
    }
}

/// A look-up names the file and its size, without downloading any of it.
#[tokio::test]
async fn a_look_up_names_the_file() {
    let (s, port) = server().await;
    let link: Url = mega::link(port, &mega::file("2M", kind::PLAIN))
        .parse()
        .unwrap();
    let info = mdm_engine::probe(link, Default::default(), &opts())
        .await
        .unwrap();
    assert_eq!(info.file_name, mega::FILE_NAME);
    assert_eq!(info.size, Some(2 << 20));
    assert!(!info.web_page);
    assert!(log(&s).await.iter().all(|e| on(e, mega::API)));
}

/// Stopped and resumed: the API gives a new address, what is on disk isn't asked again but for
/// each part's check, and the whole file has its key's check value.
#[tokio::test]
async fn a_download_goes_on_where_it_stopped() {
    let (s, port) = server().await;
    let id = mega::file("6M", kind::SLOW);
    let dir = tempfile::tempdir().unwrap();
    let state = stopped_at(&mega::link(port, &id), dir.path(), 700_001).await;
    let saved = mdm_engine::state::ResumeState::load(&state).unwrap();
    assert!(saved.downloaded() > 0 && saved.downloaded() < 6 << 20);
    log(&s).await;
    s.clear_log();
    let out = Download::resume(state.clone(), Default::default(), opts())
        .unwrap()
        .wait()
        .await
        .unwrap();
    check(&out.path, &id, 6 << 20);
    assert!(!state.exists());
    let log = log(&s).await;
    assert!(log.iter().any(|e| on(e, mega::API)), "a new address asked");
    for (from, to) in parts(&log) {
        let missing: u64 = saved
            .segments
            .iter()
            .map(|g| to.min(g.end).saturating_sub(from.max(g.cursor)))
            .sum();
        let again = to - from - missing;
        assert!(again <= opts().verify_overlap, "{again} bytes asked again");
    }
}

/// The address expires while the file comes: the API gives another, and it goes on.
#[tokio::test]
async fn an_address_that_expires_is_given_again() {
    let (s, port) = server().await;
    let id = mega::file("8M", kind::SHORT_LIVED);
    let dir = tempfile::tempdir().unwrap();
    let out = start(&mega::link(port, &id), dir.path())
        .wait()
        .await
        .unwrap();
    check(&out.path, &id, 8 << 20);
    let log = log(&s).await;
    assert!(log.iter().any(|e| on(e, mega::STORAGE) && e.status == 403));
    assert!(log.iter().filter(|e| on(e, mega::API)).count() >= 2);
}

/// The transfer limit in the middle: the download stops with the time MEGA gives, asks nothing
/// more meanwhile, keeps what came, and goes on from there once the limit is over.
#[tokio::test]
async fn the_transfer_limit_is_told_and_waited_out() {
    let (s, port) = server().await;
    let id = mega::file("4M", kind::LIMITED);
    let dir = tempfile::tempdir().unwrap();
    let (out, snap) = ended(start(&mega::link(port, &id), dir.path())).await;
    let wait = match out.unwrap_err() {
        Error::Refused(Refusal::Limit { site, wait }) => {
            assert_eq!(site, "MEGA");
            wait.expect("how long")
        }
        e => panic!("{e}: {:?}", snap.events),
    };
    assert!(wait <= Duration::from_secs(2), "{wait:?}");
    let first = log(&s).await;
    assert_eq!(
        first.iter().filter(|e| on(e, mega::API)).count(),
        1,
        "no new address asked to get round the limit"
    );
    let state = state_in(dir.path()).expect("what came is kept");
    let saved = mdm_engine::state::ResumeState::load(&state).unwrap();
    assert!(saved.downloaded() > 0);
    // sleep-ok: the point of the test: the time the server gave until its limit ends.
    tokio::time::sleep(wait).await;
    let out = Download::resume(state, Default::default(), opts())
        .unwrap()
        .wait()
        .await
        .unwrap();
    check(&out.path, &id, 4 << 20);
}

/// One bit wrong in what MEGA's server sent: the file isn't given as finished.
#[tokio::test]
async fn a_damaged_file_fails_its_check() {
    let (_s, port) = server().await;
    let dir = tempfile::tempdir().unwrap();
    let link = mega::link(port, &mega::file("1M", kind::DAMAGED));
    let err = start(&link, dir.path()).wait().await.unwrap_err();
    assert!(matches!(err, Error::ChecksumMismatch("MEGA")), "{err}");
    assert!(!dir.path().join(mega::FILE_NAME).exists());
}

/// The same for a download stopped and resumed: it ends as failed, never as done.
#[tokio::test]
async fn a_damaged_file_fails_its_check_after_a_resume_too() {
    let (_s, port) = server().await;
    let dir = tempfile::tempdir().unwrap();
    let link = mega::link(port, &mega::file("6M", kind::DAMAGED));
    let state = stopped_at(&link, dir.path(), 700_001).await;
    let (out, snap) = ended(Download::resume(state, Default::default(), opts()).unwrap()).await;
    let err = out.unwrap_err();
    assert!(matches!(err, Error::ChecksumMismatch("MEGA")), "{err}");
    assert!(matches!(snap.state, State::Failed), "{:?}", snap.events);
    assert!(!dir.path().join(mega::FILE_NAME).exists());
}

/// What MEGA refuses, each with its own words; an API that says "again" is asked again.
#[tokio::test]
async fn refusals_are_told_apart() {
    let (s, port) = server().await;
    let dir = tempfile::tempdir().unwrap();
    let fails = async |link: String| start(&link, dir.path()).wait().await.unwrap_err();
    let of = |kind| mega::link(port, &mega::file("1M", kind));
    for gone in [kind::DELETED, kind::TAKEN_DOWN] {
        let e = fails(of(gone)).await;
        assert!(matches!(e, Error::Refused(Refusal::Expired { .. })), "{e}");
    }
    let e = fails(of(kind::LIMITED_API)).await;
    let two_hours = Some(Duration::from_secs(7200));
    assert!(
        matches!(&e, Error::Refused(Refusal::Limit { wait, .. }) if *wait == two_hours),
        "{e}"
    );
    s.clear_log();
    let plain = of(kind::PLAIN);
    let bare = plain.split('#').next().unwrap().to_owned();
    for link in [bare, mega::folder(port)] {
        let e = fails(link).await;
        assert!(
            matches!(
                e,
                Error::Refused(Refusal::NoKey { .. } | Refusal::FolderOf { .. })
            ),
            "{e}"
        );
    }
    assert!(log(&s).await.is_empty(), "nothing asked for those");
    // Another file's key.
    let other = mega::key(&mega::file("2M", kind::PLAIN));
    let e = fails(format!("{}#{other}", plain.split('#').next().unwrap())).await;
    assert!(matches!(e, Error::Refused(Refusal::NoKey { .. })), "{e}");
    assert!(
        std::fs::read_dir(dir.path()).unwrap().next().is_none(),
        "nothing left behind"
    );
    let id = mega::file("1M", kind::BUSY);
    let out = start(&mega::link(port, &id), dir.path())
        .wait()
        .await
        .unwrap();
    check(&out.path, &id, 1 << 20);
}

/// A folder's link lists its files with their folders and sizes, names made safe; each one's
/// address downloads it, and the folder is asked for once for all of them.
#[tokio::test]
async fn a_folder_lists_its_files_and_each_downloads() {
    let (s, port) = server().await;
    let link: Url = mega::folder(port).parse().unwrap();
    let source = Source::of(&link).unwrap();
    assert_eq!(source.site(), Site::Mega);
    assert!(!format!("{source:?}").contains(&mega::key_of_folder()));
    let package = hub::list(&source, Default::default(), &opts())
        .await
        .unwrap();
    assert_eq!(package.name, mega::FOLDER_NAME);
    assert_eq!(package.folder, [mega::FOLDER_NAME]);
    assert!(!package.page.as_str().contains(&mega::key_of_folder()));
    // One item under another folder's key, one named "..".
    assert_eq!(package.refused, 2);
    let listed: Vec<(String, &str, Option<u64>)> = package
        .files
        .iter()
        .map(|f| (f.folders.join("/"), f.name.as_str(), f.size))
        .collect();
    assert_eq!(
        listed,
        [
            (String::new(), "one.bin", Some(1 << 20)),
            ("inner_ 2024".into(), "zwei & drei.txt", Some(300_001)),
            ("inner_ 2024".into(), ".._.._evil.exe", Some(70_000)),
        ]
    );
    let dir = tempfile::tempdir().unwrap();
    for (f, size) in package.files.iter().zip([1 << 20, 300_001, 70_000]) {
        let out = start(f.url.as_str(), dir.path()).wait().await.unwrap();
        assert_eq!(out.path, dir.path().join(&f.name));
        let id = f.url.as_str().rsplit('/').next().unwrap();
        check(&out.path, id, size);
    }
    let log = log(&s).await;
    let asked = |a: &str| {
        log.iter()
            .filter(|e| on(e, mega::API))
            .filter(|e| e.req_body_head.as_deref().is_some_and(|b| b.contains(a)))
            .count()
    };
    assert_eq!((asked(r#""a":"f""#), asked(r#""a":"g""#)), (1, 3));
    assert!(
        !serde_json::to_string(&log)
            .unwrap()
            .contains(&mega::key_of_folder()),
        "the folder's key reached a server"
    );
}

/// A link to a folder in the shared one lists that folder alone.
#[tokio::test]
async fn a_folder_in_a_folder_lists_its_own_files() {
    let (_s, port) = server().await;
    let link = format!("{}/folder/{}", mega::folder(port), mega::INNER);
    let source = Source::of(&link.parse().unwrap()).unwrap();
    let package = hub::list(&source, Default::default(), &opts())
        .await
        .unwrap();
    assert_eq!(package.name, mega::INNER_NAME);
    assert_eq!(package.files.len(), 2);
    assert!(package.files.iter().all(|f| f.folders.is_empty()));
}
