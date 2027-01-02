//! Shared OEM `0x1D57` driver for Attack Shark X11/X6/V6 and Delux M800 Mini/1/2 (wired + FA60).
//!
//! Transport: HID Feature reports on the collection with Usage Page `0x000B`, Usage `0`, and
//! asynchronous `0x03` notifications read from the same HID handle.

pub mod ble;
pub mod models;
pub mod protocol;

use crate::driver::attack_shark_x11_buttons::{self as buttons, ButtonMap};
use crate::driver::oem_1d57::models::{
    ModelSpec, OemModel, PollingEncoding, PID_DONGLE, SPEC_X11, VID,
};
use crate::driver::oem_1d57::protocol::{
    check_power_for, decode_dual_nibble_polling, extract_model_byte, hex, native_mode_from_name,
    parse_battery_event, parse_snapshot, parse_write_ack, polling_hz, polling_report,
    polling_report_dual_nibble, snap_dpi_for, validate_reply, Battery, DpiReport, LightReport,
    Settings, DPI_LEN, LIGHT_LEN, POLLING, POLLING_LEN, REPORT_BUTTONS, REPORT_CTRL, REPORT_DPI,
    REPORT_LIGHT, REPORT_POLLING, REPORT_SNAPSHOT, REPORT_VERSION,
};
use crate::driver::{
    ButtonAction, DetectedMouse, DeviceInfo, DriverCaps, IdleLightingMode, LightingEffect,
    MouseDriver, NativeLedState, NativeLighting, OnboardProfileConfig, PowerSettings,
};
use crate::error::{MouseError, Result};
use crate::hwlock::{self, HwLock};
use hidapi::{HidApi, HidDevice};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

const USAGE_PAGE_CONFIG: u16 = 0x000B;
const DONGLE_PROBE_MS: u64 = 150;
const REPORT_CACHE_LEN: usize = DPI_LEN + LIGHT_LEN + POLLING_LEN;

/// Explicit model hint set by CLI `--device x11|x6|v6` to disambiguate the shared `1D57:FA60` dongle.
static PREFERRED_MODEL: AtomicU8 = AtomicU8::new(0);
static DONGLE_HW_CONFIRMED: AtomicBool = AtomicBool::new(false);

pub fn is_dongle_hw_confirmed() -> bool {
    DONGLE_HW_CONFIRMED.load(Ordering::Relaxed)
}

pub fn set_preferred_model(model: Option<OemModel>) {
    let v = match model {
        None => 0,
        Some(OemModel::X11) => 1,
        Some(OemModel::X6) => 2,
        Some(OemModel::V6) => 3,
        Some(OemModel::DeluxM800Mini) => 4,
        Some(OemModel::DeluxM800Mini1) => 5,
        Some(OemModel::DeluxM800Mini2) => 6,
    };
    PREFERRED_MODEL.store(v, Ordering::Relaxed);
}

pub fn preferred_model() -> Option<OemModel> {
    match PREFERRED_MODEL.load(Ordering::Relaxed) {
        1 => Some(OemModel::X11),
        2 => Some(OemModel::X6),
        3 => Some(OemModel::V6),
        4 => Some(OemModel::DeluxM800Mini),
        5 => Some(OemModel::DeluxM800Mini1),
        6 => Some(OemModel::DeluxM800Mini2),
        _ => None,
    }
}

pub(crate) fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

fn is_config_interface(dev: &hidapi::DeviceInfo) -> bool {
    dev.vendor_id() == VID
        && (dev.product_id() == PID_DONGLE
            || ModelSpec::from_wired_pid(dev.product_id()).is_some())
        && dev.usage_page() == USAGE_PAGE_CONFIG
        && dev.usage() == 0
}

fn spec_from_dpi_report_tail(tail: u8) -> Option<&'static ModelSpec> {
    match tail {
        0x01 => Some(&models::SPEC_X6),
        0x03 => Some(&models::SPEC_M800_MINI),
        _ => None,
    }
}

fn resolve_dongle_fallback(
    dir: &Path,
    preferred: Option<OemModel>,
    product_string: Option<&str>,
) -> (&'static ModelSpec, bool) {
    if let Some(model) = preferred {
        return (ModelSpec::for_model(model), false);
    }
    if let Some(spec) = product_string.and_then(ModelSpec::from_product_string) {
        return (spec, true);
    }
    if let Some(model) = crate::cache::load_dongle_model(dir, VID, PID_DONGLE) {
        return (ModelSpec::for_model(model), false);
    }
    (&SPEC_X11, false)
}

