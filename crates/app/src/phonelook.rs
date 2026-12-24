//! The phone's look beside MDM's own palette (`phonekit.rs` `LIGHT` and `DARK`): two choices on
//! Settings → Look, off to begin with, which go together (#2743):
//!
//! - **the phone's colours**: the palettes Android 12 and later makes from the wallpaper
//!   (`android.R.color.system_accent1_600`…). An older Android has none, so the choice isn't
//!   shown there;
//! - **pure black**: the dark look on #000000, for screens whose black pixels are off.
//!
//! What is made here reaches every part of the app from one place: the phone's parts read
//! [`tones`] through `phonekit::tones`; the parts that read the theme's colours (a type's colour
//! on its tile, a selection, a text box of egui's) get a theme made of the same tones
//! ([`Look::theme`]); the browser's bars, which Android's own views draw, get them with their
//! words ([`browser_tones`]); the launch screen and the time picker by [`Look::word`]. Android
//! colours its notifications with the phone's palette by itself: MDM sets no colour of its own.
//!
//! A wallpaper can be any colour, so no pair is taken on trust: text is moved until it reads at
//! 4.5:1 and a control's edge at 3:1 on each surface it is drawn on ([`fit`]), then every pair is
//! measured ([`unread`]); a palette that still fails is not used.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, RwLock};

use egui::Color32;

use crate::derive::{contrast, mix, readable};
use crate::palette::{CLASSIC, Palette, Theme};
use crate::phonekit::{DARK, LIGHT, Tones};
use crate::settings::Settings;

/// Android's steps of each palette, from white (0) to black (1000).
const STEPS: [u16; 13] = [0, 10, 50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 1000];
type Ramp = [Color32; STEPS.len()];

/// The phone's palettes: `system_accent1`, `system_accent2`, `system_neutral1`,
/// `system_neutral2`, in the order `Look.kt` sends them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct System {
    accent1: Ramp,
    accent2: Ramp,
    neutral1: Ramp,
    neutral2: Ramp,
}

fn at(ramp: &Ramp, step: u16) -> Color32 {
    let i = STEPS.iter().position(|s| *s == step);
    ramp[i.expect("one of Android's steps")]
}

impl System {
    /// What `Look.kt` sends: each palette's steps in turn, `RRGGBB` with commas between.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn parse(text: &str) -> Option<Self> {
        let mut all = Vec::new();
        for part in text.split(',') {
            if part.len() != 6 {
                return None;
            }
            all.push(crate::palette::parse_hex(&format!("#{part}"))?);
        }
        let mut ramps = all.chunks_exact(STEPS.len());
        let mut next = || ramps.next().and_then(|r| Ramp::try_from(r).ok());
        let system = System {
            accent1: next()?,
            accent2: next()?,
            neutral1: next()?,
            neutral2: next()?,
        };
        (all.len() == 4 * STEPS.len()).then_some(system)
    }

    /// Palettes made from one colour, as Android's are from the wallpaper's: for the tests and
    /// for the phone's layout looked at on a desktop.
    #[cfg_attr(target_os = "android", allow(dead_code))]
    pub fn from_seed(seed: Color32) -> Self {
        let grey = Color32::from_gray(0x80);
        System {
            accent1: ramp(seed),
            accent2: ramp(mix(seed, grey, 0.6)),
            neutral1: ramp(mix(seed, grey, 0.92)),
            neutral2: ramp(mix(seed, grey, 0.84)),
        }
    }
}

