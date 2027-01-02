//! Last state read from each mouse, so the GUI can draw it before the hardware answers.
//!
//! Stored as `gui-cache-<vid>-<pid>.toml` in the config directory: a regular profile table (so the
//! profile parser reads the settings) plus `cache_*` keys, which that parser ignores. It is only
//! ever displayed; nothing is written to a mouse from it.

use crate::driver::delux_m800::PID_DONGLE_4K;
use crate::driver::oem_1d57::models::{ModelSpec, OemModel, PollingEncoding};
use crate::driver::oem_1d57::protocol::{Battery, POLLING_8K};
use crate::driver::{
    fantech_vx6, DeviceInfo, DriverCaps, LightingEffect, NativeLedState, OnboardProfileConfig,
    OnboardSlotInfo, PowerSettings,
};
use crate::profiles::{self, SavedProfile};
use std::path::{Path, PathBuf};

pub struct Cached {
    pub info: DeviceInfo,
    pub battery: Option<Battery>,
}

fn file_name(vid: u16, pid: u16) -> String {
    format!("gui-cache-{vid:04x}-{pid:04x}.toml")
}

fn dongle_model_file(vid: u16, pid: u16) -> String {
    format!("dongle-model-{vid:04x}-{pid:04x}.toml")
}

pub fn save_dongle_model(dir: &Path, vid: u16, pid: u16, model: OemModel) {
    let path = dir.join(dongle_model_file(vid, pid));
    let content = format!("driver = \"{}\"\n", ModelSpec::for_model(model).driver_name);
    if let Err(e) = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, content)) {
        eprintln!("[mousectl][warn] could not write {}: {e}", path.display());
    }
}

pub fn load_dongle_model(dir: &Path, vid: u16, pid: u16) -> Option<OemModel> {
    let path = dir.join(dongle_model_file(vid, pid));
    if let Ok(content) = std::fs::read_to_string(&path) {
        if let Some(model) = content
            .lines()
            .find_map(|l| l.strip_prefix("driver = "))
            .map(|v| v.trim().trim_matches('"'))
            .and_then(ModelSpec::from_driver_name)
            .map(|s| s.model)
        {
            return Some(model);
        }
    }
    load(dir, Some((vid, pid))).and_then(|c| ModelSpec::from_driver_name(&c.info.driver).map(|s| s.model))
}

/// `lighting` is what the GUI knows is committed (it may be a RAM-only 3-Zone palette).
pub fn save(dir: &Path, info: &DeviceInfo, lighting: Option<LightingEffect>, battery: Option<Battery>) {
    let path = dir.join(file_name(info.vendor_id, info.product_id));
    if let Err(e) = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, serialize(info, lighting, battery)))
    {
        eprintln!("[mousectl][warn] could not write {}: {e}", path.display());
    }
}

/// The cache of `key`, or without one the most recently written cache of any mouse.
pub fn load(dir: &Path, key: Option<(u16, u16)>) -> Option<Cached> {
    let path = match key {
        Some((v, p)) => dir.join(file_name(v, p)),
        None => newest(dir)?,
    };
    parse(&std::fs::read_to_string(path).ok()?)
}

