//! #3470: a server that closes the connection of whatever claims to be a browser without any
//! answer (Hetzner's speed test files). Cut off twice under the browser's User-Agent, MDM asks
//! once under its own name (`Options::own_agent`); a network that merely lost a connection
//! changes nothing. The lab server's `drop_browsers` fault stands in for the server.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mdm_engine::agent::{OWN_USER_AGENT, own_for};
use mdm_engine::{Destination, Download, Error, Options, Request};
use mdm_labserver::{Config, Faults, LabServer, LogEntry, content};
use reqwest::header::{HeaderMap, USER_AGENT};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const FIREFOX: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:160.0) Gecko/20100101 Firefox/160.0";
const DROPPED: &str = "fault:drop_browsers";

async fn server(faults: &str) -> LabServer {
    LabServer::start(Config {
        faults: Faults::parse(faults).unwrap(),
        ..Config::default()
    })
    .await
    .unwrap()
}

fn opts() -> Options {
    Options {
        retry_delay: Duration::from_millis(50),
        user_agent: FIREFOX.to_owned(),
        own_agent: Some(OWN_USER_AGENT.to_owned()),
        ..Options::default()
    }
}

fn start(url: &str, headers: HeaderMap, dir: &Path, opts: Options) -> Download {
    Download::start(
        Request {
            url: url.parse().unwrap(),
            headers,
            dest: Destination::Dir(dir.to_owned()),
        },
        opts,
    )
}

fn same_content(path: &Path, seed: u64, len: usize) {
    let mut want = vec![0; len];
    content::fill(seed, 0, &mut want);
    assert!(std::fs::read(path).unwrap() == want, "content mismatch");
}

async fn settled_log(s: &LabServer) -> Vec<LogEntry> {
    tokio::time::timeout(Duration::from_secs(20), s.settled())
        .await
        .expect("every request ends");
    s.log()
}

/// The first two requests cut off under the browser's name, every other one MDM's own.
fn twice_then_own(log: &[LogEntry]) {
    assert!(log.len() > 2, "{log:?}");
    for (i, e) in log.iter().enumerate() {
        let (agent, dropped) = if i < 2 {
            (FIREFOX, true)
        } else {
            (OWN_USER_AGENT, false)
        };
        assert_eq!(e.user_agent.as_deref(), Some(agent), "{log:?}");
        assert_eq!(e.outcome == DROPPED, dropped, "{log:?}");
    }
}

#[tokio::test]
async fn cut_off_as_a_browser_it_gets_through_under_its_own_name() {
    let s = server("drop_browsers=1").await;
    let dir = tempfile::tempdir().unwrap();
    let url = s.url("/gen/3M/a.bin?seed=1");
    let out = start(&url, HeaderMap::new(), dir.path(), opts())
        .wait()
        .await;
    same_content(&out.expect("its own name gets through").path, 1, 3 << 20);
    twice_then_own(&settled_log(&s).await);
    // Remembered: the next download there asks so at once.
    s.clear_log();
    let url = s.url("/gen/256K/b.bin?seed=2");
    let out = start(&url, HeaderMap::new(), dir.path(), opts())
        .wait()
        .await;
    same_content(&out.unwrap().path, 2, 256 << 10);
    let log = settled_log(&s).await;
    assert!(
        log.iter()
            .all(|e| e.user_agent.as_deref() == Some(OWN_USER_AGENT)),
        "{log:?}"
    );
}

#[tokio::test]
async fn a_look_gets_through_so_too() {
    let s = server("drop_browsers=1").await;
    let url = s.url("/gen/1M/a.bin?seed=3").parse().unwrap();
    let info = mdm_engine::probe(url, HeaderMap::new(), &opts())
        .await
        .expect("its own name gets through");
    assert_eq!(info.size, Some(1 << 20));
    let log = settled_log(&s).await;
    assert_eq!(log.len(), 3, "{log:?}");
    twice_then_own(&log);
}

/// A User-Agent the user chose is never replaced.
#[tokio::test]
async fn a_user_agent_chosen_is_kept() {
    let s = server("drop_browsers=1").await;
    let dir = tempfile::tempdir().unwrap();
    let url = s.url("/gen/64K/a.bin?seed=4");
    let mut chosen = HeaderMap::new();
    chosen.insert(USER_AGENT, FIREFOX.parse().unwrap());
    let quick = Options {
        max_retries: 1,
        ..opts()
    };
    let none = Options {
        own_agent: None,
        ..quick.clone()
    };
    for (headers, opts) in [(chosen, quick), (HeaderMap::new(), none)] {
        let out = start(&url, headers, dir.path(), opts).wait().await;
        assert!(matches!(out, Err(Error::Http(_))), "{out:?}");
    }
    let log = settled_log(&s).await;
    assert_eq!(log.len(), 4, "{log:?}");
    assert!(log.iter().all(|e| e.outcome == DROPPED), "{log:?}");
}

/// Reads a request's head from `c`: its bytes.
async fn head(c: &mut TcpStream) -> Vec<u8> {
    let mut got = Vec::new();
    while !got.ends_with(b"\r\n\r\n") {
        match c.read_u8().await {
            Ok(b) => got.push(b),
            Err(_) => break,
        }
    }
    got
}

/// One connection lost on the way: asked again as the browser, MDM's own name never used.
#[tokio::test]
async fn one_lost_connection_changes_no_name() {
    let s = server("").await;
    let to = s.addr();
    let way = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/gen/1M/a.bin?seed=5", way.local_addr().unwrap());
    let relay = tokio::spawn(async move {
        let (mut lost, _) = way.accept().await.unwrap();
        head(&mut lost).await;
        drop(lost);
        loop {
            let (mut c, _) = way.accept().await.unwrap();
            tokio::spawn(async move {
                let mut s = TcpStream::connect(to).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut c, &mut s).await;
            });
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let out = start(&url, HeaderMap::new(), dir.path(), opts())
        .wait()
        .await;
    same_content(&out.unwrap().path, 5, 1 << 20);
    relay.abort();
    let log = settled_log(&s).await;
    assert!(
        log.iter().all(|e| e.user_agent.as_deref() == Some(FIREFOX)),
        "{log:?}"
    );
    assert!(!own_for(&url.parse().unwrap()));
}

/// A server that cuts everyone off: MDM's own name is asked once, then the browser's has the
/// tries it has left, and the site isn't remembered.
#[tokio::test]
async fn cut_off_under_every_name_the_usual_tries_go_on() {
    let way = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/a.bin", way.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let noted = seen.clone();
    let server = tokio::spawn(async move {
        loop {
            let (mut c, _) = way.accept().await.unwrap();
            let asked = String::from_utf8(head(&mut c).await).unwrap();
            noted.lock().unwrap().push(asked.contains(OWN_USER_AGENT));
            let _ = c.shutdown().await;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let opts = Options {
        max_retries: 3,
        ..opts()
    };
    let out = start(&url, HeaderMap::new(), dir.path(), opts).wait().await;
    server.abort();
    assert!(matches!(out, Err(Error::Http(_))), "{out:?}");
    let own = [false, false, true, false, false];
    assert_eq!(*seen.lock().unwrap(), own, "own name, request by request");
    assert!(!own_for(&url.parse().unwrap()));
}
