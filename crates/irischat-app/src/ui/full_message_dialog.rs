use crate::assets::{icon_svg, icons};
use crate::markdown::render_markdown;
use crate::theme::UiTheme;
use gpui_kit::{
    App, AppContext as _, Bounds, ClipboardItem, Context, CursorStyle, FocusHandle, Focusable,
    Font, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render,
    ScrollHandle, StatefulInteractiveElement, Styled, TaskExt as _, TitlebarOptions, Window,
    WindowBounds, WindowOptions, component::scroll::ScrollableElement, div,
    prelude::FluentBuilder as _, px, size,
};
use irischat_core::formatting::format_full_datetime;
use std::time::Duration;

const FULL_MSG_WIN_W: f32 = 640.0;
const FULL_MSG_WIN_H: f32 = 580.0;
const FULL_MSG_MIN_W: f32 = 400.0;
const FULL_MSG_MIN_H: f32 = 320.0;

pub fn open_full_message_window(
    sender_name: String,
    created_at: i64,
    full_text: String,
    theme: UiTheme,
    cx: &mut App,
) {
    let title = format!("{sender_name} · 전체보기");
    let display_id = cx.displays().first().map(|d| d.id());
    let bounds = Bounds::centered(display_id, size(px(FULL_MSG_WIN_W), px(FULL_MSG_WIN_H)), cx);

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        app_id: Some(irischat_core::config::APP_ID.to_string()),
        window_min_size: Some(size(px(FULL_MSG_MIN_W), px(FULL_MSG_MIN_H))),
        ..Default::default()
    };

    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| FullMessageWindow::new(sender_name, created_at, full_text, theme, window, cx))
    })
    .detach_and_log_err(cx);
}

struct FullMessageWindow {
    sender_name: String,
    created_at: i64,
    full_text: String,
    theme: UiTheme,
    scroll_handle: ScrollHandle,
    focus_handle: FocusHandle,
    copied_feedback: bool,
    copy_generation: u64,
}

impl FullMessageWindow {
    fn new(
        sender_name: String,
        created_at: i64,
        full_text: String,
        theme: UiTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        Self {
            sender_name,
            created_at,
            full_text,
            theme,
            scroll_handle: ScrollHandle::new(),
            focus_handle,
            copied_feedback: false,
            copy_generation: 0,
        }
    }

    fn copy_all(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.full_text.clone()));
        self.copy_generation = self.copy_generation.wrapping_add(1);
        let gen_id = self.copy_generation;
        self.copied_feedback = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2000))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.copy_generation == gen_id {
                    view.copied_feedback = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if event.keystroke.key.as_str() == "escape" {
            window.remove_window();
        }
    }
}

impl Focusable for FullMessageWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for FullMessageWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        let char_count = self.full_text.chars().count();
        let subtitle = if self.created_at > 0 {
            format!("{} · {}자", format_full_datetime(self.created_at), char_count)
        } else {
            format!("{char_count}자")
        };

        let hover_bg = theme.surface_container_highest;
        let border_col = theme.outline_variant.opacity(0.35);
        let root_font = Font {
            family: theme.font_family.clone().into(),
            fallbacks: theme.font_fallbacks.clone(),
            ..Default::default()
        };

        div()
            .id("full-msg-window-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface)
            .text_color(theme.on_surface)
            .font(root_font)
            .text_size(px(theme.base_px))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            // Header
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(12.))
                    .bg(theme.surface_container)
                    .border_b_1()
                    .border_color(border_col)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(theme.title_px))
                                    .font_weight(FontWeight::EXTRA_BOLD)
                                    .text_color(theme.on_surface)
                                    .truncate()
                                    .child(self.sender_name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(theme.tiny_px))
                                    .text_color(theme.on_surface_variant)
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("full-msg-copy-btn")
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(5.))
                                    .px(px(10.))
                                    .h(px(30.))
                                    .rounded(px(9.))
                                    .bg(theme.surface_container_high)
                                    .border_1()
                                    .border_color(border_col)
                                    .text_size(px(theme.small_px))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.on_surface)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg))
                                    .on_click(cx.listener(|this, _, _, cx| this.copy_all(cx)))
                                    .child(icon_svg(
                                        if self.copied_feedback {
                                            icons::CHECK
                                        } else {
                                            icons::COPY
                                        },
                                        px(14.),
                                        if self.copied_feedback {
                                            theme.primary
                                        } else {
                                            theme.on_surface
                                        },
                                    ))
                                    .child(if self.copied_feedback {
                                        "복사됨"
                                    } else {
                                        "복사"
                                    }),
                            )
                            .child(
                                div()
                                    .id("full-msg-close-btn")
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
                                    .on_click(|_, window, _| window.remove_window())
                                    .child(icon_svg(icons::CLOSE, px(15.), theme.on_surface)),
                            ),
                    ),
            )
            // Scrollable Markdown Body
            .child(
                div()
                    .id("full-msg-scroll")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .vertical_scrollbar(&self.scroll_handle)
                    .px(px(22.))
                    .py(px(18.))
                    .child(render_markdown(
                        "full-msg-body",
                        &self.full_text,
                        theme,
                        false,
                        theme.on_surface,
                        theme.base_px,
                    ))
                    .when(self.copied_feedback, |this| {
                        this.child(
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
                                        .child("메시지가 복사되었습니다"),
                                ),
                        )
                    }),
            )
    }
}
