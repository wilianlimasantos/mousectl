pub mod attack_shark_x11;
pub mod attack_shark_x11_buttons;
pub mod delux_m800;
pub mod fantech_vx6;
pub mod hidpp;
pub mod logitech_hidpp;
pub mod oem_1d57;

use crate::error::{MouseError, Result};
use hidapi::HidApi;
use std::fmt;

/// RGB color (0..=255 per channel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Parses `#RRGGBB` or `RRGGBB` hex string.
    pub fn from_hex(s: &str) -> Result<Self> {
        let hex = s.trim().trim_start_matches('#').trim_start_matches("0x");
        if hex.len() != 6 {
            return Err(MouseError::InvalidArgument(format!(
                "Expected 6-digit hex color (e.g. ff00aa), got '{s}'"
            )));
        }
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| MouseError::InvalidArgument(format!("Invalid red hex in '{s}'")))?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| MouseError::InvalidArgument(format!("Invalid green hex in '{s}'")))?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| MouseError::InvalidArgument(format!("Invalid blue hex in '{s}'")))?;
        Ok(Self { r, g, b })
    }

    /// Power-save / passive color (OnboardMemoryManager divides each RGB channel by 2).
    pub const fn dimmed_half(self) -> Self {
        Self {
            r: self.r / 2,
            g: self.g / 2,
            b: self.b / 2,
        }
    }
}

impl fmt::Display for RgbColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// Supported onboard RGB lighting effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightingEffect {
    Off,
    Fixed {
        color: RgbColor,
    },
    Breathing {
        color: RgbColor,
        /// Cycle period in milliseconds (default 5000 ms in OMM).
        period_ms: u16,
        /// Brightness 0..=100 (default 100).
        brightness: u8,
    },
    Cycle {
        /// Full rainbow cycle period in milliseconds (default 5000 ms in OMM).
        period_ms: u16,
        /// Brightness 0..=100 (default 100).
        brightness: u8,
    },
    ColorWave {
        /// Period in milliseconds (default 5000 ms in OMM).
        period_ms: u16,
        /// Brightness 0..=100 (default 100).
        brightness: u8,
        /// Direction: 1 = horizontal (default in OMM), 2 = vertical, 3 = center-out,
        /// 4 = inward, 5 = outward, 6 = reverse-horizontal, 7 = reverse-vertical, 8 = center-in.
        direction: u8,
    },
    /// G203 LIGHTSYNC 3 independent LED zones (Left, Center, Right).
    ThreeZone {
        left: RgbColor,
        center: RgbColor,
        right: RgbColor,
    },
}

/// Vendor-native lighting request for mice whose LEDs are mode-based rather than free RGB
/// (Fantech Phantom II VX6). Every field is optional: `None` keeps the current hardware value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NativeLighting {
    /// Mode name or number (see `fantech_vx6::NATIVE_LED_MODES`).
    pub mode: Option<String>,
    /// Effect speed `0..=7` (raw hardware value).
    pub speed: Option<u8>,
    /// Brightness `0..=7` (7 = brightest).
    pub brightness: Option<u8>,
    /// 7-colour cycle enable mask, bit `i` = palette colour `i`.
    pub color_mask: Option<u8>,
}

/// Sleep, debounce and sensor switches; `None` keeps the current hardware value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerSettings {
    /// Deep sleep delay in minutes.
    pub deep_sleep_minutes: Option<u8>,
    /// Sleep delay in units of half a minute.
    pub sleep_half_minutes: Option<u8>,
    pub debounce_ms: Option<u8>,
    pub angle_snap: Option<bool>,
    pub ripple_control: Option<bool>,
    /// Lift-off distance (`false` = 1 mm / low, `true` = 2 mm / high; Delux M800 Mini / Mini 2).
    pub lod_high: Option<bool>,
}

/// What a driver / mouse model can actually do. The GUI shows only the controls whose capability
/// is advertised here, so adding a mouse family never requires touching Logitech-specific panels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverCaps {
    pub three_zone: bool,
    pub free_rgb_color: bool,
    /// Live RGB preview streaming (`0x8081`, Logitech HID++ only).
    pub rgb_preview: bool,
    /// Idle / power-save LED behaviour (`0xE6..0xFC`).
    pub idle_rgb: bool,
    pub g_shift: bool,
    pub dpi_shift: bool,
    /// Number of onboard DPI stages.
    pub dpi_stage_count: usize,
    /// Granularity of valid DPI values (the hardware table step).
    pub dpi_step: u16,
    /// Remappable physical buttons exposed to the GUI.
    pub button_count: usize,
    /// Only plain mouse buttons / disabled can be stored (no keyboard, media, macro, ...).
    pub plain_buttons_only: bool,
    /// Vendor-native LED effects `(name, hardware type)`; empty when the mouse has free RGB.
    pub native_led_modes: &'static [(&'static str, u8)],
    /// Highest LED effect speed value for native modes.
    pub native_speed_max: u8,
    /// Highest brightness value for native modes (`0` = no brightness control).
    pub native_brightness_max: u8,
    /// Whether this device exposes battery status (HID++ `0x1000`/`0x1004` or OEM `0x03`).
    pub battery: bool,
    /// Whether this device supports Logitech `0x8100` onboard flash profile slots.
    pub onboard_profiles: bool,
}

