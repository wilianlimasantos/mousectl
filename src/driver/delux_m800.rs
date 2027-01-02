//! Experimental Delux M800 Mini / Mini 1 / Mini 2 driver for the `1D57:FA65` 4K/8K dongle.
//!
//! Unlike wired (`1D57:FA29/FA2A/FA2B`) and 1K dongle (`1D57:FA60`) connections handled by
//! `oem_1d57`, the `FA65` 4K/8K receiver sends 65-byte Output Reports (`hid_write`) on
//! `UsagePage 0xFF00, Usage 1` wrapping the inner OEM report in `[0x04, len + 5, 0x00, ..., csum_be]`,
//! and receives `0x03` notifications/ACKs on `UsagePage 0x000A, Usage 0`.

use crate::driver::attack_shark_x11_buttons::{self as buttons, ButtonMap};
#[allow(unused_imports)]
pub use crate::driver::oem_1d57::models::{
    BT_PID_M800_MINI, BT_PID_M800_MINI_1, BT_PID_M800_MINI_2, BT_VID, DELUX_M800_CAPS,
    DRIVER_M800_MINI, DRIVER_M800_MINI_1, DRIVER_M800_MINI_2, MODEL_BYTE_M800_MINI,
    MODEL_BYTE_M800_MINI_1, MODEL_BYTE_M800_MINI_2, PID_DONGLE, PID_M800_MINI_1_WIRED,
    PID_M800_MINI_2_WIRED, PID_M800_MINI_WIRED, SPEC_M800_MINI, SPEC_M800_MINI_1, SPEC_M800_MINI_2,
    VID,
};
use crate::driver::oem_1d57::models::{ModelSpec, PollingEncoding, STAGE_COUNT};
#[allow(unused_imports)]
pub use crate::driver::oem_1d57::protocol::{
    decode_dual_nibble_polling, encode_dual_nibble_polling, polling_report_dual_nibble, POLLING_8K,
};
use crate::driver::oem_1d57::protocol::{
    check_power_for, extract_model_byte, hex, parse_battery_event, parse_write_ack, polling_hz,
    polling_report, Battery, DpiReport, LightReport, DPI_LEN, LIGHT_LEN, POLLING, POLLING_LEN,
    REPORT_DPI, REPORT_LIGHT, REPORT_POLLING,
};
use crate::driver::oem_1d57::{
    backup_once, load_cached_reports, on_off, preferred_model, save_cached_reports,
};
use crate::driver::{
    DetectedMouse, DeviceInfo, DriverCaps, IdleLightingMode, LightingEffect, MouseDriver,
    NativeLighting, OnboardProfileConfig, PowerSettings,
};
use crate::error::{MouseError, Result};
use hidapi::{HidApi, HidDevice};
use std::time::{Duration, Instant};

pub const PID_DONGLE_4K: u16 = 0xFA65;
pub const USAGE_PAGE_4K_WRITE: u16 = 0xFF00;
pub const USAGE_4K_WRITE: u16 = 0x0001;
pub const USAGE_PAGE_4K_OSD: u16 = 0x000A;
pub const USAGE_4K_OSD: u16 = 0x0000;

pub const REPORT_4K_LEN: usize = 65;
pub const REPORT_4K_OUTER_ID: u8 = 0x04;
const DONGLE_4K_PROBE_MS: u64 = 150;
const DONGLE_4K_SETTLE_MS: u64 = 500;
const DONGLE_4K_MACRO_SETTLE_MS: u64 = 200;

/// Big-endian 16-bit wrapping byte sum used by the `FA65` 65-byte outer envelope.
pub fn checksum_be(bytes: &[u8]) -> [u8; 2] {
    let sum = bytes
        .iter()
        .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)));
    sum.to_be_bytes()
}

/// Wrap an inner OEM report (`0x04`, `0x05`, `0x06`, `0x08`, `0x0C`) into a 65-byte `FA65` Output Report:
/// `[0x04, inner.len() + 5, 0x00, inner..., checksum_be(bytes[..3 + inner.len()]), 0x00...]`.
pub fn wrap_4k_report(inner: &[u8]) -> Result<[u8; REPORT_4K_LEN]> {
    if inner.is_empty() || inner.len() > REPORT_4K_LEN - 5 {
        return Err(MouseError::InvalidArgument(format!(
            "4K/8K inner report length must be 1..={}, got {}",
            REPORT_4K_LEN - 5,
            inner.len()
        )));
    }
    let mut out = [0u8; REPORT_4K_LEN];
    out[0] = REPORT_4K_OUTER_ID;
    out[1] = (inner.len() + 5) as u8;
    out[2] = 0x00;
    let end = 3 + inner.len();
    out[3..end].copy_from_slice(inner);
    let csum = checksum_be(&out[..end]);
    out[end..end + 2].copy_from_slice(&csum);
    Ok(out)
}

