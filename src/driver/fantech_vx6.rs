//! Fantech Phantom II VX6 driver ("Instant" chip, USB `30fa:1040`).
//!
//! Protocol reverse-engineered from the vendor's `Gaming Mouse 3.0.exe` (HidD_SetFeature /
//! HidD_GetFeature call sites) and confirmed on real hardware (read-back, round-trip writes).
//! The full write-up lives in `docs/FANTECH_VX6_PROTOCOL.md`.
//!
//! * Transport: HID **Feature report ID 7**, 8 bytes (`[07, opcode, d2..d7]`) on USB interface 1
//!   (the `hidraw` node whose descriptor has Usage Page `0xFF01`).
//! * Opcode `0x18` is a byte-addressed window into the mouse's onboard flash:
//!   * read  : `[18, 05, i, addr_lo, addr_hi, 00, n-1]` then `GetFeature` -> `byte[1] = mem[addr+i]`
//!   * write : `[18, 03, i, addr_lo, addr_hi, byte, n-1]` for each byte, then commit
//!     `[18, 09, 00, addr_lo, addr_hi, 00, n-1]`, then end `[18, 00, 00, addr_lo, addr_hi, 00, 00]`
//!
//! There is no separate "save" command: a committed write *is* the persistence step.

use crate::driver::{
    ButtonAction, DetectedMouse, DeviceInfo, DriverCaps, GuardAction, LightingEffect,
    MouseButtonCode, MouseDriver, NativeLedState, NativeLighting, OnboardProfileConfig,
};
use crate::error::{MouseError, Result};
use hidapi::{HidApi, HidDevice};
use std::time::Duration;

pub const FANTECH_VID: u16 = 0x30FA;
pub const PID_PHANTOM_II_VX6: u16 = 0x1040;
const REPORT_ID: u8 = 7;
const REPORT_LEN: usize = 8;
/// Pause after every feature-report write (see `Vx6Driver::cmd`).
const CMD_SETTLE: Duration = Duration::from_millis(4);

// ---- memory map (profile area, offsets verified by read-back) -------------------------------
const ADDR_DPI_COLORS: u16 = 0x20;
/// Bytes of the profile area handled by this driver (`0x00..0x40`).
pub const MEM_LEN: usize = 0x40;

/// Mouse is a USB 1.1 low-speed device; sensor DPI per step comes from the vendor UI slider
/// (`0..7200` over 24 codes). Derived, not measured with a physical ruler test.
pub const DPI_PER_CODE: u16 = 300;
pub const DPI_CODE_MAX: u8 = 24;
/// Code `0x0b` is skipped in the vendor's DPI table.
const DPI_CODE_RESERVED: u8 = 11;
pub const STAGE_COUNT: usize = 6;

/// Hardware button function codes (primary slot table at `0x08`).
const FN_LEFT: u8 = 0x21;
const FN_RIGHT: u8 = 0x22;
const FN_MIDDLE: u8 = 0x23;
const FN_BACK: u8 = 0x24;
const FN_FORWARD: u8 = 0x25;

/// Types `0..=11` store their low 3 bits in byte `0x1C` and bit 3 in bit 7 of this byte.
const ADDR_LED_TYPE_HI: usize = 0x33;
/// Vendor type "Mute" (`UniqueName_LED` entry 14): the app writes `speed = 7`, `ext = 0` into
/// `0x1C` (its normal speed slider is 0..=6), which switches the LEDs off.
pub const LED_TYPE_BUTTON_RESPONSE: u8 = 12;
pub const LED_TYPE_MUTE: u8 = 13;
pub const LED_SPEED_MUTE: u8 = 7;
/// Highest speed of a lighting effect (7 is reserved for "Mute").
pub const LED_SPEED_MAX: u8 = 6;
const LED_SPEED_DEFAULT: u8 = 3;

/// `(name, value)` for the vendor LED types, i.e. the `UniqueName_LED` list of
/// `Gaming Mouse 3.0.exe` (type = list position - 1). `off` is the vendor's "Mute".
pub const NATIVE_LED_MODES: &[(&str, u8)] = &[
    ("off", LED_TYPE_MUTE),
    ("dpi-breath", 0),
    ("cycle-breath", 1),
    ("steady", 2),
    ("flowing-water", 3),
    ("single-water", 4),
    ("comet", 5),
    ("neon", 6),
    ("ambilight", 7),
    ("flicker", 8),
    ("star-trek", 9),
    ("water", 10),
    ("enraptured", 11),
    ("button-response", LED_TYPE_BUTTON_RESPONSE),
];

pub const CAPS: DriverCaps = DriverCaps {
    three_zone: false,
    free_rgb_color: false,
    rgb_preview: false,
    idle_rgb: false,
    g_shift: false,
    dpi_shift: false,
    dpi_stage_count: STAGE_COUNT,
    dpi_step: DPI_PER_CODE,
    button_count: 5,
    plain_buttons_only: true,
    native_led_modes: NATIVE_LED_MODES,
    native_speed_max: LED_SPEED_MAX,
    native_brightness_max: 7,
    battery: false,
    onboard_profiles: false,
};

/// Snap a DPI value to the nearest one the sensor table can express (300 DPI steps, no 3300).
pub fn snap_dpi(dpi: u16) -> u16 {
    let clamped = dpi.clamp(DPI_PER_CODE, u16::from(DPI_CODE_MAX) * DPI_PER_CODE);
    dpi_to_code(clamped).ok().and_then(code_to_dpi).unwrap_or(clamped)
}

