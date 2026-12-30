//! Attack Shark X11 driver (USB cable `1d57:fa55`, 2.4 GHz dongle `1d57:fa60`).
//!
//! The protocol comes from static analysis of the vendor's Windows application; see
//! `docs/ATTACKSHARK_X11_PROTOCOL.md`. Reports `04`, `05` and `06` were verified on a mouse over
//! the 2.4 GHz dongle (read and write); **writing over the cable is still untested**. The driver
//! stays conservative: it always reads the settings before changing them, refuses replies with a
//! bad header or checksum, and reads them back after writing.
//!
//! Transport: HID Feature reports on the collection with Usage Page `0x000B`, Usage `0`.

use crate::driver::attack_shark_x11_buttons::{self as buttons, ButtonMap};
use crate::driver::{
    ButtonAction, DetectedMouse, DeviceInfo, DriverCaps, IdleLightingMode, LightingEffect, MouseDriver,
    NativeLedState, NativeLighting, OnboardProfileConfig, PowerSettings, RgbColor,
};
use crate::error::{MouseError, Result};
use crate::hwlock::{self, HwLock};
use hidapi::{HidApi, HidDevice};
use std::time::{Duration, Instant};

pub const VID: u16 = 0x1D57;
pub const PID_WIRED: u16 = 0xFA55;
/// The 2.4 GHz receiver id is shared with other Attack Shark models.
pub const PID_DONGLE: u16 = 0xFA60;
pub const DRIVER_NAME: &str = "attackshark-x11";
const USAGE_PAGE_CONFIG: u16 = 0x000B;
const REPORT_CTRL: u8 = 0xA0;
const REPORT_DPI: u8 = 0x04;
const REPORT_LIGHT: u8 = 0x05;
const REPORT_POLLING: u8 = 0x06;
const REPORT_BUTTONS: u8 = 0x08;
const REPORT_SNAPSHOT: u8 = 0x0A;
const REPORT_VERSION: u8 = 0x0B;
const DPI_LEN: usize = 0x38;
const LIGHT_LEN: usize = 0x0F;
const POLLING_LEN: usize = 9;
const SNAPSHOT_LEN: usize = 128;

pub const STAGE_COUNT: usize = 8;
pub const DPI_MIN: u16 = 50;
pub const DPI_MAX: u16 = 22000;

/// `(name, wire value)`, in the vendor's order.
pub const NATIVE_LED_MODES: &[(&str, u8)] = &[
    ("off", 0),
    ("static", 1),
    ("breathing", 2),
    ("neon", 3),
    ("color-breathing", 4),
    ("static-dpi", 5),
    ("breathing-dpi", 6),
];
/// CLI speed `1..=5` maps to the vendor slider `4..=8` (wire value `6 - speed`).
pub const LED_SPEED_MAX: u8 = 5;
pub const LED_BRIGHTNESS_MAX: u8 = 8;
/// Ranges of the vendor app's sliders. Debounce is stored as half the milliseconds.
pub const DEEP_SLEEP_MAX: u8 = 60;
pub const SLEEP_HALF_MINUTES_MAX: u8 = 60;
pub const DEBOUNCE_MIN_MS: u8 = 4;
pub const DEBOUNCE_MAX_MS: u8 = 50;

pub const CAPS: DriverCaps = DriverCaps {
    three_zone: false,
    free_rgb_color: true,
    rgb_preview: false,
    idle_rgb: false,
    g_shift: false,
    dpi_shift: false,
    dpi_stage_count: STAGE_COUNT,
    dpi_step: 50,
    button_count: 6,
    plain_buttons_only: false,
    native_led_modes: NATIVE_LED_MODES,
    native_speed_max: LED_SPEED_MAX,
    native_brightness_max: LED_BRIGHTNESS_MAX,
};

// ---- DPI encoding ---------------------------------------------------------------------------

/// The sensor code for step `n` (1..=200) is the `n`-th positive integer not in this list.
const SKIPPED_CODES: [u8; 35] = [
    7, 13, 20, 26, 33, 40, 46, 53, 60, 66, 73, 80, 86, 93, 100, 106, 113, 120, 126, 133, 140, 146,
    153, 160, 166, 173, 180, 186, 193, 200, 206, 213, 220, 226, 233,
];

fn sensor_code(step: u16) -> u8 {
    (1..=u8::MAX)
        .filter(|c| !SKIPPED_CODES.contains(c))
        .nth(usize::from(step) - 1)
        .expect("step is within 1..=200")
}

fn sensor_step(code: u8) -> Option<u16> {
    (1..=200).find(|&s| sensor_code(s) == code)
}

/// One DPI stage on the wire: sensor code plus two doubling flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpiCode {
    pub code: u8,
    /// Bytes 16..24 of the report.
    pub x2: bool,
    /// Bit of bytes 6 and 7 of the report ("slider value >= 221").
    pub high: bool,
}

/// Nearest DPI the vendor UI can express: steps of 50 up to 10000, 100 up to 20000, then 200.
pub fn snap_dpi(dpi: u16) -> u16 {
    let dpi = dpi.clamp(DPI_MIN, DPI_MAX);
    let step = match dpi {
        0..=10000 => 50,
        10001..=20000 => 100,
        _ => 200,
    };
    (dpi + step / 2) / step * step
}

pub fn encode_dpi(dpi: u16) -> Result<DpiCode> {
    if !(DPI_MIN..=DPI_MAX).contains(&dpi) || snap_dpi(dpi) != dpi {
        return Err(MouseError::InvalidArgument(format!(
            "DPI {dpi} is not supported by the X11 ({DPI_MIN}..={DPI_MAX}; nearest: {})",
            snap_dpi(dpi)
        )));
    }
    let (divisor, x2, high) = match dpi {
        0..=10000 => (50, false, false),
        10001..=12000 => (100, true, false),
        12001..=20000 => (100, false, true),
        _ => (200, true, true),
    };
    Ok(DpiCode {
        code: sensor_code(dpi / divisor),
        x2,
        high,
    })
}

pub fn decode_dpi(c: DpiCode) -> Option<u16> {
    let scale = match (c.x2, c.high) {
        (false, false) => 50,
        (true, false) | (false, true) => 100,
        (true, true) => 200,
    };
    sensor_step(c.code).map(|s| s * scale)
}

// ---- report codecs --------------------------------------------------------------------------

/// Big-endian 16-bit sum of `report[3..end]`, stored at `end`.
fn put_checksum(report: &mut [u8], end: usize) {
    let sum = report[3..end]
        .iter()
        .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)));
    report[end..end + 2].copy_from_slice(&sum.to_be_bytes());
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiReport(pub [u8; DPI_LEN]);

