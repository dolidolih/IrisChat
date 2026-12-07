use crate::theme::{UiTheme, avatar_fallback_colors, avatar_initial};
use gpui_kit::{
    AnyElement, FontWeight, IntoElement, ObjectFit, ParentElement, RenderImage, Styled,
    StyledImage, div, img, px,
};
use std::sync::Arc;

/// Renders a crisp circular avatar: either the decoded `RenderImage` clipped to a
/// circle, or a deterministic tinted initial circle matching `adw::Avatar`.
pub fn render_avatar(
    size_px: f32,
    name: &str,
    image: Option<&Arc<RenderImage>>,
    theme: &UiTheme,
) -> AnyElement {
    let radius = px(size_px / 2.0);
    if let Some(render_img) = image {
        return div()
            .w(px(size_px))
            .h(px(size_px))
            .rounded(radius)
            .overflow_hidden()
            .flex_shrink_0()
            .bg(theme.surface_container_high)
            .child(
                img(render_img.clone())
                    .w(px(size_px))
                    .h(px(size_px))
                    .rounded(radius)
                    .object_fit(ObjectFit::Cover),
            )
            .into_any_element();
    }

    let (bg, fg) = avatar_fallback_colors(name, theme.is_dark);
    let initial = avatar_initial(name);
    let font_px = (size_px * 0.44).clamp(10.0, 22.0);

    div()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(radius)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(bg)
        .text_color(fg)
        .font_weight(FontWeight::BOLD)
        .text_size(px(font_px))
        .child(initial)
        .into_any_element()
}
