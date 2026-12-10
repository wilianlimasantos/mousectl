mod driver;
mod error;
mod gui;
mod profiles;
mod restore;
mod ui;
mod hwlock;

use clap::{Parser, Subcommand, ValueEnum};
use driver::hidpp::profile::three_zone_primary_color;
use driver::{LightingEffect, NativeLighting, OnboardProfileConfig, RgbColor};
use error::{MouseError, Result};
use std::path::PathBuf;
use std::process::ExitCode;

const UDEV_RULES: &str = include_str!("../data/99-mousectl.rules");

#[derive(Parser)]
#[command(
    name = "mousectl",
    version,
    about = "Modular Linux CLI & GUI for gaming mice onboard memory (Logitech G203 HID++ 2.0, Fantech Phantom II VX6)"
)]
struct Cli {
    /// Select which connected mouse to talk to: `vid:pid` (e.g. 30fa:1040), a driver alias
    /// (`g203`, `vx6`) or `#N` (N-th entry of `mousectl list`). Default: first supported mouse.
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

        /// Target onboard DPI stage slot (0..=4); defaults to active slot
        #[arg(long)]
        slot: Option<u8>,

        /// Replace all onboard DPI stages (comma-separated, 1..=5 values, e.g. 400,800,1600,3200)
        #[arg(long, value_delimiter = ',')]
        stages: Option<Vec<u16>>,

        /// Default stage index (0..=4) when using --stages
        #[arg(long, default_value_t = 0)]
        default_slot: u8,

        /// Apply DPI temporarily via 0x2201 without writing to onboard flash memory
        #[arg(long)]
        no_persist: bool,
    },

    /// Configure USB polling rate (Hz) directly in onboard memory
    Rate {
        /// Polling rate in Hz (125, 250, 500, 1000)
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

    /// Switch between onboard memory mode and host software mode
    Mode {
        #[arg(value_enum)]
        mode: ModeArg,
    },

    /// Print udev rules (99-mousectl.rules) for running without sudo
    UdevRules,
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
    /// Vendor-native, mode-based lighting (Fantech Phantom II VX6): mode, speed, brightness
    Native {
        /// Mode: off, dpi-breath, cycle-breath, steady, flowing-water, single-water, comet, neon,
        /// ambilight, flicker, star-trek, water, enraptured, button-response (or its number)
        #[arg(long)]
        mode: Option<String>,
        /// Effect speed 0..=6 (raw hardware value; 7 is the reserved "off" value)
        #[arg(long)]
        speed: Option<u8>,
        /// Brightness 0..=7 (7 = brightest)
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
    if mouse.driver_name() != "logitech-g203" {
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