impl DriverCaps {
    pub fn supports_three_zone(&self) -> bool {
        self.three_zone
    }
    pub fn supports_free_rgb_color(&self) -> bool {
        self.free_rgb_color
    }
    #[allow(dead_code)]
    pub fn supports_rgb_preview(&self) -> bool {
        self.rgb_preview
    }
    #[allow(dead_code)]
    pub fn supports_idle_rgb(&self) -> bool {
        self.idle_rgb
    }
    pub fn supports_g_shift(&self) -> bool {
        self.g_shift
    }
    pub fn supports_dpi_shift(&self) -> bool {
        self.dpi_shift
    }
    pub fn native_led_modes(&self) -> &'static [(&'static str, u8)] {
        self.native_led_modes
    }
    pub fn supports_native_lighting(&self) -> bool {
        !self.native_led_modes.is_empty()
    }
    pub fn supports_battery(&self) -> bool {
        self.battery
    }
    pub fn supports_onboard_profiles(&self) -> bool {
        self.onboard_profiles
    }

    /// Capabilities of the Logitech G203 LIGHTSYNC (also the default before a mouse is read).
    pub const fn logitech_g203() -> Self {
        Self {
            three_zone: true,
            free_rgb_color: true,
            rgb_preview: true,
            idle_rgb: true,
            g_shift: true,
            dpi_shift: true,
            dpi_stage_count: 5,
            dpi_step: 50,
            button_count: 6,
            plain_buttons_only: false,
            native_led_modes: &[],
            native_speed_max: 0,
            native_brightness_max: 0,
            battery: false,
            onboard_profiles: true,
        }
    }
}

impl Default for DriverCaps {
    fn default() -> Self {
        Self::logitech_g203()
    }
}

/// Decoded vendor-native LED state (mode based mice such as the Fantech Phantom II VX6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeLedState {
    /// Hardware effect type (see `DriverCaps::native_led_modes`).
    pub mode: u8,
    pub speed: u8,
    /// `0..=7`, 7 = brightest.
    pub brightness: u8,
    pub color_mask: u8,
}

/// Idle / Power-Save lighting behavior stored in Harpy/HostLayer passive slots (`0xE6..0xFC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleLightingMode {
    /// Dim active lighting to 50% (Logitech OMM default).
    DimHalf,
    /// Turn LEDs off while idle.
    Off,
    /// Keep 100% active brightness while idle.
    Keep,
    /// Switch to a specific static color while idle.
    Custom(RgbColor),
}

impl Default for IdleLightingMode {
    fn default() -> Self {
        Self::DimHalf
    }
}

/// Information about a single onboard memory profile slot (Flash `0x0001..` or OOB ROM `0x0101`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardSlotInfo {
    pub sector: u16,
    pub label: String,
    pub enabled: bool,
    pub is_rom: bool,
    pub is_active: bool,
}

/// Standard mouse button bitmasks verified from `MOUSE_BUTTONS` in `logi_nethidppio.dll`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButtonCode {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl MouseButtonCode {
    pub const ALL: [Self; 5] = [
        Self::Left,
        Self::Right,
        Self::Middle,
        Self::Back,
        Self::Forward,
    ];

    pub const fn to_mask(self) -> u16 {
        match self {
            Self::Left => 0x0001,
            Self::Right => 0x0002,
            Self::Middle => 0x0004,
            Self::Back => 0x0008,
            Self::Forward => 0x0010,
        }
    }

    pub const fn from_mask(mask: u16) -> Option<Self> {
        match mask {
            0x0001 => Some(Self::Left),
            0x0002 => Some(Self::Right),
            0x0004 => Some(Self::Middle),
            0x0008 => Some(Self::Back),
            0x0010 => Some(Self::Forward),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Left => "Clique Esquerdo",
            Self::Right => "Clique Direito",
            Self::Middle => "Clique do Meio",
            Self::Back => "Voltar (Back)",
            Self::Forward => "Avançar (Forward)",
        }
    }

    pub const fn short_id(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Middle => "middle",
            Self::Back => "back",
            Self::Forward => "forward",
        }
    }

    pub fn from_short_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" | "primary" => Some(Self::Left),
            "right" | "secondary" => Some(Self::Right),
            "middle" => Some(Self::Middle),
            "back" => Some(Self::Back),
            "forward" | "forwards" => Some(Self::Forward),
            _ => None,
        }
    }
}

/// HID keyboard modifier bitmask verified from `MODIFIER_KEYS` in `logi_nethidppio.dll`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_key: bool,
}

impl KeyModifiers {
    pub const fn to_hid_byte(self) -> u8 {
        let mut m = 0u8;
        if self.ctrl {
            m |= 0x01; // MODIFIER_LCTRL
        }
        if self.shift {
            m |= 0x02; // MODIFIER_LSHIFT
        }
        if self.alt {
            m |= 0x04; // MODIFIER_LALT
        }
        if self.super_key {
            m |= 0x08; // MODIFIER_LGUI
        }
        m
    }

    pub const fn from_hid_byte(b: u8) -> Self {
        if b == 0xFF {
            return Self {
                ctrl: false,
                shift: false,
                alt: false,
                super_key: false,
            };
        }
        Self {
            ctrl: (b & 0x11) != 0,
            shift: (b & 0x22) != 0,
            alt: (b & 0x44) != 0,
            super_key: (b & 0x88) != 0,
        }
    }

    pub fn format_prefix(self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.super_key {
            parts.push("Super");
        }
        parts.join("+")
    }
}

/// Consumer / Media keys verified from `CONSUMER_KEYS` in `OnboardMemoryManager.exe` (`HIDActionsDefaults.get_Items`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKey {
    PlayPause,
    NextTrack,
    PrevTrack,
    Mute,
    VolumeUp,
    VolumeDown,
}

impl MediaKey {
    pub const ALL: [Self; 6] = [
        Self::PlayPause,
        Self::NextTrack,
        Self::PrevTrack,
        Self::Mute,
        Self::VolumeUp,
        Self::VolumeDown,
    ];

