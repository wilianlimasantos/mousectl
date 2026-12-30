//! Button and macro reports (`08`, `09`) of the Attack Shark X11, and their local cache.
//!
//! Report `08` can be read back from the mouse. Macro contents (report `09`) cannot, so
//! `~/.config/mousectl/x11-buttons.toml` is the only record of them and of their repeat mode.
//! Layouts come from static analysis of the vendor app (see `docs/ATTACKSHARK_X11_PROTOCOL.md`).

use crate::driver::{
    hid_key_from_name, ButtonAction, KeyModifiers, MacroStep, MediaKey, MouseButtonCode,
    SpecialFunction,
};
use crate::error::{MouseError, Result};
use crate::profiles::{decode_action_string, default_config_dir, encode_action_string};
use std::path::{Path, PathBuf};

pub const BUTTONS_LEN: usize = 0x3B;
pub const MACRO_LEN: usize = 0x83;
const SLOTS: usize = 18;
/// The vendor app records at most this many key/button events per macro.
const MAX_EVENTS: usize = 46;
/// Room in report `09` for events plus long-delay extensions.
const MAX_PAIRS: usize = 50;

/// `(name, 1-based wire slot)` of the physical buttons. The first six are in the order the CLI and
/// GUI use for every mouse (left, right, middle, back, forward, DPI).
pub const BUTTONS: [(&str, usize); 8] = [
    ("left", 1),
    ("right", 2),
    ("middle", 3),
    ("back", 8),
    ("forward", 7),
    ("dpi", 6),
    ("scroll_up", 17),
    ("scroll_down", 18),
];

/// Vendor functions without a portable `ButtonAction`: `(name, type, p1, p2)`.
const VENDOR_ACTIONS: &[(&str, u8, u8, u8)] = &[
    ("double_click", 0x07, 0, 0),
    ("fire", 0x08, 0, 0),
    ("easy_aim", 0x10, 0, 3),
    ("media_player", 0x15, 0, 0),
    ("media_stop", 0x19, 0, 0),
    ("email", 0x1E, 0, 0),
    ("calculator", 0x1D, 0, 0),
    ("my_computer", 0x23, 0, 0),
    ("browser_forward", 0x20, 0, 0),
    ("browser_back", 0x21, 0, 0),
    ("browser_stop", 0x22, 0, 0),
    ("browser_refresh", 0x24, 0, 0),
    ("browser_home", 0x25, 0, 0),
    ("browser_search", 0x26, 0, 0),
];

/// GUI label of a vendor function stored as `ButtonAction::Raw`.
pub fn vendor_label(raw: [u8; 4]) -> Option<&'static str> {
    let name = VENDOR_ACTIONS
        .iter()
        .find(|a| [a.1, a.2, a.3, 0] == raw)?
        .0;
    Some(match name {
        "double_click" => "Clique duplo",
        "fire" => "Disparo (fire)",
        "easy_aim" => "Easy aim",
        "media_player" => "Player de mídia",
        "media_stop" => "Parar mídia",
        "email" => "E-mail",
        "calculator" => "Calculadora",
        "my_computer" => "Meu computador",
        "browser_forward" => "Navegador: avançar",
        "browser_back" => "Navegador: voltar",
        "browser_stop" => "Navegador: parar",
        "browser_refresh" => "Navegador: recarregar",
        "browser_home" => "Navegador: início",
        "browser_search" => "Navegador: busca",
        _ => name,
    })
}

pub fn vendor_action_names() -> Vec<&'static str> {
    VENDOR_ACTIONS.iter().map(|a| a.0).collect()
}

fn vendor_action(name: &str) -> Option<ButtonAction> {
    VENDOR_ACTIONS
        .iter()
        .find(|a| a.0 == name)
        .map(|&(_, t, p1, p2)| ButtonAction::Raw([t, p1, p2, 0]))
}

