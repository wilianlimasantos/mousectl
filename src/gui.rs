use crate::cache;
use crate::driver::hidpp::profile::{macro_encoded_len, three_zone_primary_color};
use crate::driver::{
    self, default_g203_buttons, default_g203_g_shift_buttons, format_key_combo, hid_key_name,
    ButtonAction, DetectedMouse, DeviceInfo, DriverCaps, IdleLightingMode, KeyModifiers,
    LightingEffect, MacroStep, MediaKey, MouseButtonCode, NativeLighting, OnboardProfileConfig,
    OnboardSlotInfo, RgbColor, SpecialFunction, HID_KEY_TABLE,
};
use crate::profiles::{self, SavedProfile};
use crate::driver::attack_shark_x11::Battery;
use crate::driver::attack_shark_x11 as x11;
use crate::driver::PowerSettings;
use crate::driver::attack_shark_x11_buttons::{
    parse_action, vendor_action_names, vendor_label, ButtonMap, Repeat,
};
use crate::ui::art::{self, ButtonPaint, MouseModel};
use crate::ui::led_sim::{self, hsv_to_color32, LedFrame};
use crate::ui::theme;
use crate::worker::HidWorker;
use eframe::egui::{
    self, pos2, vec2, Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, Pos2,
    Rect, RichText, Sense, Stroke, StrokeKind, Vec2,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often the X11 battery level is refreshed (the mouse reports it on its own).
const BATTERY_EVERY: Duration = Duration::from_secs(60);

/// DPI slots the UI can hold (G203 uses 5, Fantech VX6 6, Attack Shark X11 8; see `DriverCaps::dpi_stage_count`).
const MAX_DPI_SLOTS: usize = 8;
const DEFAULT_SLOT_DPIS: [u16; MAX_DPI_SLOTS] =
    [400, 800, 1600, 3200, 6400, 1200, 2400, 5000];
/// Indicator colour of each DPI stage (drawing ring, row dot, badge).
const STAGE_COLORS: [Color32; MAX_DPI_SLOTS] = [
    theme::ACCENT,
    theme::GREEN,
    theme::YELLOW,
    Color32::from_rgb(0xff, 0x9e, 0x64),
    theme::RED,
    theme::PURPLE,
    Color32::from_rgb(0x7d, 0xcf, 0xff),
    Color32::from_rgb(0x73, 0xda, 0xca),
];
/// How often the sidebar re-scans USB so a second mouse shows up without pressing "Recarregar".
const MOUSE_SCAN_EVERY: Duration = Duration::from_secs(3);

/// Portuguese labels for the vendor-native LED types of the VX6 (`DriverCaps::native_led_modes`).
fn native_mode_label(name: &str) -> &'static str {
    match name {
        "off" => "Desligado (Mute)",
        "dpi-breath" => "Respiração DPI",
        "cycle-breath" => "Respiração cíclica",
        "steady" => "Constante",
        "flowing-water" => "Água corrente",
        "single-water" => "Água (um LED)",
        "comet" => "Cauda de cometa",
        "neon" => "Neon",
        "ambilight" => "Ambilight",
        "flicker" => "Cintilar",
        "star-trek" => "Star Trek",
        "water" => "Ondas",
        "enraptured" => "Enraptured",
        "button-response" => "Resposta ao clique",
        "static" => "Fixo",
        "breathing" => "Respiração",
        "color-breathing" => "Respiração colorida",
        "static-dpi" => "Fixo (DPI)",
        "breathing-dpi" => "Respiração (DPI)",
        _ => "Outro",
    }
}

/// Whether a vendor-native LED type switches the LEDs off (its number differs per mouse).
fn is_off_mode(caps: &DriverCaps, value: u8) -> bool {
    caps.native_led_modes()
        .iter()
        .any(|&(name, v)| v == value && name == "off")
}

const COLOR_BG: Color32 = theme::BASE;
const COLOR_SIDEBAR: Color32 = theme::CRUST;
const COLOR_HERO_BG: Color32 = theme::CRUST;
const COLOR_CARD: Color32 = theme::CARD;
const COLOR_CARD_INNER: Color32 = theme::INSET;
const COLOR_BORDER: Color32 = theme::BORDER;
const COLOR_ACCENT: Color32 = theme::ACCENT;
const COLOR_ACCENT_DIM: Color32 = theme::ACCENT_DIM;
const COLOR_GSHIFT: Color32 = theme::PURPLE;
const COLOR_GSHIFT_DIM: Color32 = theme::PURPLE_DIM;
const COLOR_TEXT: Color32 = theme::TEXT;
const COLOR_MUTED: Color32 = theme::MUTED;
const COLOR_SUCCESS: Color32 = theme::GREEN;
const COLOR_SUCCESS_BG: Color32 = theme::GREEN_DIM;
const COLOR_ERROR: Color32 = theme::RED;
const COLOR_WARN: Color32 = theme::YELLOW;
const COLOR_WARN_BG: Color32 = theme::YELLOW_DIM;
const BUTTON_NAMES: [&str; 12] = [
    "Botão Esquerdo (Left)",
    "Botão Direito (Right)",
    "Clique do Scroll (Middle)",
    "Lateral Traseiro (Back)",
    "Lateral Frontal (Forward)",
    "Botão Superior (DPI)",
    "Botão 7",
    "Botão 8",
    "Botão 9",
    "Botão 10",
    "Botão 11",
    "Botão 12",
];

const PRESET_SWATCHES: [(&str, RgbColor); 8] = [
    ("Ciano", RgbColor::new(0x00, 0xFF, 0xFF)),
    ("Azul G", RgbColor::new(0x00, 0xB8, 0xFC)),
    ("Roxo", RgbColor::new(0xA8, 0x55, 0xF7)),
    ("Magenta", RgbColor::new(0xFF, 0x00, 0x88)),
    ("Vermelho", RgbColor::new(0xFF, 0x22, 0x33)),
    ("Laranja", RgbColor::new(0xFF, 0x77, 0x00)),
    ("Verde", RgbColor::new(0x00, 0xFF, 0x88)),
    ("Branco", RgbColor::new(0xFF, 0xFF, 0xFF)),
];