    /// 16-bit Logitech HID++ `0x8100` consumer usage (`0x0Cxx`).
    pub const fn to_logi_usage(self) -> u16 {
        match self {
            Self::PlayPause => 0x0CCD,
            Self::NextTrack => 0x0CB5,
            Self::PrevTrack => 0x0CB6,
            Self::Mute => 0x0CE2,
            Self::VolumeUp => 0x0CE9,
            Self::VolumeDown => 0x0CEA,
        }
    }

    pub const fn from_logi_usage(usage: u16) -> Option<Self> {
        match usage {
            0x0CCD | 0x00CD => Some(Self::PlayPause),
            0x0CB5 | 0x00B5 => Some(Self::NextTrack),
            0x0CB6 | 0x00B6 => Some(Self::PrevTrack),
            0x0CE2 | 0x00E2 => Some(Self::Mute),
            0x0CE9 | 0x00E9 => Some(Self::VolumeUp),
            0x0CEA | 0x00EA => Some(Self::VolumeDown),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::PlayPause => "Play / Pause",
            Self::NextTrack => "Próxima Faixa",
            Self::PrevTrack => "Faixa Anterior",
            Self::Mute => "Mudo (Mute)",
            Self::VolumeUp => "Volume +",
            Self::VolumeDown => "Volume -",
        }
    }

    pub const fn short_id(self) -> &'static str {
        match self {
            Self::PlayPause => "play_pause",
            Self::NextTrack => "next_track",
            Self::PrevTrack => "prev_track",
            Self::Mute => "mute",
            Self::VolumeUp => "vol_up",
            Self::VolumeDown => "vol_down",
        }
    }

    pub fn from_short_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "play_pause" => Some(Self::PlayPause),
            "next_track" => Some(Self::NextTrack),
            "prev_track" => Some(Self::PrevTrack),
            "mute" => Some(Self::Mute),
            "vol_up" => Some(Self::VolumeUp),
            "vol_down" => Some(Self::VolumeDown),
            _ => None,
        }
    }
}

/// Logitech onboard special functions verified from `FUNCTION_OPCODES` in `logi_nethidppio.dll`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecialFunction {
    DpiCycle,
    DpiShift,
    DpiUp,
    DpiDown,
    DefaultDpi,
    GShift,
    CycleProfiles,
    ScrollUp,
    ScrollDown,
    TiltLeft,
    TiltRight,
}

impl SpecialFunction {
    pub const ALL: [Self; 11] = [
        Self::DpiCycle,
        Self::DpiShift,
        Self::DpiUp,
        Self::DpiDown,
        Self::DefaultDpi,
        Self::GShift,
        Self::CycleProfiles,
        Self::ScrollUp,
        Self::ScrollDown,
        Self::TiltLeft,
        Self::TiltRight,
    ];

    pub const fn to_opcode(self) -> u8 {
        match self {
            Self::TiltLeft => 0x01,
            Self::TiltRight => 0x02,
            Self::DpiUp => 0x03,
            Self::DpiDown => 0x04,
            Self::DpiCycle => 0x05,
            Self::DefaultDpi => 0x06,
            Self::DpiShift => 0x07,
            Self::CycleProfiles => 0x0A,
            Self::GShift => 0x0B,
            Self::ScrollDown => 0x10,
            Self::ScrollUp => 0x11,
        }
    }

    pub const fn from_opcode(op: u8) -> Option<Self> {
        match op {
            0x01 => Some(Self::TiltLeft),
            0x02 => Some(Self::TiltRight),
            0x03 => Some(Self::DpiUp),
            0x04 => Some(Self::DpiDown),
            0x05 => Some(Self::DpiCycle),
            0x06 => Some(Self::DefaultDpi),
            0x07 => Some(Self::DpiShift),
            0x0A => Some(Self::CycleProfiles),
            0x0B => Some(Self::GShift),
            0x10 => Some(Self::ScrollDown),
            0x11 => Some(Self::ScrollUp),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::DpiCycle => "DPI Cycle (Alternar DPI)",
            Self::DpiShift => "DPI Shift (Segurar)",
            Self::DpiUp => "DPI + (Próximo)",
            Self::DpiDown => "DPI - (Anterior)",
            Self::DefaultDpi => "DPI Padrão",
            Self::GShift => "G-Shift",
            Self::CycleProfiles => "Alternar Perfis",
            Self::ScrollUp => "Rolar para Cima",
            Self::ScrollDown => "Rolar para Baixo",
            Self::TiltLeft => "Scroll Esquerda",
            Self::TiltRight => "Scroll Direita",
        }
    }

    pub const fn short_id(self) -> &'static str {
        match self {
            Self::DpiCycle => "dpi_cycle",
            Self::DpiShift => "dpi_shift",
            Self::DpiUp => "dpi_up",
            Self::DpiDown => "dpi_down",
            Self::DefaultDpi => "default_dpi",
            Self::GShift => "g_shift",
            Self::CycleProfiles => "cycle_profiles",
            Self::ScrollUp => "scroll_up",
            Self::ScrollDown => "scroll_down",
            Self::TiltLeft => "tilt_left",
            Self::TiltRight => "tilt_right",
        }
    }

    pub fn from_short_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "dpi_cycle" => Some(Self::DpiCycle),
            "dpi_shift" => Some(Self::DpiShift),
            "dpi_up" => Some(Self::DpiUp),
            "dpi_down" => Some(Self::DpiDown),
            "default_dpi" => Some(Self::DefaultDpi),
            "g_shift" => Some(Self::GShift),
            "cycle_profiles" => Some(Self::CycleProfiles),
            "scroll_up" => Some(Self::ScrollUp),
            "scroll_down" => Some(Self::ScrollDown),
            "tilt_left" => Some(Self::TiltLeft),
            "tilt_right" => Some(Self::TiltRight),
            _ => None,
        }
    }
}

