//! #3323: servers whose TLS suites MDM's own connection (rustls) has none of: an RSA certificate
//! with RSA key exchange and CBC only, as Windows Server has up to 2012 R2. A server of its own
//! (BoringSSL's), since the lab's is rustls too. Each reads the client's hello first: without one
//! of its suites it resets the connection without a word, as Windows' does, or sends the
//! handshake's alert.
#![cfg(feature = "browser-connection")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use btls::asn1::Asn1Time;
use btls::bn::BigNum;
use btls::hash::MessageDigest;
use btls::pkey::PKey;
use btls::rsa::Rsa;
use btls::ssl::{SslAcceptor, SslMethod, SslVersion};
use btls::x509::extension::SubjectAlternativeName;
use btls::x509::{X509, X509NameBuilder};
use mdm_engine::{Destination, Download, Error, Options, Request};
use reqwest::header::HeaderMap;

/// TLS_RSA_WITH_AES_128_CBC_SHA, the server's one suite.
const SUITE: [u8; 2] = [0x00, 0x2f];
const HOST: &str = "old.test";
const AGENT: &str = "MDM-test/1.0";

struct Old {
    addr: SocketAddr,
    /// Its certificate, signed by itself.
    root: Vec<u8>,
    /// Each request's head, as the server read it.
    heads: Arc<Mutex<Vec<String>>>,
}

fn data(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

/// Whether the TLS client hello at the front of `stream` offers `SUITE`.
fn offers_suite(stream: &TcpStream) -> bool {
    let mut hello = [0u8; 2048];
    let Ok(n) = stream.peek(&mut hello) else {
        return false;
    };
    // The record's head (5), the message's (4), the version (2), the random (32), the session.
    let hello = &hello[..n];
    let Some(session) = hello.get(43).map(|n| usize::from(*n)) else {
        return false;
    };
    let at = 44 + session;
    let Some(len) = hello.get(at..at + 2) else {
        return false;
    };
    let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
    hello
        .get(at + 2..at + 2 + len)
        .is_some_and(|suites| suites.chunks(2).any(|s| s == SUITE))
}

/// One request a connection: its head kept, the whole file or the range asked.
fn answer(mut tls: impl Read + Write, heads: &Mutex<Vec<String>>, all: &[u8]) {
    let (mut head, mut buf) = (Vec::new(), [0u8; 4096]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match tls.read(&mut buf) {
            Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
            _ => return,
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    heads.lock().unwrap().push(head.clone());
    let range = head.lines().find_map(|l| {
        let (name, v) = l.split_once(':')?;
        let (a, b) = v.trim().strip_prefix("bytes=")?.split_once('-')?;
        let last = all.len() - 1;
        name.eq_ignore_ascii_case("range").then(|| {
            (
                a.parse().unwrap(),
                b.parse().map_or(last, |b: usize| b.min(last)),
            )
        })
    });
    let (status, (a, b)) = match range {
        Some(r) => ("206 Partial Content", r),
        None => ("200 OK", (0, all.len() - 1)),
    };
    let mut out = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n\
         Content-Type: application/octet-stream\r\nETag: \"old\"\r\nConnection: close\r\n",
        b - a + 1
    );
    if range.is_some() {
        out.push_str(&format!("Content-Range: bytes {a}-{b}/{}\r\n", all.len()));
    }
    out.push_str("\r\n");
    let _ = tls.write_all(out.as_bytes());
    for part in all[a..=b].chunks(64 << 10) {
        if tls.write_all(part).is_err() {
            return;
        }
        // sleep-ok: the server's pace (3 MB/s), so that a download can be stopped on its way.
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = tls.flush();
}

/// The server; `resets`: a client without its suite is reset, else told so by the alert.
fn server(all: Vec<u8>, resets: bool) -> Old {
    let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", HOST).unwrap();
    let name = name.build();
    let mut cert = X509::builder().unwrap();
    cert.set_version(2).unwrap();
    let serial = BigNum::from_u32(1).unwrap().to_asn1_integer().unwrap();
    cert.set_serial_number(&serial).unwrap();
    cert.set_subject_name(&name).unwrap();
    cert.set_issuer_name(&name).unwrap();
    cert.set_pubkey(&key).unwrap();
    cert.set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    cert.set_not_after(&Asn1Time::days_from_now(30).unwrap())
        .unwrap();
    let names = SubjectAlternativeName::new()
        .dns(HOST)
        .build(&cert.x509v3_context(None, None))
        .unwrap();
    cert.append_extension(&names).unwrap();
    cert.sign(&key, MessageDigest::sha256()).unwrap();
    let cert = cert.build();

    let mut tls = SslAcceptor::mozilla_intermediate(SslMethod::tls()).unwrap();
    tls.set_private_key(&key).unwrap();
    tls.set_certificate(&cert).unwrap();
    tls.set_cipher_list("AES128-SHA").unwrap();
    tls.set_max_proto_version(Some(SslVersion::TLS1_2)).unwrap();
    let tls = tls.build();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let heads = Arc::new(Mutex::new(Vec::new()));
    let (seen, all) = (heads.clone(), Arc::new(all));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (tls, seen, all) = (tls.clone(), seen.clone(), all.clone());
            std::thread::spawn(move || {
                if resets && !offers_suite(&stream) {
                    // Closed with a reset, nothing said.
                    let _ = socket2::SockRef::from(&stream).set_linger(Some(Duration::ZERO));
                    return;
                }
                if let Ok(tls) = tls.accept(stream) {
                    answer(tls, &seen, &all);
                }
            });
        }
    });
    Old {
        addr,
        root: cert.to_der().unwrap(),
        heads,
    }
}

