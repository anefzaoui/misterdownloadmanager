//! A list header's column borders, one piece for every list with columns (#3000): the resize
//! cursor over a border, a drag that resizes the column on its left, a double-click that fits
//! that column to its contents (as in Explorer), and the widths a list keeps in its settings.
//! The download list (list.rs) and the Scheduler's files (scheduler.rs) use it.
//!
//! Everything is in English pixels (the layout's): a right-to-left window mirrors the list, and
//! the pointer is read back into English with [`winui::mx`], so a border is grabbed where it is
//! drawn on either side.

use egui::{CursorIcon, Response, Ui};

use crate::winui;

/// The narrowest a column gets by a drag.
pub const MIN_WIDTH: f32 = 16.0;
/// How far from a border a press grabs it for resizing.
pub const GRIP: f32 = 4.0;
/// The widest a saved width is taken back as (a settings file edited by hand, or broken).
const MAX_SAVED: u32 = 4000;

/// A column on screen, in English: its slot (the caller's index into its widths), its left
/// edge, and the pixel column its border is drawn on.
pub type Span = (usize, f32, f32);

/// The column whose border is within [`GRIP`] of English `x`.
pub fn border_at(spans: &[Span], x: f32) -> Option<usize> {
    spans
        .iter()
        .find(|(_, _, x1)| (x - (x1 + 0.5)).abs() <= GRIP)
        .map(|s| s.0)
}

/// A border being dragged: column `col`, `width` wide when the press went down at English `x0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resize {
    pub col: usize,
    pub width: f32,
    pub x0: f32,
}

impl Resize {
    /// The column's width with the pointer at English `x`: whole pixels, never under
    /// [`MIN_WIDTH`].
    pub fn width_at(&self, x: f32) -> f32 {
        (self.width + x - self.x0).round().max(MIN_WIDTH)
    }
}

/// What the borders did this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Borders {
    /// A drag started on this column's border (the header's own drag, a move, doesn't start).
    pub started: bool,
    /// This column's width follows a drag.
    pub resized: Option<usize>,
    /// A double-click fitted this column.
    pub fitted: Option<usize>,
}

impl Borders {
    /// The column whose width changed, by a drag or a fit.
    pub fn changed(&self) -> Option<usize> {
        self.fitted.or(self.resized)
    }
}