fn newest(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("gui-cache-"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
}

fn text(s: &str) -> String {
    s.replace(['"', '\\', '\n', '\r'], " ")
}

fn serialize(info: &DeviceInfo, lighting: Option<LightingEffect>, battery: Option<Battery>) -> String {
    let stages = if info.dpi_stages.is_empty() {
        info.current_dpi.into_iter().collect()
    } else {
        info.dpi_stages.clone()
    };
    let config = OnboardProfileConfig {
        target_sector: info.active_profile_sector,
        dpi_stages: stages,
        default_dpi_index: info.default_dpi_index.unwrap_or(0),
        dpi_shift_index: info.dpi_shift_index.unwrap_or(0),
        polling_rate_hz: info.polling_rate_hz.unwrap_or(1000),
        lighting: lighting
            .or(info.lighting_effect)
            .unwrap_or(LightingEffect::Off),
        idle_lighting: info.idle_lighting,
        buttons: Some(info.buttons.clone()),
        g_shift_buttons: Some(info.g_shift_buttons.clone()),
    };
    let mut out = profiles::serialize_profiles_toml(&[SavedProfile {
        name: "gui-cache".into(),
        config,
    }]);
    let mut put = |key: &str, value: String| out.push_str(&format!("cache_{key} = {value}\n"));
    put("driver", text(&info.driver));
    put("product", text(&info.product_name));
    put("vid", info.vendor_id.to_string());
    put("pid", info.product_id.to_string());
    if let Some(on) = info.onboard_mode {
        put("onboard", on.to_string());
    }
    if let Some(dpi) = info.current_dpi {
        put("current_dpi", dpi.to_string());
    }
    if let Some(i) = info.active_dpi_index {
        put("active_dpi_index", i.to_string());
    }
    if let Some(n) = info.native_led {
        put(
            "native",
            format!("{},{},{},{}", n.mode, n.speed, n.brightness, n.color_mask),
        );
    }
    if let Some(p) = info.power {
        let num = |v: Option<u8>| v.map(|v| v.to_string()).unwrap_or_default();
        let flag = |v: Option<bool>| v.map(|v| u8::from(v).to_string()).unwrap_or_default();
        put(
            "power",
            [
                num(p.deep_sleep_minutes),
                num(p.sleep_half_minutes),
                num(p.debounce_ms),
                flag(p.angle_snap),
                flag(p.ripple_control),
                flag(p.lod_high),
            ]
            .join(","),
        );
    }
    for (name, value) in &info.extra_details {
        // The only detail a panel reads (VX6 active profile).
        if name == "Header" {
            put("header", text(value));
        }
    }
    for s in &info.onboard_slots {
        put(
            "slot",
            format!(
                "{},{},{},{},{}",
                s.sector,
                u8::from(s.enabled),
                u8::from(s.is_rom),
                u8::from(s.is_active),
                text(&s.label)
            ),
        );
    }
    if let Some(b) = battery.or(info.battery) {
        put("battery", format!("{},{}", b.percent, u8::from(b.charging)));
    }
    if crate::driver::logitech_hidpp::is_logitech_driver(&info.driver) {
        put("dpi_range", format!("{},{}", info.dpi_range.0, info.dpi_range.1));
        put("caps_rgb", u8::from(info.caps.supports_free_rgb_color()).to_string());
        put("caps_three_zone", u8::from(info.caps.supports_three_zone()).to_string());
        put("caps_battery", u8::from(info.caps.supports_battery()).to_string());
        put("button_count", info.caps.button_count.to_string());
    }
    out
}

fn parse(content: &str) -> Option<Cached> {
    let config = profiles::parse_profiles_toml(content)
        .ok()?
        .into_iter()
        .next()?
        .config;
    let values = |key: &str| -> Vec<&str> {
        let prefix = format!("cache_{key} = ");
        content.lines().filter_map(|l| l.strip_prefix(&prefix)).collect()
    };
    let one = |key: &str| values(key).first().copied();

    let driver = one("driver")?.to_string();
    let oem_spec = ModelSpec::from_driver_name(&driver);
    let mut caps = match driver.as_str() {
        "logitech-g203" | "logitech-hidpp" => DriverCaps::logitech_g203(),
        "fantech-vx6" => fantech_vx6::CAPS,
        _ => oem_spec.map(|s| s.caps)?,
    };
    if crate::driver::logitech_hidpp::is_logitech_driver(&driver) {
        if let Some(v) = one("caps_rgb") {
            let has_rgb = v == "1";
            caps.free_rgb_color = has_rgb;
            caps.rgb_preview = has_rgb;
            caps.idle_rgb = has_rgb;
            if !has_rgb {
                caps.three_zone = false;
            }
        }
        if let Some(v) = one("caps_three_zone") {
            caps.three_zone = v == "1";
        }
        if let Some(v) = one("caps_battery") {
            caps.battery = v == "1";
        }
        if let Some(n) = one("button_count").and_then(|v| v.parse::<usize>().ok()) {
            caps.button_count = n.clamp(1, 12);
        }
    }
    let dpi_range = match driver.as_str() {
        "fantech-vx6" => (fantech_vx6::snap_dpi(0), fantech_vx6::snap_dpi(u16::MAX)),
        _ if crate::driver::logitech_hidpp::is_logitech_driver(&driver) => one("dpi_range")
            .and_then(|v| {
                let (lo, hi) = v.split_once(',')?;
                Some((lo.parse().ok()?, hi.parse().ok()?))
            })
            .unwrap_or((200, 8000)),
        _ => oem_spec.map_or((200, 8000), |s| (s.dpi_min, s.dpi_max)),
    };
    let native_led = one("native").and_then(|v| {
        let n: Vec<u8> = v.split(',').filter_map(|x| x.parse().ok()).collect();
        (n.len() == 4).then(|| NativeLedState {
            mode: n[0],
            speed: n[1],
            brightness: n[2],
            color_mask: n[3],
        })
    });
    let power = one("power").map(|v| {
        let mut fields = v.split(',').map(|x| x.parse::<u8>().ok());
        let mut next = || fields.next().flatten();
        PowerSettings {
            deep_sleep_minutes: next(),
            sleep_half_minutes: next(),
            debounce_ms: next(),
            angle_snap: next().map(|v| v != 0),
            ripple_control: next().map(|v| v != 0),
            lod_high: next().map(|v| v != 0),
        }
    });
    let onboard_slots = values("slot")
        .into_iter()
        .filter_map(|v| {
            let mut f = v.splitn(5, ',');
            Some(OnboardSlotInfo {
                sector: f.next()?.parse().ok()?,
                enabled: f.next()? == "1",
                is_rom: f.next()? == "1",
                is_active: f.next()? == "1",
                label: f.next()?.to_string(),
            })
        })
        .collect();
    let battery = one("battery").and_then(|v| {
        let (percent, charging) = v.split_once(',')?;
        Some(Battery {
            percent: percent.parse().ok()?,
            charging: charging == "1",
        })
    });

    let pid: u16 = one("pid")?.parse().ok()?;
    let supported_polling_rates = if pid == PID_DONGLE_4K
        && oem_spec.is_some_and(|s| s.polling_encoding == PollingEncoding::DualNibble8K)
    {
        POLLING_8K.to_vec()
    } else {
        vec![125, 250, 500, 1000]
    };
    let info = DeviceInfo {
        product_name: one("product")?.to_string(),
        vendor_id: one("vid")?.parse().ok()?,
        product_id: pid,
        serial: None,
        hid_path: String::new(),
        onboard_mode: one("onboard").map(|v| v == "true"),
        active_profile_sector: config.target_sector,
        onboard_slots,
        profile_format: None,
        polling_rate_hz: Some(config.polling_rate_hz),
        supported_polling_rates,
        current_dpi: one("current_dpi").and_then(|v| v.parse().ok()),
        dpi_range,
        dpi_stages: config.dpi_stages,
        default_dpi_index: Some(config.default_dpi_index),
        dpi_shift_index: caps.dpi_shift.then_some(config.dpi_shift_index),
        active_dpi_index: one("active_dpi_index").and_then(|v| v.parse().ok()),
        button_count: caps.button_count,
        buttons: config
            .buttons
            .unwrap_or_default()
            .into_iter()
            .take(caps.button_count)
            .collect(),
        g_shift_buttons: if caps.g_shift {
            config.g_shift_buttons.unwrap_or_default()
        } else {
            Vec::new()
        },
        lighting_effect: (driver != "fantech-vx6" && caps.supports_free_rgb_color())
            .then_some(config.lighting),
        idle_lighting: config.idle_lighting,
        lighting_summary: None,
        extra_details: one("header")
            .map(|h| vec![("Header".into(), h.to_string())])
            .unwrap_or_default(),
        caps,
        native_led,
        power,
        battery: battery.filter(|_| caps.supports_battery()),
        driver,
    };
    Some(Cached { info, battery })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn x11_state_round_trips() {
        let text = "[[profiles]]\nname = \"c\"\npolling_rate_hz = 500\ndpi_stages = [800, 22000]\n\
                    default_dpi_index = 1\nrgb_mode = \"fixed\"\nrgb_color = \"#00FF00\"\n\
                    cache_driver = attackshark-x11\ncache_product = X11\ncache_vid = 7511\n\
                    cache_pid = 64096\ncache_native = 3,3,8,0\ncache_power = 10,1,4,0,1\n\
                    cache_battery = 58,0\n";
        let first = parse(text).unwrap();
        let again = parse(&serialize(&first.info, None, first.battery)).unwrap();
        assert_eq!(again.info.dpi_stages, [800, 22000]);
        assert_eq!(again.info.default_dpi_index, Some(1));
        assert_eq!(again.info.polling_rate_hz, Some(500));
        assert_eq!(again.info.lighting_effect, first.info.lighting_effect);
        assert_eq!(again.info.native_led, first.info.native_led);
        assert_eq!(again.info.power, first.info.power);
        assert_eq!(again.info.power.unwrap().ripple_control, Some(true));
        assert_eq!(again.battery.unwrap().percent, 58);
    }

    #[test]
    fn x6_and_v6_state_round_trip() {
        let x6_text = "[[profiles]]\nname = \"c\"\npolling_rate_hz = 1000\ndpi_stages = [800, 26000]\n\
                       default_dpi_index = 1\nrgb_mode = \"fixed\"\nrgb_color = \"#FF00AA\"\n\
                       cache_driver = attackshark-x6\ncache_product = Attack Shark X6\ncache_vid = 7511\n\
                       cache_pid = 64097\ncache_native = 9,6,4,0\ncache_power = 5,1,8,0,1\n\
                       cache_battery = 80,0\n";
        let x6 = parse(x6_text).unwrap();
        assert_eq!(x6.info.dpi_range, (50, 26000));
        assert_eq!(x6.info.caps.native_speed_max, 8);
        let x6_again = parse(&serialize(&x6.info, None, x6.battery)).unwrap();
        assert_eq!(x6_again.info.dpi_stages, [800, 26000]);

        let v6_text = "[[profiles]]\nname = \"c\"\npolling_rate_hz = 1000\ndpi_stages = [800, 25000]\n\
                       default_dpi_index = 1\nrgb_mode = \"off\"\nrgb_color = \"#000000\"\n\
                       cache_driver = attackshark-v6\ncache_product = Attack Shark V6\ncache_vid = 7511\n\
                       cache_pid = 8740\ncache_power = 10,1,8,0,1\ncache_battery = 95,1\n";
        let v6 = parse(v6_text).unwrap();
        assert_eq!(v6.info.dpi_range, (50, 25000));
        assert!(!v6.info.caps.supports_free_rgb_color());
        assert!(!v6.info.caps.supports_native_lighting());
        let v6_again = parse(&serialize(&v6.info, None, v6.battery)).unwrap();
        assert_eq!(v6_again.info.dpi_stages, [800, 25000]);
        assert_eq!(v6_again.battery.unwrap().percent, 95);
    }

    #[test]
    fn delux_m800_state_round_trips() {
        let text = "[[profiles]]\nname = \"c\"\npolling_rate_hz = 8000\ndpi_stages = [800, 26000]\n\
                    default_dpi_index = 1\nrgb_mode = \"off\"\nrgb_color = \"#000000\"\n\
                    cache_driver = delux-m800-mini\ncache_product = Delux M800 Mini\ncache_vid = 7511\n\
                    cache_pid = 64101\ncache_power = 10,1,3,1,1,1\ncache_battery = 88,0\n";
        let m800 = parse(text).unwrap();
        assert_eq!(m800.info.supported_polling_rates, [125, 250, 500, 1000, 2000, 4000, 8000]);
        assert!(!m800.info.caps.supports_free_rgb_color());
        assert!(!m800.info.caps.supports_native_lighting());
        assert_eq!(m800.info.power.unwrap().debounce_ms, Some(3));
        assert_eq!(m800.info.power.unwrap().lod_high, Some(true));
        let again = parse(&serialize(&m800.info, None, m800.battery)).unwrap();
        assert_eq!(again.info.polling_rate_hz, Some(8000));
        assert_eq!(again.info.power, m800.info.power);
        assert_eq!(again.battery.unwrap().percent, 88);
    }

    #[test]
    fn logitech_hidpp_non_rgb_battery_round_trips() {
        let text = "[[profiles]]\nname = \"c\"\npolling_rate_hz = 1000\ndpi_stages = [400, 800, 1600]\n\
                    default_dpi_index = 1\nrgb_mode = \"off\"\nrgb_color = \"#000000\"\n\
                    cache_driver = logitech-hidpp\ncache_product = PRO X SUPERLIGHT\ncache_vid = 1133\n\
                    cache_pid = 50503\ncache_dpi_range = 100,25600\ncache_caps_rgb = 0\n\
                    cache_caps_three_zone = 0\ncache_caps_battery = 1\ncache_button_count = 5\n\
                    cache_battery = 76,0\n";
        let sl = parse(text).unwrap();
        assert_eq!(sl.info.dpi_range, (100, 25600));
        assert!(!sl.info.caps.supports_free_rgb_color());
        assert!(!sl.info.caps.supports_three_zone());
        assert!(sl.info.caps.supports_battery());
        assert!(sl.info.caps.supports_onboard_profiles());
        assert_eq!(sl.info.caps.button_count, 5);
        assert!(sl.info.lighting_effect.is_none());
        assert_eq!(sl.info.battery.unwrap().percent, 76);

        let again = parse(&serialize(&sl.info, None, sl.battery)).unwrap();
        assert_eq!(again.info.dpi_range, (100, 25600));
        assert!(!again.info.caps.supports_free_rgb_color());
        assert!(again.info.caps.supports_battery());
        assert_eq!(again.info.caps.button_count, 5);
        assert_eq!(again.info.battery.unwrap().percent, 76);
    }

    #[test]
    fn unknown_driver_is_ignored() {
        assert!(parse("[[profiles]]\nname = \"c\"\ncache_driver = other\n").is_none());
    }

    #[test]
    fn dongle_model_cache_round_trips_and_falls_back_to_gui_cache() {
        let dir = std::env::temp_dir().join(format!(
            "mousectl_dongle_cache_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        assert_eq!(load_dongle_model(&dir, 0x1D57, 0xFA60), None);

        // Falls back to gui-cache-1d57-fa60.toml when dongle-model-* is absent.
        let gui_cache = "[[profiles]]\nname = \"c\"\npolling_rate_hz = 1000\ndpi_stages = [800, 25000]\n\
                         default_dpi_index = 1\nrgb_mode = \"off\"\nrgb_color = \"#000000\"\n\
                         cache_driver = attackshark-v6\ncache_product = Attack Shark V6\n\
                         cache_vid = 7511\ncache_pid = 64096\n";
        std::fs::write(dir.join(file_name(0x1D57, 0xFA60)), gui_cache).unwrap();
        assert_eq!(load_dongle_model(&dir, 0x1D57, 0xFA60), Some(OemModel::V6));

        // Explicit dongle-model file takes precedence and round-trips.
        save_dongle_model(&dir, 0x1D57, 0xFA60, OemModel::DeluxM800Mini2);
        assert_eq!(
            load_dongle_model(&dir, 0x1D57, 0xFA60),
            Some(OemModel::DeluxM800Mini2)
        );

        // Invalid dongle-model falls back to gui-cache; removing gui-cache yields None.
        std::fs::write(dir.join(dongle_model_file(0x1D57, 0xFA60)), "driver = \"unknown\"\n")
            .unwrap();
        assert_eq!(load_dongle_model(&dir, 0x1D57, 0xFA60), Some(OemModel::V6));
        std::fs::remove_file(dir.join(file_name(0x1D57, 0xFA60))).unwrap();
        assert_eq!(load_dongle_model(&dir, 0x1D57, 0xFA60), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
