//! Tiny append-only log in %LOCALAPPDATA%\PadPortal\padportal.log (no console in release).

use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn line(msg: &str) {
    let path = crate::store::data_dir().join("padportal.log");
    if std::fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (h, m, s) = ((secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    let pid = std::process::id();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{h:02}:{m:02}:{s:02} UTC [{pid}] {msg}");
    }
    #[cfg(debug_assertions)]
    eprintln!("{msg}");
}