pub fn detect(api: &HidApi) -> Vec<DetectedMouse> {
    let mut results = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dev in api.device_list() {
        if dev.vendor_id() != FANTECH_VID || dev.product_id() != PID_PHANTOM_II_VX6 {
            continue;
        }
        // Feature report 7 lives on interface 1; interface 0 is the plain boot-mouse.
        if dev.interface_number() != 1 {
            continue;
        }
        let path = dev.path().to_string_lossy().into_owned();
        if !seen.insert(path.clone()) {
            continue;
        }
        results.push(DetectedMouse {
            driver_name: "fantech-vx6",
            model_hint: "Fantech Phantom II VX6",
            vendor_id: dev.vendor_id(),
            product_id: dev.product_id(),
            usage_page: dev.usage_page(),
            interface_number: dev.interface_number(),
            path,
            product_string: dev
                .product_string()
                .unwrap_or("Fantech Phantom II VX6")
                .to_string(),
        });
    }
    results
}

pub fn try_open(
    api: &HidApi,
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    hold_hw_lock: bool,
) -> Result<Option<Vx6Driver>> {
    if filter_vid.is_some_and(|v| v != FANTECH_VID) || filter_pid.is_some_and(|p| p != PID_PHANTOM_II_VX6)
    {
        return Ok(None);
    }
    let mut failure = None;
    for dev in api.device_list() {
        if dev.vendor_id() != FANTECH_VID
            || dev.product_id() != PID_PHANTOM_II_VX6
            || dev.interface_number() != 1
        {
            continue;
        }
        let hw_lock = if hold_hw_lock {
            crate::hwlock::acquire(Duration::from_secs(5))
        } else {
            None
        };
        let hid = match dev.open_device(api) {
            Ok(hid) => hid,
            Err(source) => {
                let path = dev.path().to_string_lossy();
                let error =
                    crate::driver::open_error(FANTECH_VID, PID_PHANTOM_II_VX6, &path, source);
                crate::driver::keep_failure(&mut failure, error);
                continue;
            }
        };
        return Ok(Some(Vx6Driver {
            hid,
            path: dev.path().to_string_lossy().into_owned(),
            product: dev
                .product_string()
                .unwrap_or("Fantech Phantom II VX6")
                .to_string(),
            serial: dev.serial_number().map(str::to_string),
            backed_up: false,
            _hw_lock: hw_lock,
        }));
    }
    failure.map_or(Ok(None), Err)
}

// ============================================================================================
// Pure encode / decode helpers (unit-tested without hardware)
// ============================================================================================

/// Decoded view of the `0x00..0x40` profile area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vx6Memory {
    pub raw: [u8; MEM_LEN],
}

pub fn code_to_dpi(code: u8) -> Option<u16> {
    if code == 0 || code > DPI_CODE_MAX || code == DPI_CODE_RESERVED {
        None
    } else {
        Some(u16::from(code) * DPI_PER_CODE)
    }
}

/// Nearest supported sensor code for a requested DPI.
pub fn dpi_to_code(dpi: u16) -> Result<u8> {
    let min = DPI_PER_CODE;
    let max = u16::from(DPI_CODE_MAX) * DPI_PER_CODE;
    if !(min..=max).contains(&dpi) {
        return Err(MouseError::InvalidArgument(format!(
            "VX6 DPI must be between {min} and {max} (got {dpi})"
        )));
    }
    let mut code = ((u32::from(dpi) + u32::from(DPI_PER_CODE) / 2) / u32::from(DPI_PER_CODE)) as u8;
    if code == DPI_CODE_RESERVED {
        code = DPI_CODE_RESERVED + 1;
    }
    Ok(code)
}

pub fn polling_code_to_hz(code: u8) -> Option<u16> {
    match code {
        0 => Some(125),
        1 => Some(250),
        3 => Some(500),
        7 => Some(1000),
        _ => None,
    }
}

pub fn hz_to_polling_code(hz: u16) -> Result<u8> {
    match hz {
        125 => Ok(0),
        250 => Ok(1),
        500 => Ok(3),
        1000 => Ok(7),
        _ => Err(MouseError::InvalidArgument(format!(
            "VX6 polling rate must be 125, 250, 500 or 1000 Hz (got {hz})"
        ))),
    }
}

pub fn button_fn_to_action(code: u8) -> ButtonAction {
    match code {
        FN_LEFT => ButtonAction::MouseButton(MouseButtonCode::Left),
        FN_RIGHT => ButtonAction::MouseButton(MouseButtonCode::Right),
        FN_MIDDLE => ButtonAction::MouseButton(MouseButtonCode::Middle),
        FN_BACK => ButtonAction::MouseButton(MouseButtonCode::Back),
        FN_FORWARD => ButtonAction::MouseButton(MouseButtonCode::Forward),
        0x00 => ButtonAction::Disabled,
        other => ButtonAction::Raw([other, 0, 0, 0]),
    }
}

pub fn action_to_button_fn(action: &ButtonAction) -> Result<u8> {
    match action {
        ButtonAction::MouseButton(MouseButtonCode::Left) => Ok(FN_LEFT),
        ButtonAction::MouseButton(MouseButtonCode::Right) => Ok(FN_RIGHT),
        ButtonAction::MouseButton(MouseButtonCode::Middle) => Ok(FN_MIDDLE),
        ButtonAction::MouseButton(MouseButtonCode::Back) => Ok(FN_BACK),
        ButtonAction::MouseButton(MouseButtonCode::Forward) => Ok(FN_FORWARD),
        ButtonAction::Disabled => Ok(0x00),
        ButtonAction::Raw(b) => Ok(b[0]),
        other => Err(MouseError::InvalidArgument(format!(
            "VX6 driver cannot store '{}' yet (only plain mouse buttons / disabled / raw function codes)",
            other.summary()
        ))),
    }
}