fn resolve_spec_static(pid: u16, product_string: Option<&str>) -> &'static ModelSpec {
    if let Some(spec) = ModelSpec::from_wired_pid(pid) {
        return spec;
    }
    resolve_dongle_fallback(
        &crate::profiles::default_config_dir(),
        preferred_model(),
        product_string,
    )
    .0
}

fn poll_model_byte(device: &HidDevice, duration: Duration) -> Option<&'static ModelSpec> {
    let deadline = Instant::now() + duration;
    let mut buf = [0u8; 16];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match device.read_timeout(&mut buf, left.as_millis().max(1) as i32) {
            Ok(n) if n >= 3 => {
                if let Some(spec) = extract_model_byte(&buf[..n]).and_then(ModelSpec::from_model_byte)
                {
                    return Some(spec);
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    None
}

/// Safe read-only active probe (`REPORT_VERSION` / `REPORT_DPI` via `REPORT_CTRL`) to elicit a
/// `0x03 <model_byte>` notification or read unique DPI report tail bytes even when the mouse is idle.
fn active_probe_dongle(device: &HidDevice) -> Option<&'static ModelSpec> {
    if device
        .send_feature_report(&[REPORT_CTRL, REPORT_VERSION, 8, 0, 0, 0, 0, 0])
        .is_err()
    {
        return None;
    }
    if let Some(spec) = poll_model_byte(device, Duration::from_millis(DONGLE_PROBE_MS)) {
        return Some(spec);
    }
    let mut ctrl = [0u8; 8];
    ctrl[0] = REPORT_CTRL;
    if device.get_feature_report(&mut ctrl).is_ok() && ctrl[1] == 1 {
        let mut ver = [0u8; 8];
        ver[0] = REPORT_VERSION;
        let _ = device.get_feature_report(&mut ver);

        if device
            .send_feature_report(&[REPORT_CTRL, REPORT_DPI, DPI_LEN as u8, 0, 1, 0, 0, 0])
            .is_ok()
        {
            if let Some(spec) = poll_model_byte(device, Duration::from_millis(DONGLE_PROBE_MS)) {
                return Some(spec);
            }
            let mut ctrl_dpi = [0u8; 8];
            ctrl_dpi[0] = REPORT_CTRL;
            if device.get_feature_report(&mut ctrl_dpi).is_ok() && ctrl_dpi[1] == 1 {
                let mut buf = [0u8; DPI_LEN];
                buf[0] = REPORT_DPI;
                if device.get_feature_report(&mut buf).is_ok()
                    && validate_reply(REPORT_DPI, &buf).is_ok()
                {
                    if let Some(spec) = spec_from_dpi_report_tail(buf[49]) {
                        return Some(spec);
                    }
                }
            }
        }
    }
    None
}

/// Probe on the shared `1D57:FA60` dongle for a `0x03 <model_byte>` notification, falling back to
/// safe read-only `GetFeature` queries and finally the cached dongle model.
fn probe_dongle_spec(
    device: &HidDevice,
    product_string: Option<&str>,
) -> (&'static ModelSpec, bool) {
    if let Some(model) = preferred_model() {
        DONGLE_HW_CONFIRMED.store(false, Ordering::Relaxed);
        return (ModelSpec::for_model(model), false);
    }
    let dir = crate::profiles::default_config_dir();
    if let Some(spec) = product_string.and_then(ModelSpec::from_product_string) {
        crate::cache::save_dongle_model(&dir, VID, PID_DONGLE, spec.model);
        DONGLE_HW_CONFIRMED.store(true, Ordering::Relaxed);
        return (spec, true);
    }
    if let Some(spec) = poll_model_byte(device, Duration::from_millis(DONGLE_PROBE_MS)) {
        crate::cache::save_dongle_model(&dir, VID, PID_DONGLE, spec.model);
        DONGLE_HW_CONFIRMED.store(true, Ordering::Relaxed);
        return (spec, true);
    }
    if let Some(spec) = active_probe_dongle(device) {
        crate::cache::save_dongle_model(&dir, VID, PID_DONGLE, spec.model);
        DONGLE_HW_CONFIRMED.store(true, Ordering::Relaxed);
        return (spec, true);
    }
    DONGLE_HW_CONFIRMED.store(false, Ordering::Relaxed);
    resolve_dongle_fallback(&dir, None, None)
}

pub fn detect(api: &HidApi) -> Vec<DetectedMouse> {
    let mut seen = std::collections::HashSet::new();
    api.device_list()
        .filter(|d| is_config_interface(d))
        .filter_map(|dev| {
            let path = dev.path().to_string_lossy().into_owned();
            if !seen.insert(path.clone()) {
                return None;
            }
            let product_raw = dev.product_string();
            let spec = resolve_spec_static(dev.product_id(), product_raw);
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
) -> Result<Option<Oem1d57Driver>> {
    let mut failure = None;
    for info in api.device_list().filter(|d| {
        is_config_interface(d)
            && filter_vid.is_none_or(|v| v == d.vendor_id())
            && filter_pid.is_none_or(|p| p == d.product_id())
    }) {
        let lock = hold_hw_lock
            .then(|| hwlock::acquire(Duration::from_secs(10)))
            .flatten();
        let path = info.path().to_string_lossy().into_owned();
        let device = match info.open_device(api) {
            Ok(device) => device,
            Err(source) => {
                let error =
                    crate::driver::open_error(info.vendor_id(), info.product_id(), &path, source);
                crate::driver::keep_failure(&mut failure, error);
                continue;
            }
        };
        let pid = info.product_id();
        let product_raw = info.product_string();
        let (spec, dongle_hw_confirmed) = if let Some(spec) = ModelSpec::from_wired_pid(pid) {
            (spec, true)
        } else {
            probe_dongle_spec(&device, product_raw)
        };
        let product = product_raw
            .filter(|s| !s.is_empty())
            .unwrap_or(spec.display_name)
            .to_string();
        return Ok(Some(Oem1d57Driver {
            spec,
            device,
            pid,
            path,
            product,
            serial: info.serial_number().filter(|s| !s.is_empty()).map(String::from),
            dongle_hw_confirmed,
            wrote: false,
            readback_supported: spec.strict_readback.then_some(true),
            warned_fallback: false,
            _lock: lock,
        }));
    }
    failure.map_or(Ok(None), Err)
}

/// Listen for the next battery event on any supported Attack Shark OEM `1D57` mouse.
pub fn read_battery(
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    timeout: Duration,
) -> Result<Option<Battery>> {
    let api = HidApi::new()?;
    let Some(mouse) = try_open(&api, filter_vid, filter_pid, false)? else {
        return Err(MouseError::DeviceNotFound);
    };
    let deadline = Instant::now() + timeout;
    let mut event = [0u8; 8];
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let n = mouse
            .device
            .read_timeout(&mut event, left.as_millis() as i32)?;
        let slice = &event[..n];
        if let Some(battery) = parse_battery_event(slice, mouse.spec, mouse.wireless()) {
            if mouse.pid == PID_DONGLE {
                crate::cache::save_dongle_model(
                    &crate::profiles::default_config_dir(),
                    VID,
                    PID_DONGLE,
                    mouse.spec.model,
                );
                DONGLE_HW_CONFIRMED.store(true, Ordering::Relaxed);
            }
            return Ok(Some(battery));
        }
        // On the shared FA60 dongle without an explicit `--device`, decode by the event's own model byte.
        if mouse.pid == PID_DONGLE && preferred_model().is_none() {
            if let Some(spec) = extract_model_byte(slice).and_then(ModelSpec::from_model_byte) {
                if let Some(battery) = parse_battery_event(slice, spec, mouse.wireless()) {
                    crate::cache::save_dongle_model(
                        &crate::profiles::default_config_dir(),
                        VID,
                        PID_DONGLE,
                        spec.model,
                    );
                    DONGLE_HW_CONFIRMED.store(true, Ordering::Relaxed);
                    return Ok(Some(battery));
                }
            }
        }
    }
    Ok(None)
}

// ---- Local report cache for models without GetFeature readback (X6/V6) ----------------------

fn report_cache_path(dir: &Path, spec: &ModelSpec) -> PathBuf {
    dir.join(format!("{}-reports.bin", spec.driver_name))
}

fn default_polling_report(spec: &ModelSpec) -> [u8; POLLING_LEN] {
    match spec.polling_encoding {
        PollingEncoding::Standard1K => polling_report(1000).expect("1000 Hz is valid"),
        PollingEncoding::DualNibble8K => {
            polling_report_dual_nibble(1000, 1000).expect("1000/1000 Hz is valid")
        }
    }
}

fn default_reports(spec: &ModelSpec) -> (DpiReport, LightReport, [u8; POLLING_LEN]) {
    (
        DpiReport::vendor_default_for(spec),
        LightReport::vendor_default_for(spec),
        default_polling_report(spec),
    )
}

pub(crate) fn load_cached_reports(
    dir: &Path,
    spec: &ModelSpec,
) -> (DpiReport, LightReport, [u8; POLLING_LEN]) {
    let path = report_cache_path(dir, spec);
    let Ok(bytes) = std::fs::read(&path) else {
        return default_reports(spec);
    };
    if bytes.len() != REPORT_CACHE_LEN {
        return default_reports(spec);
    }
    let dpi_slice = &bytes[..DPI_LEN];
    let light_slice = &bytes[DPI_LEN..DPI_LEN + LIGHT_LEN];
    let poll_slice = &bytes[DPI_LEN + LIGHT_LEN..];
    let poll_valid = match spec.polling_encoding {
        PollingEncoding::Standard1K => polling_hz(poll_slice[3]).is_some(),
        PollingEncoding::DualNibble8K => decode_dual_nibble_polling(poll_slice[3]).is_some(),
    };
    if validate_reply(REPORT_DPI, dpi_slice).is_err()
        || validate_reply(REPORT_LIGHT, light_slice).is_err()
        || poll_slice[0] != REPORT_POLLING
        || usize::from(poll_slice[1]) != POLLING_LEN
        || poll_slice[4] != !poll_slice[3]
        || !poll_valid
    {
        return default_reports(spec);
    }
    let mut dpi = [0u8; DPI_LEN];
    dpi.copy_from_slice(dpi_slice);
    let mut light = [0u8; LIGHT_LEN];
    light.copy_from_slice(light_slice);
    let mut polling = [0u8; POLLING_LEN];
    polling.copy_from_slice(poll_slice);
    (DpiReport(dpi), LightReport(light), polling)
}

pub(crate) fn save_cached_reports(
    dir: &Path,
    spec: &ModelSpec,
    dpi: &DpiReport,
    light: &LightReport,
    polling: &[u8; POLLING_LEN],
) {
    let mut buf = Vec::with_capacity(REPORT_CACHE_LEN);
    buf.extend_from_slice(&dpi.0);
    buf.extend_from_slice(&light.0);
    buf.extend_from_slice(polling);
    let path = report_cache_path(dir, spec);
    if let Err(e) = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, &buf)) {
        eprintln!("[mousectl][warn] could not write {}: {e}", path.display());
    }
}