/// Split an 83-byte/131-byte macro report (`0x09`) into the 2 Output Reports used by `FA65`:
/// - Frame 0: `[0x04, 0x40, 0x00]` + `report[0..59]` at `[3..62]` + BE checksum at `[62..64]`.
/// - Frame 1: `[0x04, 0x39, 0x01]` + `report[59..111]` at `[3..55]` + BE checksum at `[55..57]`.
pub fn wrap_4k_macro(report: &[u8; buttons::MACRO_LEN]) -> [[u8; REPORT_4K_LEN]; 2] {
    let mut out = [[0u8; REPORT_4K_LEN]; 2];

    out[0][..3].copy_from_slice(&[REPORT_4K_OUTER_ID, 0x40, 0x00]);
    out[0][3..62].copy_from_slice(&report[..59]);
    let csum0 = checksum_be(&out[0][..62]);
    out[0][62..64].copy_from_slice(&csum0);

    out[1][..3].copy_from_slice(&[REPORT_4K_OUTER_ID, 0x39, 0x01]);
    out[1][3..55].copy_from_slice(&report[59..111]);
    let csum1 = checksum_be(&out[1][..55]);
    out[1][55..57].copy_from_slice(&csum1);

    out
}

fn is_write_interface(dev: &hidapi::DeviceInfo) -> bool {
    dev.vendor_id() == VID
        && dev.product_id() == PID_DONGLE_4K
        && dev.usage_page() == USAGE_PAGE_4K_WRITE
        && dev.usage() == USAGE_4K_WRITE
}

fn is_osd_interface(dev: &hidapi::DeviceInfo) -> bool {
    dev.vendor_id() == VID
        && dev.product_id() == PID_DONGLE_4K
        && dev.usage_page() == USAGE_PAGE_4K_OSD
        && dev.usage() == USAGE_4K_OSD
}

fn resolve_4k_spec_static(product_string: Option<&str>) -> &'static ModelSpec {
    if let Some(spec) = preferred_model()
        .filter(|m| m.is_delux())
        .map(ModelSpec::for_model)
    {
        return spec;
    }
    if let Some(spec) = product_string
        .and_then(ModelSpec::from_product_string)
        .filter(|s| s.model.is_delux())
    {
        return spec;
    }
    &SPEC_M800_MINI
}

