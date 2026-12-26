//! Linux, View → Draw with → Vulkan: which graphics driver to start, of those installed.
//!
//! Vulkan's loader starts every driver installed on the computer as soon as a program makes its
//! instance, and keeps them all until the instance goes. The card is picked after that. So on a
//! laptop with an Intel and an NVIDIA card, MDM drew on Intel while NVIDIA's driver stayed open:
//! that card never slept, and the drivers took about 90 MB nobody used.
//!
//! Here the card is told first, from what the kernel says (`/sys/class/drm`), and its driver from
//! the drivers' own description files (`vulkan/icd.d/*.json`, found where the loader looks). The
//! loader is then given that driver alone (unix.rs `vulkan_with_drivers`). Whenever anything is
//! unclear the answer is none, and every driver is started, as before.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A graphics card, as the kernel describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Card {
    /// The kernel's driver for it (`i915`, `amdgpu`, `nvidia`).
    driver: String,
    /// The computer started its screen on it (`boot_vga`).
    boot: bool,
    /// A screen is plugged into one of its outputs (the laptop's own counts).
    screen: bool,
}

/// The cards under `drm` (`/sys/class/drm`): `card0`, `card1`, each with its outputs' states
/// (`card0-eDP-1/status`).
fn cards(drm: &Path) -> Vec<Card> {
    let mut names: Vec<String> = std::fs::read_dir(drm)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    names.sort();
    let is_card = |n: &str| {
        n.strip_prefix("card")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    names
        .iter()
        .filter(|n| is_card(n))
        .filter_map(|card| {
            let device = drm.join(card).join("device");
            let output = format!("{card}-");
            let driver = std::fs::canonicalize(device.join("driver")).ok()?;
            Some(Card {
                driver: driver.file_name()?.to_str()?.to_owned(),
                boot: std::fs::read_to_string(device.join("boot_vga"))
                    .is_ok_and(|s| s.trim() == "1"),
                screen: names.iter().filter(|n| n.starts_with(&output)).any(|n| {
                    std::fs::read_to_string(drm.join(n).join("status"))
                        .is_ok_and(|s| s.trim() == "connected")
                }),
            })
        })
        .collect()
}

/// The card the screen is on: the only card, or the one the computer started on while every
/// screen is plugged into it. A screen on another card (a port wired to it, a card in a box of
/// its own) may be the one that draws the desktop: which one isn't clear then.
fn screen_card(cards: &[Card]) -> Option<&Card> {
    if let [one] = cards {
        return Some(one);
    }
    let mut boot = cards.iter().filter(|c| c.boot);
    let first = boot.next()?;
    let alone = boot.next().is_none() && cards.iter().all(|c| c.screen == c.boot);
    alone.then_some(first)
}

/// How the file names of a kernel driver's Vulkan drivers begin. None for one not known here.
fn libraries(kernel: &str) -> Option<&'static [&'static str]> {
    Some(match kernel {
        // `libvulkan_intel_hasvk.so`, for older cards, included: each takes only its own.
        "i915" | "xe" => &["libvulkan_intel"],
        "amdgpu" => &["libvulkan_radeon", "amdvlk"],
        "nvidia" => &["libGLX_nvidia", "libEGL_nvidia"],
        "nouveau" => &["libvulkan_nouveau"],
        _ => return None,
    })
}

/// Mesa's software renderer, lavapipe.
const LAVAPIPE: &[&str] = &["libvulkan_lvp"];

/// The variables that tell the loader, or a layer of it, which driver or card to take: with one
/// set, the choice is the user's.
fn chosen_by_user(mut names: impl Iterator<Item = OsString>) -> bool {
    names.any(|n| {
        n.to_str().is_some_and(|n| {
            n.starts_with("VK_")
                || n.starts_with("MESA_VK_")
                || n.starts_with("__NV_PRIME")
                || n == "DRI_PRIME"
        })
    })
}