/// Atomic event step stored inside an onboard Flash macro sector (`0x0002..=0x000F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroStep {
    KeyDown { modifiers: KeyModifiers, key: u8 },
    KeyUp { modifiers: KeyModifiers, key: u8 },
    MouseDown(MouseButtonCode),
    MouseUp(MouseButtonCode),
    Delay { ms: u16 },
}

impl MacroStep {
    pub fn describe(self) -> String {
        match self {
            Self::KeyDown { modifiers, key } => {
                let k = format_key_combo(modifiers, key);
                format!("Tecla Pressionar: {k}")
            }
            Self::KeyUp { modifiers, key } => {
                let k = format_key_combo(modifiers, key);
                format!("Tecla Soltar: {k}")
            }
            Self::MouseDown(b) => format!("Mouse Pressionar: {}", b.label()),
            Self::MouseUp(b) => format!("Mouse Soltar: {}", b.label()),
            Self::Delay { ms } => format!("Delay: {ms} ms"),
        }
    }
}

/// Complete high-level action mapped to a programmable mouse button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtonAction {
    Disabled,
    MouseButton(MouseButtonCode),
    KeyShortcut { modifiers: KeyModifiers, key: u8 },
    Media(MediaKey),
    Special(SpecialFunction),
    Macro(Vec<MacroStep>),
    /// Preserves any unrecognized 4-byte onboard firmware action verbatim.
    Raw([u8; 4]),
}

impl ButtonAction {
    pub fn summary(&self) -> String {
        match self {
            Self::Disabled => "Desativado".into(),
            Self::MouseButton(b) => b.label().into(),
            Self::KeyShortcut { modifiers, key } => format_key_combo(*modifiers, *key),
            Self::Media(m) => m.label().into(),
            Self::Special(s) => s.label().into(),
            Self::Macro(steps) => format!("Macro ({} passos)", steps.len()),
            Self::Raw(b) => match attack_shark_x11_buttons::vendor_label(*b) {
                Some(label) => label.into(),
                None => format!("Raw {:02X} {:02X} {:02X} {:02X}", b[0], b[1], b[2], b[3]),
            },
        }
    }
}

/// USB HID Keyboard Usage IDs (Usage Page 0x07).
pub const HID_KEY_TABLE: &[(u8, &str)] = &[
    (0x04, "A"),
    (0x05, "B"),
    (0x06, "C"),
    (0x07, "D"),
    (0x08, "E"),
    (0x09, "F"),
    (0x0A, "G"),
    (0x0B, "H"),
    (0x0C, "I"),
    (0x0D, "J"),
    (0x0E, "K"),
    (0x0F, "L"),
    (0x10, "M"),
    (0x11, "N"),
    (0x12, "O"),
    (0x13, "P"),
    (0x14, "Q"),
    (0x15, "R"),
    (0x16, "S"),
    (0x17, "T"),
    (0x18, "U"),
    (0x19, "V"),
    (0x1A, "W"),
    (0x1B, "X"),
    (0x1C, "Y"),
    (0x1D, "Z"),
    (0x1E, "1"),
    (0x1F, "2"),
    (0x20, "3"),
    (0x21, "4"),
    (0x22, "5"),
    (0x23, "6"),
    (0x24, "7"),
    (0x25, "8"),
    (0x26, "9"),
    (0x27, "0"),
    (0x28, "Enter"),
    (0x29, "Esc"),
    (0x2A, "Backspace"),
    (0x2B, "Tab"),
    (0x2C, "Space"),
    (0x2D, "-"),
    (0x2E, "="),
    (0x2F, "["),
    (0x30, "]"),
    (0x31, "\\"),
    (0x33, ";"),
    (0x34, "'"),
    (0x35, "`"),
    (0x36, ","),
    (0x37, "."),
    (0x38, "/"),
    (0x39, "CapsLock"),
    (0x3A, "F1"),
    (0x3B, "F2"),
    (0x3C, "F3"),
    (0x3D, "F4"),
    (0x3E, "F5"),
    (0x3F, "F6"),
    (0x40, "F7"),
    (0x41, "F8"),
    (0x42, "F9"),
    (0x43, "F10"),
    (0x44, "F11"),
    (0x45, "F12"),
    (0x46, "PrintScreen"),
    (0x48, "Pause"),
    (0x49, "Insert"),
    (0x4A, "Home"),
    (0x4B, "PageUp"),
    (0x4C, "Delete"),
    (0x4D, "End"),
    (0x4E, "PageDown"),
    (0x4F, "Right"),
    (0x50, "Left"),
    (0x51, "Down"),
    (0x52, "Up"),
    (0x59, "Num1"),
    (0x5A, "Num2"),
    (0x5B, "Num3"),
    (0x5C, "Num4"),
    (0x5D, "Num5"),
    (0x5E, "Num6"),
    (0x5F, "Num7"),
    (0x60, "Num8"),
    (0x61, "Num9"),
    (0x62, "Num0"),
];

pub fn hid_key_name(code: u8) -> String {
    if code == 0 {
        return "None".into();
    }
    HID_KEY_TABLE
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| (*name).to_string())
        .unwrap_or_else(|| format!("HID 0x{code:02X}"))
}

pub fn hid_key_from_name(name: &str) -> Option<u8> {
    let trimmed = name.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Some(0);
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u8::from_str_radix(hex, 16).ok();
    }
    HID_KEY_TABLE
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(trimmed))
        .map(|(c, _)| *c)
}

