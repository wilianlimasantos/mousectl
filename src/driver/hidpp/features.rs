use crate::driver::hidpp::{crc16_ccitt, FeatureDescriptor, HidppTransport};
use crate::driver::DriverCaps;
use crate::error::{MouseError, Result};

/// Well-known HID++ 2.0 feature IDs verified from `logi_nethidppio.dll` and HID++ 2.0 specs.
#[allow(dead_code)]
pub const FEAT_IROOT: u16 = 0x0000;
pub const FEAT_DEVICE_INFO: u16 = 0x0003;
pub const FEAT_DEVICE_NAME: u16 = 0x0005;
pub const FEAT_BATTERY_STATUS: u16 = 0x1000;
pub const FEAT_UNIFIED_BATTERY: u16 = 0x1004;
pub const FEAT_ADJUSTABLE_DPI: u16 = 0x2201;
pub const FEAT_EXTENDED_ADJUSTABLE_DPI: u16 = 0x2202;
pub const FEAT_REPORT_RATE: u16 = 0x8060;
pub const FEAT_REPORT_RATE_EXT: u16 = 0x8061;
pub const FEAT_COLOR_LED_EFFECTS: u16 = 0x8070;
pub const FEAT_RGB_EFFECTS: u16 = 0x8071;
pub const FEAT_RGB_ZONES: u16 = 0x8081;
pub const FEAT_ONBOARD_PROFILES: u16 = 0x8100;

/// Onboard memory mode (`ONBOARD_MODE` enum in `logi_nethidppio.dll`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum OnboardMode {
    Onboard = 1,
    Host = 2,
}

impl OnboardMode {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::Onboard),
            2 => Ok(Self::Host),
            other => Err(MouseError::Protocol(format!(
                "Invalid onboard mode value from device: {other}"
            ))),
        }
    }
}

/// Hardware onboard profiles descriptor (`feature_8100::get_onboard_profiles_info`, func 0).
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct OnboardProfilesInfo {
    pub memory_model: u8,
    pub profile_format: u8,
    pub macro_format: u8,
    pub profile_count: u8,
    pub profile_count_oob: u8,
    pub button_count: u8,
    pub sector_count: u8,
    pub sector_size: u16,
    pub mechanical_layout: u8,
    pub device_connection: u8,
}

/// Device & firmware identity returned by `0x0003` (`DeviceInformation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidppDeviceInfo {
    pub entity_count: u8,
    pub unit_id: [u8; 4],
    pub transport_mask: u16,
    pub model_id: [u8; 6],
    pub firmware_version: Option<String>,
}

/// Battery status decoded from `0x1000` (`BatteryLevelStatus`) or `0x1004` (`UnifiedBattery`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HidppBattery {
    pub percent: u8,
    pub charging: bool,
    pub status_label: &'static str,
}

/// Sensor DPI limits and step reported dynamically by `0x2201` / `0x2202`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpiCapabilities {
    pub min: u16,
    pub max: u16,
    pub step: u16,
}

/// Runtime catalog of HID++ 2.0 features supported by the connected Logitech device.
#[derive(Debug, Clone, Default)]
pub struct FeatureCatalog {
    pub device_info: Option<FeatureDescriptor>,
    pub device_name: Option<FeatureDescriptor>,
    pub battery_status: Option<FeatureDescriptor>,
    pub unified_battery: Option<FeatureDescriptor>,
    pub adjustable_dpi: Option<FeatureDescriptor>,
    pub extended_dpi: Option<FeatureDescriptor>,
    pub report_rate: Option<FeatureDescriptor>,
    pub report_rate_ext: Option<FeatureDescriptor>,
    pub color_led_effects: Option<FeatureDescriptor>,
    pub rgb_effects: Option<FeatureDescriptor>,
    pub rgb_zones: Option<FeatureDescriptor>,
    pub onboard_profiles: Option<FeatureDescriptor>,
}

impl FeatureCatalog {
    /// Query `IRoot` (`0x0000`) to discover all known Logitech HID++ 2.0 features on this device.
    pub fn discover(t: &mut HidppTransport) -> Result<Self> {
        Ok(Self {
            device_info: t.find_feature(FEAT_DEVICE_INFO)?,
            device_name: t.find_feature(FEAT_DEVICE_NAME)?,
            battery_status: t.find_feature(FEAT_BATTERY_STATUS)?,
            unified_battery: t.find_feature(FEAT_UNIFIED_BATTERY)?,
            adjustable_dpi: t.find_feature(FEAT_ADJUSTABLE_DPI)?,
            extended_dpi: t.find_feature(FEAT_EXTENDED_ADJUSTABLE_DPI)?,
            report_rate: t.find_feature(FEAT_REPORT_RATE)?,
            report_rate_ext: t.find_feature(FEAT_REPORT_RATE_EXT)?,
            color_led_effects: t.find_feature(FEAT_COLOR_LED_EFFECTS)?,
            rgb_effects: t.find_feature(FEAT_RGB_EFFECTS)?,
            rgb_zones: t.find_feature(FEAT_RGB_ZONES)?,
            onboard_profiles: t.find_feature(FEAT_ONBOARD_PROFILES)?,
        })
    }

    pub fn has_rgb(&self) -> bool {
        self.color_led_effects.is_some()
            || self.rgb_effects.is_some()
            || self.rgb_zones.is_some()
    }

    pub fn has_three_zone(&self) -> bool {
        self.rgb_zones.is_some()
    }

    pub fn has_battery(&self) -> bool {
        self.unified_battery.is_some() || self.battery_status.is_some()
    }

    pub fn has_onboard_profiles(&self) -> bool {
        self.onboard_profiles.is_some()
    }

