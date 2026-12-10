use crate::driver::hidpp::{crc16_ccitt, HidppTransport};
use crate::error::{MouseError, Result};

/// Well-known HID++ 2.0 feature IDs verified from `logi_nethidppio.dll`.
#[allow(dead_code)]
pub const FEAT_IROOT: u16 = 0x0000;
pub const FEAT_DEVICE_NAME: u16 = 0x0005;
pub const FEAT_ADJUSTABLE_DPI: u16 = 0x2201;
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
