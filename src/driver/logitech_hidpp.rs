use crate::driver::hidpp::features::{
    self, FeatureCatalog, OnboardMode, OnboardProfilesInfo, FEAT_COLOR_LED_EFFECTS,
    FEAT_ONBOARD_PROFILES, FEAT_RGB_EFFECTS, FEAT_RGB_ZONES,
};
use crate::driver::hidpp::profile::{
    decode_button_record, decode_macro_sector, encode_button_record, encode_effect_11b,
    encode_macro_sector, hz_to_onboard_rate_byte, parse_directory, report_rate_byte_to_hz,
    serialize_directory, three_zone_primary_color, DecodedButtonRecord, DirectoryEntry,
    OnboardProfileSector,
};
use crate::driver::hidpp::receiver;
use crate::driver::hidpp::{
    HidppTransport, DEVICE_INDEX_WIRED, HIDPP_USAGE_PAGE, LOGITECH_VID,
};
use crate::driver::oem_1d57::protocol::Battery;
use crate::driver::{
    default_logitech_buttons, ButtonAction, DetectedMouse, DeviceInfo, DriverCaps, GuardAction,
    IdleLightingMode, LightingEffect, MouseDriver, OnboardProfileConfig, OnboardSlotInfo,
    RgbColor,
};
use crate::error::{MouseError, Result};
use hidapi::HidApi;
use std::collections::HashMap;
use std::time::Duration;

/// Driver identifier preserved for Logitech G102/G203 Prodigy & LIGHTSYNC compatibility.
pub const DRIVER_G203: &str = "logitech-g203";
/// Driver identifier for generalized Logitech HID++ 2.0 mice & LIGHTSPEED receivers.
pub const DRIVER_HIDPP: &str = "logitech-hidpp";

/// Logitech G203 / G102 Prodigy USB PID.
pub const PID_G203_PRODIGY: u16 = 0xC084;
/// Logitech G203 / G102 LIGHTSYNC USB PID (confirmed on connected hardware).
pub const PID_G203_LIGHTSYNC: u16 = 0xC092;

pub const SUPPORTED_WIRED_PIDS: &[(u16, &str)] = &[
    (PID_G203_PRODIGY, "Logitech G102/G203 Prodigy"),
    (PID_G203_LIGHTSYNC, "Logitech G102/G203 LIGHTSYNC"),
    (0xC083, "Logitech G403 Prodigy"),
    (0xC08F, "Logitech G403 HERO"),
    (0xC08B, "Logitech G502 HERO"),
    (0xC08D, "Logitech G502 HERO SE / LIGHTSPEED"),
    (0xC099, "Logitech G502 X"),
    (0xC09B, "Logitech G502 X Plus"),
    (0xC085, "Logitech G Pro"),
    (0xC08C, "Logitech G Pro HERO"),
    (0xC088, "Logitech G Pro Wireless"),
    (0xC094, "Logitech G Pro X Superlight"),
    (0xC09D, "Logitech G Pro X Superlight 2"),
    (0xC087, "Logitech G703 LIGHTSPEED"),
    (0xC090, "Logitech G703 HERO"),
    (0xC086, "Logitech G903 LIGHTSPEED"),
    (0xC091, "Logitech G903 HERO"),
    (0xC093, "Logitech G303 Shroud Edition"),
];

pub fn is_logitech_driver(name: &str) -> bool {
    matches!(name, DRIVER_G203 | DRIVER_HIDPP)
}

pub fn driver_name_for_pid(pid: u16) -> &'static str {
    if pid == PID_G203_PRODIGY || pid == PID_G203_LIGHTSYNC {
        DRIVER_G203
    } else {
        DRIVER_HIDPP
    }
}

pub fn model_hint(pid: u16) -> Option<&'static str> {
    SUPPORTED_WIRED_PIDS
        .iter()
        .find(|(p, _)| *p == pid)
        .map(|(_, name)| *name)
        .or_else(|| receiver::receiver_hint(pid))
}

fn is_hidpp_interface(dev: &hidapi::DeviceInfo, pid: u16) -> bool {
    dev.usage_page() == HIDPP_USAGE_PAGE
        || (dev.usage_page() == 0
            && (dev.interface_number() == 1
                || (receiver::is_receiver_pid(pid) && dev.interface_number() == 2)))
}

