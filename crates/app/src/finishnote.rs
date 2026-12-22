//! A finished download told by a small strip in the corner of the screen instead of the
//! Download complete window (Options → Downloads → "When a download finishes": "Show a
//! notification in the corner"): the file's name, its size and the folder it was saved in. It
//! goes away by itself after a few seconds ([`crate::finish::Linger`]), stays while the pointer
//! is over it, and a click on it opens the folder. No buttons, and never the keyboard's focus.
//!
//! There is one strip at most: a download that finishes while it shows (or while it waits for a
//! full-screen app to end, hold.rs) joins it, which then sums them up as a batch's Downloads
//! complete does ([`crate::dialogs::GroupDone`], #766), and stays its few seconds from then.
//!
//! A borderless window of ours, as the drop target and mini mode are, never activated
//! ([`crate::chrome::PopupLook::Quiet`]). Windows, macOS and Linux's X11 (XWayland too, MDM's
//! default in a Wayland session) show it. Not Linux's native Wayland ([`available`]).

use std::time::Instant;

use egui::{Pos2, Rect, ViewportId, vec2};

use crate::dialogs::{Complete, GroupDone};
use crate::finish::{Linger, Settled, Shown};
use crate::model::Item;
use crate::winui;

/// Its size: the file's icon and three lines.
const SIZE: egui::Vec2 = vec2(340.0, 72.0);
/// Its window's name to the system: an id, not shown and not translated, unlike any other
/// window's title (Windows finds the window by it). Screen readers get [`name`].
const TITLE: &str = "misterdownloadmanager notification";
/// Where its text starts and ends.
const TEXT: (f32, f32) = (56.0, 328.0);

fn viewport() -> ViewportId {
    ViewportId::from_hash_of("finish-note")
}

/// Whether this session can show the strip. Native Wayland (MDM_WAYLAND=1, View → Window system
/// → Wayland) can't: no program may place a window of its own there or keep it from the
/// keyboard's focus, and the layer-shell protocol that could isn't in the window library (winit
/// 0.30). The strip would open in the middle of the user's work and take their typing, the
/// opposite of quiet; so Options doesn't offer it there, and with it chosen (under X11 before)
/// finished downloads only change their status in the list.
pub fn available() -> bool {
    // Not in a unit test, which runs in whatever session it was started in.
    #[cfg(all(target_os = "linux", not(test)))]
    {
        !crate::unix::on_wayland()
    }
    #[cfg(any(not(target_os = "linux"), test))]
    {
        true
    }
}

/// What the strip tells.
enum Told {
    One(Box<Complete>),
    /// Several, and whether the finished ones are all in one folder.
    Several(GroupDone, bool),
}

/// The strip, while it shows or waits to.
pub struct Note {
    /// The downloads it tells of, the newest first (a click opens that one's folder).
    finished: Vec<u64>,
    failed: Vec<u64>,
    told: Told,
    linger: Linger,
    /// Where it opened (screen, points at this zoom): it stays there while it shows.
    at: Option<(Pos2, f32)>,
}

/// What became of the strip in a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Open,
    /// Clicked: the folder opens, and the strip goes.
    Folder,
    /// Its time is over, or the system closed it.
    Closed,
}