/// Text form used by the CLI and the cache (`x11:fire`, `key:ctrl+C`, `mouse:left`, ...).
pub fn format_action(action: &ButtonAction) -> String {
    if let ButtonAction::Raw(b) = action {
        if let Some(a) = VENDOR_ACTIONS.iter().find(|a| [a.1, a.2, a.3, 0] == *b) {
            return format!("x11:{}", a.0);
        }
    }
    encode_action_string(action)
}

/// Strict parser: unlike the profile decoder it never turns a typo into `disabled`.
pub fn parse_action(text: &str) -> Result<ButtonAction> {
    let text = text.trim();
    let bad = || {
        MouseError::InvalidArgument(format!(
            "unknown action '{text}' (disabled, mouse:<left|right|middle|back|forward>, \
             key:<combo>, media:<play_pause|next_track|prev_track|mute|vol_up|vol_down>, \
             special:<dpi_cycle|dpi_up|dpi_down|scroll_up|scroll_down|tilt_left|tilt_right>, \
             macro:<steps>, x11:<{}>)",
            vendor_action_names().join("|")
        ))
    };
    let valid_combo = |combo: &str| {
        combo.split('+').all(|t| {
            let t = t.trim();
            ["ctrl", "shift", "alt", "super", "win"]
                .iter()
                .any(|m| t.eq_ignore_ascii_case(m))
                || hid_key_from_name(t).is_some()
        })
    };
    if let Some(name) = text.strip_prefix("x11:") {
        return vendor_action(name).ok_or_else(bad);
    }
    if let Some(combo) = text.strip_prefix("key:") {
        if !valid_combo(combo) {
            return Err(bad());
        }
    }
    if let Some(steps) = text.strip_prefix("macro:") {
        for step in steps.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            let ok = match step.split_once(':') {
                Some(("kd" | "ku", combo)) => valid_combo(combo),
                Some(("md" | "mu", b)) => MouseButtonCode::from_short_id(b).is_some(),
                Some(("wait", ms)) => ms.trim().parse::<u16>().is_ok(),
                _ => false,
            };
            if !ok {
                return Err(MouseError::InvalidArgument(format!(
                    "bad macro step '{step}' (kd:<key>, ku:<key>, md:<button>, mu:<button>, wait:<ms>)"
                )));
            }
        }
    }
    let action = decode_action_string(text);
    if action == ButtonAction::Disabled && !text.eq_ignore_ascii_case("disabled") {
        return Err(bad());
    }
    Ok(action)
}

/// When a macro stops repeating.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Repeat {
    /// Play `loops` times.
    #[default]
    Times,
    /// Loop until any key is pressed.
    UntilKey,
    /// Loop while the button is held.
    WhileHeld,
}

impl Repeat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Times => "times",
            Self::UntilKey => "until-key",
            Self::WhileHeld => "while-held",
        }
    }
    pub fn from_name(s: &str) -> Option<Self> {
        if s == "toggle" {
            return Some(Self::UntilKey);
        }
        [Self::Times, Self::UntilKey, Self::WhileHeld]
            .into_iter()
            .find(|r| r.name() == s)
    }
    fn wire(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playback {
    pub repeat: Repeat,
    pub loops: u8,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            repeat: Repeat::Times,
            loops: 1,
        }
    }
}

/// Mapping of the physical buttons, indexed like [`BUTTONS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonMap {
    pub actions: [ButtonAction; 8],
    pub playback: [Playback; 8],
}

impl ButtonMap {
    pub fn factory() -> Self {
        use ButtonAction::{MouseButton, Special};
        Self {
            actions: [
                MouseButton(MouseButtonCode::Left),
                MouseButton(MouseButtonCode::Right),
                MouseButton(MouseButtonCode::Middle),
                MouseButton(MouseButtonCode::Back),
                MouseButton(MouseButtonCode::Forward),
                Special(SpecialFunction::DpiCycle),
                Special(SpecialFunction::ScrollUp),
                Special(SpecialFunction::ScrollDown),
            ],
            playback: [Playback::default(); 8],
        }
    }