/// A header's borders, each frame, before the header is painted: `key` names the list (for
/// [`for_shot`]), `hresp` is the header's response (it senses clicks and drags), `spans` its
/// columns as they are now, `widths` the list's widths by slot, `resize` the drag kept from frame
/// to frame. `fit` gives a column's width to show its title and every cell whole, asked only on
/// a double-click.
pub fn borders(
    ui: &Ui,
    key: &str,
    hresp: &Response,
    spans: &[Span],
    widths: &mut [f32],
    resize: &mut Option<Resize>,
    fit: impl FnOnce(usize) -> f32,
) -> Borders {
    let mut out = Borders::default();
    let english = |x: f32| winui::mx(x);
    let pointer = ui.ctx().pointer_interact_pos().map(|p| english(p.x));
    if hresp
        .hover_pos()
        .is_some_and(|p| border_at(spans, english(p.x)).is_some())
    {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    // Decided where the button went down: a drag is only recognised once the pointer has
    // travelled a few pixels, by then off the border's grip.
    if hresp.drag_started() {
        let at = ui
            .input(|i| i.pointer.press_origin())
            .map(|p| english(p.x))
            .or(pointer);
        *resize = at
            .and_then(|x| border_at(spans, x).map(|col| (col, x)))
            .filter(|(col, _)| *col < widths.len())
            .map(|(col, x0)| Resize {
                col,
                width: widths[col],
                x0,
            });
        out.started = resize.is_some();
    }
    if let (Some(r), Some(x)) = (*resize, pointer) {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        widths[r.col] = r.width_at(x);
        out.resized = Some(r.col);
    }
    // Off-screen test copies: a drag or a double-click asked for by `/show` ([`for_shot`]).
    let shot = if crate::offscreen() {
        take_for_shot(key).filter(|s| s.col < widths.len())
    } else {
        None
    };
    if let Some(&Shot {
        col, dx: Some(dx), ..
    }) = shot.as_ref()
        && let Some(&(_, _, x1)) = spans.iter().find(|s| s.0 == col)
    {
        let r = Resize {
            col,
            width: widths[col],
            x0: x1 + 0.5,
        };
        widths[col] = r.width_at(r.x0 + dx);
        out.resized = Some(col);
    }
    let double = hresp
        .double_clicked()
        .then_some(pointer)
        .flatten()
        .and_then(|x| border_at(spans, x));
    if let Some(col) = double
        .or(shot.as_ref().filter(|s| s.dx.is_none()).map(|s| s.col))
        .filter(|c| *c < widths.len())
    {
        widths[col] = fit(col).ceil().max(MIN_WIDTH);
        *resize = None;
        out.fitted = Some(col);
    }
    if hresp.drag_stopped() {
        *resize = None;
    }
    out
}

/// A drag or a double-click on a border asked for by `/show` in an off-screen test copy.
#[derive(Clone, Debug, PartialEq)]
struct Shot {
    list: String,
    col: usize,
    /// How far the border moves (English pixels); None: a double-click (fit).
    dx: Option<f32>,
}

static FOR_SHOT: std::sync::Mutex<Option<Shot>> = std::sync::Mutex::new(None);

/// `<list>:<column>:<dx>` (a drag, `drag`) or `<list>:<column>` (a double-click).
fn parse_shot(spec: &str, drag: bool) -> Option<Shot> {
    let mut parts = spec.split(':');
    let list = parts.next().filter(|l| !l.is_empty())?.to_owned();
    let col = parts.next()?.parse().ok()?;
    let dx = if drag {
        Some(
            parts
                .next()?
                .parse::<f32>()
                .ok()
                .filter(|d| d.is_finite())?,
        )
    } else {
        None
    };
    parts.next().is_none().then_some(Shot { list, col, dx })
}

/// Off-screen test copies only (`/show column-drag:<list>:<column>:<dx>`, `/show
/// column-fit:<list>:<column>`): the list's next draw moves that column's border by `dx`, or
/// fits the column, exactly as a drag or a double-click on its border does (a posted click has
/// no pointer position by the time it is seen). Lists: `downloads` (the download list),
/// `sched-files` (the Scheduler's files).
pub fn for_shot(spec: &str, drag: bool) {
    if crate::offscreen() {
        *FOR_SHOT.lock().unwrap_or_else(|e| e.into_inner()) = parse_shot(spec, drag);
    }
}

fn take_for_shot(list: &str) -> Option<Shot> {
    let mut want = FOR_SHOT.lock().unwrap_or_else(|e| e.into_inner());
    if want.as_ref().is_some_and(|s| s.list == list) {
        want.take()
    } else {
        None
    }
}

/// Widths as a list keeps them in its settings: whole layout pixels, nothing at all while every
/// column is at its default (a later default then reaches it).
pub fn to_saved(widths: &[f32], defaults: &[f32]) -> Vec<u32> {
    if widths == defaults {
        return Vec::new();
    }
    widths.iter().map(|w| w.round().max(0.0) as u32).collect()
}

/// Widths from a list's settings: each saved one that a column could have been dragged to, the
/// default for the others (a column added since, an empty list, a value out of range).
pub fn from_saved<const N: usize>(saved: &[u32], defaults: [f32; N]) -> [f32; N] {
    let mut out = defaults;
    for (w, s) in out.iter_mut().zip(saved) {
        if (MIN_WIDTH as u32..=MAX_SAVED).contains(s) {
            *w = *s as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, Rect, pos2, vec2};

    /// A header 400 wide and 24 high at the top of a window 400 wide (mirrored when `rtl`), with
    /// columns 100, 50 and 80 wide, driven by real pointer events through egui, a pass at a time.
    struct Header {
        ctx: egui::Context,
        t: f64,
        rtl: bool,
        widths: [f32; 3],
        resize: Option<Resize>,
        fits: Vec<usize>,
    }

    impl Header {
        fn new(rtl: bool) -> Self {
            Header {
                ctx: egui::Context::default(),
                t: 0.0,
                rtl,
                widths: [100.0, 50.0, 80.0],
                resize: None,
                fits: Vec::new(),
            }
        }

        fn pass(&mut self, events: Vec<Event>, dt: f64) -> Borders {
            self.t += dt;
            let raw = egui::RawInput {
                time: Some(self.t),
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))),
                events,
                ..Default::default()
            };
            let mut seen = Borders::default();
            let (widths, resize, fits) = (&mut self.widths, &mut self.resize, &mut self.fits);
            let rtl = self.rtl;
            let mut out = self.ctx.run_ui(raw, |ui| {
                let _surface = winui::Surface::enter_if(rtl, 0.0, 400.0);
                let header = winui::rect(Rect::from_min_max(pos2(0.0, 0.0), pos2(400.0, 24.0)));
                let hresp =
                    ui.interact(header, egui::Id::unique("t-header"), winui::pointer_drag());
                let mut x = 0.0;
                let spans: Vec<Span> = widths
                    .iter()
                    .enumerate()
                    .map(|(c, w)| {
                        x += w;
                        (c, x - w, x - 1.0)
                    })
                    .collect();
                seen = borders(ui, "t", &hresp, &spans, widths, resize, |c| {
                    fits.push(c);
                    123.4
                });
            });
            // Nothing is painted here.
            out.textures_delta.clear();
            seen
        }

        /// The screen point of English x on the header.
        fn at(&self, x: f32) -> Pos2 {
            pos2(if self.rtl { 400.0 - x } else { x }, 12.0)
        }

        fn button(&self, x: f32, pressed: bool) -> Event {
            Event::PointerButton {
                pos: self.at(x),
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }
        }

        /// A drag from English x `from` to `to`, a few passes on the way.
        fn drag(&mut self, from: f32, to: f32) -> Vec<Borders> {
            let mut out = vec![self.pass(vec![Event::PointerMoved(self.at(from))], 0.016)];
            out.push(self.pass(vec![self.button(from, true)], 0.016));
            for k in 1..=4 {
                let x = from + (to - from) * k as f32 / 4.0;
                out.push(self.pass(vec![Event::PointerMoved(self.at(x))], 0.016));
            }
            out.push(self.pass(vec![self.button(to, false)], 0.016));
            out.push(self.pass(Vec::new(), 0.5));
            out
        }
    }

    #[test]
    fn dragging_a_border_resizes_the_column_on_its_left() {
        let mut h = Header::new(false);
        // File's border is drawn on x 99 (its middle 99.5): pressed there, let go 60 px right.
        let seen = h.drag(99.5, 159.5);
        assert!(
            seen.iter().any(|b| b.started),
            "the drag starts on the border"
        );
        assert_eq!(h.widths, [160.0, 50.0, 80.0]);
        assert_eq!(h.resize, None, "let go: the drag is over");
        // Size's border moved with it (on 209): pressed a little off the line (within its
        // grip), narrowed by 30.
        h.drag(209.5 - 2.0, 209.5 - 32.0);
        assert_eq!(h.widths, [160.0, 20.0, 80.0]);
        // Never under the least width.
        h.drag(160.0 + 19.5, 0.0);
        assert_eq!(h.widths, [160.0, MIN_WIDTH, 80.0]);
        assert!(h.fits.is_empty());
    }

    #[test]
    fn a_drag_inside_a_column_resizes_nothing() {
        let mut h = Header::new(false);
        let seen = h.drag(50.0, 120.0);
        assert!(
            !seen.iter().any(|b| b.started),
            "left to the header (a move)"
        );
        assert_eq!(h.widths, [100.0, 50.0, 80.0]);
    }

    #[test]
    fn right_to_left_the_borders_mirror_with_the_list() {
        let mut h = Header::new(true);
        // The first column is at the right; its border is on its left, at screen x 300.5.
        assert_eq!(h.at(99.5), pos2(300.5, 12.0));
        // Dragged left on the screen (further from the column's start): wider.
        let seen = h.drag(99.5, 139.5);
        assert!(seen.iter().any(|b| b.started));
        assert_eq!(h.widths, [140.0, 50.0, 80.0]);
    }

    #[test]
    fn a_double_click_on_a_border_fits_its_column() {
        for rtl in [false, true] {
            let mut h = Header::new(rtl);
            h.pass(vec![Event::PointerMoved(h.at(149.5))], 0.016);
            for _ in 0..2 {
                let (down, up) = (h.button(149.5, true), h.button(149.5, false));
                h.pass(vec![down], 0.05);
                h.pass(vec![up], 0.05);
            }
            h.pass(Vec::new(), 0.016);
            assert_eq!(h.fits, vec![1], "rtl {rtl}: the column left of that border");
            assert_eq!(h.widths, [100.0, 124.0, 80.0], "rtl {rtl}: whole pixels");
        }
    }

    #[test]
    fn a_shot_asks_for_a_drag_or_a_fit_on_one_list() {
        assert_eq!(
            parse_shot("sched-files:0:150", true),
            Some(Shot {
                list: "sched-files".into(),
                col: 0,
                dx: Some(150.0)
            })
        );
        assert_eq!(
            parse_shot("downloads:3:-20.5", true).unwrap().dx,
            Some(-20.5)
        );
        assert_eq!(
            parse_shot("sched-files:2", false),
            Some(Shot {
                list: "sched-files".into(),
                col: 2,
                dx: None
            })
        );
        for bad in [
            "",
            "sched-files",
            ":1:2",
            "sched-files:x:5",
            "sched-files:1:NaN",
            "a:1:2:3",
        ] {
            assert_eq!(parse_shot(bad, true), None, "{bad}");
        }
        assert_eq!(
            parse_shot("sched-files:1:5", false),
            None,
            "a fit has no distance"
        );
    }

    #[test]
    fn a_border_is_grabbed_within_its_grip_either_side() {
        // Three columns: 0..99, 100..149, 150..199 with their borders on 99, 149, 199.
        let spans = [(0, 0.0, 99.0), (1, 100.0, 149.0), (2, 150.0, 199.0)];
        assert_eq!(border_at(&spans, 99.5), Some(0));
        assert_eq!(border_at(&spans, 99.5 - GRIP), Some(0));
        assert_eq!(border_at(&spans, 99.5 + GRIP), Some(0));
        assert_eq!(border_at(&spans, 99.5 + GRIP + 0.5), None);
        assert_eq!(border_at(&spans, 50.0), None);
        assert_eq!(border_at(&spans, 151.0), Some(1));
        assert_eq!(border_at(&spans, 200.0), Some(2));
    }

    #[test]
    fn a_drag_resizes_by_whole_pixels_and_never_under_the_least() {
        let r = Resize {
            col: 1,
            width: 80.0,
            x0: 200.0,
        };
        assert_eq!(r.width_at(200.0), 80.0);
        assert_eq!(r.width_at(260.4), 140.0);
        assert_eq!(r.width_at(150.0), 30.0);
        assert_eq!(r.width_at(0.0), MIN_WIDTH, "dragged past its left edge");
    }

    #[test]
    fn widths_at_their_defaults_save_as_nothing() {
        let d = [191.0, 67.0, 52.0, 67.0];
        assert!(to_saved(&d, &d).is_empty());
        assert_eq!(
            to_saved(&[300.0, 67.0, 52.4, 90.6], &d),
            vec![300, 67, 52, 91]
        );
    }

    #[test]
    fn saved_widths_load_back_and_bad_ones_fall_back_to_the_default() {
        let d = [191.0, 67.0, 52.0, 67.0];
        assert_eq!(from_saved(&[], d), d, "nothing saved");
        assert_eq!(from_saved(&[300, 80, 60, 70], d), [300.0, 80.0, 60.0, 70.0]);
        // A list saved with fewer columns keeps the new ones at their defaults; extra ones are
        // dropped.
        assert_eq!(from_saved(&[300], d), [300.0, 67.0, 52.0, 67.0]);
        assert_eq!(
            from_saved(&[300, 80, 60, 70, 99], d),
            [300.0, 80.0, 60.0, 70.0]
        );
        // Under the least a drag leaves, or absurdly wide: the default.
        assert_eq!(
            from_saved(&[0, 5, 100_000, 70], d),
            [191.0, 67.0, 52.0, 70.0]
        );
        // What was saved loads back as it was.
        let w = [250.0, 40.0, 120.0, 16.0];
        assert_eq!(from_saved(&to_saved(&w, &d), d), w);
    }
}