impl Note {
    /// `finished` and `failed` (downloads of `items`, in the order they came) told, together
    /// with those `before` still tells. None when none of them is in the list any more.
    pub fn new(
        before: Option<Note>,
        finished: &[u64],
        failed: &[u64],
        items: &[Item],
    ) -> Option<Note> {
        let (mut done, mut bad, at) =
            before.map_or_else(Default::default, |n| (n.finished, n.failed, n.at));
        let listed = |id: &u64| items.iter().any(|i| i.id == *id);
        for id in finished.iter().chain(failed) {
            done.retain(|d| d != id);
            bad.retain(|d| d != id);
        }
        done.splice(0..0, finished.iter().rev().copied());
        bad.splice(0..0, failed.iter().rev().copied());
        done.retain(listed);
        bad.retain(listed);
        if done.is_empty() && bad.is_empty() {
            return None;
        }
        let settled = Settled {
            group: 0,
            finished: done.clone(),
            failed: bad.clone(),
        };
        let told = match crate::finish::shown(settled) {
            Shown::One(id) => Told::One(Box::new(Complete::of(items.iter().find(|i| i.id == id)?))),
            Shown::Summary(s) => {
                let g = GroupDone::new(0, &s.finished, &s.failed, items);
                let one_folder = items
                    .iter()
                    .filter(|i| s.finished.contains(&i.id))
                    .all(|i| i.dest.parent() == Some(g.folder.as_path()));
                Told::Several(g, one_folder)
            }
        };
        Some(Note {
            finished: done,
            failed: bad,
            told,
            linger: Linger::default(),
            at,
        })
    }

    /// The file a click shows in its folder, as the list has it now (moved or renamed
    /// meanwhile), and whether it was dragged away to a place MDM couldn't learn (#869).
    pub fn file(&self, items: &[Item]) -> (std::path::PathBuf, bool) {
        let newest = self.finished.first().or(self.failed.first());
        if let Some(i) = newest.and_then(|id| items.iter().find(|i| i.id == *id)) {
            return (i.dest.clone(), i.moved_away);
        }
        match &self.told {
            Told::One(c) => (c.path.clone(), c.moved_away),
            Told::Several(g, _) => (g.file.clone(), false),
        }
    }

    /// Whether its window is on the screen (as `traypanel::Panel::up`): until then the main
    /// window's pass is asked for, which a hidden main window runs only when asked.
    pub fn up(&self, ctx: &egui::Context) -> bool {
        ctx.input(|i| {
            i.raw
                .viewports
                .get(&viewport())
                .and_then(|v| v.visible())
                .unwrap_or(false)
        })
    }

    /// Its lines: the first (the file's name, or how many finished), what the second says after
    /// "Download complete" or in its place, and the folder.
    fn lines(&self) -> [String; 3] {
        match &self.told {
            Told::One(c) => [
                c.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                crate::i18n::ltr(&crate::model::size(c.size)),
                folder_line(c.path.parent()),
            ],
            Told::Several(g, one_folder) => [
                g.counts().0,
                if g.finished > 0 {
                    g.size_line()
                } else {
                    String::new()
                },
                if *one_folder {
                    folder_line(Some(&g.folder))
                } else {
                    // i18n: the corner notification of several finished downloads, where one download's folder would be: they were saved in different folders
                    crate::i18n::t("In several folders").to_owned()
                },
            ],
        }
    }

    /// All of it as one text, for a screen reader.
    fn spoken(&self) -> String {
        let [first, second, folder] = self.lines();
        let mut parts = vec![first];
        match &self.told {
            Told::One(c) => {
                parts.push(crate::i18n::t("Download complete").to_owned());
                parts.push(second);
                parts.extend(c.warning.clone());
                parts.extend(c.notices.iter().cloned());
            }
            Told::Several(g, _) => {
                parts.extend(g.counts().1);
                parts.push(second);
            }
        }
        parts.push(folder);
        parts.retain(|p| !p.is_empty());
        parts.join("\n")
    }