impl DpiReport {
    const CHECKSUM_AT: usize = 50;

    pub fn enabled_mask(&self) -> u8 {
        self.0[5]
    }

    /// Enabled stage slots, in order.
    pub fn enabled_slots(&self) -> Vec<usize> {
        (0..STAGE_COUNT)
            .filter(|i| self.enabled_mask() & (1 << i) != 0)
            .collect()
    }

    pub fn angle_snap(&self) -> bool {
        self.0[3] != 0
    }

    pub fn ripple_control(&self) -> bool {
        self.0[4] != 0
    }

    pub fn set_sensor(&mut self, p: &PowerSettings) {
        if let Some(on) = p.angle_snap {
            self.0[3] = u8::from(on);
        }
        if let Some(on) = p.ripple_control {
            self.0[4] = u8::from(on);
        }
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
    }

    /// What the vendor app's "Reset" button stores.
    pub fn vendor_default() -> Self {
        let mut r = [0u8; DPI_LEN];
        r[..3].copy_from_slice(&[REPORT_DPI, DPI_LEN as u8, 1]);
        r[4] = 1;
        // Unused stages hold the lowest code, as on a real mouse.
        r[14..16].fill(1);
        let colors: [[u8; 3]; STAGE_COUNT] = [
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 255, 0],
            [0, 255, 255],
            [255, 0, 255],
            [255, 64, 0],
            [255, 255, 255],
        ];
        r[25..49].copy_from_slice(colors.as_flattened());
        r[49] = 2;
        let mut report = Self(r);
        report
            .set_stages(&[800, 1600, 2400, 3200, 5000, 22000], 1)
            .expect("vendor defaults are valid");
        report
    }

    pub fn active_slot(&self) -> usize {
        usize::from(self.0[24].saturating_sub(1)).min(STAGE_COUNT - 1)
    }

    pub fn dpi(&self, slot: usize) -> Option<u16> {
        decode_dpi(DpiCode {
            code: self.0[8 + slot],
            x2: self.0[16 + slot] != 0,
            high: self.0[6] & (1 << slot) != 0,
        })
    }

    pub fn color(&self, slot: usize) -> RgbColor {
        let at = 25 + slot * 3;
        RgbColor::new(self.0[at], self.0[at + 1], self.0[at + 2])
    }

    pub fn set_dpi(&mut self, slot: usize, dpi: u16) -> Result<()> {
        let c = encode_dpi(dpi)?;
        self.0[8 + slot] = c.code;
        self.0[16 + slot] = u8::from(c.x2);
        let bit = 1u8 << slot;
        let high = if c.high { self.0[6] | bit } else { self.0[6] & !bit };
        self.0[6] = high;
        self.0[7] = high;
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
        Ok(())
    }

    /// Enable exactly `stages.len()` stages and make `active` the current one.
    pub fn set_stages(&mut self, stages: &[u16], active: u8) -> Result<()> {
        if stages.is_empty() || stages.len() > STAGE_COUNT {
            return Err(MouseError::InvalidArgument(format!(
                "the X11 takes 1..={STAGE_COUNT} DPI stages, got {}",
                stages.len()
            )));
        }
        if usize::from(active) >= stages.len() {
            return Err(MouseError::InvalidArgument(format!(
                "default stage index {active} is outside the {} stages",
                stages.len()
            )));
        }
        for (slot, &dpi) in stages.iter().enumerate() {
            self.set_dpi(slot, dpi)?;
        }
        self.0[5] = (u16::MAX >> (16 - stages.len())) as u8;
        self.0[24] = active + 1;
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightReport(pub [u8; LIGHT_LEN]);

impl LightReport {
    const CHECKSUM_AT: usize = 11;

    pub fn mode(&self) -> u8 {
        self.0[3] >> 4
    }
    pub fn speed(&self) -> u8 {
        6u8.saturating_sub(self.0[4] & 0x0F).clamp(1, LED_SPEED_MAX)
    }
    /// The vendor app's "Deep Sleep Time", in minutes.
    pub fn deep_sleep_minutes(&self) -> u8 {
        (self.0[4] & 0xF0) | (self.0[5] >> 4)
    }
    pub fn brightness(&self) -> u8 {
        self.0[5] & 0x0F
    }
    pub fn color(&self) -> RgbColor {
        RgbColor::new(self.0[6], self.0[7], self.0[8])
    }
    /// The vendor app's "Sleep Time", in units of half a minute.
    pub fn sleep_half_minutes(&self) -> u8 {
        self.0[9]
    }
    pub fn debounce_ms(&self) -> u8 {
        self.0[10].saturating_mul(2)
    }

    pub fn vendor_default() -> Self {
        // Lighting off, slider 6, deep sleep 10 min, green, sleep 0.5 min, debounce 8 ms.
        let mut report = Self([
            REPORT_LIGHT, LIGHT_LEN as u8, 1, 0x00, 0x03, 0xA8, 0x00, 0xFF, 0x00, 0x01, 0x04, 0, 0,
            0, 0,
        ]);
        report.finish();
        report
    }

    fn finish(&mut self) {
        // Only the two static modes keep a user brightness; the vendor app sends 8 otherwise.
        if !matches!(self.mode(), 1 | 5) {
            self.0[5] = (self.0[5] & 0xF0) | LED_BRIGHTNESS_MAX;
        }
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
    }

    pub fn set_mode(&mut self, mode: u8) {
        self.0[3] = mode << 4;
        self.finish();
    }
    pub fn set_color(&mut self, c: RgbColor) {
        self.0[6..9].copy_from_slice(&[c.r, c.g, c.b]);
        self.finish();
    }
    pub fn set_speed(&mut self, speed: u8) -> Result<()> {
        check_range("LED speed", speed, 1, LED_SPEED_MAX)?;
        self.0[4] = (self.0[4] & 0xF0) | (6 - speed);
        self.finish();
        Ok(())
    }
    pub fn set_brightness(&mut self, level: u8) -> Result<()> {
        check_range("LED brightness", level, 1, LED_BRIGHTNESS_MAX)?;
        if !matches!(self.mode(), 1 | 5) {
            return Err(MouseError::InvalidArgument(
                "brightness only applies to the `static` and `static-dpi` modes".into(),
            ));
        }
        self.0[5] = (self.0[5] & 0xF0) | level;
        self.finish();
        Ok(())
    }

    /// The timers and debounce of `p`; its sensor switches belong to report `04`.
    pub fn set_power(&mut self, p: &PowerSettings) -> Result<()> {
        check_power(p)?;
        if let Some(min) = p.deep_sleep_minutes {
            self.0[4] = (min & 0xF0) | (self.0[4] & 0x0F);
            self.0[5] = (min << 4) | (self.0[5] & 0x0F);
        }
        if let Some(t) = p.sleep_half_minutes {
            self.0[9] = t;
        }
        if let Some(ms) = p.debounce_ms {
            self.0[10] = ms / 2;
        }
        self.finish();
        Ok(())
    }
}

fn check_power(p: &PowerSettings) -> Result<()> {
    if let Some(min) = p.deep_sleep_minutes {
        check_range("deep sleep minutes", min, 1, DEEP_SLEEP_MAX)?;
    }
    if let Some(t) = p.sleep_half_minutes {
        check_range("sleep time (half minutes)", t, 1, SLEEP_HALF_MINUTES_MAX)?;
    }
    if let Some(ms) = p.debounce_ms {
        check_range("debounce (ms)", ms, DEBOUNCE_MIN_MS, DEBOUNCE_MAX_MS)?;
        if ms % 2 != 0 {
            return Err(MouseError::InvalidArgument(format!(
                "debounce (ms) must be even, got {ms}"
            )));
        }
    }
    Ok(())
}

fn check_range(what: &str, value: u8, min: u8, max: u8) -> Result<()> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(MouseError::InvalidArgument(format!(
            "{what} must be {min}..={max}, got {value}"
        )))
    }
}

