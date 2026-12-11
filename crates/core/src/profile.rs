//! Profiles (one overlay layout each), application settings, and their JSON storage.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::model::Document;
use crate::presets::{LayoutPreset, ACCENT};

/// Identifies a game or application window across launches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TargetMatch {
    /// Executable file name, lower-case (`game.exe`). Empty for monitor targets.
    pub exe: String,
    /// Last seen window title (informational; matching uses `exe`).
    pub title: String,
    /// `Some(index)` when targeting a whole monitor.
    pub monitor: Option<u32>,
}

impl TargetMatch {
    pub fn matches_exe(&self, exe_path: &str) -> bool {
        if self.exe.is_empty() {
            return false;
        }
        let name = exe_path.rsplit(['\\', '/']).next().unwrap_or(exe_path);
        name.eq_ignore_ascii_case(&self.exe)
    }

    pub fn label(&self) -> String {
        if let Some(m) = self.monitor {
            return format!("Monitor {}", m + 1);
        }
        if self.title.is_empty() {
            self.exe.clone()
        } else {
            format!("{} ({})", self.title, self.exe)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Executables this profile switches to automatically (lower-case file names).
    pub games: Vec<String>,
    pub document: Document,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: "Untitled".into(),
            games: Vec::new(),
            document: Document::default(),
        }
    }
}

