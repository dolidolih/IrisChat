use irischat_core::theme::AppTheme;
use rune::{Color, TextStyle};
use rune_kit_core::{Kit, PaletteFocus, PaletteSeed};

/// Default cross-platform font stack with full Korean CJK & emoji fallback.
pub const DEFAULT_SANS_FAMILIES: &str =
    "Pretendard, Noto Sans CJK KR, Apple SD Gothic Neo, Malgun Gothic, Noto Sans KR, Inter, sans-serif";
pub const DEFAULT_MONO_FAMILIES: &str =
    "JetBrains Mono, D2Coding, Noto Sans Mono CJK KR, Menlo, Consolas, ui-monospace";

#[allow(dead_code)]
#[derive(Clone)]
pub struct UiTheme {
    pub is_dark: bool,
    pub from_external_palette: bool,
    pub font_family: String,
    pub mono_font_family: String,
    pub font_scale: f32,

    pub base_px: f32,
    pub small_px: f32,
    pub tiny_px: f32,
    pub chip_px: f32,
    pub title_px: f32,

    pub background: Color,
    pub surface: Color,
    pub surface_container_low: Color,
    pub surface_container: Color,
    pub surface_container_high: Color,
    pub surface_container_highest: Color,
    pub on_surface: Color,
    pub on_surface_variant: Color,
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub outline: Color,
    pub outline_variant: Color,
    pub error: Color,
    pub on_error: Color,

    pub status_ok: Color,
    pub status_warn: Color,

    pub kit: Kit,
}

impl UiTheme {
    pub fn from_app_theme(theme: &AppTheme) -> Self {
        let p = &theme.palette;
        let fallback_bg = if theme.is_dark { 0x0f0d12 } else { 0xf8f7fb };
        let fallback_fg = if theme.is_dark { 0xfdf7fe } else { 0x1c1b1f };

        let surface = parse_hex(&p.surface, fallback_bg);
        let on_surface = parse_hex(&p.on_surface, fallback_fg);
        let primary = parse_hex(&p.primary, 0xba9eff);
        let surface_container = parse_hex(&p.surface_container, fallback_bg);
        let surface_container_high = parse_hex(&p.surface_container_high, fallback_bg);
        let surface_container_highest = parse_hex(&p.surface_container_highest, fallback_bg);
        let on_surface_variant = parse_hex(&p.on_surface_variant, fallback_fg);
        let outline_variant = parse_hex(&p.outline_variant, 0x49474c);

        let mut kit = Kit::from_palette_focus(
            PaletteSeed {
                bg: surface,
                fg: on_surface,
                accent: primary,
            },
            PaletteFocus::Accent,
        );
        kit.c.bg_base = surface;
        kit.c.layer_01 = surface_container;
        kit.c.layer_02 = surface_container_high;
        kit.c.layer_03 = surface_container_highest;
        kit.c.text_base = on_surface;
        kit.c.text_muted = on_surface_variant;
        kit.c.border_base = outline_variant.alpha(0.45);
        kit.c.border_focus = primary;

        Self {
            is_dark: theme.is_dark,
            from_external_palette: theme.from_external_palette,
            font_family: theme.font_family.clone(),
            mono_font_family: theme.mono_font_family.clone(),
            font_scale: theme.font_scale,

            base_px: theme.base_font_px(),
            small_px: theme.small_font_px(),
            tiny_px: theme.tiny_font_px(),
            chip_px: theme.chip_font_px(),
            title_px: theme.title_font_px(),

            background: parse_hex(&p.background, fallback_bg),
            surface,
            surface_container_low: parse_hex(&p.surface_container_low, fallback_bg),
            surface_container,
            surface_container_high,
            surface_container_highest,
            on_surface,
            on_surface_variant,
            primary,
            on_primary: parse_hex(&p.on_primary, 0x39008c),
            primary_container: parse_hex(&p.primary_container, 0xae8dff),
            on_primary_container: parse_hex(&p.on_primary_container, 0x2b006e),
            secondary: parse_hex(&p.secondary, 0xc08cf7),
            secondary_container: parse_hex(&p.secondary_container, 0x5e2c91),
            on_secondary_container: parse_hex(&p.on_secondary_container, 0xe3c4ff),
            tertiary: parse_hex(&p.tertiary, 0xff97b5),
            outline: parse_hex(&p.outline, 0x78747a),
            outline_variant,
            error: parse_hex(&p.error, 0xff6e84),
            on_error: parse_hex(&p.on_error, 0x490013),

            status_ok: rgb_u32(0x7fff9a),
            status_warn: rgb_u32(0xffda72),

            kit,
        }
    }

    pub fn style(&self, size: f32, weight: f32) -> TextStyle {
        TextStyle::new(size, weight).lh(size * 1.38)
    }

    pub fn body_style(&self) -> TextStyle {
        self.style(self.base_px, 400.0)
    }

    pub fn small_style(&self) -> TextStyle {
        self.style(self.small_px, 400.0)
    }

    pub fn tiny_style(&self) -> TextStyle {
        self.style(self.tiny_px, 400.0)
    }

    pub fn title_style(&self) -> TextStyle {
        self.style(self.title_px, 700.0)
    }

    pub fn mono_style(&self, size: f32) -> TextStyle {
        TextStyle::new(size, 400.0).mono().lh(size * 1.38)
    }

    pub fn link_color_for_bubble(&self, is_mine: bool) -> Color {
        if is_mine {
            self.on_secondary_container
        } else {
            self.primary
        }
    }

    pub fn code_bg_for_bubble(&self, is_mine: bool) -> Color {
        if is_mine {
            self.on_secondary_container.alpha(0.14)
        } else {
            self.on_surface.alpha(0.10)
        }
    }
}

pub fn rgb_u32(hex: u32) -> Color {
    Color::srgb(hex)
}

pub fn parse_hex(s: &str, fallback: u32) -> Color {
    let trimmed = s.trim().trim_start_matches('#');
    if trimmed.len() == 6
        && let Ok(val) = u32::from_str_radix(trimmed, 16)
    {
        return rgb_u32(val);
    }
    rgb_u32(fallback)
}

/// Deterministic Adwaita-inspired avatar palette matching `adw::Avatar` fallback colors.
pub fn avatar_fallback_colors(name: &str, is_dark: bool) -> (Color, Color) {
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