const WAVE_DIRECTIONS: [(u8, &str); 5] = [
    (1, "Horizontal (Esq -> Dir)"),
    (6, "Horizontal Reverso (Dir -> Esq)"),
    (2, "Vertical"),
    (3, "Centro -> Bordas"),
    (8, "Bordas -> Centro"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavSection {
    Performance,
    Assignments,
    Lighting,
    MemoryProfiles,
}

impl NavSection {
    const ALL: [Self; 4] = [
        Self::Performance,
        Self::Assignments,
        Self::Lighting,
        Self::MemoryProfiles,
    ];

    fn title(self, caps: &DriverCaps) -> &'static str {
        match self {
            Self::Performance => "Desempenho",
            Self::Assignments if caps.supports_g_shift() => "Atribuições & G-Shift",
            Self::Assignments => "Atribuições",
            Self::Lighting if caps.supports_native_lighting() => "Iluminação LED",
            Self::Lighting => "LIGHTSYNC RGB",
            Self::MemoryProfiles => "Memória & Perfis",
        }
    }

    fn subtitle(self, caps: &DriverCaps) -> String {
        match self {
            Self::Performance if caps.supports_dpi_shift() => "DPI, Shift & Polling".into(),
            Self::Performance => format!("{} estágios de DPI & Polling", caps.dpi_stage_count),
            Self::Assignments if caps.supports_g_shift() => {
                format!("{} botões + 2ª camada", caps.button_count)
            }
            Self::Assignments => format!("{} botões", caps.button_count),
            Self::Lighting if caps.supports_native_lighting() => "Efeitos nativos & brilho".into(),
            Self::Lighting if caps.supports_three_zone() => "Efeitos, 3 Zonas & Inativo".into(),
            Self::Lighting => "Efeitos RGB".into(),
            // Mice without Flash profile slots have TOML profiles only.
            Self::MemoryProfiles if !caps.supports_onboard_profiles() => "Perfis TOML".into(),
            Self::MemoryProfiles => "Slots Flash & TOML".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonLayerUi {
    Primary,
    GShift,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DpiSlotUi {
    enabled: bool,
    dpi: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RgbModeUi {
    Off,
    Fixed,
    Breathing,
    Cycle,
    ColorWave,
    ThreeZone,
}

impl RgbModeUi {
    const ALL: [Self; 6] = [
        Self::Off,
        Self::Fixed,
        Self::Breathing,
        Self::Cycle,
        Self::ColorWave,
        Self::ThreeZone,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fixed => "Fixed",
            Self::Breathing => "Breathing",
            Self::Cycle => "Cycle",
            Self::ColorWave => "ColorWave",
            Self::ThreeZone => "3 Zonas",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdleModeUi {
    DimHalf,
    Off,
    Keep,
    Custom,
}

impl IdleModeUi {
    const ALL: [Self; 4] = [Self::DimHalf, Self::Off, Self::Keep, Self::Custom];

    fn label(self) -> &'static str {
        match self {
            Self::DimHalf => "50% Brilho",
            Self::Off => "Desligar LEDs",
            Self::Keep => "Manter 100%",
            Self::Custom => "Cor Fixa",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionCategoryUi {
    Mouse,
    Keyboard,
    Media,
    Special,
    Macro,
    Disabled,
}

impl ActionCategoryUi {
    const ALL: [Self; 6] = [
        Self::Mouse,
        Self::Keyboard,
        Self::Media,
        Self::Special,
        Self::Macro,
        Self::Disabled,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Mouse => "Mouse",
            Self::Keyboard => "Teclado",
            Self::Media => "Mídia",
            Self::Special => "DPI / Perfil / G-Shift",
            Self::Macro => "Macro (Flash)",
            Self::Disabled => "Desativado",
        }
    }

    fn from_action(action: &ButtonAction) -> Self {
        match action {
            ButtonAction::MouseButton(_) => Self::Mouse,
            ButtonAction::KeyShortcut { .. } => Self::Keyboard,
            ButtonAction::Media(_) => Self::Media,
            ButtonAction::Special(_) => Self::Special,
            ButtonAction::Macro(_) => Self::Macro,
            ButtonAction::Raw(b) if vendor_label(*b).is_some() => Self::Special,
            ButtonAction::Disabled | ButtonAction::Raw(_) => Self::Disabled,
        }
    }
}

#[derive(Debug, Clone)]
enum StatusBanner {
    Info(String),
    Preview(String),
    Success(String),
    Error(String),
}

enum Vx6MemOp {
    Export(PathBuf),
    Restore(PathBuf),
}

enum WorkerResult {
    Loaded {
        mice: Vec<DetectedMouse>,
        selected_vid_pid: Option<(u16, u16)>,
        info: Result<DeviceInfo, String>,
    },
    Saved {
        applied_lighting: LightingEffect,
        info: Result<DeviceInfo, String>,
    },
    SlotSwitched {
        sector: u16,
        info: Result<DeviceInfo, String>,
    },
    LiveRgbApplied(Result<(), String>),
    Battery(Option<Battery>),
    MiceScanned(Vec<DetectedMouse>),
    /// Result of a raw memory backup / restore (VX6): user message + refreshed device info.
    MemoryOp {
        message: Result<String, String>,
        info: Option<DeviceInfo>,
    },
    ModeChanged {
        onboard: bool,
        result: Result<DeviceInfo, String>,
    },
}

pub fn run_gui(filter_vid: Option<u16>, filter_pid: Option<u16>) -> crate::error::Result<()> {
    let icon = build_app_icon();
    let viewport = egui::ViewportBuilder::default()
        .with_title("mousectl")
        .with_app_id("mousectl")
        .with_inner_size([1260.0, 780.0])
        .with_min_inner_size([1080.0, 660.0])
        .with_icon(Arc::new(icon));

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "mousectl",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(MouseCtlApp::new(&cc.egui_ctx, filter_vid, filter_pid)))
        }),
    )
    .map_err(|e| crate::error::MouseError::Protocol(format!("Failed to start GUI: {e}")))
}

fn build_app_icon() -> egui::IconData {
    const SIZE: usize = 32;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    let cx = 15.5_f32;
    let cy = 15.5_f32;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32;
            let fy = y as f32;
            let dx = fx - cx;
            let dy = fy - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = (y * SIZE + x) * 4;

            if dist <= 15.0 {
                let mut col = [22u8, 22, 30, 255];
                if dist >= 13.6 {
                    col = [122, 162, 247, 255];
                }
                let mx = dx / 6.2;
                let my = (dy - 0.5) / 9.2;
                let body = mx * mx + my * my;
                if body <= 1.0 {
                    col = [36, 40, 59, 255];
                    if fy < 14.0 && dx.abs() <= 0.7 {
                        col = [22, 22, 30, 255];
                    }
                    if dx.abs() <= 1.2 && (8.5..=13.0).contains(&fy) {
                        col = [122, 162, 247, 255];
                    }
                    if dy > 2.5 && (0.64..=0.92).contains(&body) {
                        col = [122, 162, 247, 255];
                    }
                }
                rgba[idx..idx + 4].copy_from_slice(&col);
            }
        }
    }

    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

struct LivePreviewSession {
    effect: Arc<Mutex<LightingEffect>>,
    stop: Arc<AtomicBool>,
    restore_on_stop: Arc<AtomicBool>,
    /// Instant the 0x8081 streamer started: the on-screen preview uses it so the drawing and the
    /// physical LEDs run on the same clock.
    started: Arc<Mutex<Option<Instant>>>,
    join: Option<std::thread::JoinHandle<()>>,
}

struct MouseCtlApp {
    filter_vid: Option<u16>,
    filter_pid: Option<u16>,
    detected_mice: Vec<DetectedMouse>,
    /// `/dev/hidraw*` node the last failed load was refused access to (udev rule missing).
    no_access: Option<String>,
    selected_vid_pid: Option<(u16, u16)>,
    device_info: Option<DeviceInfo>,

    section: NavSection,

    // Performance state
    dpi_slots: [DpiSlotUi; MAX_DPI_SLOTS],
    default_slot: usize,
    dpi_shift_slot: usize,
    polling_rate_hz: u16,

    // Buttons & G-Shift state
    button_layer: ButtonLayerUi,
    buttons: Vec<ButtonAction>,
    g_shift_buttons: Vec<ButtonAction>,
    selected_button: usize,
    macro_new_mods: KeyModifiers,
    macro_new_key: u8,
    macro_new_mouse_btn: MouseButtonCode,
    macro_new_hold_ms: u16,
    macro_new_delay_ms: u16,

    // LIGHTSYNC RGB & Idle state
    rgb_mode: RgbModeUi,
    rgb_color: Color32,
    hex_input: String,
    hex_valid: bool,
    rgb_zones: [Color32; 3],
    rgb_zone_hex: [String; 3],
    selected_rgb_zone: usize,
    rgb_period_ms: u16,
    rgb_brightness: u8,
    rgb_wave_direction: u8,
    idle_mode: IdleModeUi,
    idle_custom_color: Color32,

    // Vendor-native LED state (mode based mice such as the Fantech VX6)
    native_mode: u8,
    native_speed: u8,
    native_brightness: u8,
    native_color_mask: u8,
    last_mouse_scan: Instant,
    mouse_scan_running: bool,

    // Attack Shark X11: cached button map (macro repeat lives here), timers and battery
    x11_map: ButtonMap,
    x11_map_loaded: ButtonMap,
    x11_confirm_reset: bool,
    power: PowerSettings,
    battery: Option<Battery>,
    battery_polled: Option<Instant>,
    battery_running: bool,

    // Cross-panel hover feedback (settings panel -> mouse drawing), consumed every frame
    list_hover_button: Option<usize>,
    hover_dpi_slot: Option<usize>,

    // VX6 raw-memory backups (Memory tab)
    pending_restore: Option<PathBuf>,
    vx6_export_path: String,

    // Onboard slot & Local Profiles
    target_flash_sector: Option<u16>,
    saved_profiles: Vec<SavedProfile>,
    new_profile_name: String,
    renaming_index: Option<usize>,
    rename_buffer: String,
    import_export_path: String,

    // Sync & status
    is_previewing_rgb: bool,
    live_preview: Option<LivePreviewSession>,
    has_unsaved_changes: bool,
    /// Ctrl+S was pressed; applied once the widgets have taken in what was being typed.
    apply_requested: bool,
    /// Some widget had keyboard focus in the last frame, so Esc belongs to it.
    had_focus: bool,
    /// A button was clicked on the drawing: when (egui time), and whether to scroll to it.
    button_flash: Option<f64>,
    scroll_to_button: bool,
    busy_label: Option<String>,
    status: StatusBanner,
    /// The thread that does all HID I/O.
    hid: HidWorker,
    /// Preview streamers told to stop; the next job waits for them before touching the mouse.
    preview_stopping: Vec<std::thread::JoinHandle<()>>,
    /// The state on screen comes from the cache and the mouse has not confirmed it.
    stale: bool,
    /// The queued job writes to the mouse.
    writing: bool,
    /// Where the last-known state of each mouse is kept.
    cache_dir: PathBuf,
    tx: Sender<WorkerResult>,
    rx: Receiver<WorkerResult>,
}

impl MouseCtlApp {
    /// The window opens on the cached state while the mouse is read in the background.
    fn new(ctx: &egui::Context, filter_vid: Option<u16>, filter_pid: Option<u16>) -> Self {
        let mut app = Self::build(filter_vid, filter_pid);
        let filter = filter_vid.zip(filter_pid);
        if filter.is_some() || (filter_vid.is_none() && filter_pid.is_none()) {
            app.restore_cache(filter);
        }
        app.spawn_refresh(ctx);
        app
    }

    fn build(filter_vid: Option<u16>, filter_pid: Option<u16>) -> Self {
        let (tx, rx) = mpsc::channel();
        let saved_profiles = profiles::load_default_profiles().unwrap_or_default();
        let default_export = profiles::default_profiles_path()
            .parent()
            .map(|p| p.join("export_mousectl.toml"))
            .unwrap_or_else(|| PathBuf::from("export_mousectl.toml"))
            .display()
            .to_string();

        Self {
            filter_vid,
            filter_pid,
            detected_mice: Vec::new(),
            no_access: None,
            selected_vid_pid: filter_vid.zip(filter_pid),
            device_info: None,
            section: NavSection::Performance,
            dpi_slots: std::array::from_fn(|i| DpiSlotUi {
                enabled: i < 4,
                dpi: DEFAULT_SLOT_DPIS[i],
            }),
            default_slot: 1,
            dpi_shift_slot: 0,
            polling_rate_hz: 1000,
            button_layer: ButtonLayerUi::Primary,
            buttons: default_g203_buttons(),
            g_shift_buttons: default_g203_g_shift_buttons(),
            selected_button: 3,
            macro_new_mods: KeyModifiers::default(),
            macro_new_key: 0x06,
            macro_new_mouse_btn: MouseButtonCode::Left,
            macro_new_hold_ms: 25,
            macro_new_delay_ms: 50,
            rgb_mode: RgbModeUi::Fixed,
            rgb_color: Color32::from_rgb(0, 212, 255),
            hex_input: "#00D4FF".into(),
            hex_valid: true,
            rgb_zones: [
                Color32::from_rgb(0, 212, 255),
                Color32::from_rgb(168, 85, 247),
                Color32::from_rgb(255, 0, 136),
            ],
            rgb_zone_hex: ["#00D4FF".into(), "#A855F7".into(), "#FF0088".into()],
            selected_rgb_zone: 0,
            rgb_period_ms: 5000,
            rgb_brightness: 100,
            rgb_wave_direction: 1,
            idle_mode: IdleModeUi::DimHalf,
            idle_custom_color: Color32::from_rgb(0, 90, 140),
            native_mode: 6,
            native_speed: 3,
            native_brightness: 7,
            native_color_mask: 0x7F,
            last_mouse_scan: Instant::now(),
            mouse_scan_running: false,
            x11_map: ButtonMap::factory(),
            x11_map_loaded: ButtonMap::factory(),
            x11_confirm_reset: false,
            power: PowerSettings::default(),
            battery: None,
            battery_polled: None,
            battery_running: false,
            list_hover_button: None,
            hover_dpi_slot: None,
            pending_restore: None,
            vx6_export_path: driver::fantech_vx6::backup_paths()
                .and_then(|(i, _)| i.parent().map(|d| d.join("vx6-export.bin")))
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "vx6-export.bin".into()),
            target_flash_sector: None,
            saved_profiles,
            new_profile_name: "Meu Perfil".into(),
            renaming_index: None,
            rename_buffer: String::new(),
            import_export_path: default_export,
            is_previewing_rgb: false,
            live_preview: None,
            has_unsaved_changes: false,
            apply_requested: false,
            had_focus: false,
            button_flash: None,
            scroll_to_button: false,
            busy_label: None,
            status: StatusBanner::Info("Procurando mouse conectado...".into()),
            hid: HidWorker::new(),
            preview_stopping: Vec::new(),
            stale: false,
            writing: false,
            cache_dir: profiles::default_config_dir(),
            tx,
            rx,
        }
    }

    /// Show the last state read from `key` (or from the last mouse used) without any HID traffic.
    fn restore_cache(&mut self, key: Option<(u16, u16)>) -> bool {
        let Some(cached) = cache::load(&self.cache_dir, key) else {
            return false;
        };
        self.selected_vid_pid = Some((cached.info.vendor_id, cached.info.product_id));
        self.sync_from_device_info(&cached.info);
        self.battery = cached.battery;
        self.device_info = Some(cached.info);
        self.stale = true;
        true
    }

    fn save_cache(&self) {
        if let Some(info) = &self.device_info {
            cache::save(&self.cache_dir, info, self.committed_lighting(), self.battery);
        }
    }

    /// The mouse on screen has been read and nothing is in flight.
    fn ready(&self) -> bool {
        self.device_info.is_some() && !self.stale && self.busy_label.is_none()
    }

    /// Queue work on the HID thread.
    fn run_hid(&mut self, job: impl FnOnce() + Send + 'static) {
        let stopping = std::mem::take(&mut self.preview_stopping);
        self.hid.run(move || {
            for preview in stopping {
                let _ = preview.join();
            }
            job();
        });
    }

    /// Capabilities of the mouse currently selected (Logitech G203 until a mouse is read).
    fn caps(&self) -> DriverCaps {
        self.device_info.as_ref().map(|i| i.caps).unwrap_or_default()
    }

    fn slot_count(&self) -> usize {
        self.caps().dpi_stage_count.clamp(1, MAX_DPI_SLOTS)
    }

    /// First read in progress and nothing cached to show.
    fn loading(&self) -> bool {
        self.device_info.is_none() && self.busy_label.is_some()
    }

    fn is_x11(&self) -> bool {
        self.device_info
            .as_ref()
            .is_some_and(|i| driver::oem_1d57::models::is_oem_driver(&i.driver))
    }

    fn native_off(&self) -> bool {
        is_off_mode(&self.caps(), self.native_mode)
    }

    fn is_native_led(&self) -> bool {
        self.caps().supports_native_lighting()
    }

    /// Snap a DPI to a value the selected mouse's sensor table can express.
    fn snap_dpi(&self, dpi: u16) -> u16 {
        if let Some(driver) = self.device_info.as_ref().map(|i| i.driver.as_str()) {
            if driver::oem_1d57::models::is_oem_driver(driver) {
                return driver::oem_1d57::snap_dpi_by_driver(driver, dpi);
            }
            if driver == "fantech-vx6" {
                return driver::fantech_vx6::snap_dpi(dpi);
            }
        }
        dpi
    }

    fn native_mode_name(&self) -> &'static str {
        self.caps()
            .native_led_modes()
            .iter()
            .find(|(_, v)| *v == self.native_mode)
            .map(|(n, _)| *n)
            .unwrap_or("neon")
    }

    fn build_native_lighting(&self) -> NativeLighting {
        let x11 = self.is_x11();
        // OEM 1D57 mice only keep a user brightness in their model-specific static modes.
        let brightness_ok = self
            .device_info
            .as_ref()
            .and_then(|i| driver::oem_1d57::models::ModelSpec::from_driver_name(&i.driver))
            .is_none_or(|spec| spec.brightness_modes.contains(&self.native_mode));
        let brightness = !x11 || brightness_ok;
        NativeLighting {
            mode: Some(self.native_mode_name().to_string()),
            speed: Some(if x11 {
                self.native_speed.clamp(1, self.caps().native_speed_max)
            } else {
                self.native_speed
            }),
            brightness: brightness.then_some(if x11 {
                self.native_brightness.clamp(1, self.caps().native_brightness_max)
            } else {
                self.native_brightness
            }),
            color_mask: (!x11).then_some(self.native_color_mask),
        }
    }

    fn current_layer_buttons(&self) -> &[ButtonAction] {
        match self.button_layer {
            ButtonLayerUi::Primary => &self.buttons,
            ButtonLayerUi::GShift => &self.g_shift_buttons,
        }
    }

    fn current_layer_buttons_mut(&mut self) -> &mut Vec<ButtonAction> {
        match self.button_layer {
            ButtonLayerUi::Primary => &mut self.buttons,
            ButtonLayerUi::GShift => &mut self.g_shift_buttons,
        }
    }

    /// Lighting that is *committed* on the mouse (what it must show once any live preview ends).
    /// A 3-Zone profile lives only in RAM on the mouse (its NV/Flash copy is just the Fixed fallback
    /// colour), so it is taken from `last_profile.toml` when that fallback matches the device.
    fn committed_lighting(&self) -> Option<LightingEffect> {
        let device_lighting = self.device_info.as_ref().and_then(|i| i.lighting_effect);
        if let (Ok((_, last)), Some(LightingEffect::Fixed { color })) =
            (profiles::load_last_profile(None), device_lighting)
        {
            if let LightingEffect::ThreeZone {
                left,
                center,
                right,
            } = last.lighting
            {
                if three_zone_primary_color(left, center, right) == color {
                    return Some(last.lighting);
                }
            }
        }
        device_lighting
    }

    fn stop_live_preview(&mut self, restore_onboard: bool) {
        if let Some(mut session) = self.live_preview.take() {
            session
                .restore_on_stop
                .store(restore_onboard, Ordering::Relaxed);
            session.stop.store(true, Ordering::Relaxed);
            // Joining here would block the window while the streamer restores the mouse.
            self.preview_stopping.extend(session.join.take());
        }
        self.is_previewing_rgb = false;
    }

    fn sync_live_preview_effect(&self) {
        if !self.is_previewing_rgb {
            return;
        }
        if matches!(self.rgb_mode, RgbModeUi::Fixed | RgbModeUi::Breathing) && !self.hex_valid {
            return;
        }
        if self.is_native_led() {
            return;
        }
        if let Some(session) = &self.live_preview {
            if let Ok(mut guard) = session.effect.lock() {
                *guard = self.build_lighting_effect();
            }
        }
    }

    fn spawn_refresh(&mut self, ctx: &egui::Context) {
        if self.busy_label.is_some() {
            return;
        }
        self.stop_live_preview(true);
        self.busy_label = Some("Sincronizando...".into());

        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let target_vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let target_pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);

        let filtered = self.filter_vid.is_some() || self.filter_pid.is_some();

        self.run_hid(move || {
            let mice = driver::detect_mice().unwrap_or_default();
            let _ = tx.send(WorkerResult::MiceScanned(mice.clone()));
            ctx.request_repaint();
            // A remembered mouse that was unplugged gives way to one that is there.
            let chosen = target_vid
                .zip(target_pid)
                .filter(|key| filtered || mice.iter().any(|m| (m.vendor_id, m.product_id) == *key))
                .or_else(|| {
                    // Prefer a mouse we are allowed to open.
                    mice.iter()
                        .find(|m| !driver::access_denied(&m.path))
                        .or_else(|| mice.first())
                        .map(|m| (m.vendor_id, m.product_id))
                });
            let vid = chosen.map(|(v, _)| v).or(target_vid);
            let pid = chosen.map(|(_, p)| p).or(target_pid);

            let info = if vid.is_none() && mice.is_empty() {
                Err(crate::error::MouseError::DeviceNotFound)
            } else {
                driver::open_mouse(vid, pid).and_then(|mut m| m.info())
            }
            .map_err(|e| format!("{e}"));

            let _ = tx.send(WorkerResult::Loaded {
                mice,
                selected_vid_pid: chosen,
                info,
            });
            ctx.request_repaint();
        });
    }

    /// Export or restore the VX6 raw memory on a worker thread.
    fn spawn_vx6_memory_op(&mut self, ctx: &egui::Context, op: Vx6MemOp) {
        if self.busy_label.is_some() || self.stale {
            return;
        }
        self.stop_live_preview(false);
        self.busy_label = Some(match &op {
            Vx6MemOp::Export(_) => "Exportando memória do mouse...".into(),
            Vx6MemOp::Restore(_) => "Restaurando backup na memória do mouse...".into(),
        });
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);
        self.writing = true;
        self.run_hid(move || {
            let run = || -> Result<(String, Option<DeviceInfo>), String> {
                let mut m = driver::open_mouse(vid, pid).map_err(|e| format!("{e}"))?;
                let msg = match &op {
                    Vx6MemOp::Export(path) => {
                        let dump = m.dump_memory().map_err(|e| format!("{e}"))?;
                        std::fs::write(path, &dump).map_err(|e| {
                            format!("não foi possível gravar '{}': {e}", path.display())
                        })?;
                        format!("Memória exportada ({} bytes) para '{}'.", dump.len(), path.display())
                    }
                    Vx6MemOp::Restore(path) => {
                        let data = std::fs::read(path).map_err(|e| {
                            format!("não foi possível ler '{}': {e}", path.display())
                        })?;
                        m.restore_memory(&data).map_err(|e| format!("{e}"))?;
                        format!(
                            "Backup '{}' gravado e verificado (o estado anterior virou o novo \"último backup\").",
                            path.display()
                        )
                    }
                };
                Ok((msg, m.info().ok()))
            };
            let (message, info) = match run() {
                Ok((m, i)) => (Ok(m), i),
                Err(e) => (Err(e), None),
            };
            let _ = tx.send(WorkerResult::MemoryOp { message, info });
            ctx.request_repaint();
        });
    }

    fn spawn_select_slot(&mut self, ctx: &egui::Context, sector: u16) {
        if self.busy_label.is_some() || self.stale {
            return;
        }
        self.stop_live_preview(false);
        self.busy_label = Some(format!("Trocando para slot {sector:#06x}..."));
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);

        self.writing = true;
        self.run_hid(move || {
            let info = driver::open_mouse(vid, pid)
                .and_then(|mut m| {
                    m.select_profile_slot(sector)?;
                    m.info()
                })
                .map_err(|e| format!("{e}"));
            let _ = tx.send(WorkerResult::SlotSwitched { sector, info });
            ctx.request_repaint();
        });
    }

    fn spawn_apply_profile(&mut self, ctx: &egui::Context, explicit_sector: Option<u16>) {
        if self.busy_label.is_some() || self.stale {
            return;
        }
        let Some(mut config) = self.build_profile_config() else {
            self.status = StatusBanner::Error(
                "Cor hex inválida ou nenhum slot de DPI habilitado.".into(),
            );
            return;
        };
        if let Some(sec) = explicit_sector {
            config.target_sector = Some(sec);
        }

        // Release preview HID thread before writing Flash (apply_onboard_profile restores Onboard Mode).
        self.stop_live_preview(false);
        self.busy_label = Some("Gravando no mouse...".into());

        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);
        let native = self.is_native_led().then(|| self.build_native_lighting());
        // X11: the button map (with macro repeat) and the timers are written only when changed.
        let mut x11_map = None;
        let mut power = None;
        if self.is_x11() {
            config.buttons = None;
            let mut map = self.x11_map.clone();
            for (slot, action) in map.actions.iter_mut().zip(&self.buttons) {
                *slot = action.clone();
            }
            x11_map = (map != self.x11_map_loaded).then_some(map);
            power = (self.device_info.as_ref().and_then(|i| i.power) != Some(self.power))
                .then_some(self.power);
        }

        self.writing = true;
        self.run_hid(move || {
            let applied_lighting = config.lighting;
            let result = driver::open_mouse(vid, pid)
                .and_then(|mut m| {
                    m.apply_onboard_profile(&config)?;
                    if let Some(nl) = &native {
                        m.set_native_lighting(nl)?;
                    }
                    if let Some(map) = &x11_map {
                        m.set_button_map(map)?;
                    }
                    if let Some(p) = &power {
                        m.set_power(p)?;
                    }
                    // `last_profile.toml` is the Logitech restore snapshot (0x8100/0x8081); other
                    // vendors keep their configuration in the mouse's own memory.
                    if driver::logitech_hidpp::is_logitech_driver(m.driver_name()) {
                        if let Err(e) = profiles::save_last_profile(&config) {
                            eprintln!("[mousectl][warn] falha ao salvar last_profile.toml: {e}");
                        }
                    }
                    m.info()
                })
                .map_err(|e| format!("{e}"));
            let _ = tx.send(WorkerResult::Saved {
                applied_lighting,
                info: result,
            });
            ctx.request_repaint();
        });
    }

    fn spawn_preview_rgb(&mut self, ctx: &egui::Context) {
        if self.busy_label.is_some() || self.stale {
            return;
        }
        let effect = self.build_lighting_effect();

        // If the unified 0x8081 streamer is already running, simply push the updated effect live!
        if let Some(session) = &self.live_preview {
            if let Ok(mut guard) = session.effect.lock() {
                *guard = effect;
            }
            self.is_previewing_rgb = true;
            return;
        }

        self.busy_label = Some("Iniciando prévia...".into());

        let shared_effect = Arc::new(Mutex::new(effect));
        let stop = Arc::new(AtomicBool::new(false));
        let restore_on_stop = Arc::new(AtomicBool::new(true));

        let effect_bg = Arc::clone(&shared_effect);
        let stop_bg = Arc::clone(&stop);
        let restore_bg = Arc::clone(&restore_on_stop);
        let started = Arc::new(Mutex::new(None));
        let started_bg = Arc::clone(&started);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);
        let committed = self.committed_lighting();

        let stopping = std::mem::take(&mut self.preview_stopping);
        let join = std::thread::spawn(move || {
            for preview in stopping {
                let _ = preview.join();
            }
            let mut mouse = match driver::open_mouse(vid, pid) {
                Ok(m) => m,
                Err(e) => {
                    let _ = tx.send(WorkerResult::LiveRgbApplied(Err(format!("{e}"))));
                    ctx.request_repaint();
                    return;
                }
            };

            if let Err(e) = mouse.enter_rgb_preview_session() {
                let _ = tx.send(WorkerResult::LiveRgbApplied(Err(format!("{e}"))));
                ctx.request_repaint();
                return;
            }

            let start = Instant::now();
            if let Ok(mut g) = started_bg.lock() {
                *g = Some(start);
            }
            let initial_effect = effect_bg
                .lock()
                .map(|g| *g)
                .unwrap_or(LightingEffect::Off);
            let initial_zones = compute_effect_zones_rgb(initial_effect, 0.0);

            if let Err(e) = mouse.send_rgb_zones_frame(initial_zones) {
                let _ = mouse.finish_preview(committed);
                let _ = tx.send(WorkerResult::LiveRgbApplied(Err(format!("{e}"))));
                ctx.request_repaint();
                return;
            }
            // Confirm latch once more after 35ms in case MCU finished Host Mode transition just now.
            std::thread::sleep(Duration::from_millis(35));
            let _ = mouse.send_rgb_zones_frame(initial_zones);

            let _ = tx.send(WorkerResult::LiveRgbApplied(Ok(())));
            ctx.request_repaint();

            let mut last_sent: Option<[RgbColor; 3]> = Some(initial_zones);
            let frame_period = Duration::from_millis(33); // ~30 FPS

            while !stop_bg.load(Ordering::Relaxed) {
                let tick_start = Instant::now();
                let cur_effect = effect_bg
                    .lock()
                    .map(|g| *g)
                    .unwrap_or(LightingEffect::Off);
                let animated = matches!(
                    cur_effect,
                    LightingEffect::Breathing { .. }
                        | LightingEffect::Cycle { .. }
                        | LightingEffect::ColorWave { .. }
                );
                let zones = compute_effect_zones_rgb(cur_effect, start.elapsed().as_secs_f32());

                if animated || last_sent != Some(zones) {
                    if let Err(e) = mouse.send_rgb_zones_frame(zones) {
                        eprintln!("[mousectl][diag] erro ao enviar frame 0x8081 na prévia: {e}");
                    } else {
                        last_sent = Some(zones);
                    }
                }

                let elapsed = tick_start.elapsed();
                if elapsed < frame_period {
                    let wait = frame_period - elapsed;
                    std::thread::sleep(wait);
                }
            }

            if restore_bg.load(Ordering::Relaxed) {
                let _ = mouse.finish_preview(committed);
            }
        });

        self.live_preview = Some(LivePreviewSession {
            effect: shared_effect,
            stop,
            restore_on_stop,
            started,
            join: Some(join),
        });
    }

    fn spawn_restore_onboard(&mut self, ctx: &egui::Context) {
        if self.busy_label.is_some() || self.stale {
            return;
        }
        // Stop streamer & restore Onboard Mode cleanly on its open handle, then refresh info.
        let committed = self.committed_lighting();
        self.stop_live_preview(true);
        self.busy_label = Some("Restaurando modo Onboard...".into());

        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);

        self.writing = true;
        self.run_hid(move || {
            let result = driver::open_mouse(vid, pid)
                .and_then(|mut m| {
                    m.finish_preview(committed)?;
                    m.info()
                })
                .map_err(|e| format!("{e}"));
            let _ = tx.send(WorkerResult::ModeChanged {
                onboard: true,
                result,
            });
            ctx.request_repaint();
        });
    }

    fn spawn_toggle_mode(&mut self, ctx: &egui::Context, onboard: bool) {
        if self.busy_label.is_some() || self.stale {
            return;
        }
        let committed = self.committed_lighting();
        self.stop_live_preview(false);
        self.busy_label = Some(if onboard {
            "Ativando modo Onboard...".into()
        } else {
            "Ativando modo Host...".into()
        });

        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);

        self.writing = true;
        self.run_hid(move || {
            let result = driver::open_mouse(vid, pid)
                .and_then(|mut m| {
                    if onboard {
                        // Back to Onboard must not drop the RAM-only 3-Zone palette.
                        m.finish_preview(committed)?;
                    } else {
                        m.set_onboard_mode(false)?;
                    }
                    m.info()
                })
                .map_err(|e| format!("{e}"));
            let _ = tx.send(WorkerResult::ModeChanged { onboard, result });
            ctx.request_repaint();
        });
    }

    fn sync_from_device_info(&mut self, info: &DeviceInfo) {
        let (dpi_min, dpi_max) = info.dpi_range;
        let snap = |dpi: u16| -> u16 {
            if driver::oem_1d57::models::is_oem_driver(&info.driver) {
                driver::oem_1d57::snap_dpi_by_driver(&info.driver, dpi)
            } else if info.driver == "fantech-vx6" {
                driver::fantech_vx6::snap_dpi(dpi)
            } else {
                dpi
            }
        };
        // The previously selected mouse may have had a G-Shift layer / more buttons.
        if !info.caps.supports_g_shift() {
            self.button_layer = ButtonLayerUi::Primary;
        }
        self.selected_button = self.selected_button.min(info.caps.button_count.saturating_sub(1));
        if !info.caps.supports_three_zone() && self.rgb_mode == RgbModeUi::ThreeZone {
            self.rgb_mode = RgbModeUi::Fixed;
        }
        if self.section == NavSection::Lighting
            && !info.caps.supports_free_rgb_color()
            && !info.caps.supports_native_lighting()
        {
            self.section = NavSection::Performance;
        }
        if info.battery.is_some() {
            self.battery = info.battery;
        } else if !info.caps.supports_battery()
            && !driver::oem_1d57::models::is_oem_driver(&info.driver)
        {
            self.battery = None;
        }
        if driver::oem_1d57::models::is_oem_driver(&info.driver) {
            match ButtonMap::load(&ButtonMap::cache_path()) {
                Ok(map) => {
                    self.x11_map = map.unwrap_or_else(ButtonMap::factory);
                    self.x11_map_loaded = self.x11_map.clone();
                }
                Err(e) => self.status = StatusBanner::Error(e.to_string()),
            }
            self.power = info.power.unwrap_or_default();
        }
        if let Some(n) = info.native_led {
            self.native_mode = n.mode;
            self.native_speed = n.speed;
            self.native_brightness = n.brightness;
            self.native_color_mask = n.color_mask;
            self.rgb_mode = if is_off_mode(&info.caps, n.mode) {
                RgbModeUi::Off
            } else {
                RgbModeUi::Cycle
            };
        }

        if !info.dpi_stages.is_empty() {
            for (i, slot) in self.dpi_slots.iter_mut().enumerate() {
                if let Some(&dpi) = info.dpi_stages.get(i) {
                    slot.enabled = true;
                    slot.dpi = snap(dpi.clamp(dpi_min, dpi_max));
                } else {
                    slot.enabled = false;
                    slot.dpi = snap(DEFAULT_SLOT_DPIS[i].clamp(dpi_min, dpi_max));
                }
            }
            let def = info.default_dpi_index.unwrap_or(0) as usize;
            self.default_slot = if def < info.dpi_stages.len() { def } else { 0 };
            let shift = info.dpi_shift_index.unwrap_or(0) as usize;
            self.dpi_shift_slot = if shift < info.dpi_stages.len() { shift } else { 0 };
        } else if let Some(cur) = info.current_dpi {
            self.dpi_slots[0] = DpiSlotUi {
                enabled: true,
                dpi: cur.clamp(dpi_min, dpi_max),
            };
            for i in 1..MAX_DPI_SLOTS {
                self.dpi_slots[i].enabled = false;
            }
            self.default_slot = 0;
            self.dpi_shift_slot = 0;
        }

        if let Some(hz) = info.polling_rate_hz {
            self.polling_rate_hz = hz;
        }

        let min_btn_len = info.caps.button_count.max(6);
        if !info.buttons.is_empty() {
            self.buttons = info.buttons.clone();
            let defaults = driver::default_logitech_buttons(min_btn_len);
            while self.buttons.len() < min_btn_len {
                self.buttons.push(defaults[self.buttons.len()].clone());
            }
        }
        if !info.g_shift_buttons.is_empty() {
            self.g_shift_buttons = info.g_shift_buttons.clone();
            while self.g_shift_buttons.len() < min_btn_len {
                self.g_shift_buttons.push(ButtonAction::Disabled);
            }
        }

        if let Some(effect) = info.lighting_effect {
            self.apply_lighting_to_ui(effect);
        }
        self.apply_idle_to_ui(info.idle_lighting);

        self.target_flash_sector = info.active_profile_sector.map(|s| {
            if s >= 0x0100 { 0x0001 } else { s }
        });

        self.has_unsaved_changes = false;
    }

    fn load_profile_config_into_ui(&mut self, config: &OnboardProfileConfig) {
        let (dpi_min, dpi_max) = self
            .device_info
            .as_ref()
            .map(|i| i.dpi_range)
            .unwrap_or((200, 8000));
        let snap = |dpi: u16| -> u16 {
            if let Some(driver) = self.device_info.as_ref().map(|i| i.driver.as_str()) {
                if driver::oem_1d57::models::is_oem_driver(driver) {
                    return driver::oem_1d57::snap_dpi_by_driver(driver, dpi);
                }
                if driver == "fantech-vx6" {
                    return driver::fantech_vx6::snap_dpi(dpi);
                }
            }
            dpi
        };

        for (i, slot) in self.dpi_slots.iter_mut().enumerate() {
            if let Some(&dpi) = config.dpi_stages.get(i) {
                slot.enabled = true;
                slot.dpi = snap(dpi.clamp(dpi_min, dpi_max));
            } else {
                slot.enabled = false;
                slot.dpi = snap(DEFAULT_SLOT_DPIS[i].clamp(dpi_min, dpi_max));
            }
        }
        let max_idx = config.dpi_stages.len().saturating_sub(1);
        self.default_slot = (config.default_dpi_index as usize).min(max_idx);
        self.dpi_shift_slot = (config.dpi_shift_index as usize).min(max_idx);
        self.polling_rate_hz = config.polling_rate_hz;
        self.apply_lighting_to_ui(config.lighting);
        self.apply_idle_to_ui(config.idle_lighting);

        if let Some(btns) = &config.buttons {
            self.buttons = btns.clone();
            let defaults = default_g203_buttons();
            while self.buttons.len() < 6 {
                self.buttons.push(defaults[self.buttons.len()].clone());
            }
        }
        if let Some(gs) = &config.g_shift_buttons {
            self.g_shift_buttons = gs.clone();
            while self.g_shift_buttons.len() < 6 {
                self.g_shift_buttons.push(ButtonAction::Disabled);
            }
        }
        self.has_unsaved_changes = true;
    }

    fn apply_idle_to_ui(&mut self, idle: IdleLightingMode) {
        match idle {
            IdleLightingMode::DimHalf => self.idle_mode = IdleModeUi::DimHalf,
            IdleLightingMode::Off => self.idle_mode = IdleModeUi::Off,
            IdleLightingMode::Keep => self.idle_mode = IdleModeUi::Keep,
            IdleLightingMode::Custom(c) => {
                self.idle_mode = IdleModeUi::Custom;
                self.idle_custom_color = Color32::from_rgb(c.r, c.g, c.b);
            }
        }
    }

    fn build_idle_mode(&self) -> IdleLightingMode {
        match self.idle_mode {
            IdleModeUi::DimHalf => IdleLightingMode::DimHalf,
            IdleModeUi::Off => IdleLightingMode::Off,
            IdleModeUi::Keep => IdleLightingMode::Keep,
            IdleModeUi::Custom => IdleLightingMode::Custom(RgbColor::new(
                self.idle_custom_color.r(),
                self.idle_custom_color.g(),
                self.idle_custom_color.b(),
            )),
        }
    }

    fn apply_lighting_to_ui(&mut self, effect: LightingEffect) {
        match effect {
            LightingEffect::Off => {
                self.rgb_mode = RgbModeUi::Off;
            }
            LightingEffect::Fixed { color } => {
                self.rgb_mode = RgbModeUi::Fixed;
                self.set_color_from_rgb(color);
            }
            LightingEffect::Breathing {
                color,
                period_ms,
                brightness,
            } => {
                self.rgb_mode = RgbModeUi::Breathing;
                self.set_color_from_rgb(color);
                self.rgb_period_ms = period_ms.clamp(1000, 20000);
                self.rgb_brightness = brightness.min(100);
            }
            LightingEffect::Cycle {
                period_ms,
                brightness,
            } => {
                self.rgb_mode = RgbModeUi::Cycle;
                self.rgb_period_ms = period_ms.clamp(1000, 20000);
                self.rgb_brightness = brightness.min(100);
            }
            LightingEffect::ColorWave {
                period_ms,
                brightness,
                direction,
            } => {
                self.rgb_mode = RgbModeUi::ColorWave;
                self.rgb_period_ms = period_ms.clamp(1000, 20000);
                self.rgb_brightness = brightness.min(100);
                self.rgb_wave_direction = direction;
            }
            LightingEffect::ThreeZone {
                left,
                center,
                right,
            } => {
                self.rgb_mode = RgbModeUi::ThreeZone;
                let cols = [left, center, right];
                for i in 0..3 {
                    self.rgb_zones[i] = Color32::from_rgb(cols[i].r, cols[i].g, cols[i].b);
                    self.rgb_zone_hex[i] = cols[i].to_string();
                }
            }
        }
    }

    fn set_color_from_rgb(&mut self, color: RgbColor) {
        self.rgb_color = Color32::from_rgb(color.r, color.g, color.b);
        self.hex_input = format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b);
        self.hex_valid = true;
    }

    fn set_zone_color_from_rgb(&mut self, zone: usize, color: RgbColor) {
        self.rgb_zones[zone] = Color32::from_rgb(color.r, color.g, color.b);
        self.rgb_zone_hex[zone] = format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b);
    }

    fn build_lighting_effect(&self) -> LightingEffect {
        let color = RgbColor::new(self.rgb_color.r(), self.rgb_color.g(), self.rgb_color.b());
        match self.rgb_mode {
            RgbModeUi::Off => LightingEffect::Off,
            RgbModeUi::Fixed => LightingEffect::Fixed { color },
            RgbModeUi::Breathing => LightingEffect::Breathing {
                color,
                period_ms: self.rgb_period_ms,
                brightness: self.rgb_brightness,
            },
            RgbModeUi::Cycle => LightingEffect::Cycle {
                period_ms: self.rgb_period_ms,
                brightness: self.rgb_brightness,
            },
            RgbModeUi::ColorWave => LightingEffect::ColorWave {
                period_ms: self.rgb_period_ms,
                brightness: self.rgb_brightness,
                direction: self.rgb_wave_direction,
            },
            RgbModeUi::ThreeZone => LightingEffect::ThreeZone {
                left: RgbColor::new(
                    self.rgb_zones[0].r(),
                    self.rgb_zones[0].g(),
                    self.rgb_zones[0].b(),
                ),
                center: RgbColor::new(
                    self.rgb_zones[1].r(),
                    self.rgb_zones[1].g(),
                    self.rgb_zones[1].b(),
                ),
                right: RgbColor::new(
                    self.rgb_zones[2].r(),
                    self.rgb_zones[2].g(),
                    self.rgb_zones[2].b(),
                ),
            },
        }
    }

    fn build_profile_config(&self) -> Option<OnboardProfileConfig> {
        let caps = self.caps();
        if caps.supports_free_rgb_color()
            && matches!(self.rgb_mode, RgbModeUi::Fixed | RgbModeUi::Breathing)
            && !self.hex_valid
        {
            return None;
        }
        let mut stages = Vec::with_capacity(MAX_DPI_SLOTS);
        let mut default_idx: usize = 0;
        let mut shift_idx: usize = 0;

        for (i, slot) in self.dpi_slots.iter().enumerate().take(self.slot_count()) {
            if slot.enabled {
                if i == self.default_slot {
                    default_idx = stages.len();
                }
                if i == self.dpi_shift_slot {
                    shift_idx = stages.len();
                }
                stages.push(slot.dpi);
            }
        }
        if stages.is_empty() {
            return None;
        }
        Some(OnboardProfileConfig {
            target_sector: self.target_flash_sector,
            dpi_stages: stages,
            default_dpi_index: default_idx as u8,
            dpi_shift_index: shift_idx as u8,
            polling_rate_hz: self.polling_rate_hz,
            lighting: if caps.supports_native_lighting() {
                // Native-LED mice take their effect from `NativeLighting`; only "off" is generic.
                if self.native_off() {
                    LightingEffect::Off
                } else {
                    let c = self.rgb_color;
                    LightingEffect::Fixed {
                        color: if self.is_x11() {
                            RgbColor::new(c.r(), c.g(), c.b())
                        } else {
                            RgbColor::new(255, 255, 255)
                        },
                    }
                }
            } else if !caps.supports_free_rgb_color() {
                LightingEffect::Off
            } else {
                self.build_lighting_effect()
            },
            idle_lighting: self.build_idle_mode(),
            buttons: Some(
                self.buttons
                    .iter()
                    .take(caps.button_count)
                    .cloned()
                    .collect(),
            ),
            g_shift_buttons: caps
                .supports_g_shift()
                .then(|| self.g_shift_buttons.clone()),
        })
    }

    fn art_model(&self) -> MouseModel {
        if self.is_x11() {
            MouseModel::AttackSharkX11
        } else if self.is_native_led() {
            MouseModel::FantechVx6
        } else {
            MouseModel::LogitechG203
        }
    }

    /// Seconds driving the on-screen LED simulation. While the live `0x8081` preview runs it is
    /// the streamer's own clock, so the drawing and the physical LEDs stay in step.
    fn sim_time(&self, ctx: &egui::Context) -> f32 {
        if self.is_previewing_rgb {
            if let Some(started) = self
                .live_preview
                .as_ref()
                .and_then(|s| s.started.lock().ok().and_then(|g| *g))
            {
                return started.elapsed().as_secs_f32();
            }
        }
        ctx.input(|i| i.time) as f32
    }

    /// LED frame for the mouse drawing (also schedules smooth ~60 FPS repaints when animated).
    fn compute_led_frame(&self, ctx: &egui::Context) -> LedFrame {
        let t = self.sim_time(ctx);
        let animated;
        let frame = if !self.caps().supports_free_rgb_color() && !self.caps().supports_native_lighting()
        {
            animated = false;
            LedFrame::off()
        } else if self.is_x11() {
            if !self.is_native_led() {
                animated = false;
                LedFrame::off()
            } else {
                let mode = self.native_mode_name();
                animated = !matches!(mode, "off" | "static" | "static-dpi");
                led_sim::x11_frame(
                    mode,
                    self.rgb_color,
                    self.native_speed,
                    self.native_brightness,
                    t,
                )
            }
        } else if self.is_native_led() {
            let mode = self.native_mode_name();
            animated = led_sim::vx6_is_animated(mode);
            led_sim::vx6_frame(
                mode,
                self.native_speed,
                self.native_brightness,
                self.native_color_mask,
                t,
            )
        } else {
            let effect = self.build_lighting_effect();
            animated = led_sim::g203_is_animated(&effect);
            led_sim::g203_frame(effect, t)
        };
        if animated {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        frame
    }

    fn poll_worker(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            if let WorkerResult::Battery(level) = msg {
                self.battery_running = false;
                if level.is_some() {
                    self.battery = level;
                    if !self.stale {
                        self.save_cache();
                    }
                }
                continue;
            }
            if let WorkerResult::MiceScanned(mice) = msg {
                // Background USB scan: not a user operation, so it must not clear the spinner.
                self.mouse_scan_running = false;
                self.last_mouse_scan = Instant::now();
                if self.selected_vid_pid.is_none() && self.busy_label.is_some() {
                    self.selected_vid_pid = mice.first().map(|m| (m.vendor_id, m.product_id));
                }
                self.detected_mice = mice;
                continue;
            }
            self.busy_label = None;
            self.writing = false;
            let mut fresh = false;
            match msg {
                WorkerResult::Loaded {
                    mice,
                    selected_vid_pid,
                    info,
                } => {
                    self.detected_mice = mice;
                    self.selected_vid_pid = selected_vid_pid;
                    self.is_previewing_rgb = false;
                    self.no_access = info.as_ref().err().and_then(|_| {
                        self.detected_mice
                            .iter()
                            .filter(|m| Some((m.vendor_id, m.product_id)) == selected_vid_pid)
                            .find(|m| driver::access_denied(&m.path))
                            .map(|m| m.path.clone())
                    });
                    match info {
                        Ok(dev_info) => {
                            self.sync_from_device_info(&dev_info);
                            // If last_profile.toml holds a ThreeZone profile whose Flash fallback
                            // matches the device's current Fixed color, restore the 3-zone palette in UI.
                            if let Some(LightingEffect::Fixed { color: flash_col }) =
                                dev_info.lighting_effect
                            {
                                if let Ok((_, last_cfg)) = profiles::load_last_profile(None) {
                                    if let LightingEffect::ThreeZone {
                                        left,
                                        center,
                                        right,
                                    } = last_cfg.lighting
                                    {
                                        if three_zone_primary_color(left, center, right)
                                            == flash_col
                                        {
                                            self.rgb_zones = [
                                                Color32::from_rgb(left.r, left.g, left.b),
                                                Color32::from_rgb(center.r, center.g, center.b),
                                                Color32::from_rgb(right.r, right.g, right.b),
                                            ];
                                            self.rgb_zone_hex = [
                                                left.to_string(),
                                                center.to_string(),
                                                right.to_string(),
                                            ];
                                        }
                                    }
                                }
                            }
                            self.status = StatusBanner::Success("Sincronizado com o mouse".into());
                            self.device_info = Some(dev_info);
                            self.stale = false;
                            fresh = true;
                        }
                        Err(err) => {
                            // Keep showing the cached state of a mouse that is plugged in but silent.
                            let shown = self.device_info.as_ref().is_some_and(|i| {
                                Some((i.vendor_id, i.product_id)) == self.selected_vid_pid
                                    && self.detected_mice.iter().any(|m| {
                                        (m.vendor_id, m.product_id) == (i.vendor_id, i.product_id)
                                    })
                            });
                            self.stale = shown;
                            if !shown {
                                self.device_info = None;
                            }
                            self.status = StatusBanner::Error(if self.no_access.is_some() {
                                "Sem permissão para acessar o mouse (regra udev ausente)".into()
                            } else if shown {
                                format!("Mouse sem resposta: {err}")
                            } else {
                                format!("Falha ao abrir mouse: {err} (verifique USB e 70-mousectl.rules)")
                            });
                        }
                    }
                }
                WorkerResult::Saved {
                    applied_lighting,
                    info,
                } => match info {
                    Ok(dev_info) => {
                        self.is_previewing_rgb = false;
                        self.sync_from_device_info(&dev_info);
                        let slot = dev_info
                            .active_profile_sector
                            .map(|s| format!(" (slot {s})"))
                            .unwrap_or_default();
                        if let LightingEffect::ThreeZone {
                            left,
                            center,
                            right,
                        } = applied_lighting
                        {
                            let fallback = three_zone_primary_color(left, center, right);
                            self.rgb_mode = RgbModeUi::ThreeZone;
                            self.rgb_zones = [
                                Color32::from_rgb(left.r, left.g, left.b),
                                Color32::from_rgb(center.r, center.g, center.b),
                                Color32::from_rgb(right.r, right.g, right.b),
                            ];
                            self.rgb_zone_hex =
                                [left.to_string(), center.to_string(), right.to_string()];
                            self.status = StatusBanner::Success(format!(
                                "Salvo{slot} + 3 zonas (fallback {fallback})"
                            ));
                        } else {
                            self.status =
                                StatusBanner::Success(format!("Salvo e verificado no mouse{slot}"));
                        }
                        self.device_info = Some(dev_info);
                        fresh = true;
                    }
                    Err(err) => {
                        self.status = StatusBanner::Error(format!(
                            "Erro ao gravar na memória interna: {err}"
                        ));
                    }
                },
                WorkerResult::SlotSwitched { sector, info } => match info {
                    Ok(dev_info) => {
                        self.is_previewing_rgb = false;
                        self.sync_from_device_info(&dev_info);
                        self.status = StatusBanner::Success(format!("Slot {sector} ativado"));
                        self.device_info = Some(dev_info);
                        fresh = true;
                    }
                    Err(err) => {
                        self.status = StatusBanner::Error(format!(
                            "Erro ao trocar slot {sector:#06x}: {err}"
                        ));
                    }
                },
                WorkerResult::MiceScanned(_) | WorkerResult::Battery(_) => {}
                WorkerResult::MemoryOp { message, info } => {
                    self.pending_restore = None;
                    if let Some(dev_info) = info {
                        self.sync_from_device_info(&dev_info);
                        self.device_info = Some(dev_info);
                        fresh = true;
                    }
                    self.status = match message {
                        Ok(m) => StatusBanner::Success(m),
                        Err(e) => StatusBanner::Error(e),
                    };
                }
                WorkerResult::LiveRgbApplied(res) => match res {
                    Ok(()) => {
                        self.is_previewing_rgb = true;
                        if let Some(info) = self.device_info.as_mut() {
                            info.onboard_mode = Some(false);
                        }
                        self.status =
                            StatusBanner::Preview("ao vivo, sem gravar na Flash".into());
                    }
                    Err(err) => {
                        self.stop_live_preview(false);
                        self.status = StatusBanner::Error(format!(
                            "Falha na pré-visualização RGB: {err}"
                        ));
                    }
                },
                WorkerResult::ModeChanged { onboard, result } => match result {
                    Ok(dev_info) => {
                        if onboard {
                            self.is_previewing_rgb = false;
                        }
                        self.device_info = Some(dev_info);
                        fresh = true;
                        self.status = StatusBanner::Success(format!(
                            "Modo de memória: {}",
                            if onboard { "Onboard" } else { "Host" }
                        ));
                    }
                    Err(err) => {
                        self.status = StatusBanner::Error(format!(
                            "Erro ao alternar modo de memória: {err}"
                        ));
                    }
                },
            }
            if fresh {
                self.save_cache();
            }
        }
    }

    /// Device card(s) at the top of the sidebar: manufacturer badge, VID:PID, connection status and
    /// one-click switching when several supported mice are plugged in at once.
    fn draw_mouse_picker(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        const FANTECH_RED: Color32 = Color32::from_rgb(228, 0, 43);
        let busy = self.busy_label.is_some();
        let n = self.detected_mice.len();
        ui.label(
            RichText::new(if n >= 2 {
                format!("Mouses conectados ({n})")
            } else {
                "Mouse conectado".to_string()
            })
            .size(11.0)
            .color(COLOR_MUTED),
        );
        let mut newly_selected = None;
        let mut newly_selected_oem_model: Option<driver::oem_1d57::models::OemModel> = None;
        for m in &self.detected_mice {
            let key = (m.vendor_id, m.product_id);
            let active = self.selected_vid_pid == Some(key);
            let fantech = m.driver_name == "fantech-vx6";
            let delux = driver::oem_1d57::models::is_delux_driver(m.driver_name);
            let x11 = driver::oem_1d57::models::is_oem_driver(m.driver_name);
            let (name, initial, vcol) = if delux {
                (m.model_hint, "D", COLOR_WARN)
            } else if x11 {
                (m.model_hint, "X", COLOR_WARN)
            } else if fantech {
                ("Phantom II VX6", "F", FANTECH_RED)
            } else {
                (m.model_hint, "G", COLOR_ACCENT)
            };
            let (status, scol) = if active && busy {
                ("Sincronizando...", COLOR_WARN)
            } else if active && self.device_info.is_some() && !self.stale {
                ("Conectado", COLOR_SUCCESS)
            } else {
                ("Sem resposta", COLOR_ERROR)
            };
            let battery = self
                .battery
                .filter(|_| active && (x11 || self.caps().supports_battery()));
            let height = match (active, battery) {
                (false, _) => 34.0,
                (true, None) => 52.0,
                (true, Some(_)) => 76.0,
            };
            let (rect, resp) =
                ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
            let serial = self
                .device_info
                .as_ref()
                .filter(|_| active)
                .and_then(|d| d.serial.clone())
                .filter(|s| !s.is_empty())
                .map(|s| format!(" • serial {s}"))
                .unwrap_or_default();
            let resp = resp.on_hover_text(format!(
                "{} ({:04x}:{:04x}){serial}{}",
                m.product_string,
                m.vendor_id,
                m.product_id,
                if active { "" } else { " — clique para trocar de mouse" }
            ));
            if resp.clicked() && !active && !busy {
                newly_selected = Some(key);
            }
            let p = ui.painter();
            p.rect(
                rect,
                CornerRadius::same(theme::CARD_RADIUS),
                if resp.hovered() && !busy && !active {
                    theme::HOVER
                } else {
                    COLOR_CARD
                },
                Stroke::new(1.0_f32, if active { COLOR_ACCENT } else { COLOR_BORDER }),
                StrokeKind::Inside,
            );
            let (icon_y, icon_size) = if active { (26.0, 28.0) } else { (17.0, 22.0) };
            let icon = Rect::from_center_size(
                pos2(rect.left() + 24.0, rect.top() + icon_y),
                Vec2::splat(icon_size),
            );
            p.rect_filled(icon, CornerRadius::same(theme::RADIUS), vcol.gamma_multiply(0.18));
            p.text(icon.center(), Align2::CENTER_CENTER, initial, FontId::proportional(14.0), vcol);
            let x = rect.left() + 46.0;
            if !active {
                p.text(
                    pos2(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    name,
                    FontId::proportional(13.0),
                    COLOR_MUTED,
                );
                continue;
            }
            p.text(
                pos2(x, rect.top() + 9.0),
                Align2::LEFT_TOP,
                name,
                FontId::proportional(13.5),
                COLOR_TEXT,
            );
            p.circle_filled(pos2(x + 3.5, rect.top() + 36.0), 3.5, scol);
            p.text(
                pos2(x + 12.0, rect.top() + 36.0),
                Align2::LEFT_CENTER,
                status,
                FontId::proportional(11.5),
                scol,
            );
            if let Some(b) = battery {
                let row = Rect::from_min_max(
                    pos2(rect.left() + 12.0, rect.bottom() - 25.0),
                    pos2(rect.right() - 12.0, rect.bottom() - 7.0),
                );
                theme::battery(p, row, b.percent, b.charging);
            }
            if m.vendor_id == driver::oem_1d57::models::VID
                && m.product_id == driver::oem_1d57::models::PID_DONGLE
                && !driver::oem_1d57::is_dongle_hw_confirmed()
            {
                let current_model = self
                    .device_info
                    .as_ref()
                    .and_then(|i| driver::oem_1d57::models::ModelSpec::from_driver_name(&i.driver))
                    .map(|s| s.model)
                    .or_else(driver::oem_1d57::preferred_model)
                    .or_else(|| {
                        driver::oem_1d57::models::ModelSpec::from_driver_name(m.driver_name)
                            .map(|s| s.model)
                    })
                    .unwrap_or(driver::oem_1d57::models::OemModel::X11);
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Modelo (1d57:fa60):")
                        .size(10.5)
                        .color(COLOR_MUTED),
                );
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for model in driver::oem_1d57::models::OemModel::ALL {
                            let selected = current_model == model;
                            if ui
                                .selectable_label(
                                    selected,
                                    RichText::new(model.short_label()).size(10.5),
                                )
                                .clicked()
                                && !selected
                            {
                                newly_selected_oem_model = Some(model);
                            }
                        }
                    });
                });
            }
        }
        if let Some(model) = newly_selected_oem_model {
            driver::oem_1d57::set_preferred_model(Some(model));
            cache::save_dongle_model(
                &profiles::default_config_dir(),
                driver::oem_1d57::models::VID,
                driver::oem_1d57::models::PID_DONGLE,
                model,
            );
            self.battery = None;
            self.battery_polled = None;
            self.device_info = None;
            self.stale = false;
            self.spawn_refresh(ctx);
        }
        if let Some(key) = newly_selected {
            self.selected_vid_pid = Some(key);
            self.battery = None;
            self.battery_polled = None;
            if !self.restore_cache(Some(key)) {
                self.device_info = None;
                self.stale = false;
            }
            self.spawn_refresh(ctx);
        }
    }

    /// Left fixed navigation sidebar (G HUB style) with custom vector icons + device status.
    fn draw_left_sidebar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, zones: [Color32; 3]) {
        ui.add_space(4.0);

        // Brand logo header
        ui.horizontal(|ui| {
            let (logo_rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(logo_rect, CornerRadius::same(7), COLOR_ACCENT_DIM);
            p.rect_stroke(
                logo_rect,
                CornerRadius::same(7),
                Stroke::new(1.2_f32, COLOR_ACCENT),
                StrokeKind::Inside,
            );
            p.text(
                logo_rect.center(),
                Align2::CENTER_CENTER,
                "m",
                FontId::proportional(16.0),
                COLOR_ACCENT,
            );

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(
                    RichText::new("mousectl")
                        .size(16.0)
                        .strong()
                        .color(COLOR_TEXT),
                );
                ui.label(
                    RichText::new("memória do mouse")
                        .size(10.5)
                        .color(COLOR_MUTED),
                );
            });
        });

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        // Mouse picker: always visible at the top whenever 2+ supported mice are connected.
        if self.detected_mice.is_empty() && self.busy_label.is_some() {
            placeholder(ui, 52.0);
            ui.add_space(8.0);
        }
        if !self.detected_mice.is_empty() {
            self.draw_mouse_picker(ui, ctx);
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
        }

        // Navigation items
        let nav_caps = self.caps();
        ui.spacing_mut().item_spacing.y = 2.0;
        for nav in NavSection::ALL {
            if nav == NavSection::Lighting
                && !nav_caps.supports_free_rgb_color()
                && !nav_caps.supports_native_lighting()
            {
                continue;
            }
            let active = self.section == nav;
            let (rect, resp) = ui.allocate_exact_size(
                vec2(ui.available_width(), 46.0),
                Sense::click(),
            );
            let hovered = resp.hovered();
            if resp.clicked() {
                self.section = nav;
            }

            let p = ui.painter();
            let bg = if active {
                COLOR_CARD
            } else if hovered {
                theme::INSET
            } else {
                Color32::TRANSPARENT
            };
            p.rect_filled(rect, CornerRadius::same(9), bg);

            if active {
                let bar = Rect::from_min_size(
                    pos2(rect.left() + 2.0, rect.top() + 9.0),
                    vec2(3.5, rect.height() - 18.0),
                );
                p.rect_filled(bar, CornerRadius::same(2), COLOR_ACCENT);
            }

            let icon_center = pos2(rect.left() + 24.0, rect.center().y);
            let icon_color = if active {
                COLOR_ACCENT
            } else if hovered {
                COLOR_TEXT
            } else {
                COLOR_MUTED
            };
            draw_nav_icon(p, nav, icon_center, icon_color, zones);

            p.text(
                pos2(rect.left() + 44.0, rect.top() + 8.0),
                Align2::LEFT_TOP,
                nav.title(&nav_caps),
                FontId::proportional(13.0),
                if active { COLOR_ACCENT } else { COLOR_TEXT },
            );
            p.text(
                pos2(rect.left() + 44.0, rect.top() + 26.0),
                Align2::LEFT_TOP,
                nav.subtitle(&nav_caps),
                FontId::proportional(10.5),
                COLOR_MUTED,
            );
            ui.add_space(2.0);
        }

        // Bottom device info card inside sidebar
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            let busy = self.busy_label.is_some();

            Frame::new()
                .fill(COLOR_CARD)
                .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());

                    // Refresh button
                    if ui
                        .add_enabled(
                            !busy,
                            egui::Button::new("Recarregar Mouse")
                                .min_size(vec2(ui.available_width(), 28.0)),
                        )
                        .clicked()
                    {
                        self.spawn_refresh(ctx);
                    }

                    ui.add_space(6.0);

                    // Memory mode switch
                    // The X11 only has onboard mode, so there is nothing to switch.
                    let mode = self.device_info.as_ref().and_then(|i| i.onboard_mode);
                    if let Some(onboard) = mode.filter(|_| !self.is_x11()) {
                        let (label, bg, fg) = if self.is_previewing_rgb {
                            ("Prévia (Host temp.)", COLOR_WARN_BG, COLOR_WARN)
                        } else if onboard {
                            ("Memória: Onboard", COLOR_SUCCESS_BG, COLOR_SUCCESS)
                        } else {
                            ("Memória: Host", COLOR_WARN_BG, COLOR_WARN)
                        };
                        let btn = egui::Button::new(
                            RichText::new(label).size(11.5).strong().color(fg),
                        )
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, fg.gamma_multiply(0.55)))
                        .min_size(vec2(ui.available_width(), 26.0));
                        if ui
                            .add_enabled(!busy && !self.stale, btn)
                            .on_hover_text(if self.is_previewing_rgb {
                                "Clique para sair da pré-visualização e voltar ao modo Onboard"
                            } else {
                                "Alternar modo Onboard / Host"
                            })
                            .clicked()
                        {
                            if self.is_previewing_rgb {
                                self.spawn_restore_onboard(ctx);
                            } else {
                                self.spawn_toggle_mode(ctx, !onboard);
                            }
                        }
                        ui.add_space(6.0);
                    }

                    // Connection status + serial live in the device card at the top.
                    if self.device_info.is_none() && !busy {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 4.0, COLOR_ERROR);
                            ui.label(
                                RichText::new("Desconectado")
                                    .size(11.5)
                                    .strong()
                                    .color(COLOR_ERROR),
                            );
                        });
                    }
                });
        });
    }

    /// Always-visible illuminated G203 Hero Stage with dynamic RGB glow, onboard slot chips,
    /// interactive button hotspots, and live 3-zone strip.
    fn draw_mouse_hero_stage(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, led: &LedFrame) {
        ui.vertical_centered(|ui| {
            // Model header
            let title = match &self.device_info {
                // The dongle only reports a generic product string.
                Some(i) if self.is_x11() => driver::oem_1d57::models::ModelSpec::from_driver_name(&i.driver)
                    .map(|s| s.display_name.to_string())
                    .unwrap_or_else(|| i.product_name.clone()),
                Some(i) => i.product_name.clone(),
                None if self.loading() => "Procurando mouse...".to_string(),
                None => "Nenhum mouse lido".to_string(),
            };
            ui.add(
                egui::Label::new(RichText::new(&title).size(16.0).strong().color(COLOR_TEXT))
                    .truncate(),
            )
            .on_hover_text(&title);

            if self.busy_label.is_some() && !self.writing {
                pill(ui, "Sincronizando...", COLOR_WARN_BG, COLOR_WARN);
            } else if self.stale {
                pill(ui, "Último estado salvo", COLOR_WARN_BG, COLOR_WARN);
            }

            // Onboard Flash slot quick switcher
            let slots: Vec<OnboardSlotInfo> = self
                .device_info
                .as_ref()
                .map(|i| i.onboard_slots.clone())
                .unwrap_or_default();
            if !slots.is_empty() {
                ui.add_space(4.0);
                let mut switch_to: Option<u16> = None;
                let busy = self.busy_label.is_some() || self.stale;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Slot:").size(11.0).color(COLOR_MUTED));
                    for s in &slots {
                        let active = s.is_active;
                        let lbl = if s.is_rom {
                            "ROM".to_string()
                        } else {
                            format!("Slot {}", s.sector)
                        };
                        let btn = egui::Button::new(
                            RichText::new(lbl)
                                .size(11.0)
                                .strong()
                                .color(if active { COLOR_ACCENT } else { COLOR_MUTED }),
                        )
                        .fill(if active {
                            COLOR_ACCENT_DIM
                        } else {
                            COLOR_CARD
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if active { COLOR_ACCENT } else { COLOR_BORDER },
                        ))
                        .corner_radius(CornerRadius::same(6));
                        if ui
                            .add_enabled(!busy, btn)
                            .on_hover_text(&s.label)
                            .clicked()
                            && !active
                        {
                            switch_to = Some(s.sector);
                        }
                    }
                });
                if let Some(sec) = switch_to {
                    self.spawn_select_slot(ctx, sec);
                }
            }

            // Layer toggle pill right above mouse when on Assignments (G-Shift mice only)
            if self.section == NavSection::Assignments && self.caps().supports_g_shift() {
                ui.add_space(6.0);
                Frame::new()
                    .fill(COLOR_CARD)
                    .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let is_primary = self.button_layer == ButtonLayerUi::Primary;
                            let p_btn = egui::Button::new(
                                RichText::new("Camada Padrão")
                                    .size(11.5)
                                    .strong()
                                    .color(if is_primary { COLOR_ACCENT } else { COLOR_MUTED }),
                            )
                            .fill(if is_primary {
                                COLOR_ACCENT_DIM
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if is_primary {
                                Stroke::new(1.0_f32, COLOR_ACCENT)
                            } else {
                                Stroke::NONE
                            });
                            if ui.add(p_btn).clicked() {
                                self.button_layer = ButtonLayerUi::Primary;
                            }

                            let is_gs = self.button_layer == ButtonLayerUi::GShift;
                            let g_btn = egui::Button::new(
                                RichText::new("Camada G-Shift")
                                    .size(11.5)
                                    .strong()
                                    .color(if is_gs { COLOR_GSHIFT } else { COLOR_MUTED }),
                            )
                            .fill(if is_gs {
                                COLOR_GSHIFT_DIM
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if is_gs {
                                Stroke::new(1.0_f32, COLOR_GSHIFT)
                            } else {
                                Stroke::NONE
                            });
                            if ui.add(g_btn).clicked() {
                                self.button_layer = ButtonLayerUi::GShift;
                            }
                        });
                    });
            }
        });

        ui.add_space(6.0);

        // Per-model vector canvas with live LED simulation
        let avail_w = ui.available_width();
        let canvas_h = (ui.available_height() - 70.0).clamp(380.0, 520.0);
        if self.loading() {
            placeholder(ui, canvas_h);
            return;
        }
        let (rect, _) = ui.allocate_exact_size(vec2(avail_w, canvas_h), Sense::hover());
        let lay = art::layout(self.art_model(), rect);
        let time = ctx.input(|i| i.time) as f32;
        let list_hover = self.list_hover_button.take();
        let hover_slot = self.hover_dpi_slot.take();
        let show_callouts = self.section == NavSection::Assignments;
        let on_gshift = self.button_layer == ButtonLayerUi::GShift;
        let layer_accent = if show_callouts && on_gshift { COLOR_GSHIFT } else { COLOR_ACCENT };
        let accent_dim = if on_gshift { COLOR_GSHIFT_DIM } else { COLOR_ACCENT_DIM };

        // hit-testing first (egui needs `&Ui`), painting afterwards
        let mut button_state = Vec::with_capacity(lay.hotspots.len());
        for hs in &lay.hotspots {
            let resp = ui.interact(hs.rect, egui::Id::new(("hero_btn_hot", hs.idx)), Sense::click());
            let mut hovered = resp.hovered() || list_hover == Some(hs.idx);
            let mut clicked = resp.clicked();
            let action = self
                .current_layer_buttons()
                .get(hs.idx)
                .map(short_summary)
                .unwrap_or_else(|| "-".into());
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "B{} • {}: {action}\nClique para configurar",
                    hs.idx + 1,
                    BUTTON_NAMES[hs.idx]
                ));
            if show_callouts {
                let pr = ui.interact(
                    art::pill_rect(&lay, hs),
                    egui::Id::new(("hero_btn_pill", hs.idx)),
                    Sense::click(),
                );
                hovered |= pr.hovered();
                clicked |= pr.clicked();
                pr.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
            if clicked {
                self.selected_button = hs.idx;
                self.section = NavSection::Assignments;
                self.button_flash = Some(ctx.input(|i| i.time));
                self.scroll_to_button = true;
            }
            // Only the X11 drawing fades its highlight in and out.
            let hover = if self.is_x11() {
                ctx.animate_bool_with_time(egui::Id::new(("hero_btn_glow", hs.idx)), hovered, 0.12)
            } else {
                f32::from(u8::from(hovered))
            };
            button_state.push((hovered, hover));
        }
        let zone_edit = self.section == NavSection::Lighting
            && self.rgb_mode == RgbModeUi::ThreeZone
            && !self.is_native_led();
        let mut zone_clicked = None;
        if zone_edit {
            for (zi, c) in lay.zone_spots.iter().enumerate() {
                let r = Rect::from_center_size(*c, vec2(28.0, 22.0));
                if ui.interact(r, egui::Id::new(("hero_rgb_zone", zi)), Sense::click()).clicked() {
                    zone_clicked = Some(zi);
                }
            }
        }
        if let Some(zi) = zone_clicked {
            self.selected_rgb_zone = zi;
        }

        let p = ui.painter();
        art::paint_body(p, &lay, led, time);
        if zone_edit {
            let zones = led.zones();
            for (zi, c) in lay.zone_spots.iter().enumerate() {
                art::zone_chip(
                    p,
                    *c,
                    ["Z1", "Z2", "Z3"][zi],
                    zones[zi],
                    self.selected_rgb_zone == zi,
                );
            }
        }
        for (hs, &(hovered, hover)) in lay.hotspots.iter().zip(&button_state) {
            let action = self
                .current_layer_buttons()
                .get(hs.idx)
                .map(short_summary)
                .unwrap_or_else(|| "-".into());
            art::paint_button(
                p,
                &lay,
                hs,
                &ButtonPaint {
                    selected: show_callouts && self.selected_button == hs.idx,
                    hovered,
                    hover,
                    show_callout: show_callouts,
                    accent: layer_accent,
                    accent_dim,
                    label: &format!("B{}", hs.idx + 1),
                    action: &action,
                    time,
                },
            );
        }
        if self.section == NavSection::Performance {
            let slot = hover_slot
                .filter(|&i| i < self.slot_count() && self.dpi_slots[i].enabled)
                .unwrap_or(self.default_slot.min(MAX_DPI_SLOTS - 1));
            art::paint_dpi_indicator(
                p,
                &lay,
                &format!("S{} • {} DPI", slot + 1, self.dpi_slots[slot].dpi),
                STAGE_COLORS[slot % STAGE_COLORS.len()],
                time,
            );
            if hover_slot.is_some() || self.dpi_slots[slot].enabled {
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }

        ui.add_space(8.0);

        // Bottom Live Telemetry Strip
        let active_dpi = self
            .device_info
            .as_ref()
            .and_then(|i| i.current_dpi)
            .unwrap_or(self.dpi_slots[self.default_slot].dpi);
        let active_slot_tag = self
            .device_info
            .as_ref()
            .and_then(|i| i.active_dpi_index)
            .map(|idx| format!(" (S{})", idx + 1))
            .unwrap_or_default();
        let gshift_assigned = self
            .buttons
            .iter()
            .any(|b| matches!(b, ButtonAction::Special(SpecialFunction::GShift)));

        ui.columns(3, |cols| {
            telemetry_tile(
                &mut cols[0],
                "DPI ATIVO",
                &format!("{active_dpi}{active_slot_tag}"),
                COLOR_ACCENT,
            );
            telemetry_tile(
                &mut cols[1],
                "POLLING",
                &format!("{} Hz", self.polling_rate_hz),
                COLOR_TEXT,
            );
            if self.is_native_led() {
                let off = self.native_off();
                telemetry_tile(
                    &mut cols[2],
                    "LED",
                    if off {
                        "Desligado"
                    } else {
                        native_mode_label(self.native_mode_name())
                    },
                    if off { COLOR_MUTED } else { COLOR_ACCENT },
                );
            } else {
                telemetry_tile(
                    &mut cols[2],
                    "G-SHIFT",
                    if gshift_assigned { "Ativo" } else { "Opcional" },
                    if gshift_assigned {
                        COLOR_GSHIFT
                    } else {
                        COLOR_MUTED
                    },
                );
            }
        });
    }

    fn draw_performance_section(&mut self, ui: &mut egui::Ui) {
        let (dpi_min, dpi_max) = self
            .device_info
            .as_ref()
            .map(|i| i.dpi_range)
            .unwrap_or((200, 8000));
        let caps = self.caps();
        let slot_count = self.slot_count();
        let enabled_count = self
            .dpi_slots
            .iter()
            .take(slot_count)
            .filter(|s| s.enabled)
            .count();

        section_header(
            ui,
            "Desempenho",
            "Clique na bolinha de um estágio para ativar ou desativar",
        );

        card(ui, |ui| {
            ui.horizontal(|ui| {
                card_title(ui, "Sensibilidade (DPI)");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if caps.supports_dpi_shift() {
                        badge(
                            ui,
                            &format!(
                                "Shift: S{} • {}",
                                self.dpi_shift_slot + 1,
                                self.dpi_slots[self.dpi_shift_slot].dpi
                            ),
                            COLOR_GSHIFT_DIM,
                            COLOR_GSHIFT,
                        );
                    }
                    badge(
                        ui,
                        &format!(
                            "Padrão: S{} • {}",
                            self.default_slot + 1,
                            self.dpi_slots[self.default_slot].dpi
                        ),
                        COLOR_ACCENT_DIM,
                        COLOR_ACCENT,
                    );
                });
            });
            ui.spacing_mut().item_spacing.y = 3.0;
            for i in 0..slot_count {
                let enabled = self.dpi_slots[i].enabled;
                let is_default = self.default_slot == i && enabled;
                let is_shift = caps.supports_dpi_shift() && self.dpi_shift_slot == i && enabled;
                // Only the default and Shift rows are boxed; the others stay flat until hovered.
                let marked = if is_default {
                    Some(COLOR_ACCENT)
                } else if is_shift {
                    Some(COLOR_GSHIFT)
                } else {
                    None
                };
                let id = ui.id().with(("dpi_row", i));
                let hot = ui
                    .data(|d| d.get_temp::<Rect>(id))
                    .is_some_and(|r| ui.rect_contains_pointer(r));

                let row = Frame::new()
                    .fill(if marked.is_some() || hot {
                        COLOR_CARD_INNER
                    } else {
                        Color32::TRANSPARENT
                    })
                    .stroke(Stroke::new(
                        1.0_f32,
                        marked.map_or(Color32::TRANSPARENT, |c| c.gamma_multiply(0.7)),
                    ))
                    .corner_radius(CornerRadius::same(theme::RADIUS))
                    .inner_margin(Margin::symmetric(8, 1))
                    .show(ui, |ui| {
                        ui.spacing_mut().interact_size.y = 18.0;
                        ui.spacing_mut().button_padding.y = 1.0;
                        if marked.is_none() {
                            ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::NONE;
                        }
                        ui.horizontal(|ui| {
                            let color = STAGE_COLORS[i % STAGE_COLORS.len()];
                            if stage_dot(ui, i, color, enabled, !enabled || enabled_count > 1) {
                                self.toggle_stage(i);
                            }
                            ui.add_sized(
                                [20.0, 20.0],
                                egui::Label::new(
                                    RichText::new(format!("S{}", i + 1))
                                        .size(12.5)
                                        .color(if enabled { COLOR_TEXT } else { COLOR_MUTED }),
                                ),
                            );
                            if ui
                                .add_enabled(
                                    enabled,
                                    egui::RadioButton::new(
                                        is_default,
                                        RichText::new("Padrão").size(12.0),
                                    ),
                                )
                                .clicked()
                            {
                                self.default_slot = i;
                                self.has_unsaved_changes = true;
                            }
                            if caps.supports_dpi_shift()
                                && ui
                                    .add_enabled(
                                        enabled,
                                        egui::RadioButton::new(
                                            is_shift,
                                            RichText::new("Shift").size(12.0),
                                        ),
                                    )
                                    .clicked()
                            {
                                self.dpi_shift_slot = i;
                                self.has_unsaved_changes = true;
                            }

                            ui.add_enabled_ui(enabled, |ui| {
                                ui.spacing_mut().slider_width =
                                    (ui.available_width() - 94.0).max(60.0);
                                let slider = egui::Slider::new(
                                    &mut self.dpi_slots[i].dpi,
                                    dpi_min..=dpi_max,
                                )
                                // A 50..22000 range needs room for the everyday values.
                                .logarithmic(dpi_max > 10000)
                                .step_by(f64::from(caps.dpi_step))
                                .show_value(false);
                                let mut touched = ui.add(slider).changed();

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    // The number is a badge in the stage colour: click to type.
                                    let badge = &mut ui.visuals_mut().widgets.inactive;
                                    badge.weak_bg_fill = color.gamma_multiply(0.13);
                                    badge.bg_stroke = Stroke::NONE;
                                    let drag = egui::DragValue::new(&mut self.dpi_slots[i].dpi)
                                        .range(dpi_min..=dpi_max)
                                        .speed(if caps.dpi_step > 50 { 30.0 } else { 10.0 })
                                        .suffix(" DPI")
                                        // Snapping each keystroke would fight the typing.
                                        .update_while_editing(false)
                                        .custom_parser(parse_dpi);
                                    touched |= ui
                                        .add_sized([82.0, 20.0], drag)
                                        .on_hover_text("Clique para digitar o valor, Enter confirma")
                                        .changed();
                                });
                                if touched {
                                    // Sensors with a coarse code table only accept exact steps.
                                    self.dpi_slots[i].dpi = self.snap_dpi(self.dpi_slots[i].dpi);
                                    self.has_unsaved_changes = true;
                                }
                            });
                        });
                    });
                ui.data_mut(|d| d.insert_temp(id, row.response.rect));
                // hovering a row lights its stage ring + badge on the mouse drawing
                if ui.rect_contains_pointer(row.response.rect) {
                    self.hover_dpi_slot = Some(i);
                }
            }
        });

        ui.add_space(10.0);

        let rates: Vec<u16> = self
            .device_info
            .as_ref()
            .map(|i| i.supported_polling_rates.clone())
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| vec![125, 250, 500, 1000]);

        card(ui, |ui| {
            card_title(ui, "Polling Rate");
            ui.label(
                RichText::new(if caps.supports_native_lighting() && !self.is_x11() {
                    "O VX6 é USB 1.1 low-speed: o efeito real é limitado a ~100 Hz"
                } else {
                    "Relatórios por segundo enviados ao computador"
                })
                .size(11.5)
                .color(COLOR_MUTED),
            );
            let options: Vec<(String, String)> = rates
                .iter()
                .map(|&hz| {
                    let ms = 1000.0 / f32::from(hz);
                    (format!("{hz} Hz"), format!("Um relatório a cada {ms} ms"))
                })
                .collect();
            let selected = rates
                .iter()
                .position(|&hz| hz == self.polling_rate_hz)
                .unwrap_or(usize::MAX);
            if let Some(i) = theme::segmented(ui, &options, selected) {
                self.polling_rate_hz = rates[i];
                self.has_unsaved_changes = true;
            }
        });

        if self.is_x11() {
            ui.add_space(10.0);
            self.draw_power_cards(ui);
        }
        ui.add_space(8.0);
    }

    fn toggle_stage(&mut self, i: usize) {
        let enabled = !self.dpi_slots[i].enabled;
        self.dpi_slots[i].enabled = enabled;
        self.has_unsaved_changes = true;
        if enabled {
            return;
        }
        if let Some(first) = self.dpi_slots.iter().position(|s| s.enabled) {
            if self.default_slot == i {
                self.default_slot = first;
            }
            if self.dpi_shift_slot == i {
                self.dpi_shift_slot = first;
            }
        }
    }

    /// Sensor switches, debounce and sleep timers of Attack Shark / Delux OEM mice.
    fn draw_power_cards(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let spec = self
            .device_info
            .as_ref()
            .and_then(|i| driver::oem_1d57::models::ModelSpec::from_driver_name(&i.driver));
        let deb_min = spec.map_or(x11::DEBOUNCE_MIN_MS, |s| s.debounce_min_ms);
        let deb_max = spec.map_or(x11::DEBOUNCE_MAX_MS, |s| s.debounce_max_ms);
        let deb_step = spec.map_or(2.0, |s| f64::from(s.debounce_step_ms));
        card(ui, |ui| {
            ui.spacing_mut().interact_size.y = 18.0;
            ui.spacing_mut().button_padding.y = 2.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                card_title(ui, "Sensor e energia");
                for (label, hint, value) in [
                    ("Angle Snap", "Alinha traços quase retos", &mut self.power.angle_snap),
                    ("Ripple Control", "Suaviza tremidas do sensor", &mut self.power.ripple_control),
                    (
                        "LOD Alto (2 mm)",
                        "Distância de levantamento (desligado = 1 mm)",
                        &mut self.power.lod_high,
                    ),
                ] {
                    if let Some(on) = value {
                        changed |= theme::switch(ui, on, label).on_hover_text(hint).changed();
                    }
                }
            });
            ui.spacing_mut().slider_width = (ui.available_width() - 200.0).clamp(100.0, 360.0);
            egui::Grid::new("x11_power")
                .num_columns(2)
                .spacing([14.0, 3.0])
                .show(ui, |ui| {
                    let mut row = |ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>| {
                        ui.label(RichText::new(label).color(COLOR_MUTED));
                        changed |= ui.add(slider).changed();
                        ui.end_row();
                    };
                    if let Some(v) = &mut self.power.debounce_ms {
                        let s = egui::Slider::new(v, deb_min..=deb_max)
                            .step_by(deb_step)
                            .suffix(" ms");
                        row(ui, "Debounce", s);
                    }
                    if let Some(v) = &mut self.power.sleep_half_minutes {
                        let s = egui::Slider::new(v, 1..=x11::SLEEP_HALF_MINUTES_MAX)
                            .custom_formatter(|n, _| format!("{:.1} min", n / 2.0))
                            .custom_parser(|s| {
                                let s = s.trim().trim_end_matches("min").trim().replace(',', ".");
                                s.parse::<f64>().ok().map(|m| m * 2.0)
                            });
                        row(ui, "Sleep", s);
                    }
                    if let Some(v) = &mut self.power.deep_sleep_minutes {
                        let s = egui::Slider::new(v, 1..=x11::DEEP_SLEEP_MAX).suffix(" min");
                        row(ui, "Deep Sleep", s);
                    }
                });

            ui.add_space(4.0);
            let label = if self.x11_confirm_reset {
                "Confirmar: apagar DPI, LED, energia e botões"
            } else {
                "Restaurar padrão do fabricante"
            };
            if ui
                .add_enabled(self.ready(), egui::Button::new(RichText::new(label).size(12.0)))
                .clicked()
            {
                if self.x11_confirm_reset {
                    self.start_x11_reset(ui.ctx());
                }
                self.x11_confirm_reset = !self.x11_confirm_reset;
            }
        });
        if changed {
            self.has_unsaved_changes = true;
        }
    }

    fn start_x11_reset(&mut self, ctx: &egui::Context) {
        self.busy_label = Some("Restaurando o padrão do fabricante...".into());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
        let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);
        let applied_lighting = LightingEffect::Off;
        self.writing = true;
        self.run_hid(move || {
            let info = driver::open_mouse(vid, pid)
                .and_then(|mut m| {
                    m.factory_reset()?;
                    m.info()
                })
                .map_err(|e| format!("{e}"));
            let _ = tx.send(WorkerResult::Saved {
                applied_lighting,
                info,
            });
            ctx.request_repaint();
        });
    }

    fn draw_assignments_section(&mut self, ui: &mut egui::Ui) {
        let caps = self.caps();
        let button_count = caps.button_count.clamp(1, BUTTON_NAMES.len());
        if !caps.supports_g_shift() {
            self.button_layer = ButtonLayerUi::Primary;
        }
        self.selected_button = self.selected_button.min(button_count - 1);
        let is_gshift = self.button_layer == ButtonLayerUi::GShift;
        let accent = if is_gshift { COLOR_GSHIFT } else { COLOR_ACCENT };
        let accent_dim = if is_gshift {
            COLOR_GSHIFT_DIM
        } else {
            COLOR_ACCENT_DIM
        };

        let x11 = self.is_x11();
        if x11 {
            section_header(
                ui,
                "Atribuições",
                "Botões lidos do mouse. O conteúdo das macros fica só no arquivo local, pois o mouse não o devolve",
            );
        } else if caps.supports_g_shift() {
            section_header(
                ui,
                "Atribuições & G-Shift",
                "Clique em um botão no diagrama do mouse ao lado para configurar Padrão ou G-Shift",
            );
        } else {
            section_header(
                ui,
                "Atribuições",
                "Clique em um botão no diagrama do mouse ao lado para remapear (botões do mouse ou desativar)",
            );
        }

        // Quick 6-button selector strip + Reset
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if is_gshift {
                        "Camada G-Shift (0x60..0xA0)"
                    } else if caps.supports_g_shift() {
                        "Camada Padrão (0x20..0x60)"
                    } else {
                        "Botões do mouse"
                    })
                    .size(13.5)
                    .strong()
                    .color(accent),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button(if is_gshift {
                            "Limpar Camada G-Shift"
                        } else {
                            if caps.supports_g_shift() {
                                "Restaurar Padrão G203"
                            } else {
                                "Restaurar Padrão"
                            }
                        })
                        .clicked()
                    {
                        if is_gshift {
                            self.g_shift_buttons = vec![ButtonAction::Disabled; button_count.max(6)];
                        } else if x11 {
                            self.x11_map = ButtonMap::factory();
                            self.buttons = self.x11_map.actions[..button_count].to_vec();
                        } else if caps.supports_g_shift() {
                            self.buttons = driver::default_logitech_buttons(button_count.max(6));
                        } else {
                            // Plain factory mapping: Left, Right, Middle, Back, Forward.
                            for (b, code) in self.buttons.iter_mut().zip([
                                MouseButtonCode::Left,
                                MouseButtonCode::Right,
                                MouseButtonCode::Middle,
                                MouseButtonCode::Back,
                                MouseButtonCode::Forward,
                            ]) {
                                *b = ButtonAction::MouseButton(code);
                            }
                        }
                        self.has_unsaved_changes = true;
                    }
                });
            });

            if is_gshift {
                ui.label(
                    RichText::new(
                        "Dica: atribua 'G-Shift' a um botão na Camada Padrão (ex: Lateral Traseiro). Ao segurá-lo, os 6 botões assumem as ações abaixo.",
                    )
                    .size(11.5)
                    .color(COLOR_MUTED),
                );
            }

            ui.add_space(6.0);
            ui.columns(3, |cols| {
                for idx in 0..button_count {
                    let col = &mut cols[idx % 3];
                    let sel = self.selected_button == idx;
                    let summary = self
                        .current_layer_buttons()
                        .get(idx)
                        .map(short_summary)
                        .unwrap_or_else(|| "-".into());
                    let btn = egui::Button::new(
                        RichText::new(format!("B{} • {summary}", idx + 1))
                            .size(11.5)
                            .strong()
                            .color(if sel { accent } else { COLOR_TEXT }),
                    )
                    .fill(if sel { accent_dim } else { COLOR_CARD_INNER })
                    .stroke(Stroke::new(
                        if sel { 1.4_f32 } else { 1.0_f32 },
                        if sel { accent } else { COLOR_BORDER },
                    ))
                    .corner_radius(CornerRadius::same(7));
                    let resp = col.add_sized([col.available_width(), 30.0], btn);
                    if sel {
                        if std::mem::take(&mut self.scroll_to_button) {
                            resp.scroll_to_me(Some(Align::Min));
                        }
                        // A fading ring shows which button the click on the drawing opened.
                        let age = self
                            .button_flash
                            .map_or(1.0, |t| col.input(|i| i.time) - t) as f32;
                        if age < 0.9 {
                            let left = 1.0 - age / 0.9;
                            col.painter().rect_stroke(
                                resp.rect.expand(1.0 + 3.0 * left),
                                CornerRadius::same(9),
                                Stroke::new(2.0_f32, accent.gamma_multiply(left)),
                                StrokeKind::Outside,
                            );
                            col.ctx().request_repaint();
                        }
                    }
                    if resp.hovered() {
                        self.list_hover_button = Some(idx);
                    }
                    if resp.clicked() {
                        self.selected_button = idx;
                    }
                }
            });
        });

        ui.add_space(10.0);

        // Selected Button Action Editor
        let idx = self.selected_button.min(button_count - 1);
        let btn_title = BUTTON_NAMES[idx];
        let current_action = self
            .current_layer_buttons()
            .get(idx)
            .cloned()
            .unwrap_or(ButtonAction::Disabled);

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Botão {} — {btn_title}", idx + 1))
                        .size(14.5)
                        .strong()
                        .color(COLOR_TEXT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    badge(ui, &current_action.summary(), accent_dim, accent);
                });
            });

            ui.add_space(6.0);

            let mut current_cat = ActionCategoryUi::from_action(&current_action);
            ui.horizontal_wrapped(|ui| {
                for cat in ActionCategoryUi::ALL {
                    // Mice that only store plain mouse buttons cannot hold keyboard / macro actions.
                    if caps.plain_buttons_only
                        && !matches!(cat, ActionCategoryUi::Mouse | ActionCategoryUi::Disabled)
                    {
                        continue;
                    }
                    let sel = current_cat == cat;
                    let btn = egui::Button::new(
                        // The X11 has no G-Shift or profile cycle; this tab holds its vendor functions.
                        RichText::new(if x11 && cat == ActionCategoryUi::Special {
                            "DPI & Funções"
                        } else {
                            cat.label()
                        })
                            .size(12.0)
                            .strong()
                            .color(if sel { accent } else { COLOR_TEXT }),
                    )
                    .fill(if sel { accent_dim } else { COLOR_CARD_INNER })
                    .stroke(Stroke::new(
                        if sel { 1.4_f32 } else { 1.0_f32 },
                        if sel { accent } else { COLOR_BORDER },
                    ));
                    if ui.add(btn).clicked() && !sel {
                        current_cat = cat;
                        let new_act = match cat {
                            ActionCategoryUi::Mouse => {
                                ButtonAction::MouseButton(MouseButtonCode::Left)
                            }
                            ActionCategoryUi::Keyboard => ButtonAction::KeyShortcut {
                                modifiers: KeyModifiers {
                                    ctrl: true,
                                    ..Default::default()
                                },
                                key: 0x06,
                            },
                            ActionCategoryUi::Media => ButtonAction::Media(MediaKey::PlayPause),
                            ActionCategoryUi::Special => ButtonAction::Special(if x11 {
                                SpecialFunction::DpiCycle
                            } else {
                                SpecialFunction::DpiShift
                            }),
                            ActionCategoryUi::Macro => ButtonAction::Macro(vec![
                                MacroStep::KeyDown {
                                    modifiers: KeyModifiers::default(),
                                    key: 0x04,
                                },
                                MacroStep::Delay { ms: 25 },
                                MacroStep::KeyUp {
                                    modifiers: KeyModifiers::default(),
                                    key: 0x04,
                                },
                            ]),
                            ActionCategoryUi::Disabled => ButtonAction::Disabled,
                        };
                        self.current_layer_buttons_mut()[idx] = new_act;
                        self.has_unsaved_changes = true;
                    }
                }
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            let current_action = self.current_layer_buttons()[idx].clone();
            match current_action {
                ButtonAction::MouseButton(current_btn) => {
                    ui.horizontal_wrapped(|ui| {
                        for mb in MouseButtonCode::ALL {
                            if ui.selectable_label(current_btn == mb, mb.label()).clicked()
                                && current_btn != mb
                            {
                                self.current_layer_buttons_mut()[idx] =
                                    ButtonAction::MouseButton(mb);
                                self.has_unsaved_changes = true;
                            }
                        }
                    });
                }

                ButtonAction::KeyShortcut {
                    mut modifiers,
                    mut key,
                } => {
                    let mut changed = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Modificadores:").color(COLOR_MUTED));
                        changed |= ui.toggle_value(&mut modifiers.ctrl, "Ctrl").changed();
                        changed |= ui.toggle_value(&mut modifiers.shift, "Shift").changed();
                        changed |= ui.toggle_value(&mut modifiers.alt, "Alt").changed();
                        changed |= ui
                            .toggle_value(&mut modifiers.super_key, "Super")
                            .changed();
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Tecla:").color(COLOR_MUTED));
                        egui::ComboBox::from_id_salt(("btn_key_pick", is_gshift, idx))
                            .selected_text(hid_key_name(key))
                            .height(240.0)
                            .show_ui(ui, |ui| {
                                for &(code, name) in HID_KEY_TABLE {
                                    if ui.selectable_value(&mut key, code, name).changed() {
                                        changed = true;
                                    }
                                }
                            });
                        badge(
                            ui,
                            &format_key_combo(modifiers, key),
                            accent_dim,
                            accent,
                        );
                    });

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Atalhos rápidos:").size(11.5).color(COLOR_MUTED));
                        for (lbl, pm, pk) in [
                            ("Ctrl+C", KeyModifiers { ctrl: true, ..Default::default() }, 0x06),
                            ("Ctrl+V", KeyModifiers { ctrl: true, ..Default::default() }, 0x19),
                            ("Ctrl+Z", KeyModifiers { ctrl: true, ..Default::default() }, 0x1D),
                            ("Alt+Tab", KeyModifiers { alt: true, ..Default::default() }, 0x2B),
                            ("F5", KeyModifiers::default(), 0x3E),
                            ("PrintScreen", KeyModifiers::default(), 0x46),
                        ] {
                            if ui.small_button(lbl).clicked() {
                                modifiers = pm;
                                key = pk;
                                changed = true;
                            }
                        }
                    });

                    if changed {
                        self.current_layer_buttons_mut()[idx] =
                            ButtonAction::KeyShortcut { modifiers, key };
                        self.has_unsaved_changes = true;
                    }
                }

                ButtonAction::Media(media) => {
                    ui.horizontal_wrapped(|ui| {
                        for m in MediaKey::ALL {
                            if ui.selectable_label(media == m, m.label()).clicked() && media != m {
                                self.current_layer_buttons_mut()[idx] = ButtonAction::Media(m);
                                self.has_unsaved_changes = true;
                            }
                        }
                    });
                }

                ButtonAction::Raw(raw) if x11 => {
                    self.draw_x11_vendor_actions(ui, idx, Some(raw));
                    ui.add_space(4.0);
                    if ui.button("Voltar às funções de DPI e rolagem").clicked() {
                        self.current_layer_buttons_mut()[idx] =
                            ButtonAction::Special(SpecialFunction::DpiCycle);
                        self.has_unsaved_changes = true;
                    }
                }

                ButtonAction::Special(func) => {
                    if x11 {
                        self.draw_x11_vendor_actions(ui, idx, None);
                        ui.add_space(4.0);
                    }
                    ui.horizontal_wrapped(|ui| {
                        for f in SpecialFunction::ALL {
                            // Keep only what the X11 firmware has a code for.
                            if x11
                                && matches!(
                                    f,
                                    SpecialFunction::DpiShift
                                        | SpecialFunction::DefaultDpi
                                        | SpecialFunction::GShift
                                        | SpecialFunction::CycleProfiles
                                )
                            {
                                continue;
                            }
                            let lbl = if f == SpecialFunction::CycleProfiles {
                                "Ciclo de Perfil"
                            } else {
                                f.label()
                            };
                            if ui.selectable_label(func == f, lbl).clicked() && func != f {
                                self.current_layer_buttons_mut()[idx] = ButtonAction::Special(f);
                                self.has_unsaved_changes = true;
                            }
                        }
                    });

                    if func == SpecialFunction::DpiShift {
                        ui.add_space(8.0);
                        Frame::new()
                            .fill(COLOR_GSHIFT_DIM)
                            .stroke(Stroke::new(1.0_f32, COLOR_GSHIFT.gamma_multiply(0.6)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Slot alvo ao segurar DPI Shift:")
                                        .size(12.0)
                                        .color(COLOR_TEXT),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    for s in 0..5 {
                                        if !self.dpi_slots[s].enabled {
                                            continue;
                                        }
                                        if ui
                                            .selectable_label(
                                                self.dpi_shift_slot == s,
                                                format!("Slot {} ({} DPI)", s + 1, self.dpi_slots[s].dpi),
                                            )
                                            .clicked()
                                        {
                                            self.dpi_shift_slot = s;
                                            self.has_unsaved_changes = true;
                                        }
                                    }
                                });
                            });
                    }
                }

                ButtonAction::Macro(mut steps) => {
                    let mut changed = false;
                    // The X11 counts key/button events; the G203 counts Flash bytes.
                    let (used, cap, unit) = if x11 {
                        let events = steps
                            .iter()
                            .filter(|s| !matches!(s, MacroStep::Delay { .. }))
                            .count();
                        (events, 46usize, "eventos")
                    } else {
                        (macro_encoded_len(&steps), 253usize, "bytes")
                    };
                    if x11 {
                        self.draw_x11_macro_options(ui, idx);
                    }

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Macro — {used}/{cap} {unit}"))
                                .size(12.0)
                                .color(if used > cap { COLOR_ERROR } else { COLOR_MUTED }),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Limpar").clicked() {
                                steps.clear();
                                changed = true;
                            }
                        });
                    });
                    ui.add(
                        egui::ProgressBar::new((used as f32 / cap as f32).min(1.0))
                            .desired_height(5.0),
                    );
                    ui.add_space(6.0);

                    Frame::new()
                        .fill(COLOR_CARD_INNER)
                        .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.toggle_value(&mut self.macro_new_mods.ctrl, "Ctrl");
                                ui.toggle_value(&mut self.macro_new_mods.shift, "Shift");
                                ui.toggle_value(&mut self.macro_new_mods.alt, "Alt");
                                egui::ComboBox::from_id_salt("macro_key_pick")
                                    .selected_text(hid_key_name(self.macro_new_key))
                                    .width(78.0)
                                    .show_ui(ui, |ui| {
                                        for &(code, name) in HID_KEY_TABLE {
                                            ui.selectable_value(&mut self.macro_new_key, code, name);
                                        }
                                    });
                                ui.add(
                                    egui::DragValue::new(&mut self.macro_new_hold_ms)
                                        .range(1..=5000)
                                        .suffix(" ms"),
                                );
                                if ui.button("+ Tecla").clicked() {
                                    steps.push(MacroStep::KeyDown {
                                        modifiers: self.macro_new_mods,
                                        key: self.macro_new_key,
                                    });
                                    steps.push(MacroStep::Delay {
                                        ms: self.macro_new_hold_ms,
                                    });
                                    steps.push(MacroStep::KeyUp {
                                        modifiers: self.macro_new_mods,
                                        key: self.macro_new_key,
                                    });
                                    changed = true;
                                }
                            });

                            ui.horizontal_wrapped(|ui| {
                                egui::ComboBox::from_id_salt("macro_mouse_pick")
                                    .selected_text(self.macro_new_mouse_btn.label())
                                    .width(120.0)
                                    .show_ui(ui, |ui| {
                                        for mb in MouseButtonCode::ALL {
                                            ui.selectable_value(
                                                &mut self.macro_new_mouse_btn,
                                                mb,
                                                mb.label(),
                                            );
                                        }
                                    });
                                if ui.button("+ Clique").clicked() {
                                    steps.push(MacroStep::MouseDown(self.macro_new_mouse_btn));
                                    steps.push(MacroStep::Delay {
                                        ms: self.macro_new_hold_ms,
                                    });
                                    steps.push(MacroStep::MouseUp(self.macro_new_mouse_btn));
                                    changed = true;
                                }

                                ui.separator();

                                ui.add(
                                    egui::DragValue::new(&mut self.macro_new_delay_ms)
                                        .range(1..=10000)
                                        .suffix(" ms"),
                                );
                                if ui.button("+ Delay").clicked() {
                                    steps.push(MacroStep::Delay {
                                        ms: self.macro_new_delay_ms,
                                    });
                                    changed = true;
                                }
                            });
                        });

                    ui.add_space(6.0);

                    let mut remove_idx: Option<usize> = None;
                    let mut swap_pair: Option<(usize, usize)> = None;
                    let total = steps.len();

                    egui::ScrollArea::vertical()
                        .id_salt("macro_steps_scroll")
                        .max_height(190.0)
                        .show(ui, |ui| {
                            if steps.is_empty() {
                                ui.label(
                                    RichText::new("Adicione teclas, cliques ou delays acima.")
                                        .color(COLOR_MUTED),
                                );
                            }
                            for (s_idx, step) in steps.iter_mut().enumerate() {
                                Frame::new()
                                    .fill(COLOR_CARD_INNER)
                                    .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(8, 4))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("{:>2}.", s_idx + 1))
                                                    .monospace()
                                                    .color(COLOR_MUTED),
                                            );
                                            let tag_color = match step {
                                                MacroStep::KeyDown { .. }
                                                | MacroStep::MouseDown(_) => COLOR_ACCENT,
                                                MacroStep::KeyUp { .. }
                                                | MacroStep::MouseUp(_) => COLOR_SUCCESS,
                                                MacroStep::Delay { .. } => COLOR_WARN,
                                            };
                                            if let MacroStep::Delay { ms } = step {
                                                ui.label(
                                                    RichText::new("Delay")
                                                        .strong()
                                                        .color(tag_color),
                                                );
                                                if ui
                                                    .add(
                                                        egui::DragValue::new(ms)
                                                            .range(1..=65535)
                                                            .suffix(" ms"),
                                                    )
                                                    .changed()
                                                {
                                                    changed = true;
                                                }
                                            } else {
                                                ui.label(
                                                    RichText::new(step.describe())
                                                        .color(tag_color),
                                                );
                                            }

                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if ui.small_button("x").clicked() {
                                                        remove_idx = Some(s_idx);
                                                    }
                                                    if s_idx + 1 < total
                                                        && ui.small_button("v").clicked()
                                                    {
                                                        swap_pair = Some((s_idx, s_idx + 1));
                                                    }
                                                    if s_idx > 0 && ui.small_button("^").clicked() {
                                                        swap_pair = Some((s_idx - 1, s_idx));
                                                    }
                                                },
                                            );
                                        });
                                    });
                            }
                        });

                    if let Some(ri) = remove_idx {
                        steps.remove(ri);
                        changed = true;
                    } else if let Some((a, b)) = swap_pair {
                        steps.swap(a, b);
                        changed = true;
                    }

                    if changed {
                        self.current_layer_buttons_mut()[idx] = ButtonAction::Macro(steps);
                        self.has_unsaved_changes = true;
                    }
                }

                ButtonAction::Disabled => {
                    ui.label(
                        RichText::new("Botão desativado nesta camada (NO_ACTION).")
                            .color(COLOR_MUTED),
                    );
                }

                ButtonAction::Raw(raw) => {
                    ui.label(
                        RichText::new(format!(
                            "Ação raw preservada: {:02X} {:02X} {:02X} {:02X}. Escolha uma categoria acima para substituir.",
                            raw[0], raw[1], raw[2], raw[3]
                        ))
                        .color(COLOR_MUTED),
                    );
                }
            }
        });

        ui.add_space(18.0);
    }

    /// Lighting panel for mode-based mice (Fantech Phantom II VX6): only the effects the firmware
    /// really has, plus speed / brightness. No free colour, 3 zones, 0x8081 preview or idle mode.
    /// Functions only the X11 firmware has (double click, fire, browser keys, ...).
    fn draw_x11_vendor_actions(&mut self, ui: &mut egui::Ui, idx: usize, current: Option<[u8; 4]>) {
        ui.horizontal_wrapped(|ui| {
            for name in vendor_action_names() {
                let Ok(action) = parse_action(&format!("x11:{name}")) else {
                    continue;
                };
                let ButtonAction::Raw(raw) = action else {
                    continue;
                };
                let label = vendor_label(raw).unwrap_or(name);
                if ui.selectable_label(current == Some(raw), label).clicked() {
                    self.current_layer_buttons_mut()[idx] = ButtonAction::Raw(raw);
                    self.has_unsaved_changes = true;
                }
            }
        });
    }

    fn draw_x11_macro_options(&mut self, ui: &mut egui::Ui, idx: usize) {
        let Some(playback) = self.x11_map.playback.get_mut(idx) else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Repetição:").color(COLOR_MUTED));
            for (repeat, label) in [
                (Repeat::Times, "Um número de vezes"),
                (Repeat::UntilKey, "Até apertar uma tecla"),
                (Repeat::WhileHeld, "Enquanto segurar"),
            ] {
                if ui.radio_value(&mut playback.repeat, repeat, label).changed() {
                    self.has_unsaved_changes = true;
                }
            }
            if playback.repeat == Repeat::Times
                && ui
                    .add(egui::DragValue::new(&mut playback.loops).range(1..=255).suffix("x"))
                    .changed()
            {
                self.has_unsaved_changes = true;
            }
        });
    }

    fn draw_native_lighting_section(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let caps = self.caps();
        let x11 = self.is_x11();
        section_header(
            ui,
            "Iluminação LED",
            if x11 {
                "Efeitos nativos do firmware, cor, velocidade e brilho"
            } else {
                "Efeitos nativos do firmware, velocidade e brilho (este mouse não tem cor livre nem 3 zonas)"
            },
        );

        card(ui, |ui| {
            ui.label(
                RichText::new("Modo de Iluminação")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for &(name, value) in caps.native_led_modes() {
                    let selected = self.native_mode == value;
                    let is_off = name == "off";
                    let accent = if is_off { COLOR_WARN } else { COLOR_ACCENT };
                    let btn = egui::Button::new(
                        RichText::new(native_mode_label(name))
                            .strong()
                            .color(if selected { accent } else { COLOR_TEXT }),
                    )
                    .fill(if selected {
                        if is_off { COLOR_WARN_BG } else { COLOR_ACCENT_DIM }
                    } else {
                        COLOR_CARD_INNER
                    })
                    .stroke(Stroke::new(
                        if selected { 1.5_f32 } else { 1.0_f32 },
                        if selected { accent } else { COLOR_BORDER },
                    ));
                    if ui.add(btn).clicked() && !selected {
                        self.native_mode = value;
                        self.rgb_mode = if is_off { RgbModeUi::Off } else { RgbModeUi::Cycle };
                        self.has_unsaved_changes = true;
                    }
                }
            });

            let lit = !self.native_off();
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);
            ui.add_enabled_ui(lit, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Velocidade:").color(COLOR_MUTED));
                    if ui
                        .add(egui::Slider::new(
                            &mut self.native_speed,
                            u8::from(x11)..=caps.native_speed_max,
                        ))
                        .changed()
                    {
                        self.has_unsaved_changes = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Brilho:     ").color(COLOR_MUTED));
                    if ui
                        .add(egui::Slider::new(
                            &mut self.native_brightness,
                            u8::from(x11)..=caps.native_brightness_max,
                        ))
                        .changed()
                    {
                        self.has_unsaved_changes = true;
                    }
                });

                if x11 {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Cor:").color(COLOR_MUTED));
                        let mut color = self.rgb_color;
                        if ui.color_edit_button_srgba(&mut color).changed() {
                            self.set_color_from_rgb(RgbColor::new(color.r(), color.g(), color.b()));
                            self.has_unsaved_changes = true;
                        }
                        ui.separator();
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (name, rgb) in PRESET_SWATCHES {
                            let fill = Color32::from_rgb(rgb.r, rgb.g, rgb.b);
                            if swatch(ui, name, fill, self.rgb_color == fill) {
                                self.set_color_from_rgb(rgb);
                                self.has_unsaved_changes = true;
                            }
                        }
                    });
                    return;
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Cores usadas no ciclo (paleta de 7 cores do mouse; tons aproximados na tela):")
                        .size(11.5)
                        .color(COLOR_MUTED),
                );
                ui.horizontal_wrapped(|ui| {
                    for bit in 0..7u8 {
                        let on = self.native_color_mask & (1 << bit) != 0;
                        let only_one = self.native_color_mask.count_ones() == 1;
                        let pal = led_sim::VX6_PALETTE[usize::from(bit)];
                        let btn = egui::Button::new(
                            RichText::new(format!("● Cor {}", bit + 1))
                                .size(11.5)
                                .color(if on { pal } else { pal.gamma_multiply(0.35) }),
                        )
                        .fill(if on { COLOR_ACCENT_DIM } else { COLOR_CARD_INNER })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if on { COLOR_ACCENT } else { COLOR_BORDER },
                        ));
                        if ui.add_enabled(!(on && only_one), btn).clicked() {
                            self.native_color_mask ^= 1 << bit;
                            self.has_unsaved_changes = true;
                        }
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(if x11 {
                    format!(
                        "Velocidade de 1 a {}. O brilho (1 a {}) só vale nos modos fixos.",
                        caps.native_speed_max, caps.native_brightness_max
                    )
                } else {
                    "Velocidade vai de 0 a 6: o valor 7 é reservado pelo firmware ao modo Desligado (Mute). \
                     O brilho vai de 0 (mínimo) a 7 (máximo)."
                        .to_string()
                })
                .size(11.0)
                .color(COLOR_MUTED),
            );

            ui.add_space(8.0);
            let can_apply = self.ready() && self.build_profile_config().is_some();
            if ui
                .add_enabled(
                    can_apply,
                    egui::Button::new(
                        RichText::new(if lit {
                            "Aplicar iluminação agora"
                        } else {
                            "Desligar LED agora"
                        })
                        .strong(),
                    ),
                )
                .on_hover_text("Grava DPI, botões e LED na memória interna (igual ao botão do rodapé)")
                .clicked()
            {
                self.spawn_apply_profile(ctx, None);
            }
        });
        ui.add_space(18.0);
    }

    fn draw_lighting_section(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.is_native_led() {
            self.draw_native_lighting_section(ui, ctx);
            return;
        }
        if !self.caps().supports_free_rgb_color() {
            section_header(
                ui,
                "Iluminação LED",
                "Este modelo não possui iluminação RGB configurável por software",
            );
            return;
        }
        section_header(
            ui,
            "LIGHTSYNC RGB",
            "Configure efeitos globais, 3 zonas independentes e comportamento no modo inativo",
        );

        // Mode + Color / Zone Editor
        card(ui, |ui| {
            ui.label(
                RichText::new("Modo de Iluminação")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.add_space(4.0);

            ui.horizontal_wrapped(|ui| {
                for mode in RgbModeUi::ALL {
                    let selected = self.rgb_mode == mode;
                    let fill = if selected {
                        COLOR_ACCENT_DIM
                    } else {
                        COLOR_CARD_INNER
                    };
                    let stroke = if selected {
                        Stroke::new(1.0_f32, COLOR_ACCENT)
                    } else {
                        Stroke::new(1.0_f32, COLOR_BORDER)
                    };
                    let txt = if selected { COLOR_ACCENT } else { COLOR_TEXT };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(mode.label()).strong().color(txt))
                                .fill(fill)
                                .stroke(stroke),
                        )
                        .clicked()
                        && !selected
                    {
                        self.rgb_mode = mode;
                        self.has_unsaved_changes = true;
                    }
                }
            });

            // 3-Zone Independent Editor
            if self.rgb_mode == RgbModeUi::ThreeZone {
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                Frame::NONE
                    .fill(COLOR_ACCENT_DIM)
                    .stroke(Stroke::new(1.0_f32, COLOR_ACCENT))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                "ℹ 3 Zonas: a cor principal (Zona 2) fica salva na Flash como fallback e as 3 zonas são restauradas automaticamente via 0x8081 ao reconectar o USB.",
                            )
                            .size(11.5)
                            .color(COLOR_TEXT),
                        );
                    });
                ui.add_space(6.0);

                ui.label(
                    RichText::new("Selecione a zona para escolher a cor (ou clique Z1/Z2/Z3 no mouse):")
                        .size(12.0)
                        .color(COLOR_MUTED),
                );
                ui.add_space(4.0);

                let znames = ["Zona 1 • Esquerda", "Zona 2 • Centro", "Zona 3 • Direita"];
                ui.columns(3, |zcols| {
                    for i in 0..3 {
                        let sel = self.selected_rgb_zone == i;
                        let c = self.rgb_zones[i];
                        let btn = egui::Button::new(
                            RichText::new(format!("{}\n{}", znames[i], self.rgb_zone_hex[i]))
                                .size(11.5)
                                .strong()
                                .color(if sel { Color32::WHITE } else { COLOR_TEXT }),
                        )
                        .fill(if sel {
                            COLOR_ACCENT_DIM
                        } else {
                            COLOR_CARD_INNER
                        })
                        .stroke(Stroke::new(
                            if sel { 2.0_f32 } else { 1.2_f32 },
                            c,
                        ))
                        .corner_radius(CornerRadius::same(8));
                        if zcols[i]
                            .add_sized([zcols[i].available_width(), 46.0], btn)
                            .clicked()
                        {
                            self.selected_rgb_zone = i;
                        }
                    }
                });

                ui.add_space(8.0);
                let zi = self.selected_rgb_zone;
                if egui::color_picker::color_picker_color32(
                    ui,
                    &mut self.rgb_zones[zi],
                    egui::color_picker::Alpha::Opaque,
                ) {
                    let c = self.rgb_zones[zi];
                    self.rgb_zone_hex[zi] = format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b());
                    self.has_unsaved_changes = true;
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Hex ({}):", znames[zi])).color(COLOR_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.rgb_zone_hex[zi])
                                .desired_width(92.0)
                                .font(FontId::monospace(13.5)),
                        )
                        .changed()
                    {
                        if let Ok(parsed) = RgbColor::from_hex(&self.rgb_zone_hex[zi]) {
                            self.rgb_zones[zi] = Color32::from_rgb(parsed.r, parsed.g, parsed.b);
                            self.has_unsaved_changes = true;
                        }
                    }
                });

                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Gradientes 3 Zonas:").size(11.5).color(COLOR_MUTED));
                    let grads: [(&str, [RgbColor; 3]); 5] = [
                        (
                            "Cyberpunk",
                            [
                                RgbColor::new(0x00, 0xD4, 0xFF),
                                RgbColor::new(0xA8, 0x55, 0xF7),
                                RgbColor::new(0xFF, 0x00, 0x88),
                            ],
                        ),
                        (
                            "Fogo & Gelo",
                            [
                                RgbColor::new(0x00, 0xC8, 0xFF),
                                RgbColor::new(0xFF, 0xFF, 0xFF),
                                RgbColor::new(0xFF, 0x3B, 0x00),
                            ],
                        ),
                        (
                            "Aurora",
                            [
                                RgbColor::new(0x00, 0xFF, 0x88),
                                RgbColor::new(0x00, 0xCC, 0xFF),
                                RgbColor::new(0x7C, 0x3A, 0xED),
                            ],
                        ),
                        (
                            "Brasil",
                            [
                                RgbColor::new(0x00, 0xCC, 0x44),
                                RgbColor::new(0xFF, 0xD5, 0x00),
                                RgbColor::new(0x00, 0x55, 0xFF),
                            ],
                        ),
                        (
                            "Sunset",
                            [
                                RgbColor::new(0xFF, 0x1E, 0x56),
                                RgbColor::new(0xFF, 0x88, 0x00),
                                RgbColor::new(0xFF, 0xE6, 0x00),
                            ],
                        ),
                    ];
                    for (name, cols) in grads {
                        if ui.small_button(name).clicked() {
                            for k in 0..3 {
                                self.set_zone_color_from_rgb(k, cols[k]);
                            }
                            self.has_unsaved_changes = true;
                        }
                    }
                });
            }

            // Single-color picker for Fixed & Breathing
            if matches!(self.rgb_mode, RgbModeUi::Fixed | RgbModeUi::Breathing) {
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                if egui::color_picker::color_picker_color32(
                    ui,
                    &mut self.rgb_color,
                    egui::color_picker::Alpha::Opaque,
                ) {
                    self.hex_input = format!(
                        "#{:02X}{:02X}{:02X}",
                        self.rgb_color.r(),
                        self.rgb_color.g(),
                        self.rgb_color.b()
                    );
                    self.hex_valid = true;
                    self.has_unsaved_changes = true;
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Hex:").color(COLOR_MUTED));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.hex_input)
                                .desired_width(92.0)
                                .font(FontId::monospace(13.5)),
                        )
                        .changed()
                    {
                        match RgbColor::from_hex(&self.hex_input) {
                            Ok(c) => {
                                self.rgb_color = Color32::from_rgb(c.r, c.g, c.b);
                                self.hex_valid = true;
                                self.has_unsaved_changes = true;
                            }
                            Err(_) => self.hex_valid = false,
                        }
                    }
                    if !self.hex_valid {
                        ui.label(RichText::new("Use #RRGGBB").size(11.5).color(COLOR_ERROR));
                    }

                    ui.add_space(8.0);
                    for (name, c) in PRESET_SWATCHES {
                        let c32 = Color32::from_rgb(c.r, c.g, c.b);
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
                        let is_cur = self.rgb_color == c32;
                        ui.painter().rect(
                            rect,
                            CornerRadius::same(5),
                            c32,
                            Stroke::new(
                                if is_cur { 2.0_f32 } else { 1.0_f32 },
                                if is_cur { Color32::WHITE } else { COLOR_BORDER },
                            ),
                            StrokeKind::Inside,
                        );
                        if resp.on_hover_text(format!("{name} ({c})")).clicked() {
                            self.set_color_from_rgb(c);
                            self.has_unsaved_changes = true;
                        }
                    }
                });
            }

            // Animation sliders
            if matches!(
                self.rgb_mode,
                RgbModeUi::Breathing | RgbModeUi::Cycle | RgbModeUi::ColorWave
            ) {
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Período:").color(COLOR_MUTED));
                    if ui
                        .add(
                            egui::Slider::new(&mut self.rgb_period_ms, 1000..=20000)
                                .step_by(250.0)
                                .suffix(" ms"),
                        )
                        .changed()
                    {
                        self.has_unsaved_changes = true;
                    }
                    ui.label(
                        RichText::new(format!("({:.1} s)", self.rgb_period_ms as f32 / 1000.0))
                            .size(11.5)
                            .color(COLOR_MUTED),
                    );
                });

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Brilho:  ").color(COLOR_MUTED));
                    if ui
                        .add(egui::Slider::new(&mut self.rgb_brightness, 0..=100).suffix("%"))
                        .changed()
                    {
                        self.has_unsaved_changes = true;
                    }
                });
            }

            if self.rgb_mode == RgbModeUi::ColorWave {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Direção:").color(COLOR_MUTED));
                    let cur_dir = WAVE_DIRECTIONS
                        .iter()
                        .find(|(d, _)| *d == self.rgb_wave_direction)
                        .map(|(_, l)| *l)
                        .unwrap_or("Horizontal (Esq -> Dir)");
                    egui::ComboBox::from_id_salt("wave_dir_pick")
                        .selected_text(cur_dir)
                        .show_ui(ui, |ui| {
                            for &(dv, dl) in &WAVE_DIRECTIONS {
                                if ui
                                    .selectable_value(&mut self.rgb_wave_direction, dv, dl)
                                    .changed()
                                {
                                    self.has_unsaved_changes = true;
                                }
                            }
                        });
                });
            }

            ui.add_space(10.0);
            let can_preview = self.ready()
                && (self.hex_valid
                    || !matches!(self.rgb_mode, RgbModeUi::Fixed | RgbModeUi::Breathing));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        can_preview,
                        egui::Button::new("Pré-visualizar RGB no mouse (sem gravar na Flash)"),
                    )
                    .clicked()
                {
                    self.spawn_preview_rgb(ctx);
                }

                if self.is_previewing_rgb {
                    let cancel_btn = egui::Button::new(
                        RichText::new("Sair da Prévia (Voltar p/ Onboard)")
                            .strong()
                            .color(COLOR_WARN),
                    )
                    .fill(COLOR_WARN_BG)
                    .stroke(Stroke::new(1.0_f32, COLOR_WARN.gamma_multiply(0.65)));
                    if ui
                        .add_enabled(self.busy_label.is_none(), cancel_btn)
                        .clicked()
                    {
                        self.spawn_restore_onboard(ctx);
                    }
                }
            });
        });

        ui.add_space(10.0);

        // Idle / Power-Save Mode Card (`0xE6..0xFC`)
        card(ui, |ui| {
            ui.label(
                RichText::new("Modo Inativo (Economia de Energia • 0xE6..0xFC)")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.label(
                RichText::new("Comportamento dos LEDs quando o mouse fica parado por alguns minutos")
                    .size(11.5)
                    .color(COLOR_MUTED),
            );
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                for m in IdleModeUi::ALL {
                    let sel = self.idle_mode == m;
                    let btn = egui::Button::new(
                        RichText::new(m.label())
                            .size(12.0)
                            .strong()
                            .color(if sel { COLOR_ACCENT } else { COLOR_TEXT }),
                    )
                    .fill(if sel {
                        COLOR_ACCENT_DIM
                    } else {
                        COLOR_CARD_INNER
                    })
                    .stroke(Stroke::new(
                        if sel { 1.4_f32 } else { 1.0_f32 },
                        if sel { COLOR_ACCENT } else { COLOR_BORDER },
                    ));
                    if ui.add(btn).clicked() && !sel {
                        self.idle_mode = m;
                        self.has_unsaved_changes = true;
                    }
                }

                if self.idle_mode == IdleModeUi::Custom {
                    ui.label(RichText::new("Cor inativa:").color(COLOR_MUTED));
                    if egui::color_picker::color_edit_button_srgba(
                        ui,
                        &mut self.idle_custom_color,
                        egui::color_picker::Alpha::Opaque,
                    )
                    .changed()
                    {
                        self.has_unsaved_changes = true;
                    }
                }
            });
        });

        ui.add_space(10.0);

        // Quick RGB Themes
        card(ui, |ui| {
            ui.label(
                RichText::new("Temas Rápidos")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.add_space(6.0);
            let themes: [(&str, Color32, LightingEffect); 6] = [
                (
                    "Cyber Cyan",
                    Color32::from_rgb(0, 255, 255),
                    LightingEffect::Fixed {
                        color: RgbColor::new(0x00, 0xFF, 0xFF),
                    },
                ),
                (
                    "3 Zonas Cyberpunk",
                    Color32::from_rgb(168, 85, 247),
                    LightingEffect::ThreeZone {
                        left: RgbColor::new(0x00, 0xD4, 0xFF),
                        center: RgbColor::new(0xA8, 0x55, 0xF7),
                        right: RgbColor::new(0xFF, 0x00, 0x88),
                    },
                ),
                (
                    "Onda LIGHTSYNC",
                    Color32::from_rgb(0, 184, 252),
                    LightingEffect::ColorWave {
                        period_ms: 4500,
                        brightness: 100,
                        direction: 1,
                    },
                ),
                (
                    "Pulso Crimson",
                    Color32::from_rgb(255, 30, 86),
                    LightingEffect::Breathing {
                        color: RgbColor::new(0xFF, 0x1E, 0x56),
                        period_ms: 4000,
                        brightness: 100,
                    },
                ),
                (
                    "Espectro RGB",
                    Color32::from_rgb(0, 255, 136),
                    LightingEffect::Cycle {
                        period_ms: 6000,
                        brightness: 100,
                    },
                ),
                ("Stealth (Off)", COLOR_MUTED, LightingEffect::Off),
            ];

            ui.columns(3, |tcols| {
                for (i, (name, dot, eff)) in themes.into_iter().enumerate() {
                    let col = &mut tcols[i % 3];
                    let btn = egui::Button::new(RichText::new(name).size(12.0).strong().color(COLOR_TEXT))
                        .fill(COLOR_CARD_INNER)
                        .stroke(Stroke::new(1.0_f32, dot.gamma_multiply(0.65)))
                        .corner_radius(CornerRadius::same(7));
                    if col.add_sized([col.available_width(), 32.0], btn).clicked() {
                        self.apply_lighting_to_ui(eff);
                        self.has_unsaved_changes = true;
                    }
                }
            });
        });

        ui.add_space(18.0);
    }

    /// VX6: active hardware profile, automatic backup status and backup export / restore.
    fn draw_vx6_memory_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let busy = self.busy_label.is_some();
        let header = self
            .device_info
            .as_ref()
            .and_then(|i| i.extra_details.iter().find(|(k, _)| k == "Header"))
            .map(|(_, v)| pretty_vx6_profile(v))
            .unwrap_or_else(|| "mouse não lido".into());

        card(ui, |ui| {
            ui.label(
                RichText::new("Perfil ativo do mouse (memória interna)")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.label(
                RichText::new(
                    "O VX6 não troca de Flash: a configuração gravada é sempre a ativa (persistente a cada gravação).",
                )
                .size(11.5)
                .color(COLOR_MUTED),
            );
            ui.add_space(6.0);
            Frame::new()
                .fill(COLOR_ACCENT_DIM)
                .stroke(Stroke::new(1.0_f32, COLOR_ACCENT))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&header).strong().color(COLOR_ACCENT))
                                .truncate(),
                        )
                        .on_hover_text(&header);
                        badge(ui, "ATIVO", COLOR_SUCCESS_BG, COLOR_SUCCESS);
                    });
                });
        });
        ui.add_space(10.0);

        let Some((initial, last)) = driver::fantech_vx6::backup_paths() else {
            return;
        };
        card(ui, |ui| {
            ui.label(
                RichText::new("Backups automáticos")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.label(
                RichText::new(
                    "Antes da primeira gravação de cada sessão o estado do mouse é salvo. Restaurar grava o backup e confere por leitura.",
                )
                .size(11.5)
                .color(COLOR_MUTED),
            );
            ui.add_space(6.0);
            for (title, hint, path) in [
                ("Backup inicial", "estado original, criado uma única vez", &initial),
                ("Último backup", "estado antes da última gravação", &last),
            ] {
                let exists = path.is_file();
                let confirming = self.pending_restore.as_ref() == Some(path);
                Frame::new()
                    .fill(COLOR_CARD_INNER)
                    .stroke(Stroke::new(1.0_f32, if confirming { COLOR_WARN } else { COLOR_BORDER }))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if confirming {
                                    if ui
                                        .add_enabled(
                                            !busy,
                                            egui::Button::new(
                                                RichText::new("Confirmar").strong().color(COLOR_WARN),
                                            )
                                            .fill(COLOR_WARN_BG)
                                            .stroke(Stroke::new(1.0_f32, COLOR_WARN)),
                                        )
                                        .clicked()
                                    {
                                        self.spawn_vx6_memory_op(ctx, Vx6MemOp::Restore(path.clone()));
                                    }
                                    if ui.button("Cancelar").clicked() {
                                        self.pending_restore = None;
                                    }
                                } else if ui
                                    .add_enabled(
                                        exists && self.ready(),
                                        egui::Button::new("Restaurar"),
                                    )
                                    .clicked()
                                {
                                    self.pending_restore = Some(path.clone());
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(title).strong().color(COLOR_TEXT));
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(format!(
                                                    "{hint} • {}",
                                                    backup_file_status(path)
                                                ))
                                                .size(11.0)
                                                .color(if exists { COLOR_MUTED } else { COLOR_WARN }),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                            });
                        });
                    });
                ui.add_space(4.0);
            }
        });
        ui.add_space(10.0);

        card(ui, |ui| {
            ui.label(
                RichText::new("Exportar / Importar backup (.bin)")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.label(
                RichText::new(
                    "Arquivo com a área de perfil (64 bytes). A importação valida o cabeçalho antes de gravar.",
                )
                .size(11.5)
                .color(COLOR_MUTED),
            );
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.vx6_export_path)
                    .desired_width(ui.available_width()),
            );
            ui.add_space(6.0);
            let path = PathBuf::from(self.vx6_export_path.trim());
            let has_dev = self.ready();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(has_dev, egui::Button::new("Exportar estado atual"))
                    .clicked()
                {
                    self.spawn_vx6_memory_op(ctx, Vx6MemOp::Export(path.clone()));
                }
                let importable = has_dev && path.is_file();
                let confirming = self.pending_restore.as_ref() == Some(&path);
                if confirming {
                    if ui
                        .add_enabled(
                            has_dev,
                            egui::Button::new(
                                RichText::new("Confirmar importação").strong().color(COLOR_WARN),
                            )
                            .fill(COLOR_WARN_BG)
                            .stroke(Stroke::new(1.0_f32, COLOR_WARN)),
                        )
                        .clicked()
                    {
                        self.spawn_vx6_memory_op(ctx, Vx6MemOp::Restore(path.clone()));
                    }
                    if ui.button("Cancelar").clicked() {
                        self.pending_restore = None;
                    }
                } else if ui
                    .add_enabled(importable, egui::Button::new("Importar e gravar no mouse"))
                    .on_disabled_hover_text("Informe o caminho de um arquivo .bin existente")
                    .clicked()
                {
                    self.pending_restore = Some(path.clone());
                }
            });
        });
        ui.add_space(10.0);
    }

    fn draw_memory_profiles_section(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let store_path = profiles::default_profiles_path();
        let busy = self.busy_label.is_some();
        let native = self.is_native_led();

        section_header(
            ui,
            "Memória Interna & Perfis Locais",
            if self.is_x11() {
                "Grava direto no mouse (sem slots); aqui ficam seus perfis salvos em TOML"
            } else if native {
                "Perfil ativo e backups da memória do VX6, mais seus perfis salvos em TOML"
            } else {
                "Gerencie os 5 slots Flash do G203 e seus perfis salvos em TOML"
            },
        );
        if native && !self.is_x11() {
            self.draw_vx6_memory_card(ui, ctx);
        }

        // Onboard Flash Slots Card
        let slots: Vec<OnboardSlotInfo> = self
            .device_info
            .as_ref()
            .map(|i| i.onboard_slots.clone())
            .unwrap_or_default();

        if self.caps().supports_onboard_profiles() {
        card(ui, |ui| {
            ui.label(
                RichText::new("Slots de Memória Interna do Mouse (Flash 0x8100)")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.label(
                RichText::new(
                    "Alterne o perfil ativo no mouse ou grave a configuração atual em um slot específico",
                )
                .size(11.5)
                .color(COLOR_MUTED),
            );
            ui.add_space(6.0);

            if slots.is_empty() {
                ui.label(
                    RichText::new("Conecte o mouse para listar os setores Flash disponíveis.")
                        .color(COLOR_MUTED),
                );
            } else {
                let mut activate_sec: Option<u16> = None;
                let mut save_to_sec: Option<u16> = None;

                for s in &slots {
                    Frame::new()
                        .fill(if s.is_active {
                            COLOR_ACCENT_DIM
                        } else {
                            COLOR_CARD_INNER
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if s.is_active { COLOR_ACCENT } else { COLOR_BORDER },
                        ))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(&s.label)
                                        .strong()
                                        .color(if s.is_active { COLOR_ACCENT } else { COLOR_TEXT }),
                                );
                                if s.is_active {
                                    badge(ui, "ATIVO", COLOR_SUCCESS_BG, COLOR_SUCCESS);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if !s.is_rom
                                        && ui
                                            .add_enabled(!busy && !self.stale, egui::Button::new("Gravar Aqui"))
                                            .clicked()
                                    {
                                        save_to_sec = Some(s.sector);
                                    }
                                    if !s.is_active
                                        && ui
                                            .add_enabled(!busy && !self.stale, egui::Button::new("Ativar Slot"))
                                            .clicked()
                                    {
                                        activate_sec = Some(s.sector);
                                    }
                                });
                            });
                        });
                }

                if let Some(sec) = activate_sec {
                    self.spawn_select_slot(ctx, sec);
                } else if let Some(sec) = save_to_sec {
                    self.target_flash_sector = Some(sec);
                    self.spawn_apply_profile(ctx, Some(sec));
                }
            }
        });

        ui.add_space(10.0);
        }

        // Local Profiles (~/.config/mousectl/profiles.toml)
        card(ui, |ui| {
            ui.label(
                RichText::new("Biblioteca de Perfis Locais")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.label(
                RichText::new(format!("Arquivo: {}", store_path.display()))
                    .size(11.0)
                    .color(COLOR_MUTED),
            );
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_profile_name)
                        .desired_width((ui.available_width() - 170.0).clamp(110.0, 220.0))
                        .hint_text("Nome do perfil"),
                );
                let can_save_local = !self.new_profile_name.trim().is_empty()
                    && self.build_profile_config().is_some();
                if ui
                    .add_enabled(can_save_local, egui::Button::new("Salvar Config Atual"))
                    .clicked()
                {
                    if let Some(cfg) = self.build_profile_config() {
                        let name = self.new_profile_name.trim().to_string();
                        if let Some(existing) =
                            self.saved_profiles.iter_mut().find(|p| p.name == name)
                        {
                            existing.config = cfg;
                        } else {
                            self.saved_profiles.push(SavedProfile {
                                name: name.clone(),
                                config: cfg,
                            });
                        }
                        match profiles::save_default_profiles(&self.saved_profiles) {
                            Ok(()) => {
                                self.status = StatusBanner::Success(format!(
                                    "Perfil '{name}' salvo em {}",
                                    store_path.display()
                                ));
                            }
                            Err(e) => self.status = StatusBanner::Error(format!("{e}")),
                        }
                    }
                }
            });

            ui.add_space(6.0);

            if self.saved_profiles.is_empty() {
                ui.label(
                    RichText::new("Nenhum perfil salvo ainda.").color(COLOR_MUTED),
                );
            } else {
                let mut load_idx: Option<(usize, bool)> = None;
                let mut delete_idx: Option<usize> = None;
                let mut commit_rename: Option<(usize, String)> = None;

                for i in 0..self.saved_profiles.len() {
                    let p_clone = self.saved_profiles[i].clone();
                    let dpi_str = p_clone
                        .config
                        .dpi_stages
                        .iter()
                        .map(|d| d.to_string())
                        .collect::<Vec<_>>()
                        .join("/");

                    Frame::new()
                        .fill(COLOR_CARD_INNER)
                        .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    if self.renaming_index == Some(i) {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut self.rename_buffer)
                                                    .desired_width(160.0),
                                            );
                                            if ui.small_button("OK").clicked() {
                                                let nn = self.rename_buffer.trim().to_string();
                                                if !nn.is_empty() {
                                                    commit_rename = Some((i, nn));
                                                }
                                                self.renaming_index = None;
                                            }
                                            if ui.small_button("X").clicked() {
                                                self.renaming_index = None;
                                            }
                                        });
                                    } else {
                                        ui.label(
                                            RichText::new(&p_clone.name)
                                                .size(13.5)
                                                .strong()
                                                .color(COLOR_TEXT),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(format!(
                                            "DPI {dpi_str}  •  {} Hz  •  {}",
                                            p_clone.config.polling_rate_hz,
                                            describe_lighting_short(p_clone.config.lighting)
                                        ))
                                        .size(11.0)
                                        .color(COLOR_MUTED),
                                    );
                                });

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("Excluir").clicked() {
                                        delete_idx = Some(i);
                                    }
                                    if ui.small_button("Renomear").clicked() {
                                        self.renaming_index = Some(i);
                                        self.rename_buffer = p_clone.name.clone();
                                    }
                                    let can_flash = self.ready();
                                    if ui
                                        .add_enabled(
                                            can_flash,
                                            egui::Button::new(
                                                RichText::new("Gravar")
                                                    .size(11.5)
                                                    .strong()
                                                    .color(COLOR_ACCENT),
                                            )
                                            .fill(COLOR_ACCENT_DIM)
                                            .stroke(Stroke::new(1.0_f32, COLOR_ACCENT)),
                                        )
                                        .clicked()
                                    {
                                        load_idx = Some((i, true));
                                    }
                                    if ui.small_button("Carregar").clicked() {
                                        load_idx = Some((i, false));
                                    }
                                });
                            });
                        });
                }

                if let Some((idx, new_name)) = commit_rename {
                    self.saved_profiles[idx].name = new_name.clone();
                    let _ = profiles::save_default_profiles(&self.saved_profiles);
                    self.status =
                        StatusBanner::Success(format!("Perfil renomeado para '{new_name}'."));
                }
                if let Some(idx) = delete_idx {
                    let removed = self.saved_profiles.remove(idx);
                    let _ = profiles::save_default_profiles(&self.saved_profiles);
                    self.status =
                        StatusBanner::Info(format!("Perfil '{}' removido.", removed.name));
                }
                if let Some((idx, and_flash)) = load_idx {
                    let chosen = self.saved_profiles[idx].clone();
                    self.load_profile_config_into_ui(&chosen.config);
                    self.new_profile_name = chosen.name.clone();
                    if and_flash {
                        self.spawn_apply_profile(ctx, None);
                    } else {
                        self.status = StatusBanner::Success(format!(
                            "Perfil '{}' carregado no editor.",
                            chosen.name
                        ));
                    }
                }
            }
        });

        ui.add_space(10.0);

        // Export / Import .toml
        card(ui, |ui| {
            ui.label(
                RichText::new("Exportar / Importar (.toml)")
                    .size(14.0)
                    .strong()
                    .color(COLOR_TEXT),
            );
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.import_export_path)
                    .desired_width(ui.available_width()),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Exportar Atual").clicked() {
                    if let Some(cfg) = self.build_profile_config() {
                        let path = PathBuf::from(self.import_export_path.trim());
                        let name = if self.new_profile_name.trim().is_empty() {
                            "Perfil Exportado".into()
                        } else {
                            self.new_profile_name.trim().to_string()
                        };
                        match profiles::save_profiles_to(
                            &path,
                            &[SavedProfile { name, config: cfg }],
                        ) {
                            Ok(()) => {
                                self.status = StatusBanner::Success(format!(
                                    "Exportado para '{}'.",
                                    path.display()
                                ));
                            }
                            Err(e) => self.status = StatusBanner::Error(format!("{e}")),
                        }
                    }
                }
                if ui
                    .add_enabled(
                        !self.saved_profiles.is_empty(),
                        egui::Button::new("Exportar Todos"),
                    )
                    .clicked()
                {
                    let path = PathBuf::from(self.import_export_path.trim());
                    match profiles::save_profiles_to(&path, &self.saved_profiles) {
                        Ok(()) => {
                            self.status = StatusBanner::Success(format!(
                                "{} perfil(is) exportado(s).",
                                self.saved_profiles.len()
                            ));
                        }
                        Err(e) => self.status = StatusBanner::Error(format!("{e}")),
                    }
                }
                if ui.button("Importar .toml").clicked() {
                    let path = PathBuf::from(self.import_export_path.trim());
                    match profiles::load_profiles_from(&path) {
                        Ok(imported) if !imported.is_empty() => {
                            let count = imported.len();
                            for imp in imported {
                                if let Some(ex) =
                                    self.saved_profiles.iter_mut().find(|p| p.name == imp.name)
                                {
                                    ex.config = imp.config;
                                } else {
                                    self.saved_profiles.push(imp);
                                }
                            }
                            let _ = profiles::save_default_profiles(&self.saved_profiles);
                            self.status = StatusBanner::Success(format!(
                                "{count} perfil(is) importado(s)."
                            ));
                        }
                        Ok(_) => {
                            self.status =
                                StatusBanner::Error("Nenhum perfil encontrado no arquivo.".into());
                        }
                        Err(e) => self.status = StatusBanner::Error(format!("{e}")),
                    }
                }
            });
        });

        ui.add_space(18.0);
    }

    fn can_discard(&self) -> bool {
        self.ready() && self.has_unsaved_changes
    }

    /// Put the screen back to what the mouse holds.
    fn discard_changes(&mut self) {
        let Some(info) = self.device_info.clone() else {
            return;
        };
        let committed = self.committed_lighting();
        if self.is_previewing_rgb {
            self.stop_live_preview(true);
            if let Some(i) = self.device_info.as_mut() {
                i.onboard_mode = Some(true);
            }
        }
        self.status = StatusBanner::Info("Alterações descartadas".into());
        // May replace the status with an error reading the button cache.
        self.sync_from_device_info(&info);
        if let Some(effect) = committed {
            self.apply_lighting_to_ui(effect);
        }
        self.x11_confirm_reset = false;
    }

    /// Ctrl+S applies, Esc discards. Runs before any widget is drawn.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            // Losing focus makes a field being typed in take its value in this frame.
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            self.apply_requested = true;
        }
        // An open field or popup keeps Esc for itself.
        if !self.had_focus
            && !ctx.memory(|m| m.any_popup_open())
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
            && self.can_discard()
        {
            self.discard_changes();
        }
    }

    fn draw_footer(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Frame::new()
            .fill(COLOR_SIDEBAR)
            .inner_margin(Margin::symmetric(14, 7))
            .show(ui, |ui| {
                // Right-hand controls first (fixed width), then the status message gets *all* the
                // remaining width and is ellipsized instead of overlapping or being cut off.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_save = self.ready() && self.build_profile_config().is_some();
                    let pending = can_save && self.has_unsaved_changes;

                    let save_btn = egui::Button::new(
                        RichText::new("Aplicar")
                            .size(13.5)
                            .strong()
                            .color(if pending { theme::CRUST } else { COLOR_MUTED }),
                    )
                    .fill(if pending { COLOR_ACCENT } else { Color32::TRANSPARENT })
                    .stroke(Stroke::new(
                        1.0_f32,
                        if pending { COLOR_ACCENT } else { COLOR_BORDER },
                    ))
                    .min_size(Vec2::new(120.0, 30.0));

                    if ui
                        .add_enabled(can_save, save_btn)
                        .on_hover_text("Grava na memória interna do mouse (Ctrl+S)")
                        .clicked()
                    {
                        self.spawn_apply_profile(ctx, None);
                    }

                    if self.can_discard() {
                        let discard = egui::Button::new(
                            RichText::new("Descartar").size(12.5).color(COLOR_MUTED),
                        )
                        .frame(false)
                        .min_size(Vec2::new(0.0, 30.0));
                        if ui
                            .add(discard)
                            .on_hover_text("Volta ao que está no mouse (Esc)")
                            .clicked()
                        {
                            self.discard_changes();
                        }
                    }

                    if pending {
                        ui.label(
                            RichText::new("Alterações pendentes")
                                .size(12.0)
                                .color(COLOR_WARN),
                        );
                    }

                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if let Some(busy) = &self.busy_label {
                            ui.spinner();
                            ui.add(
                                egui::Label::new(RichText::new(busy.as_str()).color(COLOR_MUTED))
                                    .truncate(),
                            );
                            return;
                        }
                        let (prefix, msg, color) = match &self.status {
                            StatusBanner::Info(m) => ("", m, COLOR_MUTED),
                            StatusBanner::Preview(m) => ("Prévia ", m, COLOR_WARN),
                            StatusBanner::Success(m) => ("", m, COLOR_SUCCESS),
                            StatusBanner::Error(m) => ("Erro: ", m, COLOR_ERROR),
                        };
                        let full = format!("{prefix}{msg}");
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.5, color);
                        ui.add(
                            egui::Label::new(RichText::new(&full).size(12.0).color(
                                if matches!(self.status, StatusBanner::Error(_)) {
                                    color
                                } else {
                                    COLOR_MUTED
                                },
                            ))
                            .truncate(),
                        )
                        .on_hover_text(&full);
                    });
                });
            });
    }
}

