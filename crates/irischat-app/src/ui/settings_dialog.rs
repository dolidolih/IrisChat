use crate::assets::{icon_el, icons};
use crate::theme::UiTheme;
use crate::ui::app::IrisChatApp;
use rune::{Color, Cursor, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit_core::{ScrollBar, Switch, TextInput};

pub const SETTINGS_URL_INPUT_KEY: &str = "settings-url-input";

pub struct SettingsDialogState {
    pub open: bool,
    pub first_run: bool,
    pub test_status: String,
}

impl SettingsDialogState {
    pub fn new() -> Self {
        Self {
            open: false,
            first_run: false,
            test_status: String::new(),
        }
    }
}

pub fn render_settings_dialog(app: &IrisChatApp) -> El {
    let dialog = &app.settings_dialog;
    let config = &app.state.config;
    let theme = &app.state.ui_theme;

    let hover_bg = theme.surface_container_highest;
    let card_bg = theme.surface_container;
    let border_col = theme.outline_variant.alpha(0.35);

    let url_input = TextInput::new(&app.settings_url_edit)
        .label("Iris 서버 URL")
        .placeholder("http://127.0.0.1:3000")
        .plain()
        .width(None)
        .on_edit(|app: &mut IrisChatApp| &mut app.settings_url_edit)
        .on_submit(|app: &mut IrisChatApp, tx| {
            app.apply_settings_url(tx);
        })
        .build(&theme.kit)
        .key(SETTINGS_URL_INPUT_KEY);

    let mut conn_test_col = col()
        .w_full()
        .gap(6.0)
        .padding(14.0)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .gap(12.0)
                .child(
                    col()
                        .gap(2.0)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            text("연결 테스트")
                                .font(theme.style(theme.base_px, 600.0))
                                .color(theme.on_surface),
                        )
                        .child(
                            text("/process-status 조회 (메시지 전송 안 함)")
                                .font(theme.tiny_style())
                                .color(theme.on_surface_variant),
                        ),
                )
                .child(
                    el().key("settings-test-btn")
                        .role("button")
                        .label("연결 테스트")
                        .px(14.0)
                        .py(6.0)
                        .radius(10.0)
                        .fill(theme.surface_container_high)
                        .border(1.0, border_col)
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp, _tx: &mut Tx| {
                            app.test_settings_connection();
                        })
                        .child(
                            text("테스트")
                                .font(theme.style(theme.small_px, 600.0))
                                .color(theme.on_surface),
                        ),
                ),
        );

    if !dialog.test_status.is_empty() {
        conn_test_col = conn_test_col.child(
            text(dialog.test_status.clone())
                .font(theme.small_style())
                .color(theme.on_surface_variant)
                .wrap(),
        );
    }

    let body = col()
        .w_full()
        .gap(18.0)
        .padding(18.0)
        // Section 1: Iris 서버 연결
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(
                    col()
                        .gap(2.0)
                        .child(
                            text("Iris 서버 연결")
                                .font(theme.style(theme.base_px, 700.0))
                                .color(theme.on_surface),
                        )
                        .child(
                            text("Iris HTTP/WebSocket 서버 주소 (예: http://127.0.0.1:3000)")
                                .font(theme.tiny_style())
                                .color(theme.on_surface_variant),
                        ),
                )
                .child(
                    col()
                        .w_full()
                        .radius(14.0)
                        .fill(card_bg)
                        .border(1.0, border_col)
                        // URL row
                        .child(
                            col()
                                .w_full()
                                .gap(6.0)
                                .padding(14.0)
                                .border_sides([0.0, 0.0, 1.0, 0.0], border_col)
                                .child(
                                    text("Iris 서버 URL")
                                        .font(theme.style(theme.small_px, 600.0))
                                        .color(theme.on_surface),
                                )
                                .child(
                                    row()
                                        .w_full()
                                        .items_center()
                                        .gap(8.0)
                                        .child(
                                            el().grow(1.0)
                                                .shrink()
                                                .min_w(0.0)
                                                .px(10.0)
                                                .py(5.0)
                                                .radius(10.0)
                                                .fill(theme.surface_container_high)
                                                .border(1.0, border_col)
                                                .child(url_input),
                                        )
                                        .child(
                                            el().key("settings-apply-url-btn")
                                                .role("button")
                                                .label("적용")
                                                .px(14.0)
                                                .py(7.0)
                                                .radius(10.0)
                                                .fill(theme.primary)
                                                .hover_fill(theme.primary_container)
                                                .cursor(Cursor::Pointer)
                                                .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                                                    app.apply_settings_url(tx);
                                                })
                                                .child(
                                                    text("적용")
                                                        .font(theme.style(theme.small_px, 700.0))
                                                        .color(theme.on_primary),
                                                ),
                                        ),
                                ),
                        )
                        .child(conn_test_col),
                ),
        )
        // Section 2: 화면 및 알림
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(
                    text("화면 및 알림")
                        .font(theme.style(theme.base_px, 700.0))
                        .color(theme.on_surface),
                )
                .child(
                    col()
                        .w_full()
                        .radius(14.0)
                        .fill(card_bg)
                        .border(1.0, border_col)
                        .child(render_switch_row(
                            "sw-system-theme",
                            "시스템 테마 동기화",
                            "시스템 다크/라이트 모드 및 데스크톱 팔레트 자동 반영",
                            config.system_theme_sync,
                            true,
                            theme,
                            |app: &mut IrisChatApp, _tx| app.toggle_system_theme_sync(),
                        ))
                        .child(render_switch_row(
                            "sw-notifications",
                            "데스크톱 알림",
                            "창이 비활성화 상태일 때 새 메시지 알림 표시",
                            config.notifications_enabled,
                            true,
                            theme,
                            |app: &mut IrisChatApp, _tx| app.toggle_notifications(),
                        ))
                        .child(render_switch_row(
                            "sw-plus-chat",
                            "'일반' 탭에 채널(PlusChat) 포함",
                            "끄면 채널 방은 '전체' 탭에서만 표시됩니다",
                            config.show_plus_chat_in_regular,
                            true,
                            theme,
                            |app: &mut IrisChatApp, _tx| app.toggle_plus_chat_in_regular(),
                        ))
                        .child(render_switch_row(
                            "sw-show-sidebar",
                            "사이드바 표시",
                            "끄면 창 크기와 관계없이 항상 모바일(앱) 화면 이동 모드로 동작합니다",
                            config.show_sidebar,
                            false,
                            theme,
                            |app: &mut IrisChatApp, _tx| app.toggle_show_sidebar(),
                        )),
                ),
        );

    let card = col()
        .key("settings-dialog-card")
        .role("dialog")
        .label("설정")
        .w(560.0)
        .max_w(560.0)
        .h(610.0)
        .max_h(640.0)
        .radius(16.0)
        .clip_rounded(16.0)
        .fill(theme.surface_container_low)
        .border(1.0, theme.outline_variant.alpha(0.45))
        .on_press(|_: &mut IrisChatApp| {})
        // Header
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .px(18.0)
                .py(13.0)
                .fill(theme.surface_container)
                .border_sides([0.0, 0.0, 1.0, 0.0], border_col)
                .child(
                    text("설정")
                        .font(theme.style(theme.title_px, 800.0))
                        .color(theme.on_surface),
                )
                .child(
                    el().key("settings-close-btn")
                        .role("button")
                        .label("닫기")
                        .size(30.0, 30.0)
                        .radius(999.0)
                        .center()
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp| {
                            app.settings_dialog.open = false;
                        })
                        .child(icon_el(&icons::CLOSE, 16.0, theme.on_surface_variant)),
                ),
        )
        // Scrollable Body
        .child(
            col()
                .key("settings-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(body)
                .scroll_bar(&theme.kit),
        );

    el().key("settings-dialog-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::BLACK.alpha(0.55))
        .center()
        .padding(24.0)
        .on_press(|app: &mut IrisChatApp| {
            app.settings_dialog.open = false;
        })
        .child(card)
}

fn render_switch_row(
    key: &'static str,
    title: &'static str,
    subtitle: &'static str,
    checked: bool,
    border_bottom: bool,
    theme: &UiTheme,
    on_toggle: fn(&mut IrisChatApp, &mut Tx),
) -> El {
    let mut r = row()
        .key(key)
        .w_full()
        .items_center()
        .justify_between()
        .gap(12.0)
        .padding(14.0);
    if border_bottom {
        r = r.border_sides([0.0, 0.0, 1.0, 0.0], theme.outline_variant.alpha(0.35));
    }

    let sw = Switch::new(checked)
        .label(title)
        .hide_label()
        .on_toggle_tx(on_toggle)
        .build(&theme.kit);

    r.child(
        col()
            .gap(2.0)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .child(
                text(title)
                    .font(theme.style(theme.base_px, 600.0))
                    .color(theme.on_surface),
            )
            .child(
                text(subtitle)
                    .font(theme.tiny_style())
                    .color(theme.on_surface_variant)
                    .wrap(),
            ),
    )
    .child(sw)
}
