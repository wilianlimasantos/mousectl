use crate::driver::{
    ButtonAction, IdleLightingMode, KeyModifiers, LightingEffect, MacroStep, MediaKey,
    MouseButtonCode, RgbColor, SpecialFunction,
};
use crate::error::{MouseError, Result};

/// Profile format IDs verified from `FUN_1800e7810` & `FUN_1800eac20` (`logi_nethidppio.dll`).
pub const FORMAT_PROTOSS_HYJAL: u8 = 1;
pub const FORMAT_LOGAN: u8 = 2;
pub const FORMAT_HEAT: u8 = 3;
pub const FORMAT_HARPY: u8 = 4;
pub const FORMAT_HOST_LAYER: u8 = 5;
pub const FORMAT_BAYMAX: u8 = 6;
pub const FORMAT_BUNNY_HOPPING: u8 = 7;
pub const FORMAT_ANALOG_BUTTONS: u8 = 8;

/// Effect IDs verified from `Feature8070::EFFECT_ID` / `Feature8071::EFFECT_ID` in `logi_nethidppio.dll`.
pub const EFFECT_DISABLED: u8 = 0x00;
pub const EFFECT_FIXED: u8 = 0x01;
pub const EFFECT_CYCLING: u8 = 0x03;
pub const EFFECT_COLOR_WAVE: u8 = 0x04;
pub const EFFECT_BREATHING_WAVEFORM: u8 = 0x0A;

/// Convert Hz (`125`, `250`, `500`, `1000`) into `logi::hidppio::ReportRate` byte (ms).
pub fn hz_to_report_rate_byte(hz: u16) -> Result<u8> {
    match hz {
        1000 => Ok(1),
        500 => Ok(2),
        250 => Ok(4),
        125 => Ok(8),
        _ => Err(MouseError::InvalidArgument(format!(
            "Unsupported Logitech polling rate {hz} Hz (supported: 125, 250, 500, 1000)"
        ))),
    }
}

/// Convert Hz (`125..=8000`) into the onboard profile sector report-rate byte (ms).
/// High-rate devices (`2000/4000/8000 Hz`) store `1` (1 ms base) in the legacy profile byte
/// while `0x8061` (`ExtendedAdjustableReportRate`) programs the sub-millisecond rate.
pub fn hz_to_onboard_rate_byte(hz: u16) -> Result<u8> {
    match hz {
        2000 | 4000 | 8000 => Ok(1),
        _ => hz_to_report_rate_byte(hz),
    }
}

/// Convert `logi::hidppio::ReportRate` byte (ms) to Hz.
pub fn report_rate_byte_to_hz(rate: u8) -> Option<u16> {
    match rate {
        1 => Some(1000),
        2 => Some(500),
        4 => Some(250),
        8 => Some(125),
        _ => None,
    }
}

/// Pick the primary fallback RGB color for onboard Flash when `ThreeZone` is selected
/// (the G203 LIGHTSYNC onboard Flash firmware does not natively support 3 independent zones).
pub fn three_zone_primary_color(left: RgbColor, center: RgbColor, right: RgbColor) -> RgbColor {
    let black = RgbColor::new(0, 0, 0);
    if center != black {
        center
    } else if left != black {
        left
    } else {
        right
    }
}

/// Encode an 11-byte effect record `[effect_id, data[0..10]]` matching
/// `EffectDataFixed`, `EffectDataPulsingBreathingWaveform`, `EffectDataCycling`,
/// and `EffectDataColorWave` extracted from `logi_nethidppio.dll` and `HIDProfile.SetGenericEffect*`.
pub fn encode_effect_11b(effect: LightingEffect, passive: bool) -> [u8; 11] {
    let mut out = [0u8; 11];
    match effect {
        LightingEffect::Off => {
            out[0] = EFFECT_DISABLED;
        }
        LightingEffect::Fixed { color } => {
            let c = if passive { color.dimmed_half() } else { color };
            out[0] = EFFECT_FIXED;
            out[1] = c.r;
            out[2] = c.g;
            out[3] = c.b;
            // `COLOR_ANIMATION::NO_EFFECT = 2` (verified in `HIDProfile.SetGenericEffectFixed` RVA 0xa6e4)
            out[4] = 0x02;
        }
        LightingEffect::Breathing {
            color,
            period_ms,
            brightness,
        } => {
            let b = if passive {
                (brightness / 2).min(100)
            } else {
                brightness.min(100)
            };
            // `EffectDataPulsingBreathingWaveform` (`effect_id = 0x0A`):
            // data[0..3]=RGB, data[3..5]=period BE, data[5]=waveform(0), data[6]=intensity
            out[0] = EFFECT_BREATHING_WAVEFORM;
            out[1] = color.r;
            out[2] = color.g;
            out[3] = color.b;
            out[4] = (period_ms >> 8) as u8;
            out[5] = (period_ms & 0xFF) as u8;
            out[6] = 0x00;
            out[7] = b;
        }
        LightingEffect::Cycle {
            period_ms,
            brightness,
        } => {
            let b = if passive {
                (brightness / 2).min(100)
            } else {
                brightness.min(100)
            };
            // `EffectDataCycling` (`effect_id = 0x03`):
            // data[5]=period_hi, data[6]=period_lo, data[7]=intensity
            out[0] = EFFECT_CYCLING;
            out[6] = (period_ms >> 8) as u8;
            out[7] = (period_ms & 0xFF) as u8;
            out[8] = b;
        }
        LightingEffect::ColorWave {
            period_ms,
            brightness,
            direction,
        } => {
            let b = if passive {
                (brightness / 2).min(100)
            } else {
                brightness.min(100)
            };
            // `EffectDataColorWave` (`effect_id = 0x04`):
            // data[0..3]=start_color(0,0,0), data[3..6]=stop_color(0,0,0),
            // data[6]=period_lo, data[7]=direction(1=horiz), data[8]=intensity, data[9]=period_hi
            out[0] = EFFECT_COLOR_WAVE;
            out[7] = (period_ms & 0xFF) as u8;
            out[8] = direction;
            out[9] = b;
            out[10] = (period_ms >> 8) as u8;
        }
        LightingEffect::ThreeZone {
            left,
            center,
            right,
        } => {
            let primary = three_zone_primary_color(left, center, right);
            let c = if passive { primary.dimmed_half() } else { primary };
            out[0] = EFFECT_FIXED;
            out[1] = c.r;
            out[2] = c.g;
            out[3] = c.b;
            out[4] = 0x02;
        }
    }
    out
}