impl eframe::App for MouseCtlApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.show(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // If user closed the window while in temporary RGB preview (Host Mode),
        // stop the 0x8081 streamer and restore the mouse to Onboard Memory Mode.
        if self.live_preview.is_some() {
            self.stop_live_preview(true);
        } else if self.is_previewing_rgb {
            let vid = self.selected_vid_pid.map(|(v, _)| v).or(self.filter_vid);
            let pid = self.selected_vid_pid.map(|(_, p)| p).or(self.filter_pid);
            let committed = self.committed_lighting();
            if let Ok(mut mouse) = driver::open_mouse(vid, pid) {
                let _ = mouse.finish_preview(committed);
            }
            self.is_previewing_rgb = false;
        }
        for preview in self.preview_stopping.drain(..) {
            let _ = preview.join();
        }
        if self.writing {
            self.hid.finish();
        }
    }
}

impl MouseCtlApp {
    fn show(&mut self, ctx: &egui::Context) {
        self.poll_worker();
        self.handle_shortcuts(ctx);
        // Keep the "mouse picker" current when a second mouse is plugged in / removed.
        if !self.mouse_scan_running
            && self.busy_label.is_none()
            && self.last_mouse_scan.elapsed() >= MOUSE_SCAN_EVERY
        {
            self.mouse_scan_running = true;
            let tx = self.tx.clone();
            let repaint = ctx.clone();
            self.run_hid(move || {
                let mice = driver::detect_mice().unwrap_or_default();
                let _ = tx.send(WorkerResult::MiceScanned(mice));
                repaint.request_repaint();
            });
        }
        ctx.request_repaint_after(MOUSE_SCAN_EVERY);
        if self.is_x11()
            && !self.battery_running
            && self.battery_polled.is_none_or(|t| t.elapsed() >= BATTERY_EVERY)
        {
            self.battery_running = true;
            self.battery_polled = Some(Instant::now());
            let tx = self.tx.clone();
            let repaint = ctx.clone();
            let vid = self.selected_vid_pid.map(|(v, _)| v);
            let pid = self.selected_vid_pid.map(|(_, p)| p);
            std::thread::spawn(move || {
                let wait = Duration::from_secs(10);
                let level = driver::read_oem_battery(vid, pid, wait);
                let _ = tx.send(WorkerResult::Battery(level.ok().flatten()));
                repaint.request_repaint();
            });
        }
        let led = self.compute_led_frame(ctx);
        let zones = led.zones();

        // Bottom global action bar
        egui::TopBottomPanel::bottom("footer_panel")
            .frame(Frame::NONE)
            .show(ctx, |ui| {
                self.draw_footer(ui, ctx);
            });

        // Fixed left navigation sidebar (G HUB style)
        egui::SidePanel::left("nav_sidebar")
            .resizable(false)
            .exact_width(232.0)
            .frame(
                Frame::new()
                    .fill(COLOR_SIDEBAR)
                    .inner_margin(Margin::symmetric(12, 12)),
            )
            .show(ctx, |ui| {
                self.draw_left_sidebar(ui, ctx, zones);
            });

        // Always-visible illuminated G203 Hero Stage
        egui::SidePanel::left("mouse_hero_stage")
            .resizable(false)
            .exact_width(354.0)
            .frame(
                Frame::new()
                    .fill(COLOR_HERO_BG)
                    .inner_margin(Margin::symmetric(14, 12)),
            )
            .show(ctx, |ui| {
                self.draw_mouse_hero_stage(ui, ctx, &led);
            });

        // Right scrollable configuration inspector
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(COLOR_BG)
                    .inner_margin(Margin::symmetric(14, 14)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.loading() {
                            skeleton(ui);
                            return;
                        }
                        if let Some(path) = self.no_access.clone() {
                            card(ui, |ui| {
                                card_title(ui, "Sem permissão para acessar o mouse");
                                ui.label(
                                    RichText::new(format!(
                                        "O sistema recusou o acesso a {path}: a regra udev do \
                                         mousectl não está instalada ou ainda não foi aplicada. \
                                         Rode ./install.sh na pasta do projeto (ou instale a saída \
                                         de `mousectl udev-rules` em \
                                         /etc/udev/rules.d/70-mousectl.rules) e reconecte o mouse."
                                    ))
                                    .color(COLOR_WARN),
                                );
                                if ui.button("Tentar novamente").clicked() {
                                    self.spawn_refresh(ctx);
                                }
                            });
                            ui.add_space(8.0);
                        }
                        let interactive = self.section == NavSection::MemoryProfiles
                            && self.busy_label.is_none()
                            || self.ready();
                        ui.add_enabled_ui(interactive, |ui| match self.section {
                            NavSection::Performance => self.draw_performance_section(ui),
                            NavSection::Assignments => self.draw_assignments_section(ui),
                            NavSection::Lighting => self.draw_lighting_section(ui, ctx),
                            NavSection::MemoryProfiles => {
                                self.draw_memory_profiles_section(ui, ctx)
                            }
                        });
                    });
            });

        // Push any color/zone/effect edits immediately to the running 0x8081 live preview thread.
        self.sync_live_preview_effect();

        if std::mem::take(&mut self.apply_requested) && self.can_discard() {
            self.spawn_apply_profile(ctx, None);
        }
        self.had_focus = ctx.memory(|m| m.focused().is_some());
    }
}

