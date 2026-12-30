use crate::driver::hidpp::features::{
    self, OnboardMode, OnboardProfilesInfo, FEAT_ADJUSTABLE_DPI, FEAT_COLOR_LED_EFFECTS,
    FEAT_ONBOARD_PROFILES, FEAT_REPORT_RATE, FEAT_REPORT_RATE_EXT, FEAT_RGB_EFFECTS,
    FEAT_RGB_ZONES,
};
use crate::driver::hidpp::profile::{
    decode_button_record, decode_macro_sector, encode_button_record, encode_effect_11b,
    encode_macro_sector, hz_to_report_rate_byte, parse_directory, report_rate_byte_to_hz,
    serialize_directory, three_zone_primary_color, DecodedButtonRecord, DirectoryEntry,
    OnboardProfileSector,
};
use crate::driver::hidpp::{HidppTransport, HIDPP_USAGE_PAGE, LOGITECH_VID};
use crate::driver::{
    default_g203_buttons, GuardAction, default_g203_g_shift_buttons, ButtonAction, DetectedMouse, DeviceInfo,
    IdleLightingMode, LightingEffect, MouseDriver, OnboardProfileConfig, OnboardSlotInfo,
    RgbColor,
};
use crate::error::{MouseError, Result};
use hidapi::HidApi;
use std::collections::HashMap;
use std::time::Duration;

/// Logitech G203 / G102 Prodigy USB PID.
pub const PID_G203_PRODIGY: u16 = 0xC084;
/// Logitech G203 / G102 LIGHTSYNC USB PID (confirmed on connected hardware).
pub const PID_G203_LIGHTSYNC: u16 = 0xC092;

pub const SUPPORTED_PIDS: &[(u16, &str)] = &[
    (PID_G203_PRODIGY, "Logitech G102/G203 Prodigy"),
    (PID_G203_LIGHTSYNC, "Logitech G102/G203 LIGHTSYNC"),
];

pub fn model_hint(pid: u16) -> Option<&'static str> {
    SUPPORTED_PIDS
        .iter()
        .find(|(p, _)| *p == pid)
        .map(|(_, name)| *name)
}