/// Decode an 11-byte effect record `[effect_id, data[0..10]]` back into a `LightingEffect`.
pub fn decode_effect_11b(raw: &[u8]) -> Option<LightingEffect> {
    if raw.len() < 11 {
        return None;
    }
    match raw[0] {
        EFFECT_DISABLED => Some(LightingEffect::Off),
        EFFECT_FIXED => Some(LightingEffect::Fixed {
            color: RgbColor::new(raw[1], raw[2], raw[3]),
        }),
        0x02 => {
            // Legacy breathing effect (speed byte in raw[4])
            let period_ms = (raw[4] as u16).max(1).saturating_mul(100).clamp(1000, 20000);
            let brightness = if raw[5] == 0 { 100 } else { raw[5].min(100) };
            Some(LightingEffect::Breathing {
                color: RgbColor::new(raw[1], raw[2], raw[3]),
                period_ms,
                brightness,
            })
        }
        EFFECT_CYCLING => {
            let period_ms = u16::from_be_bytes([raw[6], raw[7]]);
            let brightness = raw[8].min(100);
            Some(LightingEffect::Cycle {
                period_ms: if period_ms == 0 { 5000 } else { period_ms },
                brightness,
            })
        }
        EFFECT_COLOR_WAVE => {
            let period_ms = u16::from_be_bytes([raw[10], raw[7]]);
            let direction = if raw[8] == 0 { 1 } else { raw[8] };
            let brightness = raw[9].min(100);
            Some(LightingEffect::ColorWave {
                period_ms: if period_ms == 0 { 5000 } else { period_ms },
                brightness,
                direction,
            })
        }
        EFFECT_BREATHING_WAVEFORM => {
            let period_ms = u16::from_be_bytes([raw[4], raw[5]]);
            let brightness = raw[7].min(100);
            Some(LightingEffect::Breathing {
                color: RgbColor::new(raw[1], raw[2], raw[3]),
                period_ms: if period_ms == 0 { 5000 } else { period_ms },
                brightness,
            })
        }
        _ => None,
    }
}

/// Human-readable description of an 11-byte lighting effect block.
pub fn describe_effect_11b(raw: &[u8]) -> String {
    if raw.len() < 11 {
        return "Unknown (truncated)".into();
    }
    match raw[0] {
        EFFECT_DISABLED => "Off".into(),
        EFFECT_FIXED => format!(
            "Fixed #{:02X}{:02X}{:02X}",
            raw[1], raw[2], raw[3]
        ),
        0x02 => format!(
            "Breathing (legacy) #{:02X}{:02X}{:02X} speed={}",
            raw[1], raw[2], raw[3], raw[4]
        ),
        EFFECT_CYCLING => {
            let period = u16::from_be_bytes([raw[6], raw[7]]);
            format!("Cycle period={}ms brightness={}%", period, raw[8])
        }
        EFFECT_COLOR_WAVE => {
            let period = u16::from_be_bytes([raw[10], raw[7]]);
            format!(
                "ColorWave period={}ms dir={} brightness={}%",
                period, raw[8], raw[9]
            )
        }
        EFFECT_BREATHING_WAVEFORM => {
            let period = u16::from_be_bytes([raw[4], raw[5]]);
            format!(
                "Breathing #{:02X}{:02X}{:02X} period={}ms brightness={}%",
                raw[1], raw[2], raw[3], period, raw[7]
            )
        }
        id => format!("Effect 0x{id:02X} (raw {:02X?})", &raw[1..11]),
    }
}

/// Minimum valid onboard profile sector size (G203 LIGHTSYNC Harpy reports 255 bytes = 253 data + 2 CRC).
pub const MIN_SECTOR_SIZE: usize = 255;

/// Onboard profile sector view wrapping raw sector bytes (size reported dynamically by `0x8100`, e.g. 255 or 256 bytes).
/// Component offsets are taken directly from `FUN_1800e7810`, `FUN_1800ea2b0`, `FUN_1800ea4b0`,
/// `FUN_1800ea590`, and `FUN_1800ea780` in `logi_nethidppio.dll`.
#[derive(Debug, Clone)]
pub struct OnboardProfileSector {
    pub format: u8,
    pub bytes: Vec<u8>,
}

impl OnboardProfileSector {
    pub fn new(format: u8, bytes: Vec<u8>) -> Result<Self> {
        if !(1..=8).contains(&format) {
            return Err(MouseError::UnsupportedProfileFormat(format));
        }
        if bytes.len() < MIN_SECTOR_SIZE {
            return Err(MouseError::Protocol(format!(
                "Profile sector too small: {} bytes (expected >= {MIN_SECTOR_SIZE})",
                bytes.len()
            )));
        }
        Ok(Self { format, bytes })
    }

    /// Recompute big-endian CRC16-CCITT over `bytes[..sector_size - 2]` and store it
    /// in the final 2 bytes of the sector (`bytes[sector_size - 2..sector_size]`).
    pub fn recalculate_crc(&mut self) {
        let len = self.bytes.len();
        if len >= 2 {
            let crc = crate::driver::hidpp::crc16_ccitt(&self.bytes[..len - 2]);
            self.bytes[len - 2] = (crc >> 8) as u8;
            self.bytes[len - 1] = (crc & 0xFF) as u8;
        }
    }

