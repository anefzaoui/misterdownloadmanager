//! The monitor: a second MDM process (`--crash-monitor`) that waits beside the app. When the app
//! crashes, panics or freezes, it asks; the monitor writes the minidump of every thread from
//! outside (a crashed process can't be trusted to do it), and hands the report window an event.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::protocol::{Kind, Notes};

/// What the monitor saw, for the report window.
#[derive(Debug)]
pub enum Event {
    /// A dump was written: a crash, a panic or a freeze (the notes say which).
    Dump {
        path: PathBuf,
        kind: Kind,
        notes: Notes,
    },
    /// A dump was asked for but couldn't be written.
    DumpFailed {
        kind: Kind,
        notes: Notes,
        error: String,
    },
    /// The window answers again after a freeze.
    Recovered,
    /// The socket couldn't be opened: the app can never connect, so stop waiting for it.
    ServeFailed(String),
    /// The app is gone: `clean` when it closed normally.
    Gone { clean: bool, notes: Notes },
}

/// The socket the app and its monitor meet on, unique per app process.
pub fn socket_path(app_pid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("mdm-crash-{app_pid}.sock"))
}

/// The folder reports are kept in.
pub fn crashes_dir(data: &Path) -> PathBuf {
    data.join("crashes")
}

/// A new report's file stem: when, and what (`2026-11-01_04-12-09-freeze`).
pub fn stem(kind: Kind) -> String {
    format!(
        "{}-{}",
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"),
        kind.word()
    )
}

/// How long an app that lived through its dump (a freeze, a panic off the window thread) has to
/// connect again where the server closed the connection the dump was asked over. It does so
/// at once ([`crate::client::Reporter::after_dump`]); one that hasn't by then crashed, and is gone.
const BACK_WITHIN: Duration = Duration::from_secs(30);

struct Handler {
    dir: PathBuf,
    notes: Arc<Mutex<Notes>>,
    events: Mutex<Sender<Event>>,
    /// The app has said something: a connection gone before that was no app leaving.
    heard: AtomicBool,
    /// Set where the server closes a connection once it has written the dump asked over it
    /// (minidumper's does; `loopback`'s keeps it): that closing is the server's, not the app
    /// leaving (#3407).
    back: Option<Arc<Back>>,
}

/// The app's next connection, awaited after a dump where the server closed the one it had.
#[derive(Default)]
struct Back {
    /// A dump was just written: the connection that closes next is the one the server closes.
    dumped: AtomicBool,
    /// Since when the app's next connection is awaited.
    since: Mutex<Option<Instant>>,
}

impl Back {
    fn await_from(&self, when: Option<Instant>) {
        *self.since.lock().unwrap_or_else(|e| e.into_inner()) = when;
    }

    /// Awaited for longer than `limit`?
    fn overdue(&self, limit: Duration) -> bool {
        self.since
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some_and(|since| since.elapsed() >= limit)
    }
}

impl Handler {
    fn send(&self, e: Event) {
        if let Ok(tx) = self.events.lock() {
            let _ = tx.send(e);
        }
    }

    fn notes(&self) -> Notes {
        self.notes.lock().map(|n| n.clone()).unwrap_or_default()
    }
}

impl minidumper::ServerHandler for Handler {
    fn create_minidump_file(&self) -> Result<(std::fs::File, PathBuf), std::io::Error> {
        std::fs::create_dir_all(&self.dir)?;
        let kind = self.notes().dump_kind();
        let path = self.dir.join(format!("{}.dmp", stem(kind)));
        let file = std::fs::File::create(&path)?;
        Ok((file, path))
    }

    fn on_minidump_created(
        &self,
        result: Result<minidumper::MinidumpBinary, minidumper::Error>,
    ) -> minidumper::LoopAction {
        let notes = self.notes();
        let kind = notes.dump_kind();
        if let Ok(mut n) = self.notes.lock() {
            n.dump_done();
        }
        if let Some(back) = &self.back {
            back.dumped.store(true, Ordering::Release);
        }
        match result {
            Ok(mut bin) => {
                use std::io::Write;
                let _ = bin.file.flush();
                tracing::info!(
                    "crash monitor: {} dump at {}",
                    kind.word(),
                    bin.path.display()
                );
                self.send(Event::Dump {
                    path: bin.path,
                    kind,
                    notes,
                });
            }
            Err(e) => {
                tracing::error!("crash monitor: the dump failed: {e:#}");
                self.send(Event::DumpFailed {
                    kind,
                    notes,
                    error: format!("{e:#}"),
                });
            }
        }
        // A frozen app lives on (it may recover); a crashed one disconnects by itself. The lines
        // it sent were this dump's: a later report reads the file again.
        if let Ok(mut n) = self.notes.lock() {
            n.panic = None;
            n.log.clear();
        }
        minidumper::LoopAction::Continue
    }

