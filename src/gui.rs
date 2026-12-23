//! The PadPortal window: driver setup, live controller check, and picking games.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, Margin, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Vec2, pos2, vec2,
};

use crate::controller::{Bridge, ConnectedPad, PadState, btn};
use crate::driver::{self, Step};
use crate::store::{self, Wrap};
use crate::win::{self, Rgba, StartApp};
use crate::{games, icon};

// Palette
const BG: Color32 = Color32::from_rgb(16, 14, 24);
const CARD: Color32 = Color32::from_rgb(27, 24, 39);
const CARD_HI: Color32 = Color32::from_rgb(37, 33, 53);
const TEXT: Color32 = Color32::from_rgb(236, 233, 246);
const MUTED: Color32 = Color32::from_rgb(150, 144, 172);
const ACCENT: Color32 = Color32::from_rgb(150, 72, 240);
const ACCENT_HI: Color32 = Color32::from_rgb(176, 112, 255);
const GOOD: Color32 = Color32::from_rgb(88, 214, 141);
const WARN: Color32 = Color32::from_rgb(255, 184, 77);
const BAD: Color32 = Color32::from_rgb(255, 107, 107);
const PS_BLUE: Color32 = Color32::from_rgb(40, 120, 255);

pub const UNINSTALL_QUESTION: &str = "Remove PadPortal from this PC?\n\n\
This deletes your \"(Controller)\" shortcuts, PadPortal's Start menu entry, its settings and the app itself. \
Your games aren't touched.\n\n\
The ViGEmBus driver stays installed because other controller apps use it too. \
You can remove it from Settings > Apps (\"Nefarius Virtual Gamepad Emulation Bus Driver\").";

pub const UNINSTALL_DONE: &str = "PadPortal has been removed.";

