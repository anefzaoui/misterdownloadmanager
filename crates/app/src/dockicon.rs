//! macOS: when MDM's icon is in the Dock (Options → General, #2742): always, only while the main
//! window is open, or never, MDM living in the menu bar alone.
//!
//! Out of the Dock, MDM is what macOS calls an accessory app: its windows come to the front and
//! take the keys as before, but macOS leaves it out of Cmd+Tab and shows no menus of it in the
//! screen's menu bar. That is macOS's rule for every app without a Dock icon.
//!
//! The menu bar's icon is then the way back, so the Dock icon stays away only while the menu bar
//! shows MDM's: with that icon turned off, or refused a place, the Dock has it again. Starting
//! MDM again always brings the window back too (`unix::open_events`).
//!
//! What to do is worked out here, on every system for the tests; AppKit is asked in `unix.rs`.
//! Windows and Linux have no Dock icon of a running app to hide: their taskbar shows windows.

#[cfg(any(target_os = "macos", test))]
use crate::settings::Settings;
#[cfg(any(target_os = "macos", test))]
use crate::tray::Icon;
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(any(target_os = "macos", test))]
use std::time::{Duration, Instant};

/// How long the menu bar may show no icon of MDM's before the Dock has it again, the main window
/// open: the icon takes a moment to come as MDM starts, or as it is turned on.
#[cfg(any(target_os = "macos", test))]
const ICON_GRACE: Duration = Duration::from_secs(5);

/// How long MDM keeps its place in front after the Dock icon came or went: macOS takes it a
/// moment later. Short, so that it never takes the front from an app the user goes to next.
#[cfg(target_os = "macos")]
const REFRONT_FOR: Duration = Duration::from_millis(600);

/// When MDM's icon is in the Dock: the user's choice.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dock {
    Always,
    /// Not while the main window is closed (#2370).
    WhileOpen,
    /// Never: the menu bar only.
    Never,
}

#[cfg(any(target_os = "macos", test))]
impl Dock {
    pub const ALL: [Dock; 3] = [Dock::Always, Dock::WhileOpen, Dock::Never];

    /// The choices as Options → General lists them, in [`Dock::ALL`]'s order.
    pub const LABELS: [&str; 3] = [
        // i18n: a choice in a drop-down list, Options → General on macOS: MDM's icon is always in the Dock while MDM runs, as for most Mac apps
        crate::i18n::mark("Keep the icon in the Dock"),
        // i18n: a choice in a drop-down list, Options → General on macOS: closing the main window also hides its Dock icon; downloads continue in the menu bar
        crate::i18n::mark("Hide the Dock icon when closing the main window"),
        MENU_BAR_ONLY,
    ];

    pub fn of(s: &Settings) -> Dock {
        if s.menu_bar_only {
            Dock::Never
        } else if s.hide_dock_on_close {
            Dock::WhileOpen
        } else {
            Dock::Always
        }
    }

    /// The choice saved. The menu bar only includes hiding with the window: an older MDM opening
    /// this list, which knows only that, comes as near to it as it can.
    pub fn save(self, s: &mut Settings) {
        s.menu_bar_only = self == Dock::Never;
        s.hide_dock_on_close = self != Dock::Always;
    }

    /// Whether MDM starts out of the Dock, before the menu bar has said anything of its icon: no
    /// Dock icon comes and goes at each start.
    pub fn starts_out(s: &Settings) -> bool {
        s.tray_icon && Dock::of(s) == Dock::Never
    }
}

// i18n: a choice in a drop-down list, Options → General on macOS: MDM never has a Dock icon, only its icon in the menu bar; macOS then also leaves it out of the Cmd+Tab app switcher (keep "Cmd+Tab", or write it as Mac users of the language know it)
pub const MENU_BAR_ONLY: &str = crate::i18n::mark("Menu bar only: not in the Dock or Cmd+Tab");

/// Keeps the Dock icon as the user chose, as long as there is another way back.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Default)]
pub struct DockIcon {
    /// Since when the menu bar has shown no icon of MDM's.
    gone_since: Option<Instant>,
    /// MDM is out of the Dock for good now ([`Dock::Never`], with an icon in the menu bar).
    menu_bar_only: bool,
    /// The Dock icon came or went while MDM was the active app: the window that had the
    /// keyboard, and until when MDM keeps its place in front.
    #[cfg(target_os = "macos")]
    refront: Option<(crate::unix::KeyWindow, Instant)>,
}

