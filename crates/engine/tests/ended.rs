//! `Download::ended` returns when the download ends, whichever way, and leaves the outcome to
//! `wait`: a caller drawing progress on a clock (the command line) doesn't wait for its next tick.

use std::time::Duration;

use mdm_engine::download::State;
use mdm_engine::{Destination, Download, Error, Options, Request};
use mdm_labserver::{Config, Faults, LabServer};

const SOON: Duration = Duration::from_secs(20);

async fn start(faults: &str, path: &str, dir: &tempfile::TempDir) -> (LabServer, Download) {
    let s = LabServer::start(Config {
        faults: Faults::parse(faults).unwrap(),
        ..Config::default()
    })
    .await
    .unwrap();
    let req = Request {
        url: s.url(path).parse().unwrap(),
        headers: Default::default(),
        dest: Destination::Dir(dir.path().to_owned()),
    };
    let dl = Download::start(req, Options::default());
    (s, dl)
}

#[tokio::test]
async fn a_finished_download_is_seen_at_once_and_keeps_its_outcome() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut dl) = start("", "/gen/64K/small.bin", &dir).await;
    // Dropped before the end, as in a `select!` whose clock ticks first: nothing is lost.
    let _ = tokio::time::timeout(Duration::ZERO, dl.ended()).await;
    tokio::time::timeout(SOON, dl.ended()).await.expect("ends");
    // Asked again: the same end, no second wait.
    tokio::time::timeout(SOON, dl.ended()).await.expect("ended");
    assert_eq!(dl.snapshot().state, State::Done);
    assert_eq!(dl.wait().await.unwrap().size, 64 * 1024);
}

#[tokio::test]
async fn a_stopped_download_ends_too() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut dl) = start("rate=20K", "/gen/5M/slow.bin", &dir).await;
    assert!(
        tokio::time::timeout(Duration::from_millis(300), dl.ended())
            .await
            .is_err(),
        "still running"
    );
    dl.cancel();
    tokio::time::timeout(SOON, dl.ended()).await.expect("ends");
    assert!(matches!(dl.wait().await, Err(Error::Cancelled)));
}
