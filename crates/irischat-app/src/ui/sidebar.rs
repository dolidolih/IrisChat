use crate::assets::{icon_svg, icons};
use crate::state::AppState;
use crate::ui::avatar::render_avatar;
use gpui_kit::{
    AnyElement, App, CursorStyle, ElementId, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Point, Pixels, ScrollHandle, StatefulInteractiveElement, Styled,
    Window,
    component::{
        input::{Input, InputState},
        scroll::ScrollableElement,
    },
    div, prelude::FluentBuilder as _, px,
};
use irischat_core::formatting::format_relative_time;
use irischat_core::iris::{RoomFilter, WsState};
use std::rc::Rc;

#[derive(Clone)]
pub struct SidebarCallbacks {
    pub on_select_room: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_filter_changed: Rc<dyn Fn(RoomFilter, &mut Window, &mut App)>,
    pub on_open_global_search: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_toggle_sidebar_menu: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_room_context_menu: Rc<dyn Fn(String, Point<Pixels>, &mut Window, &mut App)>,
}

pub fn render_sidebar(
    state: &AppState,
    room_search_input: &Entity<InputState>,
    room_scroll_handle: &ScrollHandle,
    callbacks: &SidebarCallbacks,
) -> AnyElement {
    let theme = &state.ui_theme;
    let (all_n, reg_n, open_n) = state.room_filter_counts();
    let filtered_ids = state.filtered_room_ids();
    let hover_bg = theme.surface_container_highest.opacity(0.85);

    // Status pill colors & text matching main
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
    let on_global_search = callbacks.on_open_global_search.clone();
    let on_menu = callbacks.on_toggle_sidebar_menu.clone();
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .min_h(px(52.))
        .px(px(12.))
        .py(px(6.))
        .bg(theme.surface_container_low)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(theme.title_px))
                        .font_weight(FontWeight::EXTRA_BOLD)
                        .text_color(theme.on_surface)
                        .child("IrisChat"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.))
                        .px(px(9.))
                        .py(px(3.))
                        .rounded(px(999.))
                        .bg(theme.surface_container_high.opacity(0.85))
                        .border_1()
                        .border_color(theme.outline_variant.opacity(0.35))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(status_color)
                                .child("●"),
                        )
                        .child(
                            div()
                                .text_size(px(theme.tiny_px))
                                .text_color(theme.on_surface_variant)
                                .child(status_text),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(2.))
                .child(
                    div()
                        .id("sidebar-global-search-btn")
                        .w(px(32.))
                        .h(px(32.))
                        .rounded(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| on_global_search(window, cx))
                        .child(icon_svg(icons::SEARCH, px(16.), theme.on_surface)),
                )
                .child(
                    div()
                        .id("sidebar-menu-btn")
                        .w(px(32.))
                        .h(px(32.))
                        .rounded(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| on_menu(window, cx))
                        .child(icon_svg(icons::ELLIPSIS_VERTICAL, px(16.), theme.on_surface)),
                ),
        );

    // Segmented filter bar (`전체 N` | `일반 N` | `오픈 N`)
    let tabs = [
        (RoomFilter::All, format!("전체 {all_n}"), "filter-all"),
        (RoomFilter::Regular, format!("일반 {reg_n}"), "filter-regular"),
        (RoomFilter::OpenChat, format!("오픈 {open_n}"), "filter-open"),
    ];
    let mut filter_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.))
        .mx(px(10.))
        .mt(px(2.))
        .mb(px(6.))
        .p(px(3.))
        .rounded(px(12.))
        .bg(theme.surface_container)
        .border_1()
        .border_color(theme.outline_variant.opacity(0.32));

    for (tab_filter, label, id) in tabs {
        let active = state.filter == tab_filter;
        let on_filter = callbacks.on_filter_changed.clone();
        let tab_hover_bg = theme.surface_container_highest.opacity(0.7);
        let tab_hover_fg = theme.on_surface;

        let tab_el = div()
            .id(id)
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .px(px(6.))
            .py(px(5.))
            .min_h(px(26.))
            .rounded(px(9.))
            .text_size(px(theme.small_px))
            .font_weight(FontWeight::SEMIBOLD)
            .cursor(CursorStyle::PointingHand)
            .when(active, |this| {
                this.bg(theme.secondary_container)
                    .text_color(theme.on_secondary_container)
            })
            .when(!active, |this| {
                this.text_color(theme.on_surface_variant)
                    .hover(move |s| s.bg(tab_hover_bg).text_color(tab_hover_fg))
            })
            .on_click(move |_, window, cx| on_filter(tab_filter, window, cx))
            .child(label);
        filter_bar = filter_bar.child(tab_el);
    }

    // Room search box
    let search_box = div()
        .mx(px(10.))
        .mb(px(8.))
        .px(px(10.))
        .py(px(4.))
        .min_h(px(34.))
        .rounded(px(11.))
        .bg(theme.surface_container)
        .border_1()
        .border_color(theme.outline_variant.opacity(0.35))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .child(icon_svg(icons::SEARCH, px(14.), theme.on_surface_variant))
        .child(
            div().flex_1().min_w_0().child(
                Input::new(room_search_input)
                    .appearance(false)
                    .bordered(false)
                    .cleanable(true),
            ),
        );

    // Room rows
    let mut rooms_col = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .px(px(6.))
        .pb(px(12.))
        .w_full();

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
            div()
                .px(px(12.))
                .py(px(28.))
                .flex()
                .justify_center()
                .text_size(px(theme.small_px))
                .text_color(theme.on_surface_variant)
                .child(empty_text),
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
                theme.on_secondary_container.opacity(0.80)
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
                theme.primary.opacity(0.16)
            } else {
                theme.outline.opacity(0.22)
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

            let row_hover_bg = theme.surface_container_high.opacity(0.85);
            let click_rid = room.id.clone();
            let on_select = callbacks.on_select_room.clone();
            let ctx_rid = room.id.clone();
            let has_unread = room.unread_count > 0;
            let on_ctx = callbacks.on_room_context_menu.clone();

            let row = div()
                .id(ElementId::Name(format!("room-row-{}", room.id).into()))
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(9.))
                .rounded(px(12.))
                .cursor(CursorStyle::PointingHand)
                .when(is_selected, |this| {
                    this.bg(theme.secondary_container.opacity(0.82))
                })
                .when(!is_selected, |this| {
                    this.hover(move |s| s.bg(row_hover_bg))
                })
                .on_click(move |_, window, cx| on_select(click_rid.clone(), window, cx))
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    if has_unread {
                        cx.stop_propagation();
                        on_ctx(ctx_rid.clone(), event.position, window, cx);
                    }
                })
                .child(render_avatar(42., &room.name, avatar_img, theme))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .flex_1()
                        .min_w_0()
                        // Top line: room name + kind chip + relative time
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme.base_px))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(name_color)
                                        .child(room.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(999.))
                                        .bg(chip_bg)
                                        .text_color(chip_fg)
                                        .text_size(px(theme.chip_px))
                                        .font_weight(FontWeight::BOLD)
                                        .child(room.kind.badge_label()),
                                )
                                .when(!time_text.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(theme.tiny_px))
                                            .text_color(sub_color)
                                            .child(time_text),
                                    )
                                }),
                        )
                        // Bottom line: last message preview + unread badge
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme.small_px))
                                        .text_color(sub_color)
                                        .child(preview),
                                )
                                .when_some(unread_text, |this, badge| {
                                    this.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(7.))
                                            .py(px(1.))
                                            .min_w(px(20.))
                                            .rounded(px(999.))
                                            .bg(theme.primary)
                                            .text_color(theme.on_primary)
                                            .text_size(px(theme.tiny_px))
                                            .font_weight(FontWeight::EXTRA_BOLD)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(badge),
                                    )
                                }),
                        ),
                );
            rooms_col = rooms_col.child(row);
        }
    }

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.surface_container_low)
        .text_color(theme.on_surface)
        .child(header)
        .child(filter_bar)
        .child(search_box)
        .child(
            div()
                .id("sidebar-rooms-scroller")
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(room_scroll_handle)
                .vertical_scrollbar(room_scroll_handle)
                .child(rooms_col),
        )
        .into_any_element()
}
