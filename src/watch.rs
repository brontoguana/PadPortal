//! Decide whether "the game" is still running.
//!
//! Games rarely stay as the one process that was launched: Xbox/Store games hand off
//! from a stub to the real executable, launchers start the game and close, etc.
//! So we track every process that belongs to the game:
//!   * packaged apps: any process with the same package family (plus known companions,
//!     e.g. the Minecraft Launcher starts the separately packaged Bedrock game),
//!   * desktop apps: any process running from the game's install folder,
//!   * and any child of a process we already track.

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

pub struct GameWatch {
    families: Vec<String>,
    dirs: Vec<String>,
    exes: Vec<String>,
    tracked: HashSet<u32>,
    checked: HashMap<u32, String>,
}

fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// A folder specific enough to mean "this game" (not C:\, Program Files, System32...).
fn is_specific_dir(dir: &Path) -> bool {
    let s = norm(dir);
    let windir = std::env::var("WINDIR").map(|w| w.to_lowercase()).unwrap_or_else(|_| "c:\\windows".into());
    if s.starts_with(&windir) {
        return false;
    }
    let generic = ["program files", "program files (x86)", "programs", "users", "appdata", "local", "roaming", "bin"];
    let last = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    dir.components().count() >= 3 && !generic.contains(&last.as_str())
}

impl GameWatch {
    pub fn for_app(app: &StartApp) -> GameWatch {
        let mut w = GameWatch {
            families: Vec::new(),
            dirs: Vec::new(),
            exes: Vec::new(),
            tracked: HashSet::new(),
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
        if let Some(target) = &app.target
            && target.extension().map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false)
        {
            w.exes.push(norm(target));
            if let Some(dir) = target.parent().filter(|d| is_specific_dir(d)) {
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
            self.tracked.insert(pid);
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
        self.tracked.retain(|pid| alive.contains(pid));
        self.checked.retain(|pid, _| alive.contains(pid));

        // Two passes so children discovered in this snapshot are caught too.
        for _ in 0..2 {
            for p in &procs {
                if p.pid == 0 || self.tracked.contains(&p.pid) {
                    continue;
                }
                if self.tracked.contains(&p.parent) {
                    self.tracked.insert(p.pid);
                    continue;
                }
                // Only inspect each process once (keyed by pid + name to survive pid reuse).
                if self.checked.get(&p.pid) == Some(&p.exe_name) {
                    continue;
                }
                let (path, family) = win::process_identity(p.pid);
                if self.matches(path.as_ref(), family.as_ref()) {
                    self.tracked.insert(p.pid);
                } else {
                    self.checked.insert(p.pid, p.exe_name.clone());
                }
            }
        }
        !self.tracked.is_empty()
    }
}