    fn on_message(&self, kind: u32, buffer: Vec<u8>) {
        self.heard.store(true, Ordering::Release);
        let recovered = kind == crate::protocol::kind::RECOVERED;
        if let Ok(mut n) = self.notes.lock() {
            n.take(kind, &buffer);
            if kind == crate::protocol::kind::LOG {
                tracing::info!(
                    "crash monitor: the app sent its last {} log lines",
                    n.log.len()
                );
            }
        }
        if recovered {
            self.send(Event::Recovered);
        }
    }

    fn on_client_connected(&self, _num_clients: usize) -> minidumper::LoopAction {
        // The app is back after its dump (or this is its first connection).
        if let Some(back) = &self.back {
            back.dumped.store(false, Ordering::Release);
            back.await_from(None);
        }
        minidumper::LoopAction::Continue
    }

    fn on_client_disconnected(&self, num_clients: usize) -> minidumper::LoopAction {
        // The server closed the connection it wrote a dump for. A frozen app lives on, and so
        // does one whose panic was on another thread than the window's: it connects again, and
        // its recovery, a later crash and its clean close come over that connection. Taking
        // this for the app leaving ended the watch with the first dump the app lived through
        // (#3407). An app that crashed doesn't come back: `serve` sees that.
        if let Some(back) = &self.back
            && num_clients == 0
            && back.dumped.swap(false, Ordering::AcqRel)
        {
            back.await_from(Some(Instant::now()));
            return minidumper::LoopAction::Continue;
        }
        // A connection that went before saying anything is a try that didn't finish, not the
        // app leaving: on macOS a connection is a socket, then a Mach port, and a try that came
        // between the two (the monitor still starting) leaves a socket that closes at once. The
        // app's next try connects; leaving here would leave it no one to connect to. (An app
        // that died before it said anything is seen gone by the monitor's watch on it.)
        if num_clients == 0 && !self.heard.load(Ordering::Acquire) {
            tracing::info!("crash monitor: a connection went before it said anything");
            return minidumper::LoopAction::Continue;
        }
        if num_clients == 0 {
            let notes = self.notes();
            self.send(Event::Gone {
                clean: notes.clean,
                notes,
            });
            minidumper::LoopAction::Exit
        } else {
            minidumper::LoopAction::Continue
        }
    }
}

/// Serve the app's socket until it disconnects, sending what happens to `events`. Blocks: run it
/// on a thread of its own. `parent`: the app's process. Where Windows has no Unix domain sockets
/// (Windows 7 and 8.x, Windows 10 before 1803: #2649), the app is served on 127.0.0.1 instead
/// (`loopback`), with the same messages.
pub fn serve(socket: &Path, data: &Path, parent: u32, events: Sender<Event>) -> Result<(), String> {
    serve_for(socket, data, parent, events, BACK_WITHIN)
}

/// [`serve`], an app that lived through its dump given `back_within` to connect again.
fn serve_for(
    socket: &Path,
    data: &Path,
    parent: u32,
    events: Sender<Event>,
    back_within: Duration,
) -> Result<(), String> {
    let notes = Arc::new(Mutex::new(Notes::default()));
    let gone = events.clone();
    let mut handler = Handler {
        dir: crashes_dir(data),
        notes: notes.clone(),
        events: Mutex::new(events),
        heard: AtomicBool::new(false),
        back: None,
    };
    #[cfg(windows)]
    if crate::loopback::forced() {
        return crate::loopback::serve(socket, Some(parent), Box::new(handler));
    }
    #[cfg(not(windows))]
    let _ = parent;
    // A socket file left by an earlier run of the same pid would refuse the new one.
    let _ = std::fs::remove_file(socket);
    let mut server = match minidumper::Server::with_name(minidumper::SocketName::Path(socket)) {
        Ok(server) => server,
        #[cfg(windows)]
        Err(e) if crate::loopback::unsupported(&e) => {
            return crate::loopback::serve(socket, Some(parent), Box::new(handler));
        }
        Err(e) => return Err(e.to_string()),
    };
    let back = Arc::new(Back::default());
    let shutdown = Arc::new(AtomicBool::new(false));
    let served = Arc::new(AtomicBool::new(false));
    // An app that doesn't connect again after its dump has crashed (the dump was the crash's):
    // the server closed its connection before the app went, so this is where its leaving is
    // seen.
    let watch = {
        let (back, shutdown, served) = (back.clone(), shutdown.clone(), served.clone());
        std::thread::Builder::new()
            .name("crash monitor watch".into())
            .spawn(move || {
                while !served.load(Ordering::Acquire) {
                    if back.overdue(back_within) {
                        let notes = notes.lock().map(|n| n.clone()).unwrap_or_default();
                        let _ = gone.send(Event::Gone {
                            clean: notes.clean,
                            notes,
                        });
                        shutdown.store(true, Ordering::Release);
                        return;
                    }
                    std::thread::sleep(WATCH_EVERY.min(back_within));
                }
            })
    };
    match watch {
        Ok(_) => handler.back = Some(back),
        // Without the watch nothing would see a crashed app go: the monitor leaves with the
        // dump's connection, as it did before.
        Err(e) => tracing::warn!("crash monitor: no thread to wait for the app after a dump ({e})"),
    }
    let result = server
        .run(Box::new(handler), &shutdown, None)
        .map_err(|e| e.to_string());
    served.store(true, Ordering::Release);
    let _ = std::fs::remove_file(socket);
    result
}