pub fn led_mode_from_name(name: &str) -> Result<u8> {
    let n = name.trim().to_ascii_lowercase();
    let n = match n.as_str() {
        "mute" | "none" | "disabled" => "off".to_string(),
        "constantly" | "constant" | "static" => "steady".to_string(),
        _ => n,
    };
    if let Ok(v) = n.parse::<u8>() {
        if NATIVE_LED_MODES.iter().any(|(_, m)| *m == v) {
            return Ok(v);
        }
    }
    NATIVE_LED_MODES
        .iter()
        .find(|(k, _)| *k == n)
        .map(|(_, v)| *v)
        .ok_or_else(|| {
            let names: Vec<&str> = NATIVE_LED_MODES.iter().map(|(k, _)| *k).collect();
            MouseError::InvalidArgument(format!(
                "unknown VX6 LED mode '{name}' (valid: {})",
                names.join(", ")
            ))
        })
}

pub fn led_mode_name(mode: u8) -> String {
    NATIVE_LED_MODES
        .iter()
        .find(|(_, v)| *v == mode)
        .map(|(k, _)| (*k).to_string())
        .unwrap_or_else(|| format!("unknown({mode})"))
}

impl Vx6Memory {
    pub fn from_slice(b: &[u8]) -> Result<Self> {
        if b.len() < MEM_LEN {
            return Err(MouseError::Protocol(format!(
                "VX6 memory dump too short ({} bytes)",
                b.len()
            )));
        }
        let mut raw = [0u8; MEM_LEN];
        raw.copy_from_slice(&b[..MEM_LEN]);
        Ok(Self { raw })
    }

    /// `5A xx A5 <pid lo hi> <vid lo hi>` header written by the vendor software / factory.
    pub fn header_valid(&self) -> bool {
        self.raw[0] == 0x5A
            && self.raw[2] == 0xA5
            && u16::from_le_bytes([self.raw[3], self.raw[4]]) == PID_PHANTOM_II_VX6
            && u16::from_le_bytes([self.raw[5], self.raw[6]]) == FANTECH_VID
    }

    pub fn profile_index(&self) -> u8 {
        (self.raw[1] >> 5) & 3
    }

    /// Nine function slots: bytes `0x08..0x10` plus `0x10`.
    pub fn button_slots(&self) -> [u8; 9] {
        let mut s = [0u8; 9];
        s[..8].copy_from_slice(&self.raw[0x08..0x10]);
        s[8] = self.raw[0x10];
        s
    }

    pub fn dpi_codes(&self) -> [u8; STAGE_COUNT] {
        let hi = self.raw[0x13];
        let n = [
            self.raw[0x15] >> 4,
            self.raw[0x15] & 0x0F,
            self.raw[0x16] >> 4,
            self.raw[0x16] & 0x0F,
            self.raw[0x17] >> 4,
            self.raw[0x17] & 0x0F,
        ];
        std::array::from_fn(|i| n[i] | (((hi >> i) & 1) << 4))
    }

    pub fn set_dpi_codes(&mut self, codes: [u8; STAGE_COUNT]) {
        let mut hi = self.raw[0x13] & !0x3F;
        for (i, c) in codes.iter().enumerate() {
            hi |= ((c >> 4) & 1) << i;
        }
        self.raw[0x13] = hi;
        self.raw[0x15] = ((codes[0] & 0x0F) << 4) | (codes[1] & 0x0F);
        self.raw[0x16] = ((codes[2] & 0x0F) << 4) | (codes[3] & 0x0F);
        self.raw[0x17] = ((codes[4] & 0x0F) << 4) | (codes[5] & 0x0F);
    }

    pub fn stage_enable_mask(&self) -> u8 {
        self.raw[0x19] & 0x3F
    }

    pub fn set_stage_enable_mask(&mut self, mask: u8) {
        self.raw[0x19] = (self.raw[0x19] & !0x3F) | (mask & 0x3F);
    }

    pub fn current_stage(&self) -> u8 {
        self.raw[0x18] & 7
    }

    pub fn set_current_stage(&mut self, idx: u8) {
        self.raw[0x18] = 0x18 | (idx & 7);
    }

    /// Rapid-fire ("Fire" key) interval in ms (stored in units of 8 ms).
    pub fn fire_interval_ms(&self) -> u16 {
        u16::from_le_bytes([self.raw[0x1A], self.raw[0x1B]]) * 8
    }

    pub fn polling_code(&self) -> u8 {
        self.raw[0x1E]
    }

    pub fn set_polling_code(&mut self, code: u8) {
        self.raw[0x1E] = code;
    }

    /// `(mode_bits, ext_bit, speed)` from byte `0x1C` (`1 mmm e sss`).
    pub fn led_fields(&self) -> (u8, u8, u8) {
        let b = self.raw[0x1C];
        ((b >> 4) & 7, (b >> 3) & 1, b & 7)
    }

    /// Vendor LED type: `12` button response (`mmm=1, e=1`), `13` mute / off (`e=0, sss=7`),
    /// otherwise `0..=11` = `mmm` plus bit 3 stored at `0x33` bit 7.
    pub fn led_type(&self) -> u8 {
        let (m, e, s) = self.led_fields();
        if e == 1 && m == 1 {
            LED_TYPE_BUTTON_RESPONSE
        } else if e == 0 && s == LED_SPEED_MUTE {
            LED_TYPE_MUTE
        } else {
            m | ((self.raw[ADDR_LED_TYPE_HI] >> 7) << 3)
        }
    }

    #[allow(dead_code)]
    pub fn led_is_off(&self) -> bool {
        self.led_type() == LED_TYPE_MUTE
    }