impl Old {
    fn opts(&self) -> Options {
        Options {
            hosts: vec![(HOST.into(), vec![self.addr.ip()])],
            extra_roots: vec![self.root.clone()],
            user_agent: AGENT.into(),
            max_connections: 2,
            retry_delay: Duration::from_millis(50),
            ..Options::default()
        }
    }

    fn request(&self, dir: &std::path::Path) -> Request {
        Request {
            url: format!("https://{HOST}:{}/setup.exe", self.addr.port())
                .parse()
                .unwrap(),
            headers: HeaderMap::new(),
            dest: Destination::File(dir.join("setup.exe")),
        }
    }

    /// Every request went under MDM's own name, with nothing only a browser sends.
    fn asked_as_itself(&self) {
        let heads = self.heads.lock().unwrap();
        assert!(!heads.is_empty());
        for head in heads.iter() {
            let head = head.to_ascii_lowercase();
            let agent = format!("user-agent: {}\r\n", AGENT.to_ascii_lowercase());
            assert!(head.contains(&agent), "{head}");
            assert!(head.contains("accept: */*\r\n"), "{head}");
            assert!(!head.contains("gzip"), "{head}");
            assert!(!head.contains("sec-"), "{head}");
        }
    }
}

#[tokio::test]
async fn a_server_with_older_suites_only_gives_its_file() {
    for resets in [true, false] {
        let all = data(3 << 20);
        let s = server(all.clone(), resets);
        let dir = tempfile::tempdir().unwrap();
        let req = s.request(dir.path());
        let looked = mdm_engine::probe(req.url.clone(), HeaderMap::new(), &s.opts()).await;
        let looked = looked.unwrap_or_else(|e| panic!("resets {resets}, the look: {e}"));
        assert_eq!(looked.size, Some(all.len() as u64));
        let out = Download::start(req, s.opts())
            .wait()
            .await
            .unwrap_or_else(|e| panic!("resets {resets}: {e}"));
        assert!(std::fs::read(&out.path).unwrap() == all, "content mismatch");
        s.asked_as_itself();
    }
}

/// A resume connects so at once, as MDM and not as a browser.
#[tokio::test]
async fn a_resume_keeps_the_older_suites_and_mdms_name() {
    let all = data(12 << 20);
    let s = server(all.clone(), true);
    let dir = tempfile::tempdir().unwrap();
    let dl = Download::start(s.request(dir.path()), s.opts());
    let started = async {
        while dl.snapshot().downloaded < 1 << 20 {
            // sleep-ok: the pause between looks at the download's progress, under a deadline.
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), started)
        .await
        .expect("the download starts");
    dl.cancel();
    assert!(matches!(dl.wait().await, Err(Error::Cancelled)));
    let state = mdm_engine::state::state_path(&dir.path().join("setup.exe"));
    s.heads.lock().unwrap().clear();
    let out = Download::resume(state, HeaderMap::new(), s.opts())
        .unwrap()
        .wait()
        .await
        .unwrap();
    assert!(std::fs::read(&out.path).unwrap() == all, "content mismatch");
    s.asked_as_itself();
}

/// The certificate is checked all the same: a server nobody vouches for gives nothing.
#[tokio::test]
async fn an_unknown_certificate_is_still_refused() {
    let s = server(data(1 << 20), true);
    let dir = tempfile::tempdir().unwrap();
    let opts = Options {
        extra_roots: Vec::new(),
        ..s.opts()
    };
    let end = Download::start(s.request(dir.path()), opts).wait().await;
    assert!(end.is_err());
    assert!(s.heads.lock().unwrap().is_empty(), "no request was sent");
}
