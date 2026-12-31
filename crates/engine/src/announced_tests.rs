//! Runs real downloads against a local TLS server. Only DNS for the test mirrors is faked.
use super::{Destination, Download, Error, Options, Request};
use crate::mirrors::MirrorState;
use crate::state::{ResumeState, RetryState};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::header::HeaderMap;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

#[derive(Default, Debug, Clone)]
struct Seen {
    requests: usize,
    mirror_samples: usize,
    mirror_parts: usize,
    mirror_hosts: BTreeSet<String>,
    restarts: usize,
    leaked: bool,
    followed: bool,
    changed: bool,
    first_answers: std::collections::VecDeque<String>,
    asked: Vec<String>,
    api_answer: Option<String>,
    digest_header: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    Pause,
    Binding,
    BadSample,
    BadPart,
    BadBoth,
    Redirect,
    Throttle,
    Many,
    /// Slow enough for mixed bytes to reach the saved state.
    SlowBadPart,
    /// Same bytes, but the mirror declares a different digest.
    OtherReprDigest,
    PauseBadTail,
    CutBadTail,
    PauseThenChanged,
    ShortRange,
    Silent,
    /// The malformed range header carries a secret the log must not show.
    OwnBadRange,
    OwnSilent,
}

const SIZE: usize = 4 << 20;
const SITE_HOSTS: [&str; 4] = [
    "drive.google.com",
    "drive.usercontent.google.com",
    "wetransfer.com",
    "download.wetransfer.com",
];
const MANY: usize = 6;

struct Lab {
    addr: std::net::SocketAddr,
    der: rustls::pki_types::CertificateDer<'static>,
    body: Arc<Vec<u8>>,
    seen: Arc<Mutex<Seen>>,
    server: tokio::task::JoinHandle<()>,
}

impl Lab {
    async fn start(fault: Fault) -> Self {
        let mut names = vec!["localhost".to_string(), "mirror.test".to_string()];
        names.extend((1..=MANY).map(|n| format!("m{n}.test")));
        names.extend(SITE_HOSTS.map(str::to_owned));
        let cert = rcgen::generate_simple_self_signed(names).unwrap();
        let der = cert.cert.der().clone();
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into());
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![der.clone()], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let body: Arc<Vec<u8>> = Arc::new((0..SIZE).map(|n| (n % 251) as u8).collect());
        let digest = STANDARD.encode(Sha256::digest(&*body));
        let link = match fault {
            Fault::Many | Fault::OwnSilent => (1..=MANY)
                .map(|n| format!("<https://m{n}.test/mirror>; rel=duplicate"))
                .collect::<Vec<_>>()
                .join(", "),
            _ => "<https://mirror.test/mirror>; rel=duplicate".to_string(),
        };
        let seen_task = seen.clone();
        let data = body.clone();
        let server = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let seen = seen_task.clone();
                let body = data.clone();
                let digest = digest.clone();
                let link = link.clone();
                tokio::spawn(async move {
                    serve(acceptor, stream, fault, seen, body, digest, link).await;
                });
            }
        });
        Lab {
            addr,
            der,
            body,
            seen,
            server,
        }
    }

    fn options(&self, fault: Fault) -> Options {
        Options {
            checksum: (fault == Fault::Binding).then(|| {
                crate::verify::Hash::parse(&hex::encode(Sha256::digest(&*self.body))).unwrap()
            }),
            ..lab_options(self.addr, &self.der)
        }
    }

    fn request(&self, path: &Path) -> Request {
        lab_request(self.addr, path)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn lab_options(addr: std::net::SocketAddr, der: &[u8]) -> Options {
    Options {
        extra_roots: vec![der.to_vec()],
        announced_test_addr: Some(addr),
        hosts: vec![("localhost".into(), vec![addr.ip()])],
        max_connections: 2,
        ..Options::default()
    }
}

fn lab_request(addr: std::net::SocketAddr, path: &Path) -> Request {
    Request {
        url: format!("https://localhost:{}/file", addr.port())
            .parse()
            .unwrap(),
        headers: credentials(),
        dest: Destination::File(path.to_path_buf()),
    }
}

fn credentials() -> HeaderMap {
    let mut headers = HeaderMap::new();
    for name in ["authorization", "cookie", "referer", "x-origin"] {
        headers.insert(name, "secret".parse().unwrap());
    }
    headers
}

async fn serve(
    acceptor: TlsAcceptor,
    stream: tokio::net::TcpStream,
    fault: Fault,
    seen: Arc<Mutex<Seen>>,
    body: Arc<Vec<u8>>,
    digest: String,
    link: String,
) {
    let Ok(mut stream) = acceptor.accept(stream).await else {
        return;
    };
    let mut request = Vec::new();
    let mut buf = [0; 2048];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let Ok(n) = stream.read(&mut buf).await else {
            return;
        };
        if n == 0 || request.len() > 16 * 1024 {
            return;
        }
        request.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
    let mirror = text.starts_with("get /mirror ");
    if !mirror && let Some(target) = text.split(' ').nth(1) {
        seen.lock().unwrap().asked.push(target.to_owned());
    }
    if text.starts_with("post ") {
        let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let want = text
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .and_then(|n| n.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut have = request.len() - end;
        while have < want {
            match stream.read(&mut buf).await {
                Ok(n) if n > 0 => have += n,
                _ => return,
            }
        }
        let json = seen.lock().unwrap().api_answer.clone().unwrap_or_default();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            json.len()
        );
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(json.as_bytes()).await;
        return;
    }
    let range = text.lines().find_map(|l| l.strip_prefix("range: bytes="));
    let (start, end) = range
        .and_then(|r| r.split_once('-'))
        .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))
        .unwrap_or((0, SIZE - 1));
    if start > end || end >= SIZE {
        return;
    }
    let sample = end - start + 1 == crate::mirrors::SAMPLE as usize;
    let end = match fault == Fault::ShortRange && mirror && !sample {
        true => end - 1,
        false => end,
    };
    let size = end - start + 1;
    let first = {
        let mut seen = seen.lock().unwrap();
        if mirror || range.is_some() {
            None
        } else {
            seen.first_answers.pop_front()
        }
    };
    if let Some(first) = first {
        let head = format!("HTTP/1.1 {first}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = stream.write_all(head.as_bytes()).await;
        return;
    }
    let retrying = {
        let mut seen = seen.lock().unwrap();
        seen.requests += 1;
        seen.followed |= text.starts_with("get /other ");
        if mirror {
            seen.leaked |= text.contains("secret");
            if let Some(host) = text.lines().find_map(|l| l.strip_prefix("host: ")) {
                let host = host.split(':').next().unwrap_or(host).trim();
                seen.mirror_hosts.insert(host.to_string());
            }
            if sample {
                seen.mirror_samples += 1
            } else {
                seen.mirror_parts += 1
            }
        } else if range.is_some() && start == 0 && size > crate::mirrors::SAMPLE as usize {
            seen.restarts += 1
        }
        (
            seen.restarts > 0,
            !mirror && range.is_some() && seen.changed,
        )
    };
    let (retrying, changed) = retrying;
    if mirror && !sample && fault == Fault::Throttle {
        let _ = stream.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 100\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    }
    if (mirror && fault == Fault::Silent) || (!mirror && sample && fault == Fault::OwnSilent) {
        // sleep-ok: outlasts both comparison limits.
        tokio::time::sleep(super::VET_WAIT * 3).await;
        return;
    }
    if mirror && fault == Fault::Redirect {
        let _ = stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://mirror.test/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
        return;
    }
    let status = if range.is_some() {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    let mut headers = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {size}\r\nAccept-Ranges: bytes\r\nETag: \"file\"\r\nConnection: close\r\n"
    );
    if range.is_none() {
        let field = seen
            .lock()
            .unwrap()
            .digest_header
            .clone()
            .unwrap_or_else(|| format!("Digest: sha-256={digest}"));
        headers.push_str(&format!("Link: {link}\r\n{field}\r\n"));
        if matches!(fault, Fault::OtherReprDigest | Fault::PauseThenChanged) {
            headers.push_str(&format!("Repr-Digest: sha-256=:{digest}:\r\n"));
        }
    } else if fault == Fault::OwnBadRange && !mirror && sample {
        headers.push_str("Content-Range: bytes https://origin.test/private/f?token=secret\r\n");
    } else {
        headers.push_str(&format!("Content-Range: bytes {start}-{end}/{SIZE}\r\n"));
    }
    if changed {
        let other = STANDARD.encode([7; 32]);
        headers.push_str(&format!("Repr-Digest: sha-256=:{other}:\r\n"));
    }
    if mirror && fault == Fault::OtherReprDigest {
        let other = STANDARD.encode([9; 32]);
        headers.push_str(&format!("Repr-Digest: sha-256=:{other}:\r\n"));
    }
    headers.push_str("\r\n");
    if stream.write_all(headers.as_bytes()).await.is_err() {
        return;
    }
    let mut bytes = body[start..=end].to_vec();
    if (mirror
        && (fault == Fault::BadSample
            || (!sample
                && matches!(
                    fault,
                    Fault::BadPart | Fault::SlowBadPart | Fault::BadBoth | Fault::Binding
                ))))
        || (retrying && fault == Fault::BadBoth && size > 1)
    {
        bytes[size / 2] ^= 1;
    }
    if mirror && !sample && matches!(fault, Fault::PauseBadTail | Fault::CutBadTail) {
        bytes.iter_mut().for_each(|b| *b ^= 0xff);
    }
    if mirror && !sample && fault == Fault::CutBadTail {
        bytes.truncate(size / 2);
    }
    for chunk in bytes.chunks(32768) {
        if stream.write_all(chunk).await.is_err() {
            return;
        }
        let paused = matches!(
            fault,
            Fault::Pause | Fault::PauseBadTail | Fault::PauseThenChanged
        );
        if range.is_none() || fault == Fault::SlowBadPart || (paused && mirror) {
            let pace = if fault == Fault::SlowBadPart { 40 } else { 5 };
            // sleep-ok: paces the fake server.
            tokio::time::sleep(Duration::from_millis(pace)).await;
        }
    }
}

