//! A queue's downloads put in order in the main window's list (#2739): dragged to a line between
//! two others, or moved a place up or down with Alt+Up / Alt+Down and the right-click menu. The
//! Scheduler's Files in the queue tab moves them the same way (`scheduler::drop_marked`,
//! `move_marked`); here it is done at once, with no Apply.
//!
//! The list has to show the queue's own order for that: a queue is chosen under Queues and no
//! column sorts the list. Sorted, MDM says why and how to get the queue's order. A filter may
//! hide some of the queue's downloads: those keep their places (`queue::reorder_shown`).
//!
//! Not on a phone: there a finger's drag scrolls the list, and the Scheduler's arrows move files.

use std::collections::HashSet;

use egui::{Pos2, Rect, pos2, vec2};

use super::{App, View, phone};
use crate::{list, scheduler, winui};

/// A drag held in the list's first or last row in view scrolls it after this long (seconds), as
/// in the Scheduler's list, so a drag that only starts there doesn't.
const SCROLL_AFTER: f64 = 0.2;
/// Then a row each this long.
const SCROLL_EVERY: f64 = 0.1;
/// And each this long once the pointer is past the list's edge.
const SCROLL_FAST: f64 = 0.03;

/// Where dragged downloads are over the list, worked out anew each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct ListPlace {
    /// Let go here, they land before the row shown at this place (the row count: after the last).
    /// None on the row they were taken by: a click that slips a few pixels moves nothing.
    pub(super) slot: Option<usize>,
    /// Over a queue's list that a column sorts: nothing can land, and the tip says why.
    sorted: Option<usize>,
    /// When the list scrolls next, while the pointer is held at its top or bottom.
    scroll_at: Option<f64>,
}

/// The rows as drawn: the first one shown, how many fit whole, and how many there are.
#[derive(Clone, Copy, Debug)]
struct Page {
    first: usize,
    fits: usize,
    rows: usize,
}

impl Page {
    /// The line between two rows nearest to `y` (from the first row's top), among those in view.
    fn slot(self, y: f32, row_h: f32) -> usize {
        let line = (y / row_h).round().clamp(0.0, self.fits as f32) as usize;
        (self.first + line).min(self.rows)
    }

    /// The row under `y` (from the first row's top); none over the first row or under the last.
    fn row(self, y: f32, row_h: f32) -> Option<usize> {
        let row = self.first + (y >= 0.0).then_some((y / row_h) as usize)?;
        (row < self.rows).then_some(row)
    }

    /// Which way a pointer at `y` in a list `height` high scrolls it: in its first or last row,
    /// or past them, while there is more that way.
    fn scroll(self, y: f32, height: f32, row_h: f32) -> isize {
        if y < row_h && self.first > 0 {
            -1
        } else if y > height - row_h && self.first + self.fits < self.rows {
            1
        } else {
            0
        }
    }
}

/// Which of the rows `shown` are among `ids`.
fn marks(shown: &[u64], ids: &[u64]) -> Vec<bool> {
    let ids: HashSet<u64> = ids.iter().copied().collect();
    shown.iter().map(|id| ids.contains(id)).collect()
}

impl App {
    /// The queue whose own order the list shows, so that its downloads can be moved in it.
    fn queue_in_order(&self) -> Option<usize> {
        match self.view {
            View::Queue(q)
                if self.list.sort.is_none()
                    && q < self.queues.len()
                    && !phone::active(&self.ui_ctx) =>
            {
                Some(q)
            }
            _ => None,
        }
    }

    /// The column that sorts a queue's list, which keeps its downloads from being put in order.
    fn queue_sorted_by(&self) -> Option<usize> {
        matches!(self.view, View::Queue(_))
            .then_some(self.list.sort)
            .flatten()
            .map(|(col, _)| col)
    }