    pub fn format_name(format: u8) -> &'static str {
        match format {
            FORMAT_PROTOSS_HYJAL => "Protoss / Hyjal (1)",
            FORMAT_LOGAN => "Logan (2)",
            FORMAT_HEAT => "Heat (3)",
            FORMAT_HARPY => "Harpy (4)",
            FORMAT_HOST_LAYER => "Profile host/layer (5)",
            FORMAT_BAYMAX => "Baymax (6)",
            FORMAT_BUNNY_HOPPING => "Bunny Hopping (7)",
            FORMAT_ANALOG_BUTTONS => "Analog Buttons (8)",
            _ => "Unknown",
        }
    }

    /// Report rate byte (offset `0x00` for Formats 1..=5, `0x01` wired for Formats 6..=8).
    pub fn get_report_rate_byte(&self) -> u8 {
        if self.format <= FORMAT_HOST_LAYER {
            self.bytes[0x00]
        } else {
            self.bytes[0x01]
        }
    }

    pub fn set_report_rate_hz(&mut self, hz: u16) -> Result<()> {
        let rate_byte = hz_to_onboard_rate_byte(hz)?;
        if self.format <= FORMAT_HOST_LAYER {
            self.bytes[0x00] = rate_byte;
        } else {
            self.bytes[0x01] = rate_byte;
        }
        Ok(())
    }

    /// Default DPI index (`0..=4`). Offset `0x01` in `dpi_v1` (Formats 1..=5), `0x02` in `dpi_v6`.
    pub fn get_default_dpi_index(&self) -> u8 {
        if self.format <= FORMAT_HOST_LAYER {
            self.bytes[0x01]
        } else {
            self.bytes[0x02]
        }
    }

    pub fn set_default_dpi_index(&mut self, index: u8) -> Result<()> {
        if index >= 5 {
            return Err(MouseError::InvalidArgument(format!(
                "DPI slot index must be 0..=4, got {index}"
            )));
        }
        if self.format <= FORMAT_HOST_LAYER {
            self.bytes[0x01] = index;
        } else {
            self.bytes[0x02] = index;
        }
        Ok(())
    }

    /// DPI Shift target slot index (`0..=4`).
    /// Verified from `FUN_1800ea2b0` (`dpi_v1_component`: base `0x01` + offset `1` = `0x02`)
    /// and `dpi_v6_component` (base `0x02` + offset `1` = `0x03`).
    pub fn get_dpi_shift_index(&self) -> u8 {
        if self.format <= FORMAT_HOST_LAYER {
            self.bytes[0x02]
        } else {
            self.bytes[0x03]
        }
    }

    pub fn set_dpi_shift_index(&mut self, index: u8) -> Result<()> {
        if index >= 5 {
            return Err(MouseError::InvalidArgument(format!(
                "DPI Shift slot index must be 0..=4, got {index}"
            )));
        }
        if self.format <= FORMAT_HOST_LAYER {
            self.bytes[0x02] = index;
        } else {
            self.bytes[0x03] = index;
        }
        Ok(())
    }

    /// Primary button function table offset and slot capacity.
    /// Verified from `FUN_1800ea2b0` (Formats 1..=5: offset `0x20`, len `0x40` = 16 x 4 bytes)
    /// and `FUN_1800ea780` (Formats 6..=8: offset `0x30`, len `0x30` = 12 x 4 bytes).
    pub fn button_table_layout(&self) -> (usize, usize) {
        if self.format <= FORMAT_HOST_LAYER {
            (0x20, 16)
        } else {
            (0x30, 12)
        }
    }

    pub fn get_button_raw(&self, button_index: usize) -> Result<[u8; 4]> {
        let (base, count) = self.button_table_layout();
        if button_index >= count {
            return Err(MouseError::InvalidArgument(format!(
                "Button index {button_index} out of range (max {count})"
            )));
        }
        let off = base + button_index * 4;
        Ok([
            self.bytes[off],
            self.bytes[off + 1],
            self.bytes[off + 2],
            self.bytes[off + 3],
        ])
    }

    pub fn set_button_raw(&mut self, button_index: usize, raw: [u8; 4]) -> Result<()> {
        let (base, count) = self.button_table_layout();
        if button_index >= count {
            return Err(MouseError::InvalidArgument(format!(
                "Button index {button_index} out of range (max {count})"
            )));
        }
        let off = base + button_index * 4;
        self.bytes[off..off + 4].copy_from_slice(&raw);
        Ok(())
    }

    /// G-Shift button function table offset and slot capacity.
    /// Verified from `FUN_1800ea2b0` (Formats 1..=5: offset `0x60`, len `0x40` = 16 x 4 bytes)
    /// and `FUN_1800ea780` (Formats 6..=8: offset `0x70`, len `0x30` = 12 x 4 bytes).
    pub fn g_shift_button_table_layout(&self) -> (usize, usize) {
        if self.format <= FORMAT_HOST_LAYER {
            (0x60, 16)
        } else {
            (0x70, 12)
        }
    }

    pub fn get_g_shift_button_raw(&self, button_index: usize) -> Result<[u8; 4]> {
        let (base, count) = self.g_shift_button_table_layout();
        if button_index >= count {
            return Err(MouseError::InvalidArgument(format!(
                "G-Shift button index {button_index} out of range (max {count})"
            )));
        }
        let off = base + button_index * 4;
        Ok([
            self.bytes[off],
            self.bytes[off + 1],
            self.bytes[off + 2],
            self.bytes[off + 3],
        ])
    }

    pub fn set_g_shift_button_raw(&mut self, button_index: usize, raw: [u8; 4]) -> Result<()> {
        let (base, count) = self.g_shift_button_table_layout();
        if button_index >= count {
            return Err(MouseError::InvalidArgument(format!(
                "G-Shift button index {button_index} out of range (max {count})"
            )));
        }
        let off = base + button_index * 4;
        self.bytes[off..off + 4].copy_from_slice(&raw);
        Ok(())
    }

    /// Read DPI stage table (5 slots).
    /// Formats 1..=5 (`dpi_v1_component` @ `FUN_1800ea2b0`): base `0x01`, table offset `+2` = `0x03`,
    /// 5 entries x 2 bytes **little-endian u16** (verified in `dpi_v1_component::get_dpi_table` @ `0x18006c3d0`).
    /// Formats 6..=8 (`dpi_v6_component` @ `FUN_1800ea780`): base `0x02`, table offset `+2` = `0x04`,
    /// 5 entries x 5 bytes (`x_le16`, `y_le16`, `lod_u8`).
    pub fn get_dpi_table(&self) -> Vec<u16> {
        let mut stages = Vec::with_capacity(5);
        if self.format <= FORMAT_HOST_LAYER {
            for i in 0..5 {
                let off = 0x03 + i * 2;
                let dpi = u16::from_le_bytes([self.bytes[off], self.bytes[off + 1]]);
                if dpi > 0 {
                    stages.push(dpi);
                }
            }
        } else {
            for i in 0..5 {
                let off = 0x04 + i * 5;
                let dpi = u16::from_le_bytes([self.bytes[off], self.bytes[off + 1]]);
                if dpi > 0 {
                    stages.push(dpi);
                }
            }
        }
        stages
    }

    /// Read all 5 raw DPI slots (including 0 = disabled slots).
    #[allow(dead_code)]
    pub fn get_dpi_slots_raw(&self) -> [u16; 5] {
        let mut slots = [0u16; 5];
        if self.format <= FORMAT_HOST_LAYER {
            for i in 0..5 {
                let off = 0x03 + i * 2;
                slots[i] = u16::from_le_bytes([self.bytes[off], self.bytes[off + 1]]);
            }
        } else {
            for i in 0..5 {
                let off = 0x04 + i * 5;
                slots[i] = u16::from_le_bytes([self.bytes[off], self.bytes[off + 1]]);
            }
        }
        slots
    }

    /// Write DPI stage table (1..=5 stages, unused slots zeroed just like `dpi_v1_component::set_dpi_table`).
    pub fn set_dpi_table(&mut self, stages: &[u16]) -> Result<()> {
        if stages.is_empty() || stages.len() > 5 {
            return Err(MouseError::InvalidArgument(format!(
                "DPI stage table must have 1..=5 entries, got {}",
                stages.len()
            )));
        }
        if self.format <= FORMAT_HOST_LAYER {
            self.bytes[0x03..0x0D].fill(0);
            for (i, &dpi) in stages.iter().enumerate() {
                let off = 0x03 + i * 2;
                let le = dpi.to_le_bytes();
                self.bytes[off] = le[0];
                self.bytes[off + 1] = le[1];
            }
        } else {
            self.bytes[0x04..0x1D].fill(0);
            for (i, &dpi) in stages.iter().enumerate() {
                let off = 0x04 + i * 5;
                let le = dpi.to_le_bytes();
                self.bytes[off] = le[0];
                self.bytes[off + 1] = le[1];
                self.bytes[off + 2] = le[0];
                self.bytes[off + 3] = le[1];
                self.bytes[off + 4] = 0;
            }
        }
        Ok(())
    }

    /// Update a single DPI slot (`0..=4`) without disturbing the other stages.
    pub fn set_dpi_slot(&mut self, slot: u8, dpi: u16) -> Result<()> {
        if slot >= 5 {
            return Err(MouseError::InvalidArgument(format!(
                "DPI slot must be 0..=4, got {slot}"
            )));
        }
        let i = slot as usize;
        let le = dpi.to_le_bytes();
        if self.format <= FORMAT_HOST_LAYER {
            let off = 0x03 + i * 2;
            self.bytes[off] = le[0];
            self.bytes[off + 1] = le[1];
        } else {
            let off = 0x04 + i * 5;
            self.bytes[off] = le[0];
            self.bytes[off + 1] = le[1];
            self.bytes[off + 2] = le[0];
            self.bytes[off + 3] = le[1];
        }
        Ok(())
    }

    /// Write lighting effect into the profile sector using default `DimHalf` idle behavior.
    #[allow(dead_code)]
    pub fn set_lighting(&mut self, effect: LightingEffect, is_multi_cluster: bool) {
        self.set_lighting_with_idle(effect, IdleLightingMode::DimHalf, is_multi_cluster);
    }

    /// Write lighting effect + explicit Idle / Power-Save mode (`0xE6..0xFC`) into the profile sector.
    /// For `ThreeZone { left, center, right }` (not supported natively by G203 onboard Flash),
    /// writes the primary color as a standard `Fixed` fallback into both Logo (`0xD0..0xDA`) and
    /// Side (`0xDB..0xE5`) active slots, passive slots (`0xE6..0xFB`), and legacy RGB (`0x0D..0x0F`),
    /// matching Logitech OMM Harpy format byte-for-byte.
    pub fn set_lighting_with_idle(
        &mut self,
        effect: LightingEffect,
        idle: IdleLightingMode,
        is_multi_cluster: bool,
    ) {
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

        let active = encode_effect_11b(flash_effect, false);
        let passive = match idle {
            IdleLightingMode::Off => [0u8; 11],
            IdleLightingMode::Keep => active,
            IdleLightingMode::Custom(c) => encode_effect_11b(LightingEffect::Fixed { color: c }, false),
            IdleLightingMode::DimHalf => encode_effect_11b(flash_effect, true),
        };

        // Also update the legacy profile RGB color field at `0x0D..0x10` for Formats 1..=5.
        if self.format <= FORMAT_HOST_LAYER {
            match flash_effect {
                LightingEffect::Fixed { color } | LightingEffect::Breathing { color, .. } => {
                    self.bytes[0x0D] = color.r;
                    self.bytes[0x0E] = color.g;
                    self.bytes[0x0F] = color.b;
                }
                LightingEffect::Off => {
                    self.bytes[0x0D] = 0;
                    self.bytes[0x0E] = 0;
                    self.bytes[0x0F] = 0;
                }
                _ => {}
            }
        }

        match self.format {
            FORMAT_PROTOSS_HYJAL => {}
            FORMAT_LOGAN | FORMAT_HEAT => {
                self.bytes[0xD0..0xDB].copy_from_slice(&active);
                self.bytes[0xDB..0xE6].copy_from_slice(&active);
            }
            FORMAT_HARPY => {
                self.bytes[0xD0..0xDB].copy_from_slice(&active);
                self.bytes[0xDB..0xE6].copy_from_slice(&active);
                self.bytes[0xE6..0xF1].copy_from_slice(&passive);
                self.bytes[0xF1..0xFC].copy_from_slice(&passive);
            }
            FORMAT_HOST_LAYER | FORMAT_BAYMAX | FORMAT_BUNNY_HOPPING | FORMAT_ANALOG_BUTTONS => {
                self.bytes[0xD0..0xDB].copy_from_slice(&active);
                self.bytes[0xDB..0xE6].copy_from_slice(&active);
                self.bytes[0xE6..0xF1].copy_from_slice(&passive);
                self.bytes[0xF1..0xFC].copy_from_slice(&passive);
                if self.bytes.len() > 0xFC + 2 {
                    self.bytes[0xFC] = if is_multi_cluster { 0x03 } else { 0x00 };
                }
            }
            _ => {}
        }
    }

    pub fn get_lighting_effect(&self) -> Option<LightingEffect> {
        match self.format {
            FORMAT_PROTOSS_HYJAL => Some(LightingEffect::Fixed {
                color: RgbColor::new(self.bytes[0x0D], self.bytes[0x0E], self.bytes[0x0F]),
            }),
            _ => decode_effect_11b(&self.bytes[0xD0..0xDB]),
        }
    }

    /// Decode Idle / Power-Save mode from `0xE6..0xF1` compared against active `0xD0..0xDB`.
    pub fn get_idle_lighting_mode(&self) -> IdleLightingMode {
        if self.format < FORMAT_HARPY {
            return IdleLightingMode::DimHalf;
        }
        let active = &self.bytes[0xD0..0xDB];
        let passive = &self.bytes[0xE6..0xF1];
        if passive[0] == EFFECT_DISABLED {
            return IdleLightingMode::Off;
        }
        if passive == active {
            return IdleLightingMode::Keep;
        }
        if let Some(eff) = self.get_lighting_effect() {
            let expected_dim = encode_effect_11b(eff, true);
            if passive == expected_dim {
                return IdleLightingMode::DimHalf;
            }
        }
        if let Some(LightingEffect::Fixed { color }) = decode_effect_11b(passive) {
            return IdleLightingMode::Custom(color);
        }
        IdleLightingMode::DimHalf
    }

    pub fn describe_lighting(&self) -> String {
        if let Some(LightingEffect::ThreeZone {
            left,
            center,
            right,
        }) = self.get_lighting_effect()
        {
            return format!("3-Zone ({left} | {center} | {right})");
        }
        match self.format {
            FORMAT_PROTOSS_HYJAL => format!(
                "Color {}",
                RgbColor::new(self.bytes[0x0D], self.bytes[0x0E], self.bytes[0x0F])
            ),
            FORMAT_LOGAN | FORMAT_HEAT | FORMAT_HARPY => {
                describe_effect_11b(&self.bytes[0xD0..0xDB])
            }
            _ => {
                let desc = describe_effect_11b(&self.bytes[0xD0..0xDB]);
                let flags = if self.bytes.len() > 0xFC + 2 {
                    self.bytes[0xFC]
                } else {
                    0
                };
                if flags != 0 {
                    format!("{desc} (multi-cluster flags={flags:#04x})")
                } else {
                    desc
                }
            }
        }
    }

    /// Increment the 16-bit write counter (`0x12..0x14` in Formats 4/5, `0x23..0x25` in Formats 6..=8).
    pub fn bump_write_counter(&mut self) {
        let off = match self.format {
            FORMAT_HARPY | FORMAT_HOST_LAYER => Some(0x12),
            FORMAT_BAYMAX | FORMAT_BUNNY_HOPPING | FORMAT_ANALOG_BUTTONS => Some(0x23),
            _ => None,
        };
        if let Some(o) = off {
            let cur = u16::from_le_bytes([self.bytes[o], self.bytes[o + 1]]);
            let next = cur.wrapping_add(1).to_le_bytes();
            self.bytes[o] = next[0];
            self.bytes[o + 1] = next[1];
        }
    }
}