    /// Translate discovered HID++ 2.0 features + onboard metadata into GUI/driver capabilities.
    pub fn to_driver_caps(
        &self,
        ob_info: Option<&OnboardProfilesInfo>,
        dpi_step: u16,
    ) -> DriverCaps {
        let has_rgb = self.has_rgb();
        let has_three_zone = self.has_three_zone();
        let has_ob = self.has_onboard_profiles();
        let button_count = ob_info
            .map(|o| usize::from(o.button_count).clamp(1, 12))
            .unwrap_or(6);

        DriverCaps {
            three_zone: has_three_zone,
            free_rgb_color: has_rgb,
            rgb_preview: has_rgb,
            idle_rgb: has_rgb && ob_info.is_none_or(|o| o.profile_format >= 4),
            g_shift: has_ob,
            dpi_shift: has_ob,
            dpi_stage_count: if has_ob { 5 } else { 1 },
            dpi_step: dpi_step.max(1),
            button_count,
            plain_buttons_only: false,
            native_led_modes: &[],
            native_speed_max: 0,
            native_brightness_max: 0,
            battery: self.has_battery(),
            onboard_profiles: has_ob,
        }
    }

    /// Return `(label, index, version)` tuples for every discovered feature.
    pub fn summary_entries(&self) -> Vec<(&'static str, FeatureDescriptor)> {
        let mut out = Vec::new();
        for (label, feat) in [
            ("0x0003 DeviceInfo", self.device_info),
            ("0x0005 DeviceName", self.device_name),
            ("0x1000 BatteryStatus", self.battery_status),
            ("0x1004 UnifiedBattery", self.unified_battery),
            ("0x2201 AdjustableDPI", self.adjustable_dpi),
            ("0x2202 ExtendedDPI", self.extended_dpi),
            ("0x8060 ReportRate", self.report_rate),
            ("0x8061 ReportRateExtended", self.report_rate_ext),
            ("0x8070 ColorLEDEffects", self.color_led_effects),
            ("0x8071 RGBEffects", self.rgb_effects),
            ("0x8081 RGBZones", self.rgb_zones),
            ("0x8100 OnboardProfiles", self.onboard_profiles),
        ] {
            if let Some(d) = feat {
                out.push((label, d));
            }
        }
        out
    }
}

/// Parse `0x0003::getDeviceInfo` (`func 0`) payload.
pub fn parse_f0003_device_info(resp: &[u8]) -> Result<HidppDeviceInfo> {
    if resp.len() < 7 {
        return Err(MouseError::Protocol(
            "Short 0x0003 getDeviceInfo response".into(),
        ));
    }
    let mut unit_id = [0u8; 4];
    unit_id.copy_from_slice(&resp[1..5]);
    let transport_mask = u16::from_be_bytes([resp[5], resp[6]]);
    let mut model_id = [0u8; 6];
    if resp.len() >= 13 {
        model_id.copy_from_slice(&resp[7..13]);
    }
    Ok(HidppDeviceInfo {
        entity_count: resp[0],
        unit_id,
        transport_mask,
        model_id,
        firmware_version: None,
    })
}

/// Parse `0x0003::getFwInfo` (`func 1`) payload into `(entity_type, version_string)`.
pub fn parse_f0003_fw_entity(resp: &[u8]) -> Option<(u8, String)> {
    if resp.len() < 8 {
        return None;
    }
    let entity_type = resp[0] & 0x0F;
    let prefix: String = resp[1..4]
        .iter()
        .copied()
        .filter(|b| b.is_ascii_graphic())
        .map(char::from)
        .collect();
    let major = resp[4];
    let minor = resp[5];
    let build = u16::from_be_bytes([resp[6], resp[7]]);
    let formatted = if prefix.is_empty() {
        format!("{major:02X}.{minor:02X}.{build:04X}")
    } else {
        format!("{prefix} {major:02X}.{minor:02X}_B{build:04X}")
    };
    Some((entity_type, formatted))
}

/// Query `0x0003` (`DeviceInformation`): entity count, unit ID, model ID, and main FW version.
pub fn f0003_get_device_info(t: &mut HidppTransport) -> Result<Option<HidppDeviceInfo>> {
    let Some(feat) = t.find_feature(FEAT_DEVICE_INFO)? else {
        return Ok(None);
    };
    let resp = t.request(feat.index, 0x00, &[], false)?;
    let mut info = parse_f0003_device_info(&resp)?;
    for entity_idx in 0..info.entity_count.min(8) {
        if let Ok(fw_resp) = t.request(feat.index, 0x01, &[entity_idx], false) {
            if let Some((etype, ver)) = parse_f0003_fw_entity(&fw_resp) {
                if etype == 0 {
                    info.firmware_version = Some(ver);
                    break;
                } else if info.firmware_version.is_none() {
                    info.firmware_version = Some(ver);
                }
            }
        }
    }
    Ok(Some(info))
}

/// Device name via `0x0005` (`feature_0005.get_device_name`).
pub fn get_device_name(t: &mut HidppTransport) -> Result<Option<String>> {
    let Some(feat) = t.find_feature(FEAT_DEVICE_NAME)? else {
        return Ok(None);
    };
    let len_resp = t.request(feat.index, 0x00, &[], false)?;
    let total_len = len_resp.first().copied().unwrap_or(0) as usize;
    if total_len == 0 {
        return Ok(None);
    }
    let mut name_bytes = Vec::with_capacity(total_len);
    while name_bytes.len() < total_len {
        let offset = name_bytes.len() as u8;
        let chunk = t.request(feat.index, 0x01, &[offset], false)?;
        let take = (total_len - name_bytes.len()).min(chunk.len());
        if take == 0 {
            break;
        }
        name_bytes.extend_from_slice(&chunk[..take]);
    }
    let s = String::from_utf8_lossy(&name_bytes)
        .trim_end_matches('\0')
        .to_string();
    Ok(Some(s))
}

/// Device type via `0x0005` (`getDeviceType`, `func 2`).
pub fn get_device_type(t: &mut HidppTransport) -> Result<Option<u8>> {
    let Some(feat) = t.find_feature(FEAT_DEVICE_NAME)? else {
        return Ok(None);
    };
    let resp = t.request(feat.index, 0x02, &[], false)?;
    Ok(resp.first().copied())
}