    /// Refuse a mapping that would leave the user without a left click.
    pub fn validate(&self) -> Result<()> {
        if !self
            .actions
            .contains(&ButtonAction::MouseButton(MouseButtonCode::Left))
        {
            return Err(MouseError::InvalidArgument(
                "at least one button must stay `mouse:left`".into(),
            ));
        }
        for (action, &playback) in self.actions.iter().zip(&self.playback) {
            match action {
                ButtonAction::Macro(steps) => {
                    macro_report(1, steps, playback)?;
                }
                other => {
                    wire_entry(other, 1)?;
                }
            }
        }
        Ok(())
    }

    /// Report `08`: 18 `[type, p1, p2]` entries, unused slots off.
    pub fn report(&self) -> Result<[u8; BUTTONS_LEN]> {
        let mut r = [0u8; BUTTONS_LEN];
        r[..3].copy_from_slice(&[0x08, BUTTONS_LEN as u8, 1]);
        for slot in 0..SLOTS {
            r[3 + slot * 3] = 0x01;
        }
        for (action, &(_, slot)) in self.actions.iter().zip(&BUTTONS) {
            let at = 3 + (slot - 1) * 3;
            r[at..at + 3].copy_from_slice(&wire_entry(action, slot as u8)?);
        }
        put_checksum(&mut r, 3 + SLOTS * 3);
        Ok(r)
    }

    /// The map stored in the mouse, from a validated report `08`. A button whose entry matches
    /// `cached` keeps the cached action, which preserves macro steps and playback settings.
    pub fn from_report(r: &[u8; BUTTONS_LEN], cached: &Self) -> Self {
        let mut map = cached.clone();
        for (i, &(_, slot)) in BUTTONS.iter().enumerate() {
            let at = 3 + (slot - 1) * 3;
            let entry = [r[at], r[at + 1], r[at + 2]];
            if wire_entry(&cached.actions[i], slot as u8).ok() != Some(entry) {
                map.actions[i] = decode_entry(entry);
                map.playback[i] = Playback::default();
            }
        }
        map
    }

    /// One report `09` per button that holds a macro. The macro slot is the button slot.
    pub fn macro_reports(&self) -> Result<Vec<[u8; MACRO_LEN]>> {
        let mut out = Vec::new();
        for (i, action) in self.actions.iter().enumerate() {
            if let ButtonAction::Macro(steps) = action {
                out.push(macro_report(BUTTONS[i].1 as u8, steps, self.playback[i])?);
            }
        }
        Ok(out)
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::from(
            "# Attack Shark X11 button map written by mousectl. Macro steps and repeat modes\n\
             # cannot be read from the mouse, so this file is the only record of them.\n",
        );
        for (i, (name, _)) in BUTTONS.iter().enumerate() {
            let text = format_action(&self.actions[i]);
            out.push_str(&format!("{name} = \"{text}\"\n"));
            if matches!(self.actions[i], ButtonAction::Macro(_)) {
                let p = self.playback[i];
                out.push_str(&format!(
                    "{name}_repeat = \"{}:{}\"\n",
                    p.repeat.name(),
                    p.loops
                ));
            }
        }
        out
    }