const POLLING: [(u16, u8); 4] = [(125, 8), (250, 4), (500, 2), (1000, 1)];

pub fn polling_report(hz: u16) -> Result<[u8; POLLING_LEN]> {
    let (_, code) = POLLING.iter().find(|(h, _)| *h == hz).ok_or_else(|| {
        MouseError::InvalidArgument(format!("polling rate must be 125, 250, 500 or 1000, got {hz}"))
    })?;
    Ok([REPORT_POLLING, POLLING_LEN as u8, 1, *code, !*code, 0, 0, 0, 0])
}

pub fn polling_hz(code: u8) -> Option<u16> {
    POLLING.iter().find(|(_, c)| *c == code).map(|(h, _)| *h)
}

/// Accept a report read from the mouse only if its header and checksum are right.
fn validate_reply(id: u8, buf: &[u8]) -> Result<()> {
    let checksum_at = match id {
        REPORT_DPI => Some(DpiReport::CHECKSUM_AT),
        REPORT_LIGHT => Some(LightReport::CHECKSUM_AT),
        REPORT_BUTTONS => Some(buttons::BUTTONS_LEN - 2),
        _ => None,
    };
    let header_ok = buf[0] == id && usize::from(buf[1]) == buf.len();
    let checksum_ok = checksum_at.is_none_or(|at| {
        let mut expected = buf.to_vec();
        put_checksum(&mut expected, at);
        expected == buf
    });
    if header_ok && checksum_ok {
        Ok(())
    } else {
        Err(MouseError::Protocol(format!(
            "unexpected reply for report {id:#04x}, nothing was changed: {}",
            hex(buf)
        )))
    }
}

/// Reports `06`, `04`, `05` and `08`, as the mouse packs them into report `0A`.
struct Settings {
    polling: [u8; POLLING_LEN],
    dpi: DpiReport,
    light: LightReport,
    buttons: Result<[u8; buttons::BUTTONS_LEN]>,
}

/// Unpack report `0A` (layout in the protocol notes). Each rebuilt report goes through the same
/// header and checksum checks as one read on its own.
fn parse_snapshot(s: &[u8; SNAPSHOT_LEN]) -> Result<Settings> {
    fn rebuild<const N: usize>(id: u8, body: &[u8], sum_le: &[u8]) -> Result<[u8; N]> {
        let mut r = [0u8; N];
        r[..3].copy_from_slice(&[id, N as u8, 1]);
        r[3..3 + body.len()].copy_from_slice(body);
        r[3 + body.len()..5 + body.len()].copy_from_slice(&[sum_le[1], sum_le[0]]);
        validate_reply(id, &r)?;
        Ok(r)
    }
    // Report `06` has no checksum, only the code followed by its complement.
    if s[..3] != [REPORT_SNAPSHOT, SNAPSHOT_LEN as u8, 1] || s[4] != !s[3] {
        return Err(MouseError::Protocol(format!(
            "unexpected settings snapshot: {}",
            hex(s)
        )));
    }
    Ok(Settings {
        polling: [REPORT_POLLING, POLLING_LEN as u8, 1, s[3], s[4], 0, 0, 0, 0],
        dpi: DpiReport(rebuild(REPORT_DPI, &s[5..52], &s[53..55])?),
        light: LightReport(rebuild(REPORT_LIGHT, &s[55..63], &s[63..65])?),
        buttons: rebuild(REPORT_BUTTONS, &s[65..119], &s[119..121]),
    })
}

/// Battery state, which the mouse only reports on its own (there is no query).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// Input event `03 55 40 <state> <percent>`.
fn battery_event(event: &[u8], wireless: bool) -> Option<Battery> {
    match *event {
        // Over the cable state 2 means full: the vendor app shows 100% and ignores the byte.
        [3, 0x55, 0x40, 2, ..] if !wireless => Some(Battery {
            percent: 100,
            charging: false,
        }),
        [3, 0x55, 0x40, state, percent, ..] if percent <= 100 => Some(Battery {
            percent,
            // The vendor app's rule differs per connection.
            charging: if wireless { state == 3 } else { state != 2 },
        }),
        _ => None,
    }
}

/// Listen for the next battery event. Sends nothing, so it needs no hardware lock.
pub fn read_battery(
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    timeout: Duration,
) -> Result<Option<Battery>> {
    let api = HidApi::new()?;
    let Some(mouse) = try_open(&api, filter_vid, filter_pid, false)? else {
        return Err(MouseError::DeviceNotFound);
    };
    let deadline = Instant::now() + timeout;
    let mut event = [0u8; 8];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let n = mouse
            .device
            .read_timeout(&mut event, left.as_millis() as i32)?;
        if let Some(battery) = battery_event(&event[..n], mouse.wireless()) {
            return Ok(Some(battery));
        }
    }
    Ok(None)
}