    /// Store a vendor LED type + speed exactly like the vendor app's profile writer. Mute keeps
    /// the stored effect bits (so leaving it restores the previous effect) and forces `sss = 7`.
    pub fn set_led_type_and_speed(&mut self, led_type: u8, speed: u8) {
        let (cur_mode, _, _) = self.led_fields();
        let (mode_bits, ext, speed) = match led_type {
            LED_TYPE_BUTTON_RESPONSE => (1, 1, speed.min(LED_SPEED_MAX)),
            LED_TYPE_MUTE => (cur_mode, 0, LED_SPEED_MUTE),
            t => {
                self.raw[ADDR_LED_TYPE_HI] =
                    (self.raw[ADDR_LED_TYPE_HI] & 0x7F) | (((t >> 3) & 1) << 7);
                (t & 7, 0, speed.min(LED_SPEED_MAX))
            }
        };
        if led_type == LED_TYPE_BUTTON_RESPONSE {
            self.raw[ADDR_LED_TYPE_HI] &= 0x7F;
        }
        self.raw[0x1C] = 0x80 | (mode_bits << 4) | (ext << 3) | (speed & 7);
    }

    /// Effect speed as shown to the user (`0..=6`); Mute's reserved `7` reads as the default.
    pub fn led_speed(&self) -> u8 {
        let s = self.raw[0x1C] & 7;
        if s > LED_SPEED_MAX { LED_SPEED_DEFAULT } else { s }
    }

    /// 7-colour cycle enable mask (bits 0..=6) and the "user colour" flag (bit 7) at `0x1D`.
    pub fn led_color_mask(&self) -> u8 {
        self.raw[0x1D] & 0x7F
    }

    /// Raw 3-bit brightness field (`0x3F` high nibble). The vendor UI draws `(7 - raw) / 7`,
    /// so `raw == 0` is the brightest setting and `raw == 7` the dimmest.
    pub fn brightness_raw(&self) -> u8 {
        (self.raw[0x3F] >> 4) & 7
    }

    pub fn set_brightness_raw(&mut self, raw: u8) {
        self.raw[0x3F] = (self.raw[0x3F] & 0x8F) | ((raw & 7) << 4);
    }

    /// User-facing brightness `0..=7` (7 = brightest).
    pub fn brightness_level(&self) -> u8 {
        7 - self.brightness_raw()
    }

    /// DPI indicator colours (4-bit R,G,B per stage), low nibbles at `0x20..0x32`.
    pub fn dpi_stage_colors(&self) -> [[u8; 3]; STAGE_COUNT] {
        let mut nib = [0u8; 18];
        for (i, n) in nib.iter_mut().enumerate() {
            *n = self.raw[ADDR_DPI_COLORS as usize + i] & 0x0F;
        }
        std::array::from_fn(|s| [nib[s * 3], nib[s * 3 + 1], nib[s * 3 + 2]])
    }

    /// Bytes `0x38..0x40` of the LED extension chunk, used to build the live `0x13` packet.
    fn live_led_packet(&self) -> [u8; 6] {
        [
            0x80 | self.led_color_mask(),
            self.raw[0x1C],
            self.raw[0x3A],
            self.brightness_raw(),
            (self.raw[ADDR_LED_TYPE_HI] & 0x80) | (self.raw[0x1B] & 3),
            self.raw[0x1A],
        ]
    }
}

// ============================================================================================
// Driver
// ============================================================================================

pub struct Vx6Driver {
    hid: HidDevice,
    path: String,
    product: String,
    serial: Option<String>,
    backed_up: bool,
    _hw_lock: Option<crate::hwlock::HwLock>,
}

impl Vx6Driver {
    fn cmd(&self, op: u8, data: [u8; 6]) -> Result<()> {
        let mut buf = [0u8; REPORT_LEN];
        buf[0] = REPORT_ID;
        buf[1] = op;
        buf[2..].copy_from_slice(&data);
        self.hid.send_feature_report(&buf)?;
        // The MCU needs a few ms to process each report before `GetFeature` returns the answer to
        // *this* command (the vendor app sleeps 2-4 ms). Without it replies lag by one command.
        std::thread::sleep(CMD_SETTLE);
        Ok(())
    }

    fn get(&self) -> Result<[u8; REPORT_LEN]> {
        let mut buf = [0u8; REPORT_LEN];
        buf[0] = REPORT_ID;
        let n = self.hid.get_feature_report(&mut buf)?;
        if n < 2 {
            return Err(MouseError::Protocol(format!(
                "short feature report from VX6 ({n} bytes)"
            )));
        }
        Ok(buf)
    }