/// Parse `0x1000` (`BatteryLevelStatus::GetBatteryLevelStatus`) response.
pub fn parse_f1000_battery(resp: &[u8]) -> Result<HidppBattery> {
    if resp.len() < 3 {
        return Err(MouseError::Protocol(
            "Short 0x1000 GetBatteryLevelStatus response".into(),
        ));
    }
    let percent = resp[0].min(100);
    let status = resp[2];
    let charging = matches!(status, 1 | 2 | 4);
    let status_label = match status {
        0 => "Descarregando",
        1 => "Carregando",
        2 => "Carga final",
        3 => "Carga completa",
        4 => "Carga lenta",
        5..=7 => "Erro de bateria",
        _ => "Desconhecido",
    };
    Ok(HidppBattery {
        percent,
        charging,
        status_label,
    })
}

/// Parse `0x1004` (`UnifiedBattery::get_status`) response.
pub fn parse_f1004_battery(resp: &[u8]) -> Result<HidppBattery> {
    if resp.len() < 3 {
        return Err(MouseError::Protocol(
            "Short 0x1004 UnifiedBattery get_status response".into(),
        ));
    }
    let mut percent = resp[0].min(100);
    if percent == 0 {
        let level_mask = resp[1];
        if (level_mask & 0x08) != 0 {
            percent = 100;
        } else if (level_mask & 0x04) != 0 {
            percent = 50;
        } else if (level_mask & 0x02) != 0 {
            percent = 20;
        }
    }
    let status = resp[2];
    let charging = matches!(status, 1 | 2);
    let status_label = match status {
        0 => "Descarregando",
        1 => "Carregando",
        2 => "Carga lenta",
        3 => "Carga completa",
        4 => "Erro de carga",
        _ => "Desconhecido",
    };
    Ok(HidppBattery {
        percent,
        charging,
        status_label,
    })
}

/// Query battery via `0x1000` (`BatteryLevelStatus`, `func 0`).
pub fn f1000_get_battery_status(t: &mut HidppTransport) -> Result<HidppBattery> {
    let feat = t.require_feature(FEAT_BATTERY_STATUS)?;
    let resp = t.request(feat.index, 0x00, &[], false)?;
    parse_f1000_battery(&resp)
}

/// Query battery via `0x1004` (`UnifiedBattery`, `func 1`).
pub fn f1004_get_unified_battery(t: &mut HidppTransport) -> Result<HidppBattery> {
    let feat = t.require_feature(FEAT_UNIFIED_BATTERY)?;
    let resp = t.request(feat.index, 0x01, &[], false)?;
    parse_f1004_battery(&resp)
}

/// Read battery using whichever HID++ 2.0 battery feature (`0x1004` or `0x1000`) is available.
pub fn read_hidpp_battery(t: &mut HidppTransport) -> Result<Option<HidppBattery>> {
    if t.find_feature(FEAT_UNIFIED_BATTERY)?.is_some() {
        return Ok(Some(f1004_get_unified_battery(t)?));
    }
    if t.find_feature(FEAT_BATTERY_STATUS)?.is_some() {
        return Ok(Some(f1000_get_battery_status(t)?));
    }
    Ok(None)
}

/// Parse `0x2201::getSensorDpiList` (`func 1`) response (`resp[0] = sensor_idx`, followed by
/// big-endian `u16` DPI values and optional `0xE000 + step` marker, terminated by `0x0000`).
pub fn parse_f2201_dpi_list(resp: &[u8]) -> Option<DpiCapabilities> {
    if resp.len() < 3 {
        return None;
    }
    let mut dpis = Vec::new();
    let mut step = None;
    for chunk in resp[1..].chunks_exact(2) {
        let val = u16::from_be_bytes([chunk[0], chunk[1]]);
        if val == 0 {
            break;
        }
        if val >= 0xE000 {
            let s = val - 0xE000;
            if s > 0 {
                step = Some(s);
            }
        } else {
            dpis.push(val);
        }
    }
    if dpis.is_empty() {
        return None;
    }
    dpis.sort_unstable();
    dpis.dedup();
    let min = *dpis.first()?;
    let max = *dpis.last()?;
    let resolved_step = step.unwrap_or_else(|| {
        dpis.windows(2)
            .map(|w| w[1] - w[0])
            .filter(|&d| d > 0)
            .min()
            .unwrap_or(50)
    });
    Some(DpiCapabilities {
        min,
        max,
        step: resolved_step.max(1),
    })
}

/// Feature `0x2201` (`AdjustableDPI`): query sensor min/max/step (`func 1`).
pub fn f2201_get_sensor_dpi_list(
    t: &mut HidppTransport,
    sensor_idx: u8,
) -> Result<Option<DpiCapabilities>> {
    let Some(feat) = t.find_feature(FEAT_ADJUSTABLE_DPI)? else {
        return Ok(None);
    };
    let resp = t.request(feat.index, 0x01, &[sensor_idx], false)?;
    Ok(parse_f2201_dpi_list(&resp))
}

/// Feature `0x2202` (`ExtendedAdjustableDPI`): query sensor min/max/step (`func 1`).
pub fn f2202_get_sensor_dpi_range(
    t: &mut HidppTransport,
    sensor_idx: u8,
) -> Result<Option<DpiCapabilities>> {
    let Some(feat) = t.find_feature(FEAT_EXTENDED_ADJUSTABLE_DPI)? else {
        return Ok(None);
    };
    let resp = t.request(feat.index, 0x01, &[sensor_idx], false)?;
    if let Some(parsed) = parse_f2201_dpi_list(&resp) {
        return Ok(Some(parsed));
    }
    if resp.len() >= 7 {
        let min = u16::from_be_bytes([resp[1], resp[2]]);
        let max = u16::from_be_bytes([resp[3], resp[4]]);
        let step = u16::from_be_bytes([resp[5], resp[6]]);
        if min > 0 && max >= min && step > 0 {
            return Ok(Some(DpiCapabilities { min, max, step }));
        }
    }
    Ok(Some(DpiCapabilities {
        min: 100,
        max: 32000,
        step: 50,
    }))
}

/// Feature `0x2202` (`ExtendedAdjustableDPI`): get current sensor X DPI (`func 5`).
pub fn f2202_get_sensor_dpi(t: &mut HidppTransport, sensor_idx: u8) -> Result<u16> {
    let feat = t.require_feature(FEAT_EXTENDED_ADJUSTABLE_DPI)?;
    let resp = t.request(feat.index, 0x05, &[sensor_idx], false)?;
    if resp.len() < 3 {
        return Err(MouseError::Protocol(
            "Short 0x2202 getSensorDpi response".into(),
        ));
    }
    Ok(u16::from_be_bytes([resp[1], resp[2]]))
}

