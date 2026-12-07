use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;
use tracing::{debug, info, warn};

#[allow(dead_code)]
#[derive(Debug, Clone, Deserialize)]
pub struct ThemePalette {
    pub background: String,
    pub surface: String,
    pub surface_container_low: String,
    pub surface_container: String,
    pub surface_container_high: String,
    pub surface_container_highest: String,
    pub on_surface: String,
    pub on_surface_variant: String,
    pub primary: String,
    pub on_primary: String,
    pub primary_container: String,
    pub on_primary_container: String,
    pub secondary: String,
    pub secondary_container: String,
    pub on_secondary_container: String,
    pub tertiary: String,
    pub outline: String,
    pub outline_variant: String,
    pub error: String,
    pub on_error: String,
}

impl ThemePalette {
    pub fn default_dark() -> Self {
        Self {
            background: "#0f0d12".into(),
            surface: "#0f0d12".into(),
            surface_container_low: "#141317".into(),
            surface_container: "#1b191e".into(),
            surface_container_high: "#211f24".into(),
            surface_container_highest: "#27252b".into(),
            on_surface: "#fdf7fe".into(),
            on_surface_variant: "#aea9b0".into(),
            primary: "#ba9eff".into(),
            on_primary: "#39008c".into(),
            primary_container: "#ae8dff".into(),
            on_primary_container: "#2b006e".into(),
            secondary: "#c08cf7".into(),
            secondary_container: "#5e2c91".into(),
            on_secondary_container: "#e3c4ff".into(),
            tertiary: "#ff97b5".into(),
            outline: "#78747a".into(),
            outline_variant: "#49474c".into(),
            error: "#ff6e84".into(),
            on_error: "#490013".into(),
        }
    }

    pub fn default_light() -> Self {
        Self {
            background: "#f8f7fb".into(),
            surface: "#f8f7fb".into(),
            surface_container_low: "#f2f0f6".into(),
            surface_container: "#ece9f1".into(),
            surface_container_high: "#e5e1ec".into(),
            surface_container_highest: "#ded9e6".into(),
            on_surface: "#1c1b1f".into(),
            on_surface_variant: "#5b5863".into(),
            primary: "#6750a4".into(),
            on_primary: "#ffffff".into(),
            primary_container: "#eaddff".into(),
            on_primary_container: "#21005d".into(),
            secondary: "#625b71".into(),
            secondary_container: "#e8def8".into(),
            on_secondary_container: "#1d192b".into(),
            tertiary: "#7d5260".into(),
            outline: "#79747e".into(),
            outline_variant: "#cac4d0".into(),
            error: "#b3261e".into(),
            on_error: "#ffffff".into(),
        }
    }
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::default_dark()
    }
}

#[derive(Debug, Clone)]
pub struct AppTheme {
    pub is_dark: bool,
    /// True when an external desktop palette file explicitly supplied colors/mode.
    pub from_external_palette: bool,
    pub palette: ThemePalette,
    pub font_family: String,
    pub mono_font_family: String,
    pub font_scale: f32,
}

impl Default for AppTheme {
    fn default() -> Self {
        Self::default_for_mode(true)
    }
}

#[derive(Debug, Deserialize)]
struct ExternalColorsFile {
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    colors: Option<ExternalColorModes>,
}

#[derive(Debug, Deserialize)]
struct ExternalColorModes {
    dark: Option<ThemePalette>,
    light: Option<ThemePalette>,
}

#[derive(Debug, Deserialize)]
struct ExternalTypographyFile {
    #[serde(rename = "fontFamily")]
    font_family: Option<String>,
    #[serde(rename = "monoFontFamily")]
    mono_font_family: Option<String>,
    #[serde(rename = "fontScale")]
    font_scale: Option<f32>,
}

impl AppTheme {
    pub fn default_for_mode(is_dark: bool) -> Self {
        Self {
            is_dark,
            from_external_palette: false,
            palette: if is_dark {
                ThemePalette::default_dark()
            } else {
                ThemePalette::default_light()
            },
            font_family: default_sans_font_family().into(),
            mono_font_family: default_mono_font_family().into(),
            font_scale: 1.0,
        }
    }

    pub fn base_font_px(&self) -> f32 {
        (14.0 * self.font_scale).round().max(11.0)
    }

    pub fn small_font_px(&self) -> f32 {
        (self.base_font_px() - 2.0).max(11.0)
    }

    pub fn tiny_font_px(&self) -> f32 {
        (self.base_font_px() - 3.0).max(11.0)
    }

    pub fn chip_font_px(&self) -> f32 {
        (self.base_font_px() - 4.0).max(10.0)
    }

    pub fn title_font_px(&self) -> f32 {
        self.base_font_px() + 1.0
    }

