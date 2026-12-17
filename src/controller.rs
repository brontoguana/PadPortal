//! PlayStation controller -> virtual Xbox 360 controller bridge.
//!
//! Each physical DualSense / DualSense Edge / DualShock 4 is read over HID (USB or
//! Bluetooth, opened in *shared* mode so Steam and other apps keep working) and mirrored
//! onto its own virtual Xbox 360 pad created through the ViGEmBus driver.
//! The physical controller is never hidden or modified. While a game runs, rumble the
//! game asks for is passed back to the controller, and the lightbar / player lights
//! show which player it is.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hidapi::{BusType, HidApi, HidDevice};
use vigem_client::{Client, TargetId, XButtons, XGamepad, XNotification, Xbox360Wired};

use crate::log;

pub const SONY_VID: u16 = 0x054C;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    DualSense,
    DualSenseEdge,
    DualShock4,
}

impl Model {
    pub fn from_pid(pid: u16) -> Option<Model> {
        match pid {
            0x0CE6 => Some(Model::DualSense),
            0x0DF2 => Some(Model::DualSenseEdge),
            0x05C4 | 0x09CC | 0x0BA0 => Some(Model::DualShock4),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Model::DualSense => "DualSense",
            Model::DualSenseEdge => "DualSense Edge",
            Model::DualShock4 => "DualShock 4",
        }
    }
    fn is_dualsense(self) -> bool {
        matches!(self, Model::DualSense | Model::DualSenseEdge)
    }
}