pub fn run() -> eframe::Result {
    let exe = store::install_self();
    let logo = icon::logo(64);
    let icon_data = egui::IconData { rgba: icon::straight_rgba(&logo), width: 64, height: 64 };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PadPortal")
        .with_inner_size([620.0, 780.0])
        .with_min_inner_size([520.0, 400.0])
        .with_icon(Arc::new(icon_data));
    // Fit the window above the taskbar and centre it on the screen the mouse is on.
    // Leave room for the title bar (~32pt) plus a small gap.
    if let Some((left, top, w, h)) = crate::win::work_area_points() {
        let width = 620.0_f32.min(w - 16.0);
        let height = 780.0_f32.min(h - 32.0 - 24.0).max(400.0);
        let x = left + ((w - width) / 2.0).max(0.0);
        let y = top + ((h - height - 32.0) / 2.0).max(0.0);
        viewport = viewport.with_inner_size([width, height]).with_position([x, y]);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("PadPortal", options, Box::new(move |cc| Ok(Box::new(PadPortal::new(cc, exe)))))
}

/// Start menu apps, loaded in the background: the list first (under a second),
/// then each app's icon as it's read (that part can take a while with hundreds of apps).
enum AppsMsg {
    List(Vec<StartApp>),
    Icon(String, Option<Rgba>),
}

struct AppEntry {
    app: StartApp,
    icon: Option<Rgba>,
    tex: Option<TextureHandle>,
}

#[derive(Clone)]
enum DriverJob {
    Running(Step),
    Failed(String),
    Done,
}

struct PadPortal {
    exe: PathBuf,
    logo: TextureHandle,
    monitor: Bridge,

    driver_ok: bool,
    driver_checked: Instant,
    driver_job: Option<Arc<Mutex<DriverJob>>>,

    apps: Vec<AppEntry>,
    app_index: HashMap<String, usize>,
    apps_loaded: bool,
    apps_rx: Option<Receiver<AppsMsg>>,
    /// A program or script the player picked, waiting for them to confirm its name.
    custom: Option<(StartApp, String)>,
    /// Put the cursor in the search box on the next frame (add screen just opened).
    focus_search: bool,

    wraps: Vec<Wrap>,
    wrap_tex: HashMap<String, TextureHandle>,
    wrap_rx: Option<Receiver<Result<Wrap, String>>>,
    busy_wrapping: Option<String>,

    search: String,
    /// Showing the full-window "Add a game" screen instead of the main page.
    adding: bool,
    settings: store::Settings,
    toast: Option<(String, Instant, bool)>,
}

impl PadPortal {
    fn new(cc: &eframe::CreationContext<'_>, exe: PathBuf) -> Self {
        style(&cc.egui_ctx);
        let logo_pm = icon::logo(256);
        let logo = cc.egui_ctx.load_texture(
            "logo",
            egui::ColorImage::from_rgba_premultiplied([256, 256], logo_pm.data()),
            TextureOptions::LINEAR,
        );

        // Load Start menu apps (and their icons) in the background.
        let (tx, rx) = channel();
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            win::com_init();
            let mut apps = win::list_start_apps();
            apps.sort_by_key(|a| a.name.to_lowercase());
            if tx.send(AppsMsg::List(apps.clone())).is_err() {
                return;
            }
            ctx.request_repaint();
            // Icons: Minecraft first (it's at the top), then alphabetical.
            apps.sort_by_key(|a| games::minecraft_rank(a).is_none());
            for a in apps {
                let icon = games::icon_base(&a, 64);
                if tx.send(AppsMsg::Icon(a.id, icon)).is_err() {
                    return;
                }
            }
        });

        PadPortal {
            exe,
            logo,
            monitor: Bridge::monitor(),
            driver_ok: driver::installed(),
            driver_checked: Instant::now(),
            driver_job: None,
            apps: Vec::new(),
            app_index: HashMap::new(),
            apps_loaded: false,
            apps_rx: Some(rx),
            custom: None,
            focus_search: false,
            wraps: store::load_wraps(),
            wrap_tex: HashMap::new(),
            wrap_rx: None,
            busy_wrapping: None,
            search: String::new(),
            adding: false,
            settings: store::load_settings(),
            toast: None,
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.apps_rx {
            loop {
                match rx.try_recv() {
                    Ok(AppsMsg::List(list)) => {
                        self.app_index = list.iter().enumerate().map(|(i, a)| (a.id.clone(), i)).collect();
                        self.apps = list.into_iter().map(|app| AppEntry { app, icon: None, tex: None }).collect();
                        self.apps_loaded = true;
                    }
                    Ok(AppsMsg::Icon(id, icon)) => {
                        if let Some(e) = self.app_index.get(&id).and_then(|&i| self.apps.get_mut(i)) {
                            e.icon = icon;
                            e.tex = None;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.apps_rx = None;
                        break;
                    }
                }
            }
        }
        if let Some(rx) = &self.wrap_rx
            && let Ok(res) = rx.try_recv()
        {
            self.wrap_rx = None;
            self.busy_wrapping = None;
            match res {
                Ok(w) => {
                    self.wrap_tex.remove(&w.app_id);
                    self.toast(format!("Added \"{} (Controller)\" to your Start menu.", w.name), false);
                    self.wraps = store::load_wraps();
                    self.close_add_screen();
                }
                Err(e) => self.toast(e, true),
            }
        }
        if let Some(job) = &self.driver_job {
            let state = job.lock().map(|j| j.clone()).unwrap_or(DriverJob::Done);
            match state {
                DriverJob::Done => {
                    self.driver_job = None;
                    self.driver_ok = driver::installed();
                    if self.driver_ok {
                        self.toast("Driver installed. You're all set!".into(), false);
                    }
                }
                DriverJob::Failed(e) => {
                    self.driver_job = None;
                    self.toast(e, true);
                }
                DriverJob::Running(_) => {}
            }
        }
        if !self.driver_ok && self.driver_job.is_none() && self.driver_checked.elapsed() > Duration::from_secs(3) {
            self.driver_ok = driver::installed();
            self.driver_checked = Instant::now();
        }
        // Live controller view + background jobs.
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    fn open_add_screen(&mut self) {
        self.adding = true;
        self.focus_search = true;
    }

    fn close_add_screen(&mut self) {
        self.adding = false;
        self.search.clear();
        self.custom = None;
    }

    fn toast(&mut self, msg: String, error: bool) {
        self.toast = Some((msg, Instant::now(), error));
    }

    fn start_driver_install(&mut self) {
        let job = Arc::new(Mutex::new(DriverJob::Running(Step::Downloading)));
        self.driver_job = Some(job.clone());
        std::thread::spawn(move || {
            win::com_init();
            let j2 = job.clone();
            let res = driver::install(move |s| {
                if let Ok(mut g) = j2.lock() {
                    *g = DriverJob::Running(s);
                }
            });
            if let Ok(mut g) = job.lock() {
                *g = match res {
                    Ok(()) => DriverJob::Done,
                    Err(e) => DriverJob::Failed(e),
                };
            }
        });
    }

    fn start_wrap(&mut self, app: StartApp) {
        if self.wrap_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.wrap_rx = Some(rx);
        self.busy_wrapping = Some(app.id.clone());
        let exe = self.exe.clone();
        std::thread::spawn(move || {
            win::com_init();
            let _ = tx.send(games::wrap(&app, &exe));
        });
    }

    fn app_texture(&mut self, ctx: &egui::Context, idx: usize) -> Option<TextureHandle> {
        let e = self.apps.get_mut(idx)?;
        if e.tex.is_none()
            && let Some(i) = &e.icon
        {
            e.tex = Some(ctx.load_texture(
                format!("app-{}", e.app.id),
                egui::ColorImage::from_rgba_premultiplied([i.width as usize, i.height as usize], &i.data),
                TextureOptions::LINEAR,
            ));
        }
        e.tex.clone()
    }

    fn wrap_texture(&mut self, ctx: &egui::Context, w: &Wrap) -> Option<TextureHandle> {
        if let Some(t) = self.wrap_tex.get(&w.app_id) {
            return Some(t.clone());
        }
        // Show exactly the icon the Start menu shortcut uses.
        let (size, rgba) = icon::read_ico(&w.icon, 64)?;
        let t = ctx.load_texture(
            format!("wrap-{}", w.app_id),
            egui::ColorImage::from_rgba_unmultiplied([size as usize, size as usize], &rgba),
            TextureOptions::LINEAR,
        );
        self.wrap_tex.insert(w.app_id.clone(), t.clone());
        Some(t)
    }
}

impl eframe::App for PadPortal {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);

        egui::CentralPanel::no_frame().frame(egui::Frame::NONE.fill(BG).inner_margin(Margin::same(20))).show(
            ui,
            |ui| {
                if self.adding {
                    self.add_screen(ui, &ctx);
                    return;
                }
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    // Keep content clear of the scrollbar.
                    egui::Frame::NONE.inner_margin(Margin { left: 0, right: 14, top: 0, bottom: 8 }).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                        self.header(ui);
                        ui.add_space(6.0);
                        self.driver_card(ui);
                        self.controller_card(ui);
                        self.games_card(ui, &ctx);
                        self.footer(ui);
                    });
                });
            },
        );

        self.toast_overlay(&ctx);
    }
}

