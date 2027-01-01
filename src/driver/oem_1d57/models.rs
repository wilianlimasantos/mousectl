//! Model specifications for OEM `0x1D57` Attack Shark mice (X11, X6, V6).

use crate::driver::DriverCaps;

pub const VID: u16 = 0x1D57;
/// Shared 2.4 GHz 1K wireless dongle used across X11, X6 and V6.
pub const PID_DONGLE: u16 = 0xFA60;
pub const PID_X11_WIRED: u16 = 0xFA55;
pub const PID_X6_WIRED: u16 = 0xFA61;
pub const PID_V6_WIRED: u16 = 0x2224;

#[allow(dead_code)]
pub const BT_VID: u16 = 0x045E;
#[allow(dead_code)]
pub const BT_PID_X6: u16 = 0x0040;
#[allow(dead_code)]
pub const BT_PID_V6: u16 = 0x0224;

pub const DRIVER_X11: &str = "attackshark-x11";
pub const DRIVER_X6: &str = "attackshark-x6";
pub const DRIVER_V6: &str = "attackshark-v6";

pub const MODEL_BYTE_X11: u8 = 0x55;
pub const MODEL_BYTE_X6: u8 = 0x10;
pub const MODEL_BYTE_V6: u8 = 0x24;

pub const STAGE_COUNT: usize = 8;

/// X11 native LED modes `(name, wire value)`, in the vendor's order.
pub const X11_LED_MODES: &[(&str, u8)] = &[
    ("off", 0),
    ("static", 1),
    ("breathing", 2),
    ("neon", 3),
    ("color-breathing", 4),
    ("static-dpi", 5),
    ("breathing-dpi", 6),
];