fn draw_nav_icon(
    p: &egui::Painter,
    nav: NavSection,
    c: Pos2,
    color: Color32,
    zones: [Color32; 3],
) {
    match nav {
        NavSection::Performance => {
            // Precision DPI crosshair / gauge icon
            p.circle_stroke(c, 8.0, Stroke::new(1.6_f32, color));
            p.circle_filled(c, 2.5, color);
            p.line_segment([pos2(c.x - 10.5, c.y), pos2(c.x - 5.5, c.y)], Stroke::new(1.5_f32, color));
            p.line_segment([pos2(c.x + 5.5, c.y), pos2(c.x + 10.5, c.y)], Stroke::new(1.5_f32, color));
            p.line_segment([pos2(c.x, c.y - 10.5), pos2(c.x, c.y - 5.5)], Stroke::new(1.5_f32, color));
            p.line_segment([pos2(c.x, c.y + 5.5), pos2(c.x, c.y + 10.5)], Stroke::new(1.5_f32, color));
        }
        NavSection::Assignments => {
            // Button assignment 2x2 grid icon
            for (dx, dy) in [(-5.0, -5.0), (5.0, -5.0), (-5.0, 5.0), (5.0, 5.0)] {
                let r = Rect::from_center_size(pos2(c.x + dx, c.y + dy), vec2(6.5, 6.5));
                p.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.4_f32, color), StrokeKind::Inside);
            }
        }
        NavSection::Lighting => {
            // 3-zone LIGHTSYNC glowing prism dots
            p.circle_filled(pos2(c.x - 6.0, c.y + 3.0), 3.6, zones[0]);
            p.circle_filled(pos2(c.x, c.y - 5.0), 3.8, zones[1]);
            p.circle_filled(pos2(c.x + 6.0, c.y + 3.0), 3.6, zones[2]);
        }
        NavSection::MemoryProfiles => {
            // Onboard flash chip icon
            let chip = Rect::from_center_size(c, vec2(13.0, 13.0));
            p.rect_stroke(chip, CornerRadius::same(2), Stroke::new(1.5_f32, color), StrokeKind::Inside);
            p.rect_filled(Rect::from_center_size(c, vec2(5.0, 5.0)), CornerRadius::same(1), color);
            for offset in [-3.5_f32, 3.5_f32] {
                p.line_segment([pos2(c.x + offset, chip.top() - 3.0), pos2(c.x + offset, chip.top())], Stroke::new(1.3_f32, color));
                p.line_segment([pos2(c.x + offset, chip.bottom()), pos2(c.x + offset, chip.bottom() + 3.0)], Stroke::new(1.3_f32, color));
            }
        }
    }
}