pub fn format_key_combo(modifiers: KeyModifiers, key: u8) -> String {
    let prefix = modifiers.format_prefix();
    let kname = hid_key_name(key);
    if prefix.is_empty() {
        kname
    } else if key == 0 {
        prefix
    } else {
        format!("{prefix}+{kname}")
    }
}

/// Default 6 button actions for Logitech G203 (Left, Right, Middle, Back, Forward, DPI Cycle).
pub fn default_g203_buttons() -> Vec<ButtonAction> {
    vec![
        ButtonAction::MouseButton(MouseButtonCode::Left),
        ButtonAction::MouseButton(MouseButtonCode::Right),
        ButtonAction::MouseButton(MouseButtonCode::Middle),
        ButtonAction::MouseButton(MouseButtonCode::Back),
        ButtonAction::MouseButton(MouseButtonCode::Forward),
        ButtonAction::Special(SpecialFunction::DpiCycle),
    ]
}

/// Default `count` button actions for generalized Logitech HID++ mice.
pub fn default_logitech_buttons(count: usize) -> Vec<ButtonAction> {
    let mut base = default_g203_buttons();
    if count <= base.len() {
        base.truncate(count);
    } else {
        base.resize(count, ButtonAction::Disabled);
    }
    base
}

/// Default 6 G-Shift layer actions for Logitech G203 (unbound / Disabled until customized).
pub fn default_g203_g_shift_buttons() -> Vec<ButtonAction> {
    vec![ButtonAction::Disabled; 6]
}

/// Full onboard profile settings applied atomically by the GUI or profile commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnboardProfileConfig {
    /// Optional target onboard Flash sector (`0x0001`, `0x0002`, etc.). `None` = active sector.
    pub target_sector: Option<u16>,
    /// Enabled DPI stage values (1..=5 on G203).
    pub dpi_stages: Vec<u16>,
    /// Index (`0..dpi_stages.len()`) of the default DPI stage.
    pub default_dpi_index: u8,
    /// Index (`0..dpi_stages.len()`) of the DPI Shift temporary target stage (offset `0x02`).
    pub dpi_shift_index: u8,
    /// USB polling rate in Hz (e.g. 125, 250, 500, 1000).
    pub polling_rate_hz: u16,
    /// RGB lighting effect stored in onboard memory.
    pub lighting: LightingEffect,
    /// Idle / Power-Save lighting mode stored in `0xE6..0xFC`.
    pub idle_lighting: IdleLightingMode,
    /// Optional primary button remapping & macro table (6 buttons on G203, `0x20..0x60`).
    pub buttons: Option<Vec<ButtonAction>>,
    /// Optional G-Shift layer button & macro table (6 buttons on G203, `0x60..0xA0`).
    pub g_shift_buttons: Option<Vec<ButtonAction>>,
}

/// High-level information returned by any mouse driver.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub driver: String,
    pub product_name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial: Option<String>,
    pub hid_path: String,
    pub onboard_mode: Option<bool>,
    pub active_profile_sector: Option<u16>,
    pub onboard_slots: Vec<OnboardSlotInfo>,
    #[allow(dead_code)]
    pub profile_format: Option<u8>,
    pub polling_rate_hz: Option<u16>,
    pub supported_polling_rates: Vec<u16>,
    pub current_dpi: Option<u16>,
    pub dpi_range: (u16, u16),
    pub dpi_stages: Vec<u16>,
    pub default_dpi_index: Option<u8>,
    pub dpi_shift_index: Option<u8>,
    pub active_dpi_index: Option<u8>,
    #[allow(dead_code)]
    pub button_count: usize,
    pub buttons: Vec<ButtonAction>,
    pub g_shift_buttons: Vec<ButtonAction>,
    pub lighting_effect: Option<LightingEffect>,
    pub idle_lighting: IdleLightingMode,
    pub lighting_summary: Option<String>,
    pub extra_details: Vec<(String, String)>,
    pub caps: DriverCaps,
    pub native_led: Option<NativeLedState>,
    /// Sleep / debounce values, for mice that store them.
    pub power: Option<PowerSettings>,
    /// Wireless battery state (HID++ `0x1000`/`0x1004` when available on device read).
    pub battery: Option<oem_1d57::protocol::Battery>,
}

/// Outcome of one restore-guard tick (see `MouseDriver::guard_tick`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    /// Hardware still in the expected state; nothing sent.
    Idle,
    /// Same 3-Zone frame re-sent as a periodic keep-alive.
    Resent,
    /// The firmware had dropped SW control / the frame (MCU reset, resume, profile reload); re-applied.
    Reasserted,
    /// Mouse is in Host mode (GUI live preview or user choice): the guard must not interfere.
    Skipped,
}

/// Detected HID mouse candidate during USB scanning.
#[derive(Debug, Clone)]
pub struct DetectedMouse {
    pub driver_name: &'static str,
    #[allow(dead_code)]
    pub model_hint: &'static str,
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub interface_number: i32,
    pub path: String,
    pub product_string: String,
}

/// Modular trait implemented by each mouse family driver.
///
/// To add a new mouse (e.g. Attack Shark X3/R1/etc.):
/// 1. Create `src/driver/attack_shark.rs` implementing `MouseDriver`.
/// 2. Register its VID/PID detection in `detect_mice()` and `open_mouse()` below.
pub trait MouseDriver {
    fn driver_name(&self) -> &'static str;

    /// Features this mouse model really has (drives which GUI panels are shown).
    #[allow(dead_code)]
    fn capabilities(&self) -> DriverCaps {
        DriverCaps::logitech_g203()
    }

    /// Query current live & onboard device configuration.
    fn info(&mut self) -> Result<DeviceInfo>;