// ---------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(CARD)
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn step_title(ui: &mut egui::Ui, n: u8, title: &str, done: bool) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        let p = ui.painter();
        p.circle_filled(rect.center(), 13.0, if done { GOOD } else { ACCENT });
        if done {
            let c = rect.center();
            p.line_segment([c + vec2(-6.0, 0.5), c + vec2(-1.5, 5.0)], Stroke::new(2.5, BG));
            p.line_segment([c + vec2(-1.5, 5.0), c + vec2(6.5, -5.0)], Stroke::new(2.5, BG));
        } else {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                n.to_string(),
                FontId::proportional(15.0),
                Color32::WHITE,
            );
        }
        ui.add_space(4.0);
        ui.label(RichText::new(title).size(18.0).strong().color(TEXT));
    });
}

fn primary_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(15.0).strong().color(Color32::WHITE))
            .fill(ACCENT)
            .corner_radius(CornerRadius::same(10))
            .min_size(vec2(0.0, 36.0)),
    )
}

fn subtle_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(text).size(14.0).color(TEXT))
            .fill(CARD_HI)
            .corner_radius(CornerRadius::same(10))
            .min_size(vec2(0.0, 32.0)),
    )
}

impl PadPortal {
    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(egui::load::SizedTexture::new(self.logo.id(), [64.0, 64.0])));
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new("PadPortal").size(30.0).strong().color(TEXT));
                ui.label(
                    RichText::new("Your PlayStation controller in Minecraft: Bedrock Edition, and any other game.")
                        .size(14.0)
                        .color(MUTED),
                );
            });
        });
    }

    fn driver_card(&mut self, ui: &mut egui::Ui) {
        let job = self.driver_job.as_ref().and_then(|j| j.lock().ok().map(|g| g.clone()));
        card(ui, |ui| {
            step_title(ui, 1, "Controller driver", self.driver_ok);
            if self.driver_ok {
                ui.label(RichText::new("Installed. Nothing else to do here.").color(MUTED));
                return;
            }
            match job {
                Some(DriverJob::Running(step)) => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().color(ACCENT_HI));
                        let msg = match step {
                            Step::Downloading => "Downloading the driver...",
                            Step::WaitingForApproval => "Click \"Yes\" on the Windows prompt to install it...",
                            Step::Finishing => "Finishing up...",
                        };
                        ui.label(RichText::new(msg).color(TEXT));
                    });
                }
                _ => {
                    ui.label(
                        RichText::new(
                            "A one-time install of ViGEmBus, the free driver that lets PadPortal create a virtual \
                             Xbox controller for your games. Windows will ask for permission once.",
                        )
                        .color(MUTED),
                    );
                    ui.add_space(4.0);
                    if primary_button(ui, "  Install driver  ").clicked() {
                        self.start_driver_install();
                    }
                }
            }
        });
    }

    fn controller_card(&mut self, ui: &mut egui::Ui) {
        let pads: Vec<ConnectedPad> = self.monitor.pads.lock().map(|p| p.clone()).unwrap_or_default();
        card(ui, |ui| {
            step_title(ui, 2, "Your controller", !pads.is_empty());
            if pads.is_empty() {
                ui.label(
                    RichText::new(
                        "Turn on your PS5 or PS4 controller (or plug it in with USB). \
                         To pair over Bluetooth, hold PS + Create until the light flashes, then add it in \
                         Windows Settings > Bluetooth & devices.",
                    )
                    .color(MUTED),
                );
                return;
            }
            for pad in &pads {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 5.0, GOOD);
                    ui.label(RichText::new(pad.model.name()).strong().color(TEXT));
                    ui.label(RichText::new(if pad.bluetooth { "Bluetooth" } else { "USB" }).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new("Press buttons to test").size(12.0).color(MUTED));
                    });
                });
                draw_pad(ui, &pad.state);
            }
        });
    }

    fn games_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        card(ui, |ui| {
            step_title(ui, 3, "Your games", !self.wraps.is_empty());

            // Wrapped games
            if self.wraps.is_empty() {
                ui.label(
                    RichText::new(
                        "Pick a game below. PadPortal adds a \"(Controller)\" version of it to your Start menu. \
                         Launch that one and your controller just works, then switches itself off when you quit.",
                    )
                    .color(MUTED),
                );
            } else {
                let wraps = self.wraps.clone();
                let mut remove: Option<Wrap> = None;
                for w in &wraps {
                    let tex = self.wrap_texture(ctx, w);
                    egui::Frame::NONE
                        .fill(CARD_HI)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if let Some(t) = tex {
                                    ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), [36.0, 36.0])));
                                }
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(format!("{} (Controller)", w.name)).strong().color(TEXT));
                                    ui.label(RichText::new("In your Start menu").size(12.0).color(MUTED));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if subtle_button(ui, "Remove").clicked() {
                                        remove = Some(w.clone());
                                    }
                                    if primary_button(ui, "  Play  ").clicked() {
                                        games::play(&self.exe, &w.app_id);
                                        self.toast(format!("Starting {}...", w.name), false);
                                    }
                                });
                            });
                        });
                }
                if let Some(w) = remove {
                    games::unwrap(&w);
                    self.wrap_tex.remove(&w.app_id);
                    self.wraps = store::load_wraps();
                    self.toast(format!("Removed \"{} (Controller)\".", w.name), false);
                }
            }

            ui.add_space(8.0);
            if !self.apps_loaded {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().color(ACCENT_HI));
                    ui.label(RichText::new("Finding your games...").color(MUTED));
                });
                self.add_game_button(ui);
                return;
            }

            // Minecraft first
            let wrapped: Vec<String> = self.wraps.iter().map(|w| w.app_id.clone()).collect();
            let mut mc: Vec<(u8, usize)> = self
                .apps
                .iter()
                .enumerate()
                .filter(|(_, e)| !wrapped.contains(&e.app.id))
                .filter_map(|(i, e)| games::minecraft_rank(&e.app).map(|r| (r, i)))
                .collect();
            mc.sort();
            let any_mc_installed = self.apps.iter().any(|e| games::minecraft_rank(&e.app).is_some());
            if !mc.is_empty() {
                ui.label(RichText::new("RECOMMENDED").size(11.0).strong().color(ACCENT_HI));
                for (rank, idx) in mc {
                    let hint = match rank {
                        0 => "Opens the launcher; the controller stays on when you start Bedrock from it",
                        1 => "Starts Bedrock directly",
                        _ => "Starts the Bedrock preview",
                    };
                    self.app_row(ui, ctx, idx, Some(hint), true);
                }
            } else if !any_mc_installed && self.wraps.is_empty() {
                ui.label(
                    RichText::new("Minecraft: Bedrock Edition isn't installed - you can still add any other game.")
                        .color(MUTED),
                );
            }

            self.add_game_button(ui);
        });
    }

    fn add_game_button(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let label = if self.wraps.is_empty() { "Add a different game..." } else { "Add another game..." };
        if subtle_button(ui, label)
            .on_hover_text("Pick from your Start menu, or choose any program or script")
            .clicked()
        {
            self.open_add_screen();
        }
    }

    /// Full-window "Add a game" screen: search, pick a program/script, and one list that
    /// fills the rest of the window (the only scroll area on this screen).
    fn add_screen(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        let busy = self.busy_wrapping.is_some();
        if !busy && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.close_add_screen();
            return;
        }

        ui.horizontal(|ui| {
            if !busy && subtle_button(ui, "  Back  ").on_hover_text("Back to PadPortal (Esc)").clicked() {
                self.close_add_screen();
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Add a game").size(24.0).strong().color(TEXT));
        });
        if !self.adding {
            return;
        }
        ui.label(
            RichText::new(
                "Pick it from your Start menu, or choose the program or script that starts it. \
                 Only add games that don't already work with your PlayStation controller, or the game may \
                 see it twice. Steam games don't need PadPortal: Steam already handles them.",
            )
            .color(MUTED),
        );

        ui.allocate_ui_with_layout(vec2(ui.available_width(), 40.0), Layout::right_to_left(Align::Center), |ui| {
            if subtle_button(ui, "Choose a program or script...")
                .on_hover_text("Pick any .exe, .bat/.cmd script or shortcut that starts your game")
                .clicked()
            {
                self.choose_program();
            }
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search your Start menu")
                    .desired_width(ui.available_width())
                    .margin(Margin::symmetric(10, 8)),
            );
            if self.focus_search {
                search.request_focus();
                self.focus_search = false;
            }
        });

        if let Some((app, name)) = self.custom.clone() {
            self.custom_row(ui, ctx, app, name);
        }

        if !self.apps_loaded {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().color(ACCENT_HI));
                ui.label(RichText::new("Finding your games...").color(MUTED));
            });
            return;
        }

        let wrapped: Vec<String> = self.wraps.iter().map(|w| w.app_id.clone()).collect();
        let q = self.search.to_lowercase();
        let mut idxs: Vec<(bool, usize)> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, e)| !wrapped.contains(&e.app.id))
            .filter(|(_, e)| games::is_wrappable(&e.app, &self.exe) || games::minecraft_rank(&e.app).is_some())
            .filter(|(_, e)| q.is_empty() || e.app.name.to_lowercase().contains(&q))
            .map(|(i, e)| (games::minecraft_rank(&e.app).is_none(), i))
            .collect();
        idxs.sort_by_key(|&(not_mc, _)| not_mc); // Minecraft first, otherwise alphabetical
        if idxs.is_empty() {
            ui.label(
                RichText::new("Nothing matches. Use \"Choose a program or script...\" to pick it yourself.")
                    .color(MUTED),
            );
            return;
        }

        egui::Frame::NONE
            .fill(CARD)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin { left: 6, right: 2, top: 6, bottom: 6 })
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("all-apps").auto_shrink([false, false]).show(ui, |ui| {
                    egui::Frame::NONE.inner_margin(Margin { left: 0, right: 12, top: 0, bottom: 0 }).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for (_, idx) in idxs {
                            self.app_row(ui, ctx, idx, None, false);
                        }
                    });
                });
            });
    }

    fn choose_program(&mut self) {
        let Some(path) = win::pick_program() else { return };
        if !win::is_launchable_file(&path) {
            self.toast("PadPortal can start .exe programs, .bat or .cmd scripts, and shortcuts (.lnk).".into(), true);
            return;
        }
        let Some(path) = path.to_str().map(str::to_string) else {
            self.toast("That file's name has characters PadPortal can't use.".into(), true);
            return;
        };
        let Some(app) = win::find_start_app(&path) else {
            self.toast("PadPortal couldn't open that file.".into(), true);
            return;
        };
        let target = app.target.clone().unwrap_or_else(|| PathBuf::from(&path));
        if games::is_own_exe(&target, &self.exe) {
            self.toast("That's PadPortal itself. Pick the game's program instead.".into(), true);
            return;
        }
        let name = app.name.clone();
        self.custom = Some((app, name));
    }

    /// The picked program: let the player name it, then add it like any other game.
    fn custom_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, app: StartApp, mut name: String) {
        let busy = self.busy_wrapping.as_deref() == Some(app.id.as_str());
        let key = format!("pick:{}", app.id);
        if !self.wrap_tex.contains_key(&key)
            && let Some(i) = games::icon_base(&app, 64)
        {
            let t = ctx.load_texture(
                format!("pick-{}", app.id),
                egui::ColorImage::from_rgba_premultiplied([i.width as usize, i.height as usize], &i.data),
                TextureOptions::LINEAR,
            );
            self.wrap_tex.insert(key.clone(), t);
        }
        let tex = self.wrap_tex.get(&key).cloned();
        let mut add = false;
        let mut cancel = false;
        egui::Frame::NONE
            .fill(CARD_HI)
            .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.6)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    if let Some(t) = tex {
                        ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), [36.0, 36.0])));
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Name in your Start menu").size(12.0).color(MUTED));
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut name)
                                .desired_width(ui.available_width() - 150.0)
                                .margin(Margin::symmetric(8, 5)),
                        );
                        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            add = true;
                        }
                        ui.label(RichText::new(&app.id).size(11.0).color(MUTED));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if busy {
                            ui.add(egui::Spinner::new().color(ACCENT_HI));
                        } else if self.busy_wrapping.is_none() {
                            if subtle_button(ui, "Cancel").clicked() {
                                cancel = true;
                            }
                            if primary_button(ui, "  Add  ").clicked() {
                                add = true;
                            }
                        }
                    });
                });
            });
        if cancel {
            self.custom = None;
            return;
        }
        let clean = name.trim().to_string();
        if add && !clean.is_empty() && self.busy_wrapping.is_none() {
            let mut app = app;
            app.name = clean;
            self.custom = None;
            self.start_wrap(app);
            return;
        }
        if let Some(c) = &mut self.custom {
            c.1 = name;
        }
    }

    fn app_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, idx: usize, hint: Option<&str>, highlight: bool) {
        let tex = self.app_texture(ctx, idx);
        let app = self.apps[idx].app.clone();
        let busy = self.busy_wrapping.as_deref() == Some(app.id.as_str());
        let any_busy = self.busy_wrapping.is_some();
        egui::Frame::NONE
            .fill(if highlight { CARD_HI } else { Color32::TRANSPARENT })
            .stroke(if highlight { Stroke::new(1.0, ACCENT.gamma_multiply(0.6)) } else { Stroke::NONE })
            .corner_radius(CornerRadius::same(10))
            .inner_margin(if highlight { Margin::symmetric(12, 6) } else { Margin::symmetric(10, 2) })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let row_h = if highlight { 40.0 } else { 32.0 };
                ui.allocate_ui_with_layout(vec2(ui.available_width(), row_h), Layout::left_to_right(Align::Center), |ui| {
                    let size = if highlight { 36.0 } else { 24.0 };
                    match tex {
                        Some(t) => {
                            ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), [size, size])));
                        }
                        None => {
                            ui.add_space(size + 8.0);
                        }
                    }
                    match hint {
                        Some(h) => {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&app.name).strong().color(TEXT));
                                ui.label(RichText::new(h).size(12.0).color(MUTED));
                            });
                        }
                        None => {
                            ui.label(RichText::new(&app.name).strong().color(TEXT));
                        }
                    }
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), row_h), Layout::right_to_left(Align::Center), |ui| {
                        if busy {
                            ui.add(egui::Spinner::new().color(ACCENT_HI));
                        } else if highlight {
                            if !any_busy && primary_button(ui, "  Add  ").clicked() {
                                self.start_wrap(app.clone());
                            }
                        } else if !any_busy && subtle_button(ui, "Add").clicked() {
                            self.start_wrap(app.clone());
                        }
                    });
                });
            });
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "PadPortal only runs while a \"(Controller)\" game is open, and never hides or changes your \
                 controller, so Steam and everything else keep working as normal.",
            )
            .size(12.0)
            .color(MUTED),
        );
        let mut s = self.settings.clone();
        ui.checkbox(
            &mut s.ps_button_as_guide,
            RichText::new("PS button acts as the Xbox button (in Windows this opens Xbox Game Bar)")
                .size(12.0)
                .color(MUTED),
        );
        if s != self.settings {
            store::save_settings(&s);
            self.settings = s;
            self.toast("Saved. Applies the next time you start a game.".into(), false);
        }
        ui.horizontal(|ui| {
            if ui.link(RichText::new("Open log").size(12.0).color(ACCENT_HI)).clicked() {
                let _ = std::process::Command::new("notepad.exe").arg(store::data_dir().join("padportal.log")).spawn();
            }
            ui.label(RichText::new("·").size(12.0).color(MUTED));
            if ui.link(RichText::new("Uninstall PadPortal...").size(12.0).color(ACCENT_HI)).clicked()
                && win::confirm("Uninstall PadPortal", UNINSTALL_QUESTION)
            {
                store::uninstall();
                win::message_box("PadPortal", UNINSTALL_DONE, false);
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).size(12.0).color(MUTED));
        });
    }

    fn toast_overlay(&mut self, ctx: &egui::Context) {
        let Some((msg, at, err)) = self.toast.clone() else { return };
        let age = at.elapsed().as_secs_f32();
        let life = if err { 8.0 } else { 4.0 };
        if age > life {
            self.toast = None;
            return;
        }
        let alpha = ((life - age) / 0.4).clamp(0.0, 1.0);
        egui::Area::new(egui::Id::new("toast"))
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(
                        (if err { Color32::from_rgb(70, 24, 32) } else { Color32::from_rgb(30, 52, 40) })
                            .gamma_multiply(alpha),
                    )
                    .stroke(Stroke::new(1.0, (if err { BAD } else { GOOD }).gamma_multiply(alpha)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(16, 10))
                    .show(ui, |ui| {
                        ui.set_max_width(480.0);
                        ui.label(RichText::new(msg).color(TEXT.gamma_multiply(alpha)));
                    });
            });
    }
}