/// "valid 5A/A5 + VID:PID (profile 2 of 4)" -> "Perfil 2 de 4 (Game I) • cabeçalho válido".
fn pretty_vx6_profile(header: &str) -> String {
    let n = header
        .split("profile ")
        .nth(1)
        .and_then(|r| r.split_whitespace().next())
        .and_then(|d| d.parse::<usize>().ok());
    let valid = if header.starts_with("valid") { "cabeçalho válido" } else { "cabeçalho NÃO reconhecido" };
    match n {
        Some(n) => {
            let name = ["Office", "Game I", "Game II", "Game III"]
                .get(n.saturating_sub(1))
                .copied()
                .unwrap_or("?");
            format!("Perfil {n} de 4 ({name}) • {valid}")
        }
        None => valid.to_string(),
    }
}

/// What may be typed in a DPI badge: the number, with or without "DPI" or a thousands dot.
fn parse_dpi(text: &str) -> Option<f64> {
    let text = text.trim();
    let number = text
        .strip_suffix("DPI")
        .or_else(|| text.strip_suffix("dpi"))
        .unwrap_or(text);
    let digits: String = number
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .collect();
    digits.parse::<u32>().ok().map(f64::from)
}

/// Human readable state of a backup file ("64 bytes • há 2 min" / "ainda não existe").
fn backup_file_status(path: &std::path::Path) -> String {
    let Ok(meta) = std::fs::metadata(path) else {
        return "ainda não existe (criado na primeira gravação)".into();
    };
    let age = meta
        .modified()
        .ok()
        .and_then(|m| m.elapsed().ok())
        .map(|d| {
            let s = d.as_secs();
            match s {
                0..=59 => "agora há pouco".to_string(),
                60..=3599 => format!("há {} min", s / 60),
                3600..=86399 => format!("há {} h", s / 3600),
                _ => format!("há {} dias", s / 86400),
            }
        })
        .unwrap_or_else(|| "data desconhecida".into());
    format!("{} bytes • {age}", meta.len())
}