/// Feature `0x2202` (`ExtendedAdjustableDPI`): set live sensor DPI (`func 6`).
pub fn f2202_set_sensor_dpi(t: &mut HidppTransport, sensor_idx: u8, dpi: u16) -> Result<()> {
    let feat = t.require_feature(FEAT_EXTENDED_ADJUSTABLE_DPI)?;
    let [hi, lo] = dpi.to_be_bytes();
    t.request(feat.index, 0x06, &[sensor_idx, hi, lo, hi, lo, 0x00], true)?;
    Ok(())
}

/// Feature `0x2201` (`AdjustableDPI`): get current & default sensor DPI (`func 2`).
/// Verified in `feature_2201__get_sensor_dpi` (`0x180121880`).
pub fn f2201_get_sensor_dpi(t: &mut HidppTransport, sensor_idx: u8) -> Result<(u16, u16)> {
    let feat = t.require_feature(FEAT_ADJUSTABLE_DPI)?;
    let resp = t.request(feat.index, 0x02, &[sensor_idx], false)?;
    if resp.len() < 5 {
        return Err(MouseError::Protocol("Short 0x2201 getSensorDpi response".into()));
    }
    let current = u16::from_be_bytes([resp[1], resp[2]]);
    let default = u16::from_be_bytes([resp[3], resp[4]]);
    Ok((current, default))
}

/// Feature `0x2201` (`AdjustableDPI`): set live sensor DPI (`func 3`).
/// Verified in `feature_2201__set_sensor_dpi` (`0x1801220f0`):
/// params = `[sensor_idx, dpi_hi, dpi_lo, level]` (4 bytes -> Long report `0x11`).
pub fn f2201_set_sensor_dpi(
    t: &mut HidppTransport,
    sensor_idx: u8,
    dpi: u16,
    level: u8,
) -> Result<()> {
    let feat = t.require_feature(FEAT_ADJUSTABLE_DPI)?;
    let [hi, lo] = dpi.to_be_bytes();
    t.request(feat.index, 0x03, &[sensor_idx, hi, lo, level], true)?;
    Ok(())
}

/// Parse `0x8060::getReportRateList` (`func 0`) bitmask into ascending Hz values.
/// Bit 0 = 1 ms (1000 Hz), bit 1 = 2 ms (500 Hz), bit 3 = 4 ms (250 Hz), bit 7 = 8 ms (125 Hz).
pub fn parse_f8060_rate_mask(mask: u8) -> Vec<u16> {
    let mut rates = Vec::new();
    for (bit, hz) in [(7, 125), (3, 250), (1, 500), (0, 1000)] {
        if (mask & (1 << bit)) != 0 {
            rates.push(hz);
        }
    }
    rates
}

/// Parse `0x8061::getReportRateList` (`func 0`) bitmask (bits `0..=6` -> `125..=8000 Hz`).
pub fn parse_f8061_rate_mask(mask: u16) -> Vec<u16> {
    const TABLE: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
    let mut rates = Vec::new();
    for (bit, &hz) in TABLE.iter().enumerate() {
        if (mask & (1u16 << bit)) != 0 {
            rates.push(hz);
        }
    }
    rates
}

/// Query supported polling rates via `0x8060` (`func 0`).
pub fn f8060_get_report_rate_list(t: &mut HidppTransport) -> Result<Vec<u16>> {
    let Some(feat) = t.find_feature(FEAT_REPORT_RATE)? else {
        return Ok(Vec::new());
    };
    let resp = t.request(feat.index, 0x00, &[], false)?;
    Ok(resp
        .first()
        .copied()
        .map(parse_f8060_rate_mask)
        .unwrap_or_default())
}

/// Query supported polling rates via `0x8061` (`func 0`).
pub fn f8061_get_report_rate_list(t: &mut HidppTransport) -> Result<Vec<u16>> {
    let Some(feat) = t.find_feature(FEAT_REPORT_RATE_EXT)? else {
        return Ok(Vec::new());
    };
    let resp = t.request(feat.index, 0x00, &[], false)?;
    let mask = if resp.len() >= 2 {
        let be = u16::from_be_bytes([resp[0], resp[1]]);
        if (be & 0x007F) != 0 {
            be
        } else {
            u16::from(resp[0])
        }
    } else {
        u16::from(resp.first().copied().unwrap_or(0))
    };
    Ok(parse_f8061_rate_mask(mask))
}

/// Feature `0x8061` (`ExtendedAdjustableReportRate`): set report rate (`func 2`).
/// Index `0..=6` maps to `125, 250, 500, 1000, 2000, 4000, 8000 Hz`.
pub fn f8061_set_report_rate_hz(t: &mut HidppTransport, hz: u16) -> Result<bool> {
    let Some(feat) = t.find_feature(FEAT_REPORT_RATE_EXT)? else {
        return Ok(false);
    };
    let idx: u8 = match hz {
        125 => 0,
        250 => 1,
        500 => 2,
        1000 => 3,
        2000 => 4,
        4000 => 5,
        8000 => 6,
        _ => {
            return Err(MouseError::InvalidArgument(format!(
                "Unsupported 0x8061 polling rate {hz} Hz"
            )));
        }
    };
    t.request(feat.index, 0x02, &[idx], false)?;
    Ok(true)
}

/// Feature `0x8060` (`ReportRate`, legacy live report rate): set report rate in ms (`func 2`).
/// 1 = 1000Hz, 2 = 500Hz, 4 = 250Hz, 8 = 125Hz.
pub fn f8060_set_report_rate_ms(t: &mut HidppTransport, rate_ms: u8) -> Result<bool> {
    let Some(feat) = t.find_feature(FEAT_REPORT_RATE)? else {
        return Ok(false);
    };
    t.request(feat.index, 0x02, &[rate_ms], false)?;
    Ok(true)
}