    /// Show the strip in this pass, `now`.
    pub fn show(&mut self, ctx: &egui::Context, now: Instant) -> Event {
        let vid = viewport();
        // Its time starts once its window may be made (#3345: a graphics card held up).
        if !crate::renderer::window_may_open(ctx, vid) {
            return Event::Open;
        }
        let zoom = ctx.zoom_factor();
        let at = match self.at {
            Some((at, z)) if z == zoom => at,
            _ => {
                let at = crate::dialogs::corner_place(ctx, SIZE);
                self.at = Some((at, zoom));
                at
            }
        };
        let builder = crate::chrome::popup_viewport(TITLE)
            // Shown without taking the focus from the program being typed in.
            .with_active(false)
            .with_position(at)
            .with_inner_size(SIZE);
        #[cfg(target_os = "linux")]
        let builder = crate::unix::note_window(builder);
        let mut styled = false;
        let mut event = Event::Open;
        let mut over = false;
        ctx.show_viewport_immediate(vid, builder, |ui, _| {
            styled = crate::chrome::style_popup(TITLE, crate::chrome::PopupLook::Quiet);
            winui::name_window(ui, crate::i18n::t("Download complete"));
            let o = ui.max_rect().min;
            let _surface = winui::Surface::enter(o.x, o.x + SIZE.x);
            let strip = Rect::from_min_size(o, SIZE);
            let click = ui.interact(
                strip,
                ui.scope_id().with("finish-note"),
                winui::pointer_only(),
            );
            click.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, crate::i18n::t("Open folder"))
            });
            over = click.contains_pointer();
            if over {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            self.draw(ui, o, over);
            // Spoken as it comes: it never has the focus a screen reader follows.
            winui::readable_live(ui, strip, "finish-note", &self.spoken());
            if click.clicked() {
                event = Event::Folder;
            } else if crate::dialogs::close_requested(ui) {
                event = Event::Closed;
            }
        });
        if styled {
            // In screen pixels: winit reads the builder's points at the primary screen's scale
            // (#1311), and the strip goes to the main window's screen.
            #[cfg(windows)]
            if !crate::offscreen() {
                let px = (at.to_vec2() * ctx.pixels_per_point()).round();
                crate::win32::move_window(TITLE, px.x as i32, px.y as i32);
            }
            crate::chrome::show_popup(ctx, vid);
        }
        if event == Event::Open {
            match self.linger.left(now, over) {
                Some(left) => ctx.request_repaint_after(left),
                None => event = Event::Closed,
            }
        }
        event
    }

    fn draw(&self, ui: &egui::Ui, o: Pos2, over: bool) {
        use crate::fileicons::Kind;
        let p = ui.painter().clone();
        crate::chrome::floating_frame(&p, Rect::from_min_size(o, SIZE), over);
        let [first, second, folder] = self.lines();
        let icon = match &self.told {
            Told::One(_) => Kind::File(&first),
            Told::Several(..) => Kind::FolderOpen,
        };
        crate::fileicons::paint_at(ui, &p, icon, o + vec2(12.0, 20.0), 32.0);
        let (x, right) = (o.x + TEXT.0, o.x + TEXT.1);
        let (y1, y2, y3) = (o.y + 23.0, o.y + 41.0, o.y + 58.0);
        let bold = winui::tahoma_bold();
        let gap = |x: f32, y: f32| {
            let dot = winui::separator_dot(&p, x + 6.0, y, winui::MUTED());
            x + 6.0 + dot.width() + 5.0
        };
        match &self.told {
            Told::One(c) => {
                let name = winui::ellipsize_middle(&p, &bold, &first, right - x);
                winui::text_font(&p, bold, x, y1, &name, winui::TEXT());
                // What didn't go as it should, in place of the size (the list has that).
                if let Some(warning) = &c.warning {
                    let mark = crate::icons::Mark::Warn;
                    let x = winui::note_mark(ui, &p, x, y2, Some(mark));
                    winui::text_fit(&p, x, y2, warning, mark.ink(), right);
                } else if !c.notices.is_empty() {
                    winui::text_fit(&p, x, y2, &c.notices.join(" "), winui::ERROR(), right);
                } else {
                    // The size keeps its room, a long translation gives way.
                    let room = winui::text_width(&p, &second) + 14.0;
                    let done = crate::i18n::t("Download complete");
                    let (rc, _) = winui::text_fit(&p, x, y2, done, winui::TEXT(), right - room);
                    winui::text(&p, gap(x + rc.width(), y2), y2, &second, winui::TEXT());
                }
            }
            Told::Several(g, _) => {
                let first = winui::ellipsize_middle(&p, &bold, &first, right - x);
                winui::text_font(&p, bold, x, y1, &first, winui::TEXT());
                let (rc, _) = winui::text_fit(&p, x, y2, &second, winui::TEXT(), right);
                // After the size, where a long translation has the room.
                if let Some(failed) = g.counts().1 {
                    let x = if second.is_empty() {
                        x
                    } else {
                        gap(x + rc.width(), y2)
                    };
                    winui::text_fit(&p, x, y2, &failed, winui::ERROR(), right);
                }
            }
        }
        let folder = winui::ellipsize_middle(&p, &winui::tahoma(), &folder, right - x);
        winui::text(&p, x, y3, &folder, winui::MUTED());
    }
}