fn telemetry_tile(ui: &mut egui::Ui, label: &str, value: &str, value_color: Color32) {
    Frame::new()
        .fill(COLOR_CARD)
        .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(6, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(label).size(10.0).color(COLOR_MUTED));
                ui.add(
                    egui::Label::new(RichText::new(value).size(12.5).strong().color(value_color))
                        .wrap(),
                );
            });
        });
}

fn section_header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(19.0).strong().color(COLOR_TEXT));
    ui.label(RichText::new(subtitle).size(12.0).color(COLOR_MUTED));
    ui.add_space(6.0);
}

fn card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(COLOR_CARD)
        .stroke(Stroke::new(1.0_f32, COLOR_BORDER))
        .corner_radius(CornerRadius::same(theme::CARD_RADIUS))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

fn card_title(ui: &mut egui::Ui, title: &str) {
    ui.label(RichText::new(title).size(14.0).strong().color(COLOR_TEXT));
}

fn badge(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(theme::RADIUS))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(fg));
        });
}

/// A badge only as wide as its text, centred by the parent layout.
fn pill(ui: &mut egui::Ui, text: &str, bg: Color32, fg: Color32) {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), FontId::proportional(11.5), fg);
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(18.0, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(theme::RADIUS), bg);
    ui.painter().galley(rect.center() - galley.size() * 0.5, galley, fg);
}