fn probe_4k_spec(osd: Option<&HidDevice>, product_string: Option<&str>) -> &'static ModelSpec {
    if let Some(spec) = preferred_model()
        .filter(|m| m.is_delux())
        .map(ModelSpec::for_model)
    {
        return spec;
    }
    if let Some(spec) = product_string
        .and_then(ModelSpec::from_product_string)
        .filter(|s| s.model.is_delux())
    {
        return spec;
    }
    if let Some(dev) = osd {
        let deadline = Instant::now() + Duration::from_millis(DONGLE_4K_PROBE_MS);
        let mut buf = [0u8; 16];
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match dev.read_timeout(&mut buf, left.as_millis().max(1) as i32) {
                Ok(n) if n >= 3 => {
                    if let Some(spec) = extract_model_byte(&buf[..n])
                        .and_then(ModelSpec::from_model_byte)
                        .filter(|s| s.model.is_delux())
                    {
                        return spec;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    &SPEC_M800_MINI
}

fn open_osd_device(api: &HidApi) -> Option<HidDevice> {
    api.device_list()
        .find(|d| is_osd_interface(d))
        .and_then(|d| d.open_device(api).ok())
}

pub fn detect(api: &HidApi) -> Vec<DetectedMouse> {
    let mut seen = std::collections::HashSet::new();
    api.device_list()
        .filter(|d| is_write_interface(d))
        .filter_map(|dev| {
            let path = dev.path().to_string_lossy().into_owned();
            if !seen.insert(path.clone()) {
                return None;
            }
            let product_raw = dev.product_string();
            let spec = resolve_4k_spec_static(product_raw);
            let product_string = product_raw
                .filter(|s| !s.is_empty())
                .unwrap_or(spec.display_name)
                .to_string();
            Some(DetectedMouse {
                driver_name: spec.driver_name,
                model_hint: spec.display_name,
                vendor_id: dev.vendor_id(),
                product_id: dev.product_id(),
                usage_page: dev.usage_page(),
                interface_number: dev.interface_number(),
                path,
                product_string,
            })
        })
        .collect()
}

pub fn try_open(
    api: &HidApi,
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    hold_hw_lock: bool,
) -> Result<Option<Delux4kDriver>> {
    let mut failure = None;
    for info in api.device_list().filter(|d| {
        is_write_interface(d)
            && filter_vid.is_none_or(|v| v == d.vendor_id())
            && filter_pid.is_none_or(|p| p == d.product_id())
    }) {
        let lock = hold_hw_lock
            .then(|| crate::hwlock::acquire(Duration::from_secs(10)))
            .flatten();
        let path = info.path().to_string_lossy().into_owned();
        let write_device = match info.open_device(api) {
            Ok(device) => device,
            Err(source) => {
                let error =
                    crate::driver::open_error(info.vendor_id(), info.product_id(), &path, source);
                crate::driver::keep_failure(&mut failure, error);
                continue;
            }
        };
        let osd_device = open_osd_device(api);
        let product_raw = info.product_string();
        let spec = probe_4k_spec(osd_device.as_ref(), product_raw);
        let product = product_raw
            .filter(|s| !s.is_empty())
            .unwrap_or(spec.display_name)
            .to_string();
        return Ok(Some(Delux4kDriver {
            spec,
            write_device,
            osd_device,
            path,
            product,
            serial: info.serial_number().filter(|s| !s.is_empty()).map(String::from),
            _lock: lock,
        }));
    }
    failure.map_or(Ok(None), Err)
}

/// Listen for the next battery event on the `1D57:FA65` 4K/8K dongle OSD interface (`0x000A/0`).
pub fn read_battery(
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    timeout: Duration,
) -> Result<Option<Battery>> {
    if filter_vid.is_some_and(|v| v != VID) || filter_pid.is_some_and(|p| p != PID_DONGLE_4K) {
        return Err(MouseError::DeviceNotFound);
    }
    let api = HidApi::new()?;
    let Some(info) = api.device_list().find(|d| is_osd_interface(d)) else {
        return Err(MouseError::DeviceNotFound);
    };
    let path = info.path().to_string_lossy().into_owned();
    let device = info
        .open_device(&api)
        .map_err(|source| crate::driver::open_error(VID, PID_DONGLE_4K, &path, source))?;

    let expected_spec = preferred_model()
        .filter(|m| m.is_delux())
        .map(ModelSpec::for_model);
    let deadline = Instant::now() + timeout;
    let mut event = [0u8; 16];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let n = device.read_timeout(&mut event, left.as_millis().max(1) as i32)?;
        let slice = &event[..n];
        if let Some(spec) = expected_spec {
            if let Some(battery) = parse_battery_event(slice, spec, true) {
                return Ok(Some(battery));
            }
        } else if let Some(spec) = extract_model_byte(slice)
            .and_then(ModelSpec::from_model_byte)
            .filter(|s| s.model.is_delux())
        {
            if let Some(battery) = parse_battery_event(slice, spec, true) {
                return Ok(Some(battery));
            }
        }
    }
    Ok(None)
}

pub struct Delux4kDriver {
    spec: &'static ModelSpec,
    write_device: HidDevice,
    osd_device: Option<HidDevice>,
    path: String,
    product: String,
    serial: Option<String>,
    _lock: Option<crate::hwlock::HwLock>,
}

impl Delux4kDriver {
    fn send_4k_report(&self, inner: &[u8]) -> Result<()> {
        let frame = wrap_4k_report(inner)?;
        if let Some(osd) = &self.osd_device {
            let mut drain = [0u8; 16];
            while osd.read_timeout(&mut drain, 0).unwrap_or(0) > 0 {}
        }
        for attempt in 0..2 {
            self.write_device.write(&frame)?;
            let Some(osd) = &self.osd_device else {
                std::thread::sleep(Duration::from_millis(DONGLE_4K_SETTLE_MS));
                return Ok(());
            };
            let deadline = Instant::now() + Duration::from_millis(DONGLE_4K_SETTLE_MS);
            let mut event = [0u8; 16];
            let mut rejected = false;
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                let n = osd
                    .read_timeout(&mut event, left.as_millis().max(1) as i32)
                    .unwrap_or(0);
                if n > 0 {
                    match parse_write_ack(&event[..n], self.spec.model_byte, inner[0]) {
                        Some(true) => return Ok(()),
                        Some(false) => {
                            rejected = true;
                            break;
                        }
                        None => {}
                    }
                }
            }
            if !rejected || attempt == 1 {
                return Ok(());
            }
        }
        Ok(())
    }

    fn send_4k_macro(&self, report: &[u8; buttons::MACRO_LEN]) -> Result<()> {
        let frames = wrap_4k_macro(report);
        for frame in &frames {
            self.write_device.write(frame)?;
            std::thread::sleep(Duration::from_millis(DONGLE_4K_MACRO_SETTLE_MS));
        }
        Ok(())
    }

    fn read_cached(&self) -> (DpiReport, LightReport, [u8; POLLING_LEN]) {
        load_cached_reports(&crate::profiles::default_config_dir(), self.spec)
    }

    fn persist_report_to_cache(&self, report: &[u8]) {
        let dir = crate::profiles::default_config_dir();
        let (mut dpi, mut light, mut polling) = load_cached_reports(&dir, self.spec);
        match report[0] {
            REPORT_DPI if report.len() == DPI_LEN => dpi.0.copy_from_slice(report),
            REPORT_LIGHT if report.len() == LIGHT_LEN => light.0.copy_from_slice(report),
            REPORT_POLLING if report.len() == POLLING_LEN => polling.copy_from_slice(report),
            _ => return,
        }
        save_cached_reports(&dir, self.spec, &dpi, &light, &polling);
    }

    fn write_config<const N: usize>(&self, old: &[u8; N], new: &[u8; N]) -> Result<()> {
        if old == new {
            return Ok(());
        }
        backup_once(self.spec, old);
        self.send_4k_report(new)?;
        self.persist_report_to_cache(new);
        Ok(())
    }

    fn change_dpi(&self, f: impl FnOnce(&mut DpiReport, &ModelSpec) -> Result<()>) -> Result<()> {
        let (old, _, _) = self.read_cached();
        let mut new = old.clone();
        f(&mut new, self.spec)?;
        self.write_config(&old.0, &new.0)
    }

    fn change_light(
        &self,
        f: impl FnOnce(&mut LightReport, &ModelSpec) -> Result<()>,
    ) -> Result<()> {
        let (_, old, _) = self.read_cached();
        let mut new = old.clone();
        f(&mut new, self.spec)?;
        self.write_config(&old.0, &new.0)
    }

    fn current_buttons(&self) -> Result<ButtonMap> {
        Ok(ButtonMap::load(&ButtonMap::cache_path())?.unwrap_or_else(ButtonMap::factory))
    }

    fn supported_polling_rates(&self) -> Vec<u16> {
        match self.spec.polling_encoding {
            PollingEncoding::Standard1K => POLLING.iter().map(|(h, _)| *h).collect(),
            PollingEncoding::DualNibble8K => POLLING_8K.to_vec(),
        }
    }
}

impl MouseDriver for Delux4kDriver {
    fn driver_name(&self) -> &'static str {
        self.spec.driver_name
    }

    fn capabilities(&self) -> DriverCaps {
        self.spec.caps
    }

    fn info(&mut self) -> Result<DeviceInfo> {
        let (dpi, light, polling) = self.read_cached();
        let button_map = self.current_buttons()?;
        let slots = dpi.enabled_slots();
        let stages: Vec<u16> = slots
            .iter()
            .filter_map(|&s| dpi.dpi_for(self.spec, s))
            .collect();
        let active = slots
            .iter()
            .position(|&s| s == dpi.active_slot())
            .map(|p| p as u8);

        let mut extra_details = vec![
            ("Connection".into(), "2.4 GHz 4K/8K dongle (FA65)".into()),
            (
                "Sleep time".into(),
                format!("{:.1} min", f32::from(light.sleep_half_minutes()) / 2.0),
            ),
            (
                "Deep sleep".into(),
                format!("{} min", light.deep_sleep_minutes()),
            ),
            (
                "Debounce".into(),
                format!("{} ms", light.debounce_ms_for(self.spec)),
            ),
            (
                "Angle snap".into(),
                on_off(dpi.angle_snap_for(self.spec)).into(),
            ),
            ("Ripple control".into(), on_off(dpi.ripple_control()).into()),
            (
                "Button map".into(),
                "local cache (FA65 has no readback)".into(),
            ),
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
            (
                "Settings source".into(),
                "local cache (4K/8K dongle write-only)".into(),
            ),
            (
                "Experimental".into(),
                "yes (not yet hardware-verified)".into(),
            ),
        ];
        if let Some(lod) = dpi.lod_high_for(self.spec) {
            extra_details.push((
                "LOD".into(),
                if lod { "2 mm (high)" } else { "1 mm (low)" }.into(),
            ));
        }

        let polling_rate_hz = match self.spec.polling_encoding {
            PollingEncoding::Standard1K => polling_hz(polling[3]),
            PollingEncoding::DualNibble8K => {
                decode_dual_nibble_polling(polling[3]).map(|(_, hs)| hs)
            }
        };

        Ok(DeviceInfo {
            driver: self.spec.driver_name.into(),
            product_name: self.product.clone(),
            vendor_id: VID,
            product_id: PID_DONGLE_4K,
            serial: self.serial.clone(),
            hid_path: self.path.clone(),
            onboard_mode: Some(true),
            active_profile_sector: None,
            onboard_slots: Vec::new(),
            profile_format: None,
            polling_rate_hz,
            supported_polling_rates: self.supported_polling_rates(),
            current_dpi: dpi.dpi_for(self.spec, dpi.active_slot()),
            dpi_range: (self.spec.dpi_min, self.spec.dpi_max),
            dpi_stages: stages,
            default_dpi_index: active,
            dpi_shift_index: None,
            active_dpi_index: active,
            button_count: self.spec.caps.button_count,
            buttons: button_map.actions[..self.spec.caps.button_count].to_vec(),
            g_shift_buttons: Vec::new(),
            lighting_effect: None,
            idle_lighting: IdleLightingMode::default(),
            lighting_summary: None,
            extra_details,
            caps: self.spec.caps,
            power: Some(PowerSettings {
                deep_sleep_minutes: Some(light.deep_sleep_minutes()),
                sleep_half_minutes: Some(light.sleep_half_minutes()),
                debounce_ms: Some(light.debounce_ms_for(self.spec)),
                angle_snap: Some(dpi.angle_snap_for(self.spec)),
                ripple_control: Some(dpi.ripple_control()),
                lod_high: dpi.lod_high_for(self.spec),
            }),
            native_led: None,
            battery: None,
        })
    }

    fn set_dpi(&mut self, dpi: u16, slot: Option<u8>, persist: bool) -> Result<()> {
        if !persist {
            return Err(MouseError::InvalidArgument(format!(
                "the {} has no temporary DPI; drop --no-persist",
                self.spec.display_name
            )));
        }
        self.change_dpi(|r, spec| {
            let slot = slot.map_or(r.active_slot(), usize::from);
            if slot >= STAGE_COUNT {
                return Err(MouseError::InvalidArgument(format!(
                    "DPI slot must be 0..={}",
                    STAGE_COUNT - 1
                )));
            }
            r.set_dpi_for(spec, slot, dpi)
        })
    }

    fn set_dpi_stages(&mut self, stages: &[u16], default_index: u8) -> Result<()> {
        self.change_dpi(|r, spec| r.set_stages_for(spec, stages, default_index))
    }

    fn set_polling_rate(&mut self, hz: u16) -> Result<()> {
        let (_, _, old) = self.read_cached();
        let new = match self.spec.polling_encoding {
            PollingEncoding::Standard1K => polling_report(hz)?,
            PollingEncoding::DualNibble8K => {
                let usb_hz = decode_dual_nibble_polling(old[3])
                    .map(|(usb, _)| usb)
                    .unwrap_or(1000);
                polling_report_dual_nibble(usb_hz, hz)?
            }
        };
        self.write_config(&old, &new)
    }

    fn set_lighting(&mut self, _effect: LightingEffect, _persist: bool) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "the {} has no configurable RGB lighting",
            self.spec.display_name
        )))
    }

    fn set_native_lighting(&mut self, _req: &NativeLighting) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "'{}' has no configurable LED modes",
            self.spec.driver_name
        )))
    }

    fn set_button_map(&mut self, map: &ButtonMap) -> Result<()> {
        map.validate()?;
        for report in map.macro_reports()? {
            self.send_4k_macro(&report)?;
        }
        let report = map.report()?;
        self.send_4k_report(&report)?;
        map.save(&ButtonMap::cache_path())
    }

    fn read_button_map(&mut self) -> Result<Option<ButtonMap>> {
        self.current_buttons().map(Some)
    }

    fn factory_reset(&mut self) -> Result<()> {
        self.send_4k_report(&[0x0C, 0x0A, 0x01, 0xFE, 0x01, 0xFE, 0, 0, 0, 0])?;
        let spec = self.spec;
        let dpi = DpiReport::vendor_default_for(spec);
        self.change_dpi(|r, _| {
            *r = dpi;
            Ok(())
        })?;
        let light = LightReport::vendor_default_for(spec);
        self.change_light(|r, _| {
            *r = light;
            Ok(())
        })?;
        let (_, _, old_poll) = self.read_cached();
        let default_poll = match spec.polling_encoding {
            PollingEncoding::Standard1K => polling_report(1000)?,
            PollingEncoding::DualNibble8K => polling_report_dual_nibble(1000, 1000)?,
        };
        self.write_config(&old_poll, &default_poll)?;
        self.set_button_map(&ButtonMap::factory())
    }

    fn set_power(&mut self, settings: &PowerSettings) -> Result<()> {
        check_power_for(self.spec, settings)?;
        if settings.angle_snap.is_some()
            || settings.ripple_control.is_some()
            || settings.lod_high.is_some()
        {
            self.change_dpi(|r, spec| {
                r.set_sensor_for(spec, settings);
                Ok(())
            })?;
        }
        if settings.deep_sleep_minutes.is_some()
            || settings.sleep_half_minutes.is_some()
            || settings.debounce_ms.is_some()
        {
            self.change_light(|r, spec| r.set_power_for(spec, settings))?;
        }
        Ok(())
    }

    fn set_onboard_mode(&mut self, onboard: bool) -> Result<()> {
        if onboard {
            Ok(())
        } else {
            Err(MouseError::InvalidArgument(format!(
                "the {} only has onboard mode",
                self.spec.display_name
            )))
        }
    }

    fn apply_onboard_profile(&mut self, config: &OnboardProfileConfig) -> Result<()> {
        self.set_dpi_stages(&config.dpi_stages, config.default_dpi_index)?;
        self.set_polling_rate(config.polling_rate_hz)?;
        if let Some(actions) = &config.buttons {
            let old = self.current_buttons()?;
            let mut map = old.clone();
            for (slot, action) in map.actions.iter_mut().zip(actions) {
                *slot = action.clone();
            }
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
    use crate::driver::oem_1d57::protocol::{
        extract_model_byte, snap_dpi_for, validate_reply, REPORT_POLLING,
    };
    use crate::driver::{MacroStep, MouseButtonCode};

    #[test]
    fn checksum_be_sums_bytes_and_wraps() {
        assert_eq!(checksum_be(&[]), [0x00, 0x00]);
        assert_eq!(checksum_be(&[0x04, 0x0E, 0x00, 0x06]), [0x00, 0x18]);
        assert_eq!(checksum_be(&[0xFF, 0x02]), [0x01, 0x01]);
        assert_eq!(checksum_be(&[0xFF; 258]), [0x00, 0xFE]);
    }

    #[test]
    fn envelope_65b_wraps_standard_reports_with_checksum_be() {
        let dpi = DpiReport::vendor_default_for(&SPEC_M800_MINI);
        let light = LightReport::vendor_default_for(&SPEC_M800_MINI);
        let polling = polling_report_dual_nibble(1000, 8000).unwrap();
        let buttons_r = ButtonMap::factory().report().unwrap();
        let reset = [0x0C, 0x0A, 0x01, 0xFE, 0x01, 0xFE, 0x00, 0x00, 0x00, 0x00];

        for inner in [
            dpi.0.as_slice(),
            light.0.as_slice(),
            polling.as_slice(),
            buttons_r.as_slice(),
            reset.as_slice(),
        ] {
            let frame = wrap_4k_report(inner).unwrap();
            assert_eq!(frame.len(), 65);
            assert_eq!(frame[0], 0x04);
            assert_eq!(frame[1], (inner.len() + 5) as u8);
            assert_eq!(frame[2], 0x00);
            let end = 3 + inner.len();
            assert_eq!(&frame[3..end], inner);
            assert_eq!(&frame[end..end + 2], &checksum_be(&frame[..end]));
            assert!(frame[end + 2..].iter().all(|&b| b == 0));
        }

        // Empty or oversized (>60 B) inner payloads are rejected.
        assert!(wrap_4k_report(&[]).is_err());
        assert!(wrap_4k_report(&[0xAA; 61]).is_err());
    }

    #[test]
    fn envelope_65b_splits_macro_report_into_two_frames() {
        let steps = [
            MacroStep::MouseDown(MouseButtonCode::Left),
            MacroStep::Delay { ms: 30 },
            MacroStep::MouseUp(MouseButtonCode::Left),
        ];
        let macro_r = buttons::macro_report(8, &steps, buttons::Playback::default()).unwrap();
        let frames = wrap_4k_macro(&macro_r);

        assert_eq!(&frames[0][..3], &[0x04, 0x40, 0x00]);
        assert_eq!(&frames[0][3..62], &macro_r[..59]);
        assert_eq!(&frames[0][62..64], &checksum_be(&frames[0][..62]));
        assert_eq!(frames[0][64], 0x00);

        assert_eq!(&frames[1][..3], &[0x04, 0x39, 0x01]);
        assert_eq!(&frames[1][3..55], &macro_r[59..111]);
        assert_eq!(&frames[1][55..57], &checksum_be(&frames[1][..55]));
        assert!(frames[1][57..].iter().all(|&b| b == 0));
    }

    #[test]
    fn polling_dual_nibble_encodes_and_decodes_up_to_8000hz() {
        let usb_rates = [125u16, 250, 500, 1000];
        let hs_rates = [125u16, 250, 500, 1000, 2000, 4000, 8000];

        for (ui, &usb) in usb_rates.iter().enumerate() {
            for (hi, &hs) in hs_rates.iter().enumerate() {
                let code = encode_dual_nibble_polling(usb, hs).unwrap();
                let expected = (((hi as u8) + 1) << 4) | ((ui as u8) + 1);
                assert_eq!(code, expected);
                assert_eq!(decode_dual_nibble_polling(code), Some((usb, hs)));

                let rep = polling_report_dual_nibble(usb, hs).unwrap();
                assert_eq!(rep, [REPORT_POLLING, 9, 1, code, !code, 0, 0, 0, 0]);
            }
        }

        // 1000 Hz USB + 8000 Hz HS -> ((6+1)<<4) | (3+1) = 0x74, !0x74 = 0x8B
        assert_eq!(encode_dual_nibble_polling(1000, 8000).unwrap(), 0x74);
        assert_eq!(decode_dual_nibble_polling(0x74), Some((1000, 8000)));
        assert!(encode_dual_nibble_polling(2000, 1000).is_err());
        assert!(encode_dual_nibble_polling(1000, 3000).is_err());
        assert_eq!(decode_dual_nibble_polling(0x04), None);
        assert_eq!(decode_dual_nibble_polling(0x84), None);
        assert_eq!(decode_dual_nibble_polling(0x75), None);
    }

    #[test]
    fn delux_m800_specifics_debounce_lod_speed_dpi_and_rgb_hidden() {
        // RGB tab hidden for all three Delux models.
        for spec in [&SPEC_M800_MINI, &SPEC_M800_MINI_1, &SPEC_M800_MINI_2] {
            assert!(!spec.caps.supports_free_rgb_color());
            assert!(!spec.caps.supports_native_lighting());
        }

        // Debounce 1 ms/step (1..=50 ms), odd values accepted, 0 and 51 rejected, speed 9 - v.
        for spec in [&SPEC_M800_MINI, &SPEC_M800_MINI_1, &SPEC_M800_MINI_2] {
            let mut light = LightReport::vendor_default_for(spec);
            validate_reply(REPORT_LIGHT, &light.0).unwrap();
            assert_eq!(light.debounce_ms_for(spec), 8);
            for ms in [1u8, 3, 7, 15, 50] {
                light
                    .set_power_for(
                        spec,
                        &PowerSettings {
                            debounce_ms: Some(ms),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                assert_eq!(light.0[10], ms);
                assert_eq!(light.debounce_ms_for(spec), ms);
            }
            for bad in [0u8, 51] {
                assert!(light
                    .clone()
                    .set_power_for(
                        spec,
                        &PowerSettings {
                            debounce_ms: Some(bad),
                            ..Default::default()
                        }
                    )
                    .is_err());
            }
            light.set_speed_for(spec, 8).unwrap();
            assert_eq!(light.0[4] & 0x0F, 1); // 9 - 8
            assert_eq!(light.speed_for(spec), 8);
        }

        // MS_17 (M800 Mini) and MS_19 (M800 Mini 2): LOD in 0x04[3], angle_snap in 0x04[6], tail 0x03 / 0x02.
        for (spec, expected_tail) in [(&SPEC_M800_MINI, 0x03u8), (&SPEC_M800_MINI_2, 0x02u8)] {
            let mut dpi = DpiReport::vendor_default_for(spec);
            validate_reply(REPORT_DPI, &dpi.0).unwrap();
            assert_eq!(dpi.0[49], expected_tail);
            assert_eq!(dpi.lod_high_for(spec), Some(false));
            assert!(!dpi.angle_snap_for(spec));

            dpi.set_sensor_for(
                spec,
                &PowerSettings {
                    lod_high: Some(true),
                    angle_snap: Some(true),
                    ripple_control: Some(false),
                    ..Default::default()
                },
            );
            assert_eq!(dpi.0[3], 1);
            assert_eq!(dpi.0[4], 0);
            assert_eq!(dpi.0[6], 1);
            assert_eq!(dpi.lod_high_for(spec), Some(true));
            assert!(dpi.angle_snap_for(spec));
            assert!(!dpi.ripple_control());

            dpi.set_dpi_for(spec, 0, 26000).unwrap();
            assert_eq!(dpi.dpi_for(spec, 0), Some(26000));
            assert_eq!(dpi.0[3], 1);
            assert_eq!(dpi.0[6], 1);
        }

        // MS_18 (M800 Mini 1): PAW3311 50..=12000, angle_snap in 0x04[3], no LOD.
        let mut mini1 = DpiReport::vendor_default_for(&SPEC_M800_MINI_1);
        assert_eq!(mini1.0[49], 0x02);
        assert_eq!(mini1.lod_high_for(&SPEC_M800_MINI_1), None);
        assert!(check_power_for(
            &SPEC_M800_MINI_1,
            &PowerSettings {
                lod_high: Some(true),
                ..Default::default()
            }
        )
        .is_err());
        for dpi in (50..=10000).step_by(50).chain((10100..=12000).step_by(100)) {
            mini1.set_dpi_for(&SPEC_M800_MINI_1, 0, dpi).unwrap();
            assert_eq!(mini1.dpi_for(&SPEC_M800_MINI_1, 0), Some(dpi));
        }
        assert_eq!(snap_dpi_for(&SPEC_M800_MINI_1, 13000), 12000);
        assert!(mini1.set_dpi_for(&SPEC_M800_MINI_1, 0, 12100).is_err());

        // Battery & model bytes 0x29 / 0x2A / 0x2B.
        for (spec, byte) in [
            (&SPEC_M800_MINI, 0x29u8),
            (&SPEC_M800_MINI_1, 0x2A),
            (&SPEC_M800_MINI_2, 0x2B),
        ] {
            assert_eq!(extract_model_byte(&[0x03, byte, 0x40, 1, 75]), Some(byte));
            assert_eq!(
                parse_battery_event(&[0x03, byte, 0x40, 1, 75], spec, true),
                Some(Battery {
                    percent: 75,
                    charging: false
                })
            );
            assert_eq!(
                parse_battery_event(&[0x03, byte, 0x40, 3, 55], spec, true),
                Some(Battery {
                    percent: 55,
                    charging: true
                })
            );
            assert_eq!(
                parse_battery_event(&[0x03, byte, 0x40, 2, 0], spec, true),
                Some(Battery {
                    percent: 100,
                    charging: false
                })
            );
        }
    }
}
