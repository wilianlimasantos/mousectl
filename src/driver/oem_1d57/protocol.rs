//! Wire codecs for OEM `0x1D57` mice (Attack Shark X11/X6/V6 and Delux M800 Mini/1/2).

use crate::driver::attack_shark_x11_buttons as buttons;
use crate::driver::oem_1d57::models::{
    BatteryEncoding, DpiEncoding, ModelSpec, STAGE_COUNT,
};
use crate::driver::{PowerSettings, RgbColor};
use crate::error::{MouseError, Result};

pub const REPORT_CTRL: u8 = 0xA0;
pub const REPORT_DPI: u8 = 0x04;
pub const REPORT_LIGHT: u8 = 0x05;
pub const REPORT_POLLING: u8 = 0x06;
pub const REPORT_BUTTONS: u8 = 0x08;
pub const REPORT_SNAPSHOT: u8 = 0x0A;
pub const REPORT_VERSION: u8 = 0x0B;

pub const DPI_LEN: usize = 0x38;
pub const LIGHT_LEN: usize = 0x0F;
pub const POLLING_LEN: usize = 9;
pub const SNAPSHOT_LEN: usize = 128;

pub const DEEP_SLEEP_MAX: u8 = 60;
pub const SLEEP_HALF_MINUTES_MAX: u8 = 60;
pub const DEBOUNCE_MIN_MS: u8 = 4;
pub const DEBOUNCE_MAX_MS: u8 = 50;

pub const POLLING: [(u16, u8); 4] = [(125, 8), (250, 4), (500, 2), (1000, 1)];
pub const POLLING_8K: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

/// Big-endian 16-bit sum of `report[3..end]`, stored at `end`.
pub fn put_checksum(report: &mut [u8], end: usize) {
    let sum = report[3..end]
        .iter()
        .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)));
    report[end..end + 2].copy_from_slice(&sum.to_be_bytes());
}

pub fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn check_range(what: &str, value: u8, min: u8, max: u8) -> Result<()> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(MouseError::InvalidArgument(format!(
            "{what} must be {min}..={max}, got {value}"
        )))
    }
}

pub fn check_power_for(spec: &ModelSpec, p: &PowerSettings) -> Result<()> {
    if let Some(min) = p.deep_sleep_minutes {
        check_range("deep sleep minutes", min, 1, DEEP_SLEEP_MAX)?;
    }
    if let Some(t) = p.sleep_half_minutes {
        check_range("sleep time (half minutes)", t, 1, SLEEP_HALF_MINUTES_MAX)?;
    }
    if let Some(ms) = p.debounce_ms {
        check_range(
            "debounce (ms)",
            ms,
            spec.debounce_min_ms,
            spec.debounce_max_ms,
        )?;
        if spec.debounce_step_ms > 1 && ms % spec.debounce_step_ms != 0 {
            return Err(MouseError::InvalidArgument(format!(
                "debounce (ms) must be a multiple of {}, got {ms}",
                spec.debounce_step_ms
            )));
        }
    }
    if p.lod_high.is_some() && !spec.lod_in_byte3 {
        return Err(MouseError::InvalidArgument(format!(
            "{} does not support configurable LOD",
            spec.display_name
        )));
    }
    Ok(())
}

// ---- DPI encoding ---------------------------------------------------------------------------

/// The sensor code for step `n` (1..=200) is the `n`-th positive integer not in this list.
const SKIPPED_CODES: [u8; 35] = [
    7, 13, 20, 26, 33, 40, 46, 53, 60, 66, 73, 80, 86, 93, 100, 106, 113, 120, 126, 133, 140, 146,
    153, 160, 166, 173, 180, 186, 193, 200, 206, 213, 220, 226, 233,
];

pub fn sensor_code(step: u16) -> u8 {
    (1..=u8::MAX)
        .filter(|c| !SKIPPED_CODES.contains(c))
        .nth(usize::from(step) - 1)
        .expect("step is within 1..=200")
}

pub fn sensor_step(code: u8) -> Option<u16> {
    (1..=200).find(|&s| sensor_code(s) == code)
}

/// One DPI stage on the wire for PAW3311 (X11): sensor code plus two doubling flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpiCode {
    pub code: u8,
    /// Bytes 16..24 of the report.
    pub x2: bool,
    /// Bit of bytes 6 and 7 of the report ("slider value >= 221").
    pub high: bool,
}

/// Nearest DPI the X11 UI can express: steps of 50 up to 10000, 100 up to 20000, then 200.
pub fn snap_dpi_x11(dpi: u16) -> u16 {
    let dpi = dpi.clamp(50, 22000);
    let step = match dpi {
        0..=10000 => 50,
        10001..=20000 => 100,
        _ => 200,
    };
    (dpi + step / 2) / step * step
}

