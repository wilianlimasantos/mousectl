//! Pure LED effect simulators for the on-screen mouse preview (no hardware access).
//!
//! Every simulator returns a [`LedFrame`]: `N` colour samples laid out along the mouse's light
//! strip(s) plus the wheel / logo colours. For the Logitech G203 the samples run left → right
//! along the "U" LIGHTSYNC strip (so the 3 hardware zones sit at samples 0, N/2 and N-1); for
//! the Fantech VX6 they run front → back along each side strip.

use crate::driver::{LightingEffect, RgbColor};
use eframe::egui::Color32;
use std::f32::consts::TAU;

pub const N: usize = 9;
/// Name of the VX6 vendor type that switches the LEDs off.
const VX6_OFF: &str = "off";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LedFrame {
    pub on: bool,
    pub samples: [Color32; N],
    pub wheel: Color32,
    pub logo: Color32,
}

pub const DARK: Color32 = Color32::from_rgb(24, 30, 42);

impl LedFrame {
    pub fn off() -> Self {
        Self {
            on: false,
            samples: [DARK; N],
            wheel: DARK,
            logo: DARK,
        }
    }

    pub fn solid(c: Color32) -> Self {
        Self {
            on: true,
            samples: [c; N],
            wheel: c,
            logo: c,
        }
    }

    /// The three representative zones (left, centre, right / front, middle, back).
    pub fn zones(&self) -> [Color32; 3] {
        [self.samples[0], self.samples[N / 2], self.samples[N - 1]]
    }

    /// Colour at position `u` (0..=1) along the strip, linearly interpolated between samples.
    pub fn sample(&self, u: f32) -> Color32 {
        let x = u.clamp(0.0, 1.0) * (N - 1) as f32;
        let i = (x.floor() as usize).min(N - 2);
        lerp_color(self.samples[i], self.samples[i + 1], x - i as f32)
    }

    fn from_samples(samples: [Color32; N]) -> Self {
        let mid = samples[N / 2];
        Self {
            on: true,
            samples,
            wheel: mid,
            logo: mid,
        }
    }

    /// Build a frame from a function of `u` (0..=1).
    fn from_fn(f: impl Fn(f32) -> Color32) -> Self {
        Self::from_samples(std::array::from_fn(|i| f(i as f32 / (N - 1) as f32)))
    }
}

// ---- colour helpers (shared with the rest of the GUI) ----------------------------------------

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let k = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * k).round() as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * k).round() as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * k).round() as u8,
    )
}

pub fn scale_color(c: Color32, factor: f32) -> Color32 {
    let f = factor.clamp(0.0, 1.0);
    Color32::from_rgb(
        (c.r() as f32 * f).round() as u8,
        (c.g() as f32 * f).round() as u8,
        (c.b() as f32 * f).round() as u8,
    )
}

