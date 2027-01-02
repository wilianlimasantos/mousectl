mod cache;
mod driver;
mod error;
mod gui;
mod profiles;
mod restore;
mod ui;
mod hwlock;
mod worker;

use clap::{Parser, Subcommand, ValueEnum};
use driver::attack_shark_x11_buttons::{self as x11_buttons, ButtonMap, Playback, Repeat};
use driver::hidpp::profile::three_zone_primary_color;
use driver::{LightingEffect, NativeLighting, OnboardProfileConfig, PowerSettings, RgbColor};
use error::{MouseError, Result};
use std::path::PathBuf;
use std::process::ExitCode;

const UDEV_RULES: &str = include_str!("../data/70-mousectl.rules");

#[derive(Parser)]
#[command(
    name = "mousectl",
    version,
    about = "Modular Linux CLI & GUI for gaming mice onboard memory (Logitech G203 HID++ 2.0, Fantech Phantom II VX6, Attack Shark X11; experimental: Attack Shark X6/V6, Delux M800 Mini/1/2, Logitech HERO/LIGHTSPEED)"
)]
struct Cli {
    /// Select which connected mouse to talk to: `vid:pid` (e.g. 30fa:1040), a driver alias
    /// (`g203`, `vx6`, `x11`, `x6`, `v6`, `m800`, `m800-1`, `m800-2`) or `#N` (N-th entry of `mousectl list`). Default: first supported mouse.
    #[arg(long, global = true, value_name = "SELECTOR")]
    device: Option<String>,

    /// Filter by USB Vendor ID (hex, e.g. 046d)
    #[arg(long, global = true, value_parser = parse_hex_u16)]
    vid: Option<u16>,

    /// Filter by USB Product ID (hex, e.g. c092 or c084)
    #[arg(long, global = true, value_parser = parse_hex_u16)]
    pid: Option<u16>,

    /// Reapply the last saved profile (including 3-Zone RGB via 0x8081) to the connected mouse
    #[arg(long)]
    restore_last: bool,

    /// With --restore-last: stay alive while the mouse is plugged in and keep the 3-Zone overlay
    /// (RAM-only on the mouse) applied, re-asserting it if the firmware drops it (resume, MCU reset)
    #[arg(long, requires = "restore_last")]
    guard: bool,

    /// With --restore-last: also rewrite the 0x8071 NV EEPROM and reload the active profile (slow)
    #[arg(long, requires = "restore_last")]
    resync_nv: bool,

    /// Explicit path to last_profile.toml (optional, useful when called by udev/systemd)
    #[arg(long)]
    profile_file: Option<PathBuf>,

    /// Subcommand to execute in CLI mode (omit to launch the native GUI)
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
}

#[derive(Subcommand)]
enum Commands {
    /// List detected supported gaming mice and their HID interfaces
    List,

    /// Read live status, HID++ features, and active onboard profile from the mouse
    Info,

    /// Configure DPI (single active value or full onboard stage table)
    Dpi {
        /// Single DPI value to set (200..=8000 on G203)
        value: Option<u16>,

        /// Target onboard DPI stage slot (0-based); defaults to active slot
        #[arg(long)]
        slot: Option<u8>,

        /// Replace all onboard DPI stages (comma-separated; G203 1..=5, X11 1..=8 values, e.g. 400,800,1600,3200)
        #[arg(long, value_delimiter = ',')]
        stages: Option<Vec<u16>>,

        /// Default stage index (0-based) when using --stages
        #[arg(long, default_value_t = 0)]
        default_slot: u8,

        /// Apply DPI temporarily via 0x2201 without writing to onboard flash memory
        #[arg(long)]
        no_persist: bool,
    },

    /// Configure USB polling rate (Hz) directly in onboard memory
    Rate {
        /// Polling rate in Hz (125..=1000, or up to 8000 on Delux M800 Mini / Mini 2 via 4K/8K dongle)
        hz: u16,
    },

    /// Configure RGB lighting effect directly in onboard memory (or live with --no-persist)
    Rgb {
        #[command(subcommand)]
        effect: RgbCommand,

        /// Apply effect temporarily via 0x8070/0x8071 without writing to onboard flash memory
        #[arg(long, global = true)]
        no_persist: bool,
    },

    /// Sleep timers and button debounce (Attack Shark / Delux OEM)
    Power {
        /// Sleep time in minutes (0.5..=30, steps of 0.5)
        #[arg(long)]
        sleep: Option<f32>,
        /// Deep sleep time in minutes (1..=60)
        #[arg(long)]
        deep_sleep: Option<u8>,
        /// Button debounce in milliseconds (4..=50 even on Attack Shark, 1..=50 on Delux M800)
        #[arg(long)]
        debounce: Option<u8>,
    },

