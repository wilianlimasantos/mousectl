//! Model specifications for OEM `0x1D57` mice (Attack Shark X11/X6/V6 and Delux M800 Mini/1/2).

use crate::driver::DriverCaps;

pub const VID: u16 = 0x1D57;
/// Shared 2.4 GHz 1K wireless dongle used across X11, X6, V6 and Delux M800 Mini.
pub const PID_DONGLE: u16 = 0xFA60;
pub const PID_X11_WIRED: u16 = 0xFA55;
pub const PID_X6_WIRED: u16 = 0xFA61;
pub const PID_V6_WIRED: u16 = 0x2224;
pub const PID_M800_MINI_WIRED: u16 = 0xFA29;
pub const PID_M800_MINI_1_WIRED: u16 = 0xFA2A;
pub const PID_M800_MINI_2_WIRED: u16 = 0xFA2B;

pub const BT_VID: u16 = 0x045E;
pub const BT_PID_X11: u16 = 0x0055;
pub const BT_PID_X6: u16 = 0x0040;
pub const BT_PID_V6: u16 = 0x0224;
pub const BT_PID_M800_MINI: u16 = 0x0029;
pub const BT_PID_M800_MINI_1: u16 = 0x002A;
pub const BT_PID_M800_MINI_2: u16 = 0x002B;

pub const DRIVER_X11: &str = "attackshark-x11";
pub const DRIVER_X6: &str = "attackshark-x6";
pub const DRIVER_V6: &str = "attackshark-v6";
pub const DRIVER_M800_MINI: &str = "delux-m800-mini";
pub const DRIVER_M800_MINI_1: &str = "delux-m800-mini-1";
pub const DRIVER_M800_MINI_2: &str = "delux-m800-mini-2";

pub const MODEL_BYTE_X11: u8 = 0x55;
pub const MODEL_BYTE_X6: u8 = 0x10;
pub const MODEL_BYTE_V6: u8 = 0x24;
pub const MODEL_BYTE_M800_MINI: u8 = 0x29;
pub const MODEL_BYTE_M800_MINI_1: u8 = 0x2A;
pub const MODEL_BYTE_M800_MINI_2: u8 = 0x2B;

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
    DeluxM800Mini,
    DeluxM800Mini1,
    DeluxM800Mini2,
}