async fn pause_after_mirror_bytes(dl: Download, path: &Path) -> (PathBuf, ResumeState) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !dl.snapshot().mirrors.iter().any(|m| m.bytes > 0) {
            // sleep-ok: poll interval, bounded by the timeout above.
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
    })
    .await
    .unwrap();
    dl.cancel();
    assert!(matches!(dl.wait().await, Err(Error::Cancelled)));
    let state = crate::state::state_path(path);
    let saved = ResumeState::load(&state).unwrap();
    assert!(matches!(saved.retry, Some(RetryState::Mixed { .. })));
    let json = std::fs::read_to_string(&state).unwrap();
    assert!(!json.contains("mirror.test") && !json.contains("secret"));
    assert!(saved.downloaded() > 0 && saved.downloaded() < SIZE as u64);
    (state, saved)
}

async fn finish(dl: Download, seen: &Mutex<Seen>) -> Result<super::Outcome, Error> {
    let shared = dl.shared.clone();
    tokio::time::timeout(Duration::from_secs(15), dl.wait())
        .await
        .unwrap_or_else(|_| {
            panic!(
                "timeout {:?} {:?}",
                seen.lock().unwrap(),
                shared.view.lock().unwrap().events
            )
        })
}

fn mirror_events(shared: &super::Shared) -> Vec<String> {
    let events: Vec<String> = shared
        .snapshot()
        .events
        .into_iter()
        .map(|e| e.text)
        .filter(|t| t.contains("irror"))
        .collect();
    for text in &events {
        assert!(
            !text.contains("secret") && !text.contains("://") && !text.contains("/mirror"),
            "{text}"
        );
    }
    events
}

fn said(events: &[String], start: &str) -> bool {
    events.iter().any(|t| t.starts_with(start))
}

const USED: &str = "Mirror mirror.test: used";
const APPROVED: &str = "Mirror mirror.test: the same file";

async fn run(fault: Fault) -> Vec<String> {
    let lab = Lab::start(fault).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let opts = lab.options(fault);
    let mut dl = Download::start(lab.request(&path), opts.clone());
    if fault == Fault::Pause {
        let (state, _) = pause_after_mirror_bytes(dl, &path).await;
        dl = Download::resume(state, credentials(), opts).unwrap();
    }
    let shared = dl.shared.clone();
    let out = finish(dl, &lab.seen).await;
    let events = mirror_events(&shared);
    let seen = lab.seen.lock().unwrap();
    assert!(seen.mirror_samples > 0, "{seen:?}, {out:?}");
    assert!(!seen.leaked);
    assert!(!seen.followed);
    if fault == Fault::Throttle {
        assert_eq!(seen.mirror_parts, 1);
    }
    let rejected = matches!(
        fault,
        Fault::BadSample | Fault::Redirect | Fault::OtherReprDigest | Fault::Silent
    );
    assert_eq!(seen.mirror_parts == 0, rejected, "{seen:?}");
    assert_eq!(
        seen.restarts,
        usize::from(matches!(
            fault,
            Fault::BadPart | Fault::BadBoth | Fault::Binding
        )),
        "{seen:?}, {out:?}"
    );
    if fault == Fault::BadBoth {
        // The original's own bytes don't match its checksum either: kept, with the warning.
        let out = out.unwrap();
        assert_eq!(out.checksum_warning, Some(crate::verify::Algo::Sha256));
        assert_eq!(std::fs::read(&out.path).unwrap().len(), SIZE);
        assert!(!crate::state::state_path(&path).exists());
    } else {
        let out = out.unwrap();
        assert!(out.checksum_warning.is_none(), "{seen:?}");
        assert!(std::fs::read(out.path).unwrap() == *lab.body);
    }
    events
}

#[tokio::test]
async fn validated_mirror_receives_no_credentials() {
    let events = run(Fault::None).await;
    for start in ["Announced mirrors found: mirror.test", APPROVED, USED] {
        assert!(said(&events, start), "{start}: {events:?}");
    }
}

#[tokio::test]
async fn a_different_sample_drops_the_mirror() {
    let events = run(Fault::BadSample).await;
    assert!(
        said(&events, "Mirror mirror.test: its bytes differ; not used"),
        "{events:?}"
    );
    assert!(!said(&events, APPROVED) && !said(&events, USED));
}

#[tokio::test]
async fn announced_mirror_cannot_redirect() {
    let events = run(Fault::Redirect).await;
    assert!(
        said(
            &events,
            "Mirror mirror.test: server answered 302 Found; not used"
        ),
        "{events:?}"
    );
    assert!(!said(&events, APPROVED) && !said(&events, USED));
}

