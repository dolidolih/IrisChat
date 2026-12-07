use crate::allocator::trim_allocator_memory;
use crate::assets::{icon_svg, icons};
use crate::images::decode_file_to_render_image;
use crate::theme::UiTheme;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, CursorStyle, FocusHandle, Focusable, Font,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement, Pixels, Point, Render, RenderImage, ScrollDelta,
    ScrollEvent, StatefulInteractiveElement, Styled, StyledImage, TaskExt as _, Window,
    WindowBounds, WindowOptions, div, img, point, px, size,
};
use std::path::PathBuf;
use std::sync::Arc;

const MIN_ZOOM: f32 = 0.2;
const MAX_ZOOM: f32 = 8.0;
const BUTTON_ZOOM_FACTOR: f32 = 1.25;
const LIGHTBOX_CHROME_W: f32 = 24.0;
const LIGHTBOX_CHROME_H: f32 = 68.0;
const LIGHTBOX_MIN_W: f32 = 560.0;
const LIGHTBOX_MIN_H: f32 = 460.0;
const HEADER_H: f32 = 50.0;

pub fn compute_initial_window_size(
    tex_w: f32,
    tex_h: f32,
    monitor_w: f32,
    monitor_h: f32,
) -> (f32, f32) {
    let max_win_w = (monitor_w * 0.88).round().max(LIGHTBOX_MIN_W);
    let max_win_h = (monitor_h * 0.86).round().max(LIGHTBOX_MIN_H);

    let max_img_w = (max_win_w - LIGHTBOX_CHROME_W).max(200.0);
    let max_img_h = (max_win_h - LIGHTBOX_CHROME_H).max(200.0);

    let scale = (max_img_w / tex_w.max(1.0))
        .min(max_img_h / tex_h.max(1.0))
        .min(1.0);
    let disp_w = (tex_w * scale).round();
    let disp_h = (tex_h * scale).round();

    let win_w = (disp_w + LIGHTBOX_CHROME_W).clamp(LIGHTBOX_MIN_W, max_win_w);
    let win_h = (disp_h + LIGHTBOX_CHROME_H).clamp(LIGHTBOX_MIN_H, max_win_h);
    (win_w, win_h)
}

pub fn open_lightbox(
    cached_path: PathBuf,
    fallback_image: Option<(Arc<RenderImage>, u32, u32)>,
    title: String,
    theme: UiTheme,
    cx: &mut App,
) {
    let Some((render_img, w, h)) = decode_file_to_render_image(&cached_path, Some(4096))
        .or(fallback_image)
    else {
        return;
    };

    let (mon_w, mon_h, display_id) = cx
        .displays()
        .first()
        .map(|d| {
            let b = d.bounds();
            (f32::from(b.size.width), f32::from(b.size.height), Some(d.id()))
        })
        .unwrap_or((1440.0, 900.0, None));

    let (win_w, win_h) = compute_initial_window_size(w as f32, h as f32, mon_w, mon_h);
    let bounds = Bounds::centered(display_id, size(px(win_w), px(win_h)), cx);

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui_kit::TitlebarOptions {
            title: Some(title.clone().into()),
            ..Default::default()
        }),
        app_id: Some(irischat_core::config::APP_ID.to_string()),
        window_min_size: Some(size(px(LIGHTBOX_MIN_W), px(LIGHTBOX_MIN_H))),
        ..Default::default()
    };

    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| LightboxView::new(render_img, w as f32, h as f32, cached_path, title, theme, window, cx))
    })
    .detach_and_log_err(cx);
}

struct LightboxView {
    image: Option<Arc<RenderImage>>,
    tex_w: f32,
    tex_h: f32,
    cached_path: PathBuf,
    title: String,
    theme: UiTheme,
    fit_mode: bool,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    dragging: bool,
    drag_start_pos: Point<Pixels>,
    drag_start_pan: (f32, f32),
    save_feedback: Option<String>,
    focus_handle: FocusHandle,
}