    /// Rows dragged over the list, whose rows' area is `body` (English) and which shows `shown`:
    /// where they would land, the mark there, and the list scrolled at its edges.
    pub(super) fn drag_over_list(&mut self, ui: &egui::Ui, body: Option<Rect>, shown: &[u64]) {
        let queue = self.queue_in_order();
        let sorted = self.queue_sorted_by();
        let Some(drag) = &mut self.row_drag else {
            return;
        };
        let scroll_at = drag.place.scroll_at;
        drag.place = ListPlace::default();
        let (at, down, now) =
            ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.time));
        let (Some(body), Some(at)) = (body, at) else {
            return;
        };
        let at: Pos2 = pos2(winui::mx(at.x), at.y);
        let row_h = list::row_h();
        // A row's height over the header and under the last row still counts: the first and the
        // last place are easy to reach, and the list scrolls faster there.
        if !body.expand2(vec2(0.0, row_h)).contains(at) {
            return;
        }
        if queue.is_none() {
            drag.place.sorted = sorted;
            return;
        }
        let page = Page {
            first: (self.list.scroll / row_h).round().max(0.0) as usize,
            fits: (body.height() / row_h).floor().max(1.0) as usize,
            rows: shown.len(),
        };
        let y = at.y - body.top();
        // On the row they were taken by, nothing lands: rows selected apart would gather around it
        // by a click that slipped. The list still scrolls there, at its edges.
        let own = page.row(y, row_h).and_then(|row| shown.get(row)) == Some(&drag.from);
        drag.place.slot = (!own).then(|| page.slot(y, row_h));
        if !down {
            return;
        }
        if let Some(slot) = drag.place.slot {
            // The Scheduler's mark: a line as wide as the rows, 2 px, in the accent colour.
            let line = (body.top() + (slot - page.first.min(slot)) as f32 * row_h)
                .round()
                .clamp(body.top() + 1.0, body.bottom() - 1.0);
            winui::fill_l(
                ui.painter(),
                body.left(),
                line - 1.0,
                body.right() - 1.0,
                line,
                winui::accent(),
            );
        }
        // The place marked in this frame is the one a drop uses: scrolled for the next frame.
        let step = page.scroll(y, body.height(), row_h);
        if step == 0 {
            return;
        }
        let mut next = scroll_at.unwrap_or(now + SCROLL_AFTER);
        if now >= next {
            self.list.scroll = page.first.saturating_add_signed(step) as f32 * row_h;
            next = now
                + if body.contains(at) {
                    SCROLL_EVERY
                } else {
                    SCROLL_FAST
                };
        }
        drag.place.scroll_at = Some(next);
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64((next - now).max(0.0)));
    }

    /// The pointer of rows dragged over no queue of the Categories pane: a hand that holds them
    /// where they can land, "no drop" elsewhere, with why when the list is a sorted queue's.
    pub(super) fn show_list_place(&self, ctx: &egui::Context) {
        let Some(drag) = &self.row_drag else {
            return;
        };
        if drag.place.slot.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            return;
        }
        ctx.set_cursor_icon(egui::CursorIcon::NoDrop);
        if let Some(col) = drag.place.sorted {
            super::drag_tip(ctx, sorted_text(col));
        }
    }

    /// Whether dragged rows that carry no file stay dragged outside the window: a queue being
    /// put in order, whose drag goes on when the pointer comes back.
    pub(super) fn keeps_drag_outside(&self) -> bool {
        self.queue_in_order().is_some()
    }

    /// Dragged downloads `ids` let go before the row at `slot` of the list, which shows `shown`:
    /// together there, in the order they had. Saved with the list.
    pub(super) fn drop_in_queue(&mut self, ids: &[u64], slot: usize, shown: &[u64]) {
        let order = scheduler::drop_marked(&marks(shown, ids), slot);
        self.reorder_queue(shown, &order);
    }

    /// Downloads `ids` a place up or down in the queue the list shows (Alt+Up, Alt+Down, the
    /// right-click menu), past the next download shown; the list follows them. In a sorted list
    /// a message says why they can't be moved.
    pub(super) fn move_in_queue(&mut self, ids: &[u64], up: bool) {
        if let Some(col) = self.queue_sorted_by() {
            self.notice = Some((crate::i18n::mark("Files in the queue"), sorted_text(col)));
            return;
        }
        let shown = self.shown_ids();
        let marks = marks(&shown, ids);
        let order = scheduler::move_marked(&marks, up);
        if !self.reorder_queue(&shown, &order) {
            return;
        }
        // The end of them that leads the way stays in view.
        let moved = |k: &usize| marks[*k];
        self.list.scroll_to = if up {
            order.iter().position(moved)
        } else {
            order.iter().rposition(moved)
        };
    }

    /// Whether the menu offers [`Self::move_in_queue`] for `ids`, up and down: some of them would
    /// move, or the list is sorted and it says why they can't.
    pub(super) fn can_move_in_queue(&self, ids: &[u64]) -> [bool; 2] {
        if ids.is_empty() {
            return [false; 2];
        }
        if self.queue_sorted_by().is_some() {
            return [true; 2];
        }
        let marks = marks(&self.shown_ids(), ids);
        [true, false].map(|up| !scheduler::move_marked(&marks, up).is_sorted())
    }

    /// Alt+Up and Alt+Down while the list has the keys (as in the Columns window).
    pub(super) fn queue_order_keys(&mut self, ctx: &egui::Context) {
        if !matches!(self.view, View::Queue(_))
            || !self.list.has_keys()
            || self.list.menu_open
            || self.row_drag.is_some()
            || ctx.memory(|m| m.focused().is_some())
        {
            return;
        }
        let ids = self.selection.ids().to_vec();
        if ids.is_empty() {
            return;
        }
        let (up, down) = ctx.input_mut(|i| {
            let mut presses = |key| i.count_and_consume_key(egui::Modifiers::ALT, key);
            (presses(egui::Key::ArrowUp), presses(egui::Key::ArrowDown))
        });
        for _ in 0..up {
            self.move_in_queue(&ids, true);
        }
        for _ in 0..down {
            self.move_in_queue(&ids, false);
        }
    }

    /// The downloads `shown` of the queue the list shows, put in `order` (places in `shown`).
    /// Nothing starts or stops by it: a running queue takes its next download from the new order.
    fn reorder_queue(&mut self, shown: &[u64], order: &[usize]) -> bool {
        let Some(q) = self.queue_in_order() else {
            return false;
        };
        let moved = crate::queue::reorder_shown(&mut self.queues[q].items, shown, order);
        if moved {
            self.dirty = true;
            self.ui_ctx.request_repaint();
        }
        moved
    }
}

