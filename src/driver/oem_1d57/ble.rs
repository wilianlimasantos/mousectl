//! Bluetooth LE GATT base support (`0xFEE3` write / `0xFEE4` notify) for OEM `0x1D57` mice.
//!
//! Supported Bluetooth HOGP IDs (`BT_VID = 0x045E`):
//! - Attack Shark X11 (`045E:0055`)
//! - Attack Shark X6 (`045E:0040`)
//! - Attack Shark V6 (`045E:0224`)
//! - Delux M800 Mini / Mini 1 / Mini 2 (`045E:0029`, `045E:002A`, `045E:002B`)
//!
//! Reuses the OEM report codecs in `super::protocol` and `attack_shark_x11_buttons`. Over BLE
//! GATT, reports `0x04`/`0x05`/`0x08`/`0x09`/`0x0C` are chunked onto characteristic `0xFEE3`
//! while `0x06` (polling rate) is blocked per vendor firmware behaviour.

#![allow(dead_code)]

use crate::driver::attack_shark_x11_buttons::{self as buttons, ButtonMap};
use crate::driver::oem_1d57::models::{self, ModelSpec, BT_VID};
use crate::driver::oem_1d57::protocol::{
    check_power_for, extract_model_byte, hex, native_mode_from_name, parse_battery_event,
    polling_report, Battery, DpiReport, LightReport, DPI_LEN, LIGHT_LEN, POLLING_LEN,
    REPORT_DPI, REPORT_LIGHT, REPORT_POLLING,
};
use crate::driver::oem_1d57::{load_cached_reports, on_off, save_cached_reports};
use crate::driver::{
    DetectedMouse, DeviceInfo, DriverCaps, IdleLightingMode, LightingEffect, MouseDriver,
    NativeLedState, NativeLighting, OnboardProfileConfig, PowerSettings,
};
use crate::error::{MouseError, Result};
use hidapi::HidApi;
use std::path::PathBuf;
use std::time::Duration;

pub const GATT_CHAR_WRITE_UUID16: u16 = 0xFEE3;
pub const GATT_CHAR_NOTIFY_UUID16: u16 = 0xFEE4;
pub const GATT_CHAR_WRITE_UUID: &str = "0000fee3-0000-1000-8000-00805f9b34fb";
pub const GATT_CHAR_NOTIFY_UUID: &str = "0000fee4-0000-1000-8000-00805f9b34fb";
pub const DEFAULT_BLE_MTU_PAYLOAD: usize = 20;

/// Single GATT write chunk destined for `0xFEE3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleWriteFrame {
    pub char_uuid16: u16,
    pub payload: Vec<u8>,
}

/// Frame an OEM report (`0x04`, `0x05`, `0x08`, `0x09`, `0x0C`) into GATT `0xFEE3` write chunks.
/// Report `0x06` (polling rate) is blocked over BLE because BLE polling is fixed by the host link.
pub fn frame_ble_write(report: &[u8], max_chunk: usize) -> Result<Vec<BleWriteFrame>> {
    if report.is_empty() {
        return Err(MouseError::InvalidArgument(
            "BLE report cannot be empty".into(),
        ));
    }
    if max_chunk == 0 {
        return Err(MouseError::InvalidArgument(
            "BLE MTU payload chunk size must be > 0".into(),
        ));
    }
    if report[0] == REPORT_POLLING {
        return Err(MouseError::InvalidArgument(
            "polling rate report (0x06) is blocked over BLE GATT".into(),
        ));
    }
    Ok(report
        .chunks(max_chunk)
        .map(|chunk| BleWriteFrame {
            char_uuid16: GATT_CHAR_WRITE_UUID16,
            payload: chunk.to_vec(),
        })
        .collect())
}

/// Decoded notification received on GATT characteristic `0xFEE4`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BleNotification {
    Battery(Battery),
    WriteAck {
        model_byte: u8,
        report_id: u8,
        ok: bool,
    },
    ModelEvent {
        model_byte: u8,
        opcode: u8,
        lo: u8,
        hi: u8,
    },
}

