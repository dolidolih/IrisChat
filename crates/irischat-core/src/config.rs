use anyhow::Result;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const APP_ID: &str = "dev.dolidoli.irischat";
pub const MIN_SIDEBAR_WIDTH: i32 = 220;
pub const MAX_SIDEBAR_WIDTH: i32 = 520;
pub const DEFAULT_SIDEBAR_WIDTH: i32 = 310;
pub const MIN_UI_ZOOM: f32 = 0.5;
pub const MAX_UI_ZOOM: f32 = 2.5;
pub const DEFAULT_UI_ZOOM: f32 = 1.0;
pub const UI_ZOOM_STEP: f32 = 0.1;

pub fn clamp_ui_zoom(zoom: f32) -> f32 {
    if !zoom.is_finite() {
        return DEFAULT_UI_ZOOM;
    }
    let snapped = (zoom * 100.0).round() / 100.0;
    snapped.clamp(MIN_UI_ZOOM, MAX_UI_ZOOM)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub iris_url: String,
    pub emoticon_cdn_url: Option<String>,
    pub notifications_enabled: bool,
    pub notify_all_rooms: bool,
    pub show_plus_chat_in_regular: bool,
    pub show_sidebar: bool,
    pub sidebar_width: i32,
    pub ui_zoom: f32,
    pub page_size: usize,
    #[serde(alias = "dms_theme_sync")]
    pub system_theme_sync: bool,
    pub last_room_id: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            iris_url: String::new(),
            emoticon_cdn_url: None,
            notifications_enabled: true,
            notify_all_rooms: true,
            show_plus_chat_in_regular: true,
            show_sidebar: true,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            ui_zoom: DEFAULT_UI_ZOOM,
            page_size: 50,
            system_theme_sync: true,
            last_room_id: None,
        }
    }
}

impl AppConfig {
    pub fn has_iris_url(&self) -> bool {
        !self.iris_url.trim().is_empty()
    }

    pub fn config_path() -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("dev", "dolidoli", "irischat") {
            dirs.config_dir().join("config.toml")
        } else {
            PathBuf::from(".irischat.toml")
        }
    }

    pub fn cache_dir() -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("dev", "dolidoli", "irischat") {
            dirs.cache_dir().to_path_buf()
        } else {
            std::env::temp_dir().join("irischat-cache")
        }
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(content) = fs::read_to_string(&path)
            && let Ok(mut cfg) = toml::from_str::<AppConfig>(&content)
        {
            cfg.iris_url = normalize_base_url(&cfg.iris_url);
            cfg.sidebar_width = cfg
                .sidebar_width
                .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
            cfg.ui_zoom = clamp_ui_zoom(cfg.ui_zoom);
            if cfg.page_size == 0 || cfg.page_size > 100 {
                cfg.page_size = 50;
            }
            return cfg;
        }
        Self::default()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        fs::write(path, content)?;
        Ok(())
    }
}

pub fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        format!("http://{trimmed}")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_empty_iris_url_and_parses_legacy_theme_key() {
        let def = AppConfig::default();
        assert!(!def.has_iris_url());
        assert!(def.system_theme_sync);
        assert_eq!(normalize_base_url("   "), "");
        assert_eq!(
            normalize_base_url("127.0.0.1:3000/"),
            "http://127.0.0.1:3000"
        );

        let legacy = "iris_url = \"http://localhost:3000\"\ndms_theme_sync = false\n";
        let parsed: AppConfig = toml::from_str(legacy).unwrap();
        assert_eq!(parsed.iris_url, "http://localhost:3000");
        assert!(!parsed.system_theme_sync);
    }
}
