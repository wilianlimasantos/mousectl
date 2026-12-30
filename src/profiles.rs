use crate::driver::{
    default_g203_buttons, default_g203_g_shift_buttons, hid_key_from_name, hid_key_name,
    ButtonAction, IdleLightingMode, KeyModifiers, LightingEffect, MacroStep, MediaKey,
    MouseButtonCode, OnboardProfileConfig, RgbColor, SpecialFunction,
};
use crate::error::{MouseError, Result};
use std::fs;
use std::path::{Path, PathBuf};

/// A named complete mouse profile stored in `~/.config/mousectl/profiles.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedProfile {
    pub name: String,
    pub config: OnboardProfileConfig,
}

/// Resolve the `mousectl` config directory (`MOUSECTL_CONFIG_DIR`, `XDG_CONFIG_HOME/mousectl`,
/// or `$HOME/.config/mousectl`).
pub fn default_config_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("MOUSECTL_CONFIG_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("mousectl");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home).join(".config").join("mousectl");
        }
    }
    PathBuf::from(".")
}

/// Resolve `~/.config/mousectl/profiles.toml` (honoring `XDG_CONFIG_HOME` when set).
pub fn default_profiles_path() -> PathBuf {
    default_config_dir().join("profiles.toml")
}

/// Resolve `~/.config/mousectl/last_profile.toml` (used by `--restore-last` and udev reconnect).
pub fn default_last_profile_path() -> PathBuf {
    default_config_dir().join("last_profile.toml")
}

/// Resolve the path to `last_profile.toml`.
/// When invoked from a root `udev` rule without `--profile-file` (where `HOME` is `/` or `/root`),
/// falls back to the most recently modified `/home/*/.config/mousectl/last_profile.toml`.
pub fn resolve_last_profile_path(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p.to_path_buf());
    }
    let default_path = default_last_profile_path();
    if default_path.exists() {
        return Some(default_path);
    }
    // Fallback for root udev executions: look for user configs in /home/*/.config/mousectl/last_profile.toml
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    if let Ok(entries) = fs::read_dir("/home") {
        for entry in entries.flatten() {
            let candidate = entry
                .path()
                .join(".config")
                .join("mousectl")
                .join("last_profile.toml");
            if let Ok(meta) = fs::metadata(&candidate) {
                if meta.is_file() {
                    let mtime = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                    let replace = match &best {
                        Some((prev, _)) => mtime > *prev,
                        None => true,
                    };
                    if replace {
                        best = Some((mtime, candidate));
                    }
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

pub fn save_last_profile(config: &OnboardProfileConfig) -> Result<PathBuf> {
    let path = default_last_profile_path();
    save_last_profile_to(&path, config)?;
    Ok(path)
}

pub fn save_last_profile_to(path: &Path, config: &OnboardProfileConfig) -> Result<()> {
    let single = [SavedProfile {
        name: "last_applied".into(),
        config: config.clone(),
    }];
    save_profiles_to(path, &single)
}

pub fn load_last_profile(explicit: Option<&Path>) -> Result<(PathBuf, OnboardProfileConfig)> {
    let Some(path) = resolve_last_profile_path(explicit) else {
        return Err(MouseError::Protocol(format!(
            "Nenhum perfil salvo encontrado em '{}'. Salve um perfil pela GUI ou CLI primeiro.",
            default_last_profile_path().display()
        )));
    };
    let profiles = load_profiles_from(&path)?;
    let first = profiles.into_iter().next().ok_or_else(|| {
        MouseError::Protocol(format!(
            "Arquivo '{}' não contém nenhum perfil válido.",
            path.display()
        ))
    })?;
    Ok((path, first.config))
}

pub fn load_default_profiles() -> Result<Vec<SavedProfile>> {
    let path = default_profiles_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    load_profiles_from(&path)
}

pub fn save_default_profiles(profiles: &[SavedProfile]) -> Result<()> {
    let path = default_profiles_path();
    save_profiles_to(&path, profiles)
}

pub fn load_profiles_from(path: &Path) -> Result<Vec<SavedProfile>> {
    let content = fs::read_to_string(path).map_err(|e| {
        MouseError::Protocol(format!("Falha ao ler '{}': {e}", path.display()))
    })?;
    parse_profiles_toml(&content)
}

pub fn save_profiles_to(path: &Path, profiles: &[SavedProfile]) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                MouseError::Protocol(format!(
                    "Falha ao criar diretório '{}': {e}",
                    parent.display()
                ))
            })?;
        }
    }
    let toml_text = serialize_profiles_toml(profiles);
    fs::write(path, toml_text).map_err(|e| {
        MouseError::Protocol(format!("Falha ao salvar '{}': {e}", path.display()))
    })
}