#[tokio::test]
async fn a_mirror_silent_in_the_comparison_is_logged_as_dropped() {
    let events = run(Fault::Silent).await;
    assert!(
        said(&events, "Announced mirrors found: mirror.test"),
        "{events:?}"
    );
    assert!(
        said(
            &events,
            "Mirror mirror.test: not compared within 3 s; not used"
        ),
        "{events:?}"
    );
    assert!(!said(&events, APPROVED) && !said(&events, USED));
}

#[tokio::test]
async fn the_originals_bad_range_is_not_quoted_in_the_log() {
    let lab = Lab::start(Fault::OwnBadRange).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let dl = Download::start(lab.request(&path), lab.options(Fault::OwnBadRange));
    let shared = dl.shared.clone();
    let out = finish(dl, &lab.seen).await.unwrap();
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    let events = mirror_events(&shared);
    assert!(
        said(
            &events,
            "The download's own address didn't send its parts to compare \
             (it sent another range than the one asked for): its mirrors aren't used"
        ),
        "{events:?}"
    );
    assert_eq!(lab.seen.lock().unwrap().mirror_parts, 0);
}

#[tokio::test]
async fn a_manual_mirror_silent_in_the_comparison_is_logged_as_timed_out() {
    let lab = Lab::start(Fault::Silent).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let port = lab.addr.port();
    let mut opts = lab.options(Fault::Silent);
    opts.hosts.push(("mirror.test".into(), vec![lab.addr.ip()]));
    opts.mirrors = vec![
        format!("https://mirror.test:{port}/mirror")
            .parse()
            .unwrap(),
    ];
    let dl = Download::start(lab.request(&path), opts);
    let shared = dl.shared.clone();
    let out = tokio::time::timeout(super::VET_WAIT * 2, dl.wait())
        .await
        .expect("the download ends once the comparison gave up")
        .unwrap();
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    let events = mirror_events(&shared);
    let limit = super::VET_WAIT.as_secs();
    assert!(
        said(
            &events,
            &format!("Mirror mirror.test:{port}: not compared within {limit} s; not used")
        ),
        "{events:?}"
    );
    let mirrors = shared.snapshot().mirrors;
    assert_eq!(mirrors.len(), 1);
    assert_eq!(
        mirrors[0].state.to_string(),
        "dropped: the server did not answer in time"
    );
    let seen = lab.seen.lock().unwrap();
    assert!(seen.mirror_samples > 0, "{seen:?}");
    assert_eq!(seen.mirror_parts, 0, "{seen:?}");
}

async fn with_a_stalled_original(manual: bool) {
    let lab = Lab::start(Fault::OwnSilent).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let mut opts = lab.options(Fault::OwnSilent);
    opts.max_connections = 4;
    if manual {
        for n in 1..=3 {
            let host = format!("m{n}.test");
            let url = format!("https://{host}:{}/mirror", lab.addr.port());
            opts.mirrors.push(url.parse().unwrap());
            opts.hosts.push((host, vec![lab.addr.ip()]));
        }
    }
    let dl = Download::start(lab.request(&path), opts);
    let shared = dl.shared.clone();
    let out = tokio::time::timeout(super::VET_WAIT * 2, dl.wait())
        .await
        .expect("the download ends once the comparison gave up")
        .unwrap();
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    let events = mirror_events(&shared);
    let limit = if manual { super::VET_WAIT.as_secs() } else { 3 };
    let reasons: Vec<_> = events.iter().filter(|t| t.contains("compare")).collect();
    assert_eq!(
        reasons,
        [&format!(
            "The download's own address didn't send its parts to compare within {limit} s: \
             its mirrors aren't used"
        )],
        "{events:?}"
    );
    assert!(!said(&events, "Mirror "), "{events:?}");
    let mirrors = shared.snapshot().mirrors;
    assert_eq!(mirrors.len(), 3);
    for m in &mirrors {
        assert!(
            matches!(
                m.state,
                MirrorState::Dropped(crate::mirrors::MirrorProblem::Unsupported)
            ),
            "{m:?}"
        );
    }
    let seen = lab.seen.lock().unwrap();
    assert_eq!((seen.mirror_samples, seen.mirror_parts), (0, 0), "{seen:?}");
}

#[tokio::test]
async fn a_stalled_original_is_not_blamed_on_the_announced_mirrors() {
    with_a_stalled_original(false).await;
}

#[tokio::test]
async fn a_stalled_original_is_not_blamed_on_the_manual_mirrors() {
    with_a_stalled_original(true).await;
}

async fn through_a_site(link: &str, api: Option<&str>) -> Seen {
    let lab = Lab::start(Fault::None).await;
    let port = lab.addr.port().to_string();
    lab.seen.lock().unwrap().api_answer = api.map(|a| a.replace("{port}", &port));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let mut request = lab.request(&path);
    request.url = link.replace("{port}", &port).parse().unwrap();
    let mut opts = lab.options(Fault::None);
    opts.hosts
        .extend(SITE_HOSTS.map(|h| (h.to_owned(), vec![lab.addr.ip()])));
    let dl = Download::start(request, opts);
    let shared = dl.shared.clone();
    let out = finish(dl, &lab.seen).await.unwrap();
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    let events = mirror_events(&shared);
    let seen = lab.seen.lock().unwrap().clone();
    assert!(
        said(&events, "Announced mirrors found: mirror.test"),
        "{events:?}"
    );
    assert!(
        said(
            &events,
            "Announced mirrors not used: the answer came after a redirect"
        ),
        "{events:?}"
    );
    assert_eq!((seen.mirror_samples, seen.mirror_parts), (0, 0), "{seen:?}");
    assert!(shared.snapshot().mirrors.is_empty());
    seen
}

#[tokio::test]
async fn a_site_link_rewritten_to_its_file_announces_no_mirrors() {
    let seen = through_a_site(
        "https://drive.google.com:{port}/file/d/1abcdefghijklmnopqrstuvwxyz0/view",
        None,
    )
    .await;
    assert!(
        seen.asked
            .iter()
            .any(|a| a.starts_with("/download?id=1abcdefghijklmnopqrstuvwxyz0")),
        "{seen:?}"
    );
}

#[tokio::test]
async fn a_wetransfer_link_announces_no_mirrors() {
    let seen = through_a_site(
        "https://wetransfer.com:{port}/downloads/abcd1234efgh/1a2b3c",
        Some(r#"{"direct_link":"https://download.wetransfer.com:{port}/file"}"#),
    )
    .await;
    assert_eq!(seen.asked[0], "/api/v4/transfers/abcd1234efgh/download");
    assert!(seen.asked.iter().any(|a| a == "/file"), "{seen:?}");
}

#[tokio::test]
async fn a_wetransfer_api_naming_the_link_itself_announces_no_mirrors() {
    // Only the earlier API request tells this answer from a direct one.
    let link = "https://wetransfer.com:{port}/downloads/abcd1234efgh/1a2b3c";
    let api = format!(r#"{{"direct_link":"{link}"}}"#);
    let seen = through_a_site(link, Some(&api)).await;
    assert_eq!(seen.asked[0], "/api/v4/transfers/abcd1234efgh/download");
    assert!(
        seen.asked
            .iter()
            .any(|a| a == "/downloads/abcd1234efgh/1a2b3c"),
        "{seen:?}"
    );
}

async fn plain_redirect(to: String) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = Vec::new();
            let mut buf = [0; 2048];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                    _ => break,
                }
            }
            let head = format!(
                "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes()).await;
        }
    });
    (addr, server)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reached {
    Directly,
    Elsewhere,
    BackToItself,
    ThroughHttp,
    ByAPage,
    ByPagesBackToItself,
}