pub fn encode_dpi_x11(dpi: u16) -> Result<DpiCode> {
    if !(50..=22000).contains(&dpi) || snap_dpi_x11(dpi) != dpi {
        return Err(MouseError::InvalidArgument(format!(
            "DPI {dpi} is not supported by the X11 (50..=22000; nearest: {})",
            snap_dpi_x11(dpi)
        )));
    }
    let (divisor, x2, high) = match dpi {
        0..=10000 => (50, false, false),
        10001..=12000 => (100, true, false),
        12001..=20000 => (100, false, true),
        _ => (200, true, true),
    };
    Ok(DpiCode {
        code: sensor_code(dpi / divisor),
        x2,
        high,
    })
}

pub fn decode_dpi_x11(c: DpiCode) -> Option<u16> {
    let scale = match (c.x2, c.high) {
        (false, false) => 50,
        (true, false) | (false, true) => 100,
        (true, true) => 200,
    };
    sensor_step(c.code).map(|s| s * scale)
}

/// Nearest DPI the V6 (PAW3311) curve can express (`50..=25000`).
pub fn snap_dpi_v6(dpi: u16) -> u16 {
    let dpi = dpi.clamp(50, 25000);
    match dpi {
        0..=10000 => (dpi + 25) / 50 * 50,
        10001..=20000 => (dpi + 50) / 100 * 100,
        20001..=24000 => (dpi + 100) / 200 * 200,
        24001..=24949 => {
            // `24075..=24900` snaps to `24150..=24900` (step 150); `24001..=24074` snaps to `24000`.
            let snapped = (dpi + 75) / 150 * 150;
            snapped.clamp(24000, 24900)
        }
        _ => 25000,
    }
}

/// Wire encoding for V6 (`AttackShark.exe` `FUN_0046ec90` LUTs): `(code, byte16_x2, bit6, bit7)`.
fn encode_dpi_v6(dpi: u16) -> Result<(u8, bool, bool, bool)> {
    if !(50..=25000).contains(&dpi) || snap_dpi_v6(dpi) != dpi {
        return Err(MouseError::InvalidArgument(format!(
            "DPI {dpi} is not supported by the Attack Shark V6 (50..=25000; nearest: {})",
            snap_dpi_v6(dpi)
        )));
    }
    Ok(match dpi {
        50..=10000 => (sensor_code(dpi / 50), false, false, false),
        10100..=12000 => (sensor_code(dpi / 100), true, false, false),
        12100..=20000 => (sensor_code(dpi / 100), false, true, false),
        20200..=24000 => (sensor_code(dpi / 200), true, true, false),
        24150..=24900 => (sensor_code(dpi / 150 + 1), false, false, true),
        25000 => (199, false, false, true),
        _ => unreachable!("snap_dpi_v6 validated the range"),
    })
}

fn decode_dpi_v6(code: u8, x2: bool, bit6: bool, bit7: bool) -> Option<u16> {
    match (bit7, bit6, x2) {
        (false, false, false) => sensor_step(code).map(|s| s * 50),
        (false, false, true) => sensor_step(code).map(|s| s * 100),
        (false, true, false) => sensor_step(code).map(|s| s * 100),
        (false, true, true) => sensor_step(code).map(|s| s * 200),
        (true, false, false) => {
            if code == 199 {
                Some(25000)
            } else {
                sensor_step(code)
                    .and_then(|s| s.checked_sub(1))
                    .filter(|&k| (161..=166).contains(&k))
                    .map(|k| k * 150)
            }
        }
        _ => None,
    }
}

pub fn snap_dpi_mini1(dpi: u16) -> u16 {
    let dpi = dpi.clamp(50, 12000);
    let step = if dpi <= 10000 { 50 } else { 100 };
    (dpi + step / 2) / step * step
}

fn encode_dpi_mini1(dpi: u16) -> Result<(u8, bool)> {
    if !(50..=12000).contains(&dpi) || snap_dpi_mini1(dpi) != dpi {
        return Err(MouseError::InvalidArgument(format!(
            "DPI {dpi} is not supported by the Delux M800 Mini 1 (50..=12000; nearest: {})",
            snap_dpi_mini1(dpi)
        )));
    }
    Ok(if dpi <= 10000 {
        (sensor_code(dpi / 50), false)
    } else {
        (sensor_code(dpi / 100), true)
    })
}

fn decode_dpi_mini1(code: u8, x2: bool) -> Option<u16> {
    sensor_step(code).map(|s| s * if x2 { 100 } else { 50 })
}

pub fn snap_dpi_for(spec: &ModelSpec, dpi: u16) -> u16 {
    match spec.dpi_encoding {
        DpiEncoding::Paw3311X11 => snap_dpi_x11(dpi),
        DpiEncoding::Linear50 { max_dpi } => {
            let dpi = dpi.clamp(spec.dpi_min, max_dpi);
            (dpi + 25) / 50 * 50
        }
        DpiEncoding::Paw3311V6 => snap_dpi_v6(dpi),
        DpiEncoding::Paw3311Mini1 => snap_dpi_mini1(dpi),
    }
}

