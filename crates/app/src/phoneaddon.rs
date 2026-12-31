//! The phone's Settings → Browser add-on (#2743): the browsers whose add-on hands its downloads
//! to MDM, each one disconnected by a tap (once confirmed), and the code that connects another.

use super::phoneoptions::{MoreEdit, MoreTap, note};
use super::*;
use crate::addon::browsers;
use crate::app::phone::Ico;
use crate::phonekit::{self as kit, Dialog, Row, Style, Type};

/// The question before a browser is disconnected.
pub(crate) fn disconnect_dialog(id: u32) -> Dialog {
    let name = browsers(|b| b.list().iter().find(|b| b.id == id).map(|b| b.name.clone()))
        .unwrap_or_default();
    Dialog::confirm(
        &crate::i18n::fmt(
            // i18n: the phone's question before a browser's add-on is disconnected; {browser} is a name such as Firefox
            crate::i18n::t("Disconnect {browser}?"),
            &[("browser", &crate::i18n::isolate(&name))],
        ),
        // i18n: the phone's question before a browser's add-on is disconnected: what it means
        crate::i18n::t(
            "Its add-on can't send downloads here any more. The downloads already in the list stay.",
        ),
        // i18n: verb: the button that disconnects a browser's add-on from MDM
        crate::i18n::t("Disconnect"),
        true,
    )
}

/// The code in one line of its own, its groups kept whole, large enough to copy by eye.
fn code_card(ui: &mut Ui, code: &str) {
    let t = kit::tones();
    let w = ui.available_width();
    let mut font = Type::TitleLarge.font();
    font.family = egui::FontFamily::Monospace;
    // Four groups, then three: 28 letters don't fit a phone's width in one line.
    let groups: Vec<&str> = code.split('-').collect();
    let shown = format!("{}\n{}", groups[..groups.len().min(4)].join("-"), {
        groups[groups.len().min(4)..].join("-")
    });
    let inner = w - 4.0 * kit::dp::MARGIN;
    // Laid out from its left in every language: `kit::layout` starts at the right in Arabic, and
    // the code, placed by its left edge, would stand off the card.
    let lay = |ui: &Ui, font: egui::FontId| {
        let job = egui::text::LayoutJob::simple(shown.clone(), font, t.on_surface, f32::INFINITY);
        ui.painter().layout_job(job)
    };
    let mut g = lay(ui, font.clone());
    if g.size().x > inner {
        font.size *= inner / g.size().x;
        g = lay(ui, font);
    }
    let size = g.size();
    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, size.y + 40.0), egui::Sense::hover());
    let card = r.shrink2(egui::vec2(kit::dp::MARGIN, 4.0));
    ui.painter().rect_filled(card, 12.0, t.container_high);
    // A code reads from left to right in every language.
    ui.painter().galley(
        egui::pos2(
            card.center().x - size.x / 2.0,
            card.center().y - size.y / 2.0,
        ),
        g,
        t.on_surface,
    );
    crate::winui::expose(&resp, egui::Role::Label, code, true, None);
}

impl App {
    /// The page's rows.
    pub(crate) fn addon_rows(&mut self, ui: &mut Ui) -> MoreTap {
        let mut tap = MoreTap::None;
        let (list, code) = browsers(|b| (b.list().to_vec(), b.shown_code()));
        let full = list.len() >= mdm_remote::addon::MAX_BROWSERS;
        note(
            ui,
            // i18n: the phone's Settings → Browser add-on: what the page is for
            crate::i18n::t(
                "With Mister Download Manager's add-on, Firefox and other browsers on this phone that take add-ons send their downloads here. Each one is asked about first.",
            ),
            false,
        );
        // i18n: the phone's Settings → Browser add-on: the heading over the browsers connected
        kit::section_header(ui, crate::i18n::t("Connected browsers"));
        if list.is_empty() {
            // i18n: the phone's Settings → Browser add-on: no browser is connected
            let r = Row::new(crate::i18n::t("None yet")).enabled(false);
            kit::row(ui, egui::Id::unique("phone-addon-none"), &r);
        }
        for b in &list {
            let since = chrono::DateTime::from_timestamp(b.added, 0)
                .map(|t| t.with_timezone(&chrono::Local).date_naive())
                .map(crate::regional::short_date)
                .unwrap_or_default();
            let since = crate::i18n::fmt(
                // i18n: the phone's Settings → Browser add-on: under a browser's name, the date it was connected; a tap disconnects it
                crate::i18n::t("Connected on {date}. Tap to disconnect."),
                &[("date", &crate::i18n::isolate(&since))],
            );
            let r = Row::new(&b.name).summary(&since).icon(Ico::Globe);
            if kit::row(ui, egui::Id::unique(("phone-addon-browser", b.id)), &r).clicked() {
                tap = MoreTap::Edit(MoreEdit::Browser(b.id));
            }
        }
        // i18n: the phone's Settings → Browser add-on: the heading over the steps that connect a browser
        kit::section_header(ui, crate::i18n::t("Connect a browser"));
        let button = |ui: &mut Ui, id: &str, label: &str, style, on| {
            let id = egui::Id::unique(("phone-addon", id));
            kit::wide_button(ui, id, label, style, on, false).clicked()
        };
        let Some((code, left)) = code else {
            let text = if full {
                // i18n: the phone's Settings → Browser add-on: no other browser can be connected until one is disconnected
                crate::i18n::t("As many browsers as possible are connected. Disconnect one first.")
            } else {
                // i18n: the phone's Settings → Browser add-on: how to connect a browser, step 1; the next step comes after the button
                crate::i18n::t(
                    "Install the add-on in the browser, then make a code here and give it to the add-on.",
                )
            };
            note(ui, text, false);
            // i18n: the phone's Settings → Browser add-on: the button that makes the code a browser's add-on is connected with
            let make = crate::i18n::t("Make a code");
            if button(ui, "make", make, Style::Primary, !full) {
                browsers(|b| b.new_code());
            }
            return tap;
        };
        code_card(ui, &code);
        note(
            ui,
            // i18n: the phone's Settings → Browser add-on, under the code: how to connect a browser; "Connect" is the button in the add-on
            crate::i18n::t(
                "In the browser, open the add-on from its menu, paste the code and tap Connect. The browser then asks to open Mister Download Manager: allow it.",
            ),
            false,
        );
        let minutes = (left + 59) / 60;
        note(
            ui,
            &crate::i18n::fmt(
                // i18n: the phone's Settings → Browser add-on, under the code; {minutes} is a number
                crate::i18n::t(
                    "It connects one browser. Minutes left: {minutes}. Keep it to yourself.",
                ),
                &[("minutes", &crate::i18n::integer(minutes as u64))],
            ),
            false,
        );
        // Counted down, and gone at its end, with the page left open.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs((left % 60).max(1) as u64));
        // i18n: the phone's Settings → Browser add-on: the button that copies the code
        let copy = crate::i18n::t("Copy code");
        if button(ui, "copy", copy, Style::Primary, true) {
            kit::haptic();
            crate::copy_secret(ui.ctx(), code);
        }
        // i18n: the phone's Settings → Browser add-on: the button that throws the code shown away
        let cancel = crate::i18n::t("Cancel this code");
        if button(ui, "drop", cancel, Style::Text, true) {
            browsers(|b| b.drop_code());
        }
        tap
    }
}