/// Entry inside Sector `0x0000` (Profile Directory).
/// Verified in `FUN_1800e7d30` (`deep_feature_8100.c:4255-4274`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectoryEntry {
    pub sector: u16,
    pub enabled: bool,
    pub reserved1: u8,
    pub reserved2: u8,
}

/// Parse Profile Directory sector (`0x0000`).
pub fn parse_directory(sector_bytes: &[u8]) -> Vec<DirectoryEntry> {
    let mut entries = Vec::new();
    let limit = sector_bytes.len().saturating_sub(2);
    let mut off = 0;
    while off + 4 <= limit {
        let sector = u16::from_be_bytes([sector_bytes[off], sector_bytes[off + 1]]);
        if sector == 0xFFFF {
            break;
        }
        entries.push(DirectoryEntry {
            sector,
            enabled: sector_bytes[off + 2] != 0,
            reserved1: sector_bytes[off + 3],
            reserved2: 0,
        });
        off += 4;
    }
    entries
}

/// Serialize Profile Directory into a sector-sized buffer (padded with `0xFF`, CRC written by `f8100_write_sector`).
pub fn serialize_directory(entries: &[DirectoryEntry], sector_size: usize) -> Vec<u8> {
    let mut buf = vec![0xFFu8; sector_size];
    let limit = sector_size.saturating_sub(2);
    for (i, e) in entries.iter().enumerate() {
        let off = i * 4;
        if off + 4 > limit {
            break;
        }
        let [hi, lo] = e.sector.to_be_bytes();
        buf[off] = hi;
        buf[off + 1] = lo;
        buf[off + 2] = u8::from(e.enabled);
        buf[off + 3] = e.reserved1;
    }
    buf
}

