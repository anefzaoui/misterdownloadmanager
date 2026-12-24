//! Locate file... (#3474), from what the person does: the pick, what the list says after it.

use super::*;
use std::time::{Duration, Instant};

fn done(id: u64, dest: PathBuf, size: u64) -> Item {
    let name = dest.file_name().unwrap().to_string_lossy().into_owned();
    let url = format!("http://127.0.0.1:9/{id}/{name}").parse().unwrap();
    let mut i = Item::new(id, url, dest, Category::General);
    i.status = Status::Complete;
    i.size = Some(size);
    i.downloaded = size;
    i
}

fn app(items: Vec<Item>) -> TestApp {
    let loaded = store::Loaded {
        next_id: 1000,
        items,
        columns: None,
        settings: Settings::default(),
        queues: Vec::new(),
    };
    TestApp::new(TestRuntime::idle(), loaded, crate::Start::Shown)
}

fn write(p: &Path, size: usize) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, vec![b'x'; size]).unwrap();
}

/// Wait for `until` of `app`, polled as its frames do.
fn wait(app: &mut App, what: &str, until: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !until(app) {
        assert!(Instant::now() < deadline, "no {what} in 60 s");
        let ctx = app.ui_ctx.clone();
        app.poll_locate(&ctx);
        // sleep-ok: the poll interval of a look at the disk.
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Locate file on `ids`, answered with `picked`, until the look has been answered.
fn locate(app: &mut App, ids: &[u64], picked: &Path) {
    app.notice = None;
    app.look_for(ids, picked.to_owned());
    let answer = app.locate.found.1.recv_timeout(Duration::from_secs(60));
    app.located(answer.expect("the look answers"));
}

fn dest(app: &App, id: u64) -> PathBuf {
    app.items.iter().find(|i| i.id == id).unwrap().dest.clone()
}

fn said(app: &App) -> String {
    let plain = |c: &char| !matches!(*c, '\u{2066}'..='\u{2069}');
    app.notice
        .as_ref()
        .map_or(String::new(), |(_, t)| t.chars().filter(plain).collect())
}

/// The rows' Status cells, once every finished file was looked at.
fn statuses(app: &mut App) -> Vec<String> {
    let ctx = app.ui_ctx.clone();
    let order = app.list_order();
    app.check_visible_missing(&order, 0..order.len(), &ctx);
    let paths: Vec<PathBuf> = (app.items.iter())
        .filter(|i| i.status == Status::Complete && !i.moved_away)
        .map(|i| i.dest.clone())
        .collect();
    wait(app, "look at the files", |a| {
        paths.iter().all(|p| a.missing.cached(p).is_some())
    });
    let (_, rows) = app.list_rows();
    rows.iter().map(|r| r.cells[list::STATUS].clone()).collect()
}

fn menu_has(app: &App, id: u64) -> bool {
    app.item_entries(Some(id))
        .into_iter()
        .any(|e| matches!(e, MenuEntry::Item(_, Cmd::Locate, true, _)))
}

/// A deleted file's row says Missing, one on an unplugged drive Complete; Locate file is there
/// for both, and for no other.
#[test]
fn the_status_says_missing_and_the_menu_offers_locate() {
    let dir = tempfile::tempdir().unwrap();
    let here = dir.path().join("here.zip");
    write(&here, 4);
    let unplugged = dir.path().join("drive").join("away.zip");
    let mut running = done(4, dir.path().join("half.zip"), 4);
    running.status = Status::Stopped;
    let mut app = app(vec![
        done(1, here, 4),
        done(2, dir.path().join("gone.zip"), 4),
        done(3, unplugged, 4),
        running,
    ]);
    assert!(!menu_has(&app, 2), "never looked at");
    let words = statuses(&mut app);
    assert_eq!(words[..3], ["Complete", "Missing", "Complete"]);
    assert_eq!(
        [1, 2, 3, 4].map(|id| menu_has(&app, id)),
        [false, true, true, false]
    );
    // Dragged out where MDM couldn't learn (#869): it can be pointed at too.
    app.items[0].moved_away = true;
    assert!(menu_has(&app, 1));
}

/// The Status filter: only the missing ones, and all but them.
#[test]
fn the_filter_tells_missing_ones_apart() {
    let dir = tempfile::tempdir().unwrap();
    let here = dir.path().join("here.zip");
    write(&here, 4);
    let mut app = app(vec![
        done(1, here, 4),
        done(2, dir.path().join("gone.zip"), 4),
    ]);
    let ctx = app.ui_ctx.clone();
    app.list.filters[list::STATUS] = Some(list::Filter::Values(vec![list::MISSING]));
    // No row in view yet: the filter has the finished ones looked at itself.
    app.check_visible_missing(&[], 0..0, &ctx);
    wait(&mut app, "missing row", |a| a.shown_ids() == [2]);
    app.list.filters[list::STATUS] = Some(list::Filter::Values(vec!["Complete"]));
    assert_eq!(app.shown_ids(), [1]);
    app.list.filters[list::STATUS] = Some(list::Filter::Values(vec!["Complete", list::MISSING]));
    assert_eq!(app.shown_ids(), [1, 2]);
}

/// One file of a moved folder located: the others that moved with it are found, in its
/// subfolders too. One of another size, one still at its place and one elsewhere stay.
#[test]
fn the_others_of_the_folder_are_found_in_one_go() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (dir.path().join("Downloads"), dir.path().join("Old"));
    let kept = old.join("kept.zip");
    write(&kept, 4);
    write(&new.join("kept.zip"), 4);
    write(&new.join("a.zip"), 1);
    write(&new.join("b.zip"), 2);
    write(&new.join("Video").join("c.mkv"), 3);
    write(&new.join("d.zip"), 9);
    let elsewhere = dir.path().join("Other").join("e.zip");
    write(&new.join("e.zip"), 5);
    let mut app = app(vec![
        done(1, old.join("a.zip"), 1),
        done(2, old.join("b.zip"), 2),
        done(3, old.join("Video").join("c.mkv"), 3),
        done(4, old.join("d.zip"), 4),
        done(5, elsewhere.clone(), 5),
        done(6, kept.clone(), 4),
    ]);
    locate(&mut app, &[1], &new.join("a.zip"));
    assert_eq!(dest(&app, 1), new.join("a.zip"));
    assert_eq!(dest(&app, 2), new.join("b.zip"));
    assert_eq!(dest(&app, 3), new.join("Video").join("c.mkv"));
    assert_eq!(dest(&app, 4), old.join("d.zip"), "another size");
    assert_eq!(dest(&app, 5), elsewhere, "another folder");
    assert_eq!(dest(&app, 6), kept, "still there");
    assert_eq!(said(&app), "2 more downloads were found there too.");
    assert!(!app.locate.asking() && app.dirty);
    assert_eq!(app.missing.cached(&new.join("a.zip")), Some(false));
}

/// A whole folder moved into another, or a drive back under another letter: the last folders
/// both places share moved along.
#[test]
fn a_move_is_read_from_one_file() {
    let p = |s: &str| s.split('/').collect::<PathBuf>();
    let went = |a: &str, b: &str| roots(&p(a), &p(b));
    let some = |a: &str, b: &str| Some((p(a), p(b)));
    assert_eq!(went("dl/Video/a", "usb/Video/a"), some("dl", "usb"));
    assert_eq!(went("x/dl/a", "x/old/dl/a"), some("x", "x/old"));
    assert_eq!(went("dl/a", "dl/new/a"), some("dl", "dl/new"));
    // Only renamed: nothing else moved.
    assert_eq!(went("dl/a", "dl/b"), None);
}

/// A file of another size or type asks. No changes nothing; Yes takes it, with its size.
#[test]
fn a_file_unlike_the_saved_one_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("film.mkv");
    let other = dir.path().join("New").join("notes.txt");
    write(&other, 7);
    let mut app = app(vec![done(1, from.clone(), 5)]);
    locate(&mut app, &[1], &other);
    let text = app.locate.asks[0].prompt();
    assert!(text.contains("another type of file"), "{text}");
    assert!(text.contains("The download was"), "{text}");
    assert_eq!(dest(&app, 1), from, "nothing before the answer");

    let ctx = app.ui_ctx.clone();
    let press = |app: &mut App, key: Option<egui::Key>| {
        let events = key.map(|key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        });
        let input = egui::RawInput {
            events: events.into_iter().collect(),
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.show_locate(ui.ctx()));
        out.textures_delta.clear();
    };
    // Enter is No.
    press(&mut app, None);
    assert!(app.locate.asking(), "it waits for an answer");
    press(&mut app, Some(egui::Key::Enter));
    assert!(!app.locate.asking());
    assert_eq!(dest(&app, 1), from);

    // Yes, once the question is answered so.
    locate(&mut app, &[1], &other);
    let place = app.locate.asks.pop_front().unwrap().place;
    assert!(app.follow(&place));
    let i = &app.items[0];
    assert_eq!((i.dest.clone(), i.size), (other, Some(7)));
    assert_eq!(i.file_name, "notes.txt");
}

