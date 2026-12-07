use crate::assets::{icon_svg, icons};
use crate::theme::UiTheme;
use gpui_kit::{
    AnyElement, App, CursorStyle, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, Window,
    component::{
        input::{Input, InputState},
        scroll::ScrollableElement,
        switch::Switch,
    },
    div, prelude::FluentBuilder as _, px,
};
use irischat_core::config::AppConfig;
use std::rc::Rc;

pub struct SettingsDialogState {
    pub open: bool,
    pub first_run: bool,
    pub test_status: String,
    pub scroll_handle: ScrollHandle,
}

impl SettingsDialogState {
    pub fn new() -> Self {
        Self {
            open: false,
            first_run: false,
            test_status: String::new(),
            scroll_handle: ScrollHandle::new(),
        }
    }
}

#[derive(Clone)]
pub struct SettingsDialogCallbacks {
    pub on_apply_url: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_test_connection: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_toggle_system_theme: Rc<dyn Fn(bool, &mut Window, &mut App)>,
    pub on_toggle_notifications: Rc<dyn Fn(bool, &mut Window, &mut App)>,
    pub on_toggle_plus_chat: Rc<dyn Fn(bool, &mut Window, &mut App)>,
    pub on_toggle_show_sidebar: Rc<dyn Fn(bool, &mut Window, &mut App)>,
    pub on_close: Rc<dyn Fn(&mut Window, &mut App)>,
}