#[cfg(any(target_os = "macos", test))]
impl DockIcon {
    /// Whether the Dock should have MDM's icon at `now`: `icon` what the menu bar says of
    /// MDM's icon there, `hidden` the main window closed to it.
    fn wanted(&mut self, s: &Settings, icon: Icon, hidden: bool, now: Instant) -> bool {
        let there = s.tray_icon && icon == Icon::There;
        if there {
            self.gone_since = None;
        }
        let gone_for = (!there).then(|| now - *self.gone_since.get_or_insert(now));
        // With no window open the Dock is the only way back in sight: no waiting then.
        let waiting = s.tray_icon && !hidden && gone_for.is_some_and(|d| d < ICON_GRACE);
        self.menu_bar_only = Dock::of(s) == Dock::Never && (there || waiting);
        match Dock::of(s) {
            Dock::Always => true,
            Dock::WhileOpen => !(hidden && there),
            Dock::Never => !self.menu_bar_only,
        }
    }

    /// Whether showing the main window leaves the Dock without MDM's icon.
    #[cfg(target_os = "macos")]
    pub fn menu_bar_only(&self) -> bool {
        self.menu_bar_only
    }

    /// At each tick: the Dock as the settings and the menu bar say now, so a change in Options
    /// works at once. `starting`: hidden, and where the window goes isn't known yet
    /// (`App::settle_at_login`): the Dock is left as it is.
    #[cfg(target_os = "macos")]
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        s: &Settings,
        icon: Icon,
        hidden: bool,
        starting: bool,
    ) {
        let now = Instant::now();
        let show = self.wanted(s, icon, hidden, now);
        MENU_BAR_ONLY_NOW.store(self.menu_bar_only, Ordering::Relaxed);
        if starting {
            return;
        }
        let key = crate::unix::macos_key_window();
        if crate::unix::macos_show_in_dock(show) {
            tracing::info!("Dock icon: {}", if show { "shown" } else { "hidden" });
            self.refront = key
                .filter(|_| !hidden && !crate::offscreen())
                .map(|k| (k, now + REFRONT_FOR));
            // The next tick asks: macOS makes the change once this one is over.
            ctx.request_repaint();
        } else if let Some((key, until)) = self.refront {
            if hidden || now >= until {
                self.refront = None;
            } else {
                crate::unix::macos_refront(key);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        // Looked at again while the menu bar's icon is waited for: an idle MDM draws no frame.
        if self.menu_bar_only && self.gone_since.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}

/// [`DockIcon::menu_bar_only`], for the windows drawn apart from the main one.
#[cfg(target_os = "macos")]
static MENU_BAR_ONLY_NOW: AtomicBool = AtomicBool::new(false);

/// Whether the window being drawn is minimized, for "Minimize to the notification area". On macOS
/// egui doesn't see a window minimized while it runs (egui#3494), so there Minimize goes to the
/// Dock; for an MDM that lives in the menu bar only, AppKit is asked, and the window leaves the
/// Dock for the menu bar.
pub fn minimized(ctx: &egui::Context) -> bool {
    #[cfg(target_os = "macos")]
    if MENU_BAR_ONLY_NOW.load(Ordering::Relaxed) {
        return ctx
            .input(|i| i.viewport().title.clone())
            .and_then(|t| crate::unix::macos_window_miniaturized(&t))
            .unwrap_or(false);
    }
    ctx.input(|i| i.viewport().minimized == Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(dock: Dock) -> Settings {
        let mut s = Settings::default();
        dock.save(&mut s);
        s
    }

    /// Each choice is read back as it was saved, over any other; a list of 0.6.1, which knows
    /// only `hide_dock_on_close`, keeps its choice.
    #[test]
    fn each_choice_is_kept_and_older_lists_keep_theirs() {
        for from in Dock::ALL {
            for to in Dock::ALL {
                let mut s = chosen(from);
                to.save(&mut s);
                let json = serde_json::to_string(&s).unwrap();
                let back: Settings = serde_json::from_str(&json).unwrap();
                assert_eq!(Dock::of(&back), to, "{from:?}, then {to:?}");
            }
        }
        let old = |json| Dock::of(&serde_json::from_str::<Settings>(json).unwrap());
        assert_eq!(old("{}"), Dock::Always);
        assert_eq!(old(r#"{"hide_dock_on_close": false}"#), Dock::Always);
        assert_eq!(old(r#"{"hide_dock_on_close": true}"#), Dock::WhileOpen);
        // And an older MDM reading a new list hides it with the window.
        assert!(chosen(Dock::Never).hide_dock_on_close);
        // What a change of settings is listed as is what the choice is called.
        for (dock, key) in [(1, "hide_dock_on_close"), (2, "menu_bar_only")] {
            let named = crate::settingsnames::NAMES
                .iter()
                .find(|(k, _, _)| *k == key);
            assert_eq!(named.unwrap().1, Dock::LABELS[dock]);
        }
    }

    /// The icon in the menu bar: the Dock follows the choice, the window open or closed.
    #[test]
    fn the_dock_follows_the_choice_while_the_menu_bar_shows_the_icon() {
        let now = Instant::now();
        for (dock, open, closed) in [
            (Dock::Always, true, true),
            (Dock::WhileOpen, true, false),
            (Dock::Never, false, false),
        ] {
            let mut d = DockIcon::default();
            let s = chosen(dock);
            assert_eq!(d.wanted(&s, Icon::There, false, now), open, "{dock:?}");
            assert_eq!(d.wanted(&s, Icon::There, true, now), closed, "{dock:?}");
            assert_eq!(d.menu_bar_only, dock == Dock::Never);
        }
    }

    /// Closed, with no icon in the menu bar (refused, or turned off): the Dock has it at once,
    /// whatever the choice, so MDM is never out of reach.
    #[test]
    fn a_closed_window_is_never_out_of_reach() {
        let now = Instant::now();
        for dock in Dock::ALL {
            for icon in [Icon::There, Icon::Unknown, Icon::Gone] {
                for tray_icon in [true, false] {
                    let mut s = chosen(dock);
                    s.tray_icon = tray_icon;
                    let in_dock = DockIcon::default().wanted(&s, icon, true, now);
                    let in_menu_bar = tray_icon && icon == Icon::There;
                    assert!(in_dock || in_menu_bar, "{dock:?} {icon:?} {tray_icon}");
                }
            }
        }
    }

    /// The menu bar only, the window open: the icon is waited for a moment, then the Dock has
    /// MDM's until it comes; turned off by the user, nothing is waited for.
    #[test]
    fn an_open_window_waits_a_moment_for_the_menu_bar() {
        let start = Instant::now();
        let s = chosen(Dock::Never);
        let mut d = DockIcon::default();
        assert!(!d.wanted(&s, Icon::Gone, false, start));
        let late = start + ICON_GRACE;
        assert!(!d.wanted(&s, Icon::Gone, false, late - Duration::from_millis(1)));
        assert!(d.wanted(&s, Icon::Gone, false, late));
        assert!(!d.menu_bar_only);
        // It comes, and goes again: waited for anew.
        assert!(!d.wanted(&s, Icon::There, false, late));
        assert!(!d.wanted(&s, Icon::Gone, false, late + Duration::from_secs(1)));

        let off = Settings {
            tray_icon: false,
            ..chosen(Dock::Never)
        };
        assert!(DockIcon::default().wanted(&off, Icon::Gone, false, start));
        assert!(!Dock::starts_out(&off));
        assert!(Dock::starts_out(&s));
        assert!(!Dock::starts_out(&chosen(Dock::WhileOpen)));
    }

    /// Off macOS, and there while MDM is in the Dock, a window is minimized when egui says so.
    #[test]
    fn minimized_is_what_the_window_says() {
        let ctx = egui::Context::default();
        for said in [None, Some(false), Some(true)] {
            let mut input = egui::RawInput::default();
            input.viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    minimized: said,
                    ..Default::default()
                },
            );
            let mut read = None;
            let mut out = ctx.run_ui(input, |ui| read = Some(minimized(ui.ctx())));
            out.textures_delta.clear();
            assert_eq!(read, Some(said == Some(true)));
        }
    }
}