/// Feature `0x8070` (`ColorLEDEffects`, G203 Prodigy `0xc084`): set zone effect (`func 3`).
/// Verified in `feature_8070__set_zone_effect` (`0x1800c0d60`):
/// 16-byte buffer on `0x11`: `[zone_idx, effect_id, data[0..10], persist_flag, 0, 0, 0]`.
pub fn f8070_set_zone_effect(
    t: &mut HidppTransport,
    zone_idx: u8,
    effect_11b: &[u8; 11],
    persist_nv: bool,
) -> Result<()> {
    let feat = t.require_feature(FEAT_COLOR_LED_EFFECTS)?;
    let mut params = [0u8; 16];
    params[0] = zone_idx;
    params[1] = effect_11b[0];
    params[2..12].copy_from_slice(&effect_11b[1..11]);
    params[12] = u8::from(persist_nv);
    t.request(feat.index, 0x03, &params, true)?;
    Ok(())
}

/// Feature `0x8071` (`RGBEffects`, G203 LIGHTSYNC `0xc092`): get device info (`func 0`).
/// Verified in `feature_8071__get_device_info` (`0x1800cc1f0`): params `[0xFF, 0xFF, 0x00]`.
pub fn f8071_get_device_info(t: &mut HidppTransport) -> Result<(u8, u8)> {
    let feat = t.require_feature(FEAT_RGB_EFFECTS)?;
    let resp = t.request(feat.index, 0x00, &[0xFF, 0xFF, 0x00], false).map_err(|e| {
        eprintln!("[mousectl][diag] 0x8071 func 0x00 (get_device_info) falhou: {e}");
        e
    })?;
    let cluster_count = resp.get(2).copied().unwrap_or(1).max(1);
    let multi_cluster_effect_count = resp.get(3).copied().unwrap_or(0);
    Ok((cluster_count, multi_cluster_effect_count))
}

