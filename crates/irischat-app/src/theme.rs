use gpui_kit::{
    App, FontFallbacks, Hsla, Rgba,
    component::theme::{Theme, ThemeMode},
    px,
};
use irischat_core::theme::AppTheme;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct UiTheme {
    pub is_dark: bool,
    pub from_external_palette: bool,
    pub font_family: String,
    pub mono_font_family: String,
    pub font_fallbacks: Option<FontFallbacks>,
    pub font_scale: f32,

    pub base_px: f32,
    pub small_px: f32,
    pub tiny_px: f32,
    pub chip_px: f32,
    pub title_px: f32,

    pub background: Hsla,
    pub surface: Hsla,
    pub surface_container_low: Hsla,
    pub surface_container: Hsla,
    pub surface_container_high: Hsla,
    pub surface_container_highest: Hsla,
    pub on_surface: Hsla,
    pub on_surface_variant: Hsla,
    pub primary: Hsla,
    pub on_primary: Hsla,
    pub primary_container: Hsla,
    pub on_primary_container: Hsla,
    pub secondary: Hsla,
    pub secondary_container: Hsla,
    pub on_secondary_container: Hsla,
    pub tertiary: Hsla,
    pub outline: Hsla,
    pub outline_variant: Hsla,
    pub error: Hsla,
    pub on_error: Hsla,

    pub status_ok: Hsla,
    pub status_warn: Hsla,
}

impl UiTheme {
    pub fn from_app_theme(theme: &AppTheme) -> Self {
        let p = &theme.palette;
        let fallback_bg = if theme.is_dark { 0x0f0d12 } else { 0xf8f7fb };
        let fallback_fg = if theme.is_dark { 0xfdf7fe } else { 0x1c1b1f };

        Self {
            is_dark: theme.is_dark,
            from_external_palette: theme.from_external_palette,
            font_family: theme.font_family.clone(),
            mono_font_family: theme.mono_font_family.clone(),
            font_fallbacks: None,
            font_scale: theme.font_scale,

            base_px: theme.base_font_px(),
            small_px: theme.small_font_px(),
            tiny_px: theme.tiny_font_px(),
            chip_px: theme.chip_font_px(),
            title_px: theme.title_font_px(),

            background: parse_hex(&p.background, fallback_bg),
            surface: parse_hex(&p.surface, fallback_bg),
            surface_container_low: parse_hex(&p.surface_container_low, fallback_bg),
            surface_container: parse_hex(&p.surface_container, fallback_bg),
            surface_container_high: parse_hex(&p.surface_container_high, fallback_bg),
            surface_container_highest: parse_hex(&p.surface_container_highest, fallback_bg),
            on_surface: parse_hex(&p.on_surface, fallback_fg),
            on_surface_variant: parse_hex(&p.on_surface_variant, fallback_fg),
            primary: parse_hex(&p.primary, 0xba9eff),
            on_primary: parse_hex(&p.on_primary, 0x39008c),
            primary_container: parse_hex(&p.primary_container, 0xae8dff),
            on_primary_container: parse_hex(&p.on_primary_container, 0x2b006e),
            secondary: parse_hex(&p.secondary, 0xc08cf7),
            secondary_container: parse_hex(&p.secondary_container, 0x5e2c91),
            on_secondary_container: parse_hex(&p.on_secondary_container, 0xe3c4ff),
            tertiary: parse_hex(&p.tertiary, 0xff97b5),
            outline: parse_hex(&p.outline, 0x78747a),
            outline_variant: parse_hex(&p.outline_variant, 0x49474c),
            error: parse_hex(&p.error, 0xff6e84),
            on_error: parse_hex(&p.on_error, 0x490013),

            status_ok: rgb_u32(0x7fff9a),
            status_warn: rgb_u32(0xffda72),
        }
    }

    pub fn sync_gpui_component_theme(&mut self, cx: &mut App) {
        self.resolve_installed_fonts(cx);

        let mode = if self.is_dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, None, cx);

        let theme = Theme::global_mut(cx);
        theme.mode = mode;
        if !self.font_family.is_empty() {
            theme.font_family = self.font_family.clone().into();
        }
        if !self.mono_font_family.is_empty() {
            theme.mono_font_family = self.mono_font_family.clone().into();
        }
        theme.font_size = px(self.base_px);
        theme.mono_font_size = px(self.small_px);
        theme.focus_ring = false;

        let c = &mut theme.colors;
        c.background = self.surface;
        c.foreground = self.on_surface;
        c.border = self.outline_variant.opacity(0.45);
        c.input = self.surface_container_high;
        c.ring = self.primary;
        c.caret = self.primary;
        c.selection = self.primary.opacity(0.30);

        c.primary = self.primary;
        c.primary_foreground = self.on_primary;
        c.primary_hover = self.primary_container;
        c.primary_active = self.primary_container;

        c.secondary = self.surface_container_high;
        c.secondary_foreground = self.on_surface;
        c.secondary_hover = self.surface_container_highest;
        c.secondary_active = self.secondary_container;

        c.accent = self.secondary_container;
        c.accent_foreground = self.on_secondary_container;

        c.muted = self.surface_container;
        c.muted_foreground = self.on_surface_variant;

        c.popover = self.surface_container_high;
        c.popover_foreground = self.on_surface;