    /// Sensor switches (Attack Shark / Delux OEM)
    Sensor {
        /// Straighten nearly straight movements
        #[arg(long)]
        angle_snap: Option<Switch>,
        /// Smooth sensor jitter
        #[arg(long)]
        ripple: Option<Switch>,
        /// Lift-off distance: on = 2 mm (high), off = 1 mm (low) (Delux M800 Mini / Mini 2)
        #[arg(long)]
        lod: Option<Switch>,
    },

    /// Restore the vendor app's defaults: DPI, lighting, timers, polling and buttons (X11)
    Reset {
        /// Confirm that the current settings may be overwritten
        #[arg(long)]
        yes: bool,
    },

    /// Button mapping and macros (Attack Shark X11)
    Buttons {
        #[command(subcommand)]
        action: ButtonsCommand,
    },

    /// Battery level (Attack Shark X11)
    Battery {
        /// How long to wait for the mouse to report it, in seconds
        #[arg(long, default_value_t = 15)]
        timeout: u64,
    },

    /// Switch between onboard memory mode and host software mode
    Mode {
        #[arg(value_enum)]
        mode: ModeArg,
    },

    /// Print udev rules (70-mousectl.rules) for running without sudo
    UdevRules,
}

#[derive(Subcommand)]
enum ButtonsCommand {
    /// Show the cached mapping (the mouse itself cannot be read)
    List,
    /// Map one button, e.g. `buttons set back key:ctrl+C`
    Set {
        /// left, right, middle, back, forward, dpi, scroll_up, scroll_down
        button: String,
        /// disabled, mouse:<btn>, key:<combo>, media:<name>, special:<name>, x11:<name>,
        /// or macro:<steps> such as `macro:kd:a;wait:50;ku:a`
        action: String,
        /// Macros only: times, until-key or while-held
        #[arg(long, default_value = "times")]
        repeat: String,
        /// Macros only: how many times to play with `--repeat times`
        #[arg(long, default_value_t = 1)]
        times: u8,
    },
    /// Restore the factory mapping
    Reset,
}