/// Feature `0x8071` (`RGBEffects`): check if a given `effect_id` is listed as a multi-cluster effect.
/// Mirrors `HIDProfile.SetLightingFlag` (`RVA=0xa19c` in `OnboardMemoryManager.exe`).
pub fn f8071_is_multi_cluster_effect(t: &mut HidppTransport, effect_id: u8) -> Result<bool> {
    let Some(feat) = t.find_feature(FEAT_RGB_EFFECTS)? else {
        return Ok(false);
    };
    let (_, multi_count) = f8071_get_device_info(t)?;
    for slot in 0..multi_count {
        // `feature_8071__get_effect_info` (`0x1800cc4c0`): `[cluster_idx=0xFF, slot, 0, 0, 0]`
        let resp = t.request(feat.index, 0x00, &[0xFF, slot, 0x00, 0x00, 0x00], true)?;
        if resp.get(2).copied() == Some(effect_id) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Feature `0x8071` (`RGBEffects`, G203 LIGHTSYNC `0xc092`): set RGB cluster effect (`func 1`).
/// Verified in `feature_8071__set_rgb_cluster_effect` (`0x1800ce860` line 1071):
/// 13 bytes on `0x11`: `[cluster_idx, effect_id, data[0..10], (power_mode << 2) | persistence]`,
/// where `persistence = 0x01` (`VOLATILE`) for live RAM preview or `0x03` (`VOLATILE_AND_NON_VOLATILE`).
pub fn f8071_set_rgb_cluster_effect(
    t: &mut HidppTransport,
    cluster_idx: u8,
    effect_11b: &[u8; 11],
    power_mode: u8,
    nv_persist: bool,
) -> Result<()> {
    let feat = t.require_feature(FEAT_RGB_EFFECTS)?;
    let mut params = [0u8; 13];
    params[0] = cluster_idx;
    params[1] = effect_11b[0];
    params[2..12].copy_from_slice(&effect_11b[1..11]);
    let persistence = if nv_persist { 0x03 } else { 0x01 };
    params[12] = ((power_mode & 0x03) << 2) | persistence;
    if let Err(e) = t.request(feat.index, 0x01, &params, true) {
        eprintln!(
            "[mousectl][diag] 0x8071 func 0x01 (set_rgb_cluster_effect cluster={cluster_idx:#04x}, effect={:#04x}, flags={:#04x}) falhou: {e}",
            effect_11b[0], params[12]
        );
        return Err(e);
    }
    Ok(())
}

/// Feature `0x8071`: query RGB cluster count (`func 0`: `[0xFF, 0xFF, 0x00]`, count in `resp[2]`).
/// Verified in `feature_8071__get_device_info` (`0x1800cc1f0`).
pub fn f8071_get_cluster_count(t: &mut HidppTransport) -> Result<u8> {
    let (cluster_count, _) = f8071_get_device_info(t)?;
    Ok(cluster_count)
}

/// `0x8071` `SW_CONTROL_FLAGS` verified in `logi_nethidppio.dll`:
/// - `0x00`: Firmware control of RGB clusters and power modes
/// - `0x01`: `ENABLE_SW_CONTROL_OF_ALL_RGB_CLUSTERS`
/// - `0x02`: `ENABLE_SW_CONTROL_OF_POWER_MODES`
/// - `0x03`: Both clusters + power modes (prevents firmware idle/power-save from overwriting `0x8081`)
pub const SW_CTRL_FW: u8 = 0x00;
pub const SW_CTRL_CLUSTERS: u8 = 0x01;
pub const SW_CTRL_POWER_MODES: u8 = 0x02;
pub const SW_CTRL_ALL: u8 = SW_CTRL_CLUSTERS | SW_CTRL_POWER_MODES;

/// Feature `0x8071`: set explicit SW control bitmask (`func 5`: `[action=SET(1), sw_flags, 0x00]`).
/// Verified in `feature_8071__manage_sw_control` (`0x1800cde30`).
pub fn f8071_set_sw_control_flags(t: &mut HidppTransport, sw_flags: u8) -> Result<()> {
    let feat = t.require_feature(FEAT_RGB_EFFECTS)?;
    if let Err(e) = t.request(feat.index, 0x05, &[0x01, sw_flags, 0x00], false) {
        if sw_flags == SW_CTRL_ALL {
            // Fallback to cluster-only SW control if a device rejects power-mode flag `0x02`.
            if let Err(e2) = t.request(feat.index, 0x05, &[0x01, SW_CTRL_CLUSTERS, 0x00], false) {
                eprintln!(
                    "[mousectl][diag] 0x8071 func 0x05 (manage_sw_control flags={sw_flags:#04x}) falhou: {e} / fallback 0x01: {e2}"
                );
                return Err(e2);
            }
            return Ok(());
        }
        eprintln!(
            "[mousectl][diag] 0x8071 func 0x05 (manage_sw_control flags={sw_flags:#04x}) falhou: {e}"
        );
        return Err(e);
    }
    Ok(())
}

/// Feature `0x8071`: read current SW control bitmask (`func 5`: `[action=GET(0), 0x00, 0x00]`).
pub fn f8071_get_sw_control(t: &mut HidppTransport) -> Result<u8> {
    let feat = t.require_feature(FEAT_RGB_EFFECTS)?;
    let resp = t.request(feat.index, 0x05, &[0x00, 0x00, 0x00], false)?;
    Ok(resp.get(1).copied().unwrap_or(0))
}

/// Feature `0x8071`: enable (`SW_CTRL_ALL = 0x03`, fallback `0x01`) or disable (`0x00`) SW lighting control.
pub fn f8071_set_sw_control(t: &mut HidppTransport, enabled: bool) -> Result<()> {
    let sw_flags = if enabled { SW_CTRL_ALL } else { SW_CTRL_FW };
    f8071_set_sw_control_flags(t, sw_flags)
}

/// Feature `0x8081` (`PerKeyLightingV2` / `RGBZones`): set up to 5 consecutive LED zones (`func 2`).
/// Verified in `feature_8081__set_consecutive_rgb_zones` (`0x1800d7a30`).
pub fn f8081_set_consecutive_rgb_zones(
    t: &mut HidppTransport,
    start_zone: u8,
    colors: &[crate::driver::RgbColor],
) -> Result<()> {
    let feat = t.require_feature(FEAT_RGB_ZONES)?;
    let count = colors.len().min(5);
    let mut params = Vec::with_capacity(1 + count * 3);
    params.push(start_zone);
    for c in &colors[..count] {
        params.push(c.r);
        params.push(c.g);
        params.push(c.b);
    }
    if let Err(e) = t.request(feat.index, 0x02, &params, true) {
        eprintln!(
            "[mousectl][diag] 0x8081 func 0x02 (set_consecutive_rgb_zones start={start_zone}, count={count}) falhou: {e}"
        );
        return Err(e);
    }
    Ok(())
}

/// Feature `0x8081`: commit/latch RGB zone frame (`func 7`: `[commit, count_hi, count_lo, dur_hi, dur_lo]`).
/// Verified in `feature_8081__frame_end` (`0x1800d66c0`).
/// Byte 0 MUST be `0x01` (`true`) to latch the frame onto the physical LEDs immediately.
pub fn f8081_frame_end(t: &mut HidppTransport, commit: bool) -> Result<()> {
    let feat = t.require_feature(FEAT_RGB_ZONES)?;
    let commit_byte = u8::from(commit);
    if let Err(e) = t.request(
        feat.index,
        0x07,
        &[commit_byte, 0x00, 0x01, 0x00, 0x00],
        true,
    ) {
        eprintln!(
            "[mousectl][diag] 0x8081 func 0x07 (frame_end commit={commit_byte:#04x}) falhou: {e}"
        );
        return Err(e);
    }
    Ok(())
}

/// Feature `0x8100` (`OnboardProfiles`): get onboard profiles capabilities (`func 0`).
/// Verified in `feature_8100__get_onboard_profiles_info` (`0x1800e96a0`).
pub fn f8100_get_info(t: &mut HidppTransport) -> Result<OnboardProfilesInfo> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    let resp = t.request(feat.index, 0x00, &[], false)?;
    if resp.len() < 11 {
        return Err(MouseError::Protocol(
            "Short 0x8100 getOnboardProfilesInfo response".into(),
        ));
    }
    Ok(OnboardProfilesInfo {
        memory_model: resp[0],
        profile_format: resp[1],
        macro_format: resp[2],
        profile_count: resp[3],
        profile_count_oob: resp[4],
        button_count: resp[5],
        sector_count: resp[6],
        sector_size: u16::from_be_bytes([resp[7], resp[8]]),
        mechanical_layout: resp[9],
        device_connection: resp[10],
    })
}

/// Feature `0x8100`: set onboard mode (`func 1`: `1`=ONBOARD, `2`=HOST).
/// Verified in `feature_8100__set_onboard_mode` (`0x1800ebb10`).
pub fn f8100_set_onboard_mode(t: &mut HidppTransport, mode: OnboardMode) -> Result<()> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    t.request(feat.index, 0x01, &[mode as u8], false)?;
    Ok(())
}

/// Feature `0x8100`: get onboard mode (`func 2`).
/// Verified in `feature_8100__get_onboard_mode` (`0x1800e9420`).
pub fn f8100_get_onboard_mode(t: &mut HidppTransport) -> Result<OnboardMode> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    let resp = t.request(feat.index, 0x02, &[], false)?;
    OnboardMode::from_u8(resp.first().copied().unwrap_or(0))
}

/// Feature `0x8100`: set active profile sector (`func 3`: `[sector_hi, sector_lo]`).
/// Verified in `feature_8100__set_active_profile` (`0x1800eb6f0`).
pub fn f8100_set_active_profile(t: &mut HidppTransport, sector: u16) -> Result<()> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    let [hi, lo] = sector.to_be_bytes();
    t.request(feat.index, 0x03, &[hi, lo], false)?;
    Ok(())
}

/// Feature `0x8100`: get active profile sector (`func 4`).
/// Verified in `feature_8100__get_active_profile` (`0x1800e8f10`).
pub fn f8100_get_active_profile(t: &mut HidppTransport) -> Result<u16> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    let resp = t.request(feat.index, 0x04, &[], false)?;
    if resp.len() < 2 {
        return Err(MouseError::Protocol("Short 0x8100 getActiveProfile response".into()));
    }
    Ok(u16::from_be_bytes([resp[0], resp[1]]))
}