/// The same size and type under another name is the file: nothing is asked.
#[test]
fn a_renamed_file_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let now = dir.path().join("Holiday 2026.MKV");
    write(&now, 5);
    let mut app = app(vec![done(1, dir.path().join("film.mkv"), 5)]);
    locate(&mut app, &[1], &now);
    assert_eq!(dest(&app, 1), now);
    assert_eq!(app.items[0].file_name, "Holiday 2026.MKV");
    assert_eq!(said(&app), "");
}

/// What another download has already isn't taken, and a file back at its place needs nothing.
#[test]
fn another_downloads_file_and_one_that_is_back_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (gone, theirs) = (dir.path().join("a.zip"), dir.path().join("b.zip"));
    write(&theirs, 5);
    let mut app = app(vec![done(1, gone.clone(), 5), done(2, theirs.clone(), 5)]);
    locate(&mut app, &[1], &theirs);
    assert_eq!(dest(&app, 1), gone);
    assert_eq!(said(&app), "b.zip is another download's file already.");
    write(&gone, 5);
    let copy = dir.path().join("New").join("a.zip");
    write(&copy, 5);
    locate(&mut app, &[1], &copy);
    assert_eq!(dest(&app, 1), gone);
    assert_eq!(said(&app), "a.zip is back where it was saved.");
}