impl OemModel {
    pub const ALL: [Self; 6] = [
        Self::X11,
        Self::X6,
        Self::V6,
        Self::DeluxM800Mini,
        Self::DeluxM800Mini1,
        Self::DeluxM800Mini2,
    ];

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::X11 => "X11",
            Self::X6 => "X6",
            Self::V6 => "V6",
            Self::DeluxM800Mini => "M800 Mini",
            Self::DeluxM800Mini1 => "Mini 1",
            Self::DeluxM800Mini2 => "Mini 2",
        }
    }

    pub const fn is_delux(self) -> bool {
        matches!(
            self,
            Self::DeluxM800Mini | Self::DeluxM800Mini1 | Self::DeluxM800Mini2
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DpiEncoding {
    /// PAW3311 table with skipped codes and shared high bitmask (`50..=22000`).
    Paw3311X11,
    /// Linear `dpi / 50 - 1` split across low/high bytes (`50..=max_dpi`).
    Linear50 { max_dpi: u16 },
    /// PAW3311 mixed curve with independent bit6/bit7 masks (`50..=25000`).
    Paw3311V6,
    /// PAW3311 table (`50..=10000` step 50, `10100..=12000` step 100 with `x2`).
    Paw3311Mini1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollingEncoding {
    /// Standard 1K codes: `8 = 125 Hz, 4 = 250 Hz, 2 = 500 Hz, 1 = 1000 Hz`.
    Standard1K,
    /// Dual-nibble: `((hs_index + 1) << 4) | (usb_index + 1)` up to `8000 Hz` on `FA65`.
    DualNibble8K,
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
    pub bt_pid: Option<u16>,
    pub model_byte: u8,
    pub dpi_encoding: DpiEncoding,
    pub dpi_min: u16,
    pub dpi_max: u16,
    /// Byte 49 of report `0x04`.
    pub dpi_report_tail: u8,
    /// X6 mirrors `angle_snap` (byte 3) into byte 6 of report `0x04`.
    pub mirror_angle_snap_byte6: bool,
    /// Delux M800 Mini / Mini 2 put `lod` in byte 3 and `angle_snap` in byte 6 of report `0x04`.
    pub lod_in_byte3: bool,
    /// Carries `motion_sync` in byte 7 of report `0x04`.
    #[allow(dead_code)]
    pub has_motion_sync_byte7: bool,
    pub default_dpi_stages: &'static [u16],
    pub default_dpi_active: u8,
    /// Wire speed nibble is `speed_invert_base - speed` (6 for X11, 9 for X6/V6/Delux).
    pub speed_invert_base: u8,
    pub speed_max: u8,
    /// LED modes that preserve user brightness instead of clamping to `brightness_max`.
    pub brightness_modes: &'static [u8],
    pub brightness_max: u8,
    pub default_sleep_half_min: u8,
    pub default_deep_sleep_min: u8,
    pub default_debounce_ms: u8,
    pub debounce_min_ms: u8,
    pub debounce_max_ms: u8,
    pub debounce_step_ms: u8,
    pub polling_encoding: PollingEncoding,
    pub battery: BatteryEncoding,
    /// X11 has verified readback; X6/V6/Delux fall back to local cache if `GetFeature` does not answer.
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
    battery: true,
    onboard_profiles: false,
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
    battery: true,
    onboard_profiles: false,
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
    battery: true,
    onboard_profiles: false,
};

pub const DELUX_M800_CAPS: DriverCaps = V6_CAPS;

pub const SPEC_X11: ModelSpec = ModelSpec {
    model: OemModel::X11,
    driver_name: DRIVER_X11,
    display_name: "Attack Shark X11",
    wired_pid: PID_X11_WIRED,
    bt_pid: Some(BT_PID_X11),
    model_byte: MODEL_BYTE_X11,
    dpi_encoding: DpiEncoding::Paw3311X11,
    dpi_min: 50,
    dpi_max: 22000,
    dpi_report_tail: 0x02,
    mirror_angle_snap_byte6: false,
    lod_in_byte3: false,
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
    debounce_min_ms: 4,
    debounce_max_ms: 50,
    debounce_step_ms: 2,
    polling_encoding: PollingEncoding::Standard1K,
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
    lod_in_byte3: false,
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
    debounce_min_ms: 4,
    debounce_max_ms: 50,
    debounce_step_ms: 2,
    polling_encoding: PollingEncoding::Standard1K,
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
    lod_in_byte3: false,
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
    debounce_min_ms: 4,
    debounce_max_ms: 50,
    debounce_step_ms: 2,
    polling_encoding: PollingEncoding::Standard1K,
    battery: BatteryEncoding::Percent100 { opcode: 0x41 },
    strict_readback: false,
    caps: V6_CAPS,
};

pub const SPEC_M800_MINI: ModelSpec = ModelSpec {
    model: OemModel::DeluxM800Mini,
    driver_name: DRIVER_M800_MINI,
    display_name: "Delux M800 Mini",
    wired_pid: PID_M800_MINI_WIRED,
    bt_pid: Some(BT_PID_M800_MINI),
    model_byte: MODEL_BYTE_M800_MINI,
    dpi_encoding: DpiEncoding::Linear50 { max_dpi: 26000 },
    dpi_min: 50,
    dpi_max: 26000,
    dpi_report_tail: 0x03,
    mirror_angle_snap_byte6: false,
    lod_in_byte3: true,
    has_motion_sync_byte7: true,
    default_dpi_stages: &[800, 1200, 1600, 3200, 5600, 26000],
    default_dpi_active: 1,
    speed_invert_base: 9,
    speed_max: 8,
    brightness_modes: &[1, 9],
    brightness_max: 8,
    default_sleep_half_min: 1,
    default_deep_sleep_min: 10,
    default_debounce_ms: 8,
    debounce_min_ms: 1,
    debounce_max_ms: 50,
    debounce_step_ms: 1,
    polling_encoding: PollingEncoding::DualNibble8K,
    battery: BatteryEncoding::Percent100 { opcode: 0x40 },
    strict_readback: false,
    caps: DELUX_M800_CAPS,
};

pub const SPEC_M800_MINI_1: ModelSpec = ModelSpec {
    model: OemModel::DeluxM800Mini1,
    driver_name: DRIVER_M800_MINI_1,
    display_name: "Delux M800 Mini 1",
    wired_pid: PID_M800_MINI_1_WIRED,
    bt_pid: Some(BT_PID_M800_MINI_1),
    model_byte: MODEL_BYTE_M800_MINI_1,
    dpi_encoding: DpiEncoding::Paw3311Mini1,
    dpi_min: 50,
    dpi_max: 12000,
    dpi_report_tail: 0x02,
    mirror_angle_snap_byte6: false,
    lod_in_byte3: false,
    has_motion_sync_byte7: false,
    default_dpi_stages: &[800, 1600, 2400, 3200, 6400, 12000],
    default_dpi_active: 1,
    speed_invert_base: 9,
    speed_max: 8,
    brightness_modes: &[1, 9],
    brightness_max: 8,
    default_sleep_half_min: 1,
    default_deep_sleep_min: 10,
    default_debounce_ms: 8,
    debounce_min_ms: 1,
    debounce_max_ms: 50,
    debounce_step_ms: 1,
    polling_encoding: PollingEncoding::Standard1K,
    battery: BatteryEncoding::Percent100 { opcode: 0x40 },
    strict_readback: false,
    caps: DELUX_M800_CAPS,
};

pub const SPEC_M800_MINI_2: ModelSpec = ModelSpec {
    model: OemModel::DeluxM800Mini2,
    driver_name: DRIVER_M800_MINI_2,
    display_name: "Delux M800 Mini 2",
    wired_pid: PID_M800_MINI_2_WIRED,
    bt_pid: Some(BT_PID_M800_MINI_2),
    model_byte: MODEL_BYTE_M800_MINI_2,
    dpi_encoding: DpiEncoding::Linear50 { max_dpi: 26000 },
    dpi_min: 50,
    dpi_max: 26000,
    dpi_report_tail: 0x02,
    mirror_angle_snap_byte6: false,
    lod_in_byte3: true,
    has_motion_sync_byte7: true,
    default_dpi_stages: &[800, 1200, 1600, 3200, 5600, 26000],
    default_dpi_active: 1,
    speed_invert_base: 9,
    speed_max: 8,
    brightness_modes: &[1, 9],
    brightness_max: 8,
    default_sleep_half_min: 1,
    default_deep_sleep_min: 10,
    default_debounce_ms: 8,
    debounce_min_ms: 1,
    debounce_max_ms: 50,
    debounce_step_ms: 1,
    polling_encoding: PollingEncoding::DualNibble8K,
    battery: BatteryEncoding::Percent100 { opcode: 0x40 },
    strict_readback: false,
    caps: DELUX_M800_CAPS,
};

pub const ALL_SPECS: [&ModelSpec; 6] = [
    &SPEC_X11,
    &SPEC_X6,
    &SPEC_V6,
    &SPEC_M800_MINI,
    &SPEC_M800_MINI_1,
    &SPEC_M800_MINI_2,
];

impl ModelSpec {
    pub const fn for_model(model: OemModel) -> &'static Self {
        match model {
            OemModel::X11 => &SPEC_X11,
            OemModel::X6 => &SPEC_X6,
            OemModel::V6 => &SPEC_V6,
            OemModel::DeluxM800Mini => &SPEC_M800_MINI,
            OemModel::DeluxM800Mini1 => &SPEC_M800_MINI_1,
            OemModel::DeluxM800Mini2 => &SPEC_M800_MINI_2,
        }
    }

    pub fn from_wired_pid(pid: u16) -> Option<&'static Self> {
        ALL_SPECS.into_iter().find(|s| s.wired_pid == pid)
    }

    pub fn from_bt_pid(pid: u16) -> Option<&'static Self> {
        ALL_SPECS.into_iter().find(|s| s.bt_pid == Some(pid))
    }

    pub fn from_model_byte(byte: u8) -> Option<&'static Self> {
        ALL_SPECS.into_iter().find(|s| s.model_byte == byte)
    }

    pub fn from_driver_name(name: &str) -> Option<&'static Self> {
        ALL_SPECS.into_iter().find(|s| s.driver_name == name)
    }

    pub fn from_product_string(product: &str) -> Option<&'static Self> {
        let up = product.to_ascii_uppercase();
        if up.contains("MINI 2") || up.contains("MINI2") || up.contains("M800-2") {
            Some(&SPEC_M800_MINI_2)
        } else if up.contains("MINI 1") || up.contains("MINI1") || up.contains("M800-1") {
            Some(&SPEC_M800_MINI_1)
        } else if up.contains("M800") || contains_model_token(&up, "DELUX") {
            Some(&SPEC_M800_MINI)
        } else if contains_model_token(&up, "X6") {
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

pub fn is_delux_driver(name: &str) -> bool {
    ModelSpec::from_driver_name(name).is_some_and(|s| s.model.is_delux())
}