/// Feature `0x8100`: read an entire sector (`func 5` = `memoryRead` in 16-byte chunks) and
/// verify CRC16-CCITT for flash sectors (`sector < 0x0100`).
/// Verified in `FUN_1800eaeb0` (`0x1800eaeb0`) and caller (`deep_feature_8100.c:2053-2088`).
pub fn f8100_read_sector(
    t: &mut HidppTransport,
    sector: u16,
    sector_size: u16,
    verify_crc: bool,
) -> Result<Vec<u8>> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    let total = sector_size as usize;
    let mut data = vec![0u8; total];
    let mut offset: usize = 0;

    while offset < total {
        let remaining = total - offset;
        let read_off = if remaining < 16 {
            total.saturating_sub(16)
        } else {
            offset
        };
        let [sec_hi, sec_lo] = sector.to_be_bytes();
        let [off_hi, off_lo] = (read_off as u16).to_be_bytes();
        // Exact 5-byte payload from `FUN_1800eaeb0` (`0x1800eaeb0`):
        // [sector_hi, sector_lo, offset_hi, offset_lo, chunk_len(0x10)]
        let resp = t.request(feat.index, 0x05, &[sec_hi, sec_lo, off_hi, off_lo, 0x10], true)?;
        let copy_len = resp.len().min(16).min(total - read_off);
        data[read_off..read_off + copy_len].copy_from_slice(&resp[..copy_len]);
        offset = read_off + copy_len;
    }

    if verify_crc && sector < 0x0100 && total >= 2 {
        let expected = u16::from_be_bytes([data[total - 2], data[total - 1]]);
        let computed = crc16_ccitt(&data[..total - 2]);
        if expected != computed {
            return Err(MouseError::CrcMismatch { expected, computed });
        }
    }

    Ok(data)
}

/// Feature `0x8100`: finalize flash sector write (`func 8` = `memoryWriteEnd`, `FUN_1800e89e0`).
pub fn f8100_memory_write_end(t: &mut HidppTransport) -> Result<()> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    t.request(feat.index, 0x08, &[], false)?;
    Ok(())
}

/// Feature `0x8100`: write an entire flash sector with recalculated big-endian CRC16-CCITT:
/// - `func 6` (`memoryAddrWrite`, `FUN_1800ebd00`): `[sector_hi, sector_lo, 0x00, 0x00, len_hi, len_lo]`
/// - `func 7` (`memoryWrite`, `FUN_1800ebf30`): 16-byte chunks padded with `0xFF`
/// - `func 8` (`memoryWriteEnd`, `FUN_1800e89e0`): `[]`
/// Verified in `FUN_1800e4330` (`deep_feature_8100.c:2160-2316`).
pub fn f8100_write_sector(
    t: &mut HidppTransport,
    sector: u16,
    sector_data: &[u8],
) -> Result<()> {
    if sector >= 0x0100 {
        return Err(MouseError::InvalidArgument(format!(
            "Cannot write to read-only OOB ROM sector {sector:#06x}"
        )));
    }
    if sector_data.len() < 2 {
        return Err(MouseError::InvalidArgument("Sector buffer too short".into()));
    }

    let mut buf = sector_data.to_vec();
    let len = buf.len();
    let crc = crc16_ccitt(&buf[..len - 2]);
    buf[len - 2] = (crc >> 8) as u8;
    buf[len - 1] = (crc & 0xFF) as u8;

    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;

    // 1. Start write (func 6)
    let [sec_hi, sec_lo] = sector.to_be_bytes();
    let [len_hi, len_lo] = (len as u16).to_be_bytes();
    t.request(feat.index, 0x06, &[sec_hi, sec_lo, 0x00, 0x00, len_hi, len_lo], true)?;

    // 2. Write 16-byte chunks (func 7)
    for chunk in buf.chunks(16) {
        let mut pkt = [0xFFu8; 16];
        pkt[..chunk.len()].copy_from_slice(chunk);
        t.request(feat.index, 0x07, &pkt, true)?;
    }

    // 3. End write / commit flash (func 8)
    f8100_memory_write_end(t)?;
    Ok(())
}

/// Feature `0x8100`: get active profile DPI index (`func 0x0B`).
/// Verified in `feature_8100__get_active_profile_resolution` (`0x1800e90e0`).
pub fn f8100_get_active_dpi_index(t: &mut HidppTransport) -> Result<u8> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    let resp = t.request(feat.index, 0x0B, &[], false)?;
    Ok(resp.first().copied().unwrap_or(0))
}

