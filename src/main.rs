#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! PadPortal: PlayStation controllers for Minecraft: Bedrock Edition (and any Windows game).
//!
//! `PadPortal.exe`               open the setup window
//! `PadPortal.exe --play <id>`   what "(Controller)" shortcuts run
//! `PadPortal.exe --bridge [s]`  virtual Xbox controller on for a while, no game (testing)
//! `PadPortal.exe --probe`       print live controller input (troubleshooting)
//! `PadPortal.exe --list-apps`   print Start menu apps and their ids (troubleshooting)
//! `PadPortal.exe --wrap <id>`   create a "(Controller)" shortcut without opening the window
//! `PadPortal.exe --uninstall`   remove PadPortal (what Settings > Apps runs)

mod controller;
mod driver;
mod games;
mod gui;
mod icon;
mod log;
mod play;
mod store;
mod watch;
mod win;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--play") => {
            let Some(id) = args.get(2) else { std::process::exit(64) };
            std::process::exit(play::run(id));
        }
        Some("--bridge") => {
            // --bridge [seconds]: switch the virtual Xbox controller on without a game (testing).
            win::attach_parent_console();
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
            let opts = controller::BridgeOptions { ps_as_guide: store::load_settings().ps_button_as_guide };
            match controller::Bridge::start(opts) {
                Ok(b) => {
                    println!("Bridge on for {secs}s");
                    std::thread::sleep(std::time::Duration::from_secs(secs));
                    drop(b);
                    println!("Bridge off");
                }
                Err(e) => eprintln!("{e}"),
            }
        }
        Some("--probe") => {
            win::attach_parent_console();
            probe();
        }
        Some("--list-apps") => {
            win::attach_parent_console();
            for a in win::list_start_apps() {
                println!("{}\t{}\t{}", a.name, a.id, a.target.map(|t| t.display().to_string()).unwrap_or_default());
            }
        }
        Some("--uninstall") => {
            if win::confirm("Uninstall PadPortal", gui::UNINSTALL_QUESTION) {
                store::uninstall();
                win::message_box("PadPortal", gui::UNINSTALL_DONE, false);
            }
        }
        Some("--wrap") => {
            // --wrap <app id>: create the "(Controller)" Start menu shortcut without the window.
            win::attach_parent_console();
            let Some(id) = args.get(2) else { std::process::exit(64) };
            let exe = store::install_self();
            let code = match win::find_start_app(id) {
                Some(app) => match games::wrap(&app, &exe) {
                    Ok(w) => {
                        println!("Created {}", w.shortcut.display());
                        0
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                },
                None => {
                    eprintln!("No Start menu app with id {id} (see --list-apps)");
                    1
                }
            };
            std::process::exit(code);
        }
        Some("--icon-preview") => {
            // --icon-preview <app id> <out.png>: render the badged icon a wrap would get.
            if let (Some(id), Some(out)) = (args.get(2), args.get(3)) {
                let app =
                    win::find_start_app(id).unwrap_or(win::StartApp { name: id.clone(), id: id.clone(), target: None });
                let base = games::icon_base(&app, 256).unwrap_or_else(icon::fallback_base);
                let _ = icon::badged(&base).save_png(out);
            }
        }
        Some("--export-logo") => {
            let out = args.get(2).map(std::path::PathBuf::from).unwrap_or_else(|| "padportal.ico".into());
            let _ = icon::write_ico(&icon::logo(256), &out);
            if let Some(png) = args.get(3) {
                let _ = icon::logo(256).save_png(png);
            }
        }
        _ => {
            if let Err(e) = gui::run() {
                win::message_box("PadPortal", &format!("PadPortal couldn't open its window.\n\n{e}"), true);
            }
        }
    }
}

/// Print controller state changes for 20 seconds.
fn probe() {
    println!("driver installed: {}", driver::installed());
    let m = controller::Bridge::monitor();
    let start = std::time::Instant::now();
    let mut last = String::new();
    while start.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        let pads = m.pads.lock().map(|p| p.clone()).unwrap_or_default();
        let line = pads
            .iter()
            .map(|p| {
                let s = &p.state;
                format!(
                    "{} ({}) L({:3},{:3}) R({:3},{:3}) L2 {:3} R2 {:3} buttons {:#07x}",
                    p.model.name(),
                    if p.bluetooth { "BT" } else { "USB" },
                    s.lx,
                    s.ly,
                    s.rx,
                    s.ry,
                    s.l2,
                    s.r2,
                    s.buttons
                )
            })
            .collect::<Vec<_>>()
            .join(" | ");
        let line = if line.is_empty() { "no controller found".to_string() } else { line };
        if line != last {
            println!("{line}");
            last = line;
        }
    }
}