/// Input event `03 55 50 <status> <report id>`: the mouse's answer to a write. `None` for any
/// other event, `Some(true)` when report `id` was accepted.
fn write_ack(event: &[u8], id: u8) -> Option<bool> {
    match event {
        [3, 0x55, 0x50, status, reply_id, ..] if *reply_id == id => Some(*status == 0),
        _ => None,
    }
}

fn native_mode_from_name(name: &str) -> Result<u8> {
    let name = name.trim().to_ascii_lowercase();
    NATIVE_LED_MODES
        .iter()
        .find(|(n, v)| *n == name || name.parse() == Ok(*v))
        .map(|(_, v)| *v)
        .ok_or_else(|| {
            let names: Vec<&str> = NATIVE_LED_MODES.iter().map(|(n, _)| *n).collect();
            MouseError::InvalidArgument(format!(
                "unknown X11 lighting mode '{name}' (one of: {})",
                names.join(", ")
            ))
        })
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---- device ---------------------------------------------------------------------------------

fn is_config_interface(dev: &hidapi::DeviceInfo) -> bool {
    dev.vendor_id() == VID
        && matches!(dev.product_id(), PID_WIRED | PID_DONGLE)
        && dev.usage_page() == USAGE_PAGE_CONFIG
        && dev.usage() == 0
}

pub fn detect(api: &HidApi) -> Vec<DetectedMouse> {
    let mut seen = std::collections::HashSet::new();
    api.device_list()
        .filter(|d| is_config_interface(d))
        .filter_map(|dev| {
            let path = dev.path().to_string_lossy().into_owned();
            seen.insert(path.clone()).then(|| DetectedMouse {
                driver_name: DRIVER_NAME,
                model_hint: "Attack Shark X11",
                vendor_id: dev.vendor_id(),
                product_id: dev.product_id(),
                usage_page: dev.usage_page(),
                interface_number: dev.interface_number(),
                path,
                product_string: dev
                    .product_string()
                    .unwrap_or("Attack Shark X11")
                    .to_string(),
            })
        })
        .collect()
}

pub fn try_open(
    api: &HidApi,
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    hold_hw_lock: bool,
) -> Result<Option<X11Driver>> {
    let mut failure = None;
    for info in api.device_list().filter(|d| {
        is_config_interface(d)
            && filter_vid.is_none_or(|v| v == d.vendor_id())
            && filter_pid.is_none_or(|p| p == d.product_id())
    }) {
        let lock = hold_hw_lock
            .then(|| hwlock::acquire(Duration::from_secs(10)))
            .flatten();
        let path = info.path().to_string_lossy().into_owned();
        let device = match info.open_device(api) {
            Ok(device) => device,
            Err(source) => {
                let error =
                    crate::driver::open_error(info.vendor_id(), info.product_id(), &path, source);
                crate::driver::keep_failure(&mut failure, error);
                continue;
            }
        };
        return Ok(Some(X11Driver {
            device,
            pid: info.product_id(),
            path,
            product: info
                .product_string()
                .unwrap_or("Attack Shark X11")
                .to_string(),
            serial: info.serial_number().filter(|s| !s.is_empty()).map(String::from),
            wrote: false,
            _lock: lock,
        }));
    }
    failure.map_or(Ok(None), Err)
}

pub struct X11Driver {
    device: HidDevice,
    pid: u16,
    path: String,
    product: String,
    serial: Option<String>,
    /// Set by any write: from then on the settings are read report by report, the way writes are
    /// verified.
    wrote: bool,
    _lock: Option<HwLock>,
}

impl X11Driver {
    fn wireless(&self) -> bool {
        self.pid == PID_DONGLE
    }

    /// Time the vendor app gives the mouse to handle a packet.
    fn settle(&self) -> Duration {
        Duration::from_millis(if self.wireless() { 500 } else { 200 })
    }

    /// Ask the mouse for report `id` and fetch it, repeating the request like the vendor app.
    fn request<const N: usize>(&self, id: u8, flag: u8) -> Result<[u8; N]> {
        self.request_tries(id, flag, 5)
    }

    fn request_tries<const N: usize>(&self, id: u8, flag: u8, tries: u8) -> Result<[u8; N]> {
        for _ in 0..tries {
            self.device
                .send_feature_report(&[REPORT_CTRL, id, N as u8, 0, flag, 0, 0, 0])?;
            std::thread::sleep(self.settle());
            let mut ctrl = [0u8; 8];
            ctrl[0] = REPORT_CTRL;
            self.device.get_feature_report(&mut ctrl)?;
            if ctrl[1] == 1 {
                let mut buf = [0u8; N];
                buf[0] = id;
                self.device.get_feature_report(&mut buf)?;
                return Ok(buf);
            }
        }
        Err(MouseError::Protocol(format!(
            "X11 did not answer the read of report {id:#04x} (asleep or off? move the mouse and retry)"
        )))
    }

    /// Send a configuration report. Over the dongle nothing else may be sent until the mouse
    /// acknowledges it, so wait for that and resend like the vendor app does. Over the cable just
    /// give it time. The caller reads the value back either way.
    fn send_report(&mut self, report: &[u8]) -> Result<()> {
        self.wrote = true;
        if !self.wireless() {
            self.device.send_feature_report(report)?;
            std::thread::sleep(self.settle());
            return Ok(());
        }
        let mut event = [0u8; 8];
        // Discard stale events.
        while self.device.read_timeout(&mut event, 0)? > 0 {}
        for _ in 0..10 {
            self.device.send_feature_report(report)?;
            let deadline = Instant::now() + self.settle();
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                let n = self
                    .device
                    .read_timeout(&mut event, left.as_millis() as i32)?;
                if write_ack(&event[..n], report[0]) == Some(true) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Send packets that have no read command. Over the dongle the acknowledge is the only proof
    /// the mouse took them, so require it; over the cable there is none.
    fn send_unreadable(&mut self, id: u8, packets: &[&[u8]]) -> Result<()> {
        self.wrote = true;
        let mut event = [0u8; 8];
        while self.device.read_timeout(&mut event, 0)? > 0 {}
        for _ in 0..10 {
            for packet in packets {
                self.device.send_feature_report(packet)?;
                std::thread::sleep(self.settle());
            }
            if !self.wireless() {
                return Ok(());
            }
            // The acknowledge is queued by now or arrives shortly; skip unrelated events.
            let deadline = Instant::now() + self.settle();
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                let n = self
                    .device
                    .read_timeout(&mut event, left.as_millis() as i32)?;
                if write_ack(&event[..n], id) == Some(true) {
                    return Ok(());
                }
            }
        }
        Err(MouseError::Protocol(format!(
            "the mouse did not acknowledge report {id:#04x} (asleep or off? move it and retry)"
        )))
    }

    fn read_config<const N: usize>(&mut self, id: u8) -> Result<[u8; N]> {
        let buf: [u8; N] = self.request(id, 1)?;
        validate_reply(id, &buf)?;
        Ok(buf)
    }

    /// Write `new` (skipped when nothing changes) and verify it by reading it back.
    fn write_config<const N: usize>(&mut self, old: &[u8; N], new: &[u8; N]) -> Result<()> {
        if old == new {
            return Ok(());
        }
        backup_once(old);
        let mut last = [0u8; N];
        for _ in 0..3 {
            self.send_report(new)?;
            last = self.read_config::<N>(new[0])?;
            if last[3..] == new[3..] {
                return Ok(());
            }
        }
        Err(MouseError::Protocol(format!(
            "write of report {:#04x} was not confirmed.\n  sent: {}\n  read: {}",
            new[0],
            hex(new),
            hex(&last)
        )))
    }

    fn read_buttons(&self) -> Result<[u8; buttons::BUTTONS_LEN]> {
        let buf = self.request(REPORT_BUTTONS, 1)?;
        validate_reply(REPORT_BUTTONS, &buf)?;
        Ok(buf)
    }

    /// The map in the mouse, completed with what only the cache knows (macro steps, repeat).
    fn current_buttons(&self) -> Result<ButtonMap> {
        complete_buttons(self.read_buttons())
    }

    /// Every stored setting. Over the dongle one `0A` request replaces the four reads; if it fails,
    /// and over the cable (where `0A` was never tried), they are read one by one.
    fn read_settings(&mut self) -> Result<Settings> {
        if self.wireless() && !self.wrote {
            // Few tries: the individual reads below still follow.
            match self
                .request_tries(REPORT_SNAPSHOT, 1, 2)
                .and_then(|s| parse_snapshot(&s))
            {
                Ok(settings) => return Ok(settings),
                Err(e) => eprintln!("[mousectl][warn] reading the reports one by one: {e}"),
            }
        }
        Ok(Settings {
            dpi: self.read_dpi()?,
            light: self.read_light()?,
            polling: self.read_config(REPORT_POLLING)?,
            buttons: self.read_buttons(),
        })
    }

    fn read_dpi(&mut self) -> Result<DpiReport> {
        self.read_config(REPORT_DPI).map(DpiReport)
    }

    fn read_light(&mut self) -> Result<LightReport> {
        self.read_config(REPORT_LIGHT).map(LightReport)
    }

    fn change_dpi(&mut self, f: impl FnOnce(&mut DpiReport) -> Result<()>) -> Result<()> {
        let old = self.read_dpi()?;
        let mut new = old.clone();
        f(&mut new)?;
        self.write_config(&old.0, &new.0)
    }

    fn change_light(&mut self, f: impl FnOnce(&mut LightReport) -> Result<()>) -> Result<()> {
        let old = self.read_light()?;
        let mut new = old.clone();
        f(&mut new)?;
        self.write_config(&old.0, &new.0)
    }
}

fn complete_buttons(report: Result<[u8; buttons::BUTTONS_LEN]>) -> Result<ButtonMap> {
    let cached = ButtonMap::load(&ButtonMap::cache_path())?.unwrap_or_else(ButtonMap::factory);
    Ok(ButtonMap::from_report(&report?, &cached))
}

/// Bring the button cache, which the GUI edits, in line with what the mouse holds. A cache with a
/// macro the mouse no longer has is kept aside, because it cannot be recovered from the mouse.
fn refresh_cache(map: &ButtonMap) {
    let path = ButtonMap::cache_path();
    let Ok(cached) = ButtonMap::load(&path) else {
        return;
    };
    if cached.as_ref() == Some(map) || (cached.is_none() && *map == ButtonMap::factory()) {
        return;
    }
    let drops_macro = cached.is_some_and(|c| {
        c.actions
            .iter()
            .zip(&map.actions)
            .any(|(old, new)| matches!(old, ButtonAction::Macro(_)) && old != new)
    });
    if drops_macro {
        let _ = std::fs::copy(&path, path.with_extension("toml.bak"));
    }
    if let Err(e) = map.save(&path) {
        eprintln!("[mousectl][warn] {e}");
    }
}

/// Keep the first value ever seen for each report, before this program changed it.
fn backup_once(report: &[u8]) {
    let dir = crate::profiles::default_config_dir();
    let path = dir.join(format!("x11-report-{:02x}-initial.bin", report[0]));
    if path.exists() {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, report)) {
        eprintln!("[mousectl][warn] could not save backup {}: {e}", path.display());
    }
}

impl MouseDriver for X11Driver {
    fn driver_name(&self) -> &'static str {
        DRIVER_NAME
    }

    fn capabilities(&self) -> DriverCaps {
        CAPS
    }

    fn info(&mut self) -> Result<DeviceInfo> {
        let Settings {
            dpi,
            light,
            polling,
            buttons: button_report,
        } = self.read_settings()?;

        let (button_map, button_source) = match complete_buttons(button_report) {
            Ok(map) => {
                refresh_cache(&map);
                (map, "read from the mouse")
            }
            Err(e) => {
                eprintln!("[mousectl][warn] could not read the buttons: {e}");
                let cached = ButtonMap::load(&ButtonMap::cache_path())?;
                (
                    cached.unwrap_or_else(ButtonMap::factory),
                    "local cache (the mouse did not answer)",
                )
            }
        };
        let version: Option<[u8; 8]> = self.request(REPORT_VERSION, 0).ok();

        let slots = dpi.enabled_slots();
        let stages: Vec<u16> = slots.iter().filter_map(|&s| dpi.dpi(s)).collect();
        let active = slots
            .iter()
            .position(|&s| s == dpi.active_slot())
            .map(|p| p as u8);
        let mode = light.mode();
        let mode_name = NATIVE_LED_MODES
            .iter()
            .find(|(_, v)| *v == mode)
            .map_or("?", |(n, _)| n);

        let mut extra_details = vec![
            (
                "Connection".into(),
                if self.wireless() { "2.4 GHz dongle" } else { "USB cable" }.into(),
            ),
            (
                "Sleep time".into(),
                format!("{:.1} min", f32::from(light.sleep_half_minutes()) / 2.0),
            ),
            (
                "Deep sleep".into(),
                format!("{} min", light.deep_sleep_minutes()),
            ),
            ("Debounce".into(), format!("{} ms", light.debounce_ms())),
            ("Angle snap".into(), on_off(dpi.angle_snap()).into()),
            ("Ripple control".into(), on_off(dpi.ripple_control()).into()),
            ("Button map".into(), button_source.into()),
            (
                "DPI colours".into(),
                slots
                    .iter()
                    .map(|&s| dpi.color(s).to_string())
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            ("Raw DPI report".into(), hex(&dpi.0)),
            ("Raw light report".into(), hex(&light.0)),
            ("Raw polling report".into(), hex(&polling)),
        ];
        if let Some(v) = version.filter(|v| v[0] == REPORT_VERSION) {
            extra_details.push(("Firmware".into(), format!("{:02X}{:02X}", v[2], v[3])));
        }

        Ok(DeviceInfo {
            driver: DRIVER_NAME.into(),
            product_name: self.product.clone(),
            vendor_id: VID,
            product_id: self.pid,
            serial: self.serial.clone(),
            hid_path: self.path.clone(),
            onboard_mode: Some(true),
            active_profile_sector: None,
            onboard_slots: Vec::new(),
            profile_format: None,
            polling_rate_hz: polling_hz(polling[3]),
            supported_polling_rates: POLLING.iter().map(|(h, _)| *h).collect(),
            current_dpi: dpi.dpi(dpi.active_slot()),
            dpi_range: (DPI_MIN, DPI_MAX),
            dpi_stages: stages,
            default_dpi_index: active,
            dpi_shift_index: None,
            active_dpi_index: active,
            button_count: CAPS.button_count,
            buttons: button_map.actions[..CAPS.button_count].to_vec(),
            g_shift_buttons: Vec::new(),
            // Only carries the stored colour; the mode is in `native_led`.
            lighting_effect: Some(LightingEffect::Fixed {
                color: light.color(),
            }),
            idle_lighting: IdleLightingMode::default(),
            lighting_summary: Some(format!(
                "{mode_name}, {}, speed {}, brightness {}/{LED_BRIGHTNESS_MAX}",
                light.color(),
                light.speed(),
                light.brightness()
            )),
            extra_details,
            caps: CAPS,
            power: Some(PowerSettings {
                deep_sleep_minutes: Some(light.deep_sleep_minutes()),
                sleep_half_minutes: Some(light.sleep_half_minutes()),
                debounce_ms: Some(light.debounce_ms()),
                angle_snap: Some(dpi.angle_snap()),
                ripple_control: Some(dpi.ripple_control()),
            }),
            native_led: Some(NativeLedState {
                mode,
                speed: light.speed(),
                brightness: light.brightness(),
                color_mask: 0,
            }),
        })
    }

    fn set_dpi(&mut self, dpi: u16, slot: Option<u8>, persist: bool) -> Result<()> {
        if !persist {
            return Err(MouseError::InvalidArgument(
                "the X11 has no temporary DPI; drop --no-persist".into(),
            ));
        }
        self.change_dpi(|r| {
            let slot = slot.map_or(r.active_slot(), usize::from);
            if slot >= STAGE_COUNT {
                return Err(MouseError::InvalidArgument(format!(
                    "DPI slot must be 0..={}",
                    STAGE_COUNT - 1
                )));
            }
            r.set_dpi(slot, dpi)
        })
    }

    fn set_dpi_stages(&mut self, stages: &[u16], default_index: u8) -> Result<()> {
        self.change_dpi(|r| r.set_stages(stages, default_index))
    }

    fn set_polling_rate(&mut self, hz: u16) -> Result<()> {
        let new = polling_report(hz)?;
        let old: [u8; POLLING_LEN] = self.read_config(REPORT_POLLING)?;
        self.write_config(&old, &new)
    }

    fn set_lighting(&mut self, effect: LightingEffect, persist: bool) -> Result<()> {
        if !persist {
            return Err(MouseError::InvalidArgument(
                "the X11 has no live preview; drop --no-persist".into(),
            ));
        }
        let (mode, color) = match effect {
            LightingEffect::Off => (0, None),
            LightingEffect::Fixed { color } => (1, Some(color)),
            LightingEffect::Breathing { color, .. } => (2, Some(color)),
            LightingEffect::Cycle { .. } => (3, None),
            LightingEffect::ColorWave { .. } | LightingEffect::ThreeZone { .. } => {
                return Err(MouseError::InvalidArgument(
                    "the X11 has no colour wave or zones; see `rgb native`".into(),
                ))
            }
        };
        self.change_light(|r| {
            r.set_mode(mode);
            if let Some(c) = color {
                r.set_color(c);
            }
            Ok(())
        })
    }

    fn set_native_lighting(&mut self, req: &NativeLighting) -> Result<()> {
        if req.color_mask.is_some() {
            return Err(MouseError::InvalidArgument(
                "the X11 has no colour mask".into(),
            ));
        }
        let mode = req.mode.as_deref().map(native_mode_from_name).transpose()?;
        self.change_light(|r| {
            if let Some(m) = mode {
                r.set_mode(m);
            }
            if let Some(s) = req.speed {
                r.set_speed(s)?;
            }
            if let Some(b) = req.brightness {
                r.set_brightness(b)?;
            }
            Ok(())
        })
    }

    fn set_button_map(&mut self, map: &ButtonMap) -> Result<()> {
        map.validate()?;
        // Macros first, so no button ever points at a slot that is still empty.
        for report in map.macro_reports()? {
            let chunks = buttons::macro_chunks(&report, self.wireless());
            let packets: Vec<&[u8]> = chunks.iter().map(|c| c.as_slice()).collect();
            self.send_unreadable(report[0], &packets)?;
        }
        let report = map.report()?;
        if let Ok(old) = self.read_buttons() {
            backup_once(&old);
        }
        self.send_unreadable(report[0], &[&report])?;
        match self.read_buttons() {
            Ok(stored) if stored != report => {
                return Err(MouseError::Protocol(format!(
                    "the button map was not stored.\n  sent: {}\n  read: {}",
                    hex(&report),
                    hex(&stored)
                )))
            }
            Ok(_) => {}
            Err(e) => eprintln!("[mousectl][warn] could not verify the button map: {e}"),
        }
        map.save(&ButtonMap::cache_path())
    }

    fn read_button_map(&mut self) -> Result<Option<ButtonMap>> {
        self.current_buttons().map(Some)
    }

    /// The vendor app's "Reset": it sends report `0C`, then rewrites every setting with its own
    /// defaults. What `0C` does inside the mouse is unknown, and there is no other reset command.
    fn factory_reset(&mut self) -> Result<()> {
        self.send_report(&[0x0C, 0x0A, 0x01, 0xFE, 0x01, 0xFE, 0, 0, 0, 0])?;
        let dpi = DpiReport::vendor_default();
        self.change_dpi(|r| {
            *r = dpi;
            Ok(())
        })?;
        let light = LightReport::vendor_default();
        self.change_light(|r| {
            *r = light;
            Ok(())
        })?;
        self.set_polling_rate(1000)?;
        self.set_button_map(&ButtonMap::factory())
    }

    fn set_power(&mut self, settings: &PowerSettings) -> Result<()> {
        // Everything is validated before the first write.
        check_power(settings)?;
        if settings.angle_snap.is_some() || settings.ripple_control.is_some() {
            self.change_dpi(|r| {
                r.set_sensor(settings);
                Ok(())
            })?;
        }
        if settings.deep_sleep_minutes.is_some()
            || settings.sleep_half_minutes.is_some()
            || settings.debounce_ms.is_some()
        {
            self.change_light(|r| r.set_power(settings))?;
        }
        Ok(())
    }

    fn set_onboard_mode(&mut self, onboard: bool) -> Result<()> {
        if onboard {
            Ok(())
        } else {
            Err(MouseError::InvalidArgument(
                "the X11 only has onboard mode".into(),
            ))
        }
    }

    /// Unchanged reports are not rewritten. The lighting mode itself comes from
    /// `set_native_lighting`; only the colour is taken from the profile.
    fn apply_onboard_profile(&mut self, config: &OnboardProfileConfig) -> Result<()> {
        self.set_dpi_stages(&config.dpi_stages, config.default_dpi_index)?;
        self.set_polling_rate(config.polling_rate_hz)?;
        if let LightingEffect::Fixed { color } = config.lighting {
            self.change_light(|r| {
                r.set_color(color);
                Ok(())
            })?;
        }
        if let Some(actions) = &config.buttons {
            let old = match self.current_buttons() {
                Ok(map) => map,
                Err(_) => ButtonMap::load(&ButtonMap::cache_path())?
                    .unwrap_or_else(ButtonMap::factory),
            };
            let mut map = old.clone();
            for (slot, action) in map.actions.iter_mut().zip(actions) {
                *slot = action.clone();
            }
            // Only write on a real change.
            if map != old {
                self.set_button_map(&map)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dpi_report() -> DpiReport {
        let mut r = [0u8; DPI_LEN];
        r[..3].copy_from_slice(&[REPORT_DPI, DPI_LEN as u8, 1]);
        r[4] = 1;
        r[49] = 2;
        DpiReport(r)
    }

    fn light_report() -> LightReport {
        let mut r = [0u8; LIGHT_LEN];
        r[..3].copy_from_slice(&[REPORT_LIGHT, LIGHT_LEN as u8, 1]);
        LightReport(r)
    }

    #[test]
    fn sensor_table_matches_vendor_endpoints() {
        assert_eq!(sensor_code(1), 1);
        assert_eq!(sensor_code(7), 8);
        assert_eq!(sensor_code(101), 118);
        assert_eq!(sensor_code(200), 235);
    }

    #[test]
    fn every_supported_dpi_round_trips() {
        for dpi in DPI_MIN..=DPI_MAX {
            if snap_dpi(dpi) == dpi {
                assert_eq!(decode_dpi(encode_dpi(dpi).unwrap()), Some(dpi), "{dpi}");
            } else {
                assert!(encode_dpi(dpi).is_err(), "{dpi}");
            }
        }
    }

    #[test]
    fn dpi_stages_set_mask_active_flags_and_checksum() {
        let mut r = dpi_report();
        r.set_stages(&[800, 1600, 2400, 3200, 5000, 22000], 1).unwrap();
        assert_eq!(r.enabled_mask(), 0x3F);
        assert_eq!(r.active_slot(), 1);
        assert_eq!(r.dpi(1), Some(1600));
        assert_eq!(r.dpi(5), Some(22000));
        assert_eq!((r.0[6], r.0[7], r.0[21]), (0x20, 0x20, 1));
        let sum: u16 = r.0[3..50].iter().map(|&b| u16::from(b)).sum();
        assert_eq!(u16::from_be_bytes([r.0[50], r.0[51]]), sum);

        r.set_stages(&[400; STAGE_COUNT], 0).unwrap();
        assert_eq!(r.enabled_mask(), 0xFF);
        assert!(r.set_stages(&[], 0).is_err());
        assert!(r.set_stages(&[400], 1).is_err());
    }

    #[test]
    fn light_fields_and_checksum() {
        let mut r = light_report();
        r.set_mode(1);
        r.set_color(RgbColor::new(1, 2, 3));
        r.set_speed(3).unwrap();
        r.set_brightness(5).unwrap();
        r.set_power(&PowerSettings {
            deep_sleep_minutes: Some(37),
            sleep_half_minutes: Some(2),
            debounce_ms: Some(8),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(r.debounce_ms(), 8);
        for bad in [2, 7, 52] {
            let p = PowerSettings {
                debounce_ms: Some(bad),
                ..Default::default()
            };
            assert!(r.clone().set_power(&p).is_err(), "{bad}");
        }
        assert_eq!(&r.0[3..11], &[0x10, 0x23, 0x55, 1, 2, 3, 2, 4]);
        assert_eq!((r.deep_sleep_minutes(), r.speed(), r.brightness()), (37, 3, 5));
        let sum: u16 = r.0[3..11].iter().map(|&b| u16::from(b)).sum();
        assert_eq!(u16::from_be_bytes([r.0[11], r.0[12]]), sum);

        // Animated modes force full brightness and keep the sleep timer.
        r.set_mode(2);
        assert_eq!((r.brightness(), r.deep_sleep_minutes()), (8, 37));
        assert!(r.set_brightness(3).is_err());
    }

    #[test]
    fn polling_report_bytes() {
        assert_eq!(polling_report(1000).unwrap(), [6, 9, 1, 1, 0xFE, 0, 0, 0, 0]);
        assert_eq!(polling_report(125).unwrap()[3..5], [8, 0xF7]);
        assert!(polling_report(333).is_err());
        assert_eq!(polling_hz(2), Some(500));
    }

    /// Replies read from a real X11 over the 2.4 GHz dongle.
    const REAL_DPI: [u8; DPI_LEN] = [
        0x04, 0x38, 0x01, 0x00, 0x00, 0x3F, 0x20, 0x20, 0x12, 0x25, 0x38, 0x4B, 0x75, 0x81, 0x01,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x05, 0xFF, 0x00, 0x00, 0x00, 0xFF,
        0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0xFF, 0xFF, 0x40,
        0x00, 0xFF, 0xFF, 0xFF, 0x02, 0x0F, 0x6C, 0x00, 0x00, 0x00, 0x00,
    ];
    const REAL_LIGHT: [u8; LIGHT_LEN] = [
        0x05, 0x0F, 0x01, 0x30, 0x03, 0xA8, 0x00, 0xFF, 0x00, 0x01, 0x02, 0x01, 0xDD, 0x00, 0x00,
    ];

    #[test]
    fn decodes_reports_of_a_real_mouse() {
        validate_reply(REPORT_DPI, &REAL_DPI).unwrap();
        validate_reply(REPORT_LIGHT, &REAL_LIGHT).unwrap();

        let dpi = DpiReport(REAL_DPI);
        let stages: Vec<u16> = dpi.enabled_slots().iter().filter_map(|&s| dpi.dpi(s)).collect();
        assert_eq!(stages, [800, 1600, 2400, 3200, 5000, 22000]);
        assert_eq!(dpi.active_slot(), 4);
        assert_eq!(dpi.color(0), RgbColor::new(255, 0, 0));

        let light = LightReport(REAL_LIGHT);
        assert_eq!((light.mode(), light.speed(), light.brightness()), (3, 3, 8));
        assert_eq!((light.deep_sleep_minutes(), light.debounce_ms()), (10, 4));
        assert_eq!(light.color(), RgbColor::new(0, 255, 0));
    }

    #[test]
    fn rewriting_the_same_values_keeps_a_real_report_intact() {
        let mut dpi = DpiReport(REAL_DPI);
        dpi.set_dpi(5, 22000).unwrap();
        assert_eq!(dpi.0, REAL_DPI);
        // What the GUI sends when "apply" changes nothing about DPI.
        dpi.set_stages(&[800, 1600, 2400, 3200, 5000, 22000], 4).unwrap();
        assert_eq!(dpi.0, REAL_DPI);
        let mut light = LightReport(REAL_LIGHT);
        light.set_mode(3);
        assert_eq!(light.0, REAL_LIGHT);
    }

    #[test]
    fn vendor_defaults_match_the_real_mouse_layout() {
        // The tested mouse differs from the app's defaults only in these fields.
        let mut dpi = DpiReport(REAL_DPI);
        dpi.set_stages(&[800, 1600, 2400, 3200, 5000, 22000], 1).unwrap();
        dpi.set_sensor(&PowerSettings {
            ripple_control: Some(true),
            ..Default::default()
        });
        assert_eq!(DpiReport::vendor_default(), dpi);
        assert!(dpi.ripple_control() && !dpi.angle_snap());

        let light = LightReport::vendor_default();
        validate_reply(REPORT_LIGHT, &light.0).unwrap();
        assert_eq!((light.mode(), light.deep_sleep_minutes()), (0, 10));
        assert_eq!((light.sleep_half_minutes(), light.debounce_ms()), (1, 8));
    }

    #[test]
    fn snapshot_unpacks_into_the_individual_reports() {
        let buttons = ButtonMap::factory().report().unwrap();
        let mut s = [0u8; SNAPSHOT_LEN];
        s[..5].copy_from_slice(&[REPORT_SNAPSHOT, 0x80, 1, 1, 0xFE]);
        s[5..52].copy_from_slice(&REAL_DPI[3..50]);
        s[53..55].copy_from_slice(&[REAL_DPI[51], REAL_DPI[50]]);
        s[55..63].copy_from_slice(&REAL_LIGHT[3..11]);
        s[63..65].copy_from_slice(&[REAL_LIGHT[12], REAL_LIGHT[11]]);
        s[65..119].copy_from_slice(&buttons[3..57]);
        s[119..121].copy_from_slice(&[buttons[58], buttons[57]]);

        let settings = parse_snapshot(&s).unwrap();
        assert_eq!(settings.dpi.0, REAL_DPI);
        assert_eq!(settings.light.0, REAL_LIGHT);
        assert_eq!(settings.polling, polling_report(1000).unwrap());
        assert_eq!(settings.buttons.unwrap(), buttons);

        // A damaged part refuses the snapshot, so the reports are read one by one.
        s[10] ^= 1;
        assert!(parse_snapshot(&s).is_err());
        assert!(parse_snapshot(&[0; SNAPSHOT_LEN]).is_err());
    }

    #[test]
    fn corrupted_replies_are_refused() {
        let mut bad = REAL_DPI;
        bad[8] ^= 1;
        assert!(validate_reply(REPORT_DPI, &bad).is_err());
        assert!(validate_reply(REPORT_LIGHT, &[0; LIGHT_LEN]).is_err());
    }

    /// Event captured after writing report `06` over the dongle.
    #[test]
    fn write_acknowledge_event() {
        let ack = [0x03, 0x55, 0x50, 0x00, 0x06];
        assert_eq!(write_ack(&ack, REPORT_POLLING), Some(true));
        assert_eq!(write_ack(&ack, REPORT_DPI), None);
        assert_eq!(write_ack(&[0x03, 0x55, 0x50, 0x01, 0x06], REPORT_POLLING), Some(false));
        assert_eq!(write_ack(&[0x03, 0x55, 0x40, 0x00, 0x06], REPORT_POLLING), None);
        assert_eq!(write_ack(&[], REPORT_POLLING), None);
    }

    /// Event captured from a real X11 over the dongle.
    #[test]
    fn battery_events() {
        let event = [0x03, 0x55, 0x40, 0x01, 0x40];
        assert_eq!(
            battery_event(&event, true),
            Some(Battery { percent: 64, charging: false })
        );
        assert!(battery_event(&[3, 0x55, 0x40, 3, 64], true).unwrap().charging);
        assert_eq!(battery_event(&[3, 0x55, 0x50, 0, 6], true), None);
        // Cable, from the vendor app's rule; not observed on a mouse.
        assert_eq!(
            battery_event(&[3, 0x55, 0x40, 2, 0], false),
            Some(Battery { percent: 100, charging: false })
        );
        assert!(battery_event(&[3, 0x55, 0x40, 1, 50], false).unwrap().charging);
    }

    #[test]
    fn led_mode_names_and_numbers() {
        assert_eq!(native_mode_from_name("Neon").unwrap(), 3);
        assert_eq!(native_mode_from_name("6").unwrap(), 6);
        assert!(native_mode_from_name("disco").is_err());
    }
}