#[tokio::test]
async fn only_the_originals_direct_answer_announces_mirrors() {
    for reached in [
        Reached::Directly,
        Reached::Elsewhere,
        Reached::BackToItself,
        Reached::ThroughHttp,
        Reached::ByAPage,
        Reached::ByPagesBackToItself,
    ] {
        for looked in [false, true] {
            let case = format!("{reached:?}, looked first: {looked}");
            let lab = Lab::start(Fault::None).await;
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("file.bin");
            let request = lab.request(&path);
            let opts = lab.options(Fault::None);
            let (plain, plain_server) = plain_redirect(request.url.to_string()).await;
            lab.seen.lock().unwrap().first_answers = match reached {
                Reached::Directly => vec![],
                Reached::Elsewhere => vec!["302 Found\r\nLocation: /copy".into()],
                Reached::BackToItself => vec!["302 Found\r\nLocation: /file".into()],
                Reached::ThroughHttp => vec![format!(
                    "302 Found\r\nLocation: http://localhost:{}/hop",
                    plain.port()
                )],
                Reached::ByAPage => vec!["200 OK\r\nRefresh: 0; url=/copy".into()],
                // The address looks direct here. Only the request count shows the page redirects.
                Reached::ByPagesBackToItself => vec![
                    "200 OK\r\nRefresh: 0; url=/page".into(),
                    "200 OK\r\nRefresh: 0; url=/file".into(),
                ],
            }
            .into();
            let kept = if looked {
                let (info, kept) =
                    super::probe_kept(request.url.clone(), request.headers.clone(), &opts)
                        .await
                        .unwrap();
                let back = !matches!(reached, Reached::Elsewhere | Reached::ByAPage);
                assert_eq!(info.final_url == request.url, back, "{case}");
                assert!(kept.is_some(), "{case}");
                kept
            } else {
                None
            };
            let dl = Download::start_with(request, opts, kept);
            let shared = dl.shared.clone();
            let out = finish(dl, &lab.seen).await.unwrap();
            plain_server.abort();
            assert!(std::fs::read(out.path).unwrap() == *lab.body, "{case}");
            let events = mirror_events(&shared);
            let seen = lab.seen.lock().unwrap().clone();
            assert!(seen.first_answers.is_empty(), "{case}: never redirected");
            assert!(
                said(&events, "Announced mirrors found: mirror.test"),
                "{case}: {events:?}"
            );
            let direct = reached == Reached::Directly;
            assert_eq!(seen.mirror_samples > 0, direct, "{case}: {seen:?}");
            assert_eq!(
                said(
                    &events,
                    "Announced mirrors not used: the answer came after a redirect"
                ),
                !direct,
                "{case}: {events:?}"
            );
            if !direct {
                assert_eq!(seen.mirror_parts, 0, "{case}: {seen:?}");
                assert!(shared.snapshot().mirrors.is_empty(), "{case}");
            }
        }
    }
}

#[tokio::test]
async fn corruption_outside_the_samples_retries_only_the_original() {
    run(Fault::BadPart).await;
}

