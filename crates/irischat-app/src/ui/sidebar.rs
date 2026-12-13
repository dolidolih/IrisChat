use crate::assets::{icon_el, icons};
use crate::ui::app::IrisChatApp;
use crate::ui::avatar::render_avatar;
use irischat_core::formatting::format_relative_time;
use irischat_core::iris::{RoomFilter, WsState};
use rune::{Cursor, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit_core::{ScrollBar, TextInput};

pub fn render_sidebar(app: &IrisChatApp) -> El {
    let state = &app.state;
    let theme = &state.ui_theme;
    let (all_n, reg_n, open_n) = state.room_filter_counts();
    let filtered_ids = state.filtered_room_ids();
    let hover_bg = theme.surface_container_highest.alpha(0.85);

    let (status_color, status_text) = match &state.ws_state {
        WsState::Connected => (theme.status_ok, "실시간".to_string()),
        WsState::Connecting => (theme.status_warn, "연결 중".to_string()),
        WsState::Reconnecting(next_delay_secs) => {
            (theme.status_warn, format!("재연결 {next_delay_secs}s"))
        }
        WsState::Disconnected(reason) => {
            if reason == "서버 미설정" {
                (theme.error, "서버 미설정".to_string())
            } else {
                (theme.error, "오프라인".to_string())
            }
        }
    };

    // Header
    let header = row()
        .key("sidebar-header")
        .w_full()
        .min_h(52.0)
        .px(12.0)
        .py(6.0)
        .items_center()
        .justify_between()
        .fill(theme.surface_container_low)
        .child(
            row()
                .items_center()
                .gap(8.0)
                .shrink()
                .min_w(0.0)
                .child(
                    text("IrisChat")
                        .font(theme.style(theme.title_px, 800.0))
                        .color(theme.on_surface),
                )
                .child(
                    row()
                        .items_center()
                        .gap(5.0)
                        .px(9.0)
                        .py(3.0)
                        .radius(999.0)
                        .fill(theme.surface_container_high.alpha(0.85))
                        .border(1.0, theme.outline_variant.alpha(0.35))
                        .child(text("●").font(theme.style(10.0, 400.0)).color(status_color))
                        .child(
                            text(status_text)
                                .font(theme.tiny_style())
                                .color(theme.on_surface_variant),
                        ),
                ),
        )
        .child(
            row()
                .items_center()
                .gap(2.0)
                .child(
                    el().key("sidebar-global-search-btn")
                        .role("button")
                        .label("전체 메시지 검색")
                        .size(32.0, 32.0)
                        .radius(10.0)
                        .center()
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                            app.open_search_dialog(false, tx)
                        })
                        .child(icon_el(&icons::SEARCH, 16.0, theme.on_surface)),
                )
                .child(
                    el().key("sidebar-menu-btn")
                        .role("button")
                        .label("사이드바 메뉴")
                        .size(32.0, 32.0)
                        .radius(10.0)
                        .center()
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp| app.toggle_sidebar_menu())
                        .child(icon_el(&icons::ELLIPSIS_VERTICAL, 16.0, theme.on_surface)),
                ),
        );

    // Segmented filter bar (`전체 N` | `일반 N` | `오픈 N`)
    let tabs = [
        (RoomFilter::All, format!("전체 {all_n}"), "filter-all"),
        (RoomFilter::Regular, format!("일반 {reg_n}"), "filter-regular"),
        (RoomFilter::OpenChat, format!("오픈 {open_n}"), "filter-open"),
    ];
    let mut filter_bar = row()
        .key("sidebar-filter-bar")
        .items_center()
        .gap(3.0)
        .mx(10.0)
        .mt(2.0)
        .mb(6.0)
        .padding(3.0)
        .radius(12.0)
        .fill(theme.surface_container)
        .border(1.0, theme.outline_variant.alpha(0.32));

    for (tab_filter, label, key_id) in tabs {
        let active = state.filter == tab_filter;
        let mut tab_el = el()
            .key(key_id)
            .role("tab")
            .label(label.clone())
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .center()
            .px(6.0)
            .py(5.0)
            .min_h(26.0)
            .radius(9.0)
            .cursor(Cursor::Pointer)
            .on_press(move |app: &mut IrisChatApp| {
                app.state.filter = tab_filter;
            });
        if active {
            tab_el = tab_el
                .fill(theme.secondary_container)
                .child(
                    text(label)
                        .font(theme.style(theme.small_px, 600.0))
                        .color(theme.on_secondary_container),
                );
        } else {
            tab_el = tab_el
                .hover_fill(theme.surface_container_highest.alpha(0.7))
                .child(
                    text(label)
                        .font(theme.style(theme.small_px, 600.0))
                        .color(theme.on_surface_variant),
                );
        }
        filter_bar = filter_bar.child(tab_el);
    }

    // Room search box
    let search_input = TextInput::new(&app.room_search_edit)
        .label("채팅방 검색")
        .placeholder("채팅방 검색...")
        .plain()
        .width(None)
        .text_style(theme.small_style())
        .height(26.0)
        .on_edit(|app: &mut IrisChatApp| &mut app.room_search_edit)
        .on_change(|app: &mut IrisChatApp, _| {
            app.state.room_search_query = app.room_search_edit.text.clone();
        })
        .build(&theme.kit);

    let search_box = row()
        .key("sidebar-search-box")
        .mx(10.0)
        .mb(8.0)
        .px(10.0)
        .py(4.0)
        .min_h(34.0)
        .radius(11.0)
        .fill(theme.surface_container)
        .border(1.0, theme.outline_variant.alpha(0.35))
        .items_center()
        .gap(6.0)
        .child(icon_el(&icons::SEARCH, 14.0, theme.on_surface_variant))
        .child(el().grow(1.0).shrink().min_w(0.0).child(search_input));

    // Room rows
    let mut rooms_col = col()
        .key("sidebar-rooms-col")
        .w_full()
        .gap(2.0)
        .px(6.0)
        .pb(12.0);

    if filtered_ids.is_empty() {
        let empty_text = if state.rooms_by_id.is_empty() {
            if state.config.has_iris_url() {
                "채팅방 목록을 불러오는 중..."
            } else {
                "Iris 서버 URL을 설정해 주세요"
            }
        } else {
            "조건에 맞는 채팅방이 없습니다"
        };
        rooms_col = rooms_col.child(
            row()
                .w_full()
                .px(12.0)
                .py(28.0)
                .justify_center()
                .child(
                    text(empty_text)
                        .font(theme.small_style())
                        .color(theme.on_surface_variant),
                ),
        );
    } else {
        for room_id in filtered_ids {
            let Some(room) = state.rooms_by_id.get(&room_id) else {
                continue;
            };
            let is_selected = state.active_room_id.as_deref() == Some(room.id.as_str());
            let avatar_url = state.resolve_room_avatar_url(room);
            let avatar_img = avatar_url
                .as_deref()
                .and_then(|u| state.avatar_images.peek(u));

            let name_color = if is_selected {
                theme.on_secondary_container
            } else {
                theme.on_surface
            };
            let sub_color = if is_selected {
                theme.on_secondary_container.alpha(0.80)
            } else {
                theme.on_surface_variant
            };

            let preview = if !room.last_message.trim().is_empty() {
                room.last_message.clone()
            } else if room.active_members_count > 1 {
                format!("참여자 {}명", room.active_members_count)
            } else {
                "대화 내용 보기".to_string()
            };

            let time_text = if room.last_updated_at > 0 {
                format_relative_time(room.last_updated_at)
            } else {
                String::new()
            };

            let is_open = room.kind.is_open_chat();
            let chip_bg = if is_open {
                theme.primary.alpha(0.16)
            } else {
                theme.outline.alpha(0.22)
            };
            let chip_fg = if is_open {
                theme.primary
            } else {
                theme.on_surface_variant
            };

            let unread_text = if room.unread_count >= 300 {
                Some("300+".to_string())
            } else if room.unread_count > 0 {
                Some(room.unread_count.to_string())
            } else {
                None
            };

            let click_rid = room.id.clone();
            let ctx_rid = room.id.clone();
            let has_unread = room.unread_count > 0;

            let mut top_line = row()
                .w_full()
                .items_center()
                .gap(5.0)
                .min_w(0.0)
                .child(
                    text(room.name.clone())
                        .font(theme.style(theme.base_px, 700.0))
                        .color(name_color)
                        .grow(1.0)
                        .truncate(),
                )
                .child(
                    el().px(6.0)
                        .py(1.0)
                        .radius(999.0)
                        .fill(chip_bg)
                        .child(
                            text(room.kind.badge_label())
                                .font(theme.style(theme.chip_px, 700.0))
                                .color(chip_fg),
                        ),
                );
            if !time_text.is_empty() {
                top_line = top_line.child(
                    text(time_text)
                        .font(theme.tiny_style())
                        .color(sub_color),
                );
            }

            let mut bottom_line = row()
                .w_full()
                .items_center()
                .gap(6.0)
                .min_w(0.0)
                .child(
                    text(preview)
                        .font(theme.small_style())
                        .color(sub_color)
                        .grow(1.0)
                        .truncate(),
                );
            if let Some(badge) = unread_text {
                bottom_line = bottom_line.child(
                    el().px(7.0)
                        .py(1.0)
                        .min_w(20.0)
                        .radius(999.0)
                        .center()
                        .fill(theme.primary)
                        .child(
                            text(badge)
                                .font(theme.style(theme.tiny_px, 800.0))
                                .color(theme.on_primary),
                        ),
                );
            }

            let mut r = row()
                .key(format!("room-row-{}", room.id))
                .w_full()
                .items_center()
                .gap(10.0)
                .px(10.0)
                .py(9.0)
                .radius(12.0)
                .cursor(Cursor::Pointer)
                .on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
                    app.open_room(click_rid.clone(), None, true, tx);
                })
                .on_secondary_press(move |app: &mut IrisChatApp, pt, _| {
                    if has_unread {
                        app.open_room_context_menu(ctx_rid.clone(), [pt.x, pt.y]);
                    }
                })
                .child(render_avatar(42.0, &room.name, avatar_img, theme))
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(3.0)
                        .child(top_line)
                        .child(bottom_line),
                );

            if is_selected {
                r = r.fill(theme.secondary_container.alpha(0.82));
            } else {
                r = r.hover_fill(theme.surface_container_high.alpha(0.85));
            }

            rooms_col = rooms_col.child(r);
        }
    }

    let scroller = col()
        .key("sidebar-rooms-scroller")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(rooms_col)
        .scroll_bar(&theme.kit);

    col()
        .key("sidebar-root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(theme.surface_container_low)
        .child(header)
        .child(filter_bar)
        .child(search_box)
        .child(scroller)
}