pub fn hsv_to_color32(h: f32, s: f32, v: f32) -> Color32 {
    let h6 = (h.rem_euclid(1.0)) * 6.0;
    let c = v * s;
    let x = c * (1.0 - ((h6 % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color32::from_rgb(
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
    )
}

fn rgb32(c: RgbColor) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

// ---- Logitech G203 ----------------------------------------------------------------------------

/// Simulate a G203 lighting effect `t` seconds after it started (same maths as the `0x8081`
/// live-preview streamer, but with a smooth per-position gradient along the strip).
pub fn g203_frame(effect: LightingEffect, t: f32) -> LedFrame {
    match effect {
        LightingEffect::Off => LedFrame::off(),
        LightingEffect::Fixed { color } => LedFrame::solid(rgb32(color)),
        LightingEffect::ThreeZone {
            left,
            center,
            right,
        } => {
            let (l, c, r) = (rgb32(left), rgb32(center), rgb32(right));
            LedFrame::from_fn(|u| {
                if u < 0.5 {
                    lerp_color(l, c, u * 2.0)
                } else {
                    lerp_color(c, r, (u - 0.5) * 2.0)
                }
            })
        }
        LightingEffect::Breathing {
            color,
            period_ms,
            brightness,
        } => {
            let period_s = f32::from(period_ms.max(500)) / 1000.0;
            let bright = f32::from(brightness.min(100)) / 100.0;
            let pulse = (0.5 - 0.5 * (t / period_s * TAU).cos()) * bright;
            LedFrame::solid(scale_color(rgb32(color), pulse.max(0.06)))
        }
        LightingEffect::Cycle {
            period_ms,
            brightness,
        } => {
            let period_s = f32::from(period_ms.max(500)) / 1000.0;
            let bright = f32::from(brightness.min(100)) / 100.0;
            LedFrame::solid(hsv_to_color32(t / period_s, 1.0, bright.max(0.12)))
        }
        LightingEffect::ColorWave {
            period_ms,
            brightness,
            direction,
        } => {
            let period_s = f32::from(period_ms.max(500)) / 1000.0;
            let bright = f32::from(brightness.min(100)) / 100.0;
            let shift = (t / period_s).rem_euclid(1.0);
            LedFrame::from_fn(|u| {
                let frac = u * 0.66;
                let edge = 0.35 * (2.0 * u - 1.0).abs();
                let hue = match direction {
                    6 => frac + shift,
                    3 => edge - shift,
                    8 => edge + shift,
                    _ => frac - shift,
                };
                hsv_to_color32(hue, 1.0, bright.max(0.12))
            })
        }
    }
}

// ---- Fantech Phantom II VX6 -------------------------------------------------------------------

/// Approximate colours of the VX6's 7-entry cycle palette (bit `i` of the colour mask). The real
/// RGB values are not exposed by the protocol, so this is only used for the on-screen preview.
pub const VX6_PALETTE: [Color32; 7] = [
    Color32::from_rgb(255, 40, 50),   // red
    Color32::from_rgb(50, 255, 90),   // green
    Color32::from_rgb(60, 100, 255),  // blue
    Color32::from_rgb(255, 220, 40),  // yellow
    Color32::from_rgb(0, 230, 255),   // cyan
    Color32::from_rgb(255, 60, 230),  // magenta
    Color32::from_rgb(255, 255, 255), // white
];

fn hash01(a: u32, b: u32) -> f32 {
    let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA6B) ^ 0xC2B2_AE35;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x & 0xFFFF) as f32 / 65535.0
}

fn smooth(f: f32) -> f32 {
    f * f * (3.0 - 2.0 * f)
}

/// Smooth cyclic walk through `cols`; `p` is in "colour steps".
fn cycle_color(cols: &[Color32], p: f32) -> Color32 {
    let n = cols.len();
    if n == 1 {
        return cols[0];
    }
    let p = p.rem_euclid(n as f32);
    let i = p.floor() as usize % n;
    lerp_color(cols[i], cols[(i + 1) % n], smooth(p.fract()))
}

/// Simulate a VX6 native LED effect. `speed` is `0..=6`, `brightness` `0..=7` (7 = brightest),
/// `mask` the 7-colour palette selection; `mode` is the effect name from `NATIVE_LED_MODES`.
pub fn vx6_frame(mode: &str, speed: u8, brightness: u8, mask: u8, t: f32) -> LedFrame {
    if mode == VX6_OFF {
        return LedFrame::off();
    }
    let mut cols: Vec<Color32> = (0..7)
        .filter(|b| mask & (1 << b) != 0)
        .map(|b| VX6_PALETTE[b])
        .collect();
    if cols.is_empty() {
        cols.push(VX6_PALETTE[4]);
    }
    let n = cols.len();
    let rate = 0.25 + f32::from(speed.min(6)) * 0.2; // cycles per second
    let k = 0.12 + 0.88 * f32::from(brightness.min(7)) / 7.0;
    let ph = rate * t;
    let pulse = 0.5 - 0.5 * (ph * TAU).cos();

    let frame = match mode {
        "steady" => LedFrame::solid(cols[0]),
        "dpi-breath" => LedFrame::solid(scale_color(cols[0], pulse.max(0.05))),
        "cycle-breath" => {
            let c = cols[ph.floor() as usize % n];
            LedFrame::solid(scale_color(c, pulse.max(0.05)))
        }
        "neon" => LedFrame::from_fn(|u| cycle_color(&cols, ph * 0.5 + u * 0.6)),
        "flowing-water" => LedFrame::from_fn(|u| cycle_color(&cols, u * 1.5 - ph)),
        "single-water" => {
            let pos = (ph * 0.8).fract();
            let c = cols[(ph * 0.8).floor() as usize % n];
            LedFrame::from_fn(|u| scale_color(c, (1.0 - (u - pos).abs() * 6.0).max(0.04)))
        }
        "comet" => {
            let head = (ph * 0.8).fract();
            let c = cols[(ph * 0.8).floor() as usize % n];
            LedFrame::from_fn(|u| {
                let d = head - u;
                let v = if (0.0..0.45).contains(&d) {
                    (1.0 - d / 0.45).powi(2)
                } else {
                    0.0
                };
                scale_color(c, v.max(0.04))
            })
        }
        "ambilight" => LedFrame::from_fn(|u| hsv_to_color32(ph * 0.25 + u * 0.5, 1.0, 1.0)),
        "flicker" => {
            let q = (ph * 6.0).floor() as u32;
            let on = hash01(q, 7) > 0.5;
            LedFrame::solid(scale_color(cols[q as usize % n], if on { 1.0 } else { 0.08 }))
        }
        "star-trek" => {
            let c = cols[ph.floor() as usize % n];
            LedFrame::from_fn(|u| {
                let a = (1.0 - ((u - ph.fract()).abs() * 7.0)).max(0.0);
                let b = (1.0 - ((u - (ph.fract() + 0.5).fract()).abs() * 7.0)).max(0.0);
                scale_color(c, (a + b * 0.6).clamp(0.05, 1.0))
            })
        }
        "water" => {
            let c = cols[ph.floor() as usize % n];
            LedFrame::from_fn(|u| {
                let d = (u - 0.5).abs() * 2.0;
                let w = 0.5 + 0.5 * ((d * 2.0 - ph).fract() * TAU).sin();
                scale_color(c, (0.1 + 0.9 * w).clamp(0.0, 1.0))
            })
        }
        "enraptured" => {
            let q = (ph * 4.0).floor() as u32;
            let mut s = [DARK; N];
            for (i, slot) in s.iter_mut().enumerate() {
                let pick = (hash01(i as u32, q) * n as f32) as usize % n;
                *slot = scale_color(cols[pick], 0.35 + 0.65 * hash01(q, i as u32 + 50));
            }
            LedFrame::from_samples(s)
        }
        "button-response" => {
            // Idle glow; the real effect flashes on clicks, so a demo flash is replayed every 3 s.
            let flash = (-(t.rem_euclid(3.0)) * 3.0).exp() * 0.65;
            LedFrame::solid(scale_color(cols[0], 0.35 + flash))
        }
        _ => LedFrame::solid(cols[0]),
    };
    LedFrame {
        samples: frame.samples.map(|c| scale_color(c, k)),
        wheel: scale_color(frame.wheel, k),
        logo: scale_color(frame.logo, k),
        ..frame
    }
}

/// Whether an effect changes over time (the GUI keeps repainting only when needed).
/// Simulate an Attack Shark X11 native mode (`speed` 1..=5). Timing is illustrative.
pub fn x11_frame(mode: &str, color: Color32, speed: u8, brightness: u8, t: f32) -> LedFrame {
    let ph = t * (0.1 + f32::from(speed) * 0.08);
    let pulse = (0.5 - 0.5 * (ph * std::f32::consts::TAU).cos()).max(0.05);
    let level = f32::from(brightness.min(8)) / 8.0;
    let rainbow = |p: f32| hsv_to_color32(p.fract(), 1.0, 1.0);
    match mode {
        "off" => LedFrame::off(),
        "breathing" | "breathing-dpi" => LedFrame::solid(scale_color(color, pulse)),
        "neon" => LedFrame::solid(rainbow(ph * 0.5)),
        "color-breathing" => LedFrame::solid(scale_color(rainbow(ph.floor() / 7.0), pulse)),
        _ => LedFrame::solid(scale_color(color, level.max(0.15))),
    }
}

pub fn vx6_is_animated(mode: &str) -> bool {
    !matches!(mode, "off" | "steady")
}

pub fn g203_is_animated(effect: &LightingEffect) -> bool {
    matches!(
        effect,
        LightingEffect::Breathing { .. } | LightingEffect::Cycle { .. } | LightingEffect::ColorWave { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn g203_modes_match_expectations() {
        assert!(!g203_frame(LightingEffect::Off, 0.3).on);
        let red = RgbColor::new(255, 0, 0);
        assert_eq!(g203_frame(LightingEffect::Fixed { color: red }, 9.0).zones(), [Color32::from_rgb(255, 0, 0); 3]);
        let three = LightingEffect::ThreeZone {
            left: RgbColor::new(255, 0, 0),
            center: RgbColor::new(0, 255, 0),
            right: RgbColor::new(0, 0, 255),
        };
        let z = g203_frame(three, 0.0).zones();
        assert_eq!(z, [Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 255, 0), Color32::from_rgb(0, 0, 255)]);
        // gradient between zones is smooth
        let mid = g203_frame(three, 0.0).sample(0.25);
        assert!(mid.r() > 100 && mid.g() > 100 && mid.b() == 0);
    }

    #[test]
    fn g203_breathing_pulses_and_cycle_moves() {
        let b = |t| {
            g203_frame(
                LightingEffect::Breathing {
                    color: RgbColor::new(0, 200, 255),
                    period_ms: 2000,
                    brightness: 100,
                },
                t,
            )
            .zones()[0]
        };
        assert!(b(1.0).b() > b(0.0).b()); // peak at half period, dim at start
        let c = |t| g203_frame(LightingEffect::Cycle { period_ms: 4000, brightness: 100 }, t).zones()[0];
        assert_ne!(c(0.0), c(1.0));
    }

    #[test]
    fn g203_wave_has_gradient_over_strip() {
        let f = g203_frame(
            LightingEffect::ColorWave { period_ms: 4000, brightness: 100, direction: 1 },
            0.0,
        );
        assert_ne!(f.samples[0], f.samples[N - 1]);
    }

    #[test]
    fn vx6_off_is_dark_and_brightness_scales() {
        assert!(!vx6_frame("off", 3, 7, 0x7F, 1.0).on);
        let dim = vx6_frame("steady", 3, 0, 0b100, 0.0).samples[0];
        let bright = vx6_frame("steady", 3, 7, 0b100, 0.0).samples[0];
        assert!(bright.b() > dim.b());
        assert_eq!(bright, VX6_PALETTE[2]); // only palette colour 3 enabled
    }

    #[test]
    fn vx6_speed_changes_timing_and_every_mode_renders() {
        let at = |s| vx6_frame("flowing-water", s, 7, 0x7F, 1.0).samples[2];
        assert_ne!(at(0), at(6));
        for (name, _) in crate::driver::fantech_vx6::NATIVE_LED_MODES {
            let f = vx6_frame(name, 3, 7, 0x7F, 0.7);
            assert_eq!(f.on, *name != "off", "{name}");
        }
        // empty mask falls back to a colour instead of panicking
        let _ = vx6_frame("cycle-breath", 0, 7, 0, 2.0);
    }
}