/// Detect all connected G203 HID++ interfaces (`Usage Page 0xFF00`, fallback `interface 1`).
pub fn detect(api: &HidApi) -> Vec<DetectedMouse> {
    let mut results = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for dev in api.device_list() {
        if dev.vendor_id() != LOGITECH_VID {
            continue;
        }
        let Some(hint) = model_hint(dev.product_id()) else {
            continue;
        };
        // On Linux hidraw, interface 1 exposes Usage Page 0xFF00 (confirmed on hidraw3: 06 00 ff).
        let is_hidpp_iface = dev.usage_page() == HIDPP_USAGE_PAGE
            || (dev.usage_page() == 0 && dev.interface_number() == 1);
        if !is_hidpp_iface {
            continue;
        }
        let path = dev.path().to_string_lossy().into_owned();
        if !seen_paths.insert(path.clone()) {
            continue;
        }
        results.push(DetectedMouse {
            driver_name: "logitech-g203",
            model_hint: hint,
            vendor_id: dev.vendor_id(),
            product_id: dev.product_id(),
            usage_page: dev.usage_page(),
            interface_number: dev.interface_number(),
            path,
            product_string: dev
                .product_string()
                .unwrap_or(hint)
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
) -> Result<Option<LogitechG203Driver>> {
    if let Some(vid) = filter_vid {
        if vid != LOGITECH_VID {
            return Ok(None);
        }
    }
    let mut failure = None;
    for dev in api.device_list() {
        if dev.vendor_id() != LOGITECH_VID {
            continue;
        }
        if model_hint(dev.product_id()).is_none() {
            continue;
        }
        if let Some(pid) = filter_pid {
            if dev.product_id() != pid {
                continue;
            }
        }
        let is_hidpp_iface = dev.usage_page() == HIDPP_USAGE_PAGE
            || (dev.usage_page() == 0 && dev.interface_number() == 1);
        if !is_hidpp_iface {
            continue;
        }
        let path = dev.path().to_string_lossy().into_owned();
        // Serialize against the restore guard / other mousectl instances (released on drop).
        let hw_lock = if hold_hw_lock {
            crate::hwlock::acquire(Duration::from_secs(5))
        } else {
            None
        };
        let product_name = dev
            .product_string()
            .or_else(|| model_hint(dev.product_id()))
            .unwrap_or("Logitech G203")
            .to_string();
        let serial = dev.serial_number().map(|s| s.to_string());
        let transport = match HidppTransport::open(
            api,
            dev.vendor_id(),
            dev.product_id(),
            &path,
            product_name,
            serial,
        ) {
            Ok(transport) => transport,
            Err(e) => {
                crate::driver::keep_failure(&mut failure, e);
                continue;
            }
        };
        return Ok(Some(LogitechG203Driver {
            transport,
            _hw_lock: hw_lock,
        }));
    }
    failure.map_or(Ok(None), Err)
}

pub struct LogitechG203Driver {
    transport: HidppTransport,
    _hw_lock: Option<crate::hwlock::HwLock>,
}

fn format_hex_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl LogitechG203Driver {
    fn validate_dpi(dpi: u16) -> Result<()> {
        if !(200..=8000).contains(&dpi) {
            return Err(MouseError::InvalidArgument(format!(
                "G203 DPI must be between 200 and 8000 (got {dpi})"
            )));
        }
        Ok(())
    }

    /// Read the active onboard profile sector (or a specific requested Flash target sector).
    /// If the active sector is a factory OOB ROM sector (`>= 0x0100`), migrates it to writable
    /// flash sector `0x0001` (or `requested_sector`) and updates the Profile Directory (`0x0000`).
    fn load_writable_profile_for_sector(
        &mut self,
        requested_sector: Option<u16>,
    ) -> Result<(OnboardProfilesInfo, u16, OnboardProfileSector, bool)> {
        let info = features::f8100_get_info(&mut self.transport)?;
        let active_sector = features::f8100_get_active_profile(&mut self.transport)?;

        let desired_target = match requested_sector {
            Some(sec) if sec >= 0x0001 && sec < 0x0100 => sec,
            _ if active_sector >= 0x0100 => 0x0001,
            _ => active_sector,
        };

        // Try reading the target flash sector first if explicitly selected and valid; otherwise clone active sector.
        let (raw, needs_dir_update) = if desired_target != active_sector && desired_target < 0x0100
        {
            match features::f8100_read_sector(
                &mut self.transport,
                desired_target,
                info.sector_size,
                true,
            ) {
                Ok(existing) => (existing, true),
                Err(_) => {
                    let base = features::f8100_read_sector(
                        &mut self.transport,
                        active_sector,
                        info.sector_size,
                        true,
                    )?;
                    (base, true)
                }
            }
        } else {
            let base = features::f8100_read_sector(
                &mut self.transport,
                active_sector,
                info.sector_size,
                true,
            )?;
            (base, active_sector >= 0x0100)
        };

        let profile = OnboardProfileSector::new(info.profile_format, raw)?;
        Ok((info, desired_target, profile, needs_dir_update))
    }

    fn load_writable_profile(
        &mut self,
    ) -> Result<(OnboardProfilesInfo, u16, OnboardProfileSector, bool)> {
        self.load_writable_profile_for_sector(None)
    }

    /// Ensure `target_sector` is registered & enabled in Directory sector `0x0000` with valid CRC.
    /// Reads `0x0000` first; if valid and `target_sector` is already enabled and `!force_write`,
    /// avoids redundant Flash writes. Otherwise updates `0x0000`, commits via `memoryWriteEnd`,
    /// and verifies readback + CRC16-CCITT.
    fn ensure_directory_entry(
        &mut self,
        info: &OnboardProfilesInfo,
        target_sector: u16,
        force_write: bool,
    ) -> Result<()> {
        let dir_read = features::f8100_read_sector(
            &mut self.transport,
            0x0000,
            info.sector_size,
            true,
        );

        let mut entries = match &dir_read {
            Ok(dir_bytes) => {
                let parsed = parse_directory(dir_bytes);
                let already_ok = parsed
                    .iter()
                    .any(|e| e.sector == target_sector && e.enabled);
                if already_ok && !force_write {
                    let len = dir_bytes.len();
                    let crc = u16::from_be_bytes([dir_bytes[len - 2], dir_bytes[len - 1]]);
                    eprintln!(
                        "[mousectl][flash] dir 0x0000 ok (sector={target_sector:#06x} enabled=true crc=0x{crc:04X})"
                    );
                    return Ok(());
                }
                parsed
            }
            Err(e) => {
                eprintln!(
                    "[mousectl][flash] dir 0x0000 inválido/vazio ({e}); recriando tabela de diretório..."
                );
                Vec::new()
            }
        };

        if let Some(existing) = entries.iter_mut().find(|e| e.sector == target_sector) {
            existing.enabled = true;
        } else {
            entries.push(DirectoryEntry {
                sector: target_sector,
                enabled: true,
                // G203 OOB ROM (`0x0100`) and Logitech OMM store `0xFF` in reserved1.
                reserved1: 0xFF,
                reserved2: 0,
            });
            entries.sort_by_key(|e| e.sector);
        }

        let dir_buf = serialize_directory(&entries, info.sector_size as usize);
        features::f8100_write_sector(&mut self.transport, 0x0000, &dir_buf)?;
        std::thread::sleep(Duration::from_millis(20));

        let readback = features::f8100_read_sector(
            &mut self.transport,
            0x0000,
            info.sector_size,
            true,
        )?;
        let len = readback.len();
        let rb_crc = u16::from_be_bytes([readback[len - 2], readback[len - 1]]);
        if readback[..len - 2] != dir_buf[..len - 2] {
            return Err(MouseError::Protocol(format!(
                "Directory 0x0000 readback mismatch after flash write (readback crc=0x{rb_crc:04X})"
            )));
        }
        eprintln!(
            "[mousectl][flash] dir 0x0000 gravado e verificado (sector={target_sector:#06x} enabled=true crc=0x{rb_crc:04X} head=[{}])",
            format_hex_bytes(&readback[..8.min(len)])
        );
        Ok(())
    }

    /// Compute the canonical `(active_11b, passive_11b)` 11-byte effect records for onboard
    /// Flash (`0x8100`) and non-volatile EEPROM (`0x8071`/`0x8070`).
    fn compute_nv_effect_pair(effect: LightingEffect, idle: IdleLightingMode) -> ([u8; 11], [u8; 11]) {
        let flash_effect = match effect {
            LightingEffect::ThreeZone {
                left,
                center,
                right,
            } => LightingEffect::Fixed {
                color: three_zone_primary_color(left, center, right),
            },
            other => other,
        };
        let active_11b = encode_effect_11b(flash_effect, false);
        let passive_11b = match idle {
            IdleLightingMode::Off => [0u8; 11],
            IdleLightingMode::Keep => active_11b,
            IdleLightingMode::Custom(c) => encode_effect_11b(LightingEffect::Fixed { color: c }, false),
            IdleLightingMode::DimHalf => encode_effect_11b(flash_effect, true),
        };
        (active_11b, passive_11b)
    }

    /// Canonical hardware RGB runtime & NV EEPROM pipeline shared by GUI (`apply_onboard_profile`),
    /// CLI (`mousectl rgb ...`), slot switching (`select_profile_slot`), and `--restore-last`:
    ///
    /// 1. Releases `0x8071` SW control (`0x00`) and persists active (`pm=0, flags=0x03`) +
    ///    passive/idle (`pm=1, flags=0x07`) 11-byte effects into `0x8071` NV EEPROM
    ///    (`VOLATILE_AND_NON_VOLATILE`), or `0x8070` NV on G203 Prodigy (`0xc084`).
    /// 2. If `effect` is `ThreeZone { left, center, right }`, locks `0x8071` SW control with
    ///    `SW_CTRL_ALL (0x03 = clusters | power_modes)` so the firmware never overrides the 3 LEDs
    ///    during idle/power-save, then latches the 3 zones via `0x8081` while keeping `0x8100` in
    ///    `Onboard` mode (preserving onboard DPI, buttons, G-Shift, and macros).
    /// 3. For native onboard effects (`Off`, `Fixed`, `Breathing`, `Cycle`, `ColorWave`), leaves
    ///    `0x8071` in FW control (`0x00`) so the hardware LED engine runs directly from EEPROM/Flash.
    fn apply_rgb_canonical(
        &mut self,
        effect: LightingEffect,
        idle: IdleLightingMode,
    ) -> Result<()> {
        let (active_11b, passive_11b) = Self::compute_nv_effect_pair(effect, idle);

        if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            let _ = features::f8071_set_sw_control(&mut self.transport, false);
            let is_multi =
                features::f8071_is_multi_cluster_effect(&mut self.transport, active_11b[0])
                    .unwrap_or(false);
            if is_multi {
                features::f8071_set_rgb_cluster_effect(
                    &mut self.transport,
                    0xFF,
                    &active_11b,
                    0,
                    true,
                )?;
                let _ = features::f8071_set_rgb_cluster_effect(
                    &mut self.transport,
                    0xFF,
                    &passive_11b,
                    1,
                    true,
                );
                eprintln!(
                    "[mousectl][flash] 0x8071 NV EEPROM persistido (cluster=0xFF active=[{}] passive=[{}])",
                    format_hex_bytes(&active_11b),
                    format_hex_bytes(&passive_11b),
                );
            } else {
                let clusters = features::f8071_get_cluster_count(&mut self.transport)
                    .unwrap_or(1)
                    .max(1);
                for cluster_idx in 0..clusters {
                    features::f8071_set_rgb_cluster_effect(
                        &mut self.transport,
                        cluster_idx,
                        &active_11b,
                        0,
                        true,
                    )?;
                    let _ = features::f8071_set_rgb_cluster_effect(
                        &mut self.transport,
                        cluster_idx,
                        &passive_11b,
                        1,
                        true,
                    );
                }
                eprintln!(
                    "[mousectl][flash] 0x8071 NV EEPROM persistido (clusters={clusters} active=[{}] passive=[{}])",
                    format_hex_bytes(&active_11b),
                    format_hex_bytes(&passive_11b),
                );
            }
        } else if self.transport.find_feature(FEAT_COLOR_LED_EFFECTS)?.is_some() {
            features::f8070_set_zone_effect(&mut self.transport, 0x00, &active_11b, true)?;
            eprintln!(
                "[mousectl][flash] 0x8070 NV persistido (zone=0 active=[{}])",
                format_hex_bytes(&active_11b),
            );
        }

        if let LightingEffect::ThreeZone {
            left,
            center,
            right,
        } = effect
        {
            let fallback = three_zone_primary_color(left, center, right);
            std::thread::sleep(Duration::from_millis(30));
            self.apply_three_zone_overlay([left, center, right])?;
            let sw_state = features::f8071_get_sw_control(&mut self.transport).ok();
            eprintln!(
                "[mousectl][flash] ThreeZone ativo via 0x8081 ({left} | {center} | {right}), sw_ctrl={sw_state:?}, fallback Flash/EEPROM={fallback}"
            );
        } else if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            let _ = features::f8071_set_sw_control(&mut self.transport, false);
        }

        Ok(())
    }

    /// Commit modified profile sector to onboard flash, verify readback (RGB + CRC16-CCITT),
    /// ensure Profile Directory (`0x0000`) is valid and enables `target_sector`, activate Onboard
    /// mode + target sector, and apply the canonical RGB runtime & `0x8071` NV EEPROM sync.
    fn commit_profile(
        &mut self,
        info: &OnboardProfilesInfo,
        target_sector: u16,
        profile: &mut OnboardProfileSector,
        update_directory: bool,
        lighting_override: Option<(LightingEffect, IdleLightingMode)>,
    ) -> Result<()> {
        if profile.bytes.len() != info.sector_size as usize {
            return Err(MouseError::Protocol(format!(
                "Profile buffer length ({}) does not match device sector size ({})",
                profile.bytes.len(),
                info.sector_size
            )));
        }

        let (effective_lighting, effective_idle) = if let Some((eff, idle)) = lighting_override {
            let effect_11b = encode_effect_11b(eff, false);
            let is_multi = if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
                features::f8071_is_multi_cluster_effect(&mut self.transport, effect_11b[0])
                    .unwrap_or(matches!(eff, LightingEffect::ColorWave { .. }))
            } else {
                false
            };
            profile.set_lighting_with_idle(eff, idle, is_multi);
            (eff, idle)
        } else {
            (
                profile.get_lighting_effect().unwrap_or(LightingEffect::Off),
                profile.get_idle_lighting_mode(),
            )
        };

        profile.bump_write_counter();
        profile.recalculate_crc();

        let len = profile.bytes.len();
        let expected_crc = u16::from_be_bytes([profile.bytes[len - 2], profile.bytes[len - 1]]);

        // 0. Ensure Onboard Mode before flashing (matching Logitech OMM, which writes 0x8100
        //    in Onboard Mode rather than while a Host Mode RGB preview session is active).
        if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            let _ = features::f8071_set_sw_control(&mut self.transport, false);
        }
        if matches!(
            features::f8100_get_onboard_mode(&mut self.transport),
            Ok(OnboardMode::Host)
        ) {
            let _ = features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard);
            std::thread::sleep(Duration::from_millis(20));
        }

        // 1. Write sector (memoryAddrWrite -> memoryWrite chunks -> f8100_memory_write_end).
        features::f8100_write_sector(&mut self.transport, target_sector, &profile.bytes)?;
        std::thread::sleep(Duration::from_millis(25));

        // 2. Immediate readback verification from Flash to confirm the MCU accepted the write.
        let readback = features::f8100_read_sector(
            &mut self.transport,
            target_sector,
            info.sector_size,
            true,
        )?;
        let readback_crc = u16::from_be_bytes([readback[len - 2], readback[len - 1]]);
        let exact_match = readback == profile.bytes;

        let write_counter = u16::from_le_bytes([readback[0x12], readback[0x13]]);
        eprintln!(
            "[mousectl][flash] sector={target_sector:#06x} len={len} wc={write_counter} crc_written=0x{expected_crc:04X} crc_readback=0x{readback_crc:04X} match={exact_match}"
        );
        eprintln!(
            "[mousectl][flash]   legacy_rgb(0x0D..0x0F)=[{}] logo_active(0xD0..0xDA)=[{}] side_active(0xDB..0xE5)=[{}]",
            format_hex_bytes(&readback[0x0D..0x10]),
            format_hex_bytes(&readback[0xD0..0xDB]),
            format_hex_bytes(&readback[0xDB..0xE6]),
        );
        if len >= 0xFC + 2 {
            eprintln!(
                "[mousectl][flash]   logo_idle(0xE6..0xF0)=[{}] side_idle(0xF1..0xFB)=[{}]",
                format_hex_bytes(&readback[0xE6..0xF1]),
                format_hex_bytes(&readback[0xF1..0xFC]),
            );
        }
        if !exact_match {
            let first_diff = readback
                .iter()
                .zip(profile.bytes.iter())
                .position(|(a, b)| a != b)
                .unwrap_or(0);
            return Err(MouseError::Protocol(format!(
                "Flash readback mismatch on sector {target_sector:#06x} at offset {first_diff:#04x} (wrote {:#04x}, read {:#04x})",
                profile.bytes[first_diff], readback[first_diff]
            )));
        }

        // 3. Ensure Directory sector `0x0000` is valid (CRC OK) and has `target_sector` enabled.
        self.ensure_directory_entry(info, target_sector, update_directory)?;

        // 4. Exact finalization sequence:
        //    f8071_set_sw_control(false) -> f8100_set_onboard_mode(Onboard) -> f8100_set_active_profile(target_sector)
        if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            if let Err(e) = features::f8071_set_sw_control(&mut self.transport, false) {
                eprintln!("[mousectl][flash] aviso: f8071_set_sw_control(false) falhou: {e}");
            }
        }
        features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard)?;
        std::thread::sleep(Duration::from_millis(20));
        features::f8100_set_active_profile(&mut self.transport, target_sector)?;
        std::thread::sleep(Duration::from_millis(15));

        // 5. Canonical RGB runtime & `0x8071` NV EEPROM persistence (and `0x8081` overlay for ThreeZone).
        if let Err(e) = self.apply_rgb_canonical(effective_lighting, effective_idle) {
            eprintln!("[mousectl][flash] aviso: falha no pipeline RGB canônico: {e}");
        }

        let final_mode = features::f8100_get_onboard_mode(&mut self.transport).ok();
        let final_sec = features::f8100_get_active_profile(&mut self.transport).ok();
        let final_sw = features::f8071_get_sw_control(&mut self.transport).ok();
        eprintln!(
            "[mousectl][flash] commit concluído: mode={final_mode:?} active_sector={} sw_ctrl={final_sw:?}",
            final_sec
                .map(|s| format!("{s:#06x}"))
                .unwrap_or_else(|| "err".into())
        );
        Ok(())
    }

    /// Prepare the G203 LIGHTSYNC for direct `0x8081` live RGB streaming:
    /// 1. Switch `0x8100` to Host Mode (`2`).
    /// 2. Wait 45 ms for the MCU to finish switching away from the Onboard LED engine.
    /// 3. Enable `0x8071` SW control (`[0x01, 0x01, 0x00]`) with automatic retry.
    fn enter_host_rgb_session(&mut self) -> Result<()> {
        if self.transport.find_feature(FEAT_ONBOARD_PROFILES)?.is_some() {
            features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Host)?;
            std::thread::sleep(Duration::from_millis(45));
        }

        if self.transport.find_feature(FEAT_RGB_ZONES)?.is_some()
            && self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some()
        {
            if let Err(e) = features::f8071_set_sw_control(&mut self.transport, true) {
                eprintln!("[mousectl][diag] retry 0x8071 set_sw_control(true) após 25ms ({e})");
                std::thread::sleep(Duration::from_millis(25));
                let _ = features::f8071_set_sw_control(&mut self.transport, true);
            }
        }
        Ok(())
    }

    /// Send a single 3-zone RGB frame via `0x8081` (`set_consecutive_rgb_zones` + `frame_end(true)`),
    /// retrying automatically once after re-enabling SW control if the MCU was still settling.
    fn send_8081_zones_with_retry(&mut self, zones: [RgbColor; 3]) -> Result<()> {
        for attempt in 0..2 {
            match features::f8081_set_consecutive_rgb_zones(&mut self.transport, 0, &zones)
                .and_then(|()| features::f8081_frame_end(&mut self.transport, true))
            {
                Ok(()) => return Ok(()),
                Err(e) if attempt == 0 => {
                    eprintln!(
                        "[mousectl][diag] 0x8081 frame falhou na tentativa 1 ({e}); reativando SW control e tentando novamente..."
                    );
                    std::thread::sleep(Duration::from_millis(30));
                    if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
                        let _ = features::f8071_set_sw_control(&mut self.transport, true);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Drive 3 independent RGB LED zones (Left, Center, Right) via `0x8081` (with commit=`0x01`
    /// latch + automatic retry) and fallback to `0x8071` per-cluster if `0x8081` is unavailable.
    fn apply_three_zone_live(&mut self, zones: [RgbColor; 3], nv_persist: bool) -> Result<()> {
        let mut applied = false;

        // Path A: 0x8081 (`PerKeyLightingV2` / `RGBZones`) consecutive 3 zones + frame_end(true = 0x01 latch)
        if self.transport.find_feature(FEAT_RGB_ZONES)?.is_some() {
            if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
                if let Err(e) = features::f8071_set_sw_control(&mut self.transport, true) {
                    eprintln!("[mousectl][diag] aviso ao ativar SW control (0x8071): {e}");
                }
            }
            match self.send_8081_zones_with_retry(zones) {
                Ok(()) => {
                    applied = true;
                }
                Err(e) => {
                    eprintln!(
                        "[mousectl][diag] falha em 0x8081 após retry, tentando fallback 0x8071: {e}"
                    );
                }
            }
        }

        // Path B: 0x8071 (`RGBEffects`) per-cluster if `0x8081` is absent or failed
        if !applied && self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            let _ = features::f8071_set_sw_control(&mut self.transport, false);
            let clusters = features::f8071_get_cluster_count(&mut self.transport).unwrap_or(1);
            if clusters >= 3 {
                for (idx, &c) in zones.iter().enumerate() {
                    let eff = encode_effect_11b(LightingEffect::Fixed { color: c }, false);
                    features::f8071_set_rgb_cluster_effect(
                        &mut self.transport,
                        idx as u8,
                        &eff,
                        0,
                        nv_persist,
                    )?;
                }
                applied = true;
            } else {
                let eff = encode_effect_11b(LightingEffect::Fixed { color: zones[1] }, false);
                features::f8071_set_rgb_cluster_effect(
                    &mut self.transport,
                    0x00,
                    &eff,
                    0,
                    nv_persist,
                )?;
                applied = true;
            }
        }

        if applied {
            Ok(())
        } else {
            Err(MouseError::UnsupportedFeature(FEAT_RGB_ZONES))
        }
    }

    /// Apply lighting live without flashing onboard profile (for CLI `--no-persist` or one-shot preview).
    /// Waits 45 ms after switching to Host Mode so the G203 MCU reliably latches the first frame.
    fn apply_live_lighting(&mut self, effect: LightingEffect) -> Result<()> {
        if self.transport.find_feature(FEAT_ONBOARD_PROFILES)?.is_some() {
            features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Host)?;
            std::thread::sleep(Duration::from_millis(45));
        }

        let has_8081 = self.transport.find_feature(FEAT_RGB_ZONES)?.is_some();
        match effect {
            LightingEffect::ThreeZone {
                left,
                center,
                right,
            } => return self.apply_three_zone_live([left, center, right], false),
            LightingEffect::Fixed { color } if has_8081 => {
                return self.apply_three_zone_live([color, color, color], false);
            }
            LightingEffect::Off if has_8081 => {
                let black = RgbColor::new(0, 0, 0);
                return self.apply_three_zone_live([black, black, black], false);
            }
            _ => {}
        }

        let effect_11b = encode_effect_11b(effect, false);
        if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            if let Err(e) = features::f8071_set_sw_control(&mut self.transport, false) {
                eprintln!("[mousectl][diag] aviso ao desativar SW control (0x8071): {e}");
            }
            let is_multi =
                features::f8071_is_multi_cluster_effect(&mut self.transport, effect_11b[0])
                    .unwrap_or(matches!(effect, LightingEffect::ColorWave { .. }));
            if is_multi {
                features::f8071_set_rgb_cluster_effect(
                    &mut self.transport,
                    0xFF,
                    &effect_11b,
                    0,
                    false,
                )?;
            } else {
                let clusters = features::f8071_get_cluster_count(&mut self.transport)
                    .unwrap_or(1)
                    .max(1);
                for cluster_idx in 0..clusters {
                    features::f8071_set_rgb_cluster_effect(
                        &mut self.transport,
                        cluster_idx,
                        &effect_11b,
                        0,
                        false,
                    )?;
                }
            }
            Ok(())
        } else if self.transport.find_feature(FEAT_COLOR_LED_EFFECTS)?.is_some() {
            features::f8070_set_zone_effect(&mut self.transport, 0x00, &effect_11b, false)?;
            Ok(())
        } else {
            Err(MouseError::UnsupportedFeature(FEAT_RGB_EFFECTS))
        }
    }

    fn decode_button_slice(
        &mut self,
        ob_info: &OnboardProfilesInfo,
        raw_buttons: &[[u8; 4]],
        macro_sector_cache: &mut HashMap<u16, Vec<u8>>,
    ) -> Vec<ButtonAction> {
        let mut parsed = Vec::with_capacity(raw_buttons.len());
        for &raw_btn in raw_buttons {
            let act = match decode_button_record(raw_btn) {
                DecodedButtonRecord::Action(a) => a,
                DecodedButtonRecord::MacroRef { sector, offset } => {
                    if sector >= 0x0002 && sector < u16::from(ob_info.sector_count) {
                        if !macro_sector_cache.contains_key(&sector) {
                            if let Ok(sec_data) = features::f8100_read_sector(
                                &mut self.transport,
                                sector,
                                ob_info.sector_size,
                                true,
                            ) {
                                macro_sector_cache.insert(sector, sec_data);
                            }
                        }
                        if let Some(sec_data) = macro_sector_cache.get(&sector) {
                            ButtonAction::Macro(decode_macro_sector(sec_data, offset as usize))
                        } else {
                            ButtonAction::Raw(raw_btn)
                        }
                    } else {
                        ButtonAction::Raw(raw_btn)
                    }
                }
            };
            parsed.push(act);
        }
        parsed
    }

    fn write_button_layer(
        &mut self,
        info: &OnboardProfilesInfo,
        target_sector: u16,
        profile: &mut OnboardProfileSector,
        buttons: &[ButtonAction],
        is_g_shift: bool,
        next_macro_sector: &mut u16,
    ) -> Result<()> {
        for (btn_idx, action) in buttons.iter().enumerate() {
            let rec = match action {
                ButtonAction::Macro(steps) if !steps.is_empty() => {
                    while *next_macro_sector == target_sector {
                        *next_macro_sector += 1;
                    }
                    if *next_macro_sector >= u16::from(info.sector_count) {
                        return Err(MouseError::Protocol(format!(
                            "Sem setores Flash livres para gravar todas as macros (setor {} >= {})",
                            *next_macro_sector, info.sector_count
                        )));
                    }
                    let macro_sector_buf = encode_macro_sector(steps, info.sector_size as usize)?;
                    features::f8100_write_sector(
                        &mut self.transport,
                        *next_macro_sector,
                        &macro_sector_buf,
                    )?;
                    let r = encode_button_record(action, Some((*next_macro_sector, 0x0000)));
                    *next_macro_sector += 1;
                    r
                }
                ButtonAction::Macro(_) => encode_button_record(&ButtonAction::Disabled, None),
                other => encode_button_record(other, None),
            };
            if is_g_shift {
                profile.set_g_shift_button_raw(btn_idx, rec)?;
            } else {
                profile.set_button_raw(btn_idx, rec)?;
            }
        }
        Ok(())
    }
}