    /// Read `n` (1..=8) bytes at `addr`.
    fn mem_read(&self, addr: u16, n: usize) -> Result<Vec<u8>> {
        let (lo, hi) = (addr as u8, (addr >> 8) as u8);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            self.cmd(0x18, [0x05, i as u8, lo, hi, 0, (n - 1) as u8])?;
            out.push(self.get()?[1]);
        }
        self.cmd(0x18, [0, 0, lo, hi, 0, 0])?;
        Ok(out)
    }

    fn read_memory_once(&self) -> Result<Vx6Memory> {
        let mut all = Vec::with_capacity(MEM_LEN);
        for a in (0..MEM_LEN).step_by(8) {
            all.extend(self.mem_read(a as u16, 8)?);
        }
        Vx6Memory::from_slice(&all)
    }

    /// Two consecutive identical dumps are required, so a lagging/garbled reply can never be
    /// mistaken for the real configuration (and later written back).
    fn read_memory(&self) -> Result<Vx6Memory> {
        let mut prev = self.read_memory_once()?;
        for _ in 0..3 {
            let next = self.read_memory_once()?;
            if next == prev {
                return Ok(next);
            }
            prev = next;
        }
        Err(MouseError::Protocol(
            "VX6 memory reads are unstable (two consecutive dumps differ); refusing to continue".into(),
        ))
    }

    /// Write up to 8 bytes at `addr` using the vendor stage/commit/end sequence.
    fn mem_write(&self, addr: u16, data: &[u8]) -> Result<()> {
        assert!(!data.is_empty() && data.len() <= 8);
        let (lo, hi) = (addr as u8, (addr >> 8) as u8);
        let n1 = (data.len() - 1) as u8;
        for (i, b) in data.iter().enumerate() {
            self.cmd(0x18, [0x03, i as u8, lo, hi, *b, n1])?;
        }
        std::thread::sleep(Duration::from_millis(4));
        self.cmd(0x18, [0x09, 0, lo, hi, 0, n1])?;
        std::thread::sleep(Duration::from_millis(2));
        self.cmd(0x18, [0, 0, lo, hi, 0, 0])?;
        Ok(())
    }

    /// Back up the profile area once per session before the first write
    /// (`~/.config/mousectl/vx6-backup-last.bin`; the first ever dump is kept as `-initial`).
    fn backup_before_write(&mut self, current: &Vx6Memory) {
        if self.backed_up {
            return;
        }
        self.backed_up = true;
        let dir = crate::profiles::default_config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let initial = dir.join("vx6-backup-initial.bin");
        if !initial.exists() {
            let _ = std::fs::write(&initial, current.raw);
        }
        let _ = std::fs::write(dir.join("vx6-backup-last.bin"), current.raw);
    }

    /// Write every 8-byte chunk of `new` that differs from `old`, then verify by read-back.
    fn commit_changes(&mut self, old: &Vx6Memory, new: &Vx6Memory) -> Result<()> {
        if old == new {
            return Ok(());
        }
        self.backup_before_write(old);
        for chunk in (0..MEM_LEN).step_by(8) {
            if old.raw[chunk..chunk + 8] != new.raw[chunk..chunk + 8] {
                self.mem_write(chunk as u16, &new.raw[chunk..chunk + 8])?;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
        let check = self.read_memory()?;
        if check != *new {
            // Roll back the chunks we touched so a bad write never leaves a half-written config.
            for chunk in (0..MEM_LEN).step_by(8) {
                if check.raw[chunk..chunk + 8] != old.raw[chunk..chunk + 8] {
                    let _ = self.mem_write(chunk as u16, &old.raw[chunk..chunk + 8]);
                }
            }
            return Err(MouseError::Protocol(
                "VX6 read-back mismatch after write; previous configuration restored".into(),
            ));
        }
        Ok(())
    }

    /// Best-effort push of the LED state to the MCU's live registers (opcode `0x13`, same payload
    /// the vendor app sends on connect). Flash is the source of truth.
    fn push_live_led(&self, mem: &Vx6Memory) {
        let _ = self.cmd(0x13, mem.live_led_packet());
    }

    fn apply_led(&mut self, f: impl FnOnce(&mut Vx6Memory)) -> Result<()> {
        let old = self.read_memory()?;
        let mut new = old.clone();
        f(&mut new);
        self.commit_changes(&old, &new)?;
        self.push_live_led(&new);
        Ok(())
    }
}

/// `(initial, last)` backup files written before the first / every session's first write.
pub fn backup_paths() -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let dir = crate::profiles::default_config_dir();
    Some((dir.join("vx6-backup-initial.bin"), dir.join("vx6-backup-last.bin")))
}

/// Check that `data` really is a VX6 profile-area dump (at least `MEM_LEN` bytes, valid
/// `5A xx A5 <pid> <vid>` header). Longer files (older backups) are accepted; extra bytes are ignored.
pub fn validate_dump(data: &[u8]) -> Result<Vx6Memory> {
    let mem = Vx6Memory::from_slice(data)?;
    if !mem.header_valid() {
        return Err(MouseError::InvalidArgument(
            "not a Fantech VX6 memory dump (header 5A/A5 + 30FA:1040 not found)".into(),
        ));
    }
    Ok(mem)
}