pub fn render_settings_dialog(
    dialog: &SettingsDialogState,
    config: &AppConfig,
    url_input: &Entity<InputState>,
    theme: &UiTheme,
    callbacks: &SettingsDialogCallbacks,
) -> AnyElement {
    let close_backdrop = callbacks.on_close.clone();
    let close_btn = callbacks.on_close.clone();
    let on_apply = callbacks.on_apply_url.clone();
    let on_test = callbacks.on_test_connection.clone();
    let hover_bg = theme.surface_container_highest;
    let primary_hover = theme.primary_container;
    let primary_hover_fg = theme.on_primary_container;

    let card_bg = theme.surface_container;
    let border_col = theme.outline_variant.opacity(0.35);

    div()
        .id("settings-dialog-backdrop")
        .absolute()
        .inset_0()
        .bg(gpui_kit::black().opacity(0.55))
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            close_backdrop(window, cx);
        })
        .child(
            div()
                .id("settings-dialog-card")
                .w(px(560.))
                .max_w_full()
                .max_h(px(640.))
                .flex()
                .flex_col()
                .rounded(px(16.))
                .overflow_hidden()
                .bg(theme.surface_container_low)
                .border_1()
                .border_color(theme.outline_variant.opacity(0.45))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                // Header
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(18.))
                        .py(px(13.))
                        .bg(theme.surface_container)
                        .border_b_1()
                        .border_color(border_col)
                        .child(
                            div()
                                .text_size(px(theme.title_px))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(theme.on_surface)
                                .child("설정"),
                        )
                        .child(
                            div()
                                .id("settings-close-btn")
                                .w(px(30.))
                                .h(px(30.))
                                .rounded(px(999.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(move |_, window, cx| close_btn(window, cx))
                                .child(icon_svg(icons::CLOSE, px(16.), theme.on_surface_variant)),
                        ),
                )
                // Scrollable Body
                .child(
                    div()
                        .id("settings-scroll")
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&dialog.scroll_handle)
                        .vertical_scrollbar(&dialog.scroll_handle)
                        .p(px(18.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(18.))
                                // Section 1: Iris 서버 연결
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .text_size(px(theme.base_px))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(theme.on_surface)
                                                        .child("Iris 서버 연결"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(theme.tiny_px))
                                                        .text_color(theme.on_surface_variant)
                                                        .child("Iris HTTP/WebSocket 서버 주소 (예: http://127.0.0.1:3000)"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .rounded(px(14.))
                                                .bg(card_bg)
                                                .border_1()
                                                .border_color(border_col)
                                                // URL row
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(6.))
                                                        .p(px(14.))
                                                        .border_b_1()
                                                        .border_color(border_col)
                                                        .child(
                                                            div()
                                                                .text_size(px(theme.small_px))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(theme.on_surface)
                                                                .child("Iris 서버 URL"),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap(px(8.))
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .px(px(10.))
                                                                        .py(px(5.))
                                                                        .rounded(px(10.))
                                                                        .bg(theme.surface_container_high)
                                                                        .border_1()
                                                                        .border_color(border_col)
                                                                        .child(
                                                                            Input::new(url_input)
                                                                                .appearance(false)
                                                                                .bordered(false),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id("settings-apply-url-btn")
                                                                        .px(px(14.))
                                                                        .py(px(7.))
                                                                        .rounded(px(10.))
                                                                        .bg(theme.primary)
                                                                        .text_color(theme.on_primary)
                                                                        .text_size(px(theme.small_px))
                                                                        .font_weight(FontWeight::BOLD)
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .hover(move |s| {
                                                                            s.bg(primary_hover)
                                                                                .text_color(primary_hover_fg)
                                                                        })
                                                                        .on_click(move |_, window, cx| {
                                                                            on_apply(window, cx)
                                                                        })
                                                                        .child("적용"),
                                                                ),
                                                        ),
                                                )
                                                // Connection test row
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(6.))
                                                        .p(px(14.))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap(px(12.))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap(px(2.))
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(theme.base_px))
                                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                                .text_color(theme.on_surface)
                                                                                .child("연결 테스트"),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(theme.tiny_px))
                                                                                .text_color(theme.on_surface_variant)
                                                                                .child("/process-status 조회 (메시지 전송 안 함)"),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id("settings-test-btn")
                                                                        .px(px(14.))
                                                                        .py(px(6.))
                                                                        .rounded(px(10.))
                                                                        .bg(theme.surface_container_high)
                                                                        .border_1()
                                                                        .border_color(border_col)
                                                                        .text_size(px(theme.small_px))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(theme.on_surface)
                                                                        .cursor(CursorStyle::PointingHand)
                                                                        .hover(move |s| s.bg(hover_bg))
                                                                        .on_click(move |_, window, cx| {
                                                                            on_test(window, cx)
                                                                        })
                                                                        .child("테스트"),
                                                                ),
                                                        )
                                                        .when(!dialog.test_status.is_empty(), |this| {
                                                            this.child(
                                                                div()
                                                                    .text_size(px(theme.small_px))
                                                                    .text_color(theme.on_surface_variant)
                                                                    .child(dialog.test_status.clone()),
                                                            )
                                                        }),
                                                ),
                                        ),
                                )
                                // Section 2: 화면 및 알림
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .text_size(px(theme.base_px))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme.on_surface)
                                                .child("화면 및 알림"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .rounded(px(14.))
                                                .bg(card_bg)
                                                .border_1()
                                                .border_color(border_col)
                                                .child(render_switch_row(
                                                    "sw-system-theme",
                                                    "시스템 테마 동기화",
                                                    "시스템 다크/라이트 모드 및 데스크톱 팔레트 자동 반영",
                                                    config.system_theme_sync,
                                                    true,
                                                    theme,
                                                    callbacks.on_toggle_system_theme.clone(),
                                                ))
                                                .child(render_switch_row(
                                                    "sw-notifications",
                                                    "데스크톱 알림",
                                                    "창이 비활성화 상태일 때 새 메시지 알림 표시",
                                                    config.notifications_enabled,
                                                    true,
                                                    theme,
                                                    callbacks.on_toggle_notifications.clone(),
                                                ))
                                                .child(render_switch_row(
                                                    "sw-plus-chat",
                                                    "'일반' 탭에 채널(PlusChat) 포함",
                                                    "끄면 채널 방은 '전체' 탭에서만 표시됩니다",
                                                    config.show_plus_chat_in_regular,
                                                    true,
                                                    theme,
                                                    callbacks.on_toggle_plus_chat.clone(),
                                                ))
                                                .child(render_switch_row(
                                                    "sw-show-sidebar",
                                                    "사이드바 표시",
                                                    "끄면 창 크기와 관계없이 항상 모바일(앱) 화면 이동 모드로 동작합니다",
                                                    config.show_sidebar,
                                                    false,
                                                    theme,
                                                    callbacks.on_toggle_show_sidebar.clone(),
                                                )),
                                        ),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

fn render_switch_row(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    checked: bool,
    border_bottom: bool,
    theme: &UiTheme,
    on_change: Rc<dyn Fn(bool, &mut Window, &mut App)>,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .p(px(14.))
        .when(border_bottom, |this| {
            this.border_b_1()
                .border_color(theme.outline_variant.opacity(0.35))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(theme.base_px))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.on_surface)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(theme.tiny_px))
                        .text_color(theme.on_surface_variant)
                        .child(subtitle),
                ),
        )
        .child(
            Switch::new(id)
                .checked(checked)
                .color(theme.primary)
                .accessibility_label(title)
                .on_change(move |val, window, cx| on_change(*val, window, cx)),
        )
        .into_any_element()
}
