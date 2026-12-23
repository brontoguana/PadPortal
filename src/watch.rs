//! Decide whether "the game" is still running.
//!
//! Games rarely stay as the one process that was launched: Xbox/Store games hand off
//! from a stub to the real executable, launchers start the game and close, etc.
//! So we track every process that belongs to the game:
//!   * packaged apps: any process with the same package family (plus known companions,
//!     e.g. the Minecraft Launcher starts the separately packaged Bedrock game),
//!   * desktop apps: any process running from the game's install folder,
//!   * and any child of a process we already track.
//!
//! Store launchers (Epic, EA app, Ubisoft Connect, Battle.net, GOG Galaxy, Steam) often
//! stay open after the game closes. They're followed so the games they start are found,
//! but they never count as "the game", so the controller switches off when the game does.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::win::{self, StartApp};

/// Package families that belong together.
const COMPANIONS: &[(&str, &[&str])] = &[
    // Minecraft Launcher -> Bedrock, Bedrock Preview
    (
        "Microsoft.4297127D64EC6_8wekyb3d8bbwe",
        &["Microsoft.MinecraftUWP_8wekyb3d8bbwe", "Microsoft.MinecraftWindowsBeta_8wekyb3d8bbwe"],
    ),
];

/// Launcher programs (and their helpers) that tend to stay running after a game closes.
const LAUNCHER_EXES: &[&str] = &[
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "eadesktop.exe",
    "eabackgroundservice.exe",
    "eaconnect_microsoft.exe",
    "origin.exe",
    "originwebhelperservice.exe",
    "upc.exe",
    "ubisoftconnect.exe",
    "uplaywebcore.exe",
    "uplayservice.exe",
    "battle.net.exe",
    "galaxyclient.exe",
    "galaxyclient helper.exe",
    "galaxycommunication.exe",
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
];

/// Install folders that only ever contain launcher parts (never games).
const LAUNCHER_DIRS: &[&str] =
    &["\\epic games\\launcher\\", "\\electronic arts\\ea desktop\\", "\\battle.net\\", "\\origin\\"];

pub fn is_launcher(path: &Path) -> bool {
    let p = norm(path);
    let name = p.rsplit('\\').next().unwrap_or("");
    LAUNCHER_EXES.contains(&name) || LAUNCHER_DIRS.iter().any(|d| p.contains(d))
}

pub struct GameWatch {
    families: Vec<String>,
    dirs: Vec<String>,
    exes: Vec<String>,
    /// pid -> does it count as "the game is running"? (launchers are followed but don't count)
    tracked: HashMap<u32, bool>,
    checked: HashMap<u32, String>,
}

fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// A folder specific enough to mean "this game" (not C:\, C:\Games, Program Files, System32...).
fn is_specific_dir(dir: &Path) -> bool {
    use std::path::Component;
    let s = norm(dir);
    let windir = std::env::var("WINDIR").map(|w| w.to_lowercase()).unwrap_or_else(|_| "c:\\windows".into());
    if s.starts_with(&windir) {
        return false;
    }
    let generic = [
        "program files",
        "program files (x86)",
        "programs",
        "users",
        "appdata",
        "local",
        "roaming",
        "bin",
        "desktop",
        "documents",
        "downloads",
        "onedrive",
    ];
    let last = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    // Real folder names only (not the drive or root): "C:\Games" has 1, "C:\Games\Foo" has 2.
    let depth = dir.components().filter(|c| matches!(c, Component::Normal(_))).count();
    depth >= 2 && !generic.contains(&last.as_str())
}

impl GameWatch {
    pub fn for_app(app: &StartApp) -> GameWatch {
        let mut w = GameWatch {
            families: Vec::new(),
            dirs: Vec::new(),
            exes: Vec::new(),
            tracked: HashMap::new(),
            checked: HashMap::new(),
        };
        if let Some(fam) = app.package_family() {
            w.families.push(fam.to_string());
            for (k, extra) in COMPANIONS {
                if k.eq_ignore_ascii_case(fam) {
                    w.families.extend(extra.iter().map(|s| s.to_string()));
                }
            }
        }
        if let Some(target) = &app.target {
            let ext = target.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if ext == "exe" {
                w.exes.push(norm(target));
            }
            // A batch script usually starts a game sitting next to it (and may close straight away),
            // so its folder counts as the game's, just like an .exe's.
            // A shortcut straight to a launcher: follow what it starts, but its folder isn't the game.
            if matches!(ext.as_str(), "exe" | "bat" | "cmd")
                && let Some(dir) = target.parent().filter(|d| is_specific_dir(d) && !is_launcher(target))
            {
                w.dirs.push(format!("{}\\", norm(dir)));
            }
        }
        w
    }

