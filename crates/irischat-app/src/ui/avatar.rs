use crate::theme::{UiTheme, avatar_fallback_colors, avatar_initial};
use rune::{El, Image, SurfaceFit, el, text};

/// Renders a crisp circular avatar: either the decoded `Image` clipped to a circle,
/// or a deterministic pastel/dark initial badge.
pub fn render_avatar(
    diameter: f32,
    name: &str,
    image: Option<&Image>,
    theme: &UiTheme,
) -> El {
    let radius = diameter * 0.5;
    if let Some(img) = image {
        el().size(diameter, diameter)
            .radius(radius)
            .clip_rounded(radius)
            .fill(theme.surface_container_high)
            .pixels_fit(img.pixels(), SurfaceFit::Fill)
    } else {
        let (bg, fg) = avatar_fallback_colors(name, theme.is_dark);
        let font_size = (diameter * 0.42).clamp(10.0, 20.0);
        el().size(diameter, diameter)
            .radius(radius)
            .center()
            .fill(bg)
            .child(
                text(avatar_initial(name))
                    .font(theme.style(font_size, 700.0))
                    .color(fg),
            )
    }
}
