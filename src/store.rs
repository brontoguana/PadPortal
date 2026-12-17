//! Where PadPortal keeps things, the list of wrapped games, and installing itself.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::win;

pub const APP_NAME: &str = "PadPortal";

fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// %LOCALAPPDATA%\PadPortal (settings, generated icons, log).
pub fn data_dir() -> PathBuf {
    let d = local_app_data().join(APP_NAME);
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn icons_dir() -> PathBuf {
    let d = data_dir().join("icons");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// %LOCALAPPDATA%\Programs\PadPortal\PadPortal.exe: the stable copy shortcuts point at.
pub fn installed_exe() -> PathBuf {
    local_app_data().join("Programs").join(APP_NAME).join("PadPortal.exe")
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Wrap {
    /// Shell "Apps folder" id: a package AUMID or a desktop app id/path.
    pub app_id: String,
    pub name: String,
    pub shortcut: PathBuf,
    pub icon: PathBuf,
}

fn wraps_file() -> PathBuf {
    data_dir().join("games.json")
}

pub fn load_wraps() -> Vec<Wrap> {
    std::fs::read(wraps_file())
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<Wrap>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        // Forget entries whose shortcut the user deleted by hand.
        .filter(|w| w.shortcut.exists())
        .collect()
}

pub fn save_wraps(w: &[Wrap]) {
    if let Ok(json) = serde_json::to_vec_pretty(w) {
        let _ = std::fs::write(wraps_file(), json);
    }
}

/// Copy this exe to its stable install location and give PadPortal itself a
/// Start menu entry. Returns the exe path that shortcuts should use.
pub fn install_self() -> PathBuf {
    let current = std::env::current_exe().unwrap_or_default();
    if cfg!(debug_assertions) {
        // Development builds run in place and leave the Start menu alone.
        return current;
    }
    let target = installed_exe();
    let same = current.canonicalize().ok().zip(target.canonicalize().ok()).map(|(a, b)| a == b).unwrap_or(false);
    if !same {
        if let Some(dir) = target.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // May fail if a game session is running from it right now; the existing copy is fine then.
        if std::fs::copy(&current, &target).is_err() && !target.exists() {
            return current;
        }
    }
    let exe = if target.exists() { target } else { current };

    if let Some(programs) = win::start_menu_programs() {
        let lnk = programs.join("PadPortal.lnk");
        let _ =
            win::create_shortcut(&lnk, &exe, "", &exe, "Set up PlayStation controllers for Minecraft and other games");
    }
    register_uninstaller(&exe);
    exe
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Send the PS button to games as the Xbox Guide button. Off by default because
    /// Windows uses Guide to open Xbox Game Bar, which surprises people mid-game.
    pub ps_button_as_guide: bool,
}

fn settings_file() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn load_settings() -> Settings {
    std::fs::read(settings_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_settings(s: &Settings) {
    if let Ok(json) = serde_json::to_vec_pretty(s) {
        let _ = std::fs::write(settings_file(), json);
    }
}

// ---------------------------------------------------------------------------
// Uninstall
// ---------------------------------------------------------------------------

const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PadPortal";

/// List PadPortal in Settings > Apps so it can be removed like any other program.
fn register_uninstaller(exe: &Path) {
    let exe_s = exe.display().to_string();
    let size_kb = std::fs::metadata(exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let install_dir = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let strings = [
        ("DisplayName", APP_NAME.to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", APP_NAME.to_string()),
        ("DisplayIcon", exe_s.clone()),
        ("InstallLocation", install_dir),
        ("UninstallString", format!("\"{exe_s}\" --uninstall")),
        ("URLInfoAbout", env!("CARGO_PKG_REPOSITORY").to_string()),
    ];
    let dwords = [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", size_kb)];
    let _ = win::write_user_reg_key(UNINSTALL_KEY, &strings, &dwords);
}

/// Remove everything PadPortal added: the "(Controller)" shortcuts, its own Start menu
/// entry, the Settings > Apps entry, settings/icons/log, and the installed copy of the app.
/// The ViGEmBus driver is left alone (other controller apps use it too).
/// Returns true if the app itself will be deleted a moment after this process exits.
pub fn uninstall() -> bool {
    for w in load_wraps() {
        remove_file_quiet(&w.shortcut);
    }
    if let Some(programs) = win::start_menu_programs() {
        remove_file_quiet(&programs.join("PadPortal.lnk"));
    }
    win::delete_user_reg_key(UNINSTALL_KEY);
    let _ = std::fs::remove_dir_all(local_app_data().join(APP_NAME));

    let installed = installed_exe();
    let current = std::env::current_exe().unwrap_or_default();
    let running_installed =
        current.canonicalize().ok().zip(installed.canonicalize().ok()).map(|(a, b)| a == b).unwrap_or(false);
    if !running_installed {
        let _ = std::fs::remove_file(&installed);
        if let Some(dir) = installed.parent() {
            let _ = std::fs::remove_dir(dir);
        }
        return false;
    }
    // A running exe can't delete itself: ask a hidden cmd to do it once we've exited.
    let dir = installed.parent().map(Path::to_path_buf).unwrap_or_default();
    win::delete_after_exit(&installed, &dir);
    true
}

pub fn safe_file_name(name: &str) -> String {
    let cleaned: String =
        name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { ' ' } else { c }).collect();
    let trimmed = cleaned.trim().trim_end_matches('.').trim();
    if trimmed.is_empty() { "Game".to_string() } else { trimmed.to_string() }
}

pub fn shortcut_path_for(name: &str) -> Option<PathBuf> {
    win::start_menu_programs().map(|p| p.join(format!("{} (Controller).lnk", safe_file_name(name))))
}

pub fn icon_path_for(app_id: &str) -> PathBuf {
    // Stable, filesystem-safe name derived from the id.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in app_id.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    icons_dir().join(format!("{h:016x}.ico"))
}

pub fn remove_file_quiet(p: &Path) {
    let _ = std::fs::remove_file(p);
}