    /// Optional external Material palette directory (e.g. DankMaterialShell cache if installed).
    pub fn external_palette_dir() -> Option<PathBuf> {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|h| PathBuf::from(h).join(".cache").join("dms"))
    }

    pub fn load_from_system(prefer_dark: bool) -> Self {
        let mut theme = Self::default_for_mode(prefer_dark);

        // 1. Optional user-provided custom theme JSON in IrisChat config dir
        if let Some(cfg_dir) = crate::config::AppConfig::config_path().parent() {
            let custom_path = cfg_dir.join("theme.json");
            if let Ok(raw) = fs::read_to_string(&custom_path) {
                theme.apply_colors_json(&raw);
                return theme;
            }
        }

        // 2. Optional live desktop palette cache (e.g. matugen / desktop shell palette)
        let Some(dir) = Self::external_palette_dir() else {
            return theme;
        };

        let colors_path = dir.join("dms-colors.json");
        if let Ok(raw) = fs::read_to_string(&colors_path) {
            theme.apply_colors_json(&raw);
        }

        let typo_path = dir.join("dms-typography.json");
        if let Ok(raw) = fs::read_to_string(&typo_path) {
            theme.apply_typography_json(&raw);
        }

        theme
    }

    pub fn apply_colors_json(&mut self, raw: &str) {
        if let Ok(parsed) = serde_json::from_str::<ExternalColorsFile>(raw) {
            let is_dark = parsed.mode.as_deref().unwrap_or("dark") != "light";
            self.is_dark = is_dark;
            if let Some(modes) = parsed.colors {
                let chosen = if is_dark {
                    modes.dark.or(modes.light)
                } else {
                    modes.light.or(modes.dark)
                };
                if let Some(p) = chosen {
                    self.palette = p;
                    self.from_external_palette = true;
                }
            }
        }
    }

    pub fn apply_typography_json(&mut self, raw: &str) {
        if let Ok(parsed) = serde_json::from_str::<ExternalTypographyFile>(raw) {
            if let Some(ff) = parsed.font_family.filter(|s| !s.trim().is_empty()) {
                self.font_family = clean_font_family_name(&ff);
            }
            if let Some(mf) = parsed.mono_font_family.filter(|s| !s.trim().is_empty()) {
                self.mono_font_family = clean_font_family_name(&mf);
            }
            if let Some(scale) = parsed.font_scale {
                self.font_scale = scale.clamp(0.85, 1.35);
            }
        }
    }
}

fn default_sans_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Apple SD Gothic Neo"
    }
    #[cfg(target_os = "windows")]
    {
        "Malgun Gothic"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Pretendard"
    }
}

fn default_mono_font_family() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

fn clean_font_family_name(name: &str) -> String {
    name.split(',')
        .next()
        .unwrap_or(name)
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_string()
}

pub fn spawn_theme_watcher(tx: async_channel::Sender<AppTheme>) {
    let external_dir = AppTheme::external_palette_dir().filter(|d| d.exists());
    let config_dir = crate::config::AppConfig::config_path()
        .parent()
        .map(PathBuf::from)
        .filter(|d| d.exists());

    if external_dir.is_none() && config_dir.is_none() {
        debug!("No theme palette directories found; watcher disabled");
        return;
    }

    tokio::spawn(async move {
        let (raw_tx, mut raw_rx) = tokio::sync::mpsc::unbounded_channel::<()>();

        let mut watcher: RecommendedWatcher = match notify::recommended_watcher(
            move |res: notify::Result<Event>| {
                if let Ok(event) = res
                    && matches!(
                        event.kind,
                        notify::EventKind::Modify(_) | notify::EventKind::Create(_)
                    )
                {
                    let relevant = event.paths.iter().any(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| {
                                n == "dms-colors.json"
                                    || n == "dms-typography.json"
                                    || n == "theme.json"
                            })
                            .unwrap_or(false)
                    });
                    if relevant {
                        let _ = raw_tx.send(());
                    }
                }
            },
        ) {
            Ok(w) => w,
            Err(err) => {
                warn!("Failed to initialize external theme watcher: {err}");
                return;
            }
        };

        let mut watching_any = false;
        if let Some(dir) = external_dir {
            if let Err(err) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
                warn!("Failed to watch external palette dir {:?}: {err}", dir);
            } else {
                info!("Watching desktop theme palette updates in {:?}", dir);
                watching_any = true;
            }
        }
        if let Some(dir) = config_dir {
            if let Err(err) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
                warn!("Failed to watch config theme dir {:?}: {err}", dir);
            } else {
                watching_any = true;
            }
        }
        if !watching_any {
            return;
        }

        while raw_rx.recv().await.is_some() {
            // Debounce rapid writes from external theme generators
            tokio::time::sleep(Duration::from_millis(160)).await;
            while raw_rx.try_recv().is_ok() {}
            let theme = AppTheme::load_from_system(true);
            if tx.send(theme).await.is_err() {
                break;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_external_palette_and_typography() {
        let sample = r##"{
            "mode": "dark",
            "colors": {
                "dark": {
                    "background": "#0f0d12",
                    "surface": "#0f0d12",
                    "surface_container_low": "#141317",
                    "surface_container": "#1b191e",
                    "surface_container_high": "#211f24",
                    "surface_container_highest": "#27252b",
                    "on_surface": "#fdf7fe",
                    "on_surface_variant": "#aea9b0",
                    "primary": "#ba9eff",
                    "on_primary": "#39008c",
                    "primary_container": "#ae8dff",
                    "on_primary_container": "#2b006e",
                    "secondary": "#c08cf7",
                    "secondary_container": "#5e2c91",
                    "on_secondary_container": "#e3c4ff",
                    "tertiary": "#ff97b5",
                    "outline": "#78747a",
                    "outline_variant": "#49474c",
                    "error": "#ff6e84",
                    "on_error": "#490013"
                }
            }
        }"##;
        let mut theme = AppTheme::default();
        theme.apply_colors_json(sample);
        assert!(theme.is_dark);
        assert!(theme.from_external_palette);
        assert_eq!(theme.palette.primary, "#ba9eff");

        theme.apply_typography_json(
            r#"{"fontFamily": "\"Pretendard\", sans-serif", "monoFontFamily": "JetBrains Mono", "fontScale": 1.1}"#,
        );
        assert_eq!(theme.font_family, "Pretendard");
        assert_eq!(theme.mono_font_family, "JetBrains Mono");
        assert_eq!(theme.base_font_px(), 15.0);

        let light = AppTheme::default_for_mode(false);
        assert!(!light.is_dark);
        assert_eq!(light.palette.surface, "#f8f7fb");
    }
}