impl Profile {
    pub fn from_preset(name: &str, preset: LayoutPreset, w: f32, h: f32) -> Self {
        Self {
            id: new_id(),
            name: name.into(),
            games: Vec::new(),
            document: preset.build(w, h),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    /// MOD_ALT=1, MOD_CONTROL=2, MOD_SHIFT=4, MOD_WIN=8 (Win32 `RegisterHotKey` flags).
    pub modifiers: u32,
    /// Virtual-key code.
    pub vk: u32,
}

impl Hotkey {
    pub fn label(&self) -> String {
        let mut s = String::new();
        if self.modifiers & 2 != 0 {
            s.push_str("Ctrl+");
        }
        if self.modifiers & 4 != 0 {
            s.push_str("Shift+");
        }
        if self.modifiers & 1 != 0 {
            s.push_str("Alt+");
        }
        if self.modifiers & 8 != 0 {
            s.push_str("Win+");
        }
        s.push_str(&vk_name(self.vk));
        s
    }
}

pub fn vk_name(vk: u32) -> String {
    match vk {
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).map(|c| c.to_string()).unwrap_or_default(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x13 => "Pause".into(),
        0x91 => "ScrollLock".into(),
        0xC0 => "`".into(),
        other => format!("VK{other:02X}"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VisibilityMode {
    /// Show while the target window is in the foreground (and not minimized).
    #[default]
    TargetFocused,
    /// Show whenever the target window exists.
    Always,
}

/// The editor's own look (the overlay is styled per profile, see `styles`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EditorTheme {
    /// Charcoal (the original look).
    #[default]
    Dark,
    /// Pure black surfaces, for OLED screens and dark rooms.
    Midnight,
    /// Softer, lighter grays.
    Graphite,
    Light,
}

impl EditorTheme {
    pub const ALL: [EditorTheme; 4] = [EditorTheme::Dark, EditorTheme::Midnight, EditorTheme::Graphite, EditorTheme::Light];

    pub fn label(self) -> &'static str {
        match self {
            EditorTheme::Dark => "Dark",
            EditorTheme::Midnight => "Midnight",
            EditorTheme::Graphite => "Graphite",
            EditorTheme::Light => "Light",
        }
    }

    pub fn is_light(self) -> bool {
        self == EditorTheme::Light
    }
}

/// One-click accent colors offered in Settings → Appearance.
pub const ACCENT_PRESETS: [(&str, u32); 8] = [
    ("Green", 0x4ADE80),
    ("Teal", 0x2DD4BF),
    ("Blue", 0x60A5FA),
    ("Violet", 0xA78BFA),
    ("Pink", 0xF472B6),
    ("Red", 0xF87171),
    ("Orange", 0xFB923C),
    ("Yellow", 0xFACC15),
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub accent: Color,
    pub editor_theme: EditorTheme,
    pub active_profile: Option<String>,
    pub default_profile: Option<String>,
    pub overlay_enabled: bool,
    pub target: Option<TargetMatch>,
    pub auto_switch_profiles: bool,
    pub auto_detect_games: bool,
    pub visibility: VisibilityMode,
    /// Overlay redraw rate in Hz (values change at the sensor rate; this bounds frametime
    /// graph smoothness).
    pub overlay_hz: u32,
    pub sensor_interval_ms: u32,
    pub toggle_hotkey: Hotkey,
    /// Starts and stops a benchmark recording (in game and in the editor).
    pub record_hotkey: Hotkey,
    /// Adapter index for `gpu.*`; `None` = automatic (the discrete GPU). Stored under a new
    /// key: 0.1.x saved `selected_gpu: 0` by default, which is the iGPU on laptops.
    pub gpu: Option<usize>,
    /// Provider sensor id used for `cpu.temp` (`None` = automatic).
    pub cpu_temp_sensor: Option<String>,
    pub minimize_to_tray: bool,
    /// Start elevated (one UAC prompt) so frame timing and CPU sensors work.
    pub run_as_admin: bool,
    pub start_minimized: bool,
    pub enable_hwinfo: bool,
    pub enable_lhm: bool,
    pub show_grid: bool,
    pub snap_to_grid: bool,
    pub grid_size: f32,
    pub show_reference: bool,
    /// Resizing on the canvas scales the contents (text size, spacing, line widths) with the box.
    pub scale_content: bool,
    /// Look for a new FrameKit release on GitHub at start (and every few hours).
    pub check_updates: bool,
    /// A release the user chose to skip (its tag).
    pub skipped_update: Option<String>,
    /// Opt-in: offer to send a hardware compatibility report (never sent automatically).
    pub share_diagnostics: bool,
    /// The problems FrameKit last suggested a report for (asked once per set of problems).
    pub diagnostics_prompted: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            accent: ACCENT,
            editor_theme: EditorTheme::Dark,
            active_profile: None,
            default_profile: None,
            overlay_enabled: false,
            target: None,
            auto_switch_profiles: true,
            auto_detect_games: true,
            visibility: VisibilityMode::TargetFocused,
            overlay_hz: 30,
            sensor_interval_ms: 500,
            toggle_hotkey: Hotkey {
                modifiers: 2 | 4,
                vk: 0x79, // F10
            },
            record_hotkey: Hotkey {
                modifiers: 2 | 4,
                vk: 0x7A, // F11
            },
            gpu: None,
            cpu_temp_sensor: None,
            minimize_to_tray: true,
            run_as_admin: true,
            start_minimized: false,
            enable_hwinfo: true,
            enable_lhm: true,
            show_grid: true,
            snap_to_grid: false,
            grid_size: 8.0,
            show_reference: true,
            scale_content: true,
            check_updates: true,
            skipped_update: None,
            share_diagnostics: false,
            diagnostics_prompted: None,
        }
    }
}

impl Settings {
    pub fn sanitize(&mut self) {
        self.overlay_hz = self.overlay_hz.clamp(1, 144);
        self.sensor_interval_ms = self.sensor_interval_ms.clamp(100, 5000);
        if self.grid_size.is_nan() || self.grid_size < 1.0 {
            self.grid_size = 8.0;
        }
    }
}

pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let c = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{:x}{:04x}", t, c & 0xffff)
}

/// JSON files under a base directory: `settings.json` and `profiles/<id>.json`.
pub struct Store {
    pub dir: PathBuf,
}

#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

fn err<E: std::fmt::Display>(ctx: &str) -> impl FnOnce(E) -> StoreError + '_ {
    move |e| StoreError(format!("{ctx}: {e}"))
}