impl MouseDriver for Vx6Driver {
    fn driver_name(&self) -> &'static str {
        "fantech-vx6"
    }

    fn capabilities(&self) -> DriverCaps {
        CAPS
    }

    fn info(&mut self) -> Result<DeviceInfo> {
        let mem = self.read_memory()?;
        let codes = mem.dpi_codes();
        let mask = mem.stage_enable_mask();
        let mut stages = Vec::new();
        let mut stage_idx_of = Vec::new();
        for (i, c) in codes.iter().enumerate() {
            if mask & (1 << i) != 0 {
                if let Some(d) = code_to_dpi(*c) {
                    stages.push(d);
                    stage_idx_of.push(i as u8);
                }
            }
        }
        let cur = mem.current_stage();
        let active_pos = stage_idx_of.iter().position(|&i| i == cur).map(|p| p as u8);
        let current_dpi = codes.get(cur as usize).and_then(|c| code_to_dpi(*c));

        let slots = mem.button_slots();
        let buttons: Vec<ButtonAction> = slots[..5].iter().map(|c| button_fn_to_action(*c)).collect();

        let (mode_bits, ext, speed) = mem.led_fields();
        let led_type = mem.led_type();
        let speed = if led_type == LED_TYPE_MUTE { LED_SPEED_MUTE } else { speed };
        let colors = mem.dpi_stage_colors();
        let mut extra = vec![
            (
                "Header".to_string(),
                format!(
                    "{} (profile {} of 4)",
                    if mem.header_valid() { "valid 5A/A5 + VID:PID" } else { "NOT recognised" },
                    mem.profile_index() + 1
                ),
            ),
            (
                "DPI codes (6 stages)".into(),
                format!(
                    "{:?} -> {:?} DPI (scale {} DPI/code, enable mask {:#08b}, active stage #{})",
                    codes,
                    codes.iter().map(|c| code_to_dpi(*c)).collect::<Vec<_>>(),
                    DPI_PER_CODE,
                    mask,
                    cur + 1
                ),
            ),
            (
                "Button slots (raw fn codes)".into(),
                slots.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "),
            ),
            (
                "LED".into(),
                format!(
                    "mode={} (bits {mode_bits}, ext {ext}), speed={speed}, brightness={}/7, colour mask={:#09b}",
                    led_mode_name(led_type),
                    mem.brightness_level(),
                    mem.led_color_mask()
                ),
            ),
            ("Rapid-fire interval".into(), format!("{} ms", mem.fire_interval_ms())),
            (
                "DPI indicator colours (RGB 0-15)".into(),
                colors.iter().map(|c| format!("{},{},{}", c[0], c[1], c[2])).collect::<Vec<_>>().join(" | "),
            ),
            (
                "Polling code".into(),
                format!(
                    "{:#04x} ({} Hz requested; USB 1.1 low-speed endpoint interval is 10 ms)",
                    mem.polling_code(),
                    polling_code_to_hz(mem.polling_code()).map_or("?".into(), |h| h.to_string())
                ),
            ),
        ];
        extra.push((
            "Backups".into(),
            "~/.config/mousectl/vx6-backup-{initial,last}.bin".into(),
        ));

        Ok(DeviceInfo {
            driver: self.driver_name().to_string(),
            product_name: self.product.clone(),
            vendor_id: FANTECH_VID,
            product_id: PID_PHANTOM_II_VX6,
            serial: self.serial.clone().filter(|s| !s.is_empty()),
            hid_path: self.path.clone(),
            onboard_mode: None,
            active_profile_sector: None,
            onboard_slots: Vec::new(),
            profile_format: None,
            polling_rate_hz: polling_code_to_hz(mem.polling_code()),
            supported_polling_rates: vec![125, 250, 500, 1000],
            current_dpi,
            dpi_range: (DPI_PER_CODE, u16::from(DPI_CODE_MAX) * DPI_PER_CODE),
            dpi_stages: stages,
            default_dpi_index: active_pos,
            dpi_shift_index: None,
            active_dpi_index: active_pos,
            button_count: 5,
            buttons,
            g_shift_buttons: Vec::new(),
            lighting_effect: None,
            idle_lighting: Default::default(),
            lighting_summary: Some(format!(
                "{} / speed {speed} / brightness {}/7",
                led_mode_name(led_type),
                mem.brightness_level()
            )),
            extra_details: extra,
            caps: CAPS,
            native_led: Some(NativeLedState {
                mode: led_type,
                speed: mem.led_speed(),
                brightness: mem.brightness_level(),
                color_mask: mem.led_color_mask(),
            }),
            power: None,
            battery: None,
        })
    }

    fn set_dpi(&mut self, dpi: u16, slot: Option<u8>, _persist: bool) -> Result<()> {
        let code = dpi_to_code(dpi)?;
        let old = self.read_memory()?;
        let mut new = old.clone();
        let idx = slot.unwrap_or_else(|| old.current_stage());
        if usize::from(idx) >= STAGE_COUNT {
            return Err(MouseError::InvalidArgument(format!(
                "VX6 has {STAGE_COUNT} DPI stages (slot 0..={})",
                STAGE_COUNT - 1
            )));
        }
        let mut codes = old.dpi_codes();
        codes[usize::from(idx)] = code;
        new.set_dpi_codes(codes);
        new.set_stage_enable_mask(old.stage_enable_mask() | (1 << idx));
        new.set_current_stage(idx);
        self.commit_changes(&old, &new)
    }

    fn set_dpi_stages(&mut self, stages: &[u16], default_index: u8) -> Result<()> {
        if stages.is_empty() || stages.len() > STAGE_COUNT {
            return Err(MouseError::InvalidArgument(format!(
                "VX6 supports 1..={STAGE_COUNT} DPI stages"
            )));
        }
        if usize::from(default_index) >= stages.len() {
            return Err(MouseError::InvalidArgument(
                "default DPI stage index is out of range".into(),
            ));
        }
        let old = self.read_memory()?;
        let mut new = old.clone();
        let mut codes = old.dpi_codes();
        let mut mask = 0u8;
        for (i, d) in stages.iter().enumerate() {
            codes[i] = dpi_to_code(*d)?;
            mask |= 1 << i;
        }
        new.set_dpi_codes(codes);
        new.set_stage_enable_mask(mask);
        new.set_current_stage(default_index);
        self.commit_changes(&old, &new)
    }

    fn set_polling_rate(&mut self, hz: u16) -> Result<()> {
        let code = hz_to_polling_code(hz)?;
        let old = self.read_memory()?;
        let mut new = old.clone();
        new.set_polling_code(code);
        self.commit_changes(&old, &new)
    }

    fn set_lighting(&mut self, effect: LightingEffect, _persist: bool) -> Result<()> {
        match effect {
            LightingEffect::Off => self.apply_led(|m| m.set_led_type_and_speed(LED_TYPE_MUTE, 0)),
            other => Err(MouseError::InvalidArgument(format!(
                "VX6 LEDs are mode-based (no free RGB colour was found in its protocol); \
                 {other:?} is not expressible. Use `mousectl --device vx6 rgb native --mode <mode>`"
            ))),
        }
    }

    fn set_native_lighting(&mut self, req: &NativeLighting) -> Result<()> {
        let mode = req.mode.as_deref().map(led_mode_from_name).transpose()?;
        if req.speed.is_some_and(|s| s > LED_SPEED_MAX) {
            return Err(MouseError::InvalidArgument(format!(
                "VX6 LED speed must be 0..={LED_SPEED_MAX} (7 is the reserved \"off\" value)"
            )));
        }
        if req.brightness.is_some_and(|b| b > 7) {
            return Err(MouseError::InvalidArgument(
                "VX6 LED brightness must be 0..=7 (7 = brightest)".into(),
            ));
        }
        if req.color_mask.is_some_and(|m| m == 0 || m > 0x7F) {
            return Err(MouseError::InvalidArgument(
                "VX6 colour mask must be 1..=127 (bit i = palette colour i)".into(),
            ));
        }
        self.apply_led(|m| {
            let t = mode.unwrap_or_else(|| m.led_type());
            m.set_led_type_and_speed(t, req.speed.unwrap_or_else(|| m.led_speed()));
            if let Some(b) = req.brightness {
                m.set_brightness_raw(7 - b);
            }
            if let Some(mask) = req.color_mask {
                m.raw[0x1D] = (m.raw[0x1D] & 0x80) | mask;
            }
        })
    }

    fn dump_memory(&mut self) -> Result<Vec<u8>> {
        Ok(self.read_memory()?.raw.to_vec())
    }

    fn restore_memory(&mut self, data: &[u8]) -> Result<()> {
        let new = validate_dump(data)?;
        let old = self.read_memory()?;
        // `commit_changes` backs up the current state first (-> vx6-backup-last.bin), writes only
        // the differing chunks and rolls back on a read-back mismatch.
        self.commit_changes(&old, &new)?;
        self.push_live_led(&new);
        Ok(())
    }

    fn set_onboard_mode(&mut self, _onboard: bool) -> Result<()> {
        // The VX6 has no Host/Onboard split: its flash is always the live configuration.
        Ok(())
    }

    fn apply_onboard_profile(&mut self, config: &OnboardProfileConfig) -> Result<()> {
        // One atomic read-modify-write of all fields so a failure rolls everything back.
        let stage_codes: Result<Vec<u8>> = config.dpi_stages.iter().map(|d| dpi_to_code(*d)).collect();
        let stage_codes = stage_codes?;
        if stage_codes.is_empty() || stage_codes.len() > STAGE_COUNT {
            return Err(MouseError::InvalidArgument(format!(
                "VX6 supports 1..={STAGE_COUNT} DPI stages"
            )));
        }
        let poll = hz_to_polling_code(config.polling_rate_hz)?;
        let old = self.read_memory()?;
        let mut new = old.clone();
        let mut codes = old.dpi_codes();
        let mut mask = 0u8;
        for (i, c) in stage_codes.iter().enumerate() {
            codes[i] = *c;
            mask |= 1 << i;
        }
        new.set_dpi_codes(codes);
        new.set_stage_enable_mask(mask);
        new.set_current_stage(config.default_dpi_index.min((stage_codes.len() - 1) as u8));
        new.set_polling_code(poll);
        if let Some(buttons) = &config.buttons {
            let mut slots = old.button_slots();
            for (i, b) in buttons.iter().take(5).enumerate() {
                slots[i] = action_to_button_fn(b)?;
            }
            if !slots[..5].contains(&FN_LEFT) {
                return Err(MouseError::InvalidArgument(
                    "at least one VX6 button must remain Left Click".into(),
                ));
            }
            new.raw[0x08..0x10].copy_from_slice(&slots[..8]);
            new.raw[0x10] = slots[8];
        }
        if matches!(config.lighting, LightingEffect::Off) {
            new.set_led_type_and_speed(LED_TYPE_MUTE, 0);
        }
        self.commit_changes(&old, &new)?;
        self.push_live_led(&new);
        Ok(())
    }

    fn guard_tick(&mut self, _zones: [crate::driver::RgbColor; 3], _force: bool) -> Result<GuardAction> {
        Ok(GuardAction::Idle)
    }
}