/// Detect all connected Logitech HID++ 2.0 mice and LIGHTSPEED receivers.
pub fn detect(api: &HidApi) -> Vec<DetectedMouse> {
    let mut results = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for dev in api.device_list() {
        if dev.vendor_id() != LOGITECH_VID {
            continue;
        }
        let pid = dev.product_id();
        let Some(hint) = model_hint(pid) else {
            continue;
        };
        if !is_hidpp_interface(dev, pid) {
            continue;
        }
        let path = dev.path().to_string_lossy().into_owned();
        if !seen_paths.insert(path.clone()) {
            continue;
        }
        results.push(DetectedMouse {
            driver_name: driver_name_for_pid(pid),
            model_hint: hint,
            vendor_id: dev.vendor_id(),
            product_id: pid,
            usage_page: dev.usage_page(),
            interface_number: dev.interface_number(),
            path,
            product_string: dev.product_string().unwrap_or(hint).to_string(),
        });
    }
    results
}

pub fn try_open(
    api: &HidApi,
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    hold_hw_lock: bool,
) -> Result<Option<LogitechHidppDriver>> {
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
        let pid = dev.product_id();
        let Some(hint) = model_hint(pid) else {
            continue;
        };
        if let Some(want_pid) = filter_pid {
            if pid != want_pid {
                continue;
            }
        }
        if !is_hidpp_interface(dev, pid) {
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
            .unwrap_or(hint)
            .to_string();
        let serial = dev.serial_number().map(|s| s.to_string());
        let mut transport = match HidppTransport::open_with_index(
            api,
            dev.vendor_id(),
            pid,
            &path,
            product_name,
            serial,
            DEVICE_INDEX_WIRED,
        ) {
            Ok(transport) => transport,
            Err(e) => {
                crate::driver::keep_failure(&mut failure, e);
                continue;
            }
        };

        if receiver::is_receiver_pid(pid) {
            let (probed, any_offline) = receiver::probe_first_active_slot(&mut transport);
            match probed {
                Some(slot) => {
                    transport.set_dev_index(slot.dev_index);
                    if let Some(name) = slot.name.filter(|n| !n.trim().is_empty()) {
                        transport.product_name = name;
                    }
                }
                None => {
                    if any_offline {
                        crate::driver::keep_failure(
                            &mut failure,
                            MouseError::Protocol(
                                "Mouse Logitech LIGHTSPEED em sleep ou fora do alcance do receptor (mova o mouse e tente novamente)"
                                    .into(),
                            ),
                        );
                    }
                    continue;
                }
            }
        }

        let mut driver = LogitechHidppDriver {
            transport,
            driver_name: driver_name_for_pid(pid),
            catalog: FeatureCatalog::default(),
            dpi_range: (200, 8000),
            dpi_step: 50,
            supported_polling_rates: vec![125, 250, 500, 1000],
            caps: DriverCaps::logitech_g203(),
            _hw_lock: hw_lock,
        };
        // Tolerate transient boot errors during `--restore-last` on initial open; `info()` retries
        // discovery with the caller's configured timeout.
        let _ = driver.discover_capabilities();
        return Ok(Some(driver));
    }
    failure.map_or(Ok(None), Err)
}

pub struct LogitechHidppDriver {
    transport: HidppTransport,
    driver_name: &'static str,
    catalog: FeatureCatalog,
    dpi_range: (u16, u16),
    dpi_step: u16,
    supported_polling_rates: Vec<u16>,
    caps: DriverCaps,
    _hw_lock: Option<crate::hwlock::HwLock>,
}