/// Result of decoding a 4-byte onboard button record (`button_fn_component` @ `FUN_18006bf90`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodedButtonRecord {
    Action(ButtonAction),
    MacroRef { sector: u16, offset: u16 },
}

/// Button behavior bytes verified from `BUTTON_BEHAVIOR` enum in `logi_nethidppio.dll`.
pub const BTN_BEHAVIOR_EXECUTE_MACRO: u8 = 0x00;
pub const BTN_BEHAVIOR_REMAPPING: u8 = 0x80;
pub const BTN_BEHAVIOR_FUNCTION: u8 = 0x90;
pub const BTN_BEHAVIOR_INVALID: u8 = 0xFF;

/// Remapping subtypes verified from `REMAPPING_OPCODES` enum in `logi_nethidppio.dll`.
pub const REMAP_MOUSE_BUTTON: u8 = 0x01;
pub const REMAP_STANDARD_KEY: u8 = 0x02;
pub const REMAP_CONSUMER_KEY: u8 = 0x03;

/// Encode a 4-byte button record matching `button_fn_component::set_buttons` (`0x18006d280`).
/// For `ButtonAction::Macro`, pass the allocated macro sector (`0x0002..=0x000F`) and offset (`0x0000`).
pub fn encode_button_record(action: &ButtonAction, macro_target: Option<(u16, u16)>) -> [u8; 4] {
    match action {
        ButtonAction::Disabled => [BTN_BEHAVIOR_FUNCTION, 0x00, 0xFF, 0xFF],
        ButtonAction::MouseButton(btn) => {
            let [hi, lo] = btn.to_mask().to_be_bytes();
            [BTN_BEHAVIOR_REMAPPING, REMAP_MOUSE_BUTTON, hi, lo]
        }
        ButtonAction::KeyShortcut { modifiers, key } => [
            BTN_BEHAVIOR_REMAPPING,
            REMAP_STANDARD_KEY,
            modifiers.to_hid_byte(),
            *key,
        ],
        ButtonAction::Media(media) => {
            let [hi, lo] = media.to_logi_usage().to_be_bytes();
            [BTN_BEHAVIOR_REMAPPING, REMAP_CONSUMER_KEY, hi, lo]
        }
        ButtonAction::Special(func) => [BTN_BEHAVIOR_FUNCTION, func.to_opcode(), 0xFF, 0xFF],
        ButtonAction::Macro(_) => {
            if let Some((sector, offset)) = macro_target {
                let b0 = BTN_BEHAVIOR_EXECUTE_MACRO | (((sector >> 8) as u8) & 0x0F);
                let b1 = (sector & 0xFF) as u8;
                let [off_hi, off_lo] = offset.to_be_bytes();
                [b0, b1, off_hi, off_lo]
            } else {
                [BTN_BEHAVIOR_INVALID, 0xFF, 0xFF, 0xFF]
            }
        }
        ButtonAction::Raw(raw) => *raw,
    }
}

/// Decode a 4-byte button record matching `FUN_18006bf90` (`button_fn_component::get_buttons`).
pub fn decode_button_record(raw: [u8; 4]) -> DecodedButtonRecord {
    let b0 = raw[0];
    let behavior = if b0 == 0xFF || (b0 == 0x00 && raw[1] == 0x00) {
        BTN_BEHAVIOR_INVALID
    } else {
        b0 & 0xF0
    };

    match behavior {
        BTN_BEHAVIOR_INVALID => DecodedButtonRecord::Action(ButtonAction::Disabled),
        BTN_BEHAVIOR_EXECUTE_MACRO => {
            let sector = (u16::from(b0 & 0x0F) << 8) | u16::from(raw[1]);
            let offset = u16::from_be_bytes([raw[2], raw[3]]);
            DecodedButtonRecord::MacroRef { sector, offset }
        }
        BTN_BEHAVIOR_REMAPPING => match raw[1] {
            REMAP_MOUSE_BUTTON => {
                let mask = u16::from_be_bytes([raw[2], raw[3]]);
                match MouseButtonCode::from_mask(mask) {
                    Some(btn) => DecodedButtonRecord::Action(ButtonAction::MouseButton(btn)),
                    None => DecodedButtonRecord::Action(ButtonAction::Raw(raw)),
                }
            }
            REMAP_STANDARD_KEY => DecodedButtonRecord::Action(ButtonAction::KeyShortcut {
                modifiers: KeyModifiers::from_hid_byte(raw[2]),
                key: raw[3],
            }),
            REMAP_CONSUMER_KEY => {
                let usage = u16::from_be_bytes([raw[2], raw[3]]);
                match MediaKey::from_logi_usage(usage) {
                    Some(m) => DecodedButtonRecord::Action(ButtonAction::Media(m)),
                    None => DecodedButtonRecord::Action(ButtonAction::Raw(raw)),
                }
            }
            _ => DecodedButtonRecord::Action(ButtonAction::Raw(raw)),
        },
        BTN_BEHAVIOR_FUNCTION => {
            if raw[1] == 0x00 {
                DecodedButtonRecord::Action(ButtonAction::Disabled)
            } else if let Some(func) = SpecialFunction::from_opcode(raw[1]) {
                DecodedButtonRecord::Action(ButtonAction::Special(func))
            } else {
                DecodedButtonRecord::Action(ButtonAction::Raw(raw))
            }
        }
        _ => DecodedButtonRecord::Action(ButtonAction::Raw(raw)),
    }
}

