//! What the soft keyboard is told of a long text box. The library between the app and Android's
//! keyboard (GameTextInput) has room for 64 KiB of text and doesn't cope with more. A box may
//! hold more (hundreds of pasted links), so the keyboard gets the part of such a text round the
//! cursor, and what it changes there goes into the box's own text, which stays whole.
//!
//! Offsets are characters, as egui's cursors are.

use unicode_segmentation::GraphemeCursor;

/// A text this long at most is told whole (bytes, as [`java_len`] counts).
const WHOLE: usize = 32 * 1024;
/// A part told grows as the keyboard types into it, to this size; then a new one is cut. The
/// rest of the 64 KiB is room for what one change brings (a paste from the keyboard).
const KEEP: usize = 48 * 1024;
/// The text on each side of the cursor in a part.
const SIDE: usize = 8 * 1024;
/// The longest selection told whole.
const SELECTED: usize = 16 * 1024;
/// The cursor this near a cut (characters) has a new part made round it.
const MARGIN: usize = 256;

/// The bytes `c` takes in Java's modified UTF-8, which the buffer holds: two for a NUL, six for
/// a character outside the basic plane (an emoji).
fn java_len_of(c: char) -> usize {
    match c {
        '\0' => 2,
        c if c.len_utf8() == 4 => 6,
        c => c.len_utf8(),
    }
}

/// The bytes `text` takes in the keyboard's buffer.
fn java_len(text: &str) -> usize {
    text.chars().map(java_len_of).sum()
}

/// Whether `text` is too long to be told whole.
pub fn is_long(text: &str) -> bool {
    java_len(text) > WHOLE
}

/// The byte offset of character `n` of `text` (its end when it has fewer).
fn byte_at(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

/// The part of a box's text the keyboard is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Where it starts in the box's text.
    pub start: usize,
    pub text: String,
}

/// The part of `text` to tell for the cursor or selection `sel`: all of it, or what is round
/// the selection (round its end, where it is too long itself), cut between whole characters as
/// a reader sees them (an emoji of several, a letter with its marks).
pub fn part(text: &str, sel: (usize, usize)) -> Part {
    if !is_long(text) {
        return Part {
            start: 0,
            text: text.to_owned(),
        };
    }
    let to = byte_at(text, sel.1);
    let from = byte_at(text, sel.0).min(to);
    let from = if java_len(&text[from..to]) <= SELECTED {
        from
    } else {
        to
    };
    // As many characters as fit in SIDE, back from the selection and on from it.
    let fits = |room: &mut usize, c: char| {
        let left = room.checked_sub(java_len_of(c));
        *room = left.unwrap_or_default();
        left.map(|_| c.len_utf8())
    };
    let back: usize = text[..from].chars().rev().scan(SIDE, fits).sum();
    let on: usize = text[to..].chars().scan(SIDE, fits).sum();
    let (cut_a, cut_b) = (from - back, to + on);
    // Moved towards the cursor to a whole character's edge, never past it.
    let whole = |at: usize| {
        GraphemeCursor::new(at, text.len(), true)
            .is_boundary(text, 0)
            .unwrap_or(true)
    };
    let a = text[cut_a..from]
        .char_indices()
        .map(|(i, _)| cut_a + i)
        .find(|at| whole(*at))
        .unwrap_or(cut_a);
    let b = if whole(cut_b) {
        cut_b
    } else {
        text[to..cut_b]
            .char_indices()
            .rev()
            .map(|(i, _)| to + i)
            .find(|at| *at > to && whole(*at))
            .unwrap_or(cut_b)
    };
    Part {
        start: text[..a].chars().count(),
        text: text[a..b].to_owned(),
    }
}

/// Whether the keyboard, holding `held` from `start` on, may go on with it for the box's `text`
/// and selection `sel`: it is still what stands there, with room, and the cursor isn't near a
/// cut.
pub fn holds(text: &str, sel: (usize, usize), start: usize, held: &str) -> bool {
    if !is_long(text) {
        return start == 0 && held == text;
    }
    let at = byte_at(text, start);
    if !text[at..].starts_with(held) || java_len(held) > KEEP {
        return false;
    }
    let end = start + held.chars().count();
    let near = (start > 0 && sel.0 < start + MARGIN)
        || (at + held.len() < text.len() && sel.1 + MARGIN > end);
    // Near a cut whatever is told (a selection longer than a part): the same part again is no
    // news.
    !near
        || part(text, sel)
            == (Part {
                start,
                text: held.to_owned(),
            })
}