// ---- report codecs --------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiReport(pub [u8; DPI_LEN]);

impl DpiReport {
    pub const CHECKSUM_AT: usize = 50;

    pub fn enabled_mask(&self) -> u8 {
        self.0[5]
    }

    pub fn enabled_slots(&self) -> Vec<usize> {
        (0..STAGE_COUNT)
            .filter(|i| self.enabled_mask() & (1 << i) != 0)
            .collect()
    }

    pub fn angle_snap(&self) -> bool {
        self.0[3] != 0
    }

    pub fn angle_snap_for(&self, spec: &ModelSpec) -> bool {
        if spec.lod_in_byte3 {
            self.0[6] != 0
        } else {
            self.angle_snap()
        }
    }

    pub fn lod_high_for(&self, spec: &ModelSpec) -> Option<bool> {
        spec.lod_in_byte3.then(|| self.0[3] != 0)
    }

    pub fn ripple_control(&self) -> bool {
        self.0[4] != 0
    }

    #[cfg(test)]
    pub fn set_sensor(&mut self, p: &PowerSettings) {
        if let Some(on) = p.angle_snap {
            self.0[3] = u8::from(on);
        }
        if let Some(on) = p.ripple_control {
            self.0[4] = u8::from(on);
        }
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
    }

    pub fn set_sensor_for(&mut self, spec: &ModelSpec, p: &PowerSettings) {
        if spec.lod_in_byte3 {
            if let Some(lod) = p.lod_high {
                self.0[3] = u8::from(lod);
            }
            if let Some(on) = p.ripple_control {
                self.0[4] = u8::from(on);
            }
            if let Some(on) = p.angle_snap {
                self.0[6] = u8::from(on);
            }
        } else {
            if let Some(on) = p.angle_snap {
                self.0[3] = u8::from(on);
            }
            if let Some(on) = p.ripple_control {
                self.0[4] = u8::from(on);
            }
            if spec.mirror_angle_snap_byte6 {
                self.0[6] = self.0[3];
            }
        }
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
    }

    #[cfg(test)]
    pub fn vendor_default() -> Self {
        Self::vendor_default_for(&crate::driver::oem_1d57::models::SPEC_X11)
    }