/// Several selected: the folder they are in now, each by its name and size.
#[test]
fn several_are_found_in_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let new = dir.path().join("New");
    write(&new.join("a.zip"), 1);
    write(&new.join("Music").join("b.mp3"), 2);
    write(&new.join("c.zip"), 9);
    let items = vec![
        done(1, dir.path().join("One").join("a.zip"), 1),
        done(2, dir.path().join("Two").join("Music").join("b.mp3"), 2),
        done(3, dir.path().join("c.zip"), 3),
    ];
    let mut app = app(items);
    locate(&mut app, &[1, 2, 3], &new);
    assert_eq!(dest(&app, 1), new.join("a.zip"));
    assert_eq!(dest(&app, 2), new.join("Music").join("b.mp3"));
    assert_eq!(dest(&app, 3), dir.path().join("c.zip"), "another size");
    assert!(
        said(&app).starts_with("Found 2 of 3 files."),
        "{}",
        said(&app)
    );
    assert!(!app.locate.asking(), "several are never asked about");
}

/// A download started again, or taken off the list, while the disk was looked at is left.
#[test]
fn a_download_that_changed_meanwhile_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let (from, now) = (
        dir.path().join("a.zip"),
        dir.path().join("New").join("a.zip"),
    );
    write(&now, 1);
    let mut app = app(vec![done(1, from.clone(), 1)]);
    app.look_for(&[1], now);
    app.items[0].status = Status::Stopped;
    let answer = app.locate.found.1.recv_timeout(Duration::from_secs(60));
    app.located(answer.unwrap());
    assert_eq!(dest(&app, 1), from);
}