/// Our own button bit layout (independent of the wire format).
pub mod btn {
    pub const CROSS: u32 = 1 << 0;
    pub const CIRCLE: u32 = 1 << 1;
    pub const SQUARE: u32 = 1 << 2;
    pub const TRIANGLE: u32 = 1 << 3;
    pub const L1: u32 = 1 << 4;
    pub const R1: u32 = 1 << 5;
    pub const L2: u32 = 1 << 6;
    pub const R2: u32 = 1 << 7;
    pub const CREATE: u32 = 1 << 8;
    pub const OPTIONS: u32 = 1 << 9;
    pub const L3: u32 = 1 << 10;
    pub const R3: u32 = 1 << 11;
    pub const PS: u32 = 1 << 12;
    pub const TOUCHPAD: u32 = 1 << 13;
    pub const MUTE: u32 = 1 << 14;
    pub const UP: u32 = 1 << 16;
    pub const DOWN: u32 = 1 << 17;
    pub const LEFT: u32 = 1 << 18;
    pub const RIGHT: u32 = 1 << 19;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PadState {
    pub lx: u8,
    pub ly: u8,
    pub rx: u8,
    pub ry: u8,
    pub l2: u8,
    pub r2: u8,
    pub buttons: u32,
}

impl Default for PadState {
    fn default() -> Self {
        PadState { lx: 128, ly: 128, rx: 128, ry: 128, l2: 0, r2: 0, buttons: 0 }
    }
}

impl PadState {
    pub fn pressed(&self, b: u32) -> bool {
        self.buttons & b != 0
    }
}

fn hat_to_dpad(hat: u8) -> u32 {
    use btn::*;
    match hat & 0x0F {
        0 => UP,
        1 => UP | RIGHT,
        2 => RIGHT,
        3 => DOWN | RIGHT,
        4 => DOWN,
        5 => DOWN | LEFT,
        6 => LEFT,
        7 => UP | LEFT,
        _ => 0,
    }
}

fn decode_buttons(b0: u8, b1: u8, b2: u8) -> u32 {
    use btn::*;
    let mut b = hat_to_dpad(b0);
    let bit = |byte: u8, n: u8, flag: u32| if byte & (1 << n) != 0 { flag } else { 0 };
    b |= bit(b0, 4, SQUARE) | bit(b0, 5, CROSS) | bit(b0, 6, CIRCLE) | bit(b0, 7, TRIANGLE);
    b |= bit(b1, 0, L1) | bit(b1, 1, R1) | bit(b1, 2, L2) | bit(b1, 3, R2);
    b |= bit(b1, 4, CREATE) | bit(b1, 5, OPTIONS) | bit(b1, 6, L3) | bit(b1, 7, R3);
    b |= bit(b2, 0, PS) | bit(b2, 1, TOUCHPAD) | bit(b2, 2, MUTE);
    b
}

/// DualShock 4 style layout (also DualSense Bluetooth "simple" report):
/// LX LY RX RY B0 B1 B2 L2 R2
fn parse_ds4_layout(r: &[u8], o: usize) -> Option<PadState> {
    let s = r.get(o..o + 9)?;
    Some(PadState {
        lx: s[0],
        ly: s[1],
        rx: s[2],
        ry: s[3],
        l2: s[7],
        r2: s[8],
        // On DS4 the top 6 bits of B2 are a frame counter, keep only PS + touchpad.
        buttons: decode_buttons(s[4], s[5], s[6] & 0x03),
    })
}

/// DualSense full layout: LX LY RX RY L2 R2 SEQ B0 B1 B2
fn parse_ds5_layout(r: &[u8], o: usize) -> Option<PadState> {
    let s = r.get(o..o + 10)?;
    Some(PadState {
        lx: s[0],
        ly: s[1],
        rx: s[2],
        ry: s[3],
        l2: s[4],
        r2: s[5],
        buttons: decode_buttons(s[7], s[8], s[9]),
    })
}

/// Parse one HID input report (first byte = report id).
pub fn parse_report(model: Model, bluetooth: bool, r: &[u8]) -> Option<PadState> {
    let id = *r.first()?;
    if model.is_dualsense() {
        match (id, bluetooth) {
            (0x01, false) => parse_ds5_layout(r, 1),
            (0x01, true) => parse_ds4_layout(r, 1),
            (0x31, true) => parse_ds5_layout(r, 2),
            _ => None,
        }
    } else {
        match id {
            0x01 => parse_ds4_layout(r, 1),
            0x11..=0x19 => parse_ds4_layout(r, 3),
            _ => None,
        }
    }
}

fn axis(v: u8, invert: bool) -> i16 {
    let f = (v as f32 - 127.5) / 127.5;
    let f = if invert { -f } else { f };
    (f * 32767.0).round().clamp(-32768.0, 32767.0) as i16
}

/// Map a PlayStation pad state onto an Xbox 360 pad (by position, so the
/// layout feels the same: Cross = A, Circle = B, Square = X, Triangle = Y).
/// The PS button becomes Guide only if `ps_as_guide` (Windows opens Game Bar on Guide).
pub fn to_xinput(s: &PadState, ps_as_guide: bool) -> XGamepad {
    let map: [(u32, u16); 16] = [
        (btn::CROSS, XButtons::A),
        (btn::CIRCLE, XButtons::B),
        (btn::SQUARE, XButtons::X),
        (btn::TRIANGLE, XButtons::Y),
        (btn::L1, XButtons::LB),
        (btn::R1, XButtons::RB),
        (btn::CREATE, XButtons::BACK),
        (btn::TOUCHPAD, XButtons::BACK),
        (btn::OPTIONS, XButtons::START),
        (btn::L3, XButtons::LTHUMB),
        (btn::R3, XButtons::RTHUMB),
        (btn::PS, XButtons::GUIDE),
        (btn::UP, XButtons::UP),
        (btn::DOWN, XButtons::DOWN),
        (btn::LEFT, XButtons::LEFT),
        (btn::RIGHT, XButtons::RIGHT),
    ];
    let mut raw = 0u16;
    for (ps, x) in map {
        if ps == btn::PS && !ps_as_guide {
            continue;
        }
        if s.pressed(ps) {
            raw |= x;
        }
    }
    XGamepad {
        buttons: XButtons { raw },
        left_trigger: s.l2,
        right_trigger: s.r2,
        thumb_lx: axis(s.lx, false),
        thumb_ly: axis(s.ly, true),
        thumb_rx: axis(s.rx, false),
        thumb_ry: axis(s.ry, true),
    }
}

// ---------------------------------------------------------------------------
// Output: rumble, lightbar, player lights
// ---------------------------------------------------------------------------

/// What we want the physical controller to show / do.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Output {
    /// Xbox "large" (left, low-frequency) motor.
    pub large: u8,
    /// Xbox "small" (right, high-frequency) motor.
    pub small: u8,
    pub rgb: (u8, u8, u8),
    /// DualSense player lights (5 bits, left to right).
    pub player_leds: u8,
}