/// How often the wait for an app's next connection is looked at.
const WATCH_EVERY: Duration = Duration::from_millis(250);

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// The connection minidumper's server closes after a dump is not the app leaving (#3407):
    /// the watch goes on, the app's next connection is awaited, and its closing is the one
    /// that ends it. (The dump's closing was taken for the app's, and the monitor left.)
    #[test]
    fn the_connection_closed_after_a_dump_is_not_the_app_leaving() {
        use minidumper::{LoopAction, ServerHandler};
        let (tx, rx) = std::sync::mpsc::channel();
        let back = Arc::new(Back::default());
        let handler = Handler {
            dir: PathBuf::new(),
            notes: Arc::default(),
            events: Mutex::new(tx),
            heard: AtomicBool::new(false),
            back: Some(back.clone()),
        };
        assert!(handler.on_client_connected(1) == LoopAction::Continue);
        handler.on_message(crate::protocol::kind::FREEZE, b"{}".to_vec());
        let dumped = handler.on_minidump_created(Err(minidumper::Error::ProtocolError("test")));
        assert!(dumped == LoopAction::Continue);
        assert!(matches!(rx.try_recv(), Ok(Event::DumpFailed { .. })));
        // The server closes the dump's connection: the app is awaited, not gone.
        assert!(handler.on_client_disconnected(0) == LoopAction::Continue);
        assert!(
            rx.try_recv().is_err(),
            "the dump's closing was taken for the app's"
        );
        assert!(
            back.overdue(Duration::ZERO),
            "the app's next connection isn't awaited"
        );
        // It connects again: nothing is awaited, and its own closing ends the watch.
        assert!(handler.on_client_connected(1) == LoopAction::Continue);
        assert!(!back.overdue(Duration::ZERO));
        assert!(handler.on_client_disconnected(0) == LoopAction::Exit);
        assert!(matches!(
            rx.try_recv(),
            Ok(Event::Gone { clean: false, .. })
        ));
    }

    /// A connection that goes before it says anything (a try caught halfway, as on macOS while
    /// the monitor starts) doesn't end the monitor: the app's next connection is served, and its
    /// leaving is the one that ends it.
    #[test]
    fn a_connection_gone_before_it_said_anything_is_not_the_app_leaving() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("half.sock");
        let data = dir.path().to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        let served = {
            let socket = socket.clone();
            std::thread::spawn(move || serve(&socket, &data, std::process::id(), tx))
        };
        let connect = || {
            let limit = Instant::now() + Duration::from_secs(10);
            loop {
                match minidumper::Client::with_name(minidumper::SocketName::Path(&socket)) {
                    Ok(c) => return c,
                    Err(e) if Instant::now() > limit => panic!("the monitor never listened: {e}"),
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        };
        // A connection that says nothing and goes; the monitor has seen it go once it answers
        // the next connection's ping.
        drop(connect());
        let app = connect();
        app.ping().expect("the monitor still answers");
        assert!(
            rx.try_recv().is_err(),
            "the monitor took the silent connection for the app"
        );
        app.send_message(crate::protocol::kind::CLEAN, b"null")
            .unwrap();
        app.ping().unwrap();
        drop(app);
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Event::Gone { clean, .. }) => assert!(clean, "the app's clean exit was lost"),
            other => panic!("the app's leaving wasn't seen: {other:?}"),
        }
        served.join().unwrap().unwrap();
    }
}