/// Round quick-colour button; true when clicked.
fn swatch(ui: &mut egui::Ui, name: &str, color: Color32, selected: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
    let resp = resp.on_hover_text(name);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, ui.is_enabled(), selected, name)
    });
    let p = ui.painter();
    p.circle_filled(rect.center(), 8.0, color);
    if selected || resp.hovered() {
        let ring = if selected { COLOR_TEXT } else { COLOR_MUTED };
        p.circle_stroke(rect.center(), 10.5, Stroke::new(1.5_f32, ring));
    }
    resp.clicked()
}

/// Colour dot of a DPI stage; a click switches the stage on or off.
fn stage_dot(ui: &mut egui::Ui, i: usize, color: Color32, on: bool, can_toggle: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    let resp = resp.on_hover_text(match (on, can_toggle) {
        (true, true) => "Desativar estágio",
        (true, false) => "Pelo menos um estágio precisa ficar ativo",
        (false, _) => "Ativar estágio",
    });
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            can_toggle,
            on,
            format!("Estágio {}", i + 1),
        )
    });
    let p = ui.painter();
    if on {
        p.circle_filled(rect.center(), 6.0, color);
    } else {
        p.circle_stroke(rect.center(), 5.5, Stroke::new(1.5_f32, color.gamma_multiply(0.5)));
    }
    if resp.hovered() && can_toggle {
        p.circle_stroke(rect.center(), 8.5, Stroke::new(1.0_f32, color));
    }
    resp.clicked() && can_toggle
}