// ---------------------------------------------------------------------------
// Live controller drawing
// ---------------------------------------------------------------------------

fn draw_pad(ui: &mut egui::Ui, s: &PadState) {
    let w = ui.available_width().min(520.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 150.0), Sense::hover());
    let p = ui.painter_at(rect);
    let on = ACCENT_HI;
    let off = Color32::from_rgb(64, 58, 86);
    let base = Color32::from_rgb(46, 41, 64);
    let c = rect.center();
    let (l, r) = (rect.left() + w * 0.2, rect.right() - w * 0.2);

    // Body
    p.rect_filled(
        Rect::from_center_size(pos2(c.x, rect.top() + 82.0), vec2(w * 0.86, 104.0)),
        CornerRadius::same(48),
        base,
    );

    // Triggers + bumpers
    let bar = |x: f32, v: u8, label: &str| {
        let r0 = Rect::from_min_size(pos2(x - 40.0, rect.top() + 2.0), vec2(80.0, 10.0));
        p.rect_filled(r0, CornerRadius::same(5), off);
        let mut fillr = r0;
        fillr.set_width(80.0 * v as f32 / 255.0);
        p.rect_filled(fillr, CornerRadius::same(5), on);
        p.text(r0.center() + vec2(0.0, 13.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(10.0), MUTED);
    };
    bar(l, s.l2, "L2");
    bar(r, s.r2, "R2");
    let pill = |center: Pos2, size: Vec2, lit: bool| {
        p.rect_filled(Rect::from_center_size(center, size), CornerRadius::same(5), if lit { on } else { off });
    };
    pill(pos2(l, rect.top() + 38.0), vec2(60.0, 9.0), s.pressed(btn::L1));
    pill(pos2(r, rect.top() + 38.0), vec2(60.0, 9.0), s.pressed(btn::R1));

    // D-pad
    let d = pos2(l - 18.0, rect.top() + 72.0);
    for (dx, dy, b) in [(0.0, -14.0, btn::UP), (0.0, 14.0, btn::DOWN), (-14.0, 0.0, btn::LEFT), (14.0, 0.0, btn::RIGHT)]
    {
        pill(d + vec2(dx, dy), vec2(13.0, 13.0), s.pressed(b));
    }

    // Face buttons, drawn as real symbols
    let f = pos2(r + 18.0, rect.top() + 72.0);
    let face = |center: Pos2, b: u32, kind: u8| {
        let lit = s.pressed(b);
        p.circle_filled(center, 11.0, if lit { on } else { off });
        let col = if lit { Color32::WHITE } else { Color32::from_rgb(170, 160, 200) };
        let st = Stroke::new(1.8, col);
        match kind {
            0 => {
                p.line_segment([center + vec2(-4.5, -4.5), center + vec2(4.5, 4.5)], st);
                p.line_segment([center + vec2(-4.5, 4.5), center + vec2(4.5, -4.5)], st);
            }
            1 => {
                p.circle_stroke(center, 5.0, st);
            }
            2 => {
                p.rect_stroke(
                    Rect::from_center_size(center, vec2(9.0, 9.0)),
                    CornerRadius::ZERO,
                    st,
                    StrokeKind::Middle,
                );
            }
            _ => {
                let pts = vec![center + vec2(0.0, -5.5), center + vec2(5.5, 4.0), center + vec2(-5.5, 4.0)];
                p.add(Shape::closed_line(pts, st));
            }
        }
    };
    face(f + vec2(0.0, 16.0), btn::CROSS, 0);
    face(f + vec2(16.0, 0.0), btn::CIRCLE, 1);
    face(f + vec2(-16.0, 0.0), btn::SQUARE, 2);
    face(f + vec2(0.0, -16.0), btn::TRIANGLE, 3);

    // Sticks
    let stick = |center: Pos2, x: u8, y: u8, pressed: bool| {
        p.circle_filled(center, 20.0, Color32::from_rgb(30, 27, 44));
        p.circle_stroke(center, 20.0, Stroke::new(1.0, off));
        let off_v = vec2((x as f32 - 127.5) / 127.5, (y as f32 - 127.5) / 127.5) * 12.0;
        p.circle_filled(center + off_v, 10.0, if pressed { on } else { Color32::from_rgb(110, 100, 140) });
    };
    stick(pos2(c.x - w * 0.13, rect.top() + 112.0), s.lx, s.ly, s.pressed(btn::L3));
    stick(pos2(c.x + w * 0.13, rect.top() + 112.0), s.rx, s.ry, s.pressed(btn::R3));

    // Centre: touchpad, create/options, PS
    p.rect_filled(
        Rect::from_center_size(pos2(c.x, rect.top() + 58.0), vec2(w * 0.24, 34.0)),
        CornerRadius::same(8),
        if s.pressed(btn::TOUCHPAD) { on } else { Color32::from_rgb(56, 50, 78) },
    );
    pill(pos2(c.x - w * 0.16, rect.top() + 50.0), vec2(8.0, 14.0), s.pressed(btn::CREATE));
    pill(pos2(c.x + w * 0.16, rect.top() + 50.0), vec2(8.0, 14.0), s.pressed(btn::OPTIONS));
    p.circle_filled(pos2(c.x, rect.top() + 100.0), 8.0, if s.pressed(btn::PS) { PS_BLUE } else { off });
}

// ---------------------------------------------------------------------------
// Style
// ---------------------------------------------------------------------------

fn style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(20, 18, 30);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, ACCENT_HI);
    v.hyperlink_color = ACCENT_HI;
    v.widgets.inactive.weak_bg_fill = CARD_HI;
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 46, 74);
    v.widgets.active.weak_bg_fill = ACCENT;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_HI);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    // Always dark, regardless of the Windows light/dark setting.
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        s.spacing.button_padding = vec2(14.0, 6.0);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.5));
    });
    let _ = WARN;
}