    /// Set DPI. If `persist` is true, updates onboard memory; if `slot` is None, updates the
    /// active/default DPI slot (and switches active DPI immediately).
    fn set_dpi(&mut self, dpi: u16, slot: Option<u8>, persist: bool) -> Result<()>;

    /// Replace the onboard DPI stage table (up to 5 stages on G203) and default stage index.
    fn set_dpi_stages(&mut self, stages: &[u16], default_index: u8) -> Result<()>;

    /// Set USB polling rate in Hz (e.g. 125, 250, 500, 1000) in onboard memory.
    fn set_polling_rate(&mut self, hz: u16) -> Result<()>;

    /// Set RGB lighting effect. When `persist` is true, writes to onboard profile flash memory;
    /// when false, applies live via HID++ lighting feature without flashing.
    fn set_lighting(&mut self, effect: LightingEffect, persist: bool) -> Result<()>;

    /// Vendor-native (mode based) lighting; only implemented by drivers without free RGB colours.
    fn set_native_lighting(&mut self, _req: &NativeLighting) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "'{}' has no vendor-native lighting modes (use the regular `rgb` effects)",
            self.driver_name()
        )))
    }

    /// Sleep timers, debounce and sensor switches, for mice that store them.
    fn set_power(&mut self, _settings: &PowerSettings) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "'{}' has no sleep/debounce settings",
            self.driver_name()
        )))
    }

    /// The button map with macro playback settings; `None` for mice that report their buttons
    /// through [`DeviceInfo`] only.
    fn read_button_map(&mut self) -> Result<Option<attack_shark_x11_buttons::ButtonMap>> {
        Ok(None)
    }

    /// Restore the vendor application's default settings.
    fn factory_reset(&mut self) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "'{}' does not support a factory reset",
            self.driver_name()
        )))
    }

    /// Store a button map (Attack Shark X11).
    fn set_button_map(&mut self, _map: &attack_shark_x11_buttons::ButtonMap) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "'{}' does not support `buttons`",
            self.driver_name()
        )))
    }

    /// Preview RGB lighting live on the physical mouse without writing to Flash.
    /// May temporarily switch the mouse to Host Mode so the hardware accepts live RGB packets.
    fn preview_lighting(&mut self, effect: LightingEffect) -> Result<()> {
        self.set_lighting(effect, false)
    }

    /// Enter a live RGB streaming session (Host Mode + settle delay + SW control for `0x8081`).
    fn enter_rgb_preview_session(&mut self) -> Result<()> {
        Ok(())
    }

    /// Push a single 3-zone RGB frame (`[Left, Center, Right]`) directly to LEDs via `0x8081`.
    fn send_rgb_zones_frame(&mut self, zones: [RgbColor; 3]) -> Result<()> {
        self.preview_lighting(LightingEffect::ThreeZone {
            left: zones[0],
            center: zones[1],
            right: zones[2],
        })
    }

    /// Overlay 3-zone custom RGB via `0x8081` while keeping Onboard Memory Mode active
    /// (used after Flash commit and by `--restore-last` on USB reconnect).
    fn apply_three_zone_overlay(&mut self, zones: [RgbColor; 3]) -> Result<()> {
        self.send_rgb_zones_frame(zones)
    }

    /// Synchronize the hardware RGB runtime & NV EEPROM (`0x8071`/`0x8070`/`0x8081`) with a
    /// saved lighting effect without rewriting `0x8100` Flash (used by `--restore-last` when
    /// Flash already matches the saved profile).
    fn sync_lighting_runtime(&mut self, effect: LightingEffect, _idle: IdleLightingMode) -> Result<()> {
        self.restore_onboard_mode()?;
        if let LightingEffect::ThreeZone {
            left,
            center,
            right,
        } = effect
        {
            self.apply_three_zone_overlay([left, center, right])?;
        }
        Ok(())
    }

    /// Per-request HID++ timeout in milliseconds (short values make `--restore-last` retry quickly
    /// while the mouse firmware is still booting after a USB plug-in).
    fn set_request_timeout(&mut self, _ms: u64) {}

    /// Fast boot-time restore used by `--restore-last` when Flash already matches the saved profile.
    /// Unlike `sync_lighting_runtime` it neither rewrites the `0x8071` NV EEPROM nor reloads the
    /// active profile unless `resync_nv` is set (the EEPROM already holds the saved effect because
    /// every apply path writes it together with Flash).
    fn restore_runtime(
        &mut self,
        effect: LightingEffect,
        idle: IdleLightingMode,
        _resync_nv: bool,
    ) -> Result<()> {
        self.sync_lighting_runtime(effect, idle)
    }

    /// One keep-alive/verification pass for a RAM-only 3-Zone overlay. `force_resend` re-sends the
    /// frame even when the firmware still reports SW control.
    fn guard_tick(&mut self, _zones: [RgbColor; 3], _force_resend: bool) -> Result<GuardAction> {
        Ok(GuardAction::Idle)
    }

    /// Leave a temporary live RGB preview: return to Onboard mode and, if the committed lighting is
    /// a RAM-only 3-Zone overlay, re-apply it (otherwise the firmware falls back to the NV fallback colour).
    fn finish_preview(&mut self, _committed: Option<LightingEffect>) -> Result<()> {
        self.restore_onboard_mode()
    }

    /// Restore Onboard Memory Mode (e.g. after temporary live RGB preview) and reload active profile.
    fn restore_onboard_mode(&mut self) -> Result<()> {
        self.set_onboard_mode(true)
    }

    /// Raw dump of the mouse's configuration memory, for backups (drivers with a flat memory).
    fn dump_memory(&mut self) -> Result<Vec<u8>> {
        Err(MouseError::InvalidArgument(format!(
            "'{}' does not support raw memory backups",
            self.driver_name()
        )))
    }

    /// Write back a dump produced by `dump_memory` (validated, verified by read-back).
    fn restore_memory(&mut self, _data: &[u8]) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "'{}' does not support raw memory restore",
            self.driver_name()
        )))
    }

    /// Toggle onboard memory mode (`true` = Onboard, `false` = Host/Software).
    fn set_onboard_mode(&mut self, onboard: bool) -> Result<()>;

    /// Switch the active onboard memory profile slot (e.g. `0x0001`, `0x0002`, etc.).
    fn select_profile_slot(&mut self, _sector: u16) -> Result<()> {
        Err(MouseError::UnsupportedFeature(0x8100))
    }

    /// Atomically apply DPI stages, polling rate, buttons/macros, and RGB lighting to onboard flash.
    /// Drivers with single-sector flash (like Logitech G203 `0x8100`) override this to write
    /// macro sectors and commit the profile sector atomically.
    fn apply_onboard_profile(&mut self, config: &OnboardProfileConfig) -> Result<()> {
        self.set_dpi_stages(&config.dpi_stages, config.default_dpi_index)?;
        self.set_polling_rate(config.polling_rate_hz)?;
        self.set_lighting(config.lighting, true)?;
        Ok(())
    }
}