    pub fn from_toml(text: &str) -> Result<Self> {
        let mut map = Self::factory();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = || MouseError::Protocol(format!("invalid line in button cache: {line}"));
            let (key, value) = line.split_once('=').ok_or_else(bad)?;
            let value = value
                .trim()
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .ok_or_else(bad)?;
            let key = key.trim();
            let (name, is_repeat) = match key.strip_suffix("_repeat") {
                Some(n) => (n, true),
                None => (key, false),
            };
            let i = button_index(name)?;
            if is_repeat {
                let (mode, loops) = value.split_once(':').ok_or_else(bad)?;
                map.playback[i] = Playback {
                    repeat: Repeat::from_name(mode).ok_or_else(bad)?,
                    loops: loops.parse().map_err(|_| bad())?,
                };
            } else {
                map.actions[i] = parse_action(value)?;
            }
        }
        Ok(map)
    }

    pub fn cache_path() -> PathBuf {
        default_config_dir().join("x11-buttons.toml")
    }

    /// The cached mapping, or `None` if this program never wrote one. A damaged file is an error:
    /// guessing would overwrite the mouse with the wrong mapping.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_toml(&text).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(MouseError::Protocol(format!(
                "cannot read {}: {e}",
                path.display()
            ))),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let io = |e: std::io::Error| {
            MouseError::Protocol(format!(
                "the mouse was updated, but {} could not be saved: {e}",
                path.display()
            ))
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        std::fs::write(path, self.to_toml()).map_err(io)
    }
}

pub fn button_index(name: &str) -> Result<usize> {
    BUTTONS.iter().position(|(n, _)| *n == name).ok_or_else(|| {
        let names: Vec<&str> = BUTTONS.iter().map(|b| b.0).collect();
        MouseError::InvalidArgument(format!(
            "unknown button '{name}' (one of: {})",
            names.join(", ")
        ))
    })
}

fn wire_entry(action: &ButtonAction, slot: u8) -> Result<[u8; 3]> {
    let unsupported = |what: &str| {
        Err(MouseError::InvalidArgument(format!(
            "the X11 cannot store {what}"
        )))
    };
    Ok(match action {
        ButtonAction::Disabled => [0x01, 0, 0],
        ButtonAction::MouseButton(b) => [
            match b {
                MouseButtonCode::Left => 0x02,
                MouseButtonCode::Right => 0x03,
                MouseButtonCode::Middle => 0x04,
                MouseButtonCode::Back => 0x05,
                MouseButtonCode::Forward => 0x06,
            },
            0,
            0,
        ],
        ButtonAction::KeyShortcut { modifiers, key } => [0x11, modifiers.to_hid_byte(), *key],
        ButtonAction::Media(m) => [
            match m {
                MediaKey::PrevTrack => 0x16,
                MediaKey::NextTrack => 0x17,
                MediaKey::PlayPause => 0x18,
                MediaKey::Mute => 0x1A,
                MediaKey::VolumeUp => 0x1B,
                MediaKey::VolumeDown => 0x1C,
            },
            0,
            0,
        ],
        ButtonAction::Special(s) => {
            let code = match s {
                SpecialFunction::ScrollUp => 0x09,
                SpecialFunction::ScrollDown => 0x0A,
                SpecialFunction::TiltLeft => 0x0B,
                SpecialFunction::TiltRight => 0x0C,
                SpecialFunction::DpiCycle => 0x0D,
                SpecialFunction::DpiUp => 0x0E,
                SpecialFunction::DpiDown => 0x0F,
                other => return unsupported(other.label()),
            };
            [code, 0, 0]
        }
        ButtonAction::Macro(_) => [0x12, 0, slot],
        // Also entries read from the mouse that mousectl has no name for, so rewriting keeps
        // them. Other vendors' raw codes start at 0x80.
        ButtonAction::Raw(b) => {
            if !(0x01..=0x3C).contains(&b[0]) || b[3] != 0 {
                return unsupported("unknown raw actions");
            }
            [b[0], b[1], b[2]]
        }
    })
}

