use crate::assets::{icon_el, icons};
use crate::markdown::render_markdown;
use crate::ui::app::IrisChatApp;
use irischat_core::config::{UI_ZOOM_STEP, clamp_ui_zoom};
use irischat_core::formatting::format_full_datetime;
use rune::{Cursor, Cx, El, Key, KeyEvent, ScrollSpec, SharedWindowSpec, Tx, col, el, row, text};
use rune_kit_core::ScrollBar;
use std::time::Duration;

pub const FULL_MESSAGE_WINDOW_KEY: &str = "full-message";

const FULL_MSG_WIN_W: f32 = 640.0;
const FULL_MSG_WIN_H: f32 = 580.0;
const FULL_MSG_MIN_W: f32 = 400.0;
const FULL_MSG_MIN_H: f32 = 320.0;

#[derive(Default)]
pub struct FullMessageState {
    pub sender_name: String,
    pub created_at: i64,
    pub full_text: String,
    pub copied_feedback: bool,
    pub copied_until: Option<f64>,
}

pub fn open_full_message_window(
    app: &mut IrisChatApp,
    sender_name: String,
    created_at: i64,
    full_text: String,
    tx: &mut Tx,
) {
    let title = format!("{sender_name} · 전체보기");
    app.full_message = FullMessageState {
        sender_name,
        created_at,
        full_text,
        copied_feedback: false,
        copied_until: None,
    };

    let spec = SharedWindowSpec::<IrisChatApp>::new(
        FULL_MESSAGE_WINDOW_KEY,
        title,
        (FULL_MSG_WIN_W, FULL_MSG_WIN_H),
        render_full_message_window,
    )
    .min_size((FULL_MSG_MIN_W, FULL_MSG_MIN_H))
    .on_key(handle_full_message_key);

    tx.open_shared_window(spec);
}

fn handle_full_message_key(app: &mut IrisChatApp, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('=') || ev.is_command('+') {
        app.adjust_ui_zoom(UI_ZOOM_STEP, tx);
        return true;
    }
    if ev.is_command('-') || ev.is_command('_') {
        app.adjust_ui_zoom(-UI_ZOOM_STEP, tx);
        return true;
    }
    if ev.is_command('0') {
        app.reset_ui_zoom(tx);
        return true;
    }
    if ev.key == Key::Escape {
        tx.close_window();
        return true;
    }
    false
}

fn render_full_message_window(app: &IrisChatApp, cx: &mut Cx<IrisChatApp>) -> El {
    cx.zoom(clamp_ui_zoom(app.state.config.ui_zoom));
    let fm = &app.full_message;
    let theme = &app.state.ui_theme;

    let char_count = fm.full_text.chars().count();
    let subtitle = if fm.created_at > 0 {
        format!("{} · {}자", format_full_datetime(fm.created_at), char_count)
    } else {
        format!("{char_count}자")
    };

    let hover_bg = theme.surface_container_highest;
    let border_col = theme.outline_variant.alpha(0.35);

    let header = row()
        .w_full()
        .items_center()
        .justify_between()
        .gap(10.0)
        .px(16.0)
        .py(12.0)
        .fill(theme.surface_container)
        .border_sides([0.0, 0.0, 1.0, 0.0], border_col)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(fm.sender_name.clone())
                        .font(theme.style(theme.title_px, 800.0))
                        .color(theme.on_surface)
                        .truncate(),
                )
                .child(
                    text(subtitle)
                        .font(theme.tiny_style())
                        .color(theme.on_surface_variant),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(6.0)
                .child(
                    row()
                        .key("full-msg-copy-btn")
                        .role("button")
                        .label("전체 복사")
                        .items_center()
                        .gap(5.0)
                        .px(10.0)
                        .h(30.0)
                        .radius(9.0)
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                            tx.copy(app.full_message.full_text.clone());
                            app.full_message.copied_feedback = true;
                            app.full_message.copied_until = Some(app.state.current_clock + 2.0);
                            tx.wake_after(Duration::from_secs(2));
                        })
                        .child(icon_el(
                            if fm.copied_feedback {
                                &icons::CHECK
                            } else {
                                &icons::COPY
                            },
                            14.0,
                            if fm.copied_feedback {
                                theme.primary
                            } else {
                                theme.on_surface
                            },
                        ))
                        .child(
                            text(if fm.copied_feedback { "복사됨" } else { "복사" })
                                .font(theme.style(theme.small_px, 600.0))
                                .color(theme.on_surface),
                        ),
                )
                .child(
                    el().key("full-msg-close-btn")
                        .role("button")
                        .label("닫기")
                        .size(30.0, 30.0)
                        .radius(999.0)
                        .center()
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|_: &mut IrisChatApp, tx: &mut Tx| tx.close_window())
                        .child(icon_el(&icons::CLOSE, 15.0, theme.on_surface)),
                ),
        );

    let scroller = col()
        .key("full-msg-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .child(
            el().w_full().px(22.0).py(18.0).child(render_markdown(
                "full-msg-body",
                &fm.full_text,
                theme,
                false,
                theme.on_surface,
                theme.base_px,
            )),
        )
        .scroll_bar(&theme.kit);

    let mut body_wrap = el()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(scroller);

    if fm.copied_feedback {
        body_wrap = body_wrap.child(
            row()
                .pin(Some(0.0), None, Some(0.0), Some(14.0))
                .justify_center()
                .child(
                    el().px(14.0)
                        .py(6.0)
                        .radius(999.0)
                        .fill(theme.surface_container_highest)
                        .border(1.0, border_col)
                        .child(
                            text("메시지가 복사되었습니다")
                                .font(theme.small_style())
                                .color(theme.on_surface),
                        ),
                ),
        );
    }

    col()
        .key("full-msg-window-root")
        .w_full()
        .h_full()
        .fill(theme.surface)
        .child(header)
        .child(body_wrap)
}
