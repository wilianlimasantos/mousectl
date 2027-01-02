//! `--restore-last`: reapply the last saved profile right after a USB (re)plug, and optionally keep
//! a lightweight guard alive that re-asserts the RAM-only 3-Zone overlay (`0x8081`).
//!
//! Why a guard: the 3-Zone colours live only in the mouse's volatile RAM. Anything that resets the
//! MCU or reloads the active profile (USB port reset / system resume, a GUI "back to Onboard", a
//! DPI/profile reload) makes the firmware fall back to the NV EEPROM colour (the "fallback" Fixed
//! colour) with no udev event at all, i.e. the RGB "changes by itself". The guard notices that
//! (`0x8071` SW-control flag back to 0) within ~1 s and puts the zones back.

use crate::driver::hidpp::profile::three_zone_primary_color;
use crate::driver::{
    self, DeviceInfo, GuardAction, LightingEffect, MouseDriver, OnboardProfileConfig, RgbColor,
};
use crate::error::Result;
use crate::{hwlock, profiles};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Overall budget for the mouse to answer after plug-in (firmware boot + hidraw enumeration).
const RESTORE_DEADLINE: Duration = Duration::from_secs(20);
/// Delay between attempts while the device is not ready yet.
const RESTORE_RETRY_DELAY: Duration = Duration::from_millis(100);
/// Short per-request timeout while restoring (default is 3 s, which made a not-yet-booted mouse cost
/// seconds per retry).
const RESTORE_REQUEST_TIMEOUT_MS: u64 = 600;

const GUARD_TICK: Duration = Duration::from_secs(1);
const GUARD_RESEND_EVERY: Duration = Duration::from_secs(10);
const GUARD_REOPEN_GIVE_UP: Duration = Duration::from_secs(30);
const GUARD_PID_FILE: &str = "/tmp/mousectl-guard.pid";

pub struct RestoreOptions {
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub profile_file: Option<PathBuf>,
    /// Stay alive after restoring a 3-Zone profile and keep it applied.
    pub guard: bool,
    /// Also rewrite the `0x8071` NV EEPROM + reload the active profile (slow, flickers, wears EEPROM).
    pub resync_nv: bool,
}

pub fn flash_matches_config(info: &DeviceInfo, config: &OnboardProfileConfig) -> bool {
    let Some(active_sec) = info.active_profile_sector else {
        return false;
    };
    if active_sec >= 0x0100 {
        return false;
    }
    if let Some(target_sec) = config.target_sector {
        if active_sec != target_sec {
            return false;
        }
    }
    if info.polling_rate_hz != Some(config.polling_rate_hz) {
        return false;
    }
    if info.dpi_stages != config.dpi_stages {
        return false;
    }
    if info.default_dpi_index != Some(config.default_dpi_index) {
        return false;
    }
    if info.dpi_shift_index != Some(config.dpi_shift_index) {
        return false;
    }
    if info.caps.supports_free_rgb_color() {
        let expected_flash_lighting = match config.lighting {
            LightingEffect::ThreeZone {
                left,
                center,
                right,
            } => LightingEffect::Fixed {
                color: three_zone_primary_color(left, center, right),
            },
            other => other,
        };
        if info.lighting_effect != Some(expected_flash_lighting) {
            return false;
        }
        if info.idle_lighting != config.idle_lighting {
            return false;
        }
    }
    if let Some(btns) = &config.buttons {
        if &info.buttons != btns {
            return false;
        }
    }
    if let Some(g_btns) = &config.g_shift_buttons {
        if &info.g_shift_buttons != g_btns {
            return false;
        }
    }
    true
}

fn restore_once(
    opts: &RestoreOptions,
    path: &Path,
    config: &OnboardProfileConfig,
) -> Result<()> {
    let mut mouse = driver::open_mouse(opts.vid, opts.pid)?;
    // The saved profile is a Logitech snapshot; never push it to another vendor's device.
    if !crate::driver::logitech_hidpp::is_logitech_driver(mouse.driver_name()) {
        return Err(crate::error::MouseError::DeviceNotFound);
    }
    mouse.set_request_timeout(RESTORE_REQUEST_TIMEOUT_MS);
    let info = mouse.info()?;
    if flash_matches_config(&info, config) {
        mouse.restore_runtime(config.lighting, config.idle_lighting, opts.resync_nv)?;
        eprintln!(
            "[mousectl][restore] Flash já sincronizada com '{}'; runtime RGB restaurado.",
            path.display()
        );
        println!(
            "Restored runtime RGB from '{}' (Flash already up to date).",
            path.display()
        );
    } else {
        mouse.set_request_timeout(3000);
        mouse.apply_onboard_profile(config)?;
        eprintln!(
            "[mousectl][restore] Perfil '{}' gravado na Flash e aplicado.",
            path.display()
        );
        println!("Restored full profile from '{}'.", path.display());
    }
    Ok(())
}