pub fn serialize_profiles_toml(profiles: &[SavedProfile]) -> String {
    let mut out = String::from("# mousectl saved profiles (TOML)\n");

    for p in profiles {
        out.push_str("\n[[profiles]]\n");
        out.push_str(&format!("name = \"{}\"\n", escape_toml_str(&p.name)));
        if let Some(sec) = p.config.target_sector {
            out.push_str(&format!("target_sector = {sec}\n"));
        }
        out.push_str(&format!("polling_rate_hz = {}\n", p.config.polling_rate_hz));

        let dpis: Vec<String> = p.config.dpi_stages.iter().map(|d| d.to_string()).collect();
        out.push_str(&format!("dpi_stages = [{}]\n", dpis.join(", ")));
        out.push_str(&format!(
            "default_dpi_index = {}\n",
            p.config.default_dpi_index
        ));
        out.push_str(&format!("dpi_shift_index = {}\n", p.config.dpi_shift_index));

        let (mode, color, period, brightness, dir, zones) = match p.config.lighting {
            LightingEffect::Off => ("off", RgbColor::new(0, 0, 0), 5000, 100, 1, None),
            LightingEffect::Fixed { color } => ("fixed", color, 5000, 100, 1, None),
            LightingEffect::Breathing {
                color,
                period_ms,
                brightness,
            } => ("breathing", color, period_ms, brightness, 1, None),
            LightingEffect::Cycle {
                period_ms,
                brightness,
            } => (
                "cycle",
                RgbColor::new(0, 255, 255),
                period_ms,
                brightness,
                1,
                None,
            ),
            LightingEffect::ColorWave {
                period_ms,
                brightness,
                direction,
            } => (
                "color_wave",
                RgbColor::new(0, 255, 255),
                period_ms,
                brightness,
                direction,
                None,
            ),
            LightingEffect::ThreeZone {
                left,
                center,
                right,
            } => (
                "three_zone",
                center,
                5000,
                100,
                1,
                Some((left, center, right)),
            ),
        };
        out.push_str(&format!("rgb_mode = \"{mode}\"\n"));
        out.push_str(&format!("rgb_color = \"{color}\"\n"));
        if let Some((l, c, r)) = zones {
            out.push_str(&format!("rgb_zone_left = \"{l}\"\n"));
            out.push_str(&format!("rgb_zone_center = \"{c}\"\n"));
            out.push_str(&format!("rgb_zone_right = \"{r}\"\n"));
        }
        out.push_str(&format!("rgb_period_ms = {period}\n"));
        out.push_str(&format!("rgb_brightness = {brightness}\n"));
        out.push_str(&format!("rgb_wave_direction = {dir}\n"));

        let idle_str = match p.config.idle_lighting {
            IdleLightingMode::DimHalf => "dim_half".to_string(),
            IdleLightingMode::Off => "off".to_string(),
            IdleLightingMode::Keep => "keep".to_string(),
            IdleLightingMode::Custom(c) => c.to_string(),
        };
        out.push_str(&format!("idle_lighting = \"{idle_str}\"\n"));

        let buttons = p
            .config
            .buttons
            .clone()
            .unwrap_or_else(default_g203_buttons);
        out.push_str("buttons = [\n");
        for btn in &buttons {
            let encoded = encode_action_string(btn);
            out.push_str(&format!("  \"{}\",\n", escape_toml_str(&encoded)));
        }
        out.push_str("]\n");

        let g_shift = p
            .config
            .g_shift_buttons
            .clone()
            .unwrap_or_else(default_g203_g_shift_buttons);
        out.push_str("g_shift_buttons = [\n");
        for btn in &g_shift {
            let encoded = encode_action_string(btn);
            out.push_str(&format!("  \"{}\",\n", escape_toml_str(&encoded)));
        }
        out.push_str("]\n");
    }

    out
}