/// Why a queue's list sorted by column `col` can't be put in order, and what to do.
fn sorted_text(col: usize) -> String {
    let name = match list::TITLES[col] {
        "Q" => crate::i18n::tc("column", "Queue"),
        title => crate::i18n::tc("column", title),
    };
    crate::i18n::fmt(
        // i18n: a tip while downloads are dragged in a queue's list, and a message: {column} = the title of the column that sorts the list. "Arrange files" and "By Queue Order" are the View menu's words
        crate::i18n::t(
            "The list is sorted by {column}. To change the order this queue's downloads run in, choose View → Arrange files → By Queue Order first.",
        ),
        &[("column", &crate::i18n::isolate(name))],
    )
}

/// The main window drawn without a window system and driven as a person does: rows and queues are
/// found where their names are painted, and only the pointer and the keys act on them.
#[cfg(test)]
mod tests {
    use super::super::{Cmd, TestApp, TestRuntime};
    use super::*;
    use crate::model::{Category, Item, Status};
    use crate::queue::{Member, Queue};
    use crate::selection::Pick;
    use egui::{Event, Key, Modifiers, PointerButton};

    fn item(id: u64) -> Item {
        let name = format!("{}-{id}.zip", if id % 2 == 1 { "odd" } else { "even" });
        let url = url::Url::parse(&format!("http://127.0.0.1:9/{name}")).unwrap();
        let dest = std::env::temp_dir().join("mdm-queue-drag-test").join(name);
        let mut it = Item::new(id, url, dest, Category::General);
        it.status = Status::Stopped;
        it
    }