/// A gallery's folder, picked itself or by the folder it is in: known by the files written
/// there. With some of them only, it asks; with none, it isn't there.
#[test]
fn a_folder_is_known_by_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let (from, new) = (dir.path().join("Cats"), dir.path().join("Pictures"));
    let mut item = done(1, from.clone(), 2);
    item.gallery = Some(Default::default());
    item.written_files = Some(vec![from.join("1.jpg"), from.join("2.jpg")]);
    let want = Want::of(&item);
    write(&new.join("Cats").join("1.jpg"), 1);
    let some = |have, of| {
        Seen::Other(Unlike {
            files: Some((have, of)),
            folder: true,
            ..Default::default()
        })
    };
    assert_eq!(want.near(&new), Some((new.join("Cats"), some(1, 2))));
    write(&new.join("Cats").join("2.jpg"), 1);
    assert_eq!(want.near(&new), Some((new.join("Cats"), Seen::Same)));
    assert_eq!(want.near(dir.path()), None);
    let mut app = app(vec![item]);
    locate(&mut app, &[1], &new.join("Cats"));
    assert_eq!(dest(&app, 1), new.join("Cats"));
    let files = app.items[0].written_files.clone().unwrap();
    assert_eq!(files[0], new.join("Cats").join("1.jpg"));
}

/// A debrid folder goes whole with Remove with files: one that holds others' files is never
/// taken without asking.
#[test]
fn a_folder_with_other_files_asks_when_it_would_be_deleted_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mixed = dir.path().join("Documents");
    let want = Want {
        id: 1,
        from: dir.path().join("Pack"),
        size: None,
        holds: Holds::Folder(vec!["1.bin".into()]),
        whole: true,
    };
    write(&mixed.join("1.bin"), 1);
    assert_eq!(want.at(&mixed), Seen::Same);
    write(&mixed.join("letter.txt"), 1);
    let Seen::Other(unlike) = want.at(&mixed) else {
        panic!("taken without asking");
    };
    assert!(unlike.mixed);
}

/// A torrent's folder: its kept .torrent says which files, in which sizes; its next check or
/// sharing works at the new place.
#[test]
fn a_torrent_follows_its_folder() {
    // A data folder of the tests' own, never the user's.
    let data = std::env::temp_dir().join(format!("mdm-locate-tests-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    mdm_ipc::set_data_dir(data);
    let hash = "5e1f0000000000000000000000000000000c3474";
    let mut torrent = b"d4:infod5:filesld6:lengthi3e4:pathl5:a.bineed6:lengthi4e4:pathl5:b.bineee\
        4:name3:set12:piece lengthi16384e6:pieces20:"
        .to_vec();
    torrent.extend([0u8; 20]);
    torrent.extend(b"ee");
    crate::torrents::save_torrent(hash, &torrent).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (from, new) = (
        dir.path().join("set"),
        dir.path().join("Shared").join("set"),
    );
    let mut item = done(1, from.clone(), 7);
    item.torrent = Some(
        serde_json::from_value(serde_json::json!({
            "hash": hash, "files": null, "folder": from,
        }))
        .unwrap(),
    );
    write(&new.join("a.bin"), 3);
    write(&new.join("b.bin"), 1);
    let mut app = app(vec![item]);
    locate(&mut app, &[1], &new);
    assert!(
        app.locate.asks[0].prompt().contains('1'),
        "one of its files"
    );
    app.locate.asks.clear();
    write(&new.join("b.bin"), 4);
    locate(&mut app, &[1], new.parent().unwrap());
    assert_eq!(dest(&app, 1), new);
    assert_eq!(app.items[0].torrent.as_ref().unwrap().folder, new);
    // As the list keeps it for the next start.
    let kept = serde_json::to_string(&app.items[0]).unwrap();
    let back: Item = serde_json::from_str(&kept).unwrap();
    assert_eq!(back.dest, new);
}