/// Logitech HID++ 2.0 `0x8100` (`MACRO_FORMAT_PROTOSS_HYJAL = 1`) macro opcodes.
pub const MACRO_OP_NOOP: u8 = 0x00;
pub const MACRO_OP_DELAY: u8 = 0x40;
pub const MACRO_OP_BUTTON_DOWN: u8 = 0x41;
pub const MACRO_OP_BUTTON_UP: u8 = 0x42;
pub const MACRO_OP_KEY_PRESS: u8 = 0x43;
pub const MACRO_OP_KEY_RELEASE: u8 = 0x44;
pub const MACRO_OP_END: u8 = 0xFF;

/// Calculate how many bytecode bytes a macro sequence needs (including trailing `0xFF` end marker).
pub fn macro_encoded_len(steps: &[MacroStep]) -> usize {
    steps.len() * 3 + 1
}

/// Encode macro steps into a Flash macro sector (`0x0002..=0x000F`) of length `sector_size`
/// with `0xFF` padding and big-endian CRC16-CCITT in the last 2 bytes.
pub fn encode_macro_sector(steps: &[MacroStep], sector_size: usize) -> Result<Vec<u8>> {
    if sector_size < 16 {
        return Err(MouseError::Protocol(format!(
            "Invalid macro sector size: {sector_size}"
        )));
    }
    let payload_cap = sector_size - 2;
    let needed = macro_encoded_len(steps);
    if needed > payload_cap {
        return Err(MouseError::InvalidArgument(format!(
            "Macro too large for onboard flash sector: {needed} bytes (max {payload_cap} bytes, {} steps)",
            (payload_cap - 1) / 3
        )));
    }

    let mut buf = vec![0xFFu8; sector_size];
    let mut pos = 0usize;
    for step in steps {
        match *step {
            MacroStep::Delay { ms } => {
                let [hi, lo] = ms.max(1).to_be_bytes();
                buf[pos] = MACRO_OP_DELAY;
                buf[pos + 1] = hi;
                buf[pos + 2] = lo;
                pos += 3;
            }
            MacroStep::MouseDown(btn) => {
                let [hi, lo] = btn.to_mask().to_be_bytes();
                buf[pos] = MACRO_OP_BUTTON_DOWN;
                buf[pos + 1] = hi;
                buf[pos + 2] = lo;
                pos += 3;
            }
            MacroStep::MouseUp(btn) => {
                let [hi, lo] = btn.to_mask().to_be_bytes();
                buf[pos] = MACRO_OP_BUTTON_UP;
                buf[pos + 1] = hi;
                buf[pos + 2] = lo;
                pos += 3;
            }
            MacroStep::KeyDown { modifiers, key } => {
                buf[pos] = MACRO_OP_KEY_PRESS;
                buf[pos + 1] = modifiers.to_hid_byte();
                buf[pos + 2] = key;
                pos += 3;
            }
            MacroStep::KeyUp { modifiers, key } => {
                buf[pos] = MACRO_OP_KEY_RELEASE;
                buf[pos + 1] = modifiers.to_hid_byte();
                buf[pos + 2] = key;
                pos += 3;
            }
        }
    }
    buf[pos] = MACRO_OP_END;

    let crc = crate::driver::hidpp::crc16_ccitt(&buf[..payload_cap]);
    buf[payload_cap] = (crc >> 8) as u8;
    buf[payload_cap + 1] = (crc & 0xFF) as u8;
    Ok(buf)
}

