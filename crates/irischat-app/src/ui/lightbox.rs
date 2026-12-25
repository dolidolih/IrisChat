use crate::allocator::trim_allocator_memory;
use crate::assets::{icon_el, icons};
use crate::images::decode_file_to_rune_image;
use crate::ui::app::IrisChatApp;
use rune::{
    Cursor, Cx, El, FileDialogOptions, Image, Key, KeyEvent, SharedWindowSpec, SurfaceFit, Tx, col,
    el, row, text,
};
use rune_kit_core::zoom_pan::{Canvas, WheelMode, ZoomPan};
use std::path::PathBuf;
use std::time::Duration;

pub const LIGHTBOX_WINDOW_KEY: &str = "lightbox";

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

pub struct LightboxState {
    pub image: Option<Image>,
    pub tex_w: f32,
    pub tex_h: f32,
    pub cached_path: PathBuf,
    pub title: String,
    pub zoom: ZoomPan,
    pub save_feedback: Option<String>,
    pub feedback_until: Option<f64>,
}

impl Default for LightboxState {
    fn default() -> Self {
        Self {
            image: None,
            tex_w: 1.0,
            tex_h: 1.0,
            cached_path: PathBuf::new(),
            title: "이미지 보기".to_string(),
            zoom: ZoomPan::new(),
            save_feedback: None,
            feedback_until: None,
        }
    }
}

pub fn open_lightbox_window(
    app: &mut IrisChatApp,
    cached_path: PathBuf,
    fallback_image: Option<(Image, u32, u32)>,
    title: String,
    tx: &mut Tx,
) {
    let Some((img, w, h)) = decode_file_to_rune_image(
        app.state.media_images.image_cache(),
        &cached_path,
        Some(4096),
    )
    .or(fallback_image) else {
        app.show_toast("이미지를 열 수 없습니다", tx);
        return;
    };

    let (win_w, win_h) = compute_initial_window_size(w as f32, h as f32, 1440.0, 900.0);
    app.lightbox = LightboxState {
        image: Some(img),
        tex_w: (w as f32).max(1.0),
        tex_h: (h as f32).max(1.0),
        cached_path,
        title: title.clone(),
        zoom: ZoomPan::new(),
        save_feedback: None,
        feedback_until: None,
    };

    let spec = SharedWindowSpec::<IrisChatApp>::new(
        LIGHTBOX_WINDOW_KEY,
        title,
        (win_w, win_h),
        render_lightbox_window,
    )
    .min_size((LIGHTBOX_MIN_W, LIGHTBOX_MIN_H))
    .on_key(handle_lightbox_key)
    .on_close(on_lightbox_close);

    tx.open_shared_window(spec);
}

fn on_lightbox_close(app: &mut IrisChatApp, _tx: &mut Tx) {
    app.lightbox.image = None;
    app.lightbox.save_feedback = None;
    app.lightbox.feedback_until = None;
    trim_allocator_memory();
}

fn handle_lightbox_key(app: &mut IrisChatApp, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('c') {
        copy_lightbox_image(app, tx);
        return true;
    }
    if ev.is_command('=') || ev.is_command('+') {
        app.lightbox.zoom.zoom_by(BUTTON_ZOOM_FACTOR, tx);
        return true;
    }
    if ev.is_command('-') || ev.is_command('_') {
        app.lightbox.zoom.zoom_by(1.0 / BUTTON_ZOOM_FACTOR, tx);
        return true;
    }
    if ev.is_command('0') {
        app.lightbox.zoom.fit(tx);
        return true;
    }
    match &ev.key {
        Key::Escape => {
            app.lightbox.image = None;
            trim_allocator_memory();
            tx.close_window();
            true
        }
        Key::Text(s) if s == "+" || s == "=" => {
            app.lightbox.zoom.zoom_by(BUTTON_ZOOM_FACTOR, tx);
            true
        }
        Key::Text(s) if s == "-" || s == "_" => {
            app.lightbox.zoom.zoom_by(1.0 / BUTTON_ZOOM_FACTOR, tx);
            true
        }
        Key::Text(s) if s == "0" => {
            app.lightbox.zoom.fit(tx);
            true
        }
        Key::Text(s) if s == "1" => {
            let vp = app.lightbox.zoom.geom().viewport;
            app.lightbox.zoom.zoom_at(1.0, [vp[0] * 0.5, vp[1] * 0.5], tx);
            true
        }
        _ => false,
    }
}