/// Writes atomically (temp file + rename) so a crash never leaves a truncated profile.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), StoreError> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(err("create directory"))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data).map_err(err("write"))?;
    fs::rename(&tmp, path).map_err(err("rename"))?;
    Ok(())
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn profiles_dir(&self) -> PathBuf {
        self.dir.join("profiles")
    }

    fn safe_id(id: &str) -> bool {
        !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }

    pub fn load_settings(&self) -> Settings {
        let mut s: Settings = fs::read(self.dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.sanitize();
        s
    }

    pub fn save_settings(&self, s: &Settings) -> Result<(), StoreError> {
        let data = serde_json::to_vec_pretty(s).map_err(err("serialize settings"))?;
        write_atomic(&self.dir.join("settings.json"), &data)
    }

    /// Loads all profiles, skipping unreadable files (reported in the second value).
    pub fn load_profiles(&self) -> (Vec<Profile>, Vec<String>) {
        let mut out = Vec::new();
        let mut problems = Vec::new();
        let Ok(rd) = fs::read_dir(self.profiles_dir()) else {
            return (out, problems);
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            match fs::read(&p).map_err(|e| e.to_string()).and_then(|b| parse_profile(&b)) {
                Ok(mut prof) => {
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        if Self::safe_id(stem) {
                            prof.id = stem.to_string();
                        }
                    }
                    out.push(prof)
                }
                Err(e) => problems.push(format!("{}: {e}", p.display())),
            }
        }
        out.sort_by_key(|a| a.name.to_lowercase());
        (out, problems)
    }

    pub fn save_profile(&self, p: &Profile) -> Result<(), StoreError> {
        if !Self::safe_id(&p.id) {
            return Err(StoreError(format!("invalid profile id {:?}", p.id)));
        }
        let data = serde_json::to_vec_pretty(p).map_err(err("serialize profile"))?;
        write_atomic(&self.profiles_dir().join(format!("{}.json", p.id)), &data)
    }

    pub fn delete_profile(&self, id: &str) -> Result<(), StoreError> {
        if !Self::safe_id(id) {
            return Err(StoreError("invalid profile id".into()));
        }
        let path = self.profiles_dir().join(format!("{id}.json"));
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StoreError(e.to_string())),
        }
    }
}

/// Parses an imported or stored profile and repairs structural problems.
pub fn parse_profile(bytes: &[u8]) -> Result<Profile, String> {
    let mut p: Profile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    p.document.repair();
    if p.name.trim().is_empty() {
        p.name = "Imported".into();
    }
    p.games = p.games.iter().map(|g| g.to_lowercase()).collect();
    Ok(p)
}

pub fn export_profile(p: &Profile) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_load_with_the_dark_theme() {
        let s: Settings = serde_json::from_str(r##"{"accent":"#4ADE80FF","overlay_hz":60}"##).unwrap();
        assert_eq!(s.editor_theme, EditorTheme::Dark);
        assert_eq!(s.overlay_hz, 60);
        let s: Settings = serde_json::from_str(r#"{"editor_theme":"Light"}"#).unwrap();
        assert!(s.editor_theme.is_light());
    }

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("framekit-test-{}", new_id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn profiles_roundtrip_on_disk() {
        let dir = tmp();
        let store = Store::new(&dir);
        let p = Profile::from_preset("Detailed", LayoutPreset::Detailed, 1920.0, 1080.0);
        store.save_profile(&p).unwrap();
        let (loaded, problems) = store.load_profiles();
        assert!(problems.is_empty());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0], p);
        store.delete_profile(&p.id).unwrap();
        assert!(store.load_profiles().0.is_empty());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn settings_default_when_missing_and_roundtrip() {
        let dir = tmp();
        let store = Store::new(&dir);
        assert_eq!(store.load_settings(), Settings::default());
        let s = Settings {
            overlay_hz: 60,
            accent: Color::hex(0x123456),
            ..Default::default()
        };
        store.save_settings(&s).unwrap();
        assert_eq!(store.load_settings(), s);
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_path_traversal_ids() {
        let store = Store::new(tmp());
        let p = Profile {
            id: "../evil".into(),
            ..Default::default()
        };
        assert!(store.save_profile(&p).is_err());
        assert!(store.delete_profile("..\\x").is_err());
    }

    #[test]
    fn import_repairs_broken_documents() {
        let mut p = Profile::from_preset("x", LayoutPreset::MinimalFps, 1920.0, 1080.0);
        p.document.roots.push(9999);
        p.document.next_id = 0;
        let bytes = export_profile(&p).unwrap();
        let back = parse_profile(&bytes).unwrap();
        assert!(!back.document.roots.contains(&9999));
        assert!(back.document.next_id > *back.document.nodes.keys().max().unwrap());
    }

    #[test]
    fn target_match() {
        let t = TargetMatch {
            exe: "game.exe".into(),
            ..Default::default()
        };
        assert!(t.matches_exe("C:\\Games\\Game.EXE"));
        assert!(!t.matches_exe("C:\\other.exe"));
    }

    #[test]
    fn hotkey_label() {
        assert_eq!(Settings::default().toggle_hotkey.label(), "Ctrl+Shift+F10");
        assert_eq!(Settings::default().record_hotkey.label(), "Ctrl+Shift+F11");
    }
}