/// `seed` at each of Android's steps: step `s` has the CIE lightness `100 - s / 10` (10: 99).
fn ramp(seed: Color32) -> Ramp {
    STEPS.map(|step| {
        let l = if step == 10 {
            99.0
        } else {
            100.0 - f32::from(step) / 10.0
        };
        let want = if l > 8.0 {
            ((l + 16.0) / 116.0).powi(3)
        } else {
            l / 903.3
        };
        // From black through the seed to white, luminance only grows: halved to the one wanted.
        let (mut lo, mut hi) = (0.0_f32, 2.0_f32);
        let on_the_way = |t: f32| {
            if t < 1.0 {
                mix(Color32::BLACK, seed, t)
            } else {
                mix(seed, Color32::WHITE, t - 1.0)
            }
        };
        for _ in 0..20 {
            let mid = (lo + hi) / 2.0;
            if crate::derive::luminance(on_the_way(mid)) < want {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        on_the_way(hi)
    })
}

// ---- the tones ------------------------------------------------------------------------------

/// The light tones in the phone's colours, on Material 3's steps. MDM's green (it only starts a
/// download), and the colours of done, waiting and failed, keep their meaning: they stay MDM's.
fn system_light(s: &System) -> Tones {
    let (a1, a2, n1, n2) = (&s.accent1, &s.accent2, &s.neutral1, &s.neutral2);
    Tones {
        surface: at(n1, 10),
        container_low: mix(at(n1, 10), at(n1, 50), 0.6),
        container: at(n1, 50),
        container_high: mix(at(n1, 50), at(n1, 100), 0.5),
        container_highest: at(n1, 100),
        on_surface: at(n1, 900),
        on_surface_variant: at(n2, 700),
        text_tertiary: at(n2, 600),
        outline: at(n2, 500),
        outline_variant: at(n2, 200),
        primary: at(a1, 600),
        on_primary: at(a1, 0),
        primary_container: at(a1, 100),
        on_primary_container: at(a1, 900),
        secondary_container: at(a2, 100),
        on_secondary_container: at(a2, 900),
        progress_track: at(a2, 100),
        inverse: at(n1, 800),
        on_inverse: at(n1, 50),
        inverse_primary: at(a1, 200),
        ..LIGHT
    }
}

/// The dark tones in the phone's colours. The page is a step of Android's own (900), so the
/// launch screen, which can only name a step, has the very same colour.
fn system_dark(s: &System) -> Tones {
    let (a1, a2, n1, n2) = (&s.accent1, &s.accent2, &s.neutral1, &s.neutral2);
    Tones {
        surface: at(n1, 900),
        container_low: mix(at(n1, 900), at(n1, 800), 0.2),
        container: mix(at(n1, 900), at(n1, 800), 0.4),
        container_high: mix(at(n1, 900), at(n1, 800), 0.8),
        container_highest: mix(at(n1, 800), at(n1, 700), 0.4),
        on_surface: at(n1, 100),
        on_surface_variant: at(n2, 200),
        text_tertiary: at(n2, 300),
        outline: at(n2, 400),
        outline_variant: at(n2, 700),
        primary: at(a1, 200),
        on_primary: at(a1, 800),
        primary_container: at(a1, 700),
        on_primary_container: at(a1, 100),
        secondary_container: at(a2, 700),
        on_secondary_container: at(a2, 100),
        progress_track: at(a2, 700),
        inverse: at(n1, 100),
        on_inverse: at(n1, 800),
        inverse_primary: at(a1, 600),
        ..DARK
    }
}

/// Dark tones on pure black: the page and the bars black, what stands on them (a sheet, a card,
/// a field, a file's tile) kept a little above it, or its edges would be lost.
fn on_black(t: Tones) -> Tones {
    Tones {
        surface: Color32::BLACK,
        container_low: Color32::BLACK,
        container: mix(Color32::BLACK, t.container, 0.75),
        container_high: mix(Color32::BLACK, t.container_high, 0.8),
        container_highest: mix(Color32::BLACK, t.container_highest, 0.85),
        ..t
    }
}

/// `ink` moved in lightness until it has `ratio` on each of `faces`.
fn fit(ink: Color32, faces: &[Color32], ratio: f32) -> Color32 {
    // Twice: the step taken for one face is seen by those before it.
    let twice = faces.iter().chain(faces);
    twice.fold(ink, |ink, face| readable(ink, *face, ratio))
}

/// The tones with each text, icon and edge made to read where it is drawn.
fn fitted(t: Tones) -> Tones {
    let pages = [
        t.surface,
        t.container_low,
        t.container,
        t.container_high,
        t.container_highest,
    ];
    let primary = fit(fit(t.primary, &pages, 4.5), &[t.progress_track], 3.0);
    Tones {
        on_surface: fit(t.on_surface, &pages, 4.5),
        on_surface_variant: fit(t.on_surface_variant, &pages, 4.5),
        text_tertiary: fit(t.text_tertiary, &pages, 4.5),
        outline: fit(t.outline, &pages[..3], 3.0),
        primary,
        on_primary: fit(t.on_primary, &[primary], 4.5),
        on_primary_container: fit(t.on_primary_container, &[t.primary_container], 4.5),
        on_secondary_container: fit(t.on_secondary_container, &[t.secondary_container], 4.5),
        success: fit(t.success, &pages, 4.5),
        warning: fit(t.warning, &pages, 4.5),
        error: fit(t.error, &pages, 4.5),
        on_inverse: fit(t.on_inverse, &[t.inverse], 4.5),
        inverse_primary: fit(t.inverse_primary, &[t.inverse], 4.5),
        ..t
    }
}

/// The pairs of `t` that don't read, with their contrast: none in a look that is used.
fn unread(t: &Tones) -> Vec<String> {
    let pages = [
        t.surface,
        t.container_low,
        t.container,
        t.container_high,
        t.container_highest,
    ];
    let pairs: [(&str, Color32, &[Color32], f32); 17] = [
        ("on_surface", t.on_surface, &pages, 4.5),
        ("on_surface_variant", t.on_surface_variant, &pages, 4.5),
        ("text_tertiary", t.text_tertiary, &pages, 4.5),
        ("primary", t.primary, &pages, 4.5),
        ("success", t.success, &pages, 4.5),
        ("warning", t.warning, &pages, 4.5),
        ("error", t.error, &pages, 4.5),
        ("on_primary", t.on_primary, &[t.primary], 4.5),
        (
            "on_primary_container",
            t.on_primary_container,
            &[t.primary_container],
            4.5,
        ),
        (
            "on_secondary_container",
            t.on_secondary_container,
            &[t.secondary_container],
            4.5,
        ),
        ("on_go", t.on_go, &[t.go], 4.5),
        ("on_error", t.on_error, &[t.error], 4.5),
        (
            "on_error_container",
            t.on_error_container,
            &[t.error_container],
            4.5,
        ),
        ("on_inverse", t.on_inverse, &[t.inverse], 4.5),
        ("inverse_primary", t.inverse_primary, &[t.inverse], 4.5),
        ("outline", t.outline, &pages[..3], 3.0),
        ("a progress bar's fill", t.primary, &[t.progress_track], 3.0),
    ];
    let mut out = Vec::new();
    for (name, ink, faces, need) in pairs {
        for face in faces {
            let has = contrast(ink, *face);
            if has < need {
                out.push(format!("{name} on {face:?}: {has:.2}"));
            }
        }
    }
    out
}

// ---- a look ---------------------------------------------------------------------------------

/// A look of the phone other than MDM's own: its light and its dark tones, and what they were
/// made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    system: bool,
    black: bool,
    light: Tones,
    dark: Tones,
}

/// The id of the theme that carries a look to what reads the theme's colours ([`Look::theme`]).
const THEME: &str = "phone-look";

impl Look {
    /// The look of these choices; None: MDM's own. `system`: the phone's colours, when they are
    /// chosen and the phone has them.
    fn new(system: Option<&System>, black: bool) -> Option<Self> {
        let system = system.and_then(|s| {
            let (light, dark) = (fitted(system_light(s)), fitted(system_dark(s)));
            let wrong = [unread(&light), unread(&dark)].concat();
            if wrong.is_empty() {
                return Some((light, dark));
            }
            tracing::warn!("the phone's colours aren't used, they don't read: {wrong:?}");
            None
        });
        if system.is_none() && !black {
            return None;
        }
        let (light, dark) = system.unwrap_or((LIGHT, DARK));
        Some(Look {
            system: system.is_some(),
            black,
            light,
            dark: if black { fitted(on_black(dark)) } else { dark },
        })
    }

    fn tones(&self, dark: bool) -> &Tones {
        if dark { &self.dark } else { &self.light }
    }

    /// The look as a theme: a mode that is MDM's own keeps the classic colours it has today.
    fn theme(&self) -> Theme {
        let light = if self.light == LIGHT {
            CLASSIC.light
        } else {
            palette(&self.light)
        };
        Theme {
            id: Cow::Borrowed(THEME),
            name: Cow::Borrowed(THEME),
            light,
            dark: palette(&self.dark),
            ..CLASSIC.clone()
        }
    }

    /// What `Look.kt` keeps for what Android draws before the app does, or beside it (the launch
    /// screen, the window under the page, the time picker): which look, then the page's and a
    /// dialog's colours, light and dark.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    fn word(&self) -> String {
        let kind = match (self.system, self.black) {
            (true, true) => "phone-black",
            (true, false) => "phone",
            _ => "black",
        };
        let hex = crate::palette::to_hex;
        [
            kind.to_owned(),
            hex(self.light.surface),
            hex(self.dark.surface),
            hex(self.light.container),
            hex(self.dark.container),
        ]
        .join(";")
    }
}

