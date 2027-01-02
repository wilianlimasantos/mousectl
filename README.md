<div align="center">

# 🖱️ mousectl

**A native Linux GUI + CLI to configure the *onboard memory* of gaming mice — no cloud, no Windows, no background bloat.**

[🇧🇷 Leia em Português (README.pt-BR.md)](README.pt-BR.md)

[![Release v1.1.1](https://img.shields.io/badge/release-v1.1.1-blue?logo=github)](https://github.com/wilianlimasantos/mousectl/releases/tag/v1.1.1)
![Rust](https://img.shields.io/badge/Rust-stable-orange?logo=rust&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-udev%20%2B%20hidraw-FCC624?logo=linux&logoColor=black)
![HID++ 2.0](https://img.shields.io/badge/protocol-HID%2B%2B%202.0-00B8FC)
![Logitech G203 LIGHTSYNC](https://img.shields.io/badge/Logitech-G203%20LIGHTSYNC-00C8FF?logo=logitech&logoColor=white)
![Fantech Phantom II VX6](https://img.shields.io/badge/Fantech-Phantom%20II%20VX6-E4002B)
![Attack Shark X11](https://img.shields.io/badge/Attack%20Shark-X11%20%2F%20OEM%201D57-FF8C00)
![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)

</div>

---

## 📚 Contents

[Overview](#-overview) · [Supported mice](#-supported-mice) · [Features](#-features) · [GUI](#-graphical-interface) · [Dual-memory RGB architecture](#-lightsync-rgb--dual-memory-architecture) · [Installation](#-installation) · [Usage](#-usage) · [Architecture](#-architecture) · [How restore works](#-how-restore-works-udev--guard) · [Troubleshooting](#-troubleshooting) · [Roadmap](#-roadmap) · [Disclaimer](#-disclaimer--license)

## ✨ Overview

> 🆕 **Release [v1.1.1](https://github.com/wilianlimasantos/mousectl/releases/tag/v1.1.1):** automated `linux-x86_64` release packaging via GitHub Actions, expanded **Logitech HID++ 2.0** (wired HERO & LIGHTSPEED receivers), **OEM 1D57** (Attack Shark X6/V6) and **Delux M800** Mini/1/2 support, active probe + model cache for the shared `1d57:fa60` dongle, wildcard VID + Bluetooth `udev` rules, and the optional **BLE** GATT base (`0xFEE3`/`0xFEE4`, `feature = "ble"`).

`mousectl` talks directly to the mouse through `/dev/hidraw*` (HID++ 2.0 or the vendor's own protocol) and writes your settings into the
mouse's **own non-volatile memory**, so DPI, polling rate, button mapping and lighting keep working on any
computer — with or without `mousectl` running.

- 🖱️ **Multi-device**: Logitech (**G203 LIGHTSYNC** + **HID++ 2.0** wired HERO / LIGHTSPEED), Fantech **Phantom II VX6**, **Attack Shark X11 / X6 / V6** (OEM `1D57`) and **Delux M800** Mini / Mini 1 / Mini 2 behind one `MouseDriver` trait — picked automatically in the GUI sidebar, or with `--device` on the CLI.
- 🎛️ **GUI** (egui, X11 + Wayland) in the spirit of G HUB — Performance, Assignments, Lighting and Memory/Profiles tabs — with a **dedicated vector drawing of each mouse** and a live animated LED preview. *(UI labels are currently in Brazilian Portuguese.)*
- ⌨️ **Complete CLI** for scripting and headless use.
- 🔌 **Plug-and-restore**: a udev rule re-applies your last profile on every plug-in (≈ 0.2 s once the mouse answers).
- 🦀 Written in Rust; the only runtime dependency on the device side is the kernel's `hidraw`.

## 🖱️ Supported mice

| Mouse | USB ID | Protocol | Status |
|---|---|---|---|
| **Logitech G203 LIGHTSYNC** | `046d:c092` | HID++ 2.0 (`0x8100` flash, `0x8071` EEPROM, `0x8081` zones) | ✅ Tested (firmware `U173.02_B0008`, CachyOS + KDE Plasma) |
| **Logitech HID++ 2.0** (G102/G203 *Prodigy*, wired HERO, LIGHTSPEED receivers) | `046d:c084`, HERO `c083`…`c09d`, LIGHTSPEED `c539`…`c54d` | HID++ 2.0 (`0x8100`/`0x8070`/`0x8071`, receiver slots `1..=6`) | ⚠️ Wired in, **untested** beyond G203 LIGHTSYNC |
| **Fantech Phantom II VX6** | `30fa:1040` | "Instant" chip, HID Feature report ID 7 ([protocol notes](docs/FANTECH_VX6_PROTOCOL.md)) | ✅ Tested on hardware (LED off/effects verified by eye; DPI/buttons by read-back) |
| **Attack Shark X11** | `1d57:fa55` (cable), `1d57:fa60` (2.4 GHz) | OEM `1D57` HID feature reports ([protocol notes](docs/ATTACKSHARK_X11_PROTOCOL.md)) | 🧪 Experimental: partly verified over 2.4 GHz; cable writes untested |
| **Attack Shark X6 / V6 (OEM `1D57`)** | `1d57:fa61` (X6 cable), `1d57:2224` (V6 cable), `1d57:fa60` (2.4 GHz) | OEM `1D57` HID feature reports | 🧪 Experimental (implemented from vendor protocol) |
| **Delux M800** (Mini / Mini 1 / Mini 2) | `1d57:fa29`/`fa2a`/`fa2b` (cable), `1d57:fa60` (1K), `1d57:fa65` (4K/8K) | OEM `1D57` HID feature reports / 65-byte Output Report (`fa65`) | 🧪 Experimental (implemented from vendor protocol) |

- **Shared `1d57:fa60` dongle probe & cache:** X11, X6, V6 and Delux M800 Mini/1/2 share the `1d57:fa60` 2.4 GHz receiver. `mousectl` runs a read-only active probe (`0x03 <model_byte>` notification / `GetFeature` fallback) and caches the detected model in `~/.config/mousectl/dongle-model-1d57-fa60.toml` so future opens know which model is paired (override anytime with `--device x11|x6|v6|m800|m800-1|m800-2`).
- **Optional BLE GATT base (`feature = "ble"`):** `src/driver/oem_1d57/ble.rs` adds the Bluetooth LE GATT protocol layer (`0xFEE3` write / `0xFEE4` notify) for OEM `1D57` Bluetooth HOGP IDs (`045E:*`). It is opt-in at compile time (`cargo build --release --features ble`) and off by default.

Details for the [VX6](#-fantech-phantom-ii-vx6-30fa1040) and the [X11 & OEM 1D57](#-attack-shark-x11--oem-1d57-experimental) are in their own sections below.

## 🚀 Features

The table below describes the Logitech G203; the VX6 and X11 limits are in their own sections.

| Area | What you can do |
|---|---|
| **DPI** | Up to **5 stages** (200–8000 DPI), default stage, **DPI Shift** stage, live (`--no-persist`) or stored in the mouse |
| **Polling rate** | 125 / 250 / 500 / 1000 Hz, stored onboard |
| **Buttons** | Remap the 6 buttons: mouse buttons, keyboard shortcuts, media keys, special functions (e.g. DPI cycle) and **macros** |
| **G-Shift** | A second, independent button layer |
| **Onboard profiles** | Read/write profile slots in `0x8100` flash (up to 5 slots, bounded by what the device reports — the tested G203 exposes 1 writable profile) and switch between them |
| **RGB** | `Off`, `Fixed`, `Breathing`, `Cycle`, `ColorWave` stored in the mouse + **3 Zones** (left / center / right) + configurable idle (power-save) lighting |
| **Live preview** | ~30 FPS RGB preview in the GUI without touching flash |
| **Local library** | Named profiles in `~/.config/mousectl/profiles.toml`, import/export as `.toml` |
| **Restore** | `--restore-last` re-applies the last saved profile; `--guard` keeps 3-Zone alive |

## 🖼️ Graphical interface

`mousectl` (no arguments) opens the GUI. The sidebar starts with a **device card** (vendor badge, model, `VID:PID`, connection status);
with two or more mice connected it becomes a picker and switching is instant (USB is re-scanned every few seconds). Everything else adapts to the selected mouse
through its capabilities (`DriverCaps`): a control the hardware does not have is simply not shown.

- **Per-model vector artwork** (`src/ui/art.rs`): a dedicated, hand-drawn silhouette for each mouse — G203 with its U-shaped 3-zone LED strip and `G` logo, VX6 with side LED strips, hexagonal Fantech emblem and its more aggressive outline; the X11 has its own drawing too.
- **Live animated LED preview** (`src/ui/led_sim.rs`, ~60 FPS, no hardware access): the drawing renders the selected effect in real time — G203: Off / Fixed / Breathing / Cycle / ColorWave / 3 Zones; VX6: *Mute* and the native effects (Neon, Flicker, Star Trek, Water, Enraptured, …) honouring speed 0–6, brightness 0–7 and the colour mask. While the G203 *Pré-visualizar* (hardware preview) is active, the drawing runs on the same clock as the frames streamed to the mouse, so both stay in sync. VX6 palette colours are approximate: the protocol does not expose them.
- **Interactive across tabs**: *Performance* highlights the active DPI stage (S1…S5 / S6) with a ring and badge on the drawing; *Assignments* lights the hovered/selected button on the drawing and shows its mapped action (and G-Shift layer on the G203).
- **Model-specific Memory & Profiles tab**: G203 — the onboard slots; X11 — onboard mode only (no slots to switch); VX6 — active profile, status of the automatic backups (`~/.config/mousectl/vx6-backup-*.bin`) and clean **export / import / restore** buttons for `.bin` memory backups (header validated before anything is written, confirmation before restoring, result verified by read-back).

| Tab | Purpose |
|---|---|
| **Performance** | DPI stages, default/shift stage, polling rate · X11: angle snap, ripple control, debounce, sleep timers, factory reset, battery level |
| **Assignments** | Button remapping, G-Shift layer (G203), macros (G203, X11) · X11: vendor functions |
| **Lighting** | G203: all RGB modes, 3 Zones, idle lighting, hardware preview · VX6: native effects, speed, brightness, colours · X11: 7 effects, colour, speed, brightness |
| **Memory / Profiles** | G203: onboard slots · VX6: active profile + `.bin` backups · all: local profile library, import/export `.toml` |

## 💡 LIGHTSYNC RGB — dual-memory architecture

The G203 LIGHTSYNC has **two independent non-volatile memories** plus a volatile RAM overlay. `mousectl` keeps all three consistent.

| Memory | HID++ feature | Holds | Persistence |
|---|---|---|---|
| 🗂️ **Onboard profiles** | `0x8100` (OnboardProfiles, *Harpy* layout, 255-byte sectors: `0x0000` directory + `0x0001…` profiles) | DPI table, DPI shift, polling rate, buttons, G-Shift, macros and the RGB blocks `0xD0…0xFB` (active + idle) | ✅ Flash — survives unplugging |
| 💾 **RGB EEPROM** | `0x8071` (RGBEffects v0), `SetRGBClusterEffect` (`func 0x01`) with flags `0x03` (active, NV) and `0x07` (idle / power-save, NV) | The effect the mouse runs **by itself at USB boot** for the 5 native modes | ✅ EEPROM (`persistency_caps = 0x01`) |
| ⚡ **3-Zone overlay** | `0x8081` (PerKeyLightingV2: `func 0x02` zones + `func 0x07` FrameEnd) with `0x8071` `ManageSWControl` (`func 0x05`) = `0x03` (`CLUSTERS \| POWER_MODES`) | Three independent colors (left / center / right) | ❌ **Volatile RAM** — lost on any MCU reset |

### The five native modes

`Off`, `Fixed`, `Breathing`, `Cycle` and `ColorWave` are written to **both** `0x8100` and the `0x8071` EEPROM using the same
11-byte record `[effect_id, data[0..10]]`. The effect IDs are the ones the device itself advertises in its `0x8071`
effect table (`0x00`, `0x01`, `0x03`, `0x04`, `0x0A`). Because the mouse runs them from its own EEPROM, they need **no host software at all**.

### The 3 Zones mode

The hardware has no native persistent 3-zone effect, so `mousectl` stores a **fallback** natively (a `Fixed` color: the center color, or the first non-black one)
and draws the real 3-zone frame on top through `0x8081` while holding `0x8071` software control with flags `0x03`
(so the firmware's idle/power-save logic does not overwrite the LEDs). The mouse stays in **Onboard mode**, so your
onboard DPI and buttons keep working — Host mode would detach the onboard profile, which is why it is *not* used.

Since that overlay lives in RAM, it must be re-applied after every power cycle. That is the job of `--restore-last --guard`
(see below).

```text
                 ┌────────────────────────────── mouse ──────────────────────────────┐
 mousectl ──────►│ 0x8100 Flash   : DPI · rate · buttons · G-Shift · RGB blocks  (NV) │
 (HID++ 2.0)     │ 0x8071 EEPROM  : native effect run at USB boot                (NV) │
                 │ 0x8081 + SW=3  : 3-Zone frame on top of the above           (RAM) │
                 └────────────────────────────────────────────────────────────────────┘
```

## 📦 Installation

### Pre-built release (`v1.1.1` — recommended)

Automated Linux `x86_64` tarballs are built and published via GitHub Actions on every tagged release:
[github.com/wilianlimasantos/mousectl/releases/tag/v1.1.1](https://github.com/wilianlimasantos/mousectl/releases/tag/v1.1.1)

Download `mousectl-v1.1.1-linux-x86_64.tar.gz` and `mousectl-v1.1.1-linux-x86_64.tar.gz.sha256` from the release page, verify the checksum, and install:

```bash
sha256sum -c mousectl-v1.1.1-linux-x86_64.tar.gz.sha256
tar -xzf mousectl-v1.1.1-linux-x86_64.tar.gz
cd mousectl-v1.1.1-linux-x86_64
sudo install -Dm755 mousectl /usr/local/bin/mousectl
sudo install -Dm644 70-mousectl.rules /etc/udev/rules.d/70-mousectl.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
```

### Build from source (`./install.sh`)

**Requirements:** a recent stable Rust toolchain ([rustup](https://rustup.rs)), `systemd`/`udev`, and your desktop's OpenGL stack for the GUI.

```bash
git clone https://github.com/wilianlimasantos/mousectl.git mousectl && cd mousectl
./install.sh            # build + binary + udev rule + launcher (uses sudo only for system files)
```

`./install.sh --no-build` reuses an existing build, `./install.sh --uninstall` removes everything it installed (your profiles are kept).

### Manual build

```bash
cargo build --release   # add `--features ble` to compile the optional BLE GATT base
sudo install -Dm755 target/release/mousectl /usr/local/bin/mousectl
sudo install -Dm644 data/70-mousectl.rules /etc/udev/rules.d/70-mousectl.rules
sudo udevadm control --reload-rules && sudo udevadm trigger
# optional launcher + icon (user scope)
install -Dm644 data/mousectl.desktop ~/.local/share/applications/mousectl.desktop
install -Dm644 data/mousectl.svg     ~/.local/share/icons/hicolor/scalable/apps/mousectl.svg
```

Then **unplug and replug the mouse once**. The rule (`data/70-mousectl.rules`) does three things:

1. 🔓 `MODE="0666"` + `TAG+="uaccess"` — wildcard VID rules (`046d` Logitech, `1d57` Attack Shark / Delux OEM, `30fa` Fantech) plus Bluetooth HID (`KERNELS=="0005:045E:*"`) for non-root `hidraw` access;
2. 🔋 forces USB `power/control=on` — no autosuspend on supported mice/receivers (a suspend cycle would wipe the 3-Zone overlay);
3. 🔁 runs `mousectl --restore-last --guard` **once** per plug-in, on the G102/G203 HID++ interface only.

> The binary must be at `/usr/local/bin/mousectl` (or edit the path in the rule).
> `mousectl udev-rules` prints the exact rule embedded in your build.

## 🧰 Usage

### GUI

```bash
mousectl            # or launch "mousectl" from your application menu
```

See [Graphical interface](#-graphical-interface) for what each tab does.

### CLI

| Command | What it does |
|---|---|
| `mousectl list` | Detected mice and HID interfaces |
| `mousectl info` | Live status + stored profile, decoded |
| `mousectl dpi [VALUE] [--slot N] [--stages a,b,c] [--default-slot N] [--no-persist]` | DPI value / stage table |
| `mousectl rate <125\|250\|500\|1000>` | Polling rate |
| `mousectl rgb off\|fixed\|breathing\|cycle\|wave\|three-zone` | G203 lighting (`--no-persist` = temporary) |
| `mousectl rgb native --mode … --speed 0-6 --brightness 0-7 [--color-mask 1-127]` | VX6 vendor effects (`off` = Mute) |
| `mousectl mode onboard\|host` | Onboard memory vs host-software control (G203) |
| `mousectl power` / `sensor` / `battery` / `buttons` / `reset` | Attack Shark / OEM `1D57` & Delux M800 ([examples](#-attack-shark-x11--oem-1d57-experimental)) |
| `mousectl udev-rules` | Print the embedded udev rule |
| `mousectl --restore-last [--guard] [--resync-nv] [--profile-file PATH]` | Re-apply the last saved Logitech profile (what udev runs) |
| `--device g203\|vx6\|x11\|x6\|v6\|m800\|VID:PID\|#N`, `--vid`, `--pid` | Global: pick one of several connected mice |

Examples:

```bash
mousectl list                                   # detected mice and HID interfaces
mousectl info                                   # live status + stored profile

# DPI
mousectl dpi 800                                # active stage, stored in the mouse
mousectl dpi 1600 --slot 2                      # a specific stage slot
mousectl dpi --stages 400,800,1600,3200 --default-slot 1
mousectl dpi 1200 --no-persist                  # temporary, nothing written to flash

# Polling rate
mousectl rate 1000                              # 125 | 250 | 500 | 1000

# RGB (stored in the mouse; add --no-persist for a temporary preview)
mousectl rgb off
mousectl rgb fixed 00ffff
mousectl rgb breathing ff0080 --period 4000 --brightness 100
mousectl rgb cycle --period 5000 --brightness 100
mousectl rgb wave --period 5000 --brightness 100 --direction 1   # 1 horiz · 2 vert · 3 center-out · 6 rev-horiz
mousectl rgb three-zone 00c8ff ffffff ff3b00    # left center right

# Memory mode
mousectl mode onboard                           # use the mouse's stored profile (normal)
mousectl mode host                              # hand control to the host software

# udev / restore
mousectl udev-rules                             # print the udev rule
mousectl --restore-last                         # re-apply last_profile.toml once
mousectl --restore-last --guard                 # ...and keep the 3-Zone overlay applied (what udev runs)
mousectl --restore-last --resync-nv             # also rewrite the 0x8071 EEPROM (slow, rarely needed)
```

Global filters: `--vid 046d --pid c092`, or `--device g203|vx6|x11|x6|v6|m800|m800-1|m800-2|VID:PID|#N` to pick one of several connected mice. Every successful Logitech CLI/GUI write also updates
`~/.config/mousectl/last_profile.toml`, which is what restore reads.

> ℹ️ Named profiles are managed in the GUI (**Memory / Profiles** tab); there is no `profile` subcommand yet.

## 🖱️ Fantech Phantom II VX6 (`30fa:1040`)

Second supported mouse, added through the same `MouseDriver` trait. It uses the "Instant" chip's own
vendor protocol (HID **Feature report ID 7** on interface 1), reverse-engineered from the vendor
software — full packet layouts in [`docs/FANTECH_VX6_PROTOCOL.md`](docs/FANTECH_VX6_PROTOCOL.md).
Settings are written straight into the mouse's flash (there is no separate "save" step) after an
automatic backup (`~/.config/mousectl/vx6-backup-*.bin`) and verified by read-back.

| Area | Support |
|---|---|
| **DPI** | Up to 6 stages with enable mask + active stage; 300 DPI per sensor code (300–7200; scale derived from the vendor UI, not ruler-measured) |
| **Polling** | Code 125/250/500/1000 stored; the mouse is USB 1.1 low-speed (10 ms endpoint), so the effect is not observable |
| **Buttons** | Left / Right / Middle / Back / Forward remap through the GUI; other slots kept verbatim |
| **LED** | 13 vendor effects + **off** (`rgb off` / `rgb native --mode off`; the vendor's "Mute" = speed 7), speed 0-6, brightness 0-7 (`rgb native --mode … --speed … --brightness …`); no free RGB colour exists in the protocol |
| **Not in the protocol** | Debounce, LOD (nothing to configure) |

```bash
mousectl list                                    # both mice, in order
mousectl --device vx6 info                       # decoded memory (DPI, buttons, LED, backups)
mousectl --device vx6 dpi --stages 600,1200,2400,3600 --default-slot 1
mousectl --device vx6 dpi 4800 --slot 4
mousectl --device vx6 rate 500
mousectl --device vx6 rgb native --mode neon --speed 3 --brightness 7
mousectl --device 30fa:1040 info                 # explicit VID:PID; also: --device g203 | --device '#2'
```

The GUI adapts to the VX6 (only its real LED effects, 6 DPI stages, 5 plain buttons — no 3-zone, colour picker, `0x8081` preview, idle mode or G-Shift) and its Memory tab manages the raw-memory backups (export / import / restore `.bin`). The Logitech restore snapshot
(`last_profile.toml`) and the udev restore rule are **never** touched by the VX6.

## 🦈 Attack Shark X11 & OEM `1D57` (experimental)

Supports **Attack Shark X11** (`1d57:fa55` cable, `1d57:fa60` 2.4 GHz), **Attack Shark X6 / V6** (`1d57:fa61` / `1d57:2224` cable, `1d57:fa60` 2.4 GHz) and **Delux M800 Mini / Mini 1 / Mini 2** (`1d57:fa29`/`fa2a`/`fa2b` cable, `1d57:fa60` 1K dongle, `1d57:fa65` 4K/8K dongle), in both CLI and GUI.
Because X11, X6, V6 and M800 Mini/1/2 share the `1d57:fa60` dongle, `mousectl` probes the paired device automatically and caches the result in `~/.config/mousectl/dongle-model-1d57-fa60.toml` (override with `--device x11|x6|v6|m800|m800-1|m800-2`).

The protocol comes from static analysis of the vendor apps. On the X11 over the 2.4 GHz dongle, DPI, lighting mode, polling rate, debounce,
angle snap, ripple control and the button map have been written and read back on a real mouse;
**writing over the cable, as well as X6, V6 and Delux M800 hardware writes, are still untested**. Battery level works over the dongle. The mouse returns
its button map but not macro contents, which are kept in `~/.config/mousectl/x11-buttons.toml`.
**Macros, the sleep timers and `reset` have not been tried on a mouse yet.** For Bluetooth (`045E:*`), an optional **BLE GATT base** (`0xFEE3` write / `0xFEE4` notify) is available behind Cargo `feature = "ble"`. Protocol notes: [docs/ATTACKSHARK_X11_PROTOCOL.md](docs/ATTACKSHARK_X11_PROTOCOL.md).

| Area | Support |
|---|---|
| **DPI** | Up to 8 stages, 50–22000 DPI (steps of 50 up to 10000, 100 up to 20000, 200 above) |
| **Buttons** | 6 buttons: mouse, keyboard, media, vendor functions and macros |
| **LED** | `off`, `static`, `breathing`, `neon`, `color-breathing`, `static-dpi`, `breathing-dpi`; free colour, speed 1–5, brightness 1–8 (static modes only). Colour, speed and brightness have not been tried on a mouse |
| **Sensor / power** | Angle snap, ripple control, debounce 4–50 ms, sleep 0.5–30 min, deep sleep 1–60 min |

```bash
mousectl --device x11 info
mousectl --device x11 dpi --stages 800,1600,2400,3200,5000,22000 --default-slot 1
mousectl --device x11 rate 1000
mousectl --device x11 rgb native --mode static --brightness 6
mousectl --device x11 rgb fixed 00ff00
mousectl --device x11 power --sleep 0.5 --deep-sleep 10 --debounce 4
mousectl --device x11 sensor --angle-snap off --ripple on
mousectl --device x11 battery
mousectl --device x11 buttons list
mousectl --device x11 buttons set back key:ctrl+c
mousectl --device x11 buttons set forward 'macro:kd:a;wait:50;ku:a' --repeat while-held
mousectl --device x11 buttons reset
mousectl --device x11 reset --yes
```

## 🏗️ Architecture

```text
src/
├── main.rs            CLI (clap) + GUI entry point, --restore-last / --guard
├── driver/
│   ├── mod.rs         trait MouseDriver, DriverCaps (capability model), detect_mice()/open_mouse()
│   ├── logitech_hidpp.rs            HID++ 2.0 driver (G203, wired HERO & LIGHTSPEED receivers)
│   ├── fantech_vx6.rs               "Instant" chip driver (Feature report ID 7)
│   ├── attack_shark_x11.rs          Attack Shark X11 driver wrapper
│   ├── attack_shark_x11_buttons.rs  OEM 1D57 button map and macros
│   ├── delux_m800.rs                Delux M800 Mini / Mini 1 / Mini 2 driver (4K/8K `fa65` dongle)
│   ├── oem_1d57/      shared OEM 1D57 driver (X11/X6/V6/M800, dongle probe + optional `ble.rs`)
│   └── hidpp/         HID++ transport, feature table, receiver slot probing, 0x8100 profile layout
├── ui/                art.rs (per-model vector drawing) · led_sim.rs (LED effect simulators)
├── gui.rs             egui application: tabs, device picker, panels and state
├── worker.rs          the one thread that does the GUI's HID I/O
├── cache.rs           last state read from each mouse + shared 1d57:fa60 dongle model cache
├── profiles.rs        local profile library (~/.config/mousectl/profiles.toml)
├── restore.rs         --restore-last / --guard logic
├── hwlock.rs          cross-process hardware lock
└── error.rs
```

- **`trait MouseDriver`** is the only thing the CLI and GUI talk to: info, DPI, polling, buttons, lighting, plus optional raw-memory `dump_memory()` / `restore_memory()` (VX6).
- **`DriverCaps`** declares what each mouse can do (DPI stage count/step, button count, 3-zone, free RGB colour, idle lighting, G-Shift, native LED modes, speed/brightness ranges). The GUI and CLI validation are driven by it, so a feature a mouse lacks is hidden instead of failing.
- **Safety rules kept across drivers:** a cross-process hardware lock (`hwlock`), `--guard` only for the Logitech 3-Zone overlay, and for the VX6 a double read + automatic backup before every write, read-back verification and rollback on mismatch.
- Adding a mouse: implement `MouseDriver`, expose a `CAPS`, register its VID/PID in `detect_mice()` / `open_mouse()`, add its udev lines and (optionally) its artwork in `ui/art.rs`.

## 🔁 How restore works (udev + guard)

```text
plug USB ─► udev "add" on the HID++ interface (bInterfaceNumber 01) ─► systemd-run
          └► mousectl --restore-last --guard
               1. retry every 100 ms (up to 20 s) until the firmware answers HID++
               2. Flash already matches last_profile.toml?  → fast path: no EEPROM write, no profile reload
               3. 3-Zone profile? → SW control 0x03 + 0x8081 frame
               4. --guard: stay alive; every 1 s read the 0x8071 SW-control flag
                           · dropped (resume, MCU reset, profile reload) → re-apply the zones
                           · every 10 s → re-send the same frame as keep-alive
                           · Host mode (GUI live preview) → hands off
                           · exits ~30 s after the mouse disappears; a newer plug-in takes over
```

- **Boot behaviour.** On firmware `U173.02_B0008` the mouse can take a while after a cold plug-in (on the reference unit up to ~10–15 s was reported) before its lighting state settles and it answers HID++ reliably.
  `mousectl` therefore never uses a fixed `sleep`: it retries every 100 ms with short (600 ms) request timeouts, and the restore itself takes ≈ 0.2 s once the interface answers.
- **Native modes** need nothing at all after boot — the mouse runs them from its EEPROM; the guard stays idle (no HID traffic) for them.
- A cross-process lock (`/tmp/mousectl-hw.lock`) keeps the guard from interleaving with a GUI/CLI write session, and every process uses its own HID++ software ID so two clients on the same `hidraw` never consume each other's replies.

## 🩺 Troubleshooting

**Moving to another Linux machine:** clone the repo there and run `./install.sh` — the udev rule is what
grants access to `/dev/hidraw*`, so copying only the binary is not enough (if you did, install the rule
with `mousectl udev-rules | sudo tee /etc/udev/rules.d/70-mousectl.rules`, then
`sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw`). When access is
refused, both the CLI and the GUI say so. Profiles live in `$XDG_CONFIG_HOME/mousectl` (default
`~/.config/mousectl`); copy that folder to take them with you.

| Symptom | Check |
|---|---|
| `No supported mouse found` / permission denied | Rule installed? `ls -l /dev/hidraw*` should show `crw-rw-rw-`; replug after installing |
| Colors do not return after replugging | `journalctl -b \| grep mousectl`; confirm `/usr/local/bin/mousectl` exists and the rule file matches `data/70-mousectl.rules` |
| Colors change by themselves | Only possible with 3 Zones (RAM overlay). Check that `--guard` is running: `pgrep -a mousectl`; check `cat /sys/bus/usb/devices/*/power/control` for the mouse is `on` |
| Rule never fires | Do **not** combine `ATTRS{idVendor}` with `ATTRS{bInterfaceNumber}` in one udev rule: all parent keys must match the *same* parent device. The shipped rule selects the interface with `DEVPATH` for that reason |

Handy: `udevadm test $(udevadm info -q path -n /dev/hidraw1) add` shows which rules/`RUN` keys match.

## 🗺️ Roadmap

- [x] Fantech Phantom II VX6 (`30fa:1040`) driver
- [x] Attack Shark X11, OEM `1D57` (X6/V6) & Delux M800 (Mini/1/2) drivers (experimental)
- [x] Logitech HID++ 2.0 expansion (wired HERO & LIGHTSPEED receivers) + shared `1d57:fa60` dongle probe/cache
- [x] BLE GATT base (`0xFEE3`/`0xFEE4`, opt-in `feature = "ble"`) & wildcard VID + Bluetooth `udev` rules
- [x] Automated Linux `x86_64` release packaging via GitHub Actions (`tar.gz` + `.sha256`)
- [ ] Hardware verification for X11 cable writes/macros, X6/V6, Delux M800, BLE end-to-end, and additional Logitech HID++ 2.0 mice
- [ ] More devices through the `MouseDriver` trait
- [ ] `profile` CLI subcommand (list / apply / import / export)
- [ ] English (and i18n) GUI
- [ ] Packaging: AUR, `.deb`/`.rpm`, Flatpak
- [ ] Optional `systemd` user service instead of the transient `systemd-run` unit

Adding a device: see [Architecture](#-architecture).

## ⚠️ Disclaimer & License

`mousectl` writes to your mouse's flash and EEPROM. It is provided **as is, without warranty**, and is **not affiliated with, endorsed by or sponsored by Logitech** (or any other vendor);
all trademarks belong to their owners. Protocol details were worked out for interoperability; **no vendor software or binaries are included in this repository**.

Released under the [MIT License](LICENSE).