#[tokio::test]
async fn the_originals_sha512_checks_the_download_and_its_clean_retry() {
    for fault in [Fault::None, Fault::BadPart] {
        let lab = Lab::start(fault).await;
        let digest = STANDARD.encode(sha2::Sha512::digest(&*lab.body));
        lab.seen.lock().unwrap().digest_header = Some(format!("Repr-Digest: sha-512=:{digest}:"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.bin");
        let dl = Download::start(lab.request(&path), lab.options(fault));
        let shared = dl.shared.clone();
        let out = finish(dl, &lab.seen).await.unwrap();
        assert!(out.checksum_warning.is_none());
        assert!(std::fs::read(out.path).unwrap() == *lab.body);
        let events = mirror_events(&shared);
        assert!(said(&events, USED), "{events:?}");
        assert_eq!(
            said(&events, "SHA-512 checksum mismatch after using mirrors"),
            fault == Fault::BadPart,
            "{events:?}"
        );
        let seen = lab.seen.lock().unwrap();
        assert!(seen.mirror_parts > 0, "{seen:?}");
        assert_eq!(seen.restarts, usize::from(fault == Fault::BadPart));
    }
}

/// As without mirrors (#2064): a server that announces a wrong checksum doesn't leave the user
/// with nothing.
#[tokio::test]
async fn another_mismatch_keeps_the_originals_file_with_a_warning() {
    run(Fault::BadBoth).await;
}

#[tokio::test]
async fn another_mismatch_never_publishes_the_file_when_the_user_gave_the_checksum() {
    let lab = Lab::start(Fault::BadBoth).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let opts = Options {
        checksum: crate::verify::Hash::parse(&hex::encode(Sha256::digest(&*lab.body))),
        ..lab.options(Fault::BadBoth)
    };
    assert!(opts.checksum.as_ref().is_some_and(|h| h.binding()));
    let out = finish(Download::start(lab.request(&path), opts), &lab.seen).await;
    assert!(matches!(out, Err(Error::ChecksumMismatch(_))), "{out:?}");
    assert_eq!(lab.seen.lock().unwrap().restarts, 1);
    assert!(!path.exists());
    let state = ResumeState::load(&crate::state::state_path(&path)).unwrap();
    assert!(matches!(state.retry, Some(RetryState::OriginalOnly { .. })));
}

#[tokio::test]
async fn pause_keeps_the_digest_without_saving_mirror_addresses() {
    run(Fault::Pause).await;
}

#[tokio::test]
async fn a_matching_user_hash_is_binding_for_the_clean_retry() {
    run(Fault::Binding).await;
}

#[tokio::test]
async fn a_throttled_mirror_is_left_alone() {
    let events = run(Fault::Throttle).await;
    assert!(said(&events, APPROVED), "{events:?}");
    assert!(
        events.iter().any(|t| t.contains("no more parts from it")),
        "{events:?}"
    );
    assert!(!said(&events, USED), "approved, never used: {events:?}");
}

#[tokio::test]
async fn a_mirror_naming_another_digest_is_not_used() {
    run(Fault::OtherReprDigest).await;
}

#[tokio::test]
async fn announced_sources_never_connect_to_a_private_address() {
    // Outside `.test`, so the client's own resolver has to refuse it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let url: url::Url = format!("https://private.example:{port}/f").parse().unwrap();
    let opts = Options {
        hosts: vec![("private.example".into(), vec!["127.0.0.1".parse().unwrap()])],
        ..Options::default()
    };
    let client = super::announced_client(&opts, &url).expect("a direct route");
    let accepted = tokio::spawn(async move { listener.accept().await.is_ok() });
    assert!(client.get(url).send().await.is_err());
    // sleep-ok: gives a stray connection time to arrive.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !accepted.is_finished(),
        "a connection reached a private address"
    );
    accepted.abort();
}

#[tokio::test]
async fn a_crash_after_the_retry_checkpoint_goes_on_from_the_original_only() {
    let lab = Lab::start(Fault::Pause).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let mut opts = lab.options(Fault::Pause);
    let dl = Download::start(lab.request(&path), opts.clone());
    let (state, saved) = pause_after_mirror_bytes(dl, &path).await;
    let Some(RetryState::Mixed { digest }) = saved.retry.clone() else {
        unreachable!()
    };
    super::original_only_checkpoint(saved, digest)
        .write(&state)
        .unwrap();
    std::fs::write(crate::naming::part_path(&path), vec![0xaa; SIZE]).unwrap();
    opts.mirrors = vec![
        format!("https://mirror.test:{}/mirror", lab.addr.port())
            .parse()
            .unwrap(),
    ];
    opts.hosts.push(("mirror.test".into(), vec![lab.addr.ip()]));
    let mirror_requests = {
        let seen = lab.seen.lock().unwrap();
        seen.mirror_samples + seen.mirror_parts
    };
    let dl = Download::resume(state, credentials(), opts).unwrap();
    let out = finish(dl, &lab.seen).await.unwrap();
    let seen = lab.seen.lock().unwrap();
    assert_eq!(
        seen.mirror_samples + seen.mirror_parts,
        mirror_requests,
        "{seen:?}"
    );
    assert_eq!(seen.restarts, 1, "{seen:?}");
    assert!(out.checksum_warning.is_none());
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
}

#[derive(Clone, Copy, Debug)]
enum AfterRename {
    Intact,
    CorruptMixed,
    CorruptOriginalOnly,
}

#[tokio::test]
async fn a_crash_after_the_rename_still_checks_the_announced_digest() {
    for case in [
        AfterRename::Intact,
        AfterRename::CorruptMixed,
        AfterRename::CorruptOriginalOnly,
    ] {
        let lab = Lab::start(Fault::Pause).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.bin");
        let part = crate::naming::part_path(&path);
        let opts = lab.options(Fault::Pause);
        let dl = Download::start(lab.request(&path), opts.clone());
        let (state, mut saved) = pause_after_mirror_bytes(dl, &path).await;
        if let AfterRename::CorruptOriginalOnly = case {
            let digest = saved.retry.as_ref().unwrap().digest().clone();
            saved.set_retry(Some(RetryState::OriginalOnly { digest }));
        }
        // The process ended after the rename, before the state file was removed.
        saved.segments = vec![crate::planner::SavedSegment {
            start: 0,
            cursor: SIZE as u64,
            end: SIZE as u64,
        }];
        saved.write(&state).unwrap();
        std::fs::remove_file(&part).unwrap();
        let mut bytes = lab.body.to_vec();
        if !matches!(case, AfterRename::Intact) {
            bytes[SIZE / 3] ^= 1;
        }
        std::fs::write(&path, &bytes).unwrap();
        let before = {
            let seen = lab.seen.lock().unwrap();
            (
                seen.requests,
                seen.mirror_samples + seen.mirror_parts,
                seen.restarts,
            )
        };
        let dl = Download::resume(state.clone(), credentials(), opts).unwrap();
        let out = finish(dl, &lab.seen).await;
        let seen = lab.seen.lock().unwrap();
        assert_eq!(
            seen.mirror_samples + seen.mirror_parts,
            before.1,
            "{case:?}"
        );
        match case {
            AfterRename::Intact => {
                assert_eq!(seen.requests, before.0, "{case:?}: no request needed");
                assert_eq!(out.unwrap().size, SIZE as u64);
                assert!(!state.exists());
            }
            AfterRename::CorruptMixed => {
                assert_eq!(seen.restarts, before.2 + 1, "{case:?}: {out:?}");
                let out = out.unwrap();
                assert!(std::fs::read(out.path).unwrap() == *lab.body);
                assert!(!state.exists() && !part.exists());
            }
            AfterRename::CorruptOriginalOnly => {
                let out = out.unwrap();
                assert_eq!(out.checksum_warning, Some(crate::verify::Algo::Sha256));
                assert_eq!(seen.restarts, before.2, "{case:?}: no second retry");
                assert!(std::fs::read(out.path).unwrap() == bytes);
                assert!(!state.exists() && !part.exists());
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum GivenOnResume {
    RightSha512,
    WrongSha256,
    WrongSha256AfterRename,
}

#[tokio::test]
async fn a_checksum_given_on_resume_is_checked_besides_the_announced_one() {
    use sha2::Sha512;
    for case in [
        GivenOnResume::RightSha512,
        GivenOnResume::WrongSha256,
        GivenOnResume::WrongSha256AfterRename,
    ] {
        let lab = Lab::start(Fault::Pause).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.bin");
        let part = crate::naming::part_path(&path);
        let mut opts = lab.options(Fault::Pause);
        let dl = Download::start(lab.request(&path), opts.clone());
        let (state, mut saved) = pause_after_mirror_bytes(dl, &path).await;
        if let GivenOnResume::WrongSha256AfterRename = case {
            saved.segments = vec![crate::planner::SavedSegment {
                start: 0,
                cursor: SIZE as u64,
                end: SIZE as u64,
            }];
            saved.write(&state).unwrap();
            std::fs::remove_file(&part).unwrap();
            std::fs::write(&path, &*lab.body).unwrap();
        }
        opts.checksum = match case {
            GivenOnResume::RightSha512 => {
                crate::verify::Hash::parse(&hex::encode(Sha512::digest(&*lab.body)))
            }
            _ => crate::verify::Hash::parse(&hex::encode([7; 32])),
        };
        assert!(opts.checksum.as_ref().is_some_and(|h| h.binding()));
        let dl = Download::resume(state, credentials(), opts).unwrap();
        let out = finish(dl, &lab.seen).await;
        match case {
            GivenOnResume::RightSha512 => {
                let out = out.unwrap();
                assert!(std::fs::read(out.path).unwrap() == *lab.body);
            }
            GivenOnResume::WrongSha256 | GivenOnResume::WrongSha256AfterRename => {
                assert!(
                    matches!(out, Err(Error::ChecksumMismatch(_))),
                    "{case:?}: {out:?}"
                );
                assert!(!path.exists(), "{case:?}: nothing left in the file's place");
            }
        }
    }
}

#[tokio::test]
async fn a_shorter_file_in_place_of_a_missing_part_is_not_complete() {
    let lab = Lab::start(Fault::Pause).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let opts = lab.options(Fault::Pause);
    let dl = Download::start(lab.request(&path), opts.clone());
    let (state, mut saved) = pause_after_mirror_bytes(dl, &path).await;
    saved.segments = vec![crate::planner::SavedSegment {
        start: 0,
        cursor: SIZE as u64,
        end: SIZE as u64,
    }];
    saved.write(&state).unwrap();
    std::fs::remove_file(crate::naming::part_path(&path)).unwrap();
    std::fs::write(&path, &lab.body[..SIZE - 1]).unwrap();
    let dl = Download::resume(state, credentials(), opts).unwrap();
    if let Ok(out) = finish(dl, &lab.seen).await {
        assert!(std::fs::read(out.path).unwrap() == *lab.body);
    }
}

#[tokio::test]
async fn a_whole_file_in_place_of_an_unfinished_part_is_refused() {
    // The part file is gone, so a full size file at the destination proves nothing.
    let lab = Lab::start(Fault::Pause).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let opts = lab.options(Fault::Pause);
    let dl = Download::start(lab.request(&path), opts.clone());
    let (state, saved) = pause_after_mirror_bytes(dl, &path).await;
    assert!(saved.downloaded() < SIZE as u64);
    std::fs::remove_file(crate::naming::part_path(&path)).unwrap();
    std::fs::write(&path, &*lab.body).unwrap();
    let dl = Download::resume(state, credentials(), opts).unwrap();
    let out = finish(dl, &lab.seen).await;
    assert!(
        matches!(&out, Err(Error::BadState(why)) if why.contains("missing part file")),
        "{out:?}"
    );
}

#[tokio::test]
async fn a_resume_after_a_bad_mirror_part_takes_the_clean_retry() {
    let lab = Lab::start(Fault::PauseBadTail).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let opts = lab.options(Fault::PauseBadTail);
    let dl = Download::start(lab.request(&path), opts.clone());
    let (state, _) = pause_after_mirror_bytes(dl, &path).await;
    let mirror_requests = {
        let seen = lab.seen.lock().unwrap();
        seen.mirror_samples + seen.mirror_parts
    };
    let dl = Download::resume(state.clone(), credentials(), opts.clone()).unwrap();
    let out = finish(dl, &lab.seen).await;
    let seen = lab.seen.lock().unwrap().clone();
    let out = out.unwrap_or_else(|e| panic!("{e}: {seen:?}"));
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    assert_eq!(seen.restarts, 1, "{seen:?}");
    assert_eq!(seen.mirror_samples + seen.mirror_parts, mirror_requests);
    assert!(!seen.leaked);
}

#[tokio::test]
async fn a_file_changed_on_the_original_after_mirrors_is_not_retried() {
    let lab = Lab::start(Fault::PauseThenChanged).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let opts = lab.options(Fault::PauseThenChanged);
    let dl = Download::start(lab.request(&path), opts.clone());
    let (state, _) = pause_after_mirror_bytes(dl, &path).await;
    lab.seen.lock().unwrap().changed = true;
    let dl = Download::resume(state, credentials(), opts).unwrap();
    let out = finish(dl, &lab.seen).await;
    let seen = lab.seen.lock().unwrap().clone();
    assert!(matches!(out, Err(Error::FileChanged)), "{out:?}: {seen:?}");
    assert_eq!(seen.restarts, 0, "{seen:?}");
    assert!(!path.exists());
}

#[tokio::test]
async fn a_mirror_answering_another_range_is_dropped() {
    let lab = Lab::start(Fault::ShortRange).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let dl = Download::start(lab.request(&path), lab.options(Fault::ShortRange));
    let shared = dl.shared.clone();
    let out = finish(dl, &lab.seen).await.unwrap();
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    let seen = lab.seen.lock().unwrap().clone();
    assert_eq!(seen.mirror_parts, 1, "{seen:?}");
    assert_eq!(seen.restarts, 0, "{seen:?}");
    let mirrors = shared.snapshot().mirrors;
    assert!(
        matches!(
            mirrors[..],
            [crate::mirrors::MirrorView {
                state: crate::mirrors::MirrorState::Dropped(_),
                bytes: 0,
                ..
            }]
        ),
        "{mirrors:?}"
    );
}

#[tokio::test]
async fn a_bad_mirror_cut_off_mid_part_leads_to_the_clean_retry() {
    let lab = Lab::start(Fault::CutBadTail).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let dl = Download::start(lab.request(&path), lab.options(Fault::CutBadTail));
    let out = finish(dl, &lab.seen).await;
    let seen = lab.seen.lock().unwrap().clone();
    let out = out.unwrap_or_else(|e| panic!("{e}: {seen:?}"));
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    assert!(seen.mirror_parts > 0, "{seen:?}");
    assert_eq!(seen.restarts, 1, "{seen:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_during_the_clean_retry_keeps_it_the_only_one() {
    let lab = Lab::start(Fault::SlowBadPart).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let opts = lab.options(Fault::SlowBadPart);
    let dl = Download::start(lab.request(&path), opts.clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while lab.seen.lock().unwrap().restarts == 0 {
        assert!(std::time::Instant::now() < deadline, "no clean retry");
        // sleep-ok: polls for the retry's first request.
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // sleep-ok: lets the retry save a checkpoint before the pause.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    dl.cancel();
    assert!(matches!(dl.wait().await, Err(Error::Cancelled)));
    let state = crate::state::state_path(&path);
    let saved = ResumeState::load(&state).unwrap();
    assert!(
        matches!(saved.retry, Some(RetryState::OriginalOnly { .. })),
        "{:?}",
        saved.retry
    );
    let mirror_requests = {
        let seen = lab.seen.lock().unwrap();
        seen.mirror_samples + seen.mirror_parts
    };
    let dl = Download::resume(state, credentials(), opts).unwrap();
    let out = finish(dl, &lab.seen).await.unwrap();
    let seen = lab.seen.lock().unwrap();
    assert_eq!(seen.mirror_samples + seen.mirror_parts, mirror_requests);
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
}

#[tokio::test]
async fn announced_mirrors_are_capped_below_the_connections() {
    for (connections, cap) in [(3, 2), (8, 4)] {
        let lab = Lab::start(Fault::Many).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file.bin");
        let opts = Options {
            max_connections: connections,
            ..lab.options(Fault::Many)
        };
        let dl = Download::start(lab.request(&path), opts);
        let out = finish(dl, &lab.seen).await.unwrap();
        assert!(std::fs::read(out.path).unwrap() == *lab.body);
        let seen = lab.seen.lock().unwrap();
        assert!(
            (1..=cap).contains(&seen.mirror_hosts.len()),
            "{connections} connections: {seen:?}"
        );
        assert!(seen.mirror_hosts.iter().all(|h| h.ends_with(".test")));
        assert!(!seen.leaked);
    }
}

#[tokio::test]
async fn a_host_that_allows_fewer_connections_gets_fewer_announced_copies() {
    // The original allows two connections, which leaves one for a mirror.
    let lab = Lab::start(Fault::Many).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file.bin");
    let limits = Arc::new(crate::hosts::HostLimits::default());
    limits.refused("localhost", 2);
    assert_eq!(limits.refused("localhost", 2), Some(2));
    let opts = Options {
        max_connections: 8,
        host_limits: Some(limits),
        ..lab.options(Fault::Many)
    };
    let dl = Download::start(lab.request(&path), opts);
    let out = finish(dl, &lab.seen).await.unwrap();
    assert!(std::fs::read(out.path).unwrap() == *lab.body);
    let seen = lab.seen.lock().unwrap();
    assert!(seen.mirror_hosts.len() <= 1, "{seen:?}");
}

const KILL_DIR: &str = "MDM_TEST_KILL_DIR";
const KILL_ADDR: &str = "MDM_TEST_KILL_ADDR";
const STEPS: u32 = 64;

/// Child process of `a_killed_download_keeps_every_invariant`.
#[test]
#[ignore = "the child half of a_killed_download_keeps_every_invariant"]
fn killed_child() {
    let (Ok(dir), Ok(addr)) = (std::env::var(KILL_DIR), std::env::var(KILL_ADDR)) else {
        return;
    };
    let dir = PathBuf::from(dir);
    let addr = addr.parse().unwrap();
    let der = std::fs::read(dir.join("cert.der")).unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let dl = Download::start(
            lab_request(addr, &dir.join("file.bin")),
            lab_options(addr, &der),
        );
        let _ = dl.wait().await;
    });
}

fn spawn_child(dir: &Path, addr: std::net::SocketAddr) -> std::process::Child {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "download::announced_tests::killed_child",
            "--ignored",
            "--test-threads=1",
        ])
        .env(KILL_DIR, dir)
        .env(KILL_ADDR, addr.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

fn left_behind(path: &Path) -> String {
    let state = crate::state::state_path(path);
    let renamed = if path.exists() { ", file in place" } else { "" };
    if !state.exists() {
        return if path.exists() {
            "finished"
        } else {
            "nothing saved"
        }
        .into();
    }
    let saved = ResumeState::load(&state)
        .unwrap_or_else(|e| panic!("a killed process left an unreadable state: {e}"));
    let kind = match saved.retry {
        None => "plain",
        Some(RetryState::Mixed { .. }) => "mixed",
        Some(RetryState::OriginalOnly { .. }) => "original only",
    };
    format!(
        "{kind}, {}% saved{renamed}",
        saved.downloaded() * 100 / SIZE as u64
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "kills a child process at 64 moments of a download; run it with --ignored"]
async fn a_killed_download_keeps_every_invariant() {
    let lab = Lab::start(Fault::SlowBadPart).await;
    let whole = {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("cert.der"), &lab.der).unwrap();
        let started = std::time::Instant::now();
        let mut child = spawn_child(dir.path(), lab.addr);
        tokio::task::spawn_blocking(move || child.wait().unwrap())
            .await
            .unwrap();
        let path = dir.path().join("file.bin");
        assert!(
            std::fs::read(&path).unwrap() == *lab.body,
            "an unkilled run"
        );
        started.elapsed()
    };
    let mut rows = Vec::new();
    for step in 0..STEPS {
        let delay = whole * step / STEPS;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("cert.der"), &lab.der).unwrap();
        let path = dir.path().join("file.bin");
        let mut child = spawn_child(dir.path(), lab.addr);
        // sleep-ok: the moment of the kill is what this test varies.
        tokio::time::sleep(delay).await;
        let _ = child.kill();
        tokio::task::spawn_blocking(move || child.wait().unwrap())
            .await
            .unwrap();
        let phase = left_behind(&path);
        let before = {
            let seen = lab.seen.lock().unwrap();
            (seen.mirror_samples + seen.mirror_parts, seen.restarts)
        };
        let state = crate::state::state_path(&path);
        if state.exists() {
            let dl =
                Download::resume(state, credentials(), lab_options(lab.addr, &lab.der)).unwrap();
            let out = finish(dl, &lab.seen).await;
            let out = out.unwrap_or_else(|e| panic!("{delay:?} ({phase}): resume failed: {e}"));
            assert!(
                std::fs::read(out.path).unwrap() == *lab.body,
                "{delay:?} ({phase}): wrong bytes published"
            );
        } else if path.exists() {
            assert!(
                std::fs::read(&path).unwrap() == *lab.body,
                "{delay:?} ({phase}): wrong bytes published"
            );
        }
        let seen = lab.seen.lock().unwrap();
        assert!(!seen.leaked);
        assert_eq!(
            seen.mirror_samples + seen.mirror_parts,
            before.0,
            "{delay:?} ({phase}): a resume asked a mirror"
        );
        assert!(
            seen.restarts <= before.1 + 1,
            "{delay:?} ({phase}): more than one clean retry"
        );
        rows.push(format!("{:>6.0?}  {phase}", delay));
    }
    eprintln!("whole run {whole:?}\n{}", rows.join("\n"));
    for kind in ["mixed", "original only"] {
        assert!(
            rows.iter().any(|r| r.contains(kind)),
            "no kill landed while the state said {kind}:\n{}",
            rows.join("\n")
        );
    }
}

#[test]
fn explicit_mirrors_or_unsupported_responses_disable_discovery() {
    let url = "https://origin.test/f".parse::<url::Url>().unwrap();
    let mut head = super::Head {
        status: reqwest::StatusCode::OK,
        url: url.clone(),
        direct: true,
        len: Some(SIZE as u64),
        from: None,
        headers: HeaderMap::new(),
    };
    head.headers.insert(
        "link",
        "<https://mirror.test/m>; rel=duplicate".parse().unwrap(),
    );
    head.headers.insert(
        "repr-digest",
        format!("sha-256=:{}:", STANDARD.encode([1; 32]))
            .parse()
            .unwrap(),
    );
    let mut opts = Options::default();
    let eligible = |opts: &Options, head: &super::Head| {
        let (found, log) = super::Announced::discover(opts, &url, head, None);
        let refused = said(&log, "Announced mirrors not used: ");
        assert_eq!(found.is_none(), refused, "{log:?}");
        found.is_some()
    };
    assert!(eligible(&opts, &head));
    let blocked = super::Announced::discover(&opts, &url, &head, Some("a reason"));
    assert!(blocked.0.is_none());
    assert_eq!(
        blocked.1.last().unwrap(),
        "Announced mirrors not used: a reason"
    );
    opts.mirrors.push("https://manual.test/m".parse().unwrap());
    assert!(!eligible(&opts, &head));
    opts.mirrors.clear();
    opts.checksum = crate::verify::Hash::parse(&hex::encode([2; 32]));
    assert!(!eligible(&opts, &head));
    opts.checksum = None;
    head.headers
        .insert("content-encoding", "gzip".parse().unwrap());
    assert!(!eligible(&opts, &head));
    head.headers.remove("content-encoding");
    head.status = reqwest::StatusCode::PARTIAL_CONTENT;
    assert!(!eligible(&opts, &head));
    head.status = reqwest::StatusCode::OK;
    head.len = None;
    assert!(!eligible(&opts, &head));
    head.len = Some(SIZE as u64);
    assert!(eligible(&opts, &head));
    opts.post = Some(bytes::Bytes::from_static(b"q=1"));
    assert!(!eligible(&opts, &head));
    opts.post = None;
    opts.allowed_certs.push(crate::tls::AllowedCert {
        host: "origin.test".into(),
        port: 443,
        sha256: "0".repeat(64),
        problem: Default::default(),
    });
    assert!(!eligible(&opts, &head));
}

#[test]
fn a_mirrorbrain_redirect_is_not_discovered_in_stage_one() {
    // Captured on 23 December 2026. MirrorBrain names its mirrors on the 302 only.
    let origin = "https://download.documentfoundation.org/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg"
        .parse::<url::Url>()
        .unwrap();
    let mut redirect = super::Head {
        status: reqwest::StatusCode::FOUND,
        url: origin.clone(),
        direct: true,
        len: None,
        from: None,
        headers: HeaderMap::new(),
    };
    redirect.headers.append(
        "link",
        "<https://ftp.gwdg.de/pub/tdf/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg>; rel=duplicate; pri=2; geo=de"
            .parse()
            .unwrap(),
    );
    redirect.headers.append(
        "digest",
        "SHA-256=8Sun/WcEo8GLDbV67M22suf13TJCJkUIZqwsXOrwxa4="
            .parse()
            .unwrap(),
    );
    let opts = Options::default();
    let discover = |head: &super::Head| super::Announced::discover(&opts, &origin, head, None).0;
    assert!(discover(&redirect).is_none());
    redirect.status = reqwest::StatusCode::OK;
    redirect.len = Some(300_784_028);
    assert!(discover(&redirect).is_some());
    let mirror = super::Head {
        status: reqwest::StatusCode::OK,
        url: "https://ftp.halifax.rwth-aachen.de/tdf/libreoffice/stable/26.8.4/mac/aarch64/LibreOffice_26.8.4_MacOS_aarch64.dmg"
            .parse()
            .unwrap(),
        direct: false,
        len: Some(300_784_028),
        from: None,
        headers: HeaderMap::new(),
    };
    assert!(discover(&mirror).is_none());
}

#[test]
fn discover_needs_the_originals_own_https_answer_and_a_direct_route_and_caps_its_sources() {
    let original = "https://origin.test/f".parse::<url::Url>().unwrap();
    let head = |url: &str, links: &str| {
        let mut head = super::Head {
            status: reqwest::StatusCode::OK,
            url: url.parse().unwrap(),
            direct: true,
            len: Some(SIZE as u64),
            from: None,
            headers: HeaderMap::new(),
        };
        head.headers.insert("link", links.parse().unwrap());
        head.headers.insert(
            "repr-digest",
            format!("sha-256=:{}:", STANDARD.encode([1; 32]))
                .parse()
                .unwrap(),
        );
        head
    };
    let one = "<https://mirror.test/m>; rel=duplicate";
    let discover = |opts: &Options, head: &super::Head| {
        super::Announced::discover(opts, &original, head, None).0
    };
    let opts = Options::default();

    assert!(discover(&opts, &head("https://origin.test/f", one)).is_some());
    let mut back = head("https://origin.test/f", one);
    back.direct = false;
    assert!(discover(&opts, &back).is_none());
    assert!(discover(&opts, &head("http://origin.test/f", one)).is_none());
    assert!(discover(&opts, &head("https://cdn.test/f", one)).is_none());
    let plain = "http://origin.test/f".parse::<url::Url>().unwrap();
    let answer = head("http://origin.test/f", one);
    assert!(
        super::Announced::discover(&opts, &plain, &answer, None)
            .0
            .is_none()
    );
    let login = "https://user:hush@origin.test/f#part"
        .parse::<url::Url>()
        .unwrap();
    let answer = head("https://origin.test/f", one);
    let (found, log) = super::Announced::discover(&opts, &login, &answer, None);
    assert!(found.is_some());
    assert_eq!(log, ["Announced mirrors found: mirror.test"]);
    for proxied in ["origin.test", "mirror.test"] {
        let pac = Options {
            proxy: super::Proxy::Pac {
                script: Arc::from(format!(
                    "function FindProxyForURL(url, host) {{ \
                     return host == '{proxied}' ? 'PROXY proxy.example:8080' : 'DIRECT'; }}"
                )),
            },
            ..Options::default()
        };
        let answer = head("https://origin.test/f", one);
        assert!(discover(&pac, &answer).is_none(), "{proxied}");
    }

    let six = (1..=6)
        .map(|n| format!("<https://m{n}.test/m>; rel=duplicate"))
        .collect::<Vec<_>>()
        .join(", ");
    let three = Options {
        max_connections: 3,
        ..Options::default()
    };
    let answer = head("https://origin.test/f", &six);
    let (found, log) = super::Announced::discover(&three, &original, &answer, None);
    assert_eq!(found.unwrap().sources.len(), 2);
    assert_eq!(
        log,
        [
            "Announced mirrors found: m1.test, m2.test, m3.test, m4.test; \
             rejected: m5.test (enough others), m6.test (enough others)",
            "Announced mirrors not used: m3.test (no connection left for it), \
             m4.test (no connection left for it)",
        ]
    );
}

/// Uses real mirrors, so it only runs by hand. `MDM_REAL_HEADERS` is a file with the response
/// headers of a server that announces mirrors, `MDM_REAL_FILE` the file they describe.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs the internet, MDM_REAL_FILE and MDM_REAL_HEADERS; run it with --ignored"]
async fn real_announced_copies_send_parts_of_a_real_file() {
    let file = std::fs::read(std::env::var("MDM_REAL_FILE").unwrap()).unwrap();
    let captured = std::fs::read_to_string(std::env::var("MDM_REAL_HEADERS").unwrap()).unwrap();
    let announced: String = captured
        .lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            (l.starts_with("link:") && l.contains("rel=duplicate")) || l.starts_with("digest:")
        })
        .map(|l| format!("{}\r\n", l.trim()))
        .collect();
    assert!(
        announced.contains("rel=duplicate"),
        "no copies in the captured fields"
    );
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let der = cert.cert.der().clone();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into());
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![der.clone()], key)
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let body = Arc::new(file);
    let served = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (data, count) = (body.clone(), served.clone());
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (acceptor, body, count, fields) = (
                acceptor.clone(),
                data.clone(),
                count.clone(),
                announced.clone(),
            );
            tokio::spawn(async move {
                let Ok(mut stream) = acceptor.accept(stream).await else {
                    return;
                };
                let mut request = Vec::new();
                let mut buf = [0; 2048];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf).await {
                        Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
                let size = body.len();
                let range = text
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| r.split_once('-'))
                    .and_then(|(a, b)| {
                        let a = a.trim().parse::<usize>().ok()?;
                        let b = b.trim().parse::<usize>().unwrap_or(size - 1);
                        Some((a, b.min(size - 1)))
                    });
                let (start, end) = range.unwrap_or((0, size - 1));
                let mut head = match range {
                    Some(_) => format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{size}\r\n"
                    ),
                    None => format!("HTTP/1.1 200 OK\r\n{fields}"),
                };
                head.push_str(&format!(
                    "Content-Length: {}\r\nAccept-Ranges: bytes\r\nETag: \"real\"\r\nConnection: close\r\n\r\n",
                    end - start + 1
                ));
                if stream.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for chunk in body[start..=end].chunks(65536) {
                    if stream.write_all(chunk).await.is_err() {
                        return;
                    }
                    count.fetch_add(chunk.len() as u64, std::sync::atomic::Ordering::Relaxed);
                    // sleep-ok: slows the local original so the mirrors have parts to send.
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("real.bin");
    let opts = Options {
        extra_roots: vec![der.to_vec()],
        hosts: vec![("localhost".into(), vec![addr.ip()])],
        max_connections: 4,
        ..Options::default()
    };
    let request = Request {
        url: format!("https://localhost:{}/real.bin", addr.port())
            .parse()
            .unwrap(),
        headers: HeaderMap::new(),
        dest: Destination::File(path.clone()),
    };
    let dl = Download::start(request, opts);
    let shared = dl.shared.clone();
    let out = tokio::time::timeout(Duration::from_secs(600), dl.wait())
        .await
        .expect("timed out");
    let snapshot = shared.snapshot();
    let events = shared.view.lock().unwrap().events.clone();
    server.abort();
    for e in &events {
        eprintln!("event: {e:?}");
    }
    for m in &snapshot.mirrors {
        eprintln!("copy {}: {:?}, {} bytes", m.place(), m.state, m.bytes);
    }
    let from_copies: u64 = snapshot.mirrors.iter().map(|m| m.bytes).sum();
    eprintln!(
        "file {} bytes; the local original sent {}, the copies {from_copies}",
        body.len(),
        served.load(std::sync::atomic::Ordering::Relaxed)
    );
    let out = out.unwrap();
    assert!(std::fs::read(out.path).unwrap() == *body);
    assert!(from_copies > 0, "no real copy sent any part");
}