/// The theme's colours made of `t`: what the phone still draws with them (a type on its tile, a
/// selection, the older buttons, tooltips, the progress window's bar).
fn palette(t: &Tones) -> Palette {
    // A selection stays under text of either ink (the page's, or its own), so it leans to the
    // page rather than being the accent itself, and still shows at 3:1.
    let selection = fit(t.primary_container, &[t.surface, t.container], 3.0);
    let selection_text = fit(t.on_primary_container, &[selection], 4.5);
    let mut p = crate::derive::derive(&crate::derive::Seeds {
        background: t.surface,
        surface: t.container,
        header: t.container_low,
        text: t.on_surface,
        accent: t.primary,
        selection: Some(selection),
        error: t.error,
        warning: t.warning,
        success: t.success,
    });
    p.selection_text = selection_text;
    p.egui_selection_text = selection_text;
    p.muted = t.on_surface_variant;
    // The tile a type is written on.
    for ink in [
        &mut p.phone_kind_video,
        &mut p.phone_kind_program,
        &mut p.phone_kind_torrent,
        &mut p.phone_kind_compressed,
        &mut p.phone_kind_music,
        &mut p.phone_kind_document,
    ] {
        *ink = fit(*ink, &[t.surface, t.container, t.container_high], 4.5);
    }
    p
}

