//! The one unavoidable dependency: the ViGEmBus driver, which lets a program create
//! a virtual Xbox controller. We fetch the official signed installer, verify its
//! SHA-256, and run it (Windows shows one UAC prompt).

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::win;

pub const VIGEM_URL: &str =
    "https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe";
pub const VIGEM_SHA256: &str = "89220a7865076b342892f98865f3499fb7c4cfd673159e89d352c360fd014c6a";

/// Is the driver installed and reachable right now?
pub fn installed() -> bool {
    vigem_client::Client::connect().is_ok()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Downloading,
    WaitingForApproval,
    Finishing,
}

/// Download, verify and install. `progress` is called as it goes.
pub fn install(progress: impl Fn(Step)) -> Result<(), String> {
    if installed() {
        return Ok(());
    }
    progress(Step::Downloading);
    let dir = std::env::temp_dir().join("PadPortal");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe: PathBuf = dir.join("ViGEmBus_1.22.0_x64_x86_arm64.exe");

    if !verified(&exe) {
        let _ = std::fs::remove_file(&exe);
        let curl = std::env::var("WINDIR")
            .map(|w| PathBuf::from(w).join("System32").join("curl.exe"))
            .unwrap_or_else(|_| PathBuf::from("curl.exe"));
        let status = hidden(Command::new(curl).args(["-sSfL", "--retry", "2", "-o"]).arg(&exe).arg(VIGEM_URL))
            .status()
            .map_err(|e| format!("Couldn't start the download: {e}"))?;
        if !status.success() {
            return Err("Couldn't download the driver. Check your internet connection and try again.".into());
        }
        if !verified(&exe) {
            let _ = std::fs::remove_file(&exe);
            return Err("The downloaded driver didn't match the expected file, so it wasn't installed.".into());
        }
    }

    progress(Step::WaitingForApproval);
    // Quiet install first; if that didn't take, fall back to the normal installer window.
    let quiet = win::run_elevated_and_wait(&exe, "/qn /norestart");
    if let Err(e) = &quiet {
        // Most likely the user pressed "No" on the UAC prompt.
        return Err(format!("The driver install was cancelled ({e})."));
    }
    progress(Step::Finishing);
    if wait_until_installed(Duration::from_secs(15)) {
        return Ok(());
    }
    progress(Step::WaitingForApproval);
    let _ = win::run_elevated_and_wait(&exe, "");
    progress(Step::Finishing);
    if wait_until_installed(Duration::from_secs(15)) {
        Ok(())
    } else {
        Err("The driver didn't finish installing. Restarting Windows sometimes helps; then try again.".into())
    }
}

fn wait_until_installed(limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if installed() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

fn verified(path: &std::path::Path) -> bool {
    let Ok(bytes) = std::fs::read(path) else { return false };
    let digest = Sha256::digest(&bytes);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    hex == VIGEM_SHA256
}

fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW)
}
