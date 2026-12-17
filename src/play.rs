//! `PadPortal.exe --play <app id>`: what a "(Controller)" shortcut runs.
//!
//! 1. switch the controller bridge on,
//! 2. start the game the normal way,
//! 3. wait for the game (all of its processes) to close,
//! 4. switch the bridge off and exit.
//!
//! No window, no tray icon, nothing left running afterwards.

use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::controller::{Bridge, BridgeOptions};
use crate::watch::GameWatch;
use crate::win::{self, NamedMutex, StartApp};
use crate::{driver, log, store};

const BRIDGE_MUTEX: &str = "Local\\PadPortal.Bridge";
/// How long the game may take to show up after launching.
const APPEAR_TIMEOUT: Duration = Duration::from_secs(180);
/// How long everything must be closed before we call it quits (covers launcher -> game hand-offs).
const GONE_GRACE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(1500);

pub fn run(app_id: &str) -> i32 {
    let app = win::find_start_app(app_id).unwrap_or_else(|| StartApp {
        name: app_id.to_string(),
        id: app_id.to_string(),
        target: None,
    });
    log::line(&format!("Play \"{}\" ({})", app.name, app.id));

    if !driver::installed() {
        win::message_box(
            "PadPortal",
            "PadPortal needs a one-time driver install before your controller can work.\n\nPadPortal will open now - click \"Install driver\" and you're set.",
            false,
        );
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
        return 2;
    }

    let opts = BridgeOptions { ps_as_guide: store::load_settings().ps_button_as_guide };
    let mut watch = GameWatch::for_app(&app);
    log::line(&format!("Watching {}", watch.describe()));

    // Only one bridge at a time, otherwise a game would see each controller twice.
    let mutex = NamedMutex::new(BRIDGE_MUTEX);
    let mut owns_bridge = false;
    let mut bridge: Option<Bridge> = None;
    let try_take_bridge = |bridge: &mut Option<Bridge>, owns: &mut bool| {
        if *owns {
            return;
        }
        if let Some(m) = &mutex
            && m.try_own(0)
        {
            *owns = true;
            match Bridge::start(opts) {
                Ok(b) => {
                    log::line("Controller bridge on.");
                    *bridge = Some(b);
                }
                Err(e) => {
                    log::line(&format!("Bridge failed: {e}"));
                    win::message_box("PadPortal", &format!("Your controller couldn't be connected.\n\n{e}"), true);
                }
            }
        }
    };
    try_take_bridge(&mut bridge, &mut owns_bridge);
    if !owns_bridge {
        log::line("Another PadPortal session already has the controller; sharing it.");
    }
    // Give the virtual pad a moment to exist before the game starts looking for controllers.
    sleep(Duration::from_millis(400));

    match win::launch_app(&app.id) {
        Ok(pid) => {
            if let Some(pid) = pid {
                watch.track_pid(pid);
            }
        }
        Err(e) => {
            log::line(&format!("Launch failed: {e}"));
            win::message_box("PadPortal", &format!("Couldn't start {}.\n\n{e}", app.name), true);
            return 1;
        }
    }

    // Wait for the game to show up.
    let start = Instant::now();
    while !watch.running() {
        if start.elapsed() > APPEAR_TIMEOUT {
            log::line("Game never appeared; stopping.");
            return 0;
        }
        sleep(POLL);
    }
    log::line("Game is running.");

    // Wait for it to be gone for a while.
    let mut gone_since: Option<Instant> = None;
    loop {
        sleep(POLL);
        if watch.running() {
            gone_since = None;
            // If another session was bridging and has since ended, take over.
            try_take_bridge(&mut bridge, &mut owns_bridge);
        } else {
            let since = *gone_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= GONE_GRACE {
                break;
            }
        }
    }

    log::line("Game closed; controller bridge off.");
    drop(bridge);
    if owns_bridge && let Some(m) = &mutex {
        m.release();
    }
    0
}