// ---- the look in use ------------------------------------------------------------------------

/// The look in use; None: MDM's own. Read many times a frame, so whether there is one at all is
/// asked first, without the lock.
static LOOK: RwLock<Option<Look>> = RwLock::new(None);
static IN_USE: AtomicBool = AtomicBool::new(false);
/// What Settings → Look chose: the phone's colours, pure black.
static CHOSEN: Mutex<(bool, bool)> = Mutex::new((false, false));
/// The phone has colours to give.
static OFFERED: AtomicBool = AtomicBool::new(false);
/// The look whose theme was made the active one.
static APPLIED: Mutex<Option<Look>> = Mutex::new(None);

/// The phone's tones now, dark or light.
pub fn tones(dark: bool) -> Tones {
    let own = if dark { DARK } else { LIGHT };
    if !IN_USE.load(Ordering::Acquire) {
        return own;
    }
    LOOK.read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map_or(own, |l| *l.tones(dark))
}

/// The phone's palettes now: Android's (None before Android 12). On a desktop looked at with
/// `MDM_PHONE`, those made from `MDM_PHONE_COLORS=#rrggbb`.
fn system_now() -> Option<System> {
    #[cfg(target_os = "android")]
    return crate::android::query("colors", None)
        .as_deref()
        .and_then(System::parse);
    #[cfg(not(target_os = "android"))]
    std::env::var("MDM_PHONE_COLORS")
        .ok()
        .and_then(|v| crate::palette::parse_hex(&v))
        .map(System::from_seed)
}

/// The look made again from the choices and the phone's palettes as they are now.
fn refresh() -> Option<Look> {
    let (system, black) = *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner);
    let palettes = system_now();
    OFFERED.store(palettes.is_some(), Ordering::Relaxed);
    let look = Look::new(palettes.as_ref().filter(|_| system), black);
    let mut now = LOOK.write().unwrap_or_else(PoisonError::into_inner);
    if *now != look {
        *now = look;
        IN_USE.store(look.is_some(), Ordering::Release);
    }
    look
}

/// The look follows the settings and the phone (a new wallpaper): asked with the theme's own
/// check, in the frame Android's change woke or at most 2 s later. True when the theme changed
/// (the caller applies it, as for a theme picked).
pub fn follow(settings: &Settings, ctx: &egui::Context) -> bool {
    if !crate::app::phone::active(ctx) {
        return false;
    }
    *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner) =
        (settings.phone_system_colors, settings.phone_pure_black);
    let look = refresh();
    #[cfg(target_os = "android")]
    crate::android::look(look.as_ref().map_or("mdm".to_owned(), Look::word));
    let mut applied = APPLIED.lock().unwrap_or_else(PoisonError::into_inner);
    // Another theme was made active meanwhile (settings imported): the look goes over it.
    let ours = crate::theme::current().id == THEME;
    if *applied == look && ours == look.is_some() {
        return false;
    }
    *applied = look;
    match look {
        Some(l) => crate::theme::set(l.theme()),
        None => {
            crate::theme::pick(&crate::theme::selected(), ctx);
        }
    }
    true
}