/// Enumerate all supported connected mice.
pub fn detect_mice() -> Result<Vec<DetectedMouse>> {
    let api = HidApi::new()?;
    let mut found = Vec::new();
    found.extend(logitech_hidpp::detect(&api));
    found.extend(fantech_vx6::detect(&api));
    // Keep Attack Shark / Delux OEM 1D57 last: it must not take over as the default mouse.
    found.extend(delux_m800::detect(&api));
    found.extend(oem_1d57::detect(&api));
    #[cfg(feature = "ble")]
    found.extend(oem_1d57::ble::detect(&api));
    Ok(found)
}

/// Resolve a `--device` selector to a `(vid, pid)` filter.
///
/// Accepted forms: `vid:pid` (hex, e.g. `30fa:1040`), a driver alias (`g203`, `vx6`, `logitech`,
/// `fantech`, `x11`, `x6`, `v6`, `m800`, `m800-1`, `m800-2`, `delux`, or a full driver name from
/// `mousectl list`) or `#N` / `N` = N-th entry (1-based) of `mousectl list`.
pub fn resolve_device_selector(sel: &str) -> Result<(u16, u16)> {
    let s = sel.trim().to_ascii_lowercase();
    if let Some((v, p)) = s.split_once(':') {
        let vid = u16::from_str_radix(v.trim_start_matches("0x"), 16);
        let pid = u16::from_str_radix(p.trim_start_matches("0x"), 16);
        if let (Ok(v), Ok(p)) = (vid, pid) {
            return Ok((v, p));
        }
    }
    match s.as_str() {
        "x11" | "attackshark-x11" => oem_1d57::set_preferred_model(Some(oem_1d57::models::OemModel::X11)),
        "x6" | "attackshark-x6" => oem_1d57::set_preferred_model(Some(oem_1d57::models::OemModel::X6)),
        "v6" | "attackshark-v6" => oem_1d57::set_preferred_model(Some(oem_1d57::models::OemModel::V6)),
        "m800" | "m800-mini" | "delux" | "delux-m800-mini" => {
            oem_1d57::set_preferred_model(Some(oem_1d57::models::OemModel::DeluxM800Mini))
        }
        "m800-1" | "m800-mini-1" | "delux-m800-mini-1" => {
            oem_1d57::set_preferred_model(Some(oem_1d57::models::OemModel::DeluxM800Mini1))
        }
        "m800-2" | "m800-mini-2" | "delux-m800-mini-2" => {
            oem_1d57::set_preferred_model(Some(oem_1d57::models::OemModel::DeluxM800Mini2))
        }
        _ => {}
    }
    let mice = detect_mice()?;
    let idx = s.trim_start_matches('#').parse::<usize>().ok();
    if let Some(n) = idx {
        return mice
            .get(n.wrapping_sub(1))
            .map(|m| (m.vendor_id, m.product_id))
            .ok_or_else(|| {
                MouseError::InvalidArgument(format!(
                    "--device {sel}: no device #{n} (run `mousectl list`, {} detected)",
                    mice.len()
                ))
            });
    }
    let alias_matches = |m: &DetectedMouse| match s.as_str() {
        "g203" | "g102" | "logitech" | "logitech-hidpp" => {
            logitech_hidpp::is_logitech_driver(m.driver_name)
        }
        "vx6" | "fantech" | "phantom" | "phantom2" => m.driver_name == "fantech-vx6",
        "x11" => m.driver_name == oem_1d57::models::DRIVER_X11,
        "x6" => m.driver_name == oem_1d57::models::DRIVER_X6,
        "v6" => m.driver_name == oem_1d57::models::DRIVER_V6,
        "m800" | "delux" => oem_1d57::models::is_delux_driver(m.driver_name),
        "m800-mini" => m.driver_name == delux_m800::DRIVER_M800_MINI,
        "m800-1" | "m800-mini-1" => m.driver_name == delux_m800::DRIVER_M800_MINI_1,
        "m800-2" | "m800-mini-2" => m.driver_name == delux_m800::DRIVER_M800_MINI_2,
        "attackshark" => oem_1d57::models::is_oem_driver(m.driver_name),
        other => m.driver_name == other,
    };
    mice.iter()
        .find(|m| alias_matches(m))
        .map(|m| (m.vendor_id, m.product_id))
        .ok_or_else(|| {
            MouseError::InvalidArgument(format!(
                "--device {sel}: no matching connected device (try `vid:pid`, `g203`, `vx6`, `x11`, `x6`, `v6`, `m800`, `m800-1`, `m800-2` or `#N`; see `mousectl list`)"
            ))
        })
}