pub fn parse_profiles_toml(input: &str) -> Result<Vec<SavedProfile>> {
    let mut profiles = Vec::new();
    let mut current: Option<RawProfileBuilder> = None;
    // 0 = none, 1 = buttons, 2 = g_shift_buttons
    let mut active_list: u8 = 0;

    for raw_line in input.lines() {
        let line = strip_comment_outside_quotes(raw_line).trim();
        if line.is_empty() {
            continue;
        }

        if active_list != 0 {
            if let Some(b) = current.as_mut() {
                let target = if active_list == 1 {
                    &mut b.buttons
                } else {
                    &mut b.g_shift_buttons
                };
                let done = parse_string_list_fragment(line, target)?;
                if done {
                    active_list = 0;
                }
            }
            continue;
        }

        if line == "[[profiles]]" {
            if let Some(prev) = current.take() {
                profiles.push(prev.finish()?);
            }
            current = Some(RawProfileBuilder::default());
            continue;
        }

        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            let b = current.get_or_insert_with(RawProfileBuilder::default);
            match key {
                "name" => b.name = parse_toml_string(val)?,
                "target_sector" => {
                    let trimmed = val.trim();
                    let parsed = if let Some(hex) = trimmed
                        .strip_prefix("0x")
                        .or_else(|| trimmed.strip_prefix("0X"))
                    {
                        u16::from_str_radix(hex, 16).ok()
                    } else {
                        trimmed.parse::<u16>().ok()
                    };
                    b.target_sector = parsed;
                }
                "polling_rate_hz" => {
                    b.polling_rate_hz = val.parse().map_err(|_| {
                        MouseError::InvalidArgument(format!("Invalid polling_rate_hz: '{val}'"))
                    })?;
                }
                "dpi_stages" => {
                    b.dpi_stages = parse_u16_array(val)?;
                }
                "default_dpi_index" => {
                    b.default_dpi_index = val.parse().unwrap_or(0);
                }
                "dpi_shift_index" => {
                    b.dpi_shift_index = val.parse().unwrap_or(0);
                }
                "rgb_mode" => b.rgb_mode = parse_toml_string(val)?,
                "rgb_color" => {
                    let s = parse_toml_string(val)?;
                    b.rgb_color = RgbColor::from_hex(&s).unwrap_or(RgbColor::new(0, 255, 255));
                }
                "rgb_zone_left" => {
                    if let Ok(s) = parse_toml_string(val) {
                        if let Ok(c) = RgbColor::from_hex(&s) {
                            b.rgb_zone_left = c;
                        }
                    }
                }
                "rgb_zone_center" => {
                    if let Ok(s) = parse_toml_string(val) {
                        if let Ok(c) = RgbColor::from_hex(&s) {
                            b.rgb_zone_center = c;
                        }
                    }
                }
                "rgb_zone_right" => {
                    if let Ok(s) = parse_toml_string(val) {
                        if let Ok(c) = RgbColor::from_hex(&s) {
                            b.rgb_zone_right = c;
                        }
                    }
                }
                "rgb_period_ms" => b.rgb_period_ms = val.parse().unwrap_or(5000),
                "rgb_brightness" => b.rgb_brightness = val.parse().unwrap_or(100),
                "rgb_wave_direction" => b.rgb_wave_direction = val.parse().unwrap_or(1),
                "idle_lighting" => {
                    if let Ok(s) = parse_toml_string(val) {
                        b.idle_lighting = match s.trim().to_ascii_lowercase().as_str() {
                            "off" => IdleLightingMode::Off,
                            "keep" => IdleLightingMode::Keep,
                            "dim_half" | "dim" => IdleLightingMode::DimHalf,
                            _ => RgbColor::from_hex(&s)
                                .map(IdleLightingMode::Custom)
                                .unwrap_or(IdleLightingMode::DimHalf),
                        };
                    }
                }
                "buttons" => {
                    b.buttons.clear();
                    let rest = val.strip_prefix('[').ok_or_else(|| {
                        MouseError::InvalidArgument("Expected '[' for buttons array".into())
                    })?;
                    let done = parse_string_list_fragment(rest, &mut b.buttons)?;
                    if !done {
                        active_list = 1;
                    }
                }
                "g_shift_buttons" => {
                    b.g_shift_buttons.clear();
                    let rest = val.strip_prefix('[').ok_or_else(|| {
                        MouseError::InvalidArgument(
                            "Expected '[' for g_shift_buttons array".into(),
                        )
                    })?;
                    let done = parse_string_list_fragment(rest, &mut b.g_shift_buttons)?;
                    if !done {
                        active_list = 2;
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(last) = current.take() {
        profiles.push(last.finish()?);
    }

    Ok(profiles)
}

struct RawProfileBuilder {
    name: String,
    target_sector: Option<u16>,
    polling_rate_hz: u16,
    dpi_stages: Vec<u16>,
    default_dpi_index: u8,
    dpi_shift_index: u8,
    rgb_mode: String,
    rgb_color: RgbColor,
    rgb_zone_left: RgbColor,
    rgb_zone_center: RgbColor,
    rgb_zone_right: RgbColor,
    rgb_period_ms: u16,
    rgb_brightness: u8,
    rgb_wave_direction: u8,
    idle_lighting: IdleLightingMode,
    buttons: Vec<String>,
    g_shift_buttons: Vec<String>,
}

impl Default for RawProfileBuilder {
    fn default() -> Self {
        Self {
            name: "Perfil".into(),
            target_sector: None,
            polling_rate_hz: 1000,
            dpi_stages: vec![400, 800, 1600, 3200],
            default_dpi_index: 1,
            dpi_shift_index: 0,
            rgb_mode: "fixed".into(),
            rgb_color: RgbColor::new(0, 255, 255),
            rgb_zone_left: RgbColor::new(0, 212, 255),
            rgb_zone_center: RgbColor::new(168, 85, 247),
            rgb_zone_right: RgbColor::new(255, 0, 136),
            rgb_period_ms: 5000,
            rgb_brightness: 100,
            rgb_wave_direction: 1,
            idle_lighting: IdleLightingMode::DimHalf,
            buttons: Vec::new(),
            g_shift_buttons: Vec::new(),
        }
    }
}

impl RawProfileBuilder {
    fn finish(self) -> Result<SavedProfile> {
        let stages = if self.dpi_stages.is_empty() {
            vec![800]
        } else {
            // 8 is the most any supported mouse holds (Attack Shark X11).
            self.dpi_stages.into_iter().take(8).collect()
        };
        let default_dpi_index = (self.default_dpi_index as usize).min(stages.len() - 1) as u8;
        let dpi_shift_index = (self.dpi_shift_index as usize).min(stages.len() - 1) as u8;
        let lighting = match self.rgb_mode.to_ascii_lowercase().as_str() {
            "off" => LightingEffect::Off,
            "breathing" => LightingEffect::Breathing {
                color: self.rgb_color,
                period_ms: self.rgb_period_ms.clamp(1000, 20000),
                brightness: self.rgb_brightness.min(100),
            },
            "cycle" => LightingEffect::Cycle {
                period_ms: self.rgb_period_ms.clamp(1000, 20000),
                brightness: self.rgb_brightness.min(100),
            },
            "color_wave" | "wave" | "colorwave" => LightingEffect::ColorWave {
                period_ms: self.rgb_period_ms.clamp(1000, 20000),
                brightness: self.rgb_brightness.min(100),
                direction: self.rgb_wave_direction.max(1),
            },
            "three_zone" | "3zone" => LightingEffect::ThreeZone {
                left: self.rgb_zone_left,
                center: self.rgb_zone_center,
                right: self.rgb_zone_right,
            },
            _ => LightingEffect::Fixed {
                color: self.rgb_color,
            },
        };
        let buttons = if self.buttons.is_empty() {
            default_g203_buttons()
        } else {
            let mut decoded: Vec<ButtonAction> = self
                .buttons
                .iter()
                .map(|s| decode_action_string(s))
                .collect();
            let defaults = default_g203_buttons();
            while decoded.len() < 6 {
                decoded.push(defaults[decoded.len()].clone());
            }
            decoded
        };
        let g_shift_buttons = if self.g_shift_buttons.is_empty() {
            default_g203_g_shift_buttons()
        } else {
            let mut decoded: Vec<ButtonAction> = self
                .g_shift_buttons
                .iter()
                .map(|s| decode_action_string(s))
                .collect();
            while decoded.len() < 6 {
                decoded.push(ButtonAction::Disabled);
            }
            decoded
        };

        Ok(SavedProfile {
            name: self.name,
            config: OnboardProfileConfig {
                target_sector: self.target_sector,
                dpi_stages: stages,
                default_dpi_index,
                dpi_shift_index,
                polling_rate_hz: self.polling_rate_hz,
                lighting,
                idle_lighting: self.idle_lighting,
                buttons: Some(buttons),
                g_shift_buttons: Some(g_shift_buttons),
            },
        })
    }
}

pub fn encode_action_string(action: &ButtonAction) -> String {
    match action {
        ButtonAction::Disabled => "disabled".into(),
        ButtonAction::MouseButton(btn) => format!("mouse:{}", btn.short_id()),
        ButtonAction::KeyShortcut { modifiers, key } => {
            format!("key:{}", encode_key_combo(*modifiers, *key))
        }
        ButtonAction::Media(m) => format!("media:{}", m.short_id()),
        ButtonAction::Special(s) => format!("special:{}", s.short_id()),
        ButtonAction::Macro(steps) => {
            let parts: Vec<String> = steps.iter().map(|s| encode_macro_step(*s)).collect();
            format!("macro:{}", parts.join(";"))
        }
        ButtonAction::Raw(b) => format!("raw:{:02X}{:02X}{:02X}{:02X}", b[0], b[1], b[2], b[3]),
    }
}

pub fn decode_action_string(s: &str) -> ButtonAction {
    let trimmed = s.trim();
    if trimmed.eq_ignore_ascii_case("disabled") {
        return ButtonAction::Disabled;
    }
    if let Some(rest) = trimmed.strip_prefix("mouse:") {
        if let Some(btn) = MouseButtonCode::from_short_id(rest) {
            return ButtonAction::MouseButton(btn);
        }
    } else if let Some(rest) = trimmed.strip_prefix("key:") {
        let (modifiers, key) = decode_key_combo(rest);
        return ButtonAction::KeyShortcut { modifiers, key };
    } else if let Some(rest) = trimmed.strip_prefix("media:") {
        if let Some(m) = MediaKey::from_short_id(rest) {
            return ButtonAction::Media(m);
        }
    } else if let Some(rest) = trimmed.strip_prefix("special:") {
        if let Some(sp) = SpecialFunction::from_short_id(rest) {
            return ButtonAction::Special(sp);
        }
    } else if let Some(rest) = trimmed.strip_prefix("macro:") {
        let mut steps = Vec::new();
        for part in rest.split(';') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            if let Some(step) = decode_macro_step(p) {
                steps.push(step);
            }
        }
        return ButtonAction::Macro(steps);
    } else if let Some(rest) = trimmed.strip_prefix("raw:") {
        if rest.len() == 8 {
            if let (Ok(b0), Ok(b1), Ok(b2), Ok(b3)) = (
                u8::from_str_radix(&rest[0..2], 16),
                u8::from_str_radix(&rest[2..4], 16),
                u8::from_str_radix(&rest[4..6], 16),
                u8::from_str_radix(&rest[6..8], 16),
            ) {
                return ButtonAction::Raw([b0, b1, b2, b3]);
            }
        }
    }
    ButtonAction::Disabled
}

fn encode_key_combo(modifiers: KeyModifiers, key: u8) -> String {
    let mut parts = Vec::new();
    if modifiers.ctrl {
        parts.push("ctrl".to_string());
    }
    if modifiers.shift {
        parts.push("shift".to_string());
    }
    if modifiers.alt {
        parts.push("alt".to_string());
    }
    if modifiers.super_key {
        parts.push("super".to_string());
    }
    if key != 0 {
        let name = hid_key_name(key);
        if name.starts_with("HID ") {
            parts.push(format!("0x{key:02X}"));
        } else {
            parts.push(name);
        }
    } else if parts.is_empty() {
        parts.push("None".to_string());
    }
    parts.join("+")
}

fn decode_key_combo(s: &str) -> (KeyModifiers, u8) {
    let mut mods = KeyModifiers::default();
    let mut key = 0u8;
    for tok in s.split('+') {
        let t = tok.trim();
        match t.to_ascii_lowercase().as_str() {
            "ctrl" | "lctrl" => mods.ctrl = true,
            "shift" | "lshift" => mods.shift = true,
            "alt" | "lalt" => mods.alt = true,
            "super" | "win" | "meta" | "lgui" => mods.super_key = true,
            "" => {}
            _ => {
                if let Some(code) = hid_key_from_name(t) {
                    key = code;
                }
            }
        }
    }
    (mods, key)
}

fn encode_macro_step(step: MacroStep) -> String {
    match step {
        MacroStep::KeyDown { modifiers, key } => format!("kd:{}", encode_key_combo(modifiers, key)),
        MacroStep::KeyUp { modifiers, key } => format!("ku:{}", encode_key_combo(modifiers, key)),
        MacroStep::MouseDown(b) => format!("md:{}", b.short_id()),
        MacroStep::MouseUp(b) => format!("mu:{}", b.short_id()),
        MacroStep::Delay { ms } => format!("wait:{ms}"),
    }
}

fn decode_macro_step(s: &str) -> Option<MacroStep> {
    if let Some(rest) = s.strip_prefix("kd:") {
        let (modifiers, key) = decode_key_combo(rest);
        Some(MacroStep::KeyDown { modifiers, key })
    } else if let Some(rest) = s.strip_prefix("ku:") {
        let (modifiers, key) = decode_key_combo(rest);
        Some(MacroStep::KeyUp { modifiers, key })
    } else if let Some(rest) = s.strip_prefix("md:") {
        MouseButtonCode::from_short_id(rest).map(MacroStep::MouseDown)
    } else if let Some(rest) = s.strip_prefix("mu:") {
        MouseButtonCode::from_short_id(rest).map(MacroStep::MouseUp)
    } else if let Some(rest) = s.strip_prefix("wait:") {
        rest.trim().parse::<u16>().ok().map(|ms| MacroStep::Delay { ms })
    } else {
        None
    }
}

fn escape_toml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn parse_toml_string(val: &str) -> Result<String> {
    let trimmed = val.trim();
    if !trimmed.starts_with('"') || !trimmed.ends_with('"') || trimmed.len() < 2 {
        return Err(MouseError::InvalidArgument(format!(
            "Expected quoted TOML string, got '{val}'"
        )));
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn parse_u16_array(val: &str) -> Result<Vec<u16>> {
    let trimmed = val.trim();
    let inner = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| MouseError::InvalidArgument(format!("Invalid array: '{val}'")))?;
    let mut out = Vec::new();
    for part in inner.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let n = p
            .parse::<u16>()
            .map_err(|_| MouseError::InvalidArgument(format!("Invalid integer '{p}'")))?;
        out.push(n);
    }
    Ok(out)
}

fn parse_string_list_fragment(fragment: &str, out: &mut Vec<String>) -> Result<bool> {
    let mut rest = fragment.trim();
    let mut ended = false;
    if let Some(before_end) = rest.strip_suffix(']') {
        rest = before_end.trim();
        ended = true;
    }

    let mut chars = rest.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c == '"' {
            chars.next();
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    if let Some(esc) = chars.next() {
                        match esc {
                            '\\' => s.push('\\'),
                            '"' => s.push('"'),
                            'n' => s.push('\n'),
                            'r' => s.push('\r'),
                            't' => s.push('\t'),
                            o => s.push(o),
                        }
                    }
                } else if ch == '"' {
                    break;
                } else {
                    s.push(ch);
                }
            }
            out.push(s);
        } else if c == ']' {
            ended = true;
            break;
        } else {
            chars.next();
        }
    }
    Ok(ended)
}