/// The tones the browser's views draw with, by the names they read them by (`BrowserUi.kt`
/// `Tokens`), light and dark; None: MDM's own, which are in its resources. The phone's palettes
/// are read again: while the browser is in front the app draws no frame, and so follows nothing.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn browser_tones() -> Option<serde_json::Value> {
    refresh().map(|l| by_name(&l))
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn by_name(look: &Look) -> serde_json::Value {
    let named = |t: &Tones| {
        let roles = [
            ("surface", t.surface),
            ("container", t.container),
            ("container_high", t.container_high),
            ("on_surface", t.on_surface),
            ("on_surface_variant", t.on_surface_variant),
            ("outline", t.outline),
            ("outline_variant", t.outline_variant),
            ("primary", t.primary),
            ("on_primary", t.on_primary),
            ("secondary_container", t.secondary_container),
            ("go", t.go),
            ("on_go", t.on_go),
            ("error", t.error),
            ("inverse", t.inverse),
            ("on_inverse", t.on_inverse),
            ("inverse_primary", t.inverse_primary),
        ];
        serde_json::Value::Object(
            roles
                .into_iter()
                .map(|(k, c)| (k.to_owned(), crate::palette::to_hex(c).into()))
                .collect(),
        )
    };
    serde_json::json!({ "light": named(&look.light), "dark": named(&look.dark) })
}

// ---- Settings → Look ------------------------------------------------------------------------

/// The two choices' names, as Settings' search finds them too.
// i18n: the phone's Settings → Look: a switch; MDM takes the colours Android makes from the wallpaper (Material You)
pub const COLORS: &str = crate::i18n::mark("Use the phone's colours");
// i18n: the phone's Settings → Look: a switch; the dark look's background is pure black (for OLED screens)
pub const BLACK: &str = crate::i18n::mark("Pure black");

/// Whether the phone has colours to give (Android 12 and later): the choice is shown.
pub fn offered() -> bool {
    OFFERED.load(Ordering::Relaxed)
}