/// Listen for the next battery event on any supported OEM `1D57` mouse (wired, `FA60`, or `FA65`).
pub fn read_oem_battery(
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    timeout: std::time::Duration,
) -> Result<Option<oem_1d57::protocol::Battery>> {
    if filter_pid == Some(delux_m800::PID_DONGLE_4K) {
        return delux_m800::read_battery(filter_vid, filter_pid, timeout);
    }
    match oem_1d57::read_battery(filter_vid, filter_pid, timeout) {
        Err(MouseError::DeviceNotFound) if filter_pid.is_none() => {
            delux_m800::read_battery(filter_vid, filter_pid, timeout)
        }
        other => other,
    }
}

/// Read battery from Logitech HID++ (`0x1004`/`0x1000`) when supported, or listen on OEM `1D57`.
pub fn read_battery(
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    timeout: std::time::Duration,
) -> Result<Option<oem_1d57::protocol::Battery>> {
    if filter_vid.is_none() || filter_vid == Some(hidpp::LOGITECH_VID) {
        if let Ok(api) = HidApi::new() {
            if let Ok(Some(mut driver)) = logitech_hidpp::try_open(&api, filter_vid, filter_pid, true)
            {
                if let Some(b) = driver.info()?.battery {
                    return Ok(Some(b));
                }
                if filter_vid == Some(hidpp::LOGITECH_VID) {
                    return Ok(None);
                }
            }
        }
    }
    read_oem_battery(filter_vid, filter_pid, timeout)
}

/// Open the first matching supported mouse (optionally filtered by VID/PID).
pub fn open_mouse(filter_vid: Option<u16>, filter_pid: Option<u16>) -> Result<Box<dyn MouseDriver>> {
    open_mouse_with(filter_vid, filter_pid, true)
}

/// Like `open_mouse` but without holding the cross-process hardware lock for the driver's lifetime
/// (used by the long-running restore guard, which locks per tick instead).
pub fn open_mouse_unlocked(
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
) -> Result<Box<dyn MouseDriver>> {
    open_mouse_with(filter_vid, filter_pid, false)
}

fn open_mouse_with(
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    hold_hw_lock: bool,
) -> Result<Box<dyn MouseDriver>> {
    let api = HidApi::new()?;
    let mut failure = None;

    match logitech_hidpp::try_open(&api, filter_vid, filter_pid, hold_hw_lock) {
        Ok(Some(driver)) => return Ok(Box::new(driver)),
        Ok(None) => {}
        Err(e) => keep_failure(&mut failure, e),
    }

    match fantech_vx6::try_open(&api, filter_vid, filter_pid, hold_hw_lock) {
        Ok(Some(driver)) => return Ok(Box::new(driver)),
        Ok(None) => {}
        Err(e) => keep_failure(&mut failure, e),
    }

    match delux_m800::try_open(&api, filter_vid, filter_pid, hold_hw_lock) {
        Ok(Some(driver)) => return Ok(Box::new(driver)),
        Ok(None) => {}
        Err(e) => keep_failure(&mut failure, e),
    }

    match oem_1d57::try_open(&api, filter_vid, filter_pid, hold_hw_lock) {
        Ok(Some(driver)) => return Ok(Box::new(driver)),
        Ok(None) => {}
        Err(e) => keep_failure(&mut failure, e),
    }

    #[cfg(feature = "ble")]
    match oem_1d57::ble::try_open(&api, filter_vid, filter_pid) {
        Ok(Some(driver)) => return Ok(driver),
        Ok(None) => {}
        Err(e) => keep_failure(&mut failure, e),
    }

    Err(failure.unwrap_or(MouseError::DeviceNotFound))
}

/// Remember why a candidate interface could not be opened while the others are still tried. A
/// permission problem wins over any other failure: it is the one the user can fix.
pub(crate) fn keep_failure(slot: &mut Option<MouseError>, error: MouseError) {
    if slot.is_none() || matches!(error, MouseError::PermissionDenied { .. }) {
        *slot = Some(error);
    }
}

/// Whether opening `path` read/write (as hidapi does) is refused for lack of permission.
pub(crate) fn access_denied(path: &str) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

/// Error for a HID interface hidapi failed to open.
pub(crate) fn open_error(vid: u16, pid: u16, path: &str, source: hidapi::HidError) -> MouseError {
    if access_denied(path) {
        MouseError::PermissionDenied { path: path.into() }
    } else {
        MouseError::OpenFailed { vid, pid, source }
    }
}

#[cfg(test)]
mod selector_tests {
    use super::{keep_failure, resolve_device_selector};
    use crate::error::MouseError;

    #[test]
    fn permission_failure_wins_over_other_open_failures() {
        let mut slot = None;
        keep_failure(&mut slot, MouseError::Protocol("busy".into()));
        keep_failure(&mut slot, MouseError::PermissionDenied { path: "/dev/hidraw0".into() });
        keep_failure(&mut slot, MouseError::Protocol("later".into()));
        assert!(matches!(slot, Some(MouseError::PermissionDenied { .. })));
    }

    #[test]
    fn vid_pid_selector_parses_without_hardware() {
        assert_eq!(resolve_device_selector("30fa:1040").unwrap(), (0x30FA, 0x1040));
        assert_eq!(resolve_device_selector("0x046d:0xC092").unwrap(), (0x046D, 0xC092));
    }
}
