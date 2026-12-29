use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::hotkey::HotkeyBinding;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLang {
    Ru,
    En,
}

impl UiLang {
    pub fn detect_system() -> Self {
        match sys_locale::get_locale() {
            Some(loc) if loc.to_ascii_lowercase().starts_with("ru") => Self::Ru,
            _ => Self::En,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Ru => "ru",
            Self::En => "en",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DictationLang {
    Auto,
    Fixed(String),
}

impl Default for DictationLang {
    fn default() -> Self {
        Self::Auto
    }
}

impl DictationLang {
    pub fn badge(&self) -> String {
        match self {
            Self::Auto => "AUTO".to_string(),
            Self::Fixed(code) => code.to_ascii_uppercase(),
        }
    }
}

impl Serialize for DictationLang {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => serializer.serialize_str("auto"),
            Self::Fixed(code) => serializer.serialize_str(code),
        }
    }
}

impl<'de> Deserialize<'de> for DictationLang {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        let trimmed = s.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            Ok(Self::Auto)
        } else {
            Ok(Self::Fixed(trimmed.to_ascii_lowercase()))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HotkeyMode {
    Toggle,
    Hold,
}

impl Default for HotkeyMode {
    fn default() -> Self {
        Self::Toggle
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OverlayMode {
    Droplet,
    Bar,
}

impl Default for OverlayMode {
    fn default() -> Self {
        Self::Droplet
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub ui_lang: UiLang,
    pub dictation_lang: DictationLang,
    pub hotkey_mode: HotkeyMode,
    pub hotkey: HotkeyBinding,
    pub overlay_mode: OverlayMode,
    pub input_device: Option<String>,
    pub auto_paste: bool,
    pub auto_paragraphs: bool,
    pub auto_start: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ui_lang: UiLang::detect_system(),
            dictation_lang: DictationLang::Auto,
            hotkey_mode: HotkeyMode::Toggle,
            hotkey: HotkeyBinding::default_binding(),
            overlay_mode: OverlayMode::Droplet,
            input_device: None,
            auto_paste: true,
            auto_paragraphs: true,
            auto_start: false,
        }
    }
}

fn portable_dir_for_exe(exe_path: &Path) -> Option<PathBuf> {
    let dir = exe_path.parent()?;
    let name_has_portable = exe_path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase().contains("portable"))
        .unwrap_or(false);
    let marker_exists = dir.join("portable").exists() || dir.join("portable.txt").exists();
    if name_has_portable || marker_exists {
        Some(dir.join("data"))
    } else {
        None
    }
}

pub fn portable_data_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    portable_dir_for_exe(&exe)
}

pub fn app_data_dir() -> PathBuf {
    if let Some(dir) = portable_data_dir() {
        return dir;
    }
    if let Some(proj) = ProjectDirs::from("org", "tinysay", "TinySay") {
        proj.data_local_dir().to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("tinysay-data")
    }
}

pub fn models_dir() -> PathBuf {
    app_data_dir().join("models")
}

pub fn config_path() -> PathBuf {
    if let Some(dir) = portable_data_dir() {
        return dir.join("config.json");
    }
    if let Some(proj) = ProjectDirs::from("org", "tinysay", "TinySay") {
        proj.config_dir().join("config.json")
    } else {
        app_data_dir().join("config.json")
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| format!("serialize config: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json).map_err(|e| format!("write temp config: {e}"))?;
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        fs::rename(&tmp, &path).map_err(|e| format!("replace config: {e}"))?;
        Ok(())
    }
}

pub fn is_autostart_enabled() -> bool {
    crate::platform::autostart::is_enabled()
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    crate::platform::autostart::set_enabled(enabled)
}

#[cfg(test)]
mod tests {
    use super::AppConfig;
    use crate::platform::autostart::format_autostart_command;

    #[test]
    fn legacy_config_defaults_autostart() {
        let cfg: AppConfig = serde_json::from_str("{}").expect("empty json should deserialize");
        assert!(!cfg.auto_start);
    }

    #[test]
    fn autostart_command_quotes_path_with_spaces() {
        let cmd = format_autostart_command(r"C:\Program Files\TinySay\tinysay.exe");
        assert_eq!(cmd, r#""C:\Program Files\TinySay\tinysay.exe" --autostart"#);
    }

    #[test]
    fn portable_mode_activates_for_portable_exe_name() {
        let dir = std::env::temp_dir().join("tinysay-portable-name-test");
        let _ = std::fs::remove_dir_all(&dir);
        let exe = dir.join("tinysay-portable-windows-x86_64.exe");
        assert_eq!(
            super::portable_dir_for_exe(&exe),
            Some(dir.join("data"))
        );
    }

    #[test]
    fn portable_mode_activates_for_marker_file() {
        let dir = std::env::temp_dir().join("tinysay-portable-marker-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let exe = dir.join("tinysay.exe");
        assert_eq!(super::portable_dir_for_exe(&exe), None);

        std::fs::write(dir.join("portable.txt"), b"").expect("write marker");
        assert_eq!(super::portable_dir_for_exe(&exe), Some(dir.join("data")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