/// Parse a raw GATT notification payload, validating that it arrived on `0xFEE4`.
pub fn parse_ble_notify(
    char_uuid16: u16,
    data: &[u8],
    spec: &ModelSpec,
) -> Option<BleNotification> {
    if char_uuid16 != GATT_CHAR_NOTIFY_UUID16 {
        return None;
    }
    if let Some(battery) = parse_battery_event(data, spec, true) {
        return Some(BleNotification::Battery(battery));
    }
    let model_byte = extract_model_byte(data)?;
    let [0x03, _, opcode, lo, hi, ..] = *data else {
        return None;
    };
    if opcode == 0x50 {
        return Some(BleNotification::WriteAck {
            model_byte,
            report_id: hi,
            ok: lo == 0,
        });
    }
    Some(BleNotification::ModelEvent {
        model_byte,
        opcode,
        lo,
        hi,
    })
}

/// Abstraction over a BLE GATT link (`0xFEE3` write / `0xFEE4` notify).
pub trait BleTransport {
    fn write_char(&mut self, uuid16: u16, data: &[u8]) -> Result<()>;
    fn read_notify(&mut self, uuid16: u16, timeout: Duration) -> Result<Option<Vec<u8>>>;
    fn max_write_len(&self) -> usize {
        DEFAULT_BLE_MTU_PAYLOAD
    }
}

/// `MouseDriver` over BLE GATT (`0xFEE3`/`0xFEE4`) reusing `oem_1d57::protocol` codecs.
pub struct Oem1d57BleDriver<T: BleTransport> {
    spec: &'static ModelSpec,
    transport: T,
    address: String,
    product: String,
    serial: Option<String>,
    cache_dir: PathBuf,
    last_battery: Option<Battery>,
}

impl<T: BleTransport> Oem1d57BleDriver<T> {
    pub fn new(
        spec: &'static ModelSpec,
        transport: T,
        address: String,
        product: String,
        serial: Option<String>,
    ) -> Self {
        Self {
            spec,
            transport,
            address,
            product,
            serial,
            cache_dir: crate::profiles::default_config_dir(),
            last_battery: None,
        }
    }

    #[cfg(test)]
    pub fn with_cache_dir(mut self, dir: PathBuf) -> Self {
        self.cache_dir = dir;
        self
    }

    fn button_cache_path(&self) -> PathBuf {
        self.cache_dir.join("x11-buttons.toml")
    }