fn copy_lightbox_image(app: &mut IrisChatApp, tx: &mut Tx) {
    if let Some(img) = &app.lightbox.image {
        tx.copy_image(img);
        app.lightbox.save_feedback = Some("이미지가 클립보드에 복사되었습니다".to_string());
        app.lightbox.feedback_until = Some(app.state.current_clock + 2.5);
        tx.wake_after(Duration::from_millis(2500));
    }
}

fn save_lightbox_image(app: &mut IrisChatApp, tx: &mut Tx) {
    let src = app.lightbox.cached_path.clone();
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .unwrap_or("jpg");
    let suggested = format!("irischat_image.{ext}");
    let start_dir = directories::UserDirs::new()
        .and_then(|u| u.picture_dir().or_else(|| u.download_dir()).map(PathBuf::from));

    let options = FileDialogOptions {
        title: "이미지 저장".to_string(),
        directory: start_dir,
        file_name: Some(suggested),
        ..Default::default()
    };

    tx.save_file(options, move |app: &mut IrisChatApp, result, tx| {
        if let Ok(Some(dest)) = result {
            let msg = match std::fs::copy(&src, &dest) {
                Ok(_) => format!(
                    "저장됨: {}",
                    dest.file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("이미지")
                ),
                Err(e) => format!("저장 실패: {e}"),
            };
            app.lightbox.save_feedback = Some(msg);
            app.lightbox.feedback_until = Some(app.state.current_clock + 3.0);
            tx.wake_after(Duration::from_secs(3));
        }
    });
}