/// X6 native LED modes `(name, wire value)` (`ms_lightmode1..12` in `X6.exe`).
pub const X6_LED_MODES: &[(&str, u8)] = &[
    ("off", 0),
    ("static", 1),
    ("breathing", 2),
    ("neon", 3),
    ("color-breathing", 4),
    ("static-dpi", 5),
    ("breathing-dpi", 6),
    ("rainbow-wave", 7),
    ("lightning", 8),
    ("static-mixed", 9),
    ("marquee", 10),
    ("marquee-2", 11),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OemModel {
    X11,
    X6,
    V6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpiEncoding {
    /// PAW3311 table with skipped codes and shared high bitmask (`50..=22000`).
    Paw3311X11,
    /// Linear `dpi / 50 - 1` split across low/high bytes (`50..=max_dpi`).
    Linear50 { max_dpi: u16 },
    /// PAW3311 mixed curve with independent bit6/bit7 masks (`50..=25000`).
    Paw3311V6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryEncoding {
    /// Event `03 <model> <opcode> <state> <percent>` with `percent` in `0..=100`.
    Percent100 { opcode: u8 },
    /// Event `03 <model> <opcode> <state> <steps>` with `steps` in `1..=10` (`* 10%`).
    Steps10 { opcode: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    pub model: OemModel,
    pub driver_name: &'static str,
    pub display_name: &'static str,
    pub wired_pid: u16,
    #[allow(dead_code)]
    pub bt_pid: Option<u16>,
    pub model_byte: u8,
    pub dpi_encoding: DpiEncoding,
    pub dpi_min: u16,
    pub dpi_max: u16,
    /// Byte 49 of report `0x04`.
    pub dpi_report_tail: u8,
    /// X6 mirrors `angle_snap` (byte 3) into byte 6 of report `0x04`.
    pub mirror_angle_snap_byte6: bool,
    /// X6 carries `motion_sync` in byte 7 of report `0x04`.
    #[allow(dead_code)]
    pub has_motion_sync_byte7: bool,
    pub default_dpi_stages: &'static [u16],
    pub default_dpi_active: u8,
    /// Wire speed nibble is `speed_invert_base - speed` (6 for X11, 9 for X6/V6).
    pub speed_invert_base: u8,
    pub speed_max: u8,
    /// LED modes that preserve user brightness instead of clamping to `brightness_max`.
    pub brightness_modes: &'static [u8],
    pub brightness_max: u8,
    pub default_sleep_half_min: u8,
    pub default_deep_sleep_min: u8,
    pub default_debounce_ms: u8,
    pub battery: BatteryEncoding,
    /// X11 has verified readback; X6/V6 fall back to local cache if `GetFeature` does not answer.
    pub strict_readback: bool,
    pub caps: DriverCaps,
}

pub const X11_CAPS: DriverCaps = DriverCaps {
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
    native_led_modes: X11_LED_MODES,
    native_speed_max: 5,
    native_brightness_max: 8,
};

pub const X6_CAPS: DriverCaps = DriverCaps {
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
    native_led_modes: X6_LED_MODES,
    native_speed_max: 8,
    native_brightness_max: 8,
};

pub const V6_CAPS: DriverCaps = DriverCaps {
    three_zone: false,
    free_rgb_color: false,
    rgb_preview: false,
    idle_rgb: false,
    g_shift: false,
    dpi_shift: false,
    dpi_stage_count: STAGE_COUNT,
    dpi_step: 50,
    button_count: 6,
    plain_buttons_only: false,
    native_led_modes: &[],
    native_speed_max: 0,
    native_brightness_max: 0,
};

pub const SPEC_X11: ModelSpec = ModelSpec {
    model: OemModel::X11,
    driver_name: DRIVER_X11,
    display_name: "Attack Shark X11",
    wired_pid: PID_X11_WIRED,
    bt_pid: None,
    model_byte: MODEL_BYTE_X11,
    dpi_encoding: DpiEncoding::Paw3311X11,
    dpi_min: 50,
    dpi_max: 22000,
    dpi_report_tail: 0x02,
    mirror_angle_snap_byte6: false,
    has_motion_sync_byte7: false,
    default_dpi_stages: &[800, 1600, 2400, 3200, 5000, 22000],
    default_dpi_active: 1,
    speed_invert_base: 6,
    speed_max: 5,
    brightness_modes: &[1, 5],
    brightness_max: 8,
    default_sleep_half_min: 1,
    default_deep_sleep_min: 10,
    default_debounce_ms: 8,
    battery: BatteryEncoding::Percent100 { opcode: 0x40 },
    strict_readback: true,
    caps: X11_CAPS,
};

pub const SPEC_X6: ModelSpec = ModelSpec {
    model: OemModel::X6,
    driver_name: DRIVER_X6,
    display_name: "Attack Shark X6",
    wired_pid: PID_X6_WIRED,
    bt_pid: Some(BT_PID_X6),
    model_byte: MODEL_BYTE_X6,
    dpi_encoding: DpiEncoding::Linear50 { max_dpi: 26000 },
    dpi_min: 50,
    dpi_max: 26000,
    dpi_report_tail: 0x01,
    mirror_angle_snap_byte6: true,
    has_motion_sync_byte7: true,
    default_dpi_stages: &[800, 1200, 1600, 3200, 5600, 26000],
    default_dpi_active: 1,
    speed_invert_base: 9,
    speed_max: 8,
    brightness_modes: &[1, 9],
    brightness_max: 8,
    default_sleep_half_min: 1,
    default_deep_sleep_min: 5,
    default_debounce_ms: 8,
    battery: BatteryEncoding::Steps10 { opcode: 0x40 },
    strict_readback: false,
    caps: X6_CAPS,
};

pub const SPEC_V6: ModelSpec = ModelSpec {
    model: OemModel::V6,
    driver_name: DRIVER_V6,
    display_name: "Attack Shark V6",
    wired_pid: PID_V6_WIRED,
    bt_pid: Some(BT_PID_V6),
    model_byte: MODEL_BYTE_V6,
    dpi_encoding: DpiEncoding::Paw3311V6,
    dpi_min: 50,
    dpi_max: 25000,
    dpi_report_tail: 0x02,
    mirror_angle_snap_byte6: false,
    has_motion_sync_byte7: false,
    default_dpi_stages: &[800, 1600, 2400, 3200, 8000, 25000],
    default_dpi_active: 1,
    speed_invert_base: 9,
    speed_max: 8,
    brightness_modes: &[1, 5],
    brightness_max: 8,
    default_sleep_half_min: 1,
    default_deep_sleep_min: 10,
    default_debounce_ms: 8,
    battery: BatteryEncoding::Percent100 { opcode: 0x41 },
    strict_readback: false,
    caps: V6_CAPS,
};

pub const ALL_SPECS: [&ModelSpec; 3] = [&SPEC_X11, &SPEC_X6, &SPEC_V6];

impl ModelSpec {
    pub const fn for_model(model: OemModel) -> &'static Self {
        match model {
            OemModel::X11 => &SPEC_X11,
            OemModel::X6 => &SPEC_X6,
            OemModel::V6 => &SPEC_V6,
        }
    }

    pub fn from_wired_pid(pid: u16) -> Option<&'static Self> {
        ALL_SPECS.into_iter().find(|s| s.wired_pid == pid)
    }

    pub fn from_model_byte(byte: u8) -> Option<&'static Self> {
        ALL_SPECS.into_iter().find(|s| s.model_byte == byte)
    }

    pub fn from_driver_name(name: &str) -> Option<&'static Self> {
        ALL_SPECS.into_iter().find(|s| s.driver_name == name)
    }

    pub fn from_product_string(product: &str) -> Option<&'static Self> {
        let up = product.to_ascii_uppercase();
        if contains_model_token(&up, "X6") {
            Some(&SPEC_X6)
        } else if contains_model_token(&up, "V6") {
            Some(&SPEC_V6)
        } else if contains_model_token(&up, "X11") {
            Some(&SPEC_X11)
        } else {
            None
        }
    }
}

fn contains_model_token(haystack: &str, token: &str) -> bool {
    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == token)
}

pub fn is_oem_driver(name: &str) -> bool {
    ModelSpec::from_driver_name(name).is_some()
}