fn decode_entry([kind, p1, p2]: [u8; 3]) -> ButtonAction {
    use ButtonAction::{Media, MouseButton, Special};
    match kind {
        0x01 => ButtonAction::Disabled,
        0x02 => MouseButton(MouseButtonCode::Left),
        0x03 => MouseButton(MouseButtonCode::Right),
        0x04 => MouseButton(MouseButtonCode::Middle),
        0x05 => MouseButton(MouseButtonCode::Back),
        0x06 => MouseButton(MouseButtonCode::Forward),
        0x09 => Special(SpecialFunction::ScrollUp),
        0x0A => Special(SpecialFunction::ScrollDown),
        0x0B => Special(SpecialFunction::TiltLeft),
        0x0C => Special(SpecialFunction::TiltRight),
        0x0D => Special(SpecialFunction::DpiCycle),
        0x0E => Special(SpecialFunction::DpiUp),
        0x0F => Special(SpecialFunction::DpiDown),
        0x11 => ButtonAction::KeyShortcut {
            modifiers: KeyModifiers::from_hid_byte(p1),
            key: p2,
        },
        0x16 => Media(MediaKey::PrevTrack),
        0x17 => Media(MediaKey::NextTrack),
        0x18 => Media(MediaKey::PlayPause),
        0x1A => Media(MediaKey::Mute),
        0x1B => Media(MediaKey::VolumeUp),
        0x1C => Media(MediaKey::VolumeDown),
        _ => ButtonAction::Raw([kind, p1, p2, 0]),
    }
}

/// Macro key codes of the five mouse buttons.
fn mouse_key(b: MouseButtonCode) -> u8 {
    match b {
        MouseButtonCode::Left => 0xF1,
        MouseButtonCode::Right => 0xF2,
        MouseButtonCode::Middle => 0xF3,
        MouseButtonCode::Back => 0xF4,
        MouseButtonCode::Forward => 0xF5,
    }
}

#[derive(Debug, Clone, Copy)]
struct Event {
    key: u8,
    down: bool,
    /// Pause after this event.
    delay_ms: u32,
}

/// Flatten steps into key events; `wait` steps add to the preceding event.
fn events(steps: &[MacroStep]) -> Result<Vec<Event>> {
    let mut out: Vec<Event> = Vec::new();
    let mut push = |key, down| {
        out.push(Event {
            key,
            down,
            delay_ms: 0,
        });
    };
    let modifier_keys = |m: KeyModifiers| {
        [m.ctrl, m.shift, m.alt, m.super_key]
            .into_iter()
            .zip(0xE0u8..)
            .filter_map(|(on, code)| on.then_some(code))
    };
    let mut delays = Vec::new();
    let mut count = 0usize;
    for &step in steps {
        let before = count;
        match step {
            MacroStep::KeyDown { modifiers, key } => {
                for m in modifier_keys(modifiers) {
                    push(m, true);
                    count += 1;
                }
                if key != 0 {
                    push(key, true);
                    count += 1;
                }
            }
            MacroStep::KeyUp { modifiers, key } => {
                if key != 0 {
                    push(key, false);
                    count += 1;
                }
                for m in modifier_keys(modifiers) {
                    push(m, false);
                    count += 1;
                }
            }
            MacroStep::MouseDown(b) => {
                push(mouse_key(b), true);
                count += 1;
            }
            MacroStep::MouseUp(b) => {
                push(mouse_key(b), false);
                count += 1;
            }
            MacroStep::Delay { ms } => {
                if count == 0 {
                    return Err(MouseError::InvalidArgument(
                        "a macro cannot start with a wait".into(),
                    ));
                }
                delays.push((before - 1, u32::from(ms)));
            }
        }
    }
    for (i, ms) in delays {
        out[i].delay_ms += ms;
    }
    Ok(out)
}