impl LightboxView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        image: Arc<RenderImage>,
        tex_w: f32,
        tex_h: f32,
        cached_path: PathBuf,
        title: String,
        theme: UiTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = entity.update(cx, |this, _| {
                if let Some(img) = this.image.take() {
                    let _ = window.drop_image(img);
                }
            });
            trim_allocator_memory();
            true
        });

        Self {
            image: Some(image),
            tex_w: tex_w.max(1.0),
            tex_h: tex_h.max(1.0),
            cached_path,
            title,
            theme,
            fit_mode: true,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            dragging: false,
            drag_start_pos: point(px(0.), px(0.)),
            drag_start_pan: (0.0, 0.0),
            save_feedback: None,
            focus_handle,
        }
    }

    fn canvas_size(&self, window: &Window) -> (f32, f32) {
        let vp = window.viewport_size();
        (
            f32::from(vp.width).max(200.0),
            (f32::from(vp.height) - HEADER_H).max(200.0),
        )
    }

    fn fit_scale(&self, vw: f32, vh: f32) -> f32 {
        let avail_w = (vw - 24.0).max(120.0);
        let avail_h = (vh - 24.0).max(120.0);
        (avail_w / self.tex_w)
            .min(avail_h / self.tex_h)
            .min(1.0)
            .clamp(MIN_ZOOM, MAX_ZOOM)
    }

    fn effective_zoom(&self, vw: f32, vh: f32) -> f32 {
        if self.fit_mode {
            self.fit_scale(vw, vh)
        } else {
            self.zoom
        }
    }

    fn clamp_pan(&mut self, vw: f32, vh: f32) {
        let z = self.effective_zoom(vw, vh);
        let disp_w = self.tex_w * z;
        let disp_h = self.tex_h * z;
        let max_x = ((disp_w - vw) * 0.5).max(0.0);
        let max_y = ((disp_h - vh) * 0.5).max(0.0);
        self.pan_x = self.pan_x.clamp(-max_x, max_x);
        self.pan_y = self.pan_y.clamp(-max_y, max_y);
    }

    fn set_zoom_anchored(
        &mut self,
        new_zoom: f32,
        anchor_canvas: Option<(f32, f32)>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (vw, vh) = self.canvas_size(window);
        let old_zoom = self.effective_zoom(vw, vh);
        let clamped_zoom = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);

        let old_w = self.tex_w * old_zoom;
        let old_h = self.tex_h * old_zoom;
        let old_left = (vw - old_w) * 0.5 + self.pan_x;
        let old_top = (vh - old_h) * 0.5 + self.pan_y;

        let (ax, ay) = anchor_canvas.unwrap_or((vw * 0.5, vh * 0.5));
        let rx = if old_w > 0.0 {
            (ax - old_left) / old_w
        } else {
            0.5
        };
        let ry = if old_h > 0.0 {
            (ay - old_top) / old_h
        } else {
            0.5
        };

        self.fit_mode = false;
        self.zoom = clamped_zoom;

        let new_w = self.tex_w * clamped_zoom;
        let new_h = self.tex_h * clamped_zoom;
        let new_left = ax - rx * new_w;
        let new_top = ay - ry * new_h;
        self.pan_x = new_left - (vw - new_w) * 0.5;
        self.pan_y = new_top - (vh - new_h) * 0.5;
        self.clamp_pan(vw, vh);
        cx.notify();
    }

    fn set_fit(&mut self, cx: &mut Context<Self>) {
        self.fit_mode = true;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
        cx.notify();
    }

    fn toggle_fit_or_100(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.fit_mode {
            self.set_zoom_anchored(1.0, None, window, cx);
        } else {
            self.set_fit(cx);
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let (vw, vh) = self.canvas_size(window);
        let cur = self.effective_zoom(vw, vh);
        match key {
            "escape" => {
                if let Some(img) = self.image.take() {
                    let _ = window.drop_image(img);
                }
                trim_allocator_memory();
                window.remove_window();
            }
            "+" | "=" => self.set_zoom_anchored(cur * BUTTON_ZOOM_FACTOR, None, window, cx),
            "-" | "_" => self.set_zoom_anchored(cur / BUTTON_ZOOM_FACTOR, None, window, cx),
            "0" => self.set_fit(cx),
            "1" => self.set_zoom_anchored(1.0, None, window, cx),
            _ => {}
        }
    }

    fn save_image(&mut self, cx: &mut Context<Self>) {
        let src = self.cached_path.clone();
        let ext = src
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| !e.is_empty())
            .unwrap_or("jpg");
        let suggested = format!("irischat_image.{ext}");
        let start_dir = directories::UserDirs::new()
            .and_then(|u| u.picture_dir().or_else(|| u.download_dir()).map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));

        let rx = cx.prompt_for_new_path(&start_dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = rx.await {
                let res = std::fs::copy(&src, &dest);
                let _ = this.update(cx, |view, cx| {
                    view.save_feedback = Some(match res {
                        Ok(_) => format!(
                            "저장됨: {}",
                            dest.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("이미지")
                        ),
                        Err(e) => format!("저장 실패: {e}"),
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Focusable for LightboxView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for LightboxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (vw, vh) = self.canvas_size(window);
        self.clamp_pan(vw, vh);
        let eff_zoom = self.effective_zoom(vw, vh);
        let disp_w = (self.tex_w * eff_zoom).round();
        let disp_h = (self.tex_h * eff_zoom).round();
        let left = ((vw - disp_w) * 0.5 + self.pan_x).round();
        let top = ((vh - disp_h) * 0.5 + self.pan_y).round();
        let can_pan = disp_w > vw + 1.0 || disp_h > vh + 1.0;

        let zoom_label = if self.fit_mode {
            format!("맞춤 ({:.0}%)", eff_zoom * 100.0)
        } else {
            format!("{:.0}%", eff_zoom * 100.0)
        };

        let theme = self.theme.clone();
        let hover_bg = theme.surface_container_highest;
        let border_col = theme.outline_variant.opacity(0.35);

        let header = div()
            .h(px(HEADER_H))
            .px(px(14.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .bg(theme.surface_container)
            .border_b_1()
            .border_color(border_col)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(theme.base_px))
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .text_color(theme.on_surface)
                            .truncate()
                            .child(self.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(theme.tiny_px))
                            .text_color(theme.on_surface_variant)
                            .child(format!("{}×{}", self.tex_w as u32, self.tex_h as u32)),
                    ),
            )
            // Center zoom controls: -, 맞춤/{pct}%, +
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("lb-zoom-out")
                            .w(px(30.))
                            .h(px(30.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.surface_container_high)
                            .border_1()
                            .border_color(border_col)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let (vw, vh) = this.canvas_size(window);
                                let cur = this.effective_zoom(vw, vh);
                                this.set_zoom_anchored(cur / BUTTON_ZOOM_FACTOR, None, window, cx);
                            }))
                            .child(icon_svg(icons::MINUS, px(14.), theme.on_surface)),
                    )
                    .child(
                        div()
                            .id("lb-zoom-toggle")
                            .px(px(10.))
                            .h(px(30.))
                            .min_w(px(82.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.surface_container_high)
                            .border_1()
                            .border_color(border_col)
                            .text_size(px(theme.small_px))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.on_surface)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_fit_or_100(window, cx);
                            }))
                            .child(zoom_label),
                    )
                    .child(
                        div()
                            .id("lb-zoom-in")
                            .w(px(30.))
                            .h(px(30.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.surface_container_high)
                            .border_1()
                            .border_color(border_col)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let (vw, vh) = this.canvas_size(window);
                                let cur = this.effective_zoom(vw, vh);
                                this.set_zoom_anchored(cur * BUTTON_ZOOM_FACTOR, None, window, cx);
                            }))
                            .child(icon_svg(icons::PLUS, px(14.), theme.on_surface)),
                    ),
            )
            // Right Save + Close buttons
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .id("lb-save-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.))
                            .px(px(12.))
                            .h(px(30.))
                            .rounded(px(8.))
                            .bg(theme.primary)
                            .text_color(theme.on_primary)
                            .text_size(px(theme.small_px))
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, _, cx| this.save_image(cx)))
                            .child(icon_svg(icons::DOWNLOAD, px(14.), theme.on_primary))
                            .child("이미지 저장"),
                    )
                    .child(
                        div()
                            .id("lb-close-btn")
                            .w(px(30.))
                            .h(px(30.))
                            .rounded(px(999.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(theme.surface_container_high)
                            .border_1()
                            .border_color(border_col)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, window, _| {
                                if let Some(img) = this.image.take() {
                                    let _ = window.drop_image(img);
                                }
                                trim_allocator_memory();
                                window.remove_window();
                            }))
                            .child(icon_svg(icons::CLOSE, px(15.), theme.on_surface)),
                    ),
            );

        let cursor_style = if self.dragging {
            CursorStyle::ClosedHand
        } else if can_pan {
            CursorStyle::OpenHand
        } else {
            CursorStyle::Arrow
        };

        let mut canvas = div()
            .id("lightbox-canvas")
            .relative()
            .flex_1()
            .w_full()
            .overflow_hidden()
            .bg(theme.surface)
            .cursor(cursor_style)
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let delta_y = match event.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 40.0,
                };
                if event.modifiers.control || event.modifiers.platform {
                    let (vw, vh) = this.canvas_size(window);
                    let cur = this.effective_zoom(vw, vh);
                    let factor = 1.16_f32.powf(delta_y);
                    let anchor = (
                        f32::from(event.position.x),
                        (f32::from(event.position.y) - HEADER_H).max(0.0),
                    );
                    this.set_zoom_anchored(cur * factor, Some(anchor), window, cx);
                } else {
                    let (vw, vh) = this.canvas_size(window);
                    let (dx, dy) = match event.delta {
                        ScrollDelta::Lines(p) => (p.x * 36.0, p.y * 36.0),
                        ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
                    };
                    this.pan_x += dx;
                    this.pan_y += dy;
                    this.clamp_pan(vw, vh);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        let (vw, vh) = this.canvas_size(window);
                        let anchor = (
                            f32::from(event.position.x),
                            (f32::from(event.position.y) - HEADER_H).max(0.0),
                        );
                        if this.fit_mode {
                            let target = (this.fit_scale(vw, vh) * 2.0).max(1.0);
                            this.set_zoom_anchored(target, Some(anchor), window, cx);
                        } else {
                            this.set_fit(cx);
                        }
                        return;
                    }
                    this.dragging = true;
                    this.drag_start_pos = event.position;
                    this.drag_start_pan = (this.pan_x, this.pan_y);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if !this.dragging {
                    return;
                }
                if !event.dragging() {
                    this.dragging = false;
                    cx.notify();
                    return;
                }
                let dx = f32::from(event.position.x - this.drag_start_pos.x);
                let dy = f32::from(event.position.y - this.drag_start_pos.y);
                this.pan_x = this.drag_start_pan.0 + dx;
                this.pan_y = this.drag_start_pan.1 + dy;
                let (vw, vh) = this.canvas_size(window);
                this.clamp_pan(vw, vh);
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event: &MouseUpEvent, _, cx| {
                    if this.dragging {
                        this.dragging = false;
                        cx.notify();
                    }
                }),
            );

        if let Some(arc) = &self.image {
            canvas = canvas.child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(disp_w))
                    .h(px(disp_h))
                    .child(
                        img(arc.clone())
                            .w(px(disp_w))
                            .h(px(disp_h))
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        }

        if let Some(msg) = &self.save_feedback {
            canvas = canvas.child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(999.))
                            .bg(theme.surface_container_highest)
                            .border_1()
                            .border_color(border_col)
                            .text_size(px(theme.small_px))
                            .text_color(theme.on_surface)
                            .child(msg.clone()),
                    ),
            );
        }

        let root_font = Font {
            family: theme.font_family.clone().into(),
            fallbacks: theme.font_fallbacks.clone(),
            ..Default::default()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface)
            .text_color(theme.on_surface)
            .font(root_font)
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(header)
            .child(canvas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightbox_initial_window_size_fits_monitor_and_preserves_small_images() {
        // Large 4K photo should fit within 88%x86% of 1920x1080 monitor
        let (w, h) = compute_initial_window_size(4000.0, 3000.0, 1920.0, 1080.0);
        assert!(w <= (1920.0_f32 * 0.88).round());
        assert!(h <= (1080.0_f32 * 0.86).round());
        assert!(w >= LIGHTBOX_MIN_W);
        assert!(h >= LIGHTBOX_MIN_H);

        // Small 200x150 icon should not blow up past 1:1, clamped to min window size
        let (sw, sh) = compute_initial_window_size(200.0, 150.0, 1920.0, 1080.0);
        assert_eq!(sw, LIGHTBOX_MIN_W);
        assert_eq!(sh, LIGHTBOX_MIN_H);
    }
}