    pub fn describe(&self) -> String {
        format!("packages={:?} folders={:?} exes={:?}", self.families, self.dirs, self.exes)
    }

    pub fn track_pid(&mut self, pid: u32) {
        if pid != 0 {
            let launcher = win::process_identity(pid).0.as_deref().is_some_and(is_launcher);
            self.tracked.insert(pid, !launcher);
        }
    }

    fn matches(&self, path: Option<&PathBuf>, family: Option<&String>) -> bool {
        if let Some(f) = family
            && self.families.iter().any(|x| x.eq_ignore_ascii_case(f))
        {
            return true;
        }
        if let Some(p) = path {
            let p = norm(p);
            if self.exes.contains(&p) || self.dirs.iter().any(|d| p.starts_with(d.as_str())) {
                return true;
            }
        }
        false
    }

    /// Refresh and report whether any process of the game is alive.
    pub fn running(&mut self) -> bool {
        let procs = win::processes();
        let alive: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
        self.tracked.retain(|pid, _| alive.contains(pid));
        self.checked.retain(|pid, _| alive.contains(pid));

        // Two passes so children discovered in this snapshot are caught too.
        for _ in 0..2 {
            for p in &procs {
                if p.pid == 0 || self.tracked.contains_key(&p.pid) {
                    continue;
                }
                // Only inspect each process once (keyed by pid + name to survive pid reuse).
                let child = self.tracked.contains_key(&p.parent);
                if !child && self.checked.get(&p.pid) == Some(&p.exe_name) {
                    continue;
                }
                let (path, family) = win::process_identity(p.pid);
                let launcher = path.as_deref().is_some_and(is_launcher)
                    || LAUNCHER_EXES.contains(&p.exe_name.to_lowercase().as_str());
                if child || self.matches(path.as_ref(), family.as_ref()) {
                    self.tracked.insert(p.pid, !launcher);
                } else {
                    self.checked.insert(p.pid, p.exe_name.clone());
                }
            }
        }
        self.tracked.values().any(|&counts| counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specific_dirs() {
        assert!(!is_specific_dir(Path::new("C:\\")));
        assert!(!is_specific_dir(Path::new("C:\\Games")));
        assert!(!is_specific_dir(Path::new("D:\\Program Files")));
        assert!(!is_specific_dir(Path::new("C:\\Program Files (x86)")));
        assert!(!is_specific_dir(Path::new("C:\\Users\\Sam\\AppData\\Local")));
        assert!(!is_specific_dir(Path::new("C:\\Games\\bin")));
        assert!(!is_specific_dir(Path::new("C:\\Users\\Sam\\Desktop")));
        assert!(!is_specific_dir(Path::new("C:\\Users\\Sam\\Downloads")));
        assert!(is_specific_dir(Path::new("C:\\Games\\Cool Game")));
        assert!(is_specific_dir(Path::new("D:\\Program Files\\Cool Game")));
    }

    #[test]
    fn launchers() {
        assert!(is_launcher(Path::new("C:\\Program Files (x86)\\Ubisoft\\Ubisoft Game Launcher\\upc.exe")));
        assert!(is_launcher(Path::new("C:\\Program Files (x86)\\Battle.net\\Battle.net.exe")));
        assert!(is_launcher(Path::new("C:\\Program Files\\Electronic Arts\\EA Desktop\\EA Desktop\\EADesktop.exe")));
        assert!(is_launcher(Path::new("C:\\Program Files (x86)\\Steam\\steam.exe")));
        // Games installed under a launcher's own folder are still games.
        assert!(!is_launcher(Path::new(
            "C:\\Program Files (x86)\\Ubisoft\\Ubisoft Game Launcher\\games\\Some Game\\game.exe"
        )));
        assert!(!is_launcher(Path::new("C:\\Program Files (x86)\\GOG Galaxy\\Games\\Foo\\foo.exe")));
    }
}