pub(crate) fn complete_buttons(report: Result<[u8; buttons::BUTTONS_LEN]>) -> Result<ButtonMap> {
    let cached = ButtonMap::load(&ButtonMap::cache_path())?.unwrap_or_else(ButtonMap::factory);
    Ok(ButtonMap::from_report(&report?, &cached))
}

/// Bring the button cache, which the GUI edits, in line with what the mouse holds.
pub(crate) fn refresh_cache(map: &ButtonMap) {
    let path = ButtonMap::cache_path();
    let Ok(cached) = ButtonMap::load(&path) else {
        return;
    };
    if cached.as_ref() == Some(map) || (cached.is_none() && *map == ButtonMap::factory()) {
        return;
    }
    let drops_macro = cached.is_some_and(|c| {
        c.actions
            .iter()
            .zip(&map.actions)
            .any(|(old, new)| matches!(old, ButtonAction::Macro(_)) && old != new)
    });
    if drops_macro {
        let _ = std::fs::copy(&path, path.with_extension("toml.bak"));
    }
    if let Err(e) = map.save(&path) {
        eprintln!("[mousectl][warn] {e}");
    }
}

/// Keep the first value ever seen for each report, before this program changed it.
pub(crate) fn backup_once(spec: &ModelSpec, report: &[u8]) {
    let dir = crate::profiles::default_config_dir();
    let prefix = if spec.model == OemModel::X11 {
        "x11"
    } else {
        spec.driver_name
    };
    let path = dir.join(format!("{prefix}-report-{:02x}-initial.bin", report[0]));
    if path.exists() {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, report)) {
        eprintln!("[mousectl][warn] could not save backup {}: {e}", path.display());
    }
}