/// Lightbar colour per player (1-4), like a PlayStation does it.
const PLAYER_RGB: [(u8, u8, u8); 4] = [(0, 64, 255), (255, 24, 24), (24, 255, 64), (255, 48, 200)];
/// DualSense player-light patterns for players 1-4 (same as the console).
const PLAYER_LEDS: [u8; 4] = [0b00100, 0b01010, 0b10101, 0b11011];
/// What we leave the lights as when the game closes.
const IDLE: Output = Output { large: 0, small: 0, rgb: (0, 0, 64), player_leds: 0 };

impl Output {
    pub fn for_player(index: u32) -> Output {
        let i = (index as usize).min(3);
        Output { large: 0, small: 0, rgb: PLAYER_RGB[i], player_leds: PLAYER_LEDS[i] }
    }
}

/// CRC-32 (IEEE), as used to sign Bluetooth output reports.
fn crc32(chunks: &[&[u8]]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for chunk in chunks {
        for &b in *chunk {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
    }
    !crc
}

fn sign_bt(r: &mut [u8]) {
    let n = r.len() - 4;
    let crc = crc32(&[&[0xA2], &r[..n]]);
    r[n..].copy_from_slice(&crc.to_le_bytes());
}

/// Build the HID output report that applies `o`. `seq` is a 0-15 counter (DualSense Bluetooth).
/// `fade_in` asks a DualSense to drop its own start-up light animation first.
pub fn output_report(model: Model, bluetooth: bool, seq: u8, o: &Output, fade_in: bool) -> Vec<u8> {
    if model.is_dualsense() {
        let (mut r, c) = if bluetooth {
            let mut r = vec![0u8; 78];
            r[0] = 0x31;
            r[1] = (seq & 0x0F) << 4;
            r[2] = 0x10;
            (r, 3)
        } else {
            let mut r = vec![0u8; 48];
            r[0] = 0x02;
            (r, 1)
        };
        if fade_in {
            r[c + 38] = 0x02; // lightbar setup control enable
            r[c + 41] = 0x02; // light out (end the start-up animation)
        } else {
            r[c] = 0x01 | 0x02; // compatible vibration + haptics select (plain rumble motors)
            r[c + 1] = 0x04 | 0x10; // lightbar + player lights
            r[c + 2] = o.small;
            r[c + 3] = o.large;
            r[c + 42] = 0x00; // full brightness
            r[c + 43] = o.player_leds & 0x1F;
            (r[c + 44], r[c + 45], r[c + 46]) = o.rgb;
        }
        if bluetooth {
            sign_bt(&mut r);
        }
        r
    } else {
        let (mut r, c) = if bluetooth {
            let mut r = vec![0u8; 78];
            r[0] = 0x11;
            r[1] = 0xC0; // HID report + CRC
            (r, 3)
        } else {
            let mut r = vec![0u8; 32];
            r[0] = 0x05;
            (r, 1)
        };
        r[c] = 0x01 | 0x02; // motors + lightbar
        r[c + 3] = o.small;
        r[c + 4] = o.large;
        (r[c + 5], r[c + 6], r[c + 7]) = o.rgb;
        if bluetooth {
            sign_bt(&mut r);
        }
        r
    }
}

/// Sends output reports to one physical controller, only when something changed.
struct Feedback {
    model: Model,
    bluetooth: bool,
    seq: u8,
    last: Option<Output>,
    broken: bool,
}

impl Feedback {
    fn send(&mut self, dev: &HidDevice, o: Output) {
        if self.broken || self.last == Some(o) {
            return;
        }
        if self.last.is_none() && self.model.is_dualsense() {
            self.write(dev, &o, true);
        }
        self.write(dev, &o, false);
        self.last = Some(o);
    }

    fn write(&mut self, dev: &HidDevice, o: &Output, fade_in: bool) {
        let r = output_report(self.model, self.bluetooth, self.seq, o, fade_in);
        self.seq = (self.seq + 1) & 0x0F;
        if let Err(e) = dev.write(&r) {
            log::line(&format!("Couldn't send rumble/lights to the controller: {e}"));
            self.broken = true;
        }
    }
}

// ---------------------------------------------------------------------------
// Live status shared with the UI
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ConnectedPad {
    pub path: String,
    pub model: Model,
    pub bluetooth: bool,
    pub state: PadState,
}

pub type SharedPads = Arc<Mutex<Vec<ConnectedPad>>>;

/// Running bridge or monitor. Dropping it stops everything and unplugs virtual pads.
pub struct Bridge {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    pub pads: SharedPads,
}

impl Bridge {
    /// Start mirroring every connected PlayStation controller to a virtual Xbox pad.
    /// Fails early (with a friendly message) if the ViGEmBus driver is missing.
    pub fn start(opts: BridgeOptions) -> Result<Bridge, String> {
        let client = Client::connect().map_err(|e| match e {
            vigem_client::Error::BusNotFound => "The ViGEmBus controller driver is not installed.".to_string(),
            other => format!("Could not talk to the ViGEmBus driver: {other}"),
        })?;
        Ok(Self::spawn(Some((Arc::new(client), opts))))
    }

    /// Only read controllers (for the UI's live test panel); creates no virtual pads.
    pub fn monitor() -> Bridge {
        Self::spawn(None)
    }

    fn spawn(client: Option<(Arc<Client>, BridgeOptions)>) -> Bridge {
        let stop = Arc::new(AtomicBool::new(false));
        let pads: SharedPads = Arc::new(Mutex::new(Vec::new()));
        let (s, p) = (stop.clone(), pads.clone());
        let handle = thread::Builder::new().name("pad-scan".into()).spawn(move || scan_loop(client, s, p)).ok();
        Bridge { stop, handle, pads }
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BridgeOptions {
    pub ps_as_guide: bool,
}

struct Worker {
    handle: JoinHandle<()>,
}

fn scan_loop(client: Option<(Arc<Client>, BridgeOptions)>, stop: Arc<AtomicBool>, pads: SharedPads) {
    let mut api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            log::line(&format!("HID init failed: {e}"));
            return;
        }
    };
    let mut workers: HashMap<String, Worker> = HashMap::new();
    let mut first = true;

    while !stop.load(Ordering::SeqCst) {
        if !first {
            // Re-scan about once a second, but stay responsive to stop.
            for _ in 0..10 {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        first = false;
        if stop.load(Ordering::SeqCst) {
            break;
        }

        // Reap finished workers (controller unplugged / switched off) so they can reconnect.
        workers.retain(|_, w| !w.handle.is_finished());

        if api.refresh_devices().is_err() {
            continue;
        }
        let candidates: Vec<(CString, String, Model, bool)> = api
            .device_list()
            .filter(|d| d.vendor_id() == SONY_VID)
            .filter(|d| d.usage_page() == 0x01 && d.usage() == 0x05)
            .filter_map(|d| {
                let model = Model::from_pid(d.product_id())?;
                let path = d.path().to_owned();
                let key = path.to_string_lossy().to_lowercase();
                Some((path, key, model, matches!(d.bus_type(), BusType::Bluetooth)))
            })
            .collect();

        for (path, key, model, bluetooth) in candidates {
            if workers.contains_key(&key) {
                continue;
            }
            let dev = match api.open_path(&path) {
                Ok(d) => d,
                Err(_) => continue,
            };
            log::line(&format!(
                "Controller found: {} over {}",
                model.name(),
                if bluetooth { "Bluetooth" } else { "USB" }
            ));
            let (s, p, c, k) = (stop.clone(), pads.clone(), client.clone(), key.clone());
            let Ok(handle) = thread::Builder::new()
                .name("pad-worker".into())
                .spawn(move || pad_worker(dev, k, model, bluetooth, c, s, p))
            else {
                continue;
            };
            workers.insert(key, Worker { handle });
        }
    }

    for (_, w) in workers.drain() {
        let _ = w.handle.join();
    }
}

fn pad_worker(
    dev: HidDevice,
    key: String,
    model: Model,
    bluetooth: bool,
    client: Option<(Arc<Client>, BridgeOptions)>,
    stop: Arc<AtomicBool>,
    pads: SharedPads,
) {
    let mut target = None;
    let mut opts = BridgeOptions::default();
    let mut feedback = Feedback { model, bluetooth, seq: 0, last: None, broken: false };
    let mut lights = IDLE;
    let mut rumble_rx: Option<Receiver<XNotification>> = None;
    let mut rumble_thread = None;
    if let Some((client, o)) = client {
        opts = o;
        let mut t = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
        match t.plugin().and_then(|_| t.wait_ready()) {
            Ok(()) => {
                let player = t.get_user_index().unwrap_or(0);
                log::line(&format!("Virtual Xbox controller connected (player {}).", player + 1));
                lights = Output::for_player(player);
                feedback.send(&dev, lights);
                // Rumble requests from the game arrive on their own thread.
                match t.request_notification() {
                    Ok(req) => {
                        let (tx, rx) = channel();
                        rumble_thread = Some(req.spawn_thread(move |_, n| {
                            let _ = tx.send(n);
                        }));
                        rumble_rx = Some(rx);
                    }
                    Err(e) => log::line(&format!("Rumble unavailable: {e}")),
                }
                target = Some(t);
            }
            Err(e) => {
                log::line(&format!("Could not create virtual Xbox controller: {e}"));
                return;
            }
        }
    }

    if let Ok(mut list) = pads.lock() {
        list.push(ConnectedPad { path: key.clone(), model, bluetooth, state: PadState::default() });
    }

    let mut buf = [0u8; 128];
    let mut last: Option<PadState> = None;
    while !stop.load(Ordering::SeqCst) {
        if let Some(rx) = &rumble_rx
            && let Some(n) = rx.try_iter().last()
        {
            feedback.send(&dev, Output { large: n.large_motor, small: n.small_motor, ..lights });
        }
        // Short timeout so rumble starts promptly even when no input is arriving.
        match dev.read_timeout(&mut buf, 10) {
            Ok(0) => continue,
            Ok(n) => {
                if last.is_none() {
                    log::line(&format!("First input report: id {:#04x}, {n} bytes", buf[0]));
                }
                let Some(state) = parse_report(model, bluetooth, &buf[..n]) else { continue };
                if last == Some(state) {
                    continue;
                }
                last = Some(state);
                if let Some(t) = target.as_mut() {
                    let _ = t.update(&to_xinput(&state, opts.ps_as_guide));
                }
                if let Ok(mut list) = pads.lock()
                    && let Some(p) = list.iter_mut().find(|p| p.path == key)
                {
                    p.state = state;
                }
            }
            Err(_) => {
                log::line(&format!("{} disconnected.", model.name()));
                break;
            }
        }
    }

    if let Some(mut t) = target {
        // Stop any rumble and put the lights back before letting go.
        feedback.send(&dev, IDLE);
        let _ = t.unplug();
        drop(t);
        if let Some(h) = rumble_thread {
            let _ = h.join();
        }
    }
    if let Ok(mut list) = pads.lock() {
        list.retain(|p| p.path != key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dualsense_usb_report() {
        // id, LX LY RX RY L2 R2 seq B0 B1 B2
        let mut r = [0u8; 64];
        r[..11].copy_from_slice(&[0x01, 0, 255, 128, 128, 200, 10, 0, 0x28, 0x11, 0x01]);
        let s = parse_report(Model::DualSense, false, &r).unwrap();
        assert_eq!((s.lx, s.ly, s.l2, s.r2), (0, 255, 200, 10));
        // hat 8 = none, bit5 = cross
        assert!(s.pressed(btn::CROSS));
        assert!(!s.pressed(btn::UP));
        assert!(s.pressed(btn::L1) && s.pressed(btn::CREATE) && s.pressed(btn::PS));
    }

    #[test]
    fn dualsense_bt_full_report() {
        let mut r = [0u8; 78];
        r[0] = 0x31;
        r[2..12].copy_from_slice(&[128, 128, 128, 128, 0, 255, 0, 0x80 | 2, 0x20, 0x00]);
        let s = parse_report(Model::DualSenseEdge, true, &r).unwrap();
        assert!(s.pressed(btn::TRIANGLE) && s.pressed(btn::RIGHT) && s.pressed(btn::OPTIONS));
        assert_eq!(s.r2, 255);
    }

    #[test]
    fn dualsense_bt_simple_report() {
        let r = [0x01, 128, 128, 128, 128, 0x14, 0x02, 0x00, 50, 60];
        let s = parse_report(Model::DualSense, true, &r).unwrap();
        assert!(s.pressed(btn::SQUARE) && s.pressed(btn::DOWN) && s.pressed(btn::R1));
        assert_eq!((s.l2, s.r2), (50, 60));
    }

    #[test]
    fn xinput_mapping() {
        let s = PadState { lx: 255, ly: 0, rx: 0, ry: 255, l2: 7, r2: 9, buttons: btn::CROSS | btn::PS };
        let x = to_xinput(&s, true);
        assert_eq!(x.thumb_lx, 32767);
        assert_eq!(x.thumb_ly, 32767); // stick pushed up = positive Y in XInput
        assert_eq!(x.thumb_rx, -32767);
        assert_eq!(x.thumb_ry, -32767);
        assert_eq!(x.buttons.raw, XButtons::A | XButtons::GUIDE);
        assert_eq!(to_xinput(&s, false).buttons.raw, XButtons::A);
        let c = to_xinput(&PadState::default(), false);
        assert!(c.thumb_lx.abs() < 200 && c.thumb_ly.abs() < 200);
    }

    #[test]
    fn crc() {
        assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
        assert_eq!(crc32(&[b"1234", b"56789"]), 0xCBF4_3926);
    }

    #[test]
    fn output_reports() {
        let o = Output { large: 200, small: 50, rgb: (1, 2, 3), player_leds: 0b00100 };

        let r = output_report(Model::DualSense, false, 0, &o, false);
        assert_eq!(r.len(), 48);
        assert_eq!((r[0], r[1], r[2], r[3], r[4]), (0x02, 0x03, 0x14, 50, 200));
        assert_eq!((r[44], r[45], r[46], r[47]), (0b00100, 1, 2, 3));

        let r = output_report(Model::DualSense, true, 5, &o, false);
        assert_eq!(r.len(), 78);
        assert_eq!((r[0], r[1], r[2], r[3], r[5], r[6]), (0x31, 0x50, 0x10, 0x03, 50, 200));
        assert_eq!((r[47], r[48], r[49]), (1, 2, 3));
        let crc = crc32(&[&[0xA2], &r[..74]]);
        assert_eq!(r[74..], crc.to_le_bytes());

        let r = output_report(Model::DualShock4, false, 0, &o, false);
        assert_eq!(r.len(), 32);
        assert_eq!((r[0], r[1], r[4], r[5], r[6], r[7], r[8]), (0x05, 0x03, 50, 200, 1, 2, 3));

        let r = output_report(Model::DualShock4, true, 0, &o, false);
        assert_eq!(r.len(), 78);
        assert_eq!((r[0], r[1], r[3], r[6], r[7], r[8]), (0x11, 0xC0, 0x03, 50, 200, 1));
        assert_eq!(r[74..], crc32(&[&[0xA2], &r[..74]]).to_le_bytes());
    }
}