// ============================================================================================
#[cfg(test)]
mod tests {
    use super::*;

    /// Factory-state dump read from a real VX6 (`0x00..0x40`).
    const DUMP: [u8; MEM_LEN] = [
        0x5a, 0x03, 0xa5, 0x40, 0x10, 0xfa, 0x30, 0x10, 0x21, 0x22, 0x23, 0x24, 0x25, 0x2c, 0x00,
        0x2b, 0x00, 0x00, 0x00, 0x10, 0x08, 0x24, 0x8c, 0x01, 0x1c, 0x10, 0x11, 0x00, 0xe3, 0xff,
        0x07, 0x00, 0x00, 0x1f, 0xff, 0xff, 0x8f, 0x00, 0x0f, 0xf0, 0x8f, 0xf0, 0x0f, 0xb0, 0x0f,
        0xf0, 0xf0, 0xf7, 0x0f, 0x0f, 0xff, 0x1f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00,
        0x00, 0x00, 0x8f, 0x00,
    ];

    #[test]
    fn decodes_real_dump() {
        let m = Vx6Memory::from_slice(&DUMP).unwrap();
        assert!(m.header_valid());
        assert_eq!(m.profile_index(), 0);
        assert_eq!(m.dpi_codes(), [2, 4, 8, 12, 16, 1]);
        assert_eq!(m.stage_enable_mask(), 0b010000);
        assert_eq!(m.current_stage(), 4);
        assert_eq!(m.polling_code(), 7);
        assert_eq!(m.fire_interval_ms(), 17 * 8);
        assert_eq!(m.led_fields(), (6, 0, 3));
        assert_eq!(m.led_type(), 6);
        assert_eq!(m.brightness_raw(), 0);
        assert_eq!(m.brightness_level(), 7);
        assert_eq!(m.button_slots(), [0x21, 0x22, 0x23, 0x24, 0x25, 0x2c, 0x00, 0x2b, 0x00]);
        assert_eq!(m.dpi_stage_colors()[0], [0, 15, 15]);
        assert_eq!(m.dpi_stage_colors()[3], [0, 15, 0]);
    }