/// Report `09` for one button slot.
pub fn macro_report(slot: u8, steps: &[MacroStep], playback: Playback) -> Result<[u8; MACRO_LEN]> {
    let events = events(steps)?;
    if events.is_empty() || events.len() > MAX_EVENTS {
        return Err(MouseError::InvalidArgument(format!(
            "a macro needs 1..={MAX_EVENTS} key/button events, got {}",
            events.len()
        )));
    }
    if playback.loops == 0 {
        return Err(MouseError::InvalidArgument(
            "a macro must play at least once".into(),
        ));
    }
    let mut pairs: Vec<[u8; 2]> = Vec::new();
    for e in &events {
        let long = e.delay_ms > 1270;
        let ms = if long { e.delay_ms % 200 } else { e.delay_ms }.max(1);
        // Same rounding and always-set bit 0 as the vendor app; bit 7 marks a release.
        let flags = if e.down { 0x01 } else { 0x81 };
        pairs.push([((ms + 5) / 10) as u8 | flags, e.key]);
        if long {
            let units = u8::try_from(e.delay_ms / 200).map_err(|_| {
                MouseError::InvalidArgument("a macro wait is at most 51000 ms".into())
            })?;
            pairs.push([units, 0x03]);
        }
    }
    if pairs.len() > MAX_PAIRS {
        return Err(MouseError::InvalidArgument(
            "macro too long: use fewer events or shorter waits".into(),
        ));
    }
    let mut r = [0u8; MACRO_LEN];
    r[..4].copy_from_slice(&[0x09, MACRO_LEN as u8, slot, playback.repeat.wire()]);
    r[7] = playback.loops;
    r[28] = pairs.len() as u8;
    for (i, pair) in pairs.iter().enumerate() {
        r[29 + i * 2..31 + i * 2].copy_from_slice(pair);
    }
    put_checksum(&mut r, MACRO_LEN - 2);
    Ok(r)
}

/// Split report `09` into the three 64-byte feature reports sent to the mouse.
pub fn macro_chunks(report: &[u8; MACRO_LEN], wireless: bool) -> [[u8; 64]; 3] {
    let mut out = [[0u8; 64]; 3];
    for (part, (chunk, data)) in out.iter_mut().zip(report[3..].chunks(60)).enumerate() {
        chunk[..4].copy_from_slice(&[0x09, 0x40, report[2], part as u8]);
        chunk[4..4 + data.len()].copy_from_slice(data);
        if wireless && part == 2 {
            chunk[1] = 4 + data.len() as u8;
        }
    }
    out
}