    fn send_report(&mut self, report: &[u8]) -> Result<()> {
        let frames = frame_ble_write(report, self.transport.max_write_len())?;
        for frame in frames {
            self.transport.write_char(frame.char_uuid16, &frame.payload)?;
        }
        if let Some(raw) = self
            .transport
            .read_notify(GATT_CHAR_NOTIFY_UUID16, Duration::from_millis(50))?
        {
            match parse_ble_notify(GATT_CHAR_NOTIFY_UUID16, &raw, self.spec) {
                Some(BleNotification::Battery(b)) => self.last_battery = Some(b),
                Some(BleNotification::WriteAck {
                    model_byte,
                    report_id,
                    ok,
                }) if model_byte == self.spec.model_byte
                    && report_id == report[0]
                    && !ok =>
                {
                    return Err(MouseError::Protocol(format!(
                        "{} rejected BLE GATT write for report {:#04x}",
                        self.spec.display_name, report[0]
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn persist_report(&self, report: &[u8]) {
        let (mut dpi, mut light, polling) = load_cached_reports(&self.cache_dir, self.spec);
        match report[0] {
            REPORT_DPI if report.len() == DPI_LEN => dpi.0.copy_from_slice(report),
            REPORT_LIGHT if report.len() == LIGHT_LEN => light.0.copy_from_slice(report),
            _ => return,
        }
        save_cached_reports(&self.cache_dir, self.spec, &dpi, &light, &polling);
    }

    fn change_dpi(&mut self, f: impl FnOnce(&mut DpiReport, &ModelSpec) -> Result<()>) -> Result<()> {
        let old = load_cached_reports(&self.cache_dir, self.spec).0;
        let mut new = old.clone();
        f(&mut new, self.spec)?;
        if new != old {
            self.send_report(&new.0)?;
            self.persist_report(&new.0);
        }
        Ok(())
    }

    fn change_light(
        &mut self,
        f: impl FnOnce(&mut LightReport, &ModelSpec) -> Result<()>,
    ) -> Result<()> {
        let old = load_cached_reports(&self.cache_dir, self.spec).1;
        let mut new = old.clone();
        f(&mut new, self.spec)?;
        if new != old {
            self.send_report(&new.0)?;
            self.persist_report(&new.0);
        }
        Ok(())
    }

    fn current_buttons(&self) -> Result<ButtonMap> {
        Ok(ButtonMap::load(&self.button_cache_path())?.unwrap_or_else(ButtonMap::factory))
    }
}

impl<T: BleTransport> MouseDriver for Oem1d57BleDriver<T> {
    fn driver_name(&self) -> &'static str {
        self.spec.driver_name
    }

    fn capabilities(&self) -> DriverCaps {
        self.spec.caps
    }

    fn info(&mut self) -> Result<DeviceInfo> {
        if let Ok(Some(raw)) = self
            .transport
            .read_notify(GATT_CHAR_NOTIFY_UUID16, Duration::from_millis(20))
        {
            if let Some(BleNotification::Battery(b)) =
                parse_ble_notify(GATT_CHAR_NOTIFY_UUID16, &raw, self.spec)
            {
                self.last_battery = Some(b);
            }
        }
        let (dpi, light, _) = load_cached_reports(&self.cache_dir, self.spec);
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
        let mode = light.mode();
        let speed = light.speed_for(self.spec);
        let mode_name = self
            .spec
            .caps
            .native_led_modes
            .iter()
            .find(|(_, v)| *v == mode)
            .map_or("?", |(n, _)| n);

        let mut extra_details = vec![
            (
                "Connection".into(),
                "Bluetooth LE (GATT 0xFEE3/0xFEE4)".into(),
            ),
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
            ("Button map".into(), "local cache (BLE write-only)".into()),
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
        ];
        if let Some(lod) = dpi.lod_high_for(self.spec) {
            extra_details.push(("LOD".into(), if lod { "2 mm (high)" } else { "1 mm (low)" }.into()));
        }

        let has_led_ui =
            self.spec.caps.supports_free_rgb_color() || self.spec.caps.supports_native_lighting();
        Ok(DeviceInfo {
            driver: self.spec.driver_name.into(),
            product_name: self.product.clone(),
            vendor_id: BT_VID,
            product_id: self.spec.bt_pid.unwrap_or(self.spec.wired_pid),
            serial: self.serial.clone(),
            hid_path: self.address.clone(),
            onboard_mode: Some(true),
            active_profile_sector: None,
            onboard_slots: Vec::new(),
            profile_format: None,
            polling_rate_hz: Some(125),
            supported_polling_rates: vec![125],
            current_dpi: dpi.dpi_for(self.spec, dpi.active_slot()),
            dpi_range: (self.spec.dpi_min, self.spec.dpi_max),
            dpi_stages: stages,
            default_dpi_index: active,
            dpi_shift_index: None,
            active_dpi_index: active,
            button_count: self.spec.caps.button_count,
            buttons: button_map.actions[..self.spec.caps.button_count].to_vec(),
            g_shift_buttons: Vec::new(),
            lighting_effect: has_led_ui.then_some(LightingEffect::Fixed {
                color: light.color(),
            }),
            idle_lighting: IdleLightingMode::default(),
            lighting_summary: has_led_ui.then(|| {
                format!(
                    "{mode_name}, {}, speed {speed}, brightness {}/{}",
                    light.color(),
                    light.brightness(),
                    self.spec.brightness_max
                )
            }),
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
            native_led: self.spec.caps.supports_native_lighting().then_some(NativeLedState {
                mode,
                speed,
                brightness: light.brightness(),
                color_mask: 0,
            }),
            battery: self.last_battery,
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
            if slot >= models::STAGE_COUNT {
                return Err(MouseError::InvalidArgument(format!(
                    "DPI slot must be 0..={}",
                    models::STAGE_COUNT - 1
                )));
            }
            r.set_dpi_for(spec, slot, dpi)
        })
    }

    fn set_dpi_stages(&mut self, stages: &[u16], default_index: u8) -> Result<()> {
        self.change_dpi(|r, spec| r.set_stages_for(spec, stages, default_index))
    }

    fn set_polling_rate(&mut self, _hz: u16) -> Result<()> {
        Err(MouseError::InvalidArgument(format!(
            "{} polling rate cannot be changed over Bluetooth LE (report 0x06 is blocked)",
            self.spec.display_name
        )))
    }

    fn set_lighting(&mut self, effect: LightingEffect, persist: bool) -> Result<()> {
        if !self.spec.caps.supports_free_rgb_color()
            && !self.spec.caps.supports_native_lighting()
        {
            return Err(MouseError::InvalidArgument(format!(
                "the {} has no configurable RGB lighting",
                self.spec.display_name
            )));
        }
        if !persist {
            return Err(MouseError::InvalidArgument(format!(
                "the {} has no live preview; drop --no-persist",
                self.spec.display_name
            )));
        }
        let (mode, color) = match effect {
            LightingEffect::Off => (0, None),
            LightingEffect::Fixed { color } => (1, Some(color)),
            LightingEffect::Breathing { color, .. } => (2, Some(color)),
            LightingEffect::Cycle { .. } => (3, None),
            LightingEffect::ColorWave { .. } | LightingEffect::ThreeZone { .. } => {
                return Err(MouseError::InvalidArgument(format!(
                    "the {} has no colour wave or zones; see `rgb native`",
                    self.spec.display_name
                )))
            }
        };
        self.change_light(|r, spec| {
            r.set_mode_for(spec, mode);
            if let Some(c) = color {
                r.set_color_for(spec, c);
            }
            Ok(())
        })
    }

    fn set_native_lighting(&mut self, req: &NativeLighting) -> Result<()> {
        if !self.spec.caps.supports_native_lighting() {
            return Err(MouseError::InvalidArgument(format!(
                "'{}' has no configurable LED modes",
                self.spec.driver_name
            )));
        }
        if req.color_mask.is_some() {
            return Err(MouseError::InvalidArgument(format!(
                "the {} has no colour mask",
                self.spec.display_name
            )));
        }
        let mode = req
            .mode
            .as_deref()
            .map(|n| native_mode_from_name(self.spec, n))
            .transpose()?;
        self.change_light(|r, spec| {
            if let Some(m) = mode {
                r.set_mode_for(spec, m);
            }
            if let Some(s) = req.speed {
                r.set_speed_for(spec, s)?;
            }
            if let Some(b) = req.brightness {
                r.set_brightness_for(spec, b)?;
            }
            Ok(())
        })
    }

    fn set_button_map(&mut self, map: &ButtonMap) -> Result<()> {
        map.validate()?;
        for report in map.macro_reports()? {
            let chunks = buttons::macro_chunks(&report, true);
            for packet in chunks {
                self.send_report(&packet)?;
            }
        }
        let report = map.report()?;
        self.send_report(&report)?;
        map.save(&self.button_cache_path())
    }

    fn read_button_map(&mut self) -> Result<Option<ButtonMap>> {
        self.current_buttons().map(Some)
    }

    fn factory_reset(&mut self) -> Result<()> {
        self.send_report(&[0x0C, 0x0A, 0x01, 0xFE, 0x01, 0xFE, 0, 0, 0, 0])?;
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
        if self.spec.caps.supports_free_rgb_color() {
            if let LightingEffect::Fixed { color } = config.lighting {
                self.change_light(|r, spec| {
                    r.set_color_for(spec, color);
                    Ok(())
                })?;
            }
        }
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

/// Match a Bluetooth HOGP `VID:PID` to its OEM `1D57` model specification.
pub fn match_bt_device(vid: u16, pid: u16) -> Option<&'static ModelSpec> {
    (vid == BT_VID).then(|| ModelSpec::from_bt_pid(pid)).flatten()
}

/// Detect OEM `1D57` mice exposed over Bluetooth HOGP (`045E:0055/0040/0224/0029/002A/002B`).
pub fn detect(api: &HidApi) -> Vec<DetectedMouse> {
    let mut seen = std::collections::HashSet::new();
    api.device_list()
        .filter_map(|dev| {
            let spec = match_bt_device(dev.vendor_id(), dev.product_id())?;
            let path = dev.path().to_string_lossy().into_owned();
            if !seen.insert((dev.vendor_id(), dev.product_id())) {
                return None;
            }
            let product_string = dev
                .product_string()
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

/// Attempt to open a Bluetooth HOGP OEM `1D57` mouse when matching VID/PID is present.
pub fn try_open(
    api: &HidApi,
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
) -> Result<Option<Box<dyn MouseDriver>>> {
    for dev in api.device_list() {
        if filter_vid.is_some_and(|v| v != dev.vendor_id())
            || filter_pid.is_some_and(|p| p != dev.product_id())
        {
            continue;
        }
        if let Some(spec) = match_bt_device(dev.vendor_id(), dev.product_id()) {
            return Err(MouseError::Protocol(format!(
                "{} detected over Bluetooth ({:04x}:{:04x}); GATT 0xFEE3/0xFEE4 transport requires an active BLE GATT backend session",
                spec.display_name,
                dev.vendor_id(),
                dev.product_id()
            )));
        }
    }
    Ok(None)
}

#[allow(dead_code)]
fn _keep_polling_len_checked() -> [u8; POLLING_LEN] {
    polling_report(1000).expect("1000 Hz is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::oem_1d57::models::{
        OemModel, BT_PID_M800_MINI, BT_PID_M800_MINI_1, BT_PID_M800_MINI_2, BT_PID_V6, BT_PID_X11,
        BT_PID_X6, SPEC_M800_MINI, SPEC_V6, SPEC_X11, SPEC_X6,
    };
    use crate::driver::RgbColor;
    use std::collections::VecDeque;

    struct MockBleTransport {
        mtu: usize,
        writes: Vec<(u16, Vec<u8>)>,
        notifies: VecDeque<Vec<u8>>,
    }

    impl MockBleTransport {
        fn new(mtu: usize) -> Self {
            Self {
                mtu,
                writes: Vec::new(),
                notifies: VecDeque::new(),
            }
        }
    }

    impl BleTransport for MockBleTransport {
        fn write_char(&mut self, uuid16: u16, data: &[u8]) -> Result<()> {
            self.writes.push((uuid16, data.to_vec()));
            Ok(())
        }

        fn read_notify(&mut self, uuid16: u16, _timeout: Duration) -> Result<Option<Vec<u8>>> {
            if uuid16 != GATT_CHAR_NOTIFY_UUID16 {
                return Ok(None);
            }
            Ok(self.notifies.pop_front())
        }

        fn max_write_len(&self) -> usize {
            self.mtu
        }
    }

    #[test]
    fn match_bt_device_covers_all_six_oem_models() {
        assert_eq!(match_bt_device(BT_VID, BT_PID_X11).unwrap().model, OemModel::X11);
        assert_eq!(match_bt_device(BT_VID, BT_PID_X6).unwrap().model, OemModel::X6);
        assert_eq!(match_bt_device(BT_VID, BT_PID_V6).unwrap().model, OemModel::V6);
        assert_eq!(
            match_bt_device(BT_VID, BT_PID_M800_MINI).unwrap().model,
            OemModel::DeluxM800Mini
        );
        assert_eq!(
            match_bt_device(BT_VID, BT_PID_M800_MINI_1).unwrap().model,
            OemModel::DeluxM800Mini1
        );
        assert_eq!(
            match_bt_device(BT_VID, BT_PID_M800_MINI_2).unwrap().model,
            OemModel::DeluxM800Mini2
        );
        assert!(match_bt_device(0x1D57, BT_PID_X11).is_none());
        assert!(match_bt_device(BT_VID, 0x9999).is_none());
    }

    #[test]
    fn frame_ble_write_chunks_reports_on_fee3_and_blocks_polling() {
        let dpi = DpiReport::vendor_default_for(&SPEC_X11);
        // 56 bytes split by MTU 20 -> 20 + 20 + 16 on 0xFEE3.
        let frames_20 = frame_ble_write(&dpi.0, 20).unwrap();
        assert_eq!(frames_20.len(), 3);
        assert!(frames_20.iter().all(|f| f.char_uuid16 == GATT_CHAR_WRITE_UUID16));
        assert_eq!(frames_20[0].payload.len(), 20);
        assert_eq!(frames_20[1].payload.len(), 20);
        assert_eq!(frames_20[2].payload.len(), 16);
        let reassembled: Vec<u8> = frames_20.into_iter().flat_map(|f| f.payload).collect();
        assert_eq!(reassembled.as_slice(), &dpi.0);

        // 56 bytes split by MTU 64 -> single frame on 0xFEE3.
        let frames_64 = frame_ble_write(&dpi.0, 64).unwrap();
        assert_eq!(frames_64.len(), 1);
        assert_eq!(frames_64[0].payload.as_slice(), &dpi.0);

        // 15-byte light report fits in 1 chunk for MTU 20.
        let light = LightReport::vendor_default_for(&SPEC_V6);
        let light_frames = frame_ble_write(&light.0, 20).unwrap();
        assert_eq!(light_frames.len(), 1);
        assert_eq!(light_frames[0].char_uuid16, GATT_CHAR_WRITE_UUID16);
        assert_eq!(light_frames[0].payload.as_slice(), &light.0);

        // 0x06 polling report must be blocked on BLE.
        let polling = polling_report(1000).unwrap();
        assert!(frame_ble_write(&polling, 20).is_err());
        assert!(frame_ble_write(&[], 20).is_err());
        assert!(frame_ble_write(&light.0, 0).is_err());
        assert!(GATT_CHAR_WRITE_UUID.contains("fee3"));
        assert!(GATT_CHAR_NOTIFY_UUID.contains("fee4"));
    }

    #[test]
    fn parse_ble_notify_handles_fee4_events_and_rejects_fee3() {
        assert_eq!(
            parse_ble_notify(GATT_CHAR_WRITE_UUID16, &[0x03, 0x55, 0x40, 1, 75], &SPEC_X11),
            None
        );
        assert_eq!(
            parse_ble_notify(GATT_CHAR_NOTIFY_UUID16, &[0x03, 0x55, 0x40, 1, 75], &SPEC_X11),
            Some(BleNotification::Battery(Battery {
                percent: 75,
                charging: false
            }))
        );
        assert_eq!(
            parse_ble_notify(GATT_CHAR_NOTIFY_UUID16, &[0x03, 0x10, 0x40, 3, 6], &SPEC_X6),
            Some(BleNotification::Battery(Battery {
                percent: 60,
                charging: true
            }))
        );
        assert_eq!(
            parse_ble_notify(GATT_CHAR_NOTIFY_UUID16, &[0x03, 0x24, 0x41, 1, 91], &SPEC_V6),
            Some(BleNotification::Battery(Battery {
                percent: 91,
                charging: false
            }))
        );
        assert_eq!(
            parse_ble_notify(
                GATT_CHAR_NOTIFY_UUID16,
                &[0x03, 0x29, 0x40, 1, 88],
                &SPEC_M800_MINI
            ),
            Some(BleNotification::Battery(Battery {
                percent: 88,
                charging: false
            }))
        );
        assert_eq!(
            parse_ble_notify(
                GATT_CHAR_NOTIFY_UUID16,
                &[0x03, 0x55, 0x50, 0, REPORT_DPI],
                &SPEC_X11
            ),
            Some(BleNotification::WriteAck {
                model_byte: 0x55,
                report_id: REPORT_DPI,
                ok: true
            })
        );
        assert_eq!(
            parse_ble_notify(GATT_CHAR_NOTIFY_UUID16, &[0x03, 0x55, 0x10, 3, 0], &SPEC_X11),
            Some(BleNotification::ModelEvent {
                model_byte: 0x55,
                opcode: 0x10,
                lo: 3,
                hi: 0
            })
        );
    }

    #[test]
    fn ble_driver_writes_chunks_updates_cache_and_blocks_polling() {
        let dir = std::env::temp_dir().join(format!(
            "mousectl_oem1d57_ble_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let mut transport = MockBleTransport::new(20);
        transport
            .notifies
            .push_back(vec![0x03, 0x55, 0x50, 0, REPORT_DPI]);
        transport
            .notifies
            .push_back(vec![0x03, 0x55, 0x50, 0, REPORT_LIGHT]);

        let mut driver = Oem1d57BleDriver::new(
            &SPEC_X11,
            transport,
            "ble://AA:BB:CC:DD:EE:FF".into(),
            "X11 mouse 1".into(),
            None,
        )
        .with_cache_dir(dir.clone());

        driver.set_dpi_stages(&[800, 1600, 3200], 1).unwrap();
        driver
            .set_lighting(
                LightingEffect::Fixed {
                    color: RgbColor::new(0x12, 0x34, 0x56),
                },
                true,
            )
            .unwrap();
        assert!(driver.set_polling_rate(1000).is_err());

        let (cached_dpi, cached_light, _) = load_cached_reports(&dir, &SPEC_X11);
        assert_eq!(cached_dpi.dpi_for(&SPEC_X11, 2), Some(3200));
        assert_eq!(cached_light.color(), RgbColor::new(0x12, 0x34, 0x56));

        let info = driver.info().unwrap();
        assert_eq!(info.polling_rate_hz, Some(125));
        assert_eq!(info.supported_polling_rates, vec![125]);
        assert_eq!(info.dpi_stages, vec![800, 1600, 3200]);

        // 3 chunks for 56B DPI report + 1 chunk for 15B light report = 4 GATT writes on 0xFEE3.
        assert_eq!(driver.transport.writes.len(), 4);
        assert!(driver
            .transport
            .writes
            .iter()
            .all(|(uuid, _)| *uuid == GATT_CHAR_WRITE_UUID16));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