/// The folders the loader reads drivers' descriptions from, in its order.
fn folders(var: impl Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let set_or = |name: &str, default: &str| -> Vec<PathBuf> {
        let value = var(name)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| default.into());
        std::env::split_paths(&value).collect()
    };
    let home = |name: &str, under: &str| -> Option<PathBuf> {
        var(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(var("HOME")?).join(under)))
    };
    let mut out = Vec::new();
    out.extend(home("XDG_CONFIG_HOME", ".config"));
    out.extend(set_or("XDG_CONFIG_DIRS", "/etc/xdg"));
    out.push("/etc".into());
    out.extend(home("XDG_DATA_HOME", ".local/share"));
    out.extend(set_or("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    out.into_iter()
        .filter(|p| p.is_absolute())
        .map(|p| p.join("vulkan/icd.d"))
        .collect()
}

/// The library a driver's description file names: its path, or a bare name for the system to find.
/// None for one that can't be read, or that says it is for another word size.
fn library(description: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(description).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let icd = json.get("ICD")?;
    let bits = if cfg!(target_pointer_width = "64") {
        "64"
    } else {
        "32"
    };
    if icd
        .get("library_arch")
        .and_then(|a| a.as_str())
        .is_some_and(|a| a != bits)
    {
        return None;
    }
    let named = Path::new(icd.get("library_path")?.as_str()?);
    // A path with a folder in it counts from the description's own folder.
    Some(if named.components().count() > 1 {
        description.parent()?.join(named)
    } else {
        named.to_owned()
    })
}

/// The libraries in `folders` whose file name begins with one of `names`, in the loader's order.
fn installed(folders: &[PathBuf], names: &[&str]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for folder in folders {
        let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .filter_map(|e| Some(e.ok()?.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        for lib in files.iter().filter_map(|f| library(f)) {
            let ours = lib
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| names.iter().any(|w| n.starts_with(w)));
            if ours && !out.contains(&lib) {
                out.push(lib);
            }
        }
    }
    out
}

/// The driver libraries to start: `software`'s renderer, or the screen's card's; empty when that
/// isn't clear, and every driver is to be started.
fn drivers_in(drm: &Path, folders: &[PathBuf], software: bool) -> Vec<PathBuf> {
    if software {
        return installed(folders, LAVAPIPE);
    }
    let cards = cards(drm);
    screen_card(&cards)
        .and_then(|c| libraries(&c.driver))
        .map(|names| installed(folders, names))
        .unwrap_or_default()
}

/// [`drivers_in`], on this computer.
#[cfg_attr(not(all(target_os = "linux", gpu)), allow(dead_code))]
pub fn drivers(software: bool) -> Vec<PathBuf> {
    if chosen_by_user(std::env::vars_os().map(|(name, _)| name)) {
        return Vec::new();
    }
    let folders = folders(|name| std::env::var_os(name));
    drivers_in(Path::new("/sys/class/drm"), &folders, software)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(driver: &str, boot: bool, screen: bool) -> Card {
        Card {
            driver: driver.into(),
            boot,
            screen,
        }
    }

    /// A drivers' folder as Ubuntu has it, with NVIDIA's own driver installed.
    #[cfg(unix)]
    fn laptop_drivers(dir: &Path) -> Vec<PathBuf> {
        let icd = dir.join("share/vulkan/icd.d");
        std::fs::create_dir_all(&icd).unwrap();
        for (file, lib) in [
            ("intel_icd.json", "/usr/lib/libvulkan_intel.so"),
            ("intel_hasvk_icd.json", "/usr/lib/libvulkan_intel_hasvk.so"),
            ("lvp_icd.json", "/usr/lib/libvulkan_lvp.so"),
            ("nouveau_icd.json", "/usr/lib/libvulkan_nouveau.so"),
            ("nvidia_icd.json", "libGLX_nvidia.so.0"),
            ("radeon_icd.json", "/usr/lib/libvulkan_radeon.so"),
        ] {
            let text = serde_json::json!({
                "file_format_version": "1.0.0",
                "ICD": { "library_path": lib, "api_version": "1.4.0" }
            });
            std::fs::write(icd.join(file), text.to_string()).unwrap();
        }
        std::fs::write(icd.join("broken.json"), "{").unwrap();
        vec![dir.join("absent"), icd]
    }

    #[test]
    fn the_screens_card_is_the_only_one_or_the_one_started_on() {
        let intel = card("i915", true, true);
        let nvidia = card("nvidia", false, false);
        let both = [nvidia.clone(), intel.clone()];
        assert_eq!(screen_card(&both), Some(&intel));
        assert_eq!(
            screen_card(std::slice::from_ref(&nvidia)),
            Some(&nvidia),
            "one card needs no mark"
        );
        assert_eq!(screen_card(&[]), None);
        // Two cards and no telling them apart: every driver is started, as before.
        assert_eq!(screen_card(&[nvidia.clone(), nvidia]), None);
        assert_eq!(screen_card(&[intel.clone(), intel.clone()]), None);
        // A screen on the other card, there too or there alone, or none seen on either.
        let plugged = card("nvidia", false, true);
        assert_eq!(screen_card(&[intel, plugged.clone()]), None);
        let dark = card("i915", true, false);
        assert_eq!(screen_card(&[dark.clone(), plugged]), None);
        assert_eq!(screen_card(&[dark, card("nvidia", false, false)]), None);
    }

    /// #3361: Intel and NVIDIA in one laptop. Only Intel's drivers are started, never NVIDIA's,
    /// nouveau or the software renderer.
    #[cfg(unix)]
    #[test]
    fn a_laptop_with_two_cards_starts_the_screens_driver_alone() {
        let dir = tempfile::tempdir().unwrap();
        let folders = laptop_drivers(dir.path());
        let drm = dir.path().join("drm");
        for (n, driver, boot) in [(0, "nvidia", "0\n"), (1, "i915", "1\n")] {
            let device = drm.join(format!("card{n}/device"));
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("boot_vga"), boot).unwrap();
            let kernel = dir.path().join("drivers").join(driver);
            std::fs::create_dir_all(&kernel).unwrap();
            std::os::unix::fs::symlink(&kernel, device.join("driver")).unwrap();
        }
        // An output and a render node aren't cards.
        for (output, status) in [
            ("card0-HDMI-A-1", "disconnected\n"),
            ("card1-DP-1", "disconnected\n"),
            ("card1-eDP-1", "connected\n"),
        ] {
            std::fs::create_dir_all(drm.join(output)).unwrap();
            std::fs::write(drm.join(output).join("status"), status).unwrap();
        }
        std::fs::create_dir_all(drm.join("renderD128")).unwrap();
        assert_eq!(
            cards(&drm),
            [card("nvidia", false, false), card("i915", true, true)]
        );
        assert_eq!(
            drivers_in(&drm, &folders, false),
            [
                PathBuf::from("/usr/lib/libvulkan_intel_hasvk.so"),
                PathBuf::from("/usr/lib/libvulkan_intel.so"),
            ]
        );
        assert_eq!(
            drivers_in(&drm, &folders, true),
            [PathBuf::from("/usr/lib/libvulkan_lvp.so")]
        );
        // A monitor on NVIDIA's port: every driver, as before.
        std::fs::write(drm.join("card0-HDMI-A-1/status"), "connected\n").unwrap();
        assert!(drivers_in(&drm, &folders, false).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn each_card_has_its_own_driver_and_an_unknown_one_none() {
        let dir = tempfile::tempdir().unwrap();
        let folders = laptop_drivers(dir.path());
        let of = |kernel| installed(&folders, libraries(kernel).unwrap());
        assert_eq!(of("nvidia"), [PathBuf::from("libGLX_nvidia.so.0")]);
        assert_eq!(
            of("nouveau"),
            [PathBuf::from("/usr/lib/libvulkan_nouveau.so")]
        );
        assert_eq!(
            of("amdgpu"),
            [PathBuf::from("/usr/lib/libvulkan_radeon.so")]
        );
        assert_eq!(libraries("vmwgfx"), None);
        // No card at all: nothing is chosen.
        assert!(drivers_in(&dir.path().join("no-drm"), &folders, false).is_empty());
    }

    #[test]
    fn a_description_says_where_its_library_is() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.json");
        let says = |icd: serde_json::Value| {
            std::fs::write(&file, serde_json::json!({ "ICD": icd }).to_string()).unwrap();
            library(&file)
        };
        assert_eq!(
            says(serde_json::json!({ "library_path": "../lib/libvulkan_lvp.so" })),
            Some(dir.path().join("../lib/libvulkan_lvp.so"))
        );
        assert_eq!(
            says(serde_json::json!({ "library_path": "libvulkan_lvp.so" })),
            Some(PathBuf::from("libvulkan_lvp.so"))
        );
        assert_eq!(
            says(serde_json::json!({ "library_path": "libvulkan_lvp.so", "library_arch": "16" })),
            None
        );
        assert_eq!(says(serde_json::json!({})), None);
    }

    #[test]
    fn a_choice_made_for_the_loader_stays_the_users() {
        let set = |names: &[&str]| chosen_by_user(names.iter().map(OsString::from));
        assert!(!set(&["HOME", "XDG_DATA_DIRS", "NVK"]));
        for name in [
            "VK_DRIVER_FILES",
            "VK_ICD_FILENAMES",
            "VK_LOADER_DRIVERS_DISABLE",
            "MESA_VK_DEVICE_SELECT",
            "DRI_PRIME",
            "__NV_PRIME_RENDER_OFFLOAD",
        ] {
            assert!(set(&["HOME", name]), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_loaders_folders_in_its_order() {
        let shown = |vars: &[(&str, &str)]| -> Vec<String> {
            folders(|name| {
                vars.iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| OsString::from(v))
            })
            .iter()
            .map(|p| p.display().to_string())
            .collect()
        };
        assert_eq!(
            shown(&[
                ("HOME", "/home/me"),
                ("XDG_DATA_DIRS", "/usr/share:rel:/opt/share")
            ]),
            [
                "/home/me/.config/vulkan/icd.d",
                "/etc/xdg/vulkan/icd.d",
                "/etc/vulkan/icd.d",
                "/home/me/.local/share/vulkan/icd.d",
                "/usr/share/vulkan/icd.d",
                "/opt/share/vulkan/icd.d",
            ]
        );
    }
}