fn format_hex_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl LogitechHidppDriver {
    /// Discover supported HID++ 2.0 features, DPI range/step, polling rates, and onboard capabilities.
    fn discover_capabilities(&mut self) -> Result<()> {
        let catalog = FeatureCatalog::discover(&mut self.transport)?;

        let dpi_caps = if catalog.extended_dpi.is_some() {
            match features::f2202_get_sensor_dpi_range(&mut self.transport, 0).ok().flatten() {
                Some(c) => Some(c),
                None if catalog.adjustable_dpi.is_some() => {
                    features::f2201_get_sensor_dpi_list(&mut self.transport, 0).ok().flatten()
                }
                None => None,
            }
        } else if catalog.adjustable_dpi.is_some() {
            features::f2201_get_sensor_dpi_list(&mut self.transport, 0).ok().flatten()
        } else {
            None
        };
        if let Some(c) = dpi_caps {
            self.dpi_range = (c.min, c.max);
            self.dpi_step = c.step.max(1);
        } else {
            self.dpi_range = (200, 8000);
            self.dpi_step = 50;
        }

        let mut rates = if catalog.report_rate_ext.is_some() {
            features::f8061_get_report_rate_list(&mut self.transport).unwrap_or_default()
        } else if catalog.report_rate.is_some() {
            features::f8060_get_report_rate_list(&mut self.transport).unwrap_or_default()
        } else {
            Vec::new()
        };
        if rates.is_empty() {
            rates = vec![125, 250, 500, 1000];
        }
        self.supported_polling_rates = rates;

        let ob_info = if catalog.has_onboard_profiles() {
            features::f8100_get_info(&mut self.transport).ok()
        } else {
            None
        };

        self.caps = catalog.to_driver_caps(ob_info.as_ref(), self.dpi_step);
        self.catalog = catalog;
        Ok(())
    }

    fn validate_dpi(&self, dpi: u16) -> Result<()> {
        let (min, max) = self.dpi_range;
        if !(min..=max).contains(&dpi) {
            return Err(MouseError::InvalidArgument(format!(
                "DPI must be between {min} and {max} for this device (got {dpi})"
            )));
        }
        Ok(())
    }

    fn validate_polling_rate(&self, hz: u16) -> Result<()> {
        if !self.supported_polling_rates.is_empty() && !self.supported_polling_rates.contains(&hz) {
            return Err(MouseError::InvalidArgument(format!(
                "Unsupported polling rate {hz} Hz (supported: {:?})",
                self.supported_polling_rates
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
    /// CLI (`mousectl rgb ...`), slot switching (`select_profile_slot`), and `--restore-last`.
    fn apply_rgb_canonical(
        &mut self,
        effect: LightingEffect,
        idle: IdleLightingMode,
    ) -> Result<()> {
        if !self.catalog.has_rgb() {
            return Ok(());
        }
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
            if self.catalog.has_three_zone() {
                let fallback = three_zone_primary_color(left, center, right);
                std::thread::sleep(Duration::from_millis(30));
                self.apply_three_zone_overlay([left, center, right])?;
                let sw_state = features::f8071_get_sw_control(&mut self.transport).ok();
                eprintln!(
                    "[mousectl][flash] ThreeZone ativo via 0x8081 ({left} | {center} | {right}), sw_ctrl={sw_state:?}, fallback Flash/EEPROM={fallback}"
                );
            }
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

        let has_rgb = self.catalog.has_rgb();
        let has_8071 = self.catalog.rgb_effects.is_some();

        let (effective_lighting, effective_idle) = if has_rgb {
            if let Some((eff, idle)) = lighting_override {
                let effect_11b = encode_effect_11b(eff, false);
                let is_multi = if has_8071 {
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
            }
        } else {
            (LightingEffect::Off, IdleLightingMode::DimHalf)
        };

        profile.bump_write_counter();
        profile.recalculate_crc();

        let len = profile.bytes.len();
        let expected_crc = u16::from_be_bytes([profile.bytes[len - 2], profile.bytes[len - 1]]);

        // 0. Ensure Onboard Mode before flashing (matching Logitech OMM, which writes 0x8100
        //    in Onboard Mode rather than while a Host Mode RGB preview session is active).
        if has_8071 {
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

        let wc_off = if profile.format >= 6 { 0x23 } else { 0x12 };
        let write_counter = if readback.len() >= wc_off + 2 {
            u16::from_le_bytes([readback[wc_off], readback[wc_off + 1]])
        } else {
            0
        };
        eprintln!(
            "[mousectl][flash] sector={target_sector:#06x} len={len} wc={write_counter} crc_written=0x{expected_crc:04X} crc_readback=0x{readback_crc:04X} match={exact_match}"
        );
        if has_rgb && len >= 0xE6 {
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
        if has_8071 {
            if let Err(e) = features::f8071_set_sw_control(&mut self.transport, false) {
                eprintln!("[mousectl][flash] aviso: f8071_set_sw_control(false) falhou: {e}");
            }
        }
        features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard)?;
        std::thread::sleep(Duration::from_millis(20));
        features::f8100_set_active_profile(&mut self.transport, target_sector)?;
        std::thread::sleep(Duration::from_millis(15));

        // 5. Canonical RGB runtime & `0x8071` NV EEPROM persistence (and `0x8081` overlay for ThreeZone).
        if has_rgb {
            if let Err(e) = self.apply_rgb_canonical(effective_lighting, effective_idle) {
                eprintln!("[mousectl][flash] aviso: falha no pipeline RGB canônico: {e}");
            }
        }

        let final_mode = features::f8100_get_onboard_mode(&mut self.transport).ok();
        let final_sec = features::f8100_get_active_profile(&mut self.transport).ok();
        let final_sw = if has_8071 {
            features::f8071_get_sw_control(&mut self.transport).ok()
        } else {
            None
        };
        eprintln!(
            "[mousectl][flash] commit concluído: mode={final_mode:?} active_sector={} sw_ctrl={final_sw:?}",
            final_sec
                .map(|s| format!("{s:#06x}"))
                .unwrap_or_else(|| "err".into())
        );
        Ok(())
    }

    /// Prepare the mouse for direct `0x8081` live RGB streaming:
    /// 1. Switch `0x8100` to Host Mode (`2`).
    /// 2. Wait 45 ms for the MCU to finish switching away from the Onboard LED engine.
    /// 3. Enable `0x8071` SW control (`[0x01, 0x01, 0x00]`) with automatic retry.
    fn enter_host_rgb_session(&mut self) -> Result<()> {
        if !self.catalog.has_rgb() {
            return Ok(());
        }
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
    /// Waits 45 ms after switching to Host Mode so the MCU reliably latches the first frame.
    fn apply_live_lighting(&mut self, effect: LightingEffect) -> Result<()> {
        if !self.catalog.has_rgb() {
            return Err(MouseError::UnsupportedFeature(FEAT_RGB_EFFECTS));
        }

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
        let (_, max_slots) = if is_g_shift {
            profile.g_shift_button_table_layout()
        } else {
            profile.button_table_layout()
        };
        for (btn_idx, action) in buttons.iter().take(max_slots).enumerate() {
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

    fn apply_live_polling_rate(&mut self, hz: u16) -> Result<()> {
        if self.catalog.report_rate_ext.is_some() {
            let _ = features::f8061_set_report_rate_hz(&mut self.transport, hz);
        } else if self.catalog.report_rate.is_some() && hz <= 1000 {
            let rate_ms = hz_to_onboard_rate_byte(hz)?;
            let _ = features::f8060_set_report_rate_ms(&mut self.transport, rate_ms);
        }
        Ok(())
    }
}

impl MouseDriver for LogitechHidppDriver {
    fn driver_name(&self) -> &'static str {
        self.driver_name
    }

    fn capabilities(&self) -> DriverCaps {
        self.caps
    }

    fn info(&mut self) -> Result<DeviceInfo> {
        self.discover_capabilities()?;

        let fw_info = if self.catalog.device_info.is_some() {
            features::f0003_get_device_info(&mut self.transport).ok().flatten()
        } else {
            None
        };
        let name = features::get_device_name(&mut self.transport)?
            .unwrap_or_else(|| self.transport.product_name.clone());

        let mut extra = Vec::new();
        let connection_desc = if self.transport.is_wireless_slot() {
            format!("LIGHTSPEED Receptor (slot {})", self.transport.dev_index())
        } else {
            "Cabo USB (0xFF)".to_string()
        };
        extra.push(("Connection".into(), connection_desc));

        if let Some(ref fw) = fw_info {
            if let Some(ref ver) = fw.firmware_version {
                extra.push(("Firmware".into(), ver.clone()));
            }
        }

        for (label, d) in self.catalog.summary_entries() {
            extra.push((
                label.to_string(),
                format!("idx={:#04x} ver={}", d.index, d.version),
            ));
        }

        let current_dpi = if self.catalog.extended_dpi.is_some() {
            features::f2202_get_sensor_dpi(&mut self.transport, 0)
                .ok()
                .or_else(|| {
                    if self.catalog.adjustable_dpi.is_some() {
                        features::f2201_get_sensor_dpi(&mut self.transport, 0)
                            .ok()
                            .map(|(cur, _)| cur)
                    } else {
                        None
                    }
                })
        } else if self.catalog.adjustable_dpi.is_some() {
            features::f2201_get_sensor_dpi(&mut self.transport, 0)
                .ok()
                .map(|(cur, _)| cur)
        } else {
            None
        };

        let battery = if self.catalog.has_battery() {
            match features::read_hidpp_battery(&mut self.transport).ok().flatten() {
                Some(b) => {
                    extra.push((
                        "Bateria".into(),
                        format!("{}% ({})", b.percent, b.status_label),
                    ));
                    Some(Battery {
                        percent: b.percent,
                        charging: b.charging,
                    })
                }
                None => None,
            }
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
        let btn_count = self.caps.button_count;
        let mut buttons = default_logitech_buttons(btn_count);
        let mut g_shift_buttons = if self.caps.supports_g_shift() {
            vec![ButtonAction::Disabled; btn_count]
        } else {
            Vec::new()
        };
        let mut lighting_effect = None;
        let mut idle_lighting = IdleLightingMode::DimHalf;
        let mut lighting_summary = None;

        if self.catalog.has_onboard_profiles() {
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
                    if self.catalog.has_rgb() {
                        lighting_effect = prof.get_lighting_effect();
                        idle_lighting = prof.get_idle_lighting_mode();
                        lighting_summary = Some(prof.describe_lighting());
                    }

                    let mut macro_sector_cache: HashMap<u16, Vec<u8>> = HashMap::new();
                    let raw_primary: Vec<[u8; 4]> = (0..btn_count)
                        .filter_map(|i| prof.get_button_raw(i).ok())
                        .collect();
                    let raw_gshift: Vec<[u8; 4]> = (0..btn_count)
                        .filter_map(|i| prof.get_g_shift_button_raw(i).ok())
                        .collect();

                    let parsed_primary =
                        self.decode_button_slice(&ob_info, &raw_primary, &mut macro_sector_cache);
                    if parsed_primary.len() == btn_count {
                        buttons = parsed_primary;
                    }
                    let parsed_gshift =
                        self.decode_button_slice(&ob_info, &raw_gshift, &mut macro_sector_cache);
                    if parsed_gshift.len() == btn_count {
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
            supported_polling_rates: self.supported_polling_rates.clone(),
            current_dpi,
            dpi_range: self.dpi_range,
            dpi_stages,
            default_dpi_index,
            dpi_shift_index,
            active_dpi_index,
            button_count: btn_count,
            buttons,
            g_shift_buttons,
            lighting_effect,
            idle_lighting,
            lighting_summary,
            extra_details: extra,
            caps: self.caps,
            native_led: None,
            power: None,
            battery,
        })
    }

    fn set_dpi(&mut self, dpi: u16, slot: Option<u8>, persist: bool) -> Result<()> {
        let _ = self.discover_capabilities();
        self.validate_dpi(dpi)?;

        if !persist {
            if self.catalog.extended_dpi.is_some() {
                return features::f2202_set_sensor_dpi(&mut self.transport, 0, dpi);
            }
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
        let _ = self.discover_capabilities();
        if stages.is_empty() || stages.len() > 5 {
            return Err(MouseError::InvalidArgument(
                "Logitech onboard profiles support 1 to 5 DPI stages".into(),
            ));
        }
        for &d in stages {
            self.validate_dpi(d)?;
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
        let _ = self.discover_capabilities();
        self.validate_polling_rate(hz)?;
        let _ = hz_to_onboard_rate_byte(hz)?;

        if self.catalog.has_onboard_profiles() {
            let (info, target_sector, mut profile, migrated) = self.load_writable_profile()?;
            profile.set_report_rate_hz(hz)?;
            self.commit_profile(&info, target_sector, &mut profile, migrated, None)?;
            self.apply_live_polling_rate(hz)?;
            Ok(())
        } else {
            self.apply_live_polling_rate(hz)
        }
    }

    fn set_lighting(&mut self, effect: LightingEffect, persist: bool) -> Result<()> {
        let _ = self.discover_capabilities();
        if !self.catalog.has_rgb() {
            return Err(MouseError::UnsupportedFeature(FEAT_RGB_EFFECTS));
        }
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
        if !self.catalog.has_rgb() {
            return Ok(());
        }
        if self.transport.find_feature(FEAT_RGB_ZONES)?.is_some() {
            self.send_8081_zones_with_retry(zones)
        } else {
            self.apply_three_zone_live(zones, false)
        }
    }

    fn apply_three_zone_overlay(&mut self, zones: [RgbColor; 3]) -> Result<()> {
        if !self.catalog.has_three_zone() {
            return Ok(());
        }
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
        if !self.catalog.has_rgb() {
            return Ok(());
        }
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
        let _ = self.discover_capabilities();
        if !self.catalog.has_rgb() {
            return Ok(());
        }
        if resync_nv {
            return self.sync_lighting_runtime(effect, idle);
        }
        // Boot-time fast path: the mouse already booted from its NV EEPROM / Flash profile, so only
        // the RAM-only state must be fixed up.
        if self.catalog.has_onboard_profiles()
            && matches!(
                features::f8100_get_onboard_mode(&mut self.transport),
                Ok(OnboardMode::Host)
            )
        {
            features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard)?;
            std::thread::sleep(Duration::from_millis(20));
        }
        match effect {
            LightingEffect::ThreeZone {
                left,
                center,
                right,
            } if self.catalog.has_three_zone() => {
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
        if !self.catalog.has_three_zone() {
            return Ok(GuardAction::Idle);
        }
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
            if self.catalog.has_three_zone() {
                std::thread::sleep(Duration::from_millis(30));
                self.apply_three_zone_overlay([left, center, right])?;
            }
        }
        Ok(())
    }

    fn restore_onboard_mode(&mut self) -> Result<()> {
        if self.transport.find_feature(FEAT_RGB_EFFECTS)?.is_some() {
            let _ = features::f8071_set_sw_control(&mut self.transport, false);
        }
        if self.catalog.has_onboard_profiles() {
            features::f8100_set_onboard_mode(&mut self.transport, OnboardMode::Onboard)?;
            if let Ok(active_sec) = features::f8100_get_active_profile(&mut self.transport) {
                let _ = features::f8100_set_active_profile(&mut self.transport, active_sec);
            }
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
        if self.catalog.has_rgb() {
            if let Ok(raw) =
                features::f8100_read_sector(&mut self.transport, sector, info.sector_size, true)
            {
                if let Ok(prof) = OnboardProfileSector::new(info.profile_format, raw) {
                    if let Some(eff) = prof.get_lighting_effect() {
                        let _ = self.apply_rgb_canonical(eff, prof.get_idle_lighting_mode());
                    }
                }
            }
        }
        Ok(())
    }

    fn apply_onboard_profile(&mut self, config: &OnboardProfileConfig) -> Result<()> {
        let _ = self.discover_capabilities();
        if config.dpi_stages.is_empty() || config.dpi_stages.len() > 5 {
            return Err(MouseError::InvalidArgument(
                "Logitech onboard profiles support 1 to 5 DPI stages".into(),
            ));
        }
        for &d in &config.dpi_stages {
            self.validate_dpi(d)?;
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
        self.validate_polling_rate(config.polling_rate_hz)?;
        let _ = hz_to_onboard_rate_byte(config.polling_rate_hz)?;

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

        let lighting_override = self
            .catalog
            .has_rgb()
            .then_some((config.lighting, config.idle_lighting));
        self.commit_profile(
            &info,
            target_sector,
            &mut profile,
            update_dir,
            lighting_override,
        )?;
        let _ = features::f8100_set_active_dpi_index(&mut self.transport, config.default_dpi_index);
        self.apply_live_polling_rate(config.polling_rate_hz)?;

        Ok(())
    }
}