        c.switch = self.outline_variant;
        c.switch_thumb = self.on_surface;

        c.danger = self.error;
        c.danger_foreground = self.on_error;

        c.link = self.primary;
        c.link_hover = self.primary_container;
        c.link_active = self.primary;

        c.scrollbar = self.surface.opacity(0.0);
        c.scrollbar_thumb = self.outline.opacity(0.45);
        c.scrollbar_thumb_hover = self.outline.opacity(0.75);
    }

    fn resolve_installed_fonts(&mut self, cx: &App) {
        let installed = cx.text_system().all_font_names();
        let find_installed = |candidate: &str| -> Option<String> {
            installed
                .iter()
                .find(|name| name.eq_ignore_ascii_case(candidate))
                .cloned()
        };

        let sans_candidates = [
            self.font_family.as_str(),
            "Pretendard",
            "Apple SD Gothic Neo",
            "Malgun Gothic",
            "Noto Sans CJK KR",
            "Noto Sans KR",
            "NanumGothic",
            "DejaVu Sans",
            "Liberation Sans",
        ];
        self.font_family = sans_candidates
            .iter()
            .find_map(|c| find_installed(c))
            .unwrap_or_else(|| ".SystemUIFont".to_string());

        let mono_candidates = [
            self.mono_font_family.as_str(),
            "JetBrains Mono",
            "D2Coding",
            "Noto Sans Mono CJK KR",
            "Menlo",
            "Consolas",
            "DejaVu Sans Mono",
            "Noto Sans Mono",
            "Liberation Mono",
        ];
        self.mono_font_family = mono_candidates
            .iter()
            .find_map(|c| find_installed(c))
            .unwrap_or_else(|| self.font_family.clone());

        let fallback_candidates = [
            "Pretendard",
            "Noto Sans CJK KR",
            "Apple SD Gothic Neo",
            "Malgun Gothic",
            "Noto Sans KR",
            "NanumGothic",
            "Noto Color Emoji",
            "Apple Color Emoji",
            "Segoe UI Emoji",
        ];
        let mut fallbacks: Vec<String> = Vec::new();
        for cand in fallback_candidates {
            if let Some(found) = find_installed(cand)
                && !found.eq_ignore_ascii_case(&self.font_family)
                && !fallbacks.iter().any(|f| f.eq_ignore_ascii_case(&found))
            {
                fallbacks.push(found);
            }
        }
        self.font_fallbacks = if fallbacks.is_empty() {
            None
        } else {
            Some(FontFallbacks::from_fonts(fallbacks))
        };
    }

    pub fn link_color_for_bubble(&self, is_mine: bool) -> Hsla {
        if is_mine {
            self.on_secondary_container
        } else {
            self.primary
        }
    }

    pub fn code_bg_for_bubble(&self, is_mine: bool) -> Hsla {
        if is_mine {
            self.on_secondary_container.opacity(0.14)
        } else {
            self.on_surface.opacity(0.10)
        }
    }
}

pub fn rgb_u32(hex: u32) -> Hsla {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    Rgba { r, g, b, a: 1.0 }.into()
}

pub fn parse_hex(s: &str, fallback: u32) -> Hsla {
    let trimmed = s.trim().trim_start_matches('#');
    if trimmed.len() == 6
        && let Ok(val) = u32::from_str_radix(trimmed, 16)
    {
        return rgb_u32(val);
    }
    rgb_u32(fallback)
}

/// Deterministic Adwaita-inspired avatar palette matching `adw::Avatar` fallback colors.
pub fn avatar_fallback_colors(name: &str, is_dark: bool) -> (Hsla, Hsla) {
    const DARK_BG: &[u32] = &[
        0x3a4f7a, 0x2c666e, 0x4b5d3b, 0x7c582b, 0x7d3f4a, 0x62447a, 0x3f5e6e, 0x6c4c3a,
    ];
    const LIGHT_BG: &[u32] = &[
        0xcfe0ff, 0xc3ecee, 0xd4ebc4, 0xffe2be, 0xffd1da, 0xe7d6ff, 0xcce4f0, 0xf2d9c9,
    ];
    const LIGHT_FG: &[u32] = &[
        0x1d3b70, 0x12494f, 0x2a4618, 0x663d0c, 0x691d2b, 0x452266, 0x1b4257, 0x54311d,
    ];

    let mut hash: u64 = 5381;
    for b in name.as_bytes() {
        hash = hash.wrapping_mul(33).wrapping_add(u64::from(*b));
    }
    let idx = (hash as usize) % DARK_BG.len();
    if is_dark {
        (rgb_u32(DARK_BG[idx]), rgb_u32(0xfdf7fe))
    } else {
        (rgb_u32(LIGHT_BG[idx]), rgb_u32(LIGHT_FG[idx]))
    }
}

pub fn avatar_initial(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return "?".to_string();
    }
    trimmed
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_deterministic_avatar_initials() {
        let c1 = parse_hex("#ba9eff", 0x000000);
        let c2 = rgb_u32(0xba9eff);
        assert_eq!(c1, c2);
        assert_eq!(avatar_initial("홍길동"), "홍");
        assert_eq!(avatar_initial("  alice"), "A");
        assert_eq!(avatar_initial(""), "?");
        assert_eq!(
            avatar_fallback_colors("Room A", true),
            avatar_fallback_colors("Room A", true)
        );
    }
}