/// The two switches under the theme's cards; the settings a tap asks for.
pub fn rows(ui: &mut egui::Ui, s: &Settings) -> Option<Settings> {
    use crate::phonekit::{Row, Trailing, row};
    let mut new = None;
    ui.add_space(8.0);
    if offered() {
        let r = Row::new(crate::i18n::t(COLORS))
            // i18n: the phone's Settings → Look, under "Use the phone's colours"
            .summary(crate::i18n::t(
                "The colours Android makes from your wallpaper",
            ))
            .trailing(Trailing::Switch(s.phone_system_colors));
        if row(ui, egui::Id::unique("phone-look-colors"), &r).clicked() {
            new = Some(Settings {
                phone_system_colors: !s.phone_system_colors,
                ..s.clone()
            });
        }
    }
    // Nothing to see of it while Light is chosen: greyed, and kept for when it isn't.
    let r = Row::new(crate::i18n::t(BLACK))
        // i18n: the phone's Settings → Look, under "Pure black"
        .summary(crate::i18n::t("A black background in the dark look"))
        .trailing(Trailing::Switch(s.phone_pure_black))
        .enabled(s.always_dark || s.dark_mode_support);
    if row(ui, egui::Id::unique("phone-look-black"), &r).clicked() {
        new = Some(Settings {
            phone_pure_black: !s.phone_pure_black,
            ..s.clone()
        });
    }
    if new.is_some() {
        crate::phonekit::haptic();
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wallpapers of every hue, vivid, dull, dark and pale, and the ones with no hue at all.
    fn seeds() -> Vec<Color32> {
        let mut out = vec![Color32::BLACK, Color32::WHITE, Color32::from_gray(0x80)];
        for hue in 0..36 {
            for (s, v) in [(1.0, 1.0), (1.0, 0.35), (0.5, 0.7), (0.15, 0.95)] {
                out.push(egui::ecolor::Hsva::new(hue as f32 / 36.0, s, v, 1.0).into());
            }
        }
        out
    }

    /// Every colour made from any wallpaper reads (text 4.5:1, edges 3:1), light, dark and on
    /// black, and none of them is refused.
    #[test]
    fn every_wallpapers_colours_read() {
        for seed in seeds() {
            let system = System::from_seed(seed);
            for black in [false, true] {
                let look = Look::new(Some(&system), black).unwrap();
                assert!(look.system, "{seed:?} was refused");
                for t in [&look.light, &look.dark] {
                    assert_eq!(unread(t), Vec::<String>::new(), "{seed:?}, black {black}");
                }
            }
        }
    }

    /// What the phone draws with the theme's colours reads too: text and notes on a page and a
    /// sheet, a selection's text, a type on its tile.
    #[test]
    fn the_themes_colours_read() {
        let mut looks = vec![Look::new(None, true).unwrap()];
        for seed in seeds() {
            let system = System::from_seed(seed);
            looks.extend([false, true].map(|b| Look::new(Some(&system), b).unwrap()));
        }
        for look in looks {
            for t in [&look.light, &look.dark] {
                let p = palette(t);
                let on = |name: &str, ink: Color32, face: Color32, need: f32| {
                    let has = contrast(ink, face);
                    assert!(has >= need, "{name} on {face:?}: {has:.2} ({look:?})");
                };
                for face in [t.surface, t.container] {
                    on("text", p.text, face, 4.5);
                    on("muted", p.muted, face, 4.5);
                    on("error", p.error, face, 4.5);
                    on("selection", p.selection, face, 3.0);
                }
                on("selection.text", p.selection_text, p.selection, 4.5);
                for kind in [
                    p.phone_kind_video,
                    p.phone_kind_program,
                    p.phone_kind_torrent,
                    p.phone_kind_compressed,
                    p.phone_kind_music,
                    p.phone_kind_document,
                ] {
                    on("a type", kind, t.container_high, 4.5);
                }
            }
        }
    }

    /// Neither chosen: MDM's own look, untouched. Pure black alone changes the dark one only.
    #[test]
    fn the_default_look_stays() {
        assert_eq!(Look::new(None, false), None);
        let black = Look::new(None, true).unwrap();
        assert_eq!(black.light, LIGHT);
        assert_eq!(black.theme().light, CLASSIC.light);
        let s = Settings::default();
        assert!(!s.phone_system_colors && !s.phone_pure_black);
    }

    /// Pure black is #000000, on the page and the bars; a sheet, a card and a tile still stand
    /// out from it, each above the last.
    #[test]
    fn pure_black_is_black() {
        let phone = System::from_seed(Color32::from_rgb(0x2E, 0x7D, 0x32));
        for system in [None, Some(&phone)] {
            let t = Look::new(system, true).unwrap().dark;
            assert_eq!(t.surface, Color32::BLACK);
            assert_eq!(t.container_low, Color32::BLACK);
            let lum = crate::derive::luminance;
            assert!(lum(t.container) > 0.0);
            assert!(lum(t.container_high) > lum(t.container));
            assert!(lum(t.container_highest) > lum(t.container_high));
            assert!(palette(&t).dark);
        }
    }

    /// The phone's colours are the phone's: its accent, not MDM's blue; the page is the very step
    /// the launch screen names (`values-v31`, `values-night-v31`); MDM's green stays.
    #[test]
    fn the_phones_colours_are_taken() {
        let red = System::from_seed(Color32::from_rgb(0xC0, 0x20, 0x20));
        let look = Look::new(Some(&red), false).unwrap();
        assert_eq!(look.light.surface, at(&red.neutral1, 10));
        assert_eq!(look.dark.surface, at(&red.neutral1, 900));
        for (t, own) in [(&look.light, LIGHT), (&look.dark, DARK)] {
            assert!(t.primary.r() > t.primary.b(), "{:?}", t.primary);
            assert_eq!((t.go, t.on_go), (own.go, own.on_go));
        }
    }

    /// Palettes that can't be read on (a broken system's: every step the same) leave MDM's own.
    #[test]
    fn palettes_that_dont_read_are_refused() {
        let flat = [Color32::from_gray(0x77); STEPS.len()];
        let broken = System {
            accent1: flat,
            accent2: flat,
            neutral1: flat,
            neutral2: flat,
        };
        assert_eq!(Look::new(Some(&broken), false), None);
        assert_eq!(Look::new(Some(&broken), true), Look::new(None, true));
    }

    /// `Look.kt`'s words read as they were sent; anything else is no palette.
    #[test]
    fn the_phones_palettes_are_read() {
        let system = System::from_seed(Color32::from_rgb(0x1F, 0x63, 0xD6));
        let ramps = [
            system.accent1,
            system.accent2,
            system.neutral1,
            system.neutral2,
        ];
        let sent: Vec<String> = ramps
            .iter()
            .flatten()
            .map(|c| crate::palette::to_hex(*c)[1..].to_owned())
            .collect();
        assert_eq!(System::parse(&sent.join(",")), Some(system));
        assert_eq!(System::parse(""), None);
        assert_eq!(System::parse(&sent[1..].join(",")), None);
        assert_eq!(
            System::parse(&[&sent[..], &sent[..1]].concat().join(",")),
            None
        );
        assert_eq!(
            System::parse(&sent.join(",").replace(&sent[3], "zzzzzz")),
            None
        );
    }

    /// A list of 0.6.1's, which knows neither choice, reads with both off; both are kept.
    #[test]
    fn older_settings_are_read_and_the_choices_kept() {
        let old: Settings =
            serde_json::from_str(r#"{"always_dark":true,"theme":"classic"}"#).unwrap();
        assert!(old.always_dark && !old.phone_system_colors && !old.phone_pure_black);
        let on = Settings {
            phone_system_colors: true,
            phone_pure_black: true,
            ..Settings::default()
        };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&on).unwrap()).unwrap();
        assert!(back.phone_system_colors && back.phone_pure_black);
    }

    fn android_source(path: &str) -> String {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../android/app/src");
        std::fs::read_to_string(root.join(path)).unwrap()
    }

    /// The launch screen of the phone's colours is the page's very colour: the step named in the
    /// resources is the one taken here.
    #[test]
    fn the_launch_screen_has_the_pages_colour() {
        let light = android_source("main/res/values-v31/colors.xml");
        let dark = android_source("main/res/values-night-v31/colors.xml");
        for (source, page, accent) in [
            (light, "system_neutral1_10", "system_accent1_600"),
            (dark, "system_neutral1_900", "system_accent1_200"),
        ] {
            for (name, step) in [("mdm_page_phone", page), ("mdm_primary_phone", accent)] {
                let line = format!("<color name=\"{name}\">@android:color/{step}</color>");
                assert!(source.contains(&line), "{line}");
            }
        }
        assert!(
            android_source("main/res/values-night/colors.xml")
                .contains("<color name=\"mdm_page_black\">#000000</color>")
        );
    }

    /// Every colour the browser's views ask for by name (`BrowserUi.kt`, `tone("…"` and
    /// `inverse("…"`) is sent.
    #[test]
    fn the_browser_gets_every_colour_it_asks_for() {
        let sent = by_name(&Look::new(None, true).unwrap());
        let source = android_source("main/java/com/misterdownloadmanager/android/BrowserUi.kt");
        let asked: Vec<&str> = ["tone(\"", "inverse(\""]
            .iter()
            .flat_map(|call| source.split(call).skip(1))
            .filter_map(|s| s.split('"').next())
            .collect();
        assert!(asked.len() >= 19, "{asked:?}");
        for name in asked {
            for mode in ["light", "dark"] {
                assert!(sent[mode][name].is_string(), "{mode} {name} isn't sent");
            }
        }
    }

    /// The word `Look.kt` keeps: a kind it knows, then four colours.
    #[test]
    fn android_knows_every_kind() {
        let source = android_source("main/java/com/misterdownloadmanager/android/Look.kt");
        let phone = System::from_seed(Color32::from_rgb(0x80, 0x40, 0x90));
        for (system, black) in [(None, true), (Some(&phone), false), (Some(&phone), true)] {
            let word = Look::new(system, black).unwrap().word();
            let parts: Vec<&str> = word.split(';').collect();
            assert_eq!(parts.len(), 5, "{word}");
            assert!(source.contains(&format!("(\"{}\"", parts[0])), "{word}");
            for c in &parts[1..] {
                assert!(crate::palette::parse_hex(c).is_some(), "{word}");
            }
        }
    }
}