fn render_lightbox_window(app: &IrisChatApp, cx: &mut Cx<IrisChatApp>) -> El {
    let lb = &app.lightbox;
    let theme = &app.state.ui_theme;
    let hover_bg = theme.surface_container_highest;
    let border_col = theme.outline_variant.alpha(0.35);

    let (win_w, win_h) = cx.window_size();
    let vw = win_w.max(200.0);
    let vh = (win_h - HEADER_H).max(200.0);

    let eff_zoom = lb.zoom.scale();
    let zoom_label = if lb.zoom.fitted() {
        format!("맞춤 ({:.0}%)", eff_zoom * 100.0)
    } else {
        format!("{:.0}%", eff_zoom * 100.0)
    };

    let header = row()
        .w_full()
        .h(HEADER_H)
        .px(14.0)
        .items_center()
        .justify_between()
        .gap(10.0)
        .fill(theme.surface_container)
        .border_sides([0.0, 0.0, 1.0, 0.0], border_col)
        // Left: title + resolution
        .child(
            row()
                .items_center()
                .gap(8.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(
                    text(lb.title.clone())
                        .font(theme.style(theme.base_px, 700.0))
                        .color(theme.on_surface)
                        .truncate(),
                )
                .child(
                    text(format!("{}×{}", lb.tex_w as u32, lb.tex_h as u32))
                        .font(theme.tiny_style())
                        .color(theme.on_surface_variant),
                ),
        )
        // Center: zoom controls
        .child(
            row()
                .items_center()
                .gap(4.0)
                .child(
                    el().key("lb-zoom-out")
                        .role("button")
                        .label("축소")
                        .size(30.0, 30.0)
                        .radius(8.0)
                        .center()
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                            app.lightbox.zoom.zoom_by(1.0 / BUTTON_ZOOM_FACTOR, tx);
                        })
                        .child(icon_el(&icons::MINUS, 14.0, theme.on_surface)),
                )
                .child(
                    el().key("lb-zoom-toggle")
                        .role("button")
                        .label("맞춤 또는 100%")
                        .px(10.0)
                        .h(30.0)
                        .min_w(82.0)
                        .radius(8.0)
                        .center()
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                            if app.lightbox.zoom.fitted() {
                                let vp = app.lightbox.zoom.geom().viewport;
                                app.lightbox
                                    .zoom
                                    .zoom_at(1.0, [vp[0] * 0.5, vp[1] * 0.5], tx);
                            } else {
                                app.lightbox.zoom.fit(tx);
                            }
                        })
                        .child(
                            text(zoom_label)
                                .font(theme.style(theme.small_px, 600.0))
                                .color(theme.on_surface),
                        ),
                )
                .child(
                    el().key("lb-zoom-in")
                        .role("button")
                        .label("확대")
                        .size(30.0, 30.0)
                        .radius(8.0)
                        .center()
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                            app.lightbox.zoom.zoom_by(BUTTON_ZOOM_FACTOR, tx);
                        })
                        .child(icon_el(&icons::PLUS, 14.0, theme.on_surface)),
                ),
        )
        // Right: Copy + Save + Close
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(
                    row()
                        .key("lb-copy-btn")
                        .role("button")
                        .label("이미지 복사")
                        .items_center()
                        .gap(5.0)
                        .px(10.0)
                        .h(30.0)
                        .radius(8.0)
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(copy_lightbox_image)
                        .child(icon_el(&icons::COPY, 14.0, theme.on_surface))
                        .child(
                            text("복사")
                                .font(theme.style(theme.small_px, 600.0))
                                .color(theme.on_surface),
                        ),
                )
                .child(
                    row()
                        .key("lb-save-btn")
                        .role("button")
                        .label("이미지 저장")
                        .items_center()
                        .gap(5.0)
                        .px(12.0)
                        .h(30.0)
                        .radius(8.0)
                        .fill(theme.primary)
                        .hover_fill(theme.primary_container)
                        .cursor(Cursor::Pointer)
                        .on_press(save_lightbox_image)
                        .child(icon_el(&icons::DOWNLOAD, 14.0, theme.on_primary))
                        .child(
                            text("이미지 저장")
                                .font(theme.style(theme.small_px, 700.0))
                                .color(theme.on_primary),
                        ),
                )
                .child(
                    el().key("lb-close-btn")
                        .role("button")
                        .label("닫기")
                        .size(30.0, 30.0)
                        .radius(999.0)
                        .center()
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                            app.lightbox.image = None;
                            trim_allocator_memory();
                            tx.close_window();
                        })
                        .child(icon_el(&icons::CLOSE, 15.0, theme.on_surface)),
                ),
        );

    let img_el = if let Some(img) = &lb.image {
        el().size(lb.tex_w, lb.tex_h)
            .pixels_fit(img.pixels(), SurfaceFit::Fit)
    } else {
        el().size(lb.tex_w, lb.tex_h).center().child(
            text("이미지가 없습니다")
                .font(theme.small_style())
                .color(theme.on_surface_variant),
        )
    };

    let canvas = Canvas::new(
        |app: &mut IrisChatApp| &mut app.lightbox.zoom,
        [lb.tex_w, lb.tex_h],
        img_el,
    )
    .key("lightbox-canvas")
    .label("이미지 뷰어")
    .min_scale(MIN_ZOOM)
    .max_scale(MAX_ZOOM)
    .padding(16.0)
    .wheel_mode(WheelMode::Zoom)
    .build(&lb.zoom, [vw, vh]);

    let mut body = el()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(theme.surface)
        .child(canvas);

    if let Some(msg) = &lb.save_feedback {
        body = body.child(
            row()
                .pin(Some(0.0), None, Some(0.0), Some(14.0))
                .justify_center()
                .child(
                    el().px(14.0)
                        .py(6.0)
                        .radius(999.0)
                        .fill(theme.surface_container_highest)
                        .border(1.0, border_col)
                        .child(text(msg.clone()).font(theme.small_style()).color(theme.on_surface)),
                ),
        );
    }

    col()
        .key("lightbox-window-root")
        .w_full()
        .h_full()
        .fill(theme.surface)
        .child(header)
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lightbox_initial_window_size_fits_monitor_and_preserves_small_images() {
        let (w, h) = compute_initial_window_size(4000.0, 3000.0, 1920.0, 1080.0);
        assert!(w <= (1920.0_f32 * 0.88).round());
        assert!(h <= (1080.0_f32 * 0.86).round());
        assert!(w >= LIGHTBOX_MIN_W);
        assert!(h >= LIGHTBOX_MIN_H);

        let (sw, sh) = compute_initial_window_size(200.0, 150.0, 1920.0, 1080.0);
        assert_eq!(sw, LIGHTBOX_MIN_W);
        assert_eq!(sh, LIGHTBOX_MIN_H);
    }
}