/// Decode macro steps starting at `offset` inside a Flash macro sector buffer.
pub fn decode_macro_sector(sector_bytes: &[u8], offset: usize) -> Vec<MacroStep> {
    let limit = sector_bytes.len().saturating_sub(2);
    let mut pos = offset;
    let mut steps = Vec::new();

    while pos < limit {
        let op = sector_bytes[pos];
        if op == MACRO_OP_END {
            break;
        }
        match op {
            MACRO_OP_NOOP | 0x01..=0x1F => {
                pos += 1;
            }
            0x20..=0x3F => {
                pos += 2;
            }
            MACRO_OP_DELAY => {
                if pos + 3 > limit {
                    break;
                }
                let ms = u16::from_be_bytes([sector_bytes[pos + 1], sector_bytes[pos + 2]]);
                steps.push(MacroStep::Delay { ms });
                pos += 3;
            }
            MACRO_OP_BUTTON_DOWN => {
                if pos + 3 > limit {
                    break;
                }
                let mask = u16::from_be_bytes([sector_bytes[pos + 1], sector_bytes[pos + 2]]);
                if let Some(btn) = MouseButtonCode::from_mask(mask) {
                    steps.push(MacroStep::MouseDown(btn));
                }
                pos += 3;
            }
            MACRO_OP_BUTTON_UP => {
                if pos + 3 > limit {
                    break;
                }
                let mask = u16::from_be_bytes([sector_bytes[pos + 1], sector_bytes[pos + 2]]);
                if let Some(btn) = MouseButtonCode::from_mask(mask) {
                    steps.push(MacroStep::MouseUp(btn));
                }
                pos += 3;
            }
            MACRO_OP_KEY_PRESS => {
                if pos + 3 > limit {
                    break;
                }
                steps.push(MacroStep::KeyDown {
                    modifiers: KeyModifiers::from_hid_byte(sector_bytes[pos + 1]),
                    key: sector_bytes[pos + 2],
                });
                pos += 3;
            }
            MACRO_OP_KEY_RELEASE => {
                if pos + 3 > limit {
                    break;
                }
                steps.push(MacroStep::KeyUp {
                    modifiers: KeyModifiers::from_hid_byte(sector_bytes[pos + 1]),
                    key: sector_bytes[pos + 2],
                });
                pos += 3;
            }
            0x45..=0x5F => {
                pos += 3;
            }
            0x60..=0x7F => {
                pos += 4;
            }
            _ => break,
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same 11-byte `[effect_id, data[0..10]]` record is used verbatim for the `0x8100` Harpy
    /// profile and for `0x8071` `SetRGBClusterEffect` (the DLL copies the 10 data bytes unchanged,
    /// `FUN_1800ce860`). On the connected G203 LIGHTSYNC the `0x8071` effect table lists ids
    /// `0x00, 0x01, 0x03, 0x04, 0x0A, 0x0D, 0x0E`, so every id emitted here is valid.
    #[test]
    fn test_effect_records_are_valid_8071_ids_and_match_factory_rom() {
        const G203_8071_EFFECT_IDS: [u8; 7] = [0x00, 0x01, 0x03, 0x04, 0x0A, 0x0D, 0x0E];
        let c = RgbColor::new(0xFF, 0x00, 0x80);
        let all = [
            LightingEffect::Off,
            LightingEffect::Fixed { color: c },
            LightingEffect::Breathing { color: c, period_ms: 4000, brightness: 80 },
            LightingEffect::Cycle { period_ms: 6000, brightness: 70 },
            LightingEffect::ColorWave { period_ms: 5000, brightness: 100, direction: 1 },
        ];
        for e in all {
            let rec = encode_effect_11b(e, false);
            assert!(G203_8071_EFFECT_IDS.contains(&rec[0]), "{e:?} -> id {:#04x}", rec[0]);
            assert_eq!(decode_effect_11b(&rec), Some(e), "round-trip {e:?}");
        }
        // Bytes accepted by the hardware on 0x8071 (same as logged by `mousectl rgb ...`).
        assert_eq!(
            encode_effect_11b(all[2], false),
            [0x0A, 0xFF, 0x00, 0x80, 0x0F, 0xA0, 0x00, 0x50, 0, 0, 0]
        );
        assert_eq!(
            encode_effect_11b(all[3], false),
            [0x03, 0, 0, 0, 0, 0, 0x17, 0x70, 0x46, 0, 0]
        );
        // Factory ROM sector 0x0101 ColorWave: 04 00 00 00 00 00 00 40 01 00 1f
        // (period 0x1F40 = 8000 ms, direction 1, intensity 0 = default).
        assert_eq!(
            encode_effect_11b(
                LightingEffect::ColorWave { period_ms: 8000, brightness: 0, direction: 1 },
                false
            ),
            [0x04, 0, 0, 0, 0, 0, 0, 0x40, 0x01, 0x00, 0x1F]
        );
    }

    #[test]
    fn test_effect_encodings_match_omm() {
        // Fixed cyan (#00AAFF) active & passive
        let fixed = encode_effect_11b(
            LightingEffect::Fixed {
                color: RgbColor::new(0x00, 0xAA, 0xFF),
            },
            false,
        );
        assert_eq!(fixed, [0x01, 0x00, 0xAA, 0xFF, 0x02, 0, 0, 0, 0, 0, 0]);

        let fixed_passive = encode_effect_11b(
            LightingEffect::Fixed {
                color: RgbColor::new(0x00, 0xAA, 0xFF),
            },
            true,
        );
        assert_eq!(
            fixed_passive,
            [0x01, 0x00, 0x55, 0x7F, 0x02, 0, 0, 0, 0, 0, 0]
        );

        // Color Wave 5000ms (0x1388): period_lo at data[6] (out[7]), period_hi at data[9] (out[10])
        let wave = encode_effect_11b(
            LightingEffect::ColorWave {
                period_ms: 5000,
                brightness: 100,
                direction: 1,
            },
            false,
        );
        assert_eq!(wave, [0x04, 0, 0, 0, 0, 0, 0, 0x88, 0x01, 0x64, 0x13]);

        // Cycling 5000ms (0x1388): period_hi at data[5] (out[6]), period_lo at data[6] (out[7]), intensity at data[7] (out[8])
        let cycle = encode_effect_11b(
            LightingEffect::Cycle {
                period_ms: 5000,
                brightness: 100,
            },
            false,
        );
        assert_eq!(cycle, [0x03, 0, 0, 0, 0, 0, 0x13, 0x88, 0x64, 0, 0]);

        // Breathing Waveform (0x0A): RGB + period BE + waveform(0) + intensity
        let breath = encode_effect_11b(
            LightingEffect::Breathing {
                color: RgbColor::new(0xFF, 0x00, 0x80),
                period_ms: 5000,
                brightness: 100,
            },
            false,
        );
        assert_eq!(
            breath,
            [0x0A, 0xFF, 0x00, 0x80, 0x13, 0x88, 0x00, 0x64, 0, 0, 0]
        );
        assert_eq!(
            decode_effect_11b(&fixed),
            Some(LightingEffect::Fixed {
                color: RgbColor::new(0x00, 0xAA, 0xFF)
            })
        );
        assert_eq!(
            decode_effect_11b(&breath),
            Some(LightingEffect::Breathing {
                color: RgbColor::new(0xFF, 0x00, 0x80),
                period_ms: 5000,
                brightness: 100,
            })
        );
        assert_eq!(
            decode_effect_11b(&cycle),
            Some(LightingEffect::Cycle {
                period_ms: 5000,
                brightness: 100,
            })
        );
        assert_eq!(
            decode_effect_11b(&wave),
            Some(LightingEffect::ColorWave {
                period_ms: 5000,
                brightness: 100,
                direction: 1,
            })
        );
        assert_eq!(decode_effect_11b(&encode_effect_11b(LightingEffect::Off, false)), Some(LightingEffect::Off));
    }

    #[test]
    fn test_profile_format5_mutations() {
        let mut prof = OnboardProfileSector::new(FORMAT_HOST_LAYER, vec![0u8; 256]).unwrap();
        prof.set_report_rate_hz(1000).unwrap();
        assert_eq!(prof.bytes[0x00], 1);

        prof.set_dpi_table(&[400, 800, 1600, 3200]).unwrap();
        prof.set_default_dpi_index(1).unwrap();
        assert_eq!(prof.get_dpi_table(), vec![400, 800, 1600, 3200]);
        assert_eq!(prof.get_default_dpi_index(), 1);
        // Verify little-endian encoding of 800 (0x0320) at 0x05..0x07
        assert_eq!(&prof.bytes[0x05..0x07], &[0x20, 0x03]);

        prof.set_lighting(
            LightingEffect::ColorWave {
                period_ms: 5000,
                brightness: 100,
                direction: 1,
            },
            true,
        );
        assert_eq!(prof.bytes[0xFC], 0x03);
        assert_eq!(prof.bytes[0xD0], EFFECT_COLOR_WAVE);
        assert_eq!(prof.bytes[0xE6], EFFECT_COLOR_WAVE);
        assert_eq!(prof.bytes[0xEF], 50); // passive brightness = 50%
    }

    #[test]
    fn test_profile_harpy_255_bytes_and_crc() {
        let mut prof = OnboardProfileSector::new(FORMAT_HARPY, vec![0u8; 255]).unwrap();
        prof.set_report_rate_hz(1000).unwrap();
        prof.set_dpi_table(&[400, 800, 1600, 3200]).unwrap();
        prof.set_default_dpi_index(1).unwrap();
        prof.set_lighting(
            LightingEffect::Fixed {
                color: RgbColor::new(0x00, 0xFF, 0xFF),
            },
            false,
        );
        prof.recalculate_crc();

        assert_eq!(prof.bytes.len(), 255);
        assert_eq!(prof.bytes[0x00], 1);
        assert_eq!(prof.get_dpi_table(), vec![400, 800, 1600, 3200]);
        assert_eq!(&prof.bytes[0xD0..0xD5], &[0x01, 0x00, 0xFF, 0xFF, 0x02]);
        assert_eq!(&prof.bytes[0xE6..0xEB], &[0x01, 0x00, 0x7F, 0x7F, 0x02]);
        let expected_crc = crate::driver::hidpp::crc16_ccitt(&prof.bytes[..253]);
        assert_eq!(
            u16::from_be_bytes([prof.bytes[253], prof.bytes[254]]),
            expected_crc
        );
    }

    #[test]
    fn test_directory_roundtrip() {
        let entries = vec![
            DirectoryEntry {
                sector: 0x0001,
                enabled: true,
                reserved1: 0,
                reserved2: 0,
            },
            DirectoryEntry {
                sector: 0x0002,
                enabled: false,
                reserved1: 0,
                reserved2: 0,
            },
        ];
        let raw = serialize_directory(&entries, 256);
        let parsed = parse_directory(&raw);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].sector, 0x0001);
        assert!(parsed[0].enabled);
        assert_eq!(parsed[1].sector, 0x0002);
        assert!(!parsed[1].enabled);
    }

    #[test]
    fn test_button_records_and_harpy_table() {
        let mut prof = OnboardProfileSector::new(FORMAT_HARPY, vec![0xFFu8; 255]).unwrap();
        prof.set_dpi_shift_index(0).unwrap();
        assert_eq!(prof.bytes[0x02], 0);
        assert_eq!(prof.get_dpi_shift_index(), 0);

        let left = encode_button_record(&ButtonAction::MouseButton(MouseButtonCode::Left), None);
        assert_eq!(left, [0x80, 0x01, 0x00, 0x01]);
        assert_eq!(
            decode_button_record(left),
            DecodedButtonRecord::Action(ButtonAction::MouseButton(MouseButtonCode::Left))
        );

        let ctrl_c = encode_button_record(
            &ButtonAction::KeyShortcut {
                modifiers: KeyModifiers {
                    ctrl: true,
                    ..Default::default()
                },
                key: 0x06, // 'C'
            },
            None,
        );
        assert_eq!(ctrl_c, [0x80, 0x02, 0x01, 0x06]);
        assert_eq!(
            decode_button_record(ctrl_c),
            DecodedButtonRecord::Action(ButtonAction::KeyShortcut {
                modifiers: KeyModifiers {
                    ctrl: true,
                    ..Default::default()
                },
                key: 0x06,
            })
        );

        let play = encode_button_record(&ButtonAction::Media(MediaKey::PlayPause), None);
        assert_eq!(play, [0x80, 0x03, 0x0C, 0xCD]);
        assert_eq!(
            decode_button_record(play),
            DecodedButtonRecord::Action(ButtonAction::Media(MediaKey::PlayPause))
        );

        let dpi_shift = encode_button_record(&ButtonAction::Special(SpecialFunction::DpiShift), None);
        assert_eq!(dpi_shift, [0x90, 0x07, 0xFF, 0xFF]);
        assert_eq!(
            decode_button_record(dpi_shift),
            DecodedButtonRecord::Action(ButtonAction::Special(SpecialFunction::DpiShift))
        );

        let macro_ptr = encode_button_record(&ButtonAction::Macro(vec![]), Some((0x0002, 0x0000)));
        assert_eq!(macro_ptr, [0x00, 0x02, 0x00, 0x00]);
        assert_eq!(
            decode_button_record(macro_ptr),
            DecodedButtonRecord::MacroRef {
                sector: 0x0002,
                offset: 0x0000
            }
        );

        prof.set_button_raw(0, left).unwrap();
        prof.set_button_raw(3, ctrl_c).unwrap();
        prof.set_button_raw(4, dpi_shift).unwrap();
        prof.set_button_raw(5, macro_ptr).unwrap();

        // Harpy primary button table starts at 0x20 (verified from FUN_1800ea2b0)
        assert_eq!(&prof.bytes[0x20..0x24], &left);
        assert_eq!(&prof.bytes[0x2C..0x30], &ctrl_c);
        assert_eq!(&prof.bytes[0x30..0x34], &dpi_shift);
        assert_eq!(&prof.bytes[0x34..0x38], &macro_ptr);
        assert_eq!(prof.get_button_raw(5).unwrap(), macro_ptr);
    }

    #[test]
    fn test_macro_sector_roundtrip_255b() {
        let steps = vec![
            MacroStep::KeyDown {
                modifiers: KeyModifiers {
                    ctrl: true,
                    ..Default::default()
                },
                key: 0x06,
            },
            MacroStep::Delay { ms: 25 },
            MacroStep::KeyUp {
                modifiers: KeyModifiers {
                    ctrl: true,
                    ..Default::default()
                },
                key: 0x06,
            },
            MacroStep::Delay { ms: 100 },
            MacroStep::MouseDown(MouseButtonCode::Left),
            MacroStep::Delay { ms: 15 },
            MacroStep::MouseUp(MouseButtonCode::Left),
        ];

        let raw = encode_macro_sector(&steps, 255).unwrap();
        assert_eq!(raw.len(), 255);
        assert_eq!(&raw[0..3], &[0x43, 0x01, 0x06]);
        assert_eq!(&raw[3..6], &[0x40, 0x00, 0x19]);
        assert_eq!(&raw[6..9], &[0x44, 0x01, 0x06]);
        assert_eq!(raw[steps.len() * 3], MACRO_OP_END);

        let expected_crc = crate::driver::hidpp::crc16_ccitt(&raw[..253]);
        assert_eq!(u16::from_be_bytes([raw[253], raw[254]]), expected_crc);

        let decoded = decode_macro_sector(&raw, 0);
        assert_eq!(decoded, steps);
    }

    #[test]
    fn test_g_shift_table_and_three_zone_idle_roundtrip() {
        let mut prof = OnboardProfileSector::new(FORMAT_HARPY, vec![0xFFu8; 255]).unwrap();
        let vol_up = encode_button_record(&ButtonAction::Media(MediaKey::VolumeUp), None);
        let cycle_prof = encode_button_record(
            &ButtonAction::Special(SpecialFunction::CycleProfiles),
            None,
        );
        prof.set_g_shift_button_raw(0, vol_up).unwrap();
        prof.set_g_shift_button_raw(5, cycle_prof).unwrap();

        // G-Shift table verified at 0x60..0xA0 in FUN_1800ea2b0
        assert_eq!(&prof.bytes[0x60..0x64], &vol_up);
        assert_eq!(&prof.bytes[0x74..0x78], &cycle_prof);
        assert_eq!(prof.get_g_shift_button_raw(0).unwrap(), vol_up);
        assert_eq!(prof.get_g_shift_button_raw(5).unwrap(), cycle_prof);

        let three = LightingEffect::ThreeZone {
            left: RgbColor::new(0xFF, 0x00, 0x55),
            center: RgbColor::new(0x00, 0xFF, 0xFF),
            right: RgbColor::new(0x88, 0x00, 0xFF),
        };
        prof.set_lighting_with_idle(three, IdleLightingMode::Off, false);
        // Flash fallback stores primary color (#00FFFF) identically in both Logo (0xD0) and Side (0xDB)
        assert_eq!(
            prof.get_lighting_effect(),
            Some(LightingEffect::Fixed {
                color: RgbColor::new(0x00, 0xFF, 0xFF),
            })
        );
        assert_eq!(&prof.bytes[0xD0..0xDB], &prof.bytes[0xDB..0xE6]);
        assert_eq!(&prof.bytes[0x0D..0x10], &[0x00, 0xFF, 0xFF]);
        assert_eq!(prof.get_idle_lighting_mode(), IdleLightingMode::Off);

        let idle_amber = RgbColor::new(0xFF, 0x80, 0x00);
        prof.set_lighting_with_idle(three, IdleLightingMode::Custom(idle_amber), false);
        assert_eq!(
            prof.get_idle_lighting_mode(),
            IdleLightingMode::Custom(idle_amber)
        );
    }
}