/// The folder as the dialogs write it (under the user's own folder: relative to it).
fn folder_line(folder: Option<&std::path::Path>) -> String {
    folder.map(crate::dialogs::display_path).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Category, Status};

    fn item(id: u64, folder: &str, size: u64) -> Item {
        let mut i = Item::new(
            id,
            "https://x.example/a.iso".parse().unwrap(),
            std::path::PathBuf::from(folder).join(format!("file{id}.iso")),
            Category::General,
        );
        (i.size, i.downloaded, i.status) = (Some(size), size, Status::Complete);
        i
    }

    #[test]
    fn one_download_says_its_name_its_size_and_its_folder() {
        let items = [item(1, "dl", 3 << 20)];
        let n = Note::new(None, &[1], &[], &items).unwrap();
        let [name, size, folder] = n.lines();
        assert_eq!(name, "file1.iso");
        assert!(size.contains("3.0") && size.contains("MB"), "{size}");
        assert_eq!(folder, "dl");
        let said = n.spoken();
        for part in ["file1.iso", "Download complete", "MB", "dl"] {
            assert!(said.contains(part), "{part} in {said}");
        }
        assert_eq!(n.file(&items).0, items[0].dest);
    }

    /// Downloads that finish close together share the one strip, summed up as a batch's
    /// summary is, and a click opens the newest one's folder.
    #[test]
    fn those_that_finish_meanwhile_join_the_strip() {
        let mut items = vec![item(1, "a", 1 << 20), item(2, "a", 1 << 20)];
        items.push(item(3, "b", 2 << 20));
        let n = Note::new(None, &[1], &[], &items);
        let n = Note::new(n, &[2], &[], &items).unwrap();
        let [count, all, folder] = n.lines();
        assert_eq!(count, "2 downloads finished");
        assert!(all.contains("2.0"), "{all}");
        assert_eq!(folder, "a");
        let n = Note::new(Some(n), &[3], &[], &items).unwrap();
        assert_eq!(n.lines()[0], "3 downloads finished");
        assert_eq!(n.lines()[2], "In several folders");
        assert_eq!(n.file(&items).0, items[2].dest);
        // The same one again (downloaded anew): counted once.
        let n = Note::new(Some(n), &[1], &[], &items).unwrap();
        assert_eq!(n.lines()[0], "3 downloads finished");
        assert_eq!(n.file(&items).0, items[0].dest);
        // Moved meanwhile: where the list has it now.
        items[0].dest = std::path::PathBuf::from("c").join("file1.iso");
        assert_eq!(n.file(&items).0, items[0].dest);
        // A batch with a failure joins too.
        items.push(item(4, "a", 1));
        items[3].status = Status::Error;
        let n = Note::new(Some(n), &[], &[4], &items).unwrap();
        assert!(n.spoken().contains("1 failed"), "{}", n.spoken());
    }

    #[test]
    fn nothing_is_said_of_downloads_gone_from_the_list() {
        assert!(Note::new(None, &[9], &[], &[]).is_none());
        let items = [item(1, "a", 1)];
        let n = Note::new(None, &[1], &[], &items);
        assert!(Note::new(n, &[9], &[], &[]).is_none());
    }
}