pub fn restore_last_profile(opts: RestoreOptions) -> Result<()> {
    let (path, config) = profiles::load_last_profile(opts.profile_file.as_deref())?;
    // Guard even for native-effect profiles: a later GUI/CLI switch to 3-Zone is picked up from
    // last_profile.toml, and the idle guard costs no HID traffic.
    let wants_guard = opts.guard;

    // Become the single guard instance *before* restoring, so an older guard (previous plug-in,
    // duplicated udev event) steps aside instead of fighting this run.
    let owns_guard = wants_guard && claim_guard_ownership();

    let started = Instant::now();
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match restore_once(&opts, &path, &config) {
            Ok(()) => {
                eprintln!(
                    "[mousectl][restore] concluído em {} ms (tentativa {attempt}).",
                    started.elapsed().as_millis()
                );
                break;
            }
            Err(e) => {
                if started.elapsed() >= RESTORE_DEADLINE {
                    return Err(e);
                }
                if attempt <= 3 || attempt % 10 == 0 {
                    eprintln!(
                        "[mousectl][restore] tentativa {attempt} falhou ({e}); mouse ainda iniciando, nova tentativa em {} ms...",
                        RESTORE_RETRY_DELAY.as_millis()
                    );
                }
                std::thread::sleep(RESTORE_RETRY_DELAY);
            }
        }
    }

    if owns_guard {
        guard_loop(&opts, &path);
    }
    Ok(())
}

fn claim_guard_ownership() -> bool {
    let me = std::process::id().to_string();
    let _ = fs::remove_file(GUARD_PID_FILE);
    let created = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(GUARD_PID_FILE)
        .and_then(|mut f| {
            use std::io::Write;
            f.write_all(me.as_bytes())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(fs::Permissions::from_mode(0o644));
            }
            Ok(())
        });
    created.is_ok()
}

fn still_guard_owner() -> bool {
    match fs::read_to_string(GUARD_PID_FILE) {
        Ok(s) => s.trim() == std::process::id().to_string(),
        Err(_) => true,
    }
}

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn zones_of(config: &OnboardProfileConfig) -> Option<[RgbColor; 3]> {
    match config.lighting {
        LightingEffect::ThreeZone {
            left,
            center,
            right,
        } => Some([left, center, right]),
        _ => None,
    }
}

/// Stay alive while the mouse is plugged in. Costs one HID++ read pair per second while a 3-Zone
/// profile is saved and no traffic at all otherwise. Exits when the mouse has been gone for
/// `GUARD_REOPEN_GIVE_UP`, or when a newer instance (next plug-in) takes ownership.
fn guard_loop(opts: &RestoreOptions, path: &Path) {
    eprintln!("[mousectl][guard] ativo (pid {}).", std::process::id());
    let mut config = match profiles::load_last_profile(Some(path)) {
        Ok((_, c)) => c,
        Err(_) => return,
    };
    let mut last_mtime = mtime(path);
    let mut mouse: Option<Box<dyn MouseDriver>> = None;
    let mut gone_since: Option<Instant> = None;
    let mut consecutive_errors = 0u32;
    let mut last_resend = Instant::now();
    let mut last_presence_check = Instant::now();

    loop {
        std::thread::sleep(GUARD_TICK);
        if !still_guard_owner() {
            eprintln!("[mousectl][guard] instância mais nova assumiu; encerrando.");
            return;
        }

        let now_mtime = mtime(path);
        if now_mtime != last_mtime {
            last_mtime = now_mtime;
            if let Ok((_, c)) = profiles::load_last_profile(Some(path)) {
                eprintln!("[mousectl][guard] perfil salvo mudou; recarregado.");
                config = c;
                last_resend = Instant::now() - GUARD_RESEND_EVERY; // re-send promptly
            }
        }

        let Some(zones) = zones_of(&config) else {
            // Native effect: the firmware runs it from EEPROM. Nothing to guard; only watch for unplug.
            mouse = None;
            if last_presence_check.elapsed() >= Duration::from_secs(5) {
                last_presence_check = Instant::now();
                let present = driver::detect_mice().map(|m| !m.is_empty()).unwrap_or(true);
                if present {
                    gone_since = None;
                } else if gone_since.get_or_insert_with(Instant::now).elapsed()
                    >= GUARD_REOPEN_GIVE_UP
                {
                    return;
                }
            }
            continue;
        };

        if mouse.is_none() {
            match driver::open_mouse_unlocked(opts.vid, opts.pid) {
                Ok(mut m) => {
                    m.set_request_timeout(800);
                    mouse = Some(m);
                    gone_since = None;
                    consecutive_errors = 0;
                }
                Err(_) => {
                    if gone_since.get_or_insert_with(Instant::now).elapsed()
                        >= GUARD_REOPEN_GIVE_UP
                    {
                        eprintln!("[mousectl][guard] mouse ausente; encerrando.");
                        return;
                    }
                    continue;
                }
            }
        }

        // Never interleave with a GUI/CLI write session.
        let Some(_lock) = hwlock::try_acquire() else {
            continue;
        };
        let force = last_resend.elapsed() >= GUARD_RESEND_EVERY;
        let Some(m) = mouse.as_mut() else { continue };
        match m.guard_tick(zones, force) {
            Ok(action) => {
                consecutive_errors = 0;
                match action {
                    GuardAction::Reasserted => {
                        last_resend = Instant::now();
                        eprintln!(
                            "[mousectl][guard] firmware havia descartado as 3 Zonas; reaplicadas."
                        );
                    }
                    GuardAction::Resent => last_resend = Instant::now(),
                    GuardAction::Idle | GuardAction::Skipped => {}
                }
            }
            Err(e) => {
                consecutive_errors += 1;
                if consecutive_errors >= 3 {
                    eprintln!("[mousectl][guard] erro repetido ({e}); reabrindo dispositivo.");
                    mouse = None;
                    gone_since.get_or_insert_with(Instant::now);
                }
            }
        }
    }
}