fn put_checksum(report: &mut [u8], end: usize) {
    let sum = report[3..end]
        .iter()
        .fold(0u16, |acc, &b| acc.wrapping_add(u16::from(b)));
    report[end..end + 2].copy_from_slice(&sum.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_report_matches_the_vendor_defaults() {
        let r = ButtonMap::factory().report().unwrap();
        let types: Vec<u8> = (0..SLOTS).map(|s| r[3 + s * 3]).collect();
        assert_eq!(
            types,
            [2, 3, 4, 1, 1, 0x0D, 6, 5, 1, 1, 1, 1, 1, 1, 1, 1, 9, 0x0A]
        );
        assert_eq!(&r[..3], &[0x08, 0x3B, 0x01]);
        let sum: u16 = r[3..57].iter().map(|&b| u16::from(b)).sum();
        assert_eq!(u16::from_be_bytes([r[57], r[58]]), sum);
    }

    #[test]
    fn actions_parse_strictly_and_round_trip() {
        for text in [
            "disabled",
            "mouse:back",
            "key:ctrl+C",
            "media:mute",
            "special:dpi_up",
            "x11:fire",
            "macro:kd:A;wait:50;ku:A",
        ] {
            assert_eq!(format_action(&parse_action(text).unwrap()), text);
        }
        for text in ["mouse:lft", "key:ctrl+nope", "macro:kd:A;nap:1", "x11:x", ""] {
            assert!(parse_action(text).is_err(), "{text}");
        }
    }

    #[test]
    fn cache_round_trips_and_keeps_left_click() {
        let mut map = ButtonMap::factory();
        map.actions[3] = parse_action("macro:kd:A;wait:50;ku:A").unwrap();
        map.playback[3] = Playback {
            repeat: Repeat::WhileHeld,
            loops: 3,
        };
        assert_eq!(ButtonMap::from_toml(&map.to_toml()).unwrap(), map);
        assert_eq!(&map.report().unwrap()[24..27], &[0x12, 0, 8]);
        assert_eq!(map.macro_reports().unwrap()[0][2], 8);
        map.actions[0] = ButtonAction::Disabled;
        assert!(map.validate().is_err());
        assert!(ButtonMap::from_toml("left = nope").is_err());
    }

    #[test]
    fn macro_report_layout_and_long_delays() {
        let steps = [
            MacroStep::MouseDown(MouseButtonCode::Left),
            MacroStep::Delay { ms: 50 },
            MacroStep::MouseUp(MouseButtonCode::Left),
            MacroStep::Delay { ms: 2050 },
        ];
        let r = macro_report(8, &steps, Playback::default()).unwrap();
        assert_eq!(&r[..8], &[9, 0x83, 8, 0, 0, 0, 0, 1]);
        assert_eq!(r[28], 3);
        // 50 ms down; release with 2050 ms = 10 × 200 ms + 50 ms.
        assert_eq!(&r[29..35], &[0x05, 0xF1, 0x85, 0xF1, 10, 0x03]);
        let sum: u16 = r[3..129].iter().map(|&b| u16::from(b)).sum();
        assert_eq!(u16::from_be_bytes([r[129], r[130]]), sum);

        let chunks = macro_chunks(&r, true);
        assert_eq!(&chunks[0][..4], &[9, 0x40, 8, 0]);
        assert_eq!(&chunks[2][..4], &[9, 0x0C, 8, 2]);
        assert_eq!(&chunks[2][4..12], &r[123..131]);
        assert_eq!(macro_chunks(&r, false)[2][1], 0x40);
    }

    /// Read from a real X11 over the 2.4 GHz dongle, holding the factory mapping.
    #[test]
    fn decodes_the_button_report_of_a_real_mouse() {
        let real: [u8; BUTTONS_LEN] = [
            8, 0x3B, 1, 2, 0, 0, 3, 0, 0, 4, 0, 0, 1, 0, 0, 1, 0, 0, 0x0D, 0, 0, 6, 0, 0, 5, 0, 0,
            1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 9, 0, 0, 0x0A,
            0, 0, 0, 0x3E,
        ];
        let factory = ButtonMap::factory();
        assert_eq!(factory.report().unwrap(), real);
        assert_eq!(ButtonMap::from_report(&real, &factory), factory);
    }

    #[test]
    fn reading_keeps_cached_macros_and_unknown_functions() {
        let mut cached = ButtonMap::factory();
        cached.actions[3] = parse_action("macro:kd:A;ku:A").unwrap();
        cached.playback[3].repeat = Repeat::UntilKey;
        cached.actions[4] = parse_action("media:mute").unwrap();
        let mut report = cached.report().unwrap();
        assert_eq!(ButtonMap::from_report(&report, &cached), cached);
        // Without the cache the macro stays an opaque entry that can be written back.
        let blind = ButtonMap::from_report(&report, &ButtonMap::factory());
        assert_eq!(blind.actions[3], ButtonAction::Raw([0x12, 0, 8, 0]));
        assert_eq!(blind.report().unwrap(), report);
        assert_eq!(ButtonMap::from_toml(&blind.to_toml()).unwrap(), blind);
        // What the mouse holds wins over a stale cache.
        report[24] = 0x07;
        let fresh = ButtonMap::from_report(&report, &cached);
        assert_eq!(fresh.actions[3], ButtonAction::Raw([0x07, 0, 8, 0]));
        assert_eq!(Repeat::from_name("toggle"), Some(Repeat::UntilKey));
    }

    #[test]
    fn modifiers_become_their_own_events() {
        let steps = match parse_action("macro:kd:ctrl+C;ku:ctrl+C").unwrap() {
            ButtonAction::Macro(s) => s,
            _ => unreachable!(),
        };
        let keys: Vec<(u8, bool)> = events(&steps).unwrap().iter().map(|e| (e.key, e.down)).collect();
        assert_eq!(keys, [(0xE0, true), (0x06, true), (0x06, false), (0xE0, false)]);
        assert!(events(&[MacroStep::Delay { ms: 1 }]).is_err());
    }
}