// ---- Driver ---------------------------------------------------------------------------------

pub struct Oem1d57Driver {
    pub(crate) spec: &'static ModelSpec,
    device: HidDevice,
    pid: u16,
    path: String,
    product: String,
    serial: Option<String>,
    dongle_hw_confirmed: bool,
    /// Set by any write: from then on the settings are read report by report, the way writes are
    /// verified.
    wrote: bool,
    /// `Some(true)` once GetFeature answered, `Some(false)` once a non-strict model fell back.
    readback_supported: Option<bool>,
    warned_fallback: bool,
    _lock: Option<HwLock>,
}

impl Oem1d57Driver {
    fn wireless(&self) -> bool {
        self.pid == PID_DONGLE
    }

    fn settle(&self) -> Duration {
        Duration::from_millis(if self.wireless() { 500 } else { 200 })
    }

    fn request<const N: usize>(&self, id: u8, flag: u8) -> Result<[u8; N]> {
        self.request_tries(id, flag, if self.spec.strict_readback { 5 } else { 2 })
    }

    fn request_tries<const N: usize>(&self, id: u8, flag: u8, tries: u8) -> Result<[u8; N]> {
        for _ in 0..tries {
            self.device
                .send_feature_report(&[REPORT_CTRL, id, N as u8, 0, flag, 0, 0, 0])?;
            std::thread::sleep(self.settle());
            let mut ctrl = [0u8; 8];
            ctrl[0] = REPORT_CTRL;
            self.device.get_feature_report(&mut ctrl)?;
            if ctrl[1] == 1 {
                let mut buf = [0u8; N];
                buf[0] = id;
                self.device.get_feature_report(&mut buf)?;
                return Ok(buf);
            }
        }
        Err(MouseError::Protocol(format!(
            "{} did not answer the read of report {id:#04x} (asleep or off? move the mouse and retry)",
            self.spec.display_name
        )))
    }