/// Block standing in for content that has not arrived yet.
fn placeholder(ui: &mut egui::Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::CARD_RADIUS),
        theme::INSET,
        Stroke::new(1.0_f32, COLOR_CARD),
        StrokeKind::Inside,
    );
}

fn skeleton(ui: &mut egui::Ui) {
    for height in [44.0, 280.0, 90.0, 120.0] {
        placeholder(ui, height);
        ui.add_space(4.0);
    }
}

/// Button action in the few characters a callout or grid cell has.
fn short_summary(action: &ButtonAction) -> String {
    let short = match action {
        ButtonAction::MouseButton(b) => match b {
            MouseButtonCode::Left => "Esquerdo",
            MouseButtonCode::Right => "Direito",
            MouseButtonCode::Middle => "Meio",
            MouseButtonCode::Back => "Voltar",
            MouseButtonCode::Forward => "Avançar",
        },
        ButtonAction::Special(f) => match f {
            SpecialFunction::DpiCycle => "Ciclo DPI",
            SpecialFunction::DpiShift => "DPI Shift",
            SpecialFunction::DpiUp => "DPI +",
            SpecialFunction::DpiDown => "DPI -",
            SpecialFunction::DefaultDpi => "DPI padrão",
            SpecialFunction::GShift => "G-Shift",
            SpecialFunction::CycleProfiles => "Perfis",
            SpecialFunction::ScrollUp => "Rolar acima",
            SpecialFunction::ScrollDown => "Rolar abaixo",
            SpecialFunction::TiltLeft => "Scroll esq.",
            SpecialFunction::TiltRight => "Scroll dir.",
        },
        ButtonAction::Media(m) => match m {
            MediaKey::PlayPause => "Play/Pause",
            MediaKey::NextTrack => "Próxima",
            MediaKey::PrevTrack => "Anterior",
            MediaKey::Mute => "Mudo",
            MediaKey::VolumeUp => "Volume +",
            MediaKey::VolumeDown => "Volume -",
        },
        ButtonAction::Macro(steps) => return format!("Macro ({})", steps.len()),
        ButtonAction::Raw(raw) if vendor_label(*raw).is_some() => {
            match vendor_label(*raw).unwrap_or_default() {
                "Disparo (fire)" => "Disparo",
                "Player de mídia" => "Player mídia",
                "Meu computador" => "Meu PC",
                "Navegador: recarregar" => "Recarregar",
                label => return label.replace("Navegador: ", "Nav. "),
            }
        }
        other => return truncate_label(&other.summary(), 13),
    };
    short.to_string()
}

fn describe_lighting_short(effect: LightingEffect) -> String {
    match effect {
        LightingEffect::Off => "Off".into(),
        LightingEffect::Fixed { color } => format!("Fixed {color}"),
        LightingEffect::Breathing { color, .. } => format!("Breathing {color}"),
        LightingEffect::Cycle { .. } => "Cycle".into(),
        LightingEffect::ColorWave { .. } => "ColorWave".into(),
        LightingEffect::ThreeZone { .. } => "3 Zonas".into(),
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{out}...")
    } else {
        out
    }
}

/// Pure 3-zone RGB frame evaluator used by the unified `0x8081` live preview streamer (~30 FPS).
fn compute_effect_zones_rgb(effect: LightingEffect, elapsed_s: f32) -> [RgbColor; 3] {
    match effect {
        LightingEffect::Off => [RgbColor::new(0, 0, 0); 3],
        LightingEffect::Fixed { color } => [color; 3],
        LightingEffect::ThreeZone {
            left,
            center,
            right,
        } => [left, center, right],
        LightingEffect::Breathing {
            color,
            period_ms,
            brightness,
        } => {
            let period_s = (period_ms.max(500) as f32) / 1000.0;
            let bright = (brightness.min(100) as f32) / 100.0;
            let phase = (elapsed_s / period_s) * std::f32::consts::TAU;
            let pulse = (0.5 - 0.5 * phase.cos()) * bright;
            let scaled = RgbColor::new(
                (color.r as f32 * pulse).round() as u8,
                (color.g as f32 * pulse).round() as u8,
                (color.b as f32 * pulse).round() as u8,
            );
            [scaled; 3]
        }
        LightingEffect::Cycle {
            period_ms,
            brightness,
        } => {
            let period_s = (period_ms.max(500) as f32) / 1000.0;
            let bright = (brightness.min(100) as f32) / 100.0;
            let hue = (elapsed_s / period_s).rem_euclid(1.0);
            let c = hsv_to_color32(hue, 1.0, bright);
            [RgbColor::new(c.r(), c.g(), c.b()); 3]
        }
        LightingEffect::ColorWave {
            period_ms,
            brightness,
            direction,
        } => {
            let period_s = (period_ms.max(500) as f32) / 1000.0;
            let bright = (brightness.min(100) as f32) / 100.0;
            let shift = (elapsed_s / period_s).rem_euclid(1.0);
            let fracs = [0.0_f32, 0.33_f32, 0.66_f32];
            let mut out = [RgbColor::new(0, 0, 0); 3];
            for (idx, &frac) in fracs.iter().enumerate() {
                let hue = match direction {
                    6 => (frac + shift).rem_euclid(1.0),
                    3 => {
                        let d = if idx == 1 { 0.0 } else { 0.35 };
                        (d - shift).rem_euclid(1.0)
                    }
                    8 => {
                        let d = if idx == 1 { 0.0 } else { 0.35 };
                        (d + shift).rem_euclid(1.0)
                    }
                    _ => (frac - shift).rem_euclid(1.0),
                };
                let c = hsv_to_color32(hue, 1.0, bright);
                out[idx] = RgbColor::new(c.r(), c.g(), c.b());
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compute_effect_zones_rgb_all_modes() {
        assert_eq!(
            compute_effect_zones_rgb(LightingEffect::Off, 0.5),
            [RgbColor::new(0, 0, 0); 3]
        );
        let cyan = RgbColor::new(0, 255, 255);
        assert_eq!(
            compute_effect_zones_rgb(LightingEffect::Fixed { color: cyan }, 1.2),
            [cyan; 3]
        );
        let three = LightingEffect::ThreeZone {
            left: RgbColor::new(255, 0, 0),
            center: RgbColor::new(0, 255, 0),
            right: RgbColor::new(0, 0, 255),
        };
        assert_eq!(
            compute_effect_zones_rgb(three, 0.0),
            [
                RgbColor::new(255, 0, 0),
                RgbColor::new(0, 255, 0),
                RgbColor::new(0, 0, 255)
            ]
        );
        // Breathing at t = period/2 hits peak full color
        let breath_peak = compute_effect_zones_rgb(
            LightingEffect::Breathing {
                color: RgbColor::new(200, 100, 50),
                period_ms: 4000,
                brightness: 100,
            },
            2.0,
        );
        assert_eq!(breath_peak, [RgbColor::new(200, 100, 50); 3]);

        // ColorWave produces 3 distinct hues across Left, Center, Right
        let wave = compute_effect_zones_rgb(
            LightingEffect::ColorWave {
                period_ms: 5000,
                brightness: 100,
                direction: 1,
            },
            0.0,
        );
        assert_ne!(wave[0], wave[1]);
        assert_ne!(wave[1], wave[2]);
    }

    #[test]
    fn x11_vendor_functions_fit_their_chips() {
        use crate::driver::attack_shark_x11_buttons::{parse_action, vendor_action_names};
        for name in vendor_action_names() {
            let label = short_summary(&parse_action(&format!("x11:{name}")).unwrap());
            assert!(!label.ends_with("...") && label.chars().count() <= 13, "{name}: {label}");
        }
    }
}