#[derive(Subcommand)]
enum RgbCommand {
    /// Turn RGB LEDs off
    Off,
    /// Solid static color
    Fixed {
        /// Hex RGB color (e.g. ff00aa or #00ffff)
        color: String,
    },
    /// Breathing/pulsing single color
    Breathing {
        /// Hex RGB color (e.g. 00ff88)
        color: String,
        /// Cycle period in milliseconds (default 5000)
        #[arg(long, default_value_t = 5000)]
        period: u16,
        /// Brightness percentage 0..=100 (default 100)
        #[arg(long, default_value_t = 100)]
        brightness: u8,
    },
    /// Smooth color spectrum cycling
    Cycle {
        /// Cycle period in milliseconds (default 5000)
        #[arg(long, default_value_t = 5000)]
        period: u16,
        /// Brightness percentage 0..=100 (default 100)
        #[arg(long, default_value_t = 100)]
        brightness: u8,
    },
    /// Multi-zone RGB color wave (G203 LIGHTSYNC)
    Wave {
        /// Wave period in milliseconds (default 5000)
        #[arg(long, default_value_t = 5000)]
        period: u16,
        /// Brightness percentage 0..=100 (default 100)
        #[arg(long, default_value_t = 100)]
        brightness: u8,
        /// Wave direction (1=horizontal, 2=vertical, 3=center-out, 6=rev-horizontal)
        #[arg(long, default_value_t = 1)]
        direction: u8,
    },
    /// Vendor-native, mode-based lighting (VX6, X11): mode, speed, brightness
    Native {
        /// Mode: off, dpi-breath, cycle-breath, steady, flowing-water, single-water, comet, neon,
        /// ambilight, flicker, star-trek, water, enraptured, button-response (or its number).
        /// X11: off, static, breathing, neon, color-breathing, static-dpi, breathing-dpi
        #[arg(long)]
        mode: Option<String>,
        /// Effect speed: VX6 0..=6 (raw value), X11 1..=5
        #[arg(long)]
        speed: Option<u8>,
        /// Brightness: VX6 0..=7, X11 1..=8 (static modes only)
        #[arg(long)]
        brightness: Option<u8>,
        /// 7-colour cycle mask 1..=127 (bit i enables palette colour i)
        #[arg(long)]
        color_mask: Option<u8>,
    },
    /// 3 independent RGB zones (Left, Center, Right) via 0x8081 + primary color Flash fallback
    ThreeZone {
        /// Left zone hex RGB color (e.g. 00c8ff)
        left: String,
        /// Center/primary zone hex RGB color (e.g. ffffff)
        center: String,
        /// Right zone hex RGB color (e.g. ff3b00)
        right: String,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Onboard,
    Host,
}

fn parse_hex_u16(s: &str) -> std::result::Result<u16, String> {
    let clean = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    u16::from_str_radix(clean, 16).map_err(|e| format!("Invalid hex value '{s}': {e}"))
}

fn snapshot_last_profile(
    mouse: &mut Box<dyn driver::MouseDriver>,
    override_lighting: Option<LightingEffect>,
) {
    // `last_profile.toml` is the Logitech 0x8100/0x8081 restore snapshot; never overwrite it with
    // another vendor's device.
    if !driver::logitech_hidpp::is_logitech_driver(mouse.driver_name()) {
        return;
    }
    let Ok(info) = mouse.info() else {
        return;
    };
    let lighting = override_lighting.unwrap_or_else(|| {
        // Preserve saved ThreeZone palette if CLI modified DPI/rate and Flash fallback matches it.
        if let Some(LightingEffect::Fixed { color: flash_col }) = info.lighting_effect {
            if let Ok((_, prev)) = profiles::load_last_profile(None) {
                if let LightingEffect::ThreeZone {
                    left,
                    center,
                    right,
                } = prev.lighting
                {
                    if three_zone_primary_color(left, center, right) == flash_col {
                        return prev.lighting;
                    }
                }
            }
        }
        info.lighting_effect.unwrap_or(LightingEffect::Off)
    });
    let stages = if info.dpi_stages.is_empty() {
        vec![800]
    } else {
        info.dpi_stages
    };
    let config = OnboardProfileConfig {
        target_sector: info.active_profile_sector.filter(|&s| s < 0x0100),
        dpi_stages: stages,
        default_dpi_index: info.default_dpi_index.unwrap_or(0),
        dpi_shift_index: info.dpi_shift_index.unwrap_or(0),
        polling_rate_hz: info.polling_rate_hz.unwrap_or(1000),
        lighting,
        idle_lighting: info.idle_lighting,
        buttons: Some(info.buttons),
        g_shift_buttons: Some(info.g_shift_buttons),
    };
    if let Err(e) = profiles::save_last_profile(&config) {
        eprintln!("[mousectl][warn] falha ao salvar last_profile.toml: {e}");
    }
}

fn run(mut cli: Cli) -> Result<()> {
    if let Some(sel) = cli.device.clone() {
        let (vid, pid) = driver::resolve_device_selector(&sel)?;
        cli.vid = Some(vid);
        cli.pid = Some(pid);
    }
    if cli.restore_last {
        return restore::restore_last_profile(restore::RestoreOptions {
            vid: cli.vid,
            pid: cli.pid,
            profile_file: cli.profile_file,
            guard: cli.guard,
            resync_nv: cli.resync_nv,
        });
    }
    let Some(command) = cli.command else {
        return gui::run_gui(cli.vid, cli.pid);
    };
    match command {
        Commands::UdevRules => {
            print!("{UDEV_RULES}");
            Ok(())
        }
        Commands::List => {
            let mice = driver::detect_mice()?;
            if mice.is_empty() {
                println!("No supported mice detected.");
                return Ok(());
            }
            for m in mice {
                println!(
                    "[{}] {} (VID={:#06x}, PID={:#06x}, UsagePage={:#06x}, IF={}, path={})",
                    m.driver_name,
                    m.product_string,
                    m.vendor_id,
                    m.product_id,
                    m.usage_page,
                    m.interface_number,
                    m.path
                );
                if driver::access_denied(&m.path) {
                    let error = MouseError::PermissionDenied { path: m.path };
                    eprintln!("warning: {error}");
                }
            }
            Ok(())
        }
        Commands::Info => {
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            let info = mouse.info()?;
            println!("Driver:         {}", info.driver);
            println!("Product:        {}", info.product_name);
            println!("USB ID:         {:04x}:{:04x}", info.vendor_id, info.product_id);
            if let Some(serial) = &info.serial {
                println!("Serial:         {serial}");
            }
            println!("HID Path:       {}", info.hid_path);
            if let Some(ob) = info.onboard_mode {
                println!("Memory Mode:    {}", if ob { "Onboard" } else { "Host" });
            }
            if let Some(sec) = info.active_profile_sector {
                let kind = if sec >= 0x0100 { "OOB ROM" } else { "Flash" };
                println!("Active Sector:  {sec:#06x} ({kind})");
            }
            if let Some(hz) = info.polling_rate_hz {
                println!("Polling Rate:   {hz} Hz");
            }
            if let Some(dpi) = info.current_dpi {
                println!("Current DPI:    {dpi}");
            }
            if !info.dpi_stages.is_empty() {
                let def = info.default_dpi_index.unwrap_or(0);
                let shift = info.dpi_shift_index.unwrap_or(0);
                println!(
                    "DPI Stages:     {:?} (default slot #{def}, DPI Shift slot #{shift})",
                    info.dpi_stages
                );
            }
            if !info.buttons.is_empty() {
                println!("Buttons:");
                let labels = ["Left", "Right", "Middle", "Back", "Forward", "DPI Cycle"];
                for (i, b) in info.buttons.iter().enumerate() {
                    let lbl = labels.get(i).copied().unwrap_or("Button");
                    println!("  [{}] {:9}: {}", i + 1, lbl, b.summary());
                }
            }
            if let Some(rgb) = &info.lighting_summary {
                println!("RGB Lighting:   {rgb}");
            }
            if let Some(b) = info.battery {
                let state = if b.charging { " (charging)" } else { "" };
                println!("Battery:        {}%{state}", b.percent);
            }
            if !info.extra_details.is_empty() {
                println!("Details:");
                for (k, v) in &info.extra_details {
                    println!("  {k}: {v}");
                }
            }
            Ok(())
        }
        Commands::Dpi {
            value,
            slot,
            stages,
            default_slot,
            no_persist,
        } => {
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            if let Some(stage_list) = stages {
                mouse.set_dpi_stages(&stage_list, default_slot)?;
                snapshot_last_profile(&mut mouse, None);
                println!(
                    "Saved onboard DPI stages {:?} (default slot #{default_slot}).",
                    stage_list
                );
                Ok(())
            } else if let Some(dpi) = value {
                mouse.set_dpi(dpi, slot, !no_persist)?;
                if no_persist {
                    println!("Applied live DPI = {dpi} (not persisted to flash).");
                } else {
                    snapshot_last_profile(&mut mouse, None);
                    println!("Saved DPI = {dpi} to onboard memory.");
                }
                Ok(())
            } else {
                Err(MouseError::InvalidArgument(
                    "Provide either a DPI value (e.g. `mousectl dpi 800`) or `--stages 400,800,1600`"
                        .into(),
                ))
            }
        }
        Commands::Rate { hz } => {
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            mouse.set_polling_rate(hz)?;
            snapshot_last_profile(&mut mouse, None);
            println!("Saved polling rate = {hz} Hz to onboard memory.");
            Ok(())
        }
        Commands::Rgb { effect, no_persist } => {
            if let RgbCommand::Native {
                mode,
                speed,
                brightness,
                color_mask,
            } = effect
            {
                let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
                mouse.set_native_lighting(&NativeLighting {
                    mode,
                    speed,
                    brightness,
                    color_mask,
                })?;
                println!("Saved native lighting settings to the mouse's onboard memory.");
                return Ok(());
            }
            let parsed = match effect {
                RgbCommand::Native { .. } => unreachable!("handled above"),
                RgbCommand::Off => LightingEffect::Off,
                RgbCommand::Fixed { color } => LightingEffect::Fixed {
                    color: RgbColor::from_hex(&color)?,
                },
                RgbCommand::Breathing {
                    color,
                    period,
                    brightness,
                } => LightingEffect::Breathing {
                    color: RgbColor::from_hex(&color)?,
                    period_ms: period,
                    brightness,
                },
                RgbCommand::Cycle { period, brightness } => LightingEffect::Cycle {
                    period_ms: period,
                    brightness,
                },
                RgbCommand::Wave {
                    period,
                    brightness,
                    direction,
                } => LightingEffect::ColorWave {
                    period_ms: period,
                    brightness,
                    direction,
                },
                RgbCommand::ThreeZone {
                    left,
                    center,
                    right,
                } => LightingEffect::ThreeZone {
                    left: RgbColor::from_hex(&left)?,
                    center: RgbColor::from_hex(&center)?,
                    right: RgbColor::from_hex(&right)?,
                },
            };
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            mouse.set_lighting(parsed, !no_persist)?;
            if no_persist {
                println!("Applied live RGB effect: {parsed:?} (not persisted).");
            } else {
                snapshot_last_profile(&mut mouse, Some(parsed));
                println!("Saved RGB effect to onboard memory: {parsed:?}.");
            }
            Ok(())
        }
        Commands::Power {
            sleep,
            deep_sleep,
            debounce,
        } => {
            if sleep.is_none() && deep_sleep.is_none() && debounce.is_none() {
                return Err(MouseError::InvalidArgument(
                    "give at least one of --sleep, --deep-sleep, --debounce".into(),
                ));
            }
            let sleep_half_minutes = match sleep {
                Some(min) if (0.5..=30.0).contains(&min) && (min * 2.0).fract() == 0.0 => {
                    Some((min * 2.0) as u8)
                }
                Some(min) => {
                    return Err(MouseError::InvalidArgument(format!(
                        "--sleep must be 0.5..=30 in steps of 0.5, got {min}"
                    )))
                }
                None => None,
            };
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            mouse.set_power(&PowerSettings {
                sleep_half_minutes,
                deep_sleep_minutes: deep_sleep,
                debounce_ms: debounce,
                ..Default::default()
            })?;
            println!("Saved power settings to the mouse.");
            Ok(())
        }
        Commands::Sensor {
            angle_snap,
            ripple,
            lod,
        } => {
            if angle_snap.is_none() && ripple.is_none() && lod.is_none() {
                return Err(MouseError::InvalidArgument(
                    "give at least one of --angle-snap, --ripple, --lod".into(),
                ));
            }
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            mouse.set_power(&PowerSettings {
                angle_snap: angle_snap.map(|s| matches!(s, Switch::On)),
                ripple_control: ripple.map(|s| matches!(s, Switch::On)),
                lod_high: lod.map(|s| matches!(s, Switch::On)),
                ..Default::default()
            })?;
            println!("Saved sensor settings to the mouse.");
            Ok(())
        }
        Commands::Reset { yes } => {
            if !yes {
                return Err(MouseError::InvalidArgument(
                    "this overwrites every setting in the mouse; repeat with --yes".into(),
                ));
            }
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            mouse.factory_reset()?;
            println!("Restored the vendor defaults.");
            Ok(())
        }
        Commands::Buttons { action } => run_buttons(cli.vid, cli.pid, action),
        Commands::Battery { timeout } => {
            let wait = std::time::Duration::from_secs(timeout.min(600));
            match driver::read_battery(cli.vid, cli.pid, wait)? {
                Some(b) => {
                    let state = if b.charging { " (charging)" } else { "" };
                    println!("Battery: {}%{state}", b.percent);
                    Ok(())
                }
                None => Err(MouseError::Protocol(
                    "no battery report received (move the mouse and retry)".into(),
                )),
            }
        }
        Commands::Mode { mode } => {
            let mut mouse = driver::open_mouse(cli.vid, cli.pid)?;
            let onboard = matches!(mode, ModeArg::Onboard);
            mouse.set_onboard_mode(onboard)?;
            println!(
                "Switched mouse to {} mode.",
                if onboard { "Onboard Memory" } else { "Host Software" }
            );
            Ok(())
        }
    }
}

fn run_buttons(vid: Option<u16>, pid: Option<u16>, action: ButtonsCommand) -> Result<()> {
    let path = ButtonMap::cache_path();
    let mut mouse = driver::open_mouse(vid, pid);
    let read = match &mut mouse {
        Ok(m) => m.read_button_map(),
        Err(_) => Ok(None),
    };
    let mut map = match read {
        Ok(Some(map)) => map,
        other => {
            if let Err(e) = other {
                eprintln!("note: could not read the buttons ({e}); using the local cache.");
            }
            ButtonMap::load(&path)?.unwrap_or_else(ButtonMap::factory)
        }
    };
    match action {
        ButtonsCommand::List => {
            print!("{}", map.to_toml());
            return Ok(());
        }
        ButtonsCommand::Set {
            button,
            action,
            repeat,
            times,
        } => {
            let i = x11_buttons::button_index(&button)?;
            map.actions[i] = x11_buttons::parse_action(&action)?;
            map.playback[i] = Playback {
                repeat: Repeat::from_name(&repeat).ok_or_else(|| {
                    MouseError::InvalidArgument(
                        "--repeat must be times, until-key (toggle) or while-held".into(),
                    )
                })?,
                loops: times,
            };
        }
        ButtonsCommand::Reset => map = ButtonMap::factory(),
    }
    map.validate()?;
    mouse?.set_button_map(&map)?;
    println!("Button map sent and saved to {}.", path.display());
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