/// Feature `0x8100`: set active profile DPI index (`func 0x0C`).
/// Verified in `feature_8100__set_active_profile_resolution` (`0x1800eb900`).
pub fn f8100_set_active_dpi_index(t: &mut HidppTransport, index: u8) -> Result<()> {
    let feat = t.require_feature(FEAT_ONBOARD_PROFILES)?;
    t.request(feat.index, 0x0C, &[index], false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc(feature_id: u16, index: u8) -> Option<FeatureDescriptor> {
        Some(FeatureDescriptor {
            feature_id,
            index,
            flags: 0,
            version: 0,
        })
    }

    fn ob_info(profile_format: u8, button_count: u8) -> OnboardProfilesInfo {
        OnboardProfilesInfo {
            memory_model: 1,
            profile_format,
            macro_format: 1,
            profile_count: 5,
            profile_count_oob: 1,
            button_count,
            sector_count: 16,
            sector_size: 256,
            mechanical_layout: 0,
            device_connection: 0,
        }
    }

    #[test]
    fn parses_f0003_device_and_fw_info() {
        let info = parse_f0003_device_info(&[
            0x02, 0x12, 0x34, 0x56, 0x78, 0x00, 0x04, 0x40, 0x93, 0x00, 0x00, 0x00, 0x00,
        ])
        .unwrap();
        assert_eq!(info.entity_count, 2);
        assert_eq!(info.unit_id, [0x12, 0x34, 0x56, 0x78]);
        assert_eq!(info.transport_mask, 0x0004);
        assert_eq!(info.model_id[..2], [0x40, 0x93]);

        let (etype, ver) =
            parse_f0003_fw_entity(&[0x00, b'R', b'Q', b'M', 0x42, 0x01, 0x00, 0x14]).unwrap();
        assert_eq!(etype, 0);
        assert_eq!(ver, "RQM 42.01_B0014");
    }

    #[test]
    fn parses_f1000_and_f1004_battery_levels() {
        let b1000 = parse_f1000_battery(&[75, 50, 0]).unwrap();
        assert_eq!(b1000.percent, 75);
        assert!(!b1000.charging);

        let b1000_chg = parse_f1000_battery(&[82, 90, 1]).unwrap();
        assert_eq!(b1000_chg.percent, 82);
        assert!(b1000_chg.charging);

        let b1004 = parse_f1004_battery(&[64, 0x04, 0, 0]).unwrap();
        assert_eq!(b1004.percent, 64);
        assert!(!b1004.charging);

        let b1004_chg = parse_f1004_battery(&[99, 0x08, 1, 1]).unwrap();
        assert_eq!(b1004_chg.percent, 99);
        assert!(b1004_chg.charging);
    }

    #[test]
    fn parses_f2201_dpi_ranges_and_discrete_lists() {
        // Range: 100..25600 step 50 (0xE032)
        let hero_25k = [0x00, 0x00, 0x64, 0xE0, 0x32, 0x64, 0x00, 0x00, 0x00];
        assert_eq!(
            parse_f2201_dpi_list(&hero_25k),
            Some(DpiCapabilities {
                min: 100,
                max: 25600,
                step: 50,
            })
        );

        // Discrete list: 400, 800, 1600, 3200
        let discrete = [0x00, 0x01, 0x90, 0x03, 0x20, 0x06, 0x40, 0x0C, 0x80, 0x00, 0x00];
        assert_eq!(
            parse_f2201_dpi_list(&discrete),
            Some(DpiCapabilities {
                min: 400,
                max: 3200,
                step: 400,
            })
        );
    }

    #[test]
    fn parses_f8060_and_f8061_polling_rate_masks() {
        assert_eq!(parse_f8060_rate_mask(0x8B), vec![125, 250, 500, 1000]);
        assert_eq!(parse_f8060_rate_mask(0x01), vec![1000]);
        assert_eq!(
            parse_f8061_rate_mask(0x007F),
            vec![125, 250, 500, 1000, 2000, 4000, 8000]
        );
        assert_eq!(parse_f8061_rate_mask(0x000F), vec![125, 250, 500, 1000]);
    }

    #[test]
    fn feature_catalog_maps_dynamic_caps_per_model() {
        // 1. G203 LIGHTSYNC must match DriverCaps::logitech_g203() byte-for-byte
        let g203 = FeatureCatalog {
            device_name: desc(FEAT_DEVICE_NAME, 1),
            adjustable_dpi: desc(FEAT_ADJUSTABLE_DPI, 2),
            report_rate: desc(FEAT_REPORT_RATE, 3),
            rgb_effects: desc(FEAT_RGB_EFFECTS, 4),
            rgb_zones: desc(FEAT_RGB_ZONES, 5),
            onboard_profiles: desc(FEAT_ONBOARD_PROFILES, 6),
            ..Default::default()
        };
        assert_eq!(
            g203.to_driver_caps(Some(&ob_info(4, 6)), 50),
            DriverCaps::logitech_g203()
        );

        // 2. G Pro X Superlight / G305: no RGB, has Battery, 5 or 6 buttons
        let superlight = FeatureCatalog {
            device_info: desc(FEAT_DEVICE_INFO, 1),
            device_name: desc(FEAT_DEVICE_NAME, 2),
            unified_battery: desc(FEAT_UNIFIED_BATTERY, 3),
            adjustable_dpi: desc(FEAT_ADJUSTABLE_DPI, 4),
            report_rate: desc(FEAT_REPORT_RATE, 5),
            onboard_profiles: desc(FEAT_ONBOARD_PROFILES, 6),
            ..Default::default()
        };
        let sl_caps = superlight.to_driver_caps(Some(&ob_info(7, 5)), 50);
        assert!(!sl_caps.supports_free_rgb_color());
        assert!(!sl_caps.supports_three_zone());
        assert!(!sl_caps.supports_rgb_preview());
        assert!(!sl_caps.supports_idle_rgb());
        assert!(sl_caps.supports_battery());
        assert!(sl_caps.supports_onboard_profiles());
        assert_eq!(sl_caps.button_count, 5);

        let g305 = FeatureCatalog {
            battery_status: desc(FEAT_BATTERY_STATUS, 3),
            adjustable_dpi: desc(FEAT_ADJUSTABLE_DPI, 4),
            report_rate: desc(FEAT_REPORT_RATE, 5),
            onboard_profiles: desc(FEAT_ONBOARD_PROFILES, 6),
            ..Default::default()
        };
        let g305_caps = g305.to_driver_caps(Some(&ob_info(4, 6)), 50);
        assert!(!g305_caps.supports_free_rgb_color());
        assert!(g305_caps.supports_battery());
        assert_eq!(g305_caps.button_count, 6);

        // 3. G502 HERO: RGB (no 3-zone), no battery, 11 buttons
        let g502 = FeatureCatalog {
            device_info: desc(FEAT_DEVICE_INFO, 1),
            device_name: desc(FEAT_DEVICE_NAME, 2),
            adjustable_dpi: desc(FEAT_ADJUSTABLE_DPI, 3),
            report_rate: desc(FEAT_REPORT_RATE, 4),
            rgb_effects: desc(FEAT_RGB_EFFECTS, 5),
            onboard_profiles: desc(FEAT_ONBOARD_PROFILES, 6),
            ..Default::default()
        };
        let g502_caps = g502.to_driver_caps(Some(&ob_info(6, 11)), 50);
        assert!(g502_caps.supports_free_rgb_color());
        assert!(!g502_caps.supports_three_zone());
        assert!(!g502_caps.supports_battery());
        assert!(g502_caps.supports_onboard_profiles());
        assert_eq!(g502_caps.button_count, 11);
    }
}
