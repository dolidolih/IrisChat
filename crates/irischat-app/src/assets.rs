use gpui_kit::{
    AssetSource, Hsla, Pixels, Result, SharedString, Styled, Svg, assets, svg,
};
use std::borrow::Cow;

assets::icon_assets!(
    ExtraIcons,
    [Send, Reply, Download, Image, CheckCheck, LogOut]
);

/// Combines `gpui-kit`'s default component icon bundle with the extra Lucide
/// icons IrisChat uses in chat controls, keeping the binary small.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Ok(Some(data)) = ExtraIcons.load(path) {
            return Ok(Some(data));
        }
        assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = assets::Assets.list(path)?;
        if let Ok(extra) = ExtraIcons.list(path) {
            for item in extra {
                if !out.contains(&item) {
                    out.push(item);
                }
            }
        }
        Ok(out)
    }
}

pub mod icons {
    pub const ARROW_DOWN: &str = "icons/arrow-down.svg";
    pub const ARROW_LEFT: &str = "icons/arrow-left.svg";
    pub const CHECK: &str = "icons/check.svg";
    pub const CHECK_CHECK: &str = "icons/check-check.svg";
    pub const CHEVRON_RIGHT: &str = "icons/chevron-right.svg";
    pub const CLOSE: &str = "icons/close.svg";
    pub const COPY: &str = "icons/copy.svg";
    pub const DOWNLOAD: &str = "icons/download.svg";
    pub const ELLIPSIS_VERTICAL: &str = "icons/ellipsis-vertical.svg";
    pub const IMAGE: &str = "icons/image.svg";
    pub const LOG_OUT: &str = "icons/log-out.svg";
    pub const MINUS: &str = "icons/minus.svg";
    pub const PANEL_LEFT_CLOSE: &str = "icons/panel-left-close.svg";
    pub const PANEL_LEFT_OPEN: &str = "icons/panel-left-open.svg";
    pub const PLUS: &str = "icons/plus.svg";
    pub const REFRESH: &str = "icons/refresh-cw.svg";
    pub const REPLY: &str = "icons/reply.svg";
    pub const SEARCH: &str = "icons/search.svg";
    pub const SEND: &str = "icons/send.svg";
    pub const SETTINGS: &str = "icons/settings.svg";
}

pub fn icon_svg(path: &'static str, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(size)
        .flex_shrink_0()
        .text_color(color)
}