/// The box's selection `sel` within the part `held` from `start` on: what of it is there.
pub fn sel_within(sel: (usize, usize), start: usize, held: &str) -> (usize, usize) {
    let len = held.chars().count();
    let at = |n: usize| n.saturating_sub(start).min(len);
    (at(sel.0), at(sel.1))
}

/// What the keyboard changed, holding `held` from `start` on and now `now`: the characters of
/// the box's text it replaced (`lo..hi`) and what came there. With a selection longer than the
/// part, what replaced the selected text there replaces all that is selected.
pub fn edit(sel: (usize, usize), start: usize, held: &str, now: &str) -> (usize, usize, String) {
    let end = start + held.chars().count();
    if sel.0 < start || sel.1 > end {
        let (a, b) = sel_within(sel, start, held);
        let (before, after) = (&held[..byte_at(held, a)], &held[byte_at(held, b)..]);
        if let Some(came) = now
            .strip_prefix(before)
            .and_then(|rest| rest.strip_suffix(after))
        {
            return (sel.0, sel.1, came.to_owned());
        }
    }
    let (lo, hi, came) = super::typed_edit(held, now);
    (start + lo, start + hi, came)
}

/// Whether `now` is still what the keyboard held (`before`) when it was told `told`, or that
/// typed on: Android's thread hands over what it is told a moment later, and the difference
/// between two parts of a text is nothing anyone typed.
pub fn not_yet_told(before: &str, told: &str, now: &str) -> bool {
    let size = |old: &str| {
        let (lo, hi, came) = super::typed_edit(old, now);
        hi - lo + came.chars().count()
    };
    now != told && (now == before || size(before) < size(told))
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;

    /// GameTextInput's buffer (DEFAULT_MAX_STRING_SIZE), its closing NUL included.
    const BUFFER: usize = 1 << 16;
    const FAMILY: &str = "👨‍👩‍👧‍👦";

    /// Long texts of many lines: links, emoji of several characters, Arabic with its marks, and
    /// all of them.
    fn texts() -> Vec<String> {
        let lines = |one: &dyn Fn(usize) -> String| (0..6000).map(one).collect::<String>();
        vec![
            lines(&|k| format!("https://example.com/files/{k}.zip\n")),
            lines(&|k| format!("{FAMILY}{k}👍🏽🇹🇳")),
            lines(&|k| format!("مُحَمَّدٌ {k} تَحْمِيل ")),
            lines(&|k| format!("a{FAMILY}شَدَّة{k}e\u{301}\n")),
        ]
    }

    fn splice(text: &str, (lo, hi, came): &(usize, usize, String)) -> String {
        let (a, b) = (byte_at(text, *lo), byte_at(text, *hi));
        format!("{}{came}{}", &text[..a], &text[b..])
    }

    #[test]
    fn a_short_text_is_told_whole() {
        for text in ["", "https://example.com/a", "é😀 شَدَّة"] {
            let n = text.chars().count();
            let p = part(text, (n, n));
            assert_eq!((p.start, p.text.as_str()), (0, text));
            assert!(holds(text, (n, n), 0, text));
            assert!(!holds(&format!("{text}x"), (n, n), 0, text));
        }
    }

    /// The keyboard's part of a long text fits its buffer, holds the cursor, and is cut between
    /// whole characters, wherever the cursor is.
    #[test]
    fn a_long_text_is_told_round_the_cursor() {
        for text in texts() {
            assert!(java_len(&text) >= BUFFER);
            // The byte offsets between two whole characters.
            let mut edges: std::collections::HashSet<usize> =
                text.grapheme_indices(true).map(|(i, _)| i).collect();
            edges.insert(text.len());
            let n = text.chars().count();
            // Many places near the middle: the cuts fall on every kind of character.
            let places = [0, 1, n - 1, n].into_iter().chain(n / 2..n / 2 + 40);
            for c in places {
                let p = part(&text, (c, c));
                assert!(java_len(&p.text) <= WHOLE);
                let a = byte_at(&text, p.start);
                assert!(text[a..].starts_with(&p.text));
                assert!(edges.contains(&a) && edges.contains(&(a + p.text.len())));
                let (at, _) = sel_within((c, c), p.start, &p.text);
                assert_eq!(p.start + at, c, "the cursor is in the part");
                assert!(holds(&text, (c, c), p.start, &p.text));
                // Android counts UTF-16 units: there and back it is the same place.
                let (u, _) = crate::android::utf16_span(&p.text, (at, at));
                assert_eq!(crate::android::chars_at_utf16(&p.text, u), at);
            }
        }
    }

    /// Typing, deleting and correcting at the start, in the middle and at the end change that
    /// place of the box's text and nothing else.
    #[test]
    fn what_the_keyboard_changes_leaves_the_rest() {
        for text in texts() {
            let n = text.chars().count();
            for c in [0, n / 2, n] {
                let p = part(&text, (c, c));
                let (at, _) = sel_within((c, c), p.start, &p.text);
                let cut = byte_at(&p.text, at);
                for came in ["x", "😀", "شَدَّة", "two words"] {
                    let now = format!("{}{came}{}", &p.text[..cut], &p.text[cut..]);
                    let whole = byte_at(&text, c);
                    let want = format!("{}{came}{}", &text[..whole], &text[whole..]);
                    let change = edit((c, c), p.start, &p.text, &now);
                    assert_eq!(splice(&text, &change), want);
                    // The keyboard goes on with its part, the word it composes undisturbed.
                    let after = c + came.chars().count();
                    assert!(holds(&want, (after, after), p.start, &now));
                }
                if c > 0 {
                    let gone = byte_at(&p.text, at - 1);
                    let now = format!("{}{}", &p.text[..gone], &p.text[cut..]);
                    let change = edit((c, c), p.start, &p.text, &now);
                    let (a, b) = (byte_at(&text, c - 1), byte_at(&text, c));
                    assert_eq!(
                        splice(&text, &change),
                        format!("{}{}", &text[..a], &text[b..])
                    );
                }
            }
        }
    }

    /// The cursor moved near a cut, or a part grown too long: a new part.
    #[test]
    fn a_new_part_when_the_old_one_no_longer_does() {
        let text = &texts()[0];
        let n = text.chars().count();
        let p = part(text, (n / 2, n / 2));
        for c in [p.start + 1, p.start + p.text.chars().count() - 1, 0, n] {
            assert!(!holds(text, (c, c), p.start, &p.text));
        }
        assert!(!holds(text, (n, n), 0, text));
        // Another text at that place (Paste, Clear, a look-up).
        assert!(!holds(
            &text.replace("files", "music"),
            (n / 2, n / 2),
            p.start,
            &p.text
        ));
    }

    /// All selected, longer than a part: typing replaces it all and Backspace deletes it all,
    /// as the screen shows it selected.
    #[test]
    fn a_selection_longer_than_the_part_is_replaced_whole() {
        for text in texts() {
            let n = text.chars().count();
            for sel in [(0, n), (10, n - 10)] {
                let p = part(&text, sel);
                assert!(java_len(&p.text) <= WHOLE);
                assert!(holds(&text, sel, p.start, &p.text));
                let (a, b) = sel_within(sel, p.start, &p.text);
                assert!(a < b);
                let (from, to) = (byte_at(&p.text, a), byte_at(&p.text, b));
                for came in ["h", ""] {
                    let now = format!("{}{came}{}", &p.text[..from], &p.text[to..]);
                    assert_eq!(
                        edit(sel, p.start, &p.text, &now),
                        (sel.0, sel.1, came.to_owned())
                    );
                }
            }
        }
    }

    /// The keyboard still holding the part before is no typing; typing on the new part is.
    #[test]
    fn the_part_before_isnt_typing() {
        let text = &texts()[0];
        let n = text.chars().count();
        let (old, new) = (part(text, (0, 0)).text, part(text, (n, n)).text);
        assert!(not_yet_told(&old, &new, &old));
        assert!(not_yet_told(&old, &new, &format!("x{old}")));
        assert!(!not_yet_told(&old, &new, &new));
        assert!(!not_yet_told(&old, &new, &format!("{new}x")));
    }
}