fn strip_comment_outside_quotes(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_profiles_toml_roundtrip() {
        let profiles = vec![
            SavedProfile {
                name: "FPS \"Pro\" Config".into(),
                config: OnboardProfileConfig {
                    target_sector: None,
                    dpi_stages: vec![400, 800, 1600, 3200],
                    default_dpi_index: 1,
                    dpi_shift_index: 0,
                    polling_rate_hz: 1000,
                    lighting: LightingEffect::ThreeZone {
                        left: RgbColor::new(0x00, 0xD4, 0xFF),
                        center: RgbColor::new(0xA8, 0x55, 0xF7),
                        right: RgbColor::new(0xFF, 0x00, 0x88),
                    },
                    idle_lighting: IdleLightingMode::Off,
                    buttons: Some(vec![
                        ButtonAction::MouseButton(MouseButtonCode::Left),
                        ButtonAction::MouseButton(MouseButtonCode::Right),
                        ButtonAction::Media(MediaKey::PlayPause),
                        ButtonAction::KeyShortcut {
                            modifiers: KeyModifiers {
                                ctrl: true,
                                ..Default::default()
                            },
                            key: 0x06,
                        },
                        ButtonAction::Special(SpecialFunction::DpiShift),
                        ButtonAction::Macro(vec![
                            MacroStep::KeyDown {
                                modifiers: KeyModifiers {
                                    ctrl: true,
                                    ..Default::default()
                                },
                                key: 0x19, // V
                            },
                            MacroStep::Delay { ms: 35 },
                            MacroStep::KeyUp {
                                modifiers: KeyModifiers {
                                    ctrl: true,
                                    ..Default::default()
                                },
                                key: 0x19,
                            },
                            MacroStep::MouseDown(MouseButtonCode::Left),
                            MacroStep::Delay { ms: 15 },
                            MacroStep::MouseUp(MouseButtonCode::Left),
                        ]),
                    ]),
                    g_shift_buttons: Some(vec![
                        ButtonAction::Media(MediaKey::VolumeDown),
                        ButtonAction::Media(MediaKey::VolumeUp),
                        ButtonAction::Media(MediaKey::Mute),
                        ButtonAction::Media(MediaKey::PrevTrack),
                        ButtonAction::Media(MediaKey::NextTrack),
                        ButtonAction::Special(SpecialFunction::CycleProfiles),
                    ]),
                },
            },
            SavedProfile {
                name: "Trabalho".into(),
                config: OnboardProfileConfig {
                    target_sector: None,
                    dpi_stages: vec![800, 1200],
                    default_dpi_index: 0,
                    dpi_shift_index: 0,
                    polling_rate_hz: 500,
                    lighting: LightingEffect::Fixed {
                        color: RgbColor::new(0x00, 0xFF, 0xFF),
                    },
                    idle_lighting: IdleLightingMode::DimHalf,
                    buttons: Some(default_g203_buttons()),
                    g_shift_buttons: Some(default_g203_g_shift_buttons()),
                },
            },
        ];

        let toml_text = serialize_profiles_toml(&profiles);
        let parsed = parse_profiles_toml(&toml_text).unwrap();
        assert_eq!(parsed, profiles);
    }

    #[test]
    fn test_last_profile_roundtrip_with_three_zone_and_sector() {
        let cfg = OnboardProfileConfig {
            target_sector: Some(0x0001),
            dpi_stages: vec![800, 1600, 3200],
            default_dpi_index: 1,
            dpi_shift_index: 0,
            polling_rate_hz: 1000,
            lighting: LightingEffect::ThreeZone {
                left: RgbColor::new(0x00, 0xC8, 0xFF),
                center: RgbColor::new(0xFF, 0xFF, 0xFF),
                right: RgbColor::new(0xFF, 0x3B, 0x00),
            },
            idle_lighting: IdleLightingMode::DimHalf,
            buttons: Some(default_g203_buttons()),
            g_shift_buttons: Some(default_g203_g_shift_buttons()),
        };

        let tmp = std::env::temp_dir().join("mousectl_test_last_profile.toml");
        save_last_profile_to(&tmp, &cfg).unwrap();
        let (loaded_path, loaded_cfg) = load_last_profile(Some(&tmp)).unwrap();
        let _ = fs::remove_file(&tmp);

        assert_eq!(loaded_path, tmp);
        assert_eq!(loaded_cfg, cfg);
    }
}
