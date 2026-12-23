//! Wrapping a game = badge its icon + create "<Game> (Controller)" in the Start menu.

use std::path::Path;

use crate::icon;
use crate::store::{self, Wrap};
use crate::win::{self, Rgba, StartApp};

pub const MINECRAFT_LAUNCHER: &str = "Microsoft.4297127D64EC6_8wekyb3d8bbwe";
pub const MINECRAFT_BEDROCK: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe";
pub const MINECRAFT_PREVIEW: &str = "Microsoft.MinecraftWindowsBeta_8wekyb3d8bbwe";
pub const MINECRAFT_JAVA: &str = "Microsoft.MinecraftJavaEdition_8wekyb3d8bbwe";

/// 0 = top recommendation, higher = less so, None = not a Minecraft Bedrock entry.
pub fn minecraft_rank(app: &StartApp) -> Option<u8> {
    match app.package_family()? {
        f if f.eq_ignore_ascii_case(MINECRAFT_LAUNCHER) => Some(0),
        f if f.eq_ignore_ascii_case(MINECRAFT_BEDROCK) => Some(1),
        f if f.eq_ignore_ascii_case(MINECRAFT_PREVIEW) => Some(2),
        _ => None,
    }
}

/// The picture a game's controller shortcut is built from.
/// Minecraft entries use the grass block from the player's own Bedrock install
/// (nicer than the shell tile, and nothing of Mojang's is shipped with PadPortal);
/// everything else uses the game's own Start menu icon.
pub fn icon_base(app: &StartApp, size: i32) -> Option<Rgba> {
    if minecraft_rank(app).is_some()
        && let Some(art) = minecraft_block_art()
    {
        return Some(art);
    }
    win::app_icon(&app.id, size)
}

fn minecraft_block_art() -> Option<Rgba> {
    use std::sync::OnceLock;
    static ART: OnceLock<Option<Rgba>> = OnceLock::new();
    ART.get_or_init(|| {
        for drive in b'C'..=b'Z' {
            let dir =
                format!("{}:\\XboxGames\\Minecraft for Windows\\Content\\data\\gui\\dist\\hbui\\assets", drive as char);
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let best = entries
                .flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    n.starts_with("grass_block") && n.ends_with(".png")
                })
                .max_by_key(|e| e.metadata().map(|m| m.len()).unwrap_or(0))?;
            let pm = tiny_skia::Pixmap::load_png(best.path()).ok()?;
            return Some(Rgba { width: pm.width(), height: pm.height(), data: pm.data().to_vec() });
        }
        None
    })
    .clone()
}

/// Can we launch and follow this entry? (Packaged apps and normal .exe shortcuts.)
pub fn is_wrappable(app: &StartApp, own_exe: &Path) -> bool {
    if app.name.ends_with("(Controller)") || app.name == "PadPortal" {
        return false;
    }
    // Java Edition has no controller support at all, so a virtual Xbox pad can't help it.
    if app.package_family().is_some_and(|f| f.eq_ignore_ascii_case(MINECRAFT_JAVA)) {
        return false;
    }
    if app.package_family().is_some() {
        return true;
    }
    match &app.target {
        Some(t) => {
            let is_exe = t.extension().map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false);
            let lower = app.name.to_lowercase();
            let junk = ["uninstall", "readme", "help", "manual", "website", "documentation", "release notes"];
            is_exe && !junk.iter().any(|j| lower.contains(j)) && !same_file(t, own_exe)
        }
        None => false,
    }
}

/// Is `target` PadPortal itself (or one of its "(Controller)" shortcuts' target)?
pub fn is_own_exe(target: &Path, own_exe: &Path) -> bool {
    same_file(target, own_exe)
        || std::env::current_exe().is_ok_and(|me| same_file(target, &me))
        || target.file_name().is_some_and(|n| n.eq_ignore_ascii_case("padportal.exe"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// Windows command-line quoting for one argument.
fn quote_arg(s: &str) -> String {
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in s.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
                continue;
            }
            _ => {}
        }
        if c != '\\' {
            out.push_str(&"\\".repeat(backslashes));
            backslashes = 0;
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

/// Create (or refresh) the controller shortcut for `app`.
pub fn wrap(app: &StartApp, exe: &Path) -> Result<Wrap, String> {
    let base = icon_base(app, 256).unwrap_or_else(icon::fallback_base);
    let pm = icon::badged(&base);
    let icon_path = store::icon_path_for(&app.id);
    icon::write_ico(&pm, &icon_path).map_err(|e| format!("Couldn't save the icon: {e}"))?;

    let lnk = store::shortcut_path_for(&app.name).ok_or("Couldn't find your Start menu folder.")?;
    let args = format!("--play {}", quote_arg(&app.id));
    win::create_shortcut(
        &lnk,
        exe,
        &args,
        &icon_path,
        &format!("{} with your PlayStation controller (PadPortal)", app.name),
    )
    .map_err(|e| format!("Couldn't create the shortcut: {}", e.message()))?;

    let w = Wrap { app_id: app.id.clone(), name: app.name.clone(), shortcut: lnk, icon: icon_path };
    let mut all = store::load_wraps();
    all.retain(|x| x.app_id != w.app_id);
    all.push(w.clone());
    store::save_wraps(&all);
    Ok(w)
}

pub fn unwrap(w: &Wrap) {
    store::remove_file_quiet(&w.shortcut);
    store::remove_file_quiet(&w.icon);
    let mut all = store::load_wraps();
    all.retain(|x| x.app_id != w.app_id);
    store::save_wraps(&all);
}

/// Start a wrapped game from inside the app (same as clicking its shortcut).
pub fn play(exe: &Path, app_id: &str) {
    let _ = std::process::Command::new(exe).arg("--play").arg(app_id).spawn();
}

#[cfg(test)]
mod tests {
    use super::quote_arg;

    #[test]
    fn quoting() {
        assert_eq!(quote_arg("a b"), "\"a b\"");
        assert_eq!(quote_arg("Fam_x!App"), "\"Fam_x!App\"");
        assert_eq!(quote_arg("C:\\Games\\x.exe"), "\"C:\\Games\\x.exe\"");
        assert_eq!(quote_arg("C:\\dir\\"), "\"C:\\dir\\\\\"");
        assert_eq!(quote_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
    }
}