impl MouseDriver for LogitechG203Driver {
    fn driver_name(&self) -> &'static str {
        "logitech-g203"
    }

    fn info(&mut self) -> Result<DeviceInfo> {
        let name = features::get_device_name(&mut self.transport)?
            .unwrap_or_else(|| self.transport.product_name.clone());

        let mut extra = Vec::new();
        for (fid, label) in [
            (FEAT_ADJUSTABLE_DPI, "0x2201 AdjustableDPI"),
            (FEAT_REPORT_RATE, "0x8060 ReportRate"),
            (FEAT_REPORT_RATE_EXT, "0x8061 ReportRateExtended"),
            (FEAT_COLOR_LED_EFFECTS, "0x8070 ColorLEDEffects"),
            (FEAT_RGB_EFFECTS, "0x8071 RGBEffects"),
            (FEAT_RGB_ZONES, "0x8081 RGBZones"),
            (FEAT_ONBOARD_PROFILES, "0x8100 OnboardProfiles"),
        ] {
            if let Some(d) = self.transport.find_feature(fid)? {
                extra.push((
                    label.to_string(),
                    format!("idx={:#04x} ver={}", d.index, d.version),
                ));
            }
        }

        let current_dpi = if self.transport.find_feature(FEAT_ADJUSTABLE_DPI)?.is_some() {
            features::f2201_get_sensor_dpi(&mut self.transport, 0)
                .ok()
                .map(|(cur, _)| cur)
        } else {
            None
        };

        let mut onboard_mode = None;
        let mut active_profile_sector = None;
        let mut onboard_slots = Vec::new();
        let mut profile_format = None;
        let mut polling_rate_hz = None;
        let mut dpi_stages = Vec::new();
        let mut default_dpi_index = None;
        let mut dpi_shift_index = None;
        let mut active_dpi_index = None;
        let mut buttons = default_g203_buttons();
        let mut g_shift_buttons = default_g203_g_shift_buttons();
        let mut lighting_effect = None;
        let mut idle_lighting = IdleLightingMode::DimHalf;
        let mut lighting_summary = None;

        if self.transport.find_feature(FEAT_ONBOARD_PROFILES)?.is_some() {
            let ob_info = features::f8100_get_info(&mut self.transport)?;
            let mode = features::f8100_get_onboard_mode(&mut self.transport)?;
            let active_sec = features::f8100_get_active_profile(&mut self.transport)?;
            active_dpi_index = features::f8100_get_active_dpi_index(&mut self.transport).ok();

            onboard_mode = Some(mode == OnboardMode::Onboard);
            active_profile_sector = Some(active_sec);
            profile_format = Some(ob_info.profile_format);

            // Enumerate onboard Flash profile slots from profile_count + Directory (0x0000).
            let dir_entries = features::f8100_read_sector(
                &mut self.transport,
                0x0000,
                ob_info.sector_size,
                true,
            )
            .map(|b| parse_directory(&b))
            .unwrap_or_default();

            let slot_count = u16::from(ob_info.profile_count.max(1)).min(5);
            for slot_idx in 1..=slot_count {
                let enabled = dir_entries
                    .iter()
                    .find(|e| e.sector == slot_idx)
                    .map(|e| e.enabled)
                    .unwrap_or(slot_idx == 1);
                onboard_slots.push(OnboardSlotInfo {
                    sector: slot_idx,
                    label: format!("Slot {slot_idx} (Flash {slot_idx:#06x})"),
                    enabled,
                    is_rom: false,
                    is_active: active_sec == slot_idx,
                });
            }
            if active_sec >= 0x0100 {
                onboard_slots.push(OnboardSlotInfo {
                    sector: active_sec,
                    label: format!("Fábrica (ROM {active_sec:#06x})"),
                    enabled: true,
                    is_rom: true,
                    is_active: true,
                });
            }

            extra.push((
                "Profile Format".into(),
                OnboardProfileSector::format_name(ob_info.profile_format).into(),
            ));
            extra.push((
                "Memory Layout".into(),
                format!(
                    "{} sectors x {} bytes ({} profiles, {} OOB)",
                    ob_info.sector_count,
                    ob_info.sector_size,
                    ob_info.profile_count,
                    ob_info.profile_count_oob
                ),
            ));
            if let Some(idx) = active_dpi_index {
                extra.push(("Active DPI Slot".into(), idx.to_string()));
            }

            if let Ok(raw) = features::f8100_read_sector(
                &mut self.transport,
                active_sec,
                ob_info.sector_size,
                true,
            ) {
                if let Ok(prof) = OnboardProfileSector::new(ob_info.profile_format, raw) {
                    polling_rate_hz = report_rate_byte_to_hz(prof.get_report_rate_byte());
                    dpi_stages = prof.get_dpi_table();
                    default_dpi_index = Some(prof.get_default_dpi_index());
                    dpi_shift_index = Some(prof.get_dpi_shift_index());
                    lighting_effect = prof.get_lighting_effect();
                    idle_lighting = prof.get_idle_lighting_mode();
                    lighting_summary = Some(prof.describe_lighting());

                    let mut macro_sector_cache: HashMap<u16, Vec<u8>> = HashMap::new();
                    let raw_primary: Vec<[u8; 4]> = (0..6)
                        .filter_map(|i| prof.get_button_raw(i).ok())
                        .collect();
                    let raw_gshift: Vec<[u8; 4]> = (0..6)
                        .filter_map(|i| prof.get_g_shift_button_raw(i).ok())
                        .collect();

                    let parsed_primary =
                        self.decode_button_slice(&ob_info, &raw_primary, &mut macro_sector_cache);
                    if parsed_primary.len() == 6 {
                        buttons = parsed_primary;
                    }
                    let parsed_gshift =
                        self.decode_button_slice(&ob_info, &raw_gshift, &mut macro_sector_cache);
                    if parsed_gshift.len() == 6 {
                        g_shift_buttons = parsed_gshift;
                    }
                }
            }
        }

        Ok(DeviceInfo {
            driver: self.driver_name().into(),
            product_name: name,
            vendor_id: self.transport.vendor_id,
            product_id: self.transport.product_id,
            serial: self.transport.serial.clone(),
            hid_path: self.transport.path.clone(),
            onboard_mode,
            active_profile_sector,
            onboard_slots,
            profile_format,
            polling_rate_hz,
            supported_polling_rates: vec![125, 250, 500, 1000],
            current_dpi,
            dpi_range: (200, 8000),
            dpi_stages,
            default_dpi_index,
            dpi_shift_index,
            active_dpi_index,
            button_count: 6,
            buttons,
            g_shift_buttons,
            lighting_effect,
            idle_lighting,
            lighting_summary,
            extra_details: extra,
            caps: crate::driver::DriverCaps::logitech_g203(),
            native_led: None,
            power: None,
        })
    }

    fn set_dpi(&mut self, dpi: u16, slot: Option<u8>, persist: bool) -> Result<()> {
        Self::validate_dpi(dpi)?;

        if !persist {
            return features::f2201_set_sensor_dpi(&mut self.transport, 0, dpi, 0);
        }

        let (info, target_sector, mut profile, migrated) = self.load_writable_profile()?;
        let active_slot = match slot {
            Some(s) => s,
            None => features::f8100_get_active_dpi_index(&mut self.transport)
                .unwrap_or_else(|_| profile.get_default_dpi_index())
                .min(4),
        };
        profile.set_dpi_slot(active_slot, dpi)?;
        profile.set_default_dpi_index(active_slot)?;
        self.commit_profile(&info, target_sector, &mut profile, migrated, None)?;
        let _ = features::f8100_set_active_dpi_index(&mut self.transport, active_slot);
        Ok(())
    }

    fn set_dpi_stages(&mut self, stages: &[u16], default_index: u8) -> Result<()> {
        if stages.is_empty() || stages.len() > 5 {
            return Err(MouseError::InvalidArgument(
                "G203 supports 1 to 5 onboard DPI stages".into(),
            ));
        }
        for &d in stages {
            Self::validate_dpi(d)?;
        }
        if default_index as usize >= stages.len() {
            return Err(MouseError::InvalidArgument(format!(
                "Default DPI slot {default_index} out of range for {} stages",
                stages.len()
            )));
        }
        let (info, target_sector, mut profile, migrated) = self.load_writable_profile()?;
        profile.set_dpi_table(stages)?;
        profile.set_default_dpi_index(default_index)?;
        self.commit_profile(&info, target_sector, &mut profile, migrated, None)?;
        let _ = features::f8100_set_active_dpi_index(&mut self.transport, default_index);
        Ok(())
    }

    fn set_polling_rate(&mut self, hz: u16) -> Result<()> {
        let rate_ms = hz_to_report_rate_byte(hz)?;
        let (info, target_sector, mut profile, migrated) = self.load_writable_profile()?;
        profile.set_report_rate_hz(hz)?;
        self.commit_profile(&info, target_sector, &mut profile, migrated, None)?;
        // Also apply live if the device additionally exposes legacy 0x8060.
        let _ = features::f8060_set_report_rate_ms(&mut self.transport, rate_ms);
        Ok(())
    }

    fn set_lighting(&mut self, effect: LightingEffect, persist: bool) -> Result<()> {
        if !persist {
            return self.apply_live_lighting(effect);
        }
        let (info, target_sector, mut profile, migrated) = self.load_writable_profile()?;
        let idle = profile.get_idle_lighting_mode();
        self.commit_profile(
            &info,
            target_sector,
            &mut profile,
            migrated,
            Some((effect, idle)),
        )?;
        Ok(())
    }

    fn preview_lighting(&mut self, effect: LightingEffect) -> Result<()> {
        self.apply_live_lighting(effect)
    }

    fn enter_rgb_preview_session(&mut self) -> Result<()> {
        self.enter_host_rgb_session()
    }

    fn send_rgb_zones_frame(&mut self, zones: [RgbColor; 3]) -> Result<()> {
        if self.transport.find_feature(FEAT_RGB_ZONES)?.is_some() {
            self.send_8081_zones_with_retry(zones)
        } else {
            self.apply_three_zone_live(zones, false)
        }
    }

    fn apply_three_zone_overlay(&mut self, zones: [RgbColor; 3]) -> Result<()> {
        self.apply_three_zone_live(zones, false)?;
        std::thread::sleep(Duration::from_millis(35));
        let _ = self.send_rgb_zones_frame(zones);
        Ok(())
    }

    fn sync_lighting_runtime(
        &mut self,
        effect: LightingEffect,
        idle: IdleLightingMode,
    ) -> Result<()> {
        self.restore_onboard_mode()?;
        std::thread::sleep(Duration::from_millis(20));
        self.apply_rgb_canonical(effect, idle)
    }

    fn set_request_timeout(&mut self, ms: u64) {
        self.transport.set_timeout_ms(ms);
    }

    fn restore_runtime(
        &mut self,
        effect: LightingEffect,
        idle: IdleLightingMode,
        resync_nv: bool,
    ) -> Result<()> {
        if resync_nv {
            return self.sync_lighting_runtime(effect, idle);
        }
        // Boot-time fast path: the mouse already booted from its NV EEPROM / Flash profile, so only
        // the RAM-only state must be fixed up. No EEPROM write, no active-profile reload (both
        // cause visible LED flicker and, for the EEPROM, wear on every plug-in).
        if matches!(
            features::f8100_get_onboard_mode(&mut self.transport),
            Ok(OnboardMode::Host)
        ) {
            features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        match effect {
            LightingEffect::ThreeZone {
                left,
                center,
                right,
            } => {
                let zones = [left, center, right];
                self.apply_three_zone_live(zones, false)?;
                std::thread::sleep(Duration::from_millis(35));
                let _ = self.send_rgb_zones_frame(zones);
                eprintln!(
                    "[mousectl][restore] 3 Zonas aplicadas via 0x8081 ({left} | {center} | {right}) em Onboard mode."
                );
            }
            _ => {
                if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some()
                    && features::f8071_get_sw_control(&mut self.transport).unwrap_or(0)
                        != features::SW_CTRL_FW
                {
                    features::f8071_set_sw_control(&mut self.transport, false)?;
                    eprintln!("[mousectl][restore] SW control liberado; efeito nativo do EEPROM ativo.");
                }
            }
        }
        Ok(())
    }

    fn guard_tick(&mut self, zones: [RgbColor; 3], force_resend: bool) -> Result<GuardAction> {
        if matches!(
            features::f8100_get_onboard_mode(&mut self.transport),
            Ok(OnboardMode::Host)
        ) {
            return Ok(GuardAction::Skipped);
        }
        let sw = features::f8071_get_sw_control(&mut self.transport)?;
        if sw != features::SW_CTRL_ALL {
            self.apply_three_zone_live(zones, false)?;
            std::thread::sleep(Duration::from_millis(35));
            let _ = self.send_rgb_zones_frame(zones);
            return Ok(GuardAction::Reasserted);
        }
        if force_resend {
            self.send_rgb_zones_frame(zones)?;
            return Ok(GuardAction::Resent);
        }
        Ok(GuardAction::Idle)
    }

    fn finish_preview(&mut self, committed: Option<LightingEffect>) -> Result<()> {
        self.restore_onboard_mode()?;
        if let Some(LightingEffect::ThreeZone {
            left,
            center,
            right,
        }) = committed
        {
            // restore_onboard_mode() hands the LEDs back to the firmware, which shows the NV
            // fallback colour; the saved 3-Zone palette is RAM-only, so put it back.
            std::thread::sleep(Duration::from_millis(30));
            self.apply_three_zone_overlay([left, center, right])?;
        }
        Ok(())
    }

    fn restore_onboard_mode(&mut self) -> Result<()> {
        if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            let _ = features::f8071_set_sw_control(&mut self.transport, false);
        }
        features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard)?;
        if let Ok(active_sec) = features::f8100_get_active_profile(&mut self.transport) {
            let _ = features::f8100_set_active_profile(&mut self.transport, active_sec);
        }
        Ok(())
    }

    fn set_onboard_mode(&mut self, onboard: bool) -> Result<()> {
        let mode = if onboard {
            if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
                let _ = features::f8071_set_sw_control(&mut self.transport, false);
            }
            OnboardMode::Onboard
        } else {
            OnboardMode::Host
        };
        features::f8100_set_onboard_mode(&mut self.transport, mode)
    }

    fn select_profile_slot(&mut self, sector: u16) -> Result<()> {
        let info = features::f8100_get_info(&mut self.transport)?;
        if sector < 0x0100 {
            // If this Flash slot is still blank/unformatted, initialize it by cloning the active profile.
            let valid_existing =
                features::f8100_read_sector(&mut self.transport, sector, info.sector_size, true)
                    .is_ok();
            if !valid_existing {
                let active_sec = features::f8100_get_active_profile(&mut self.transport)?;
                let raw = features::f8100_read_sector(
                    &mut self.transport,
                    active_sec,
                    info.sector_size,
                    true,
                )?;
                let mut cloned = OnboardProfileSector::new(info.profile_format, raw)?;
                cloned.bump_write_counter();
                cloned.recalculate_crc();
                features::f8100_write_sector(&mut self.transport, sector, &cloned.bytes)?;
            }
            self.ensure_directory_entry(&info, sector, true)?;
        }
        if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            let _ = features::f8071_set_sw_control(&mut self.transport, false);
        }
        features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard)?;
        std::thread::sleep(Duration::from_millis(20));
        features::f8100_set_active_profile(&mut self.transport, sector)?;
        std::thread::sleep(Duration::from_millis(15));
        if let Ok(raw) =
            features::f8100_read_sector(&mut self.transport, sector, info.sector_size, true)
        {
            if let Ok(prof) = OnboardProfileSector::new(info.profile_format, raw) {
                if let Some(eff) = prof.get_lighting_effect() {
                    let _ = self.apply_rgb_canonical(eff, prof.get_idle_lighting_mode());
                }
            }
        }
        Ok(())
    }

    fn apply_onboard_profile(&mut self, config: &OnboardProfileConfig) -> Result<()> {
        if config.dpi_stages.is_empty() || config.dpi_stages.len() > 5 {
            return Err(MouseError::InvalidArgument(
                "G203 supports 1 to 5 onboard DPI stages".into(),
            ));
        }
        for &d in &config.dpi_stages {
            Self::validate_dpi(d)?;
        }
        if config.default_dpi_index as usize >= config.dpi_stages.len() {
            return Err(MouseError::InvalidArgument(format!(
                "Default DPI slot {} out of range for {} stages",
                config.default_dpi_index,
                config.dpi_stages.len()
            )));
        }
        let shift_idx = if (config.dpi_shift_index as usize) < config.dpi_stages.len() {
            config.dpi_shift_index
        } else {
            0
        };
        let rate_ms = hz_to_report_rate_byte(config.polling_rate_hz)?;

        let (info, target_sector, mut profile, update_dir) =
            self.load_writable_profile_for_sector(config.target_sector)?;
        profile.set_dpi_table(&config.dpi_stages)?;
        profile.set_default_dpi_index(config.default_dpi_index)?;
        profile.set_dpi_shift_index(shift_idx)?;
        profile.set_report_rate_hz(config.polling_rate_hz)?;

        // Start macro sectors AFTER all reserved profile slots so macros never overwrite another profile!
        let mut next_macro_sector: u16 = u16::from(info.profile_count.max(1)) + 1;
        if let Some(buttons) = &config.buttons {
            self.write_button_layer(
                &info,
                target_sector,
                &mut profile,
                buttons,
                false,
                &mut next_macro_sector,
            )?;
        }
        if let Some(g_shift) = &config.g_shift_buttons {
            self.write_button_layer(
                &info,
                target_sector,
                &mut profile,
                g_shift,
                true,
                &mut next_macro_sector,
            )?;
        }

        self.commit_profile(
            &info,
            target_sector,
            &mut profile,
            update_dir,
            Some((config.lighting, config.idle_lighting)),
        )?;
        let _ = features::f8100_set_active_dpi_index(&mut self.transport, config.default_dpi_index);
        let _ = features::f8060_set_report_rate_ms(&mut self.transport, rate_ms);

        Ok(())
    }
}