    pub fn vendor_default_for(spec: &ModelSpec) -> Self {
        let mut r = [0u8; DPI_LEN];
        r[..3].copy_from_slice(&[REPORT_DPI, DPI_LEN as u8, 1]);
        r[4] = 1;
        // Unused stages hold the lowest code, as on a real mouse.
        r[14..16].fill(1);
        let colors: [[u8; 3]; STAGE_COUNT] = [
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 255, 0],
            [0, 255, 255],
            [255, 0, 255],
            [255, 64, 0],
            [255, 255, 255],
        ];
        r[25..49].copy_from_slice(colors.as_flattened());
        r[49] = spec.dpi_report_tail;
        let mut report = Self(r);
        report
            .set_stages_for(spec, spec.default_dpi_stages, spec.default_dpi_active)
            .expect("vendor defaults are valid");
        if spec.mirror_angle_snap_byte6 {
            report.0[6] = report.0[3];
            report.0[7] = 0;
            put_checksum(&mut report.0, Self::CHECKSUM_AT);
        }
        report
    }

    pub fn active_slot(&self) -> usize {
        usize::from(self.0[24].saturating_sub(1)).min(STAGE_COUNT - 1)
    }

    #[cfg(test)]
    pub fn dpi(&self, slot: usize) -> Option<u16> {
        self.dpi_for(&crate::driver::oem_1d57::models::SPEC_X11, slot)
    }

    pub fn dpi_for(&self, spec: &ModelSpec, slot: usize) -> Option<u16> {
        match spec.dpi_encoding {
            DpiEncoding::Paw3311X11 => decode_dpi_x11(DpiCode {
                code: self.0[8 + slot],
                x2: self.0[16 + slot] != 0,
                high: self.0[6] & (1 << slot) != 0,
            }),
            DpiEncoding::Linear50 { max_dpi } => {
                let raw = u16::from(self.0[8 + slot]) | (u16::from(self.0[16 + slot]) << 8);
                let dpi = raw.checked_add(1)?.checked_mul(50)?;
                (spec.dpi_min..=max_dpi).contains(&dpi).then_some(dpi)
            }
            DpiEncoding::Paw3311V6 => decode_dpi_v6(
                self.0[8 + slot],
                self.0[16 + slot] != 0,
                self.0[6] & (1 << slot) != 0,
                self.0[7] & (1 << slot) != 0,
            ),
            DpiEncoding::Paw3311Mini1 => {
                decode_dpi_mini1(self.0[8 + slot], self.0[16 + slot] != 0)
            }
        }
    }

    pub fn color(&self, slot: usize) -> RgbColor {
        let at = 25 + slot * 3;
        RgbColor::new(self.0[at], self.0[at + 1], self.0[at + 2])
    }

    #[cfg(test)]
    pub fn set_dpi(&mut self, slot: usize, dpi: u16) -> Result<()> {
        self.set_dpi_for(&crate::driver::oem_1d57::models::SPEC_X11, slot, dpi)
    }

    pub fn set_dpi_for(&mut self, spec: &ModelSpec, slot: usize, dpi: u16) -> Result<()> {
        let bit = 1u8 << slot;
        match spec.dpi_encoding {
            DpiEncoding::Paw3311X11 => {
                let c = encode_dpi_x11(dpi)?;
                self.0[8 + slot] = c.code;
                self.0[16 + slot] = u8::from(c.x2);
                let high = if c.high { self.0[6] | bit } else { self.0[6] & !bit };
                self.0[6] = high;
                self.0[7] = high;
            }
            DpiEncoding::Linear50 { max_dpi } => {
                if !(spec.dpi_min..=max_dpi).contains(&dpi) || dpi % 50 != 0 {
                    return Err(MouseError::InvalidArgument(format!(
                        "DPI {dpi} is not supported by the {} ({}..={max_dpi}, step 50; nearest: {})",
                        spec.display_name,
                        spec.dpi_min,
                        snap_dpi_for(spec, dpi),
                    )));
                }
                let v = dpi / 50 - 1;
                self.0[8 + slot] = (v & 0xFF) as u8;
                self.0[16 + slot] = (v >> 8) as u8;
            }
            DpiEncoding::Paw3311V6 => {
                let (code, x2, bit6, bit7) = encode_dpi_v6(dpi)?;
                self.0[8 + slot] = code;
                self.0[16 + slot] = u8::from(x2);
                self.0[6] = if bit6 { self.0[6] | bit } else { self.0[6] & !bit };
                self.0[7] = if bit7 { self.0[7] | bit } else { self.0[7] & !bit };
            }
            DpiEncoding::Paw3311Mini1 => {
                let (code, x2) = encode_dpi_mini1(dpi)?;
                self.0[8 + slot] = code;
                self.0[16 + slot] = u8::from(x2);
                self.0[6] &= !bit;
                self.0[7] &= !bit;
            }
        }
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
        Ok(())
    }

    #[cfg(test)]
    pub fn set_stages(&mut self, stages: &[u16], active: u8) -> Result<()> {
        self.set_stages_for(&crate::driver::oem_1d57::models::SPEC_X11, stages, active)
    }

    pub fn set_stages_for(
        &mut self,
        spec: &ModelSpec,
        stages: &[u16],
        active: u8,
    ) -> Result<()> {
        if stages.is_empty() || stages.len() > STAGE_COUNT {
            return Err(MouseError::InvalidArgument(format!(
                "the {} takes 1..={STAGE_COUNT} DPI stages, got {}",
                spec.display_name,
                stages.len()
            )));
        }
        if usize::from(active) >= stages.len() {
            return Err(MouseError::InvalidArgument(format!(
                "default stage index {active} is outside the {} stages",
                stages.len()
            )));
        }
        for (slot, &dpi) in stages.iter().enumerate() {
            self.set_dpi_for(spec, slot, dpi)?;
        }
        self.0[5] = (u16::MAX >> (16 - stages.len())) as u8;
        self.0[24] = active + 1;
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightReport(pub [u8; LIGHT_LEN]);

impl LightReport {
    pub const CHECKSUM_AT: usize = 11;

    pub fn mode(&self) -> u8 {
        self.0[3] >> 4
    }

    #[cfg(test)]
    pub fn speed(&self) -> u8 {
        self.speed_for(&crate::driver::oem_1d57::models::SPEC_X11)
    }

    pub fn speed_for(&self, spec: &ModelSpec) -> u8 {
        spec.speed_invert_base
            .saturating_sub(self.0[4] & 0x0F)
            .clamp(1, spec.speed_max)
    }

    pub fn deep_sleep_minutes(&self) -> u8 {
        (self.0[4] & 0xF0) | (self.0[5] >> 4)
    }

    pub fn brightness(&self) -> u8 {
        self.0[5] & 0x0F
    }

    pub fn color(&self) -> RgbColor {
        RgbColor::new(self.0[6], self.0[7], self.0[8])
    }

    pub fn sleep_half_minutes(&self) -> u8 {
        self.0[9]
    }

    #[cfg(test)]
    pub fn debounce_ms(&self) -> u8 {
        self.debounce_ms_for(&crate::driver::oem_1d57::models::SPEC_X11)
    }

    pub fn debounce_ms_for(&self, spec: &ModelSpec) -> u8 {
        self.0[10].saturating_mul(spec.debounce_step_ms)
    }

    #[cfg(test)]
    pub fn vendor_default() -> Self {
        Self::vendor_default_for(&crate::driver::oem_1d57::models::SPEC_X11)
    }

    pub fn vendor_default_for(spec: &ModelSpec) -> Self {
        let deep = spec.default_deep_sleep_min;
        let b4 = (deep & 0xF0) | 0x03;
        let b5 = (deep << 4) | spec.brightness_max;
        let mut report = Self([
            REPORT_LIGHT,
            LIGHT_LEN as u8,
            1,
            0x00,
            b4,
            b5,
            0x00,
            0xFF,
            0x00,
            spec.default_sleep_half_min,
            spec.default_debounce_ms / spec.debounce_step_ms,
            0,
            0,
            0,
            0,
        ]);
        report.finish_for(spec);
        report
    }

    fn finish_for(&mut self, spec: &ModelSpec) {
        if !spec.brightness_modes.contains(&self.mode()) {
            self.0[5] = (self.0[5] & 0xF0) | spec.brightness_max;
        }
        put_checksum(&mut self.0, Self::CHECKSUM_AT);
    }

    #[cfg(test)]
    pub fn set_mode(&mut self, mode: u8) {
        self.set_mode_for(&crate::driver::oem_1d57::models::SPEC_X11, mode);
    }

    pub fn set_mode_for(&mut self, spec: &ModelSpec, mode: u8) {
        self.0[3] = mode << 4;
        self.finish_for(spec);
    }

    #[cfg(test)]
    pub fn set_color(&mut self, c: RgbColor) {
        self.set_color_for(&crate::driver::oem_1d57::models::SPEC_X11, c);
    }

    pub fn set_color_for(&mut self, spec: &ModelSpec, c: RgbColor) {
        self.0[6..9].copy_from_slice(&[c.r, c.g, c.b]);
        self.finish_for(spec);
    }

    #[cfg(test)]
    pub fn set_speed(&mut self, speed: u8) -> Result<()> {
        self.set_speed_for(&crate::driver::oem_1d57::models::SPEC_X11, speed)
    }

    pub fn set_speed_for(&mut self, spec: &ModelSpec, speed: u8) -> Result<()> {
        check_range("LED speed", speed, 1, spec.speed_max)?;
        self.0[4] = (self.0[4] & 0xF0) | (spec.speed_invert_base - speed);
        self.finish_for(spec);
        Ok(())
    }

    #[cfg(test)]
    pub fn set_brightness(&mut self, level: u8) -> Result<()> {
        self.set_brightness_for(&crate::driver::oem_1d57::models::SPEC_X11, level)
    }

    pub fn set_brightness_for(&mut self, spec: &ModelSpec, level: u8) -> Result<()> {
        check_range("LED brightness", level, 1, spec.brightness_max)?;
        if !spec.brightness_modes.contains(&self.mode()) {
            let names: Vec<&str> = spec
                .brightness_modes
                .iter()
                .filter_map(|&m| {
                    spec.caps
                        .native_led_modes
                        .iter()
                        .find(|(_, v)| *v == m)
                        .map(|(n, _)| *n)
                })
                .collect();
            return Err(MouseError::InvalidArgument(format!(
                "brightness only applies to static modes ({})",
                names.join(", ")
            )));
        }
        self.0[5] = (self.0[5] & 0xF0) | level;
        self.finish_for(spec);
        Ok(())
    }

    #[cfg(test)]
    pub fn set_power(&mut self, p: &PowerSettings) -> Result<()> {
        self.set_power_for(&crate::driver::oem_1d57::models::SPEC_X11, p)
    }

    pub fn set_power_for(&mut self, spec: &ModelSpec, p: &PowerSettings) -> Result<()> {
        check_power_for(spec, p)?;
        if let Some(min) = p.deep_sleep_minutes {
            self.0[4] = (min & 0xF0) | (self.0[4] & 0x0F);
            self.0[5] = (min << 4) | (self.0[5] & 0x0F);
        }
        if let Some(t) = p.sleep_half_minutes {
            self.0[9] = t;
        }
        if let Some(ms) = p.debounce_ms {
            self.0[10] = ms / spec.debounce_step_ms;
        }
        self.finish_for(spec);
        Ok(())
    }
}

pub fn polling_report(hz: u16) -> Result<[u8; POLLING_LEN]> {
    let (_, code) = POLLING.iter().find(|(h, _)| *h == hz).ok_or_else(|| {
        MouseError::InvalidArgument(format!("polling rate must be 125, 250, 500 or 1000, got {hz}"))
    })?;
    Ok([
        REPORT_POLLING,
        POLLING_LEN as u8,
        1,
        *code,
        !*code,
        0,
        0,
        0,
        0,
    ])
}

pub fn polling_hz(code: u8) -> Option<u16> {
    POLLING.iter().find(|(_, c)| *c == code).map(|(h, _)| *h)
}

/// Encode dual-nibble polling rate `((hs_index + 1) << 4) | (usb_index + 1)` for Delux M800 Mini / Mini 2.
pub fn encode_dual_nibble_polling(usb_hz: u16, hs_hz: u16) -> Result<u8> {
    let usb_idx = POLLING_8K[..4]
        .iter()
        .position(|&h| h == usb_hz)
        .ok_or_else(|| {
            MouseError::InvalidArgument(format!(
                "USB polling rate must be 125, 250, 500 or 1000, got {usb_hz}"
            ))
        })?;
    let hs_idx = POLLING_8K.iter().position(|&h| h == hs_hz).ok_or_else(|| {
        MouseError::InvalidArgument(format!(
            "4K/8K polling rate must be 125, 250, 500, 1000, 2000, 4000 or 8000, got {hs_hz}"
        ))
    })?;
    Ok((((hs_idx as u8) + 1) << 4) | ((usb_idx as u8) + 1))
}

/// Decode dual-nibble polling code into `(usb_hz, hs_hz)`.
pub fn decode_dual_nibble_polling(code: u8) -> Option<(u16, u16)> {
    let usb_nib = usize::from(code & 0x0F);
    let hs_nib = usize::from(code >> 4);
    if !(1..=4).contains(&usb_nib) || !(1..=7).contains(&hs_nib) {
        return None;
    }
    Some((POLLING_8K[usb_nib - 1], POLLING_8K[hs_nib - 1]))
}

pub fn polling_report_dual_nibble(usb_hz: u16, hs_hz: u16) -> Result<[u8; POLLING_LEN]> {
    let code = encode_dual_nibble_polling(usb_hz, hs_hz)?;
    Ok([
        REPORT_POLLING,
        POLLING_LEN as u8,
        1,
        code,
        !code,
        0,
        0,
        0,
        0,
    ])
}

/// Accept a report read from the mouse only if its header and checksum are right.
pub fn validate_reply(id: u8, buf: &[u8]) -> Result<()> {
    let checksum_at = match id {
        REPORT_DPI => Some(DpiReport::CHECKSUM_AT),
        REPORT_LIGHT => Some(LightReport::CHECKSUM_AT),
        REPORT_BUTTONS => Some(buttons::BUTTONS_LEN - 2),
        _ => None,
    };
    let header_ok = buf.len() >= 3 && buf[0] == id && usize::from(buf[1]) == buf.len();
    let checksum_ok = checksum_at.is_none_or(|at| {
        let mut expected = buf.to_vec();
        put_checksum(&mut expected, at);
        expected == buf
    });
    if header_ok && checksum_ok {
        Ok(())
    } else {
        Err(MouseError::Protocol(format!(
            "unexpected reply for report {id:#04x}, nothing was changed: {}",
            hex(buf)
        )))
    }
}

/// Reports `06`, `04`, `05` and `08`, as the mouse packs them into report `0A`.
pub struct Settings {
    pub polling: [u8; POLLING_LEN],
    pub dpi: DpiReport,
    pub light: LightReport,
    pub buttons: Result<[u8; buttons::BUTTONS_LEN]>,
}

/// Unpack report `0A`. Each rebuilt report goes through the same header and checksum checks as one
/// read on its own.
pub fn parse_snapshot(s: &[u8; SNAPSHOT_LEN]) -> Result<Settings> {
    fn rebuild<const N: usize>(id: u8, body: &[u8], sum_le: &[u8]) -> Result<[u8; N]> {
        let mut r = [0u8; N];
        r[..3].copy_from_slice(&[id, N as u8, 1]);
        r[3..3 + body.len()].copy_from_slice(body);
        r[3 + body.len()..5 + body.len()].copy_from_slice(&[sum_le[1], sum_le[0]]);
        validate_reply(id, &r)?;
        Ok(r)
    }
    if s[..3] != [REPORT_SNAPSHOT, SNAPSHOT_LEN as u8, 1] || s[4] != !s[3] {
        return Err(MouseError::Protocol(format!(
            "unexpected settings snapshot: {}",
            hex(s)
        )));
    }
    Ok(Settings {
        polling: [REPORT_POLLING, POLLING_LEN as u8, 1, s[3], s[4], 0, 0, 0, 0],
        dpi: DpiReport(rebuild(REPORT_DPI, &s[5..52], &s[53..55])?),
        light: LightReport(rebuild(REPORT_LIGHT, &s[55..63], &s[63..65])?),
        buttons: rebuild(REPORT_BUTTONS, &s[65..119], &s[119..121]),
    })
}

/// Battery state, which the mouse reports asynchronously via input event `0x03`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// Parse an asynchronous battery input event `03 <model> <opcode> <state> <value>`.
pub fn parse_battery_event(
    event: &[u8],
    spec: &ModelSpec,
    wireless: bool,
) -> Option<Battery> {
    let [0x03, model, opcode, state, value, ..] = *event else {
        return None;
    };
    if model != spec.model_byte {
        return None;
    }
    match spec.battery {
        BatteryEncoding::Percent100 { opcode: expected } if opcode == expected => {
            let strict_1_to_100 = expected == 0x41 || spec.model.is_delux();
            // Over cable (and V6/Delux wireless) state 2 means full (100%).
            if state == 2 && (!wireless || strict_1_to_100) {
                return Some(Battery {
                    percent: 100,
                    charging: false,
                });
            }
            let valid = if strict_1_to_100 {
                (1..=100).contains(&value)
            } else {
                value <= 100
            };
            valid.then(|| Battery {
                percent: value,
                charging: if wireless { state == 3 } else { state != 2 },
            })
        }
        BatteryEncoding::Steps10 { opcode: expected } if opcode == expected => {
            if state == 2 && !wireless {
                return Some(Battery {
                    percent: 100,
                    charging: false,
                });
            }
            (1..=10).contains(&value).then(|| Battery {
                percent: value * 10,
                charging: if wireless { state == 3 } else { state != 2 },
            })
        }
        _ => None,
    }
}

/// Input event `03 <model> 50 <status> <report id>`: the mouse's answer to a write.
pub fn parse_write_ack(event: &[u8], model_byte: u8, id: u8) -> Option<bool> {
    match event {
        [0x03, m, 0x50, status, reply_id, ..] if *m == model_byte && *reply_id == id => {
            Some(*status == 0)
        }
        _ => None,
    }
}

/// Extract a known OEM model byte from an incoming `0x03` event on the shared `FA60` dongle.
pub fn extract_model_byte(event: &[u8]) -> Option<u8> {
    match event {
        [0x03, m, op, ..]
            if ModelSpec::from_model_byte(*m).is_some()
                && matches!(
                    op,
                    0x10 | 0x20 | 0x40 | 0x41 | 0x50 | 0x60 | 0x70 | 0x80
                ) =>
        {
            Some(*m)
        }
        _ => None,
    }
}

pub fn native_mode_from_name(spec: &ModelSpec, name: &str) -> Result<u8> {
    let name = name.trim().to_ascii_lowercase();
    spec.caps
        .native_led_modes
        .iter()
        .find(|(n, v)| *n == name || name.parse() == Ok(*v))
        .map(|(_, v)| *v)
        .ok_or_else(|| {
            let names: Vec<&str> = spec
                .caps
                .native_led_modes
                .iter()
                .map(|(n, _)| *n)
                .collect();
            MouseError::InvalidArgument(format!(
                "unknown {} lighting mode '{name}' (one of: {})",
                spec.display_name,
                names.join(", ")
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::oem_1d57::models::{SPEC_V6, SPEC_X11, SPEC_X6};

    #[test]
    fn x6_linear_dpi_round_trips_and_sets_report_bytes() {
        for dpi in (50..=26000).step_by(50) {
            let mut r = DpiReport::vendor_default_for(&SPEC_X6);
            r.set_dpi_for(&SPEC_X6, 0, dpi).unwrap();
            assert_eq!(r.dpi_for(&SPEC_X6, 0), Some(dpi), "{dpi}");
        }
        let mut r = DpiReport::vendor_default_for(&SPEC_X6);
        assert_eq!(r.0[49], 0x01);
        r.set_stages_for(&SPEC_X6, &[800, 1200, 1600, 3200, 5600, 26000], 1)
            .unwrap();
        assert_eq!(r.dpi_for(&SPEC_X6, 5), Some(26000));
        // 26000 / 50 - 1 = 519 = 0x0207 -> lo = 0x07, hi = 0x02
        assert_eq!((r.0[8 + 5], r.0[16 + 5]), (0x07, 0x02));
        // Angle snap mirrors to byte 6 on X6 without touching byte 7 (motion sync).
        r.0[7] = 1;
        r.set_sensor_for(
            &SPEC_X6,
            &PowerSettings {
                angle_snap: Some(true),
                ..Default::default()
            },
        );
        assert_eq!((r.0[3], r.0[6], r.0[7]), (1, 1, 1));
    }

    #[test]
    fn v6_paw3311_dpi_round_trips_across_all_ranges() {
        for dpi in 50..=25000 {
            if snap_dpi_v6(dpi) == dpi {
                let (code, x2, bit6, bit7) = encode_dpi_v6(dpi).unwrap();
                assert_eq!(decode_dpi_v6(code, x2, bit6, bit7), Some(dpi), "{dpi}");
            } else {
                assert!(encode_dpi_v6(dpi).is_err(), "{dpi}");
            }
        }
        let mut r = DpiReport::vendor_default_for(&SPEC_V6);
        assert_eq!(r.0[49], 0x02);
        r.set_stages_for(&SPEC_V6, &[800, 1600, 2400, 3200, 8000, 25000], 1)
            .unwrap();
        assert_eq!(r.dpi_for(&SPEC_V6, 4), Some(8000));
        assert_eq!(r.dpi_for(&SPEC_V6, 5), Some(25000));
        // Stage 5 = 25000 -> code 199, x2=0, bit6=0, bit7=1
        assert_eq!(r.0[8 + 5], 199);
        assert_eq!(r.0[16 + 5], 0);
        assert_eq!(r.0[6] & (1 << 5), 0);
        assert_eq!(r.0[7] & (1 << 5), 1 << 5);
    }

    #[test]
    fn light_speed_and_brightness_differ_by_model() {
        let mut x11 = LightReport::vendor_default_for(&SPEC_X11);
        x11.set_speed_for(&SPEC_X11, 5).unwrap();
        assert_eq!(x11.0[4] & 0x0F, 1); // 6 - 5
        assert_eq!(x11.speed_for(&SPEC_X11), 5);
        assert!(x11.set_speed_for(&SPEC_X11, 6).is_err());

        let mut x6 = LightReport::vendor_default_for(&SPEC_X6);
        x6.set_speed_for(&SPEC_X6, 8).unwrap();
        assert_eq!(x6.0[4] & 0x0F, 1); // 9 - 8
        assert_eq!(x6.speed_for(&SPEC_X6), 8);
        x6.set_mode_for(&SPEC_X6, 9);
        x6.set_brightness_for(&SPEC_X6, 4).unwrap();
        assert_eq!(x6.brightness(), 4);
        x6.set_mode_for(&SPEC_X6, 5);
        assert_eq!(x6.brightness(), 8); // mode 5 is NOT static-brightness on X6
        assert!(x6.set_brightness_for(&SPEC_X6, 4).is_err());

        let mut v6 = LightReport::vendor_default_for(&SPEC_V6);
        v6.set_speed_for(&SPEC_V6, 7).unwrap();
        assert_eq!(v6.0[4] & 0x0F, 2); // 9 - 7
        v6.set_mode_for(&SPEC_V6, 5);
        v6.set_brightness_for(&SPEC_V6, 3).unwrap();
        assert_eq!(v6.brightness(), 3);
    }

    #[test]
    fn battery_events_decode_per_model() {
        // X11: model 0x55, opcode 0x40, percent 0..100
        assert_eq!(
            parse_battery_event(&[0x03, 0x55, 0x40, 1, 64], &SPEC_X11, true),
            Some(Battery {
                percent: 64,
                charging: false
            })
        );
        // X6: model 0x10, opcode 0x40, steps 1..=10
        assert_eq!(
            parse_battery_event(&[0x03, 0x10, 0x40, 1, 7], &SPEC_X6, true),
            Some(Battery {
                percent: 70,
                charging: false
            })
        );
        assert_eq!(
            parse_battery_event(&[0x03, 0x10, 0x40, 3, 10], &SPEC_X6, true),
            Some(Battery {
                percent: 100,
                charging: true
            })
        );
        assert_eq!(
            parse_battery_event(&[0x03, 0x10, 0x40, 1, 0], &SPEC_X6, true),
            None
        );
        assert_eq!(
            parse_battery_event(&[0x03, 0x10, 0x40, 1, 11], &SPEC_X6, true),
            None
        );
        // V6: model 0x24, opcode 0x41, percent 1..=100, state 2 = full
        assert_eq!(
            parse_battery_event(&[0x03, 0x24, 0x41, 1, 82], &SPEC_V6, true),
            Some(Battery {
                percent: 82,
                charging: false
            })
        );
        assert_eq!(
            parse_battery_event(&[0x03, 0x24, 0x41, 3, 45], &SPEC_V6, true),
            Some(Battery {
                percent: 45,
                charging: true
            })
        );
        assert_eq!(
            parse_battery_event(&[0x03, 0x24, 0x41, 2, 0], &SPEC_V6, true),
            Some(Battery {
                percent: 100,
                charging: false
            })
        );
        // Cross-model events do not match
        assert_eq!(
            parse_battery_event(&[0x03, 0x24, 0x41, 1, 82], &SPEC_X6, true),
            None
        );
    }

    #[test]
    fn write_ack_and_model_byte_disambiguation() {
        assert_eq!(
            extract_model_byte(&[0x03, 0x55, 0x40, 1, 50]),
            Some(0x55)
        );
        assert_eq!(
            extract_model_byte(&[0x03, 0x10, 0x50, 0, 6]),
            Some(0x10)
        );
        assert_eq!(
            extract_model_byte(&[0x03, 0x24, 0x41, 1, 90]),
            Some(0x24)
        );
        assert_eq!(extract_model_byte(&[0x03, 0x99, 0x40, 1, 50]), None);
        assert_eq!(parse_write_ack(&[0x03, 0x10, 0x50, 0, 6], 0x10, 6), Some(true));
        assert_eq!(parse_write_ack(&[0x03, 0x24, 0x50, 1, 4], 0x24, 4), Some(false));
        assert_eq!(parse_write_ack(&[0x03, 0x24, 0x50, 0, 4], 0x10, 4), None);
    }
}