    struct Window {
        app: TestApp,
        ctx: egui::Context,
        size: egui::Vec2,
        time: f64,
    }

    impl Window {
        /// Downloads added as 1, 2, 3 ..., in the main queue as `queue`, whose list is shown; a
        /// queue of the user's, Tonight, is empty.
        fn new(queue: &[u64], height: f32) -> Self {
            let items = (1..=queue.len() as u64).map(item).collect();
            let mut app = crate::app::start_disk_tests::app_with(items);
            app.queues[0].items = queue.to_vec();
            app.queues.push(Queue::new("Tonight", false));
            app.view = View::Queue(0);
            app.show_categories = true;
            (app.all_open, app.unfinished_open, app.finished_open) = (false, false, false);
            app.queues_open = true;
            let ctx = egui::Context::default();
            let mut fonts = egui::FontDefinitions::default();
            winui::install_fonts(&mut fonts, None);
            ctx.set_fonts(fonts);
            let mut w = Window {
                app,
                ctx,
                size: vec2(900.0, height),
                time: 1.0,
            };
            w.frame(vec![]);
            w.frame(vec![]);
            w
        }

        /// One frame, 50 ms after the last: the texts painted, each where it starts.
        fn frame(&mut self, events: Vec<Event>) -> Vec<(String, Pos2)> {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| app.paint(ui));
            out.textures_delta.clear();
            let mark = |c: char| ('\u{2066}'..='\u{2069}').contains(&c);
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    // What its clip cuts off (a row under the list's end) isn't seen.
                    egui::Shape::Text(t) if s.clip_rect.contains(t.pos + vec2(4.0, 6.0)) => {
                        Some((t.galley.text().replace(mark, ""), t.pos))
                    }
                    _ => None,
                })
                .collect()
        }

        /// The middle of the painted text `text`.
        fn find(&mut self, text: &str) -> Pos2 {
            let texts = self.frame(vec![]);
            let at = texts.iter().find(|(t, _)| t == text);
            at.unwrap_or_else(|| panic!("{text} isn't painted: {texts:?}"))
                .1
                + vec2(4.0, 6.0)
        }

        fn row(&mut self, id: u64) -> Pos2 {
            let name = item(id).file_name;
            self.find(&name)
        }

        /// The downloads as the list shows them, from the top.
        fn shown(&mut self) -> Vec<u64> {
            let mut rows: Vec<(f32, u64)> = self
                .frame(vec![])
                .iter()
                .filter_map(|(t, at)| {
                    let id = t.strip_suffix(".zip")?.rsplit_once('-')?.1;
                    Some((at.y, id.parse().ok()?))
                })
                .collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.into_iter().map(|r| r.1).collect()
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }

        fn to(&mut self, pos: Pos2) {
            self.frame(vec![Event::PointerMoved(pos)]);
        }

        /// A press at `from`, held and moved to `to`.
        fn hold(&mut self, from: Pos2, to: Pos2) {
            self.to(from);
            self.button(from, true);
            self.to(from + vec2(12.0, 0.0));
            self.to(to);
            assert!(self.app.row_drag.is_some(), "the rows are dragged");
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.hold(from, to);
            self.button(to, false);
            assert!(self.app.row_drag.is_none());
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            // The keys held come first, as the window sends them, and are let go after.
            self.frame(vec![
                Event::ModifiersChanged(modifiers),
                Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
            ]);
            self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        }

        fn select(&mut self, ids: &[u64]) {
            let shown = self.app.shown_ids();
            self.app.selection.apply(Pick::Clear, &shown);
            for id in ids {
                let at = shown.iter().position(|s| s == id).unwrap();
                self.app.selection.apply(Pick::Toggle(at), &shown);
            }
        }

        fn queue(&self) -> &[u64] {
            &self.app.queues[0].items
        }
    }

    /// Just above, or just under, the middle of a row: the line over it, or under it.
    const ABOVE: egui::Vec2 = vec2(0.0, -6.0);
    const BELOW: egui::Vec2 = vec2(0.0, 6.0);

    /// #2739: a queue's list shows the order its downloads run in, whatever order they were
    /// added in, and one dragged between two others runs between them.
    #[test]
    fn a_download_dragged_in_a_queues_list_runs_from_its_new_place() {
        let mut w = Window::new(&[3, 1, 5, 2, 4], 600.0);
        assert_eq!(w.shown(), [3, 1, 5, 2, 4]);
        let (from, to) = (w.row(4), w.row(3));
        w.app.dirty = false;
        w.drag(from, to + ABOVE);
        assert_eq!(w.queue(), [4, 3, 1, 5, 2]);
        assert_eq!(w.shown(), [4, 3, 1, 5, 2]);
        assert!(w.app.dirty, "the new order is saved");
        let next = crate::queue::to_start(
            &w.app.queues[0],
            |_| Member::Waiting,
            std::time::Instant::now(),
        );
        assert_eq!(next, [4, 3, 1, 5]);
        // Under the last one: last.
        let (from, to) = (w.row(4), w.row(2));
        w.drag(from, to + BELOW);
        assert_eq!(w.queue(), [3, 1, 5, 2, 4]);
        // Let go beside itself, nothing moves and nothing is saved.
        w.app.dirty = false;
        let (from, to) = (w.row(1), w.row(3));
        w.drag(from, to + BELOW);
        assert_eq!(w.queue(), [3, 1, 5, 2, 4]);
        assert!(!w.app.dirty);
    }

    /// Several go together, in the order they had, and stay selected.
    #[test]
    fn several_selected_downloads_move_together() {
        let mut w = Window::new(&[1, 2, 3, 4, 5, 6], 600.0);
        w.select(&[5, 2]);
        let (from, to) = (w.row(5), w.row(1));
        w.drag(from, to + ABOVE);
        assert_eq!(w.queue(), [2, 5, 1, 3, 4, 6]);
        let mut picked = w.app.selection.ids().to_vec();
        picked.sort_unstable();
        assert_eq!(picked, [2, 5]);
    }

    /// Rows selected apart don't gather when a click on one of them slips a few pixels: let go on
    /// the row they were taken by, nothing moves.
    #[test]
    fn a_drop_on_the_pressed_row_changes_nothing() {
        let mut w = Window::new(&[1, 2, 3, 4, 5, 6, 7], 600.0);
        w.select(&[2, 4, 6]);
        w.app.dirty = false;
        let from = w.row(4);
        for slip in [ABOVE, BELOW] {
            w.hold(from, from + slip);
            assert_eq!(w.app.row_drag.as_ref().unwrap().place.slot, None);
            w.button(from + slip, false);
            assert_eq!(w.queue(), [1, 2, 3, 4, 5, 6, 7]);
            w.select(&[2, 4, 6]);
        }
        assert!(!w.app.dirty);
        // On another row they do, also on a selected one.
        let to = w.row(2);
        w.drag(from, to + ABOVE);
        assert_eq!(w.queue(), [1, 2, 4, 6, 3, 5, 7]);
    }

    /// The mark shows while they are held over the rows; Escape, or letting go outside the rows,
    /// changes nothing. A drag that leaves the window with no file to give goes on when it is
    /// back.
    #[test]
    fn escape_and_a_drop_elsewhere_change_nothing() {
        let mut w = Window::new(&[1, 2, 3, 4], 600.0);
        let (from, to) = (w.row(4), w.row(2));
        w.hold(from, to + ABOVE);
        assert_eq!(w.app.row_drag.as_ref().unwrap().place.slot, Some(1));
        w.key(Key::Escape, Modifiers::NONE);
        assert!(w.app.row_drag.is_none());
        w.button(to + ABOVE, false);
        assert_eq!(w.queue(), [1, 2, 3, 4]);

        w.drag(from, pos2(400.0, 5.0));
        assert_eq!(w.queue(), [1, 2, 3, 4], "over the menu bar");

        w.hold(from, pos2(-40.0, to.y));
        assert_eq!(w.app.row_drag.as_ref().unwrap().place.slot, None);
        w.to(to + ABOVE);
        w.button(to + ABOVE, false);
        assert_eq!(w.queue(), [1, 4, 2, 3], "back in the window");
    }

    /// #2692 still holds: onto another queue in the Categories pane they move into it.
    #[test]
    fn a_drop_on_another_queue_still_moves_them_there() {
        let mut w = Window::new(&[1, 2, 3], 600.0);
        let (from, to) = (w.row(2), w.find("Tonight"));
        w.drag(from, to);
        assert_eq!(w.queue(), [1, 3]);
        assert_eq!(w.app.queues[2].items, [2]);
    }

    /// Held at the bottom, a long list scrolls to its end, and at the top back to its start.
    #[test]
    fn a_drag_held_at_the_edge_scrolls_a_long_queue() {
        let all: Vec<u64> = (1..=80).collect();
        let mut w = Window::new(&all, 400.0);
        let rows = w.shown();
        assert!(rows.len() < 40, "more than the window shows: {rows:?}");
        let from = w.row(1);
        let low = w.row(rows[rows.len() - 1]) + BELOW;
        w.hold(from, low);
        for _ in 0..300 {
            w.frame(vec![]);
        }
        w.button(low, false);
        assert_eq!(w.queue().last(), Some(&1));
        assert_eq!(w.queue()[..3], [2, 3, 4]);
        assert!(w.app.list.scroll > 0.0);

        let from = w.row(1);
        let top = w.shown()[0];
        let high = w.row(top) + ABOVE;
        w.hold(from, high);
        for _ in 0..300 {
            w.frame(vec![]);
        }
        w.button(high, false);
        assert_eq!(w.queue(), all);
        assert_eq!(w.app.list.scroll, 0.0);
    }

    /// The downloads a filter hides keep their places in the queue.
    #[test]
    fn a_filtered_list_moves_only_what_it_shows() {
        let mut w = Window::new(&[1, 2, 3, 4, 5, 6], 600.0);
        w.app.list.filters[0] = Some(list::Filter::Text("odd".into()));
        assert_eq!(w.shown(), [1, 3, 5]);
        let (from, to) = (w.row(5), w.row(1));
        w.drag(from, to + ABOVE);
        assert_eq!(w.queue(), [5, 2, 1, 4, 3, 6]);
        assert_eq!(w.shown(), [5, 1, 3]);
    }

    /// Sorted by a column, the queue can't be put in order there: the tip and the keys say why,
    /// and Arrange files offers the queue's own order.
    #[test]
    fn a_sorted_list_says_why_it_cant_be_put_in_order() {
        let mut w = Window::new(&[3, 1, 2], 600.0);
        w.app.list.sort = Some((0, true));
        assert_eq!(w.shown(), [2, 1, 3], "by File Name");
        let (from, to) = (w.row(3), w.row(2));
        w.hold(from, to + ABOVE);
        let said = (0..5).any(|_| {
            let texts = w.frame(vec![]);
            texts.iter().any(|(t, _)| t.contains("sorted by File Name"))
        });
        assert!(said, "the tip beside the pointer");
        w.button(to + ABOVE, false);
        assert_eq!(w.queue(), [3, 1, 2]);

        w.key(Key::ArrowUp, Modifiers::ALT);
        let (_, why) = w.app.notice.take().expect("the keys say it too");
        assert!(why.contains("sorted by File Name"), "{why}");
        assert_eq!(w.queue(), [3, 1, 2]);

        let ctx = w.ctx.clone();
        w.app.run(Cmd::Arrange(None), None, &ctx);
        assert_eq!(w.shown(), [3, 1, 2]);
        // All Downloads is in the order of addition, as before, and its rows have no place.
        w.app.view = View::All;
        assert_eq!(w.shown(), [1, 2, 3]);
        let (from, to) = (w.row(3), w.row(1));
        w.drag(from, to + ABOVE);
        assert_eq!(w.shown(), [1, 2, 3]);
        assert_eq!(w.queue(), [3, 1, 2]);
    }

    /// Alt+Up and Alt+Down, and the right-click menu's commands, move the selected ones a place
    /// and stop at the ends.
    #[test]
    fn the_keys_and_the_menu_move_the_selected_downloads() {
        let mut w = Window::new(&[1, 2, 3, 4], 600.0);
        // A click gives the list the keys.
        let at = w.row(3);
        w.to(at);
        w.button(at, true);
        w.button(at, false);
        assert_eq!(w.app.selection.ids(), [3]);
        w.key(Key::ArrowUp, Modifiers::ALT);
        assert_eq!(w.queue(), [1, 3, 2, 4]);
        w.key(Key::ArrowUp, Modifiers::ALT);
        w.key(Key::ArrowUp, Modifiers::ALT);
        assert_eq!(w.queue(), [3, 1, 2, 4], "it stops at the top");
        assert_eq!(w.app.can_move_in_queue(&[3]), [false, true]);
        w.key(Key::ArrowDown, Modifiers::ALT);
        assert_eq!(w.queue(), [1, 3, 2, 4]);
        // Without Alt the arrows move the selection, as ever.
        w.key(Key::ArrowDown, Modifiers::NONE);
        assert_eq!(w.app.selection.ids(), [2]);
        assert_eq!(w.queue(), [1, 3, 2, 4]);

        w.select(&[1, 3]);
        let ctx = w.ctx.clone();
        w.app.run(Cmd::MoveInQueue(false), None, &ctx);
        assert_eq!(w.queue(), [2, 1, 3, 4]);
        assert_eq!(w.app.can_move_in_queue(&[4]), [true, false]);
        assert_eq!(w.app.can_move_in_queue(&[]), [false, false]);
    }

    /// The order is there after a restart, in the queue and in its list.
    #[test]
    fn the_order_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("downloads.json");
        let mut w = Window::new(&[1, 2, 3, 4], 600.0);
        let (from, to) = (w.row(4), w.row(1));
        w.drag(from, to + ABOVE);
        let layout = w.app.list.layout();
        crate::store::save_to(
            &file,
            10,
            &w.app.items,
            &layout,
            &w.app.settings,
            &w.app.queues,
        )
        .unwrap();
        let empty = crate::store::Loaded {
            next_id: 1,
            items: Vec::new(),
            columns: None,
            settings: Default::default(),
            queues: Vec::new(),
        };
        let loaded = crate::store::load_from(&file, empty);
        let mut app = TestApp::new(TestRuntime::idle(), loaded, crate::Start::Shown);
        app.view = View::Queue(0);
        assert_eq!(app.queues[0].items, [4, 1, 2, 3]);
        assert_eq!(app.shown_ids(), [4, 1, 2, 3]);
    }

    /// The line nearest to the pointer among the rows in view, and when the list scrolls.
    #[test]
    fn the_place_under_the_pointer() {
        let page = Page {
            first: 10,
            fits: 5,
            rows: 20,
        };
        assert_eq!(page.slot(-9.0, 20.0), 10);
        assert_eq!(page.slot(9.0, 20.0), 10);
        assert_eq!(page.slot(11.0, 20.0), 11);
        assert_eq!(page.slot(500.0, 20.0), 15);
        assert_eq!(page.row(-1.0, 20.0), None);
        assert_eq!(page.row(39.0, 20.0), Some(11));
        assert_eq!(page.row(500.0, 20.0), None);
        assert_eq!(page.scroll(19.0, 100.0, 20.0), -1);
        assert_eq!(page.scroll(50.0, 100.0, 20.0), 0);
        assert_eq!(page.scroll(81.0, 100.0, 20.0), 1);
        let short = Page {
            first: 0,
            fits: 5,
            rows: 2,
        };
        assert_eq!(short.slot(90.0, 20.0), 2, "under the last row: last");
        assert_eq!(short.scroll(1.0, 100.0, 20.0), 0);
        assert_eq!(short.scroll(99.0, 100.0, 20.0), 0);
    }
}