    fn send_report(&mut self, report: &[u8]) -> Result<()> {
        self.wrote = true;
        if !self.wireless() {
            self.device.send_feature_report(report)?;
            std::thread::sleep(self.settle());
            return Ok(());
        }
        let mut event = [0u8; 8];
        while self.device.read_timeout(&mut event, 0)? > 0 {}
        for _ in 0..10 {
            self.device.send_feature_report(report)?;
            let deadline = Instant::now() + self.settle();
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                let n = self
                    .device
                    .read_timeout(&mut event, left.as_millis() as i32)?;
                if parse_write_ack(&event[..n], self.spec.model_byte, report[0]) == Some(true) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn send_unreadable(&mut self, id: u8, packets: &[&[u8]]) -> Result<()> {
        self.wrote = true;
        let mut event = [0u8; 8];
        while self.device.read_timeout(&mut event, 0)? > 0 {}
        for _ in 0..10 {
            for packet in packets {
                self.device.send_feature_report(packet)?;
                std::thread::sleep(self.settle());
            }
            if !self.wireless() {
                return Ok(());
            }
            let deadline = Instant::now() + self.settle();
            while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                let n = self
                    .device
                    .read_timeout(&mut event, left.as_millis() as i32)?;
                if parse_write_ack(&event[..n], self.spec.model_byte, id) == Some(true) {
                    return Ok(());
                }
            }
        }
        Err(MouseError::Protocol(format!(
            "the mouse did not acknowledge report {id:#04x} (asleep or off? move it and retry)"
        )))
    }

    fn read_config<const N: usize>(&mut self, id: u8) -> Result<[u8; N]> {
        let buf: [u8; N] = self.request(id, 1)?;
        validate_reply(id, &buf)?;
        Ok(buf)
    }

    fn warn_fallback_once(&mut self, reason: &str) {
        if !self.warned_fallback {
            self.warned_fallback = true;
            eprintln!(
                "[mousectl][warn] {} GetFeature readback unavailable ({reason}); using local report cache",
                self.spec.display_name
            );
        }
    }

    fn read_config_with_fallback<const N: usize>(
        &mut self,
        id: u8,
        fallback: [u8; N],
    ) -> Result<([u8; N], bool)> {
        if self.spec.strict_readback {
            return self.read_config::<N>(id).map(|b| (b, true));
        }
        if self.readback_supported == Some(false) {
            return Ok((fallback, false));
        }
        match self.read_config::<N>(id) {
            Ok(buf) => {
                self.readback_supported = Some(true);
                Ok((buf, true))
            }
            Err(e) => {
                self.readback_supported = Some(false);
                self.warn_fallback_once(&e.to_string());
                Ok((fallback, false))
            }
        }
    }

    fn write_config<const N: usize>(&mut self, old: &[u8; N], new: &[u8; N]) -> Result<()> {
        if old == new {
            return Ok(());
        }
        backup_once(self.spec, old);
        let mut last = [0u8; N];
        let mut verified = false;
        for _ in 0..3 {
            self.send_report(new)?;
            if !self.spec.strict_readback && self.readback_supported == Some(false) {
                verified = true;
                break;
            }
            match self
                .request_tries::<N>(new[0], 1, if self.spec.strict_readback { 5 } else { 1 })
                .and_then(|b| {
                    validate_reply(new[0], &b)?;
                    Ok(b)
                }) {
                Ok(buf) => {
                    self.readback_supported = Some(true);
                    last = buf;
                    if last[3..] == new[3..] {
                        verified = true;
                        break;
                    }
                }
                Err(e) if !self.spec.strict_readback => {
                    self.readback_supported = Some(false);
                    self.warn_fallback_once(&e.to_string());
                    verified = true;
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        if !verified {
            return Err(MouseError::Protocol(format!(
                "write of report {:#04x} was not confirmed.\n  sent: {}\n  read: {}",
                new[0],
                hex(new),
                hex(&last)
            )));
        }
        if !self.spec.strict_readback {
            self.persist_report_to_cache(new);
        }
        Ok(())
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

    fn read_buttons(&self) -> Result<[u8; buttons::BUTTONS_LEN]> {
        let buf = self.request(REPORT_BUTTONS, 1)?;
        validate_reply(REPORT_BUTTONS, &buf)?;
        Ok(buf)
    }

    fn current_buttons(&self) -> Result<ButtonMap> {
        if !self.spec.strict_readback && self.readback_supported == Some(false) {
            return Ok(ButtonMap::load(&ButtonMap::cache_path())?
                .unwrap_or_else(ButtonMap::factory));
        }
        complete_buttons(self.read_buttons())
    }

    fn read_settings(&mut self) -> Result<(Settings, bool)> {
        if self.wireless() && !self.wrote && self.readback_supported != Some(false) {
            match self
                .request_tries(REPORT_SNAPSHOT, 1, 2)
                .and_then(|s| parse_snapshot(&s))
            {
                Ok(settings) => {
                    self.readback_supported = Some(true);
                    if !self.spec.strict_readback {
                        save_cached_reports(
                            &crate::profiles::default_config_dir(),
                            self.spec,
                            &settings.dpi,
                            &settings.light,
                            &settings.polling,
                        );
                    }
                    return Ok((settings, true));
                }
                Err(e) => {
                    if self.spec.strict_readback {
                        eprintln!("[mousectl][warn] reading the reports one by one: {e}");
                    }
                }
            }
        }
        let dir = crate::profiles::default_config_dir();
        let (cached_dpi, cached_light, cached_polling) = load_cached_reports(&dir, self.spec);
        let (dpi_raw, dpi_hw) = self.read_config_with_fallback(REPORT_DPI, cached_dpi.0)?;
        let (light_raw, light_hw) = self.read_config_with_fallback(REPORT_LIGHT, cached_light.0)?;
        let (polling, poll_hw) = self.read_config_with_fallback(REPORT_POLLING, cached_polling)?;
        let buttons = if !self.spec.strict_readback && self.readback_supported == Some(false) {
            Err(MouseError::Protocol("readback unsupported".into()))
        } else {
            self.read_buttons()
        };
        let dpi = DpiReport(dpi_raw);
        let light = LightReport(light_raw);
        let from_hw = dpi_hw && light_hw && poll_hw;
        if from_hw && !self.spec.strict_readback {
            save_cached_reports(&dir, self.spec, &dpi, &light, &polling);
        }
        Ok((
            Settings {
                dpi,
                light,
                polling,
                buttons,
            },
            from_hw,
        ))
    }

    fn read_dpi(&mut self) -> Result<DpiReport> {
        let fallback = load_cached_reports(&crate::profiles::default_config_dir(), self.spec).0;
        self.read_config_with_fallback(REPORT_DPI, fallback.0)
            .map(|(b, _)| DpiReport(b))
    }

    fn read_light(&mut self) -> Result<LightReport> {
        let fallback = load_cached_reports(&crate::profiles::default_config_dir(), self.spec).1;
        self.read_config_with_fallback(REPORT_LIGHT, fallback.0)
            .map(|(b, _)| LightReport(b))
    }

    fn read_polling(&mut self) -> Result<[u8; POLLING_LEN]> {
        let fallback = load_cached_reports(&crate::profiles::default_config_dir(), self.spec).2;
        self.read_config_with_fallback(REPORT_POLLING, fallback)
            .map(|(b, _)| b)
    }

    fn change_dpi(&mut self, f: impl FnOnce(&mut DpiReport, &ModelSpec) -> Result<()>) -> Result<()> {
        let old = self.read_dpi()?;
        let mut new = old.clone();
        f(&mut new, self.spec)?;
        self.write_config(&old.0, &new.0)
    }

    fn change_light(
        &mut self,
        f: impl FnOnce(&mut LightReport, &ModelSpec) -> Result<()>,
    ) -> Result<()> {
        let old = self.read_light()?;
        let mut new = old.clone();
        f(&mut new, self.spec)?;
        self.write_config(&old.0, &new.0)
    }
}

impl MouseDriver for Oem1d57Driver {
    fn driver_name(&self) -> &'static str {
        self.spec.driver_name
    }

    fn capabilities(&self) -> DriverCaps {
        self.spec.caps
    }

    fn info(&mut self) -> Result<DeviceInfo> {
        let (
            Settings {
                dpi,
                light,
                polling,
                buttons: button_report,
            },
            from_hw,
        ) = self.read_settings()?;

        let (button_map, button_source) = match complete_buttons(button_report) {
            Ok(map) => {
                refresh_cache(&map);
                (map, "read from the mouse")
            }
            Err(e) => {
                if self.spec.strict_readback {
                    eprintln!("[mousectl][warn] could not read the buttons: {e}");
                }
                let cached = ButtonMap::load(&ButtonMap::cache_path())?;
                (
                    cached.unwrap_or_else(ButtonMap::factory),
                    "local cache (the mouse did not answer)",
                )
            }
        };
        let version: Option<[u8; 8]> = if self.spec.strict_readback || from_hw {
            self.request_tries(
                REPORT_VERSION,
                0,
                if self.spec.strict_readback { 5 } else { 1 },
            )
            .ok()
        } else {
            None
        };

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
                if self.wireless() {
                    "2.4 GHz dongle"
                } else {
                    "USB cable"
                }
                .into(),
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
            ("Button map".into(), button_source.into()),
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
        ];
        if let Some(lod) = dpi.lod_high_for(self.spec) {
            extra_details.push(("LOD".into(), if lod { "2 mm (high)" } else { "1 mm (low)" }.into()));
        }
        if !self.spec.strict_readback {
            extra_details.push((
                "Settings source".into(),
                if from_hw {
                    "read from the mouse"
                } else {
                    "local cache (GetFeature unavailable)"
                }
                .into(),
            ));
            extra_details.push((
                "Experimental".into(),
                "yes (not yet hardware-verified)".into(),
            ));
        }
        if self.pid == PID_DONGLE {
            extra_details.push((
                "Dongle model".into(),
                if self.dongle_hw_confirmed {
                    "confirmed"
                } else {
                    "fallback (unconfirmed)"
                }
                .into(),
            ));
        }
        if let Some(v) = version.filter(|v| v[0] == REPORT_VERSION) {
            extra_details.push(("Firmware".into(), format!("{:02X}{:02X}", v[2], v[3])));
        }

        let polling_rate_hz = match self.spec.polling_encoding {
            PollingEncoding::Standard1K => polling_hz(polling[3]),
            PollingEncoding::DualNibble8K => decode_dual_nibble_polling(polling[3]).map(|(usb, _)| usb),
        };
        let has_led_ui =
            self.spec.caps.supports_free_rgb_color() || self.spec.caps.supports_native_lighting();
        Ok(DeviceInfo {
            driver: self.spec.driver_name.into(),
            product_name: self.product.clone(),
            vendor_id: VID,
            product_id: self.pid,
            serial: self.serial.clone(),
            hid_path: self.path.clone(),
            onboard_mode: Some(true),
            active_profile_sector: None,
            onboard_slots: Vec::new(),
            profile_format: None,
            polling_rate_hz,
            supported_polling_rates: POLLING.iter().map(|(h, _)| *h).collect(),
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

    fn set_polling_rate(&mut self, hz: u16) -> Result<()> {
        let old = self.read_polling()?;
        let new = match self.spec.polling_encoding {
            PollingEncoding::Standard1K => polling_report(hz)?,
            PollingEncoding::DualNibble8K => {
                let hs_hz = decode_dual_nibble_polling(old[3])
                    .map(|(_, hs)| hs)
                    .unwrap_or(1000);
                polling_report_dual_nibble(hz, hs_hz)?
            }
        };
        self.write_config(&old, &new)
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
            let chunks = buttons::macro_chunks(&report, self.wireless());
            let packets: Vec<&[u8]> = chunks.iter().map(|c| c.as_slice()).collect();
            self.send_unreadable(report[0], &packets)?;
        }
        let report = map.report()?;
        if self.readback_supported != Some(false) {
            if let Ok(old) = self.read_buttons() {
                backup_once(self.spec, &old);
            }
        }
        self.send_unreadable(report[0], &[&report])?;
        if self.readback_supported != Some(false) {
            match self.read_buttons() {
                Ok(stored) if stored != report => {
                    return Err(MouseError::Protocol(format!(
                        "the button map was not stored.\n  sent: {}\n  read: {}",
                        hex(&report),
                        hex(&stored)
                    )))
                }
                Ok(_) => {
                    self.readback_supported = Some(true);
                }
                Err(e) => {
                    if self.spec.strict_readback {
                        eprintln!("[mousectl][warn] could not verify the button map: {e}");
                    } else {
                        self.readback_supported = Some(false);
                        self.warn_fallback_once(&e.to_string());
                    }
                }
            }
        }
        map.save(&ButtonMap::cache_path())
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
        let old_poll = self.read_polling()?;
        let default_poll = default_polling_report(spec);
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
        if self.spec.caps.supports_free_rgb_color() {
            if let LightingEffect::Fixed { color } = config.lighting {
                self.change_light(|r, spec| {
                    r.set_color_for(spec, color);
                    Ok(())
                })?;
            }
        }
        if let Some(actions) = &config.buttons {
            let old = match self.current_buttons() {
                Ok(map) => map,
                Err(_) => ButtonMap::load(&ButtonMap::cache_path())?
                    .unwrap_or_else(ButtonMap::factory),
            };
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

/// Snap a DPI to the model's supported curve.
pub fn snap_dpi_by_driver(driver_name: &str, dpi: u16) -> u16 {
    ModelSpec::from_driver_name(driver_name)
        .map_or(dpi, |spec| snap_dpi_for(spec, dpi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::oem_1d57::models::{SPEC_V6, SPEC_X6};

    #[test]
    fn report_cache_round_trips_and_recovers_from_corruption() {
        let dir = std::env::temp_dir().join(format!(
            "mousectl_oem1d57_cache_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        // Missing cache yields vendor defaults.
        let (dpi0, light0, poll0) = load_cached_reports(&dir, &SPEC_X6);
        assert_eq!(dpi0, DpiReport::vendor_default_for(&SPEC_X6));
        assert_eq!(light0, LightReport::vendor_default_for(&SPEC_X6));
        assert_eq!(poll0, polling_report(1000).unwrap());

        // Modified settings round-trip cleanly.
        let mut dpi = dpi0;
        dpi.set_stages_for(&SPEC_X6, &[400, 800, 26000], 2).unwrap();
        let mut light = light0;
        light.set_mode_for(&SPEC_X6, 9);
        light.set_brightness_for(&SPEC_X6, 4).unwrap();
        let poll = polling_report(500).unwrap();
        save_cached_reports(&dir, &SPEC_X6, &dpi, &light, &poll);

        let (dpi1, light1, poll1) = load_cached_reports(&dir, &SPEC_X6);
        assert_eq!(dpi1, dpi);
        assert_eq!(light1, light);
        assert_eq!(poll1, poll);

        // Corrupted cache falls back safely to defaults.
        let path = report_cache_path(&dir, &SPEC_X6);
        let mut bad = std::fs::read(&path).unwrap();
        bad[10] ^= 0xFF;
        std::fs::write(&path, &bad).unwrap();
        let (dpi2, _, _) = load_cached_reports(&dir, &SPEC_X6);
        assert_eq!(dpi2, DpiReport::vendor_default_for(&SPEC_X6));

        // Static PID / product string disambiguation for V6 and X6.
        assert_eq!(resolve_spec_static(models::PID_X6_WIRED, None).model, OemModel::X6);
        assert_eq!(resolve_spec_static(models::PID_V6_WIRED, None).model, OemModel::V6);
        assert_eq!(
            resolve_spec_static(models::PID_DONGLE, Some("ATTACK SHARK V6 2.4G")).model,
            OemModel::V6
        );
        assert_eq!(
            resolve_spec_static(models::PID_DONGLE, Some("X6 Wireless")).model,
            OemModel::X6
        );
        assert_eq!(
            resolve_dongle_fallback(&dir, None, Some("2.4G Wireless Receiver"))
                .0
                .model,
            OemModel::X11
        );
        let _ = SPEC_V6;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dongle_fallback_prefers_cache_before_x11_and_validates_tail_bytes() {
        let dir = std::env::temp_dir().join(format!(
            "mousectl_oem1d57_fallback_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // Empty cache -> falls back to X11 (unconfirmed).
        let (spec0, conf0) = resolve_dongle_fallback(&dir, None, None);
        assert_eq!(spec0.model, OemModel::X11);
        assert!(!conf0);

        // Cached dongle model wins over X11 default.
        crate::cache::save_dongle_model(&dir, VID, PID_DONGLE, OemModel::V6);
        let (spec1, conf1) = resolve_dongle_fallback(&dir, None, None);
        assert_eq!(spec1.model, OemModel::V6);
        assert!(!conf1);

        // Explicit product string confirms hardware.
        let (spec2, conf2) = resolve_dongle_fallback(&dir, None, Some("ATTACK SHARK X6"));
        assert_eq!(spec2.model, OemModel::X6);
        assert!(conf2);

        // Preferred override takes precedence over cache and product string.
        let (spec3, conf3) =
            resolve_dongle_fallback(&dir, Some(OemModel::DeluxM800Mini1), Some("ATTACK SHARK X6"));
        assert_eq!(spec3.model, OemModel::DeluxM800Mini1);
        assert!(!conf3);

        // DPI report tail byte distinguishes X6 (0x01) and M800 Mini (0x03), leaving 0x02 ambiguous.
        assert_eq!(spec_from_dpi_report_tail(0x01).unwrap().model, OemModel::X6);
        assert_eq!(
            spec_from_dpi_report_tail(0x03).unwrap().model,
            OemModel::DeluxM800Mini
        );
        assert!(spec_from_dpi_report_tail(0x02).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