    #[test]
    fn dpi_codes_round_trip_including_bit4() {
        let mut m = Vx6Memory::from_slice(&DUMP).unwrap();
        let codes = [1, 5, 10, 12, 18, 24];
        m.set_dpi_codes(codes);
        assert_eq!(m.dpi_codes(), codes);
        // untouched neighbours
        assert_eq!(m.raw[0x14], 0x08);
        assert_eq!(m.raw[0x10], 0x00);
    }

    #[test]
    fn dpi_conversion_skips_reserved_code_and_rejects_out_of_range() {
        assert_eq!(dpi_to_code(300).unwrap(), 1);
        assert_eq!(dpi_to_code(7200).unwrap(), 24);
        assert_eq!(dpi_to_code(3300).unwrap(), 12); // code 11 does not exist
        assert!(dpi_to_code(100).is_err());
        assert!(dpi_to_code(9000).is_err());
        assert_eq!(code_to_dpi(11), None);
        assert_eq!(code_to_dpi(16), Some(4800));
    }

    #[test]
    fn polling_codes() {
        for (hz, code) in [(125, 0), (250, 1), (500, 3), (1000, 7)] {
            assert_eq!(hz_to_polling_code(hz).unwrap(), code);
            assert_eq!(polling_code_to_hz(code), Some(hz));
        }
        assert!(hz_to_polling_code(333).is_err());
    }

    #[test]
    fn led_encoding_keeps_marker_bit_and_round_trips() {
        let mut m = Vx6Memory::from_slice(&DUMP).unwrap();
        m.set_led_type_and_speed(6, 3);
        assert_eq!(m.raw[0x1C], 0xE3); // identical to the factory byte
        m.set_led_type_and_speed(12, 5);
        assert_eq!(m.led_type(), 12);
        assert_eq!(m.led_fields().2, 5);
        m.set_brightness_raw(7 - 4);
        assert_eq!(m.brightness_level(), 4);
        assert_eq!(m.raw[0x3F] & 0x8F, DUMP[0x3F] & 0x8F);
    }

    #[test]
    fn extended_led_types_use_bit3_at_0x33() {
        let mut m = Vx6Memory::from_slice(&DUMP).unwrap();
        for (t, bits, hi) in [(8u8, 0u8, 1u8), (9, 1, 1), (10, 2, 1), (11, 3, 1), (7, 7, 0)] {
            m.set_led_type_and_speed(t, 4);
            assert_eq!(m.led_fields(), (bits, 0, 4), "type {t}");
            assert_eq!(m.raw[0x33] >> 7, hi, "type {t}");
            assert_eq!(m.led_type(), t);
        }
        // only bit 7 of 0x33 is touched
        assert_eq!(m.raw[0x33] & 0x7F, DUMP[0x33] & 0x7F);
        assert_eq!(led_mode_from_name("star-trek").unwrap(), 9);
    }

    #[test]
    fn mute_is_speed_7_without_ext_and_keeps_previous_effect() {
        let mut m = Vx6Memory::from_slice(&DUMP).unwrap();
        m.set_led_type_and_speed(LED_TYPE_MUTE, 0);
        assert_eq!(m.raw[0x1C], 0xE7); // neon bits kept, sss = 7
        assert!(m.led_is_off());
        assert_eq!(m.led_type(), LED_TYPE_MUTE);
        assert_eq!(led_mode_name(m.led_type()), "off");
        assert_eq!(led_mode_from_name("mute").unwrap(), LED_TYPE_MUTE);
        // leaving mute restores a normal effect with the user speed
        m.set_led_type_and_speed(6, m.led_speed());
        assert_eq!(m.raw[0x1C], 0xE3);
        assert!(!m.led_is_off());
        // no regular effect may ever collide with the reserved speed
        m.set_led_type_and_speed(6, 7);
        assert_eq!(m.led_fields().2, LED_SPEED_MAX);
    }

    #[test]
    fn live_packet_carries_type_bit3() {
        let mut m = Vx6Memory::from_slice(&DUMP).unwrap();
        m.set_led_type_and_speed(9, 2);
        let pkt = m.live_led_packet();
        assert_eq!(pkt[4] & 0x80, 0x80);
        assert_eq!(pkt[1], m.raw[0x1C]);
    }

    #[test]
    fn dump_validation_accepts_real_dumps_and_rejects_garbage() {
        assert!(validate_dump(&DUMP).is_ok());
        let mut longer = DUMP.to_vec();
        longer.extend_from_slice(&[0xEE; 40]); // old backups contain more than the profile area
        assert_eq!(validate_dump(&longer).unwrap().raw, DUMP);
        assert!(validate_dump(&DUMP[..20]).is_err());
        let mut bad = DUMP;
        bad[0] = 0;
        assert!(validate_dump(&bad).is_err());
        let mut other = DUMP;
        other[3] = 0x41; // other PID
        assert!(validate_dump(&other).is_err());
    }

    #[test]
    fn dpi_snap_matches_sensor_table() {
        assert_eq!(snap_dpi(3300), 3600);
        assert_eq!(snap_dpi(450), 600);
        assert_eq!(snap_dpi(50), 300);
        assert_eq!(snap_dpi(9000), 7200);
    }

    #[test]
    fn button_codes() {
        assert_eq!(
            action_to_button_fn(&ButtonAction::MouseButton(MouseButtonCode::Back)).unwrap(),
            0x24
        );
        assert_eq!(button_fn_to_action(0x21), ButtonAction::MouseButton(MouseButtonCode::Left));
        assert_eq!(button_fn_to_action(0x2c), ButtonAction::Raw([0x2c, 0, 0, 0]));
        assert!(action_to_button_fn(&ButtonAction::Macro(vec![])).is_err());
    }

    #[test]
    fn led_mode_names() {
        assert_eq!(led_mode_from_name("Neon").unwrap(), 6);
        assert_eq!(led_mode_from_name("12").unwrap(), 12);
        assert!(led_mode_from_name("rainbow").is_err());
    }
}
