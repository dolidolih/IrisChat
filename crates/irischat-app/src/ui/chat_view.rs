use crate::assets::{icon_svg, icons};
use crate::state::{AppState, TimelineItem};
use crate::ui::avatar::render_avatar;
use crate::ui::message_row::{MessageRowCallbacks, render_message_row};
use gpui_kit::{
    AnyElement, App, ClipboardItem, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement, IntoElement, ListState, ObjectFit, ParentElement,
    StatefulInteractiveElement, Styled, StyledImage, Window,
    component::{
        input::{Textarea, TextareaState},
        scroll::ScrollableElement,
        spinner::Spinner,
    },
    div, img, list, prelude::FluentBuilder as _, px,
};
use std::rc::Rc;

#[derive(Clone)]
pub struct ChatViewCallbacks {
    pub on_toggle_sidebar_or_back: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_open_room_search: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_toggle_chat_menu: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_open_settings: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_jump_bottom: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_cancel_reply: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_remove_attachment: Rc<dyn Fn(u64, &mut Window, &mut App)>,
    pub on_pick_attachments: Rc<dyn Fn(&mut Window, &mut App)>,
    pub on_paste_clipboard: Rc<dyn Fn(&ClipboardItem, &mut Window, &mut App) -> bool>,
    pub on_send: Rc<dyn Fn(&mut Window, &mut App)>,
}

#[allow(clippy::too_many_arguments)]
pub fn render_chat_pane(
    state: &AppState,
    timeline_list_state: &ListState,
    composer_state: &Entity<TextareaState>,
    render_row_item: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
    callbacks: &ChatViewCallbacks,
) -> AnyElement {
    let theme = &state.ui_theme;

    // Empty / Welcome State when no active room
    let Some(room) = state.active_room() else {
        let needs_setup = !state.config.has_iris_url();
        let on_settings = callbacks.on_open_settings.clone();
        let on_toggle = callbacks.on_toggle_sidebar_or_back.clone();
        let hover_bg = theme.surface_container_highest;
        let primary_hover = theme.primary_container;
        let primary_hover_fg = theme.on_primary_container;

        return div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.surface)
            .text_color(theme.on_surface)
            .when(!state.sidebar_visible && !state.is_mobile, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .min_h(px(52.))
                        .px(px(12.))
                        .bg(theme.surface_container)
                        .border_b_1()
                        .border_color(theme.outline_variant.opacity(0.35))
                        .child(
                            div()
                                .id("empty-show-sidebar-btn")
                                .w(px(34.))
                                .h(px(34.))
                                .rounded(px(10.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(move |_, window, cx| on_toggle(window, cx))
                                .child(icon_svg(
                                    icons::PANEL_LEFT_OPEN,
                                    px(18.),
                                    theme.on_surface,
                                )),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .px(px(24.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(theme.on_surface)
                            .child("IrisChat"),
                    )
                    .child(
                        div()
                            .text_size(px(theme.base_px))
                            .text_color(theme.on_surface_variant)
                            .child(if needs_setup {
                                "Iris 서버 URL을 설정해 대화를 시작하세요"
                            } else {
                                "채팅방을 선택해 대화를 시작하세요"
                            }),
                    )
                    .when(needs_setup, |this| {
                        this.child(
                            div()
                                .id("welcome-setup-btn")
                                .mt(px(4.))
                                .px(px(18.))
                                .py(px(9.))
                                .rounded(px(999.))
                                .bg(theme.primary)
                                .text_color(theme.on_primary)
                                .text_size(px(theme.base_px))
                                .font_weight(FontWeight::BOLD)
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.bg(primary_hover).text_color(primary_hover_fg))
                                .on_click(move |_, window, cx| on_settings(window, cx))
                                .child("Iris 서버 설정"),
                        )
                    }),
            )
            .into_any_element();
    };

    let hover_bg = theme.surface_container_highest;
    let room_avatar_url = state.resolve_room_avatar_url(room);
    let room_avatar_img = room_avatar_url
        .as_deref()
        .and_then(|u| state.avatar_images.peek(u));

    let subtitle = if room.active_members_count > 1 {
        format!(
            "{} · 참여자 {}명",
            room.kind.badge_label(),
            room.active_members_count
        )
    } else {
        room.kind.badge_label().to_string()
    };

    let (own_name, _, own_avatar_img) = state.resolve_own_profile_for_room(&room.id);
    let on_toggle = callbacks.on_toggle_sidebar_or_back.clone();
    let on_search = callbacks.on_open_room_search.clone();
    let on_menu = callbacks.on_toggle_chat_menu.clone();

    let nav_icon = if state.is_mobile {
        icons::ARROW_LEFT
    } else if state.sidebar_visible {
        icons::PANEL_LEFT_CLOSE
    } else {
        icons::PANEL_LEFT_OPEN
    };

    // Header
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .min_h(px(52.))
        .px(px(12.))
        .py(px(6.))
        .bg(theme.surface_container)
        .border_b_1()
        .border_color(theme.outline_variant.opacity(0.35))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .id("chat-nav-toggle-btn")
                        .w(px(34.))
                        .h(px(34.))
                        .rounded(px(10.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| on_toggle(window, cx))
                        .child(icon_svg(nav_icon, px(17.), theme.on_surface)),
                )
                .child(render_avatar(34., &room.name, room_avatar_img, theme))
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
                                .child(room.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(theme.tiny_px))
                                .text_color(theme.on_surface_variant)
                                .truncate()
                                .child(subtitle),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .flex_shrink_0()
                // Own-profile pill (desktop only, exact parity with main)
                .when(!state.is_mobile, |this| {
                    this.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.))
                            .pl(px(3.))
                            .pr(px(10.))
                            .py(px(2.))
                            .mr(px(4.))
                            .max_w(px(160.))
                            .rounded(px(999.))
                            .bg(theme.surface_container_high.opacity(0.85))
                            .border_1()
                            .border_color(theme.outline_variant.opacity(0.32))
                            .child(render_avatar(22., &own_name, own_avatar_img.as_ref(), theme))
                            .child(
                                div()
                                    .text_size(px(theme.small_px))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.on_surface)
                                    .truncate()
                                    .child(own_name),
                            ),
                    )
                })
                .child(
                    div()
                        .id("chat-room-search-btn")
                        .w(px(32.))
                        .h(px(32.))
                        .rounded(px(10.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| on_search(window, cx))
                        .child(icon_svg(icons::SEARCH, px(16.), theme.on_surface)),
                )
                .child(
                    div()
                        .id("chat-menu-btn")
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

    // Virtualized Chat Timeline + Floating Jump-to-Bottom Button
    let on_jump_bottom = callbacks.on_jump_bottom.clone();
    let primary_hover = theme.primary_container;
    let primary_hover_fg = theme.on_primary_container;

    let timeline_area = div()
        .id("chat-timeline-area")
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .child(
            list(timeline_list_state.clone(), render_row_item)
                .size_full()
                .min_h_0(),
        )
        .vertical_scrollbar(timeline_list_state)
        .when(state.show_jump_bottom, |this| {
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
                            .id("jump-bottom-btn")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.))
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(999.))
                            .bg(theme.primary)
                            .text_color(theme.on_primary)
                            .text_size(px(theme.small_px))
                            .font_weight(FontWeight::BOLD)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(primary_hover).text_color(primary_hover_fg))
                            .on_click(move |_, window, cx| on_jump_bottom(window, cx))
                            .child(icon_svg(icons::ARROW_DOWN, px(14.), theme.on_primary))
                            .child("최신 메시지"),
                    ),
            )
        });

    // Bottom Composer Dock
    let composer_pad_x = if state.is_mobile { px(10.) } else { px(16.) };
    let mut composer_outer = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(composer_pad_x)
        .pt(px(8.))
        .pb(px(14.))
        .bg(theme.surface);

    // Optional reply banner
    if let Some(target) = &state.reply_target {
        let on_cancel = callbacks.on_cancel_reply.clone();
        composer_outer = composer_outer.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(12.))
                .bg(theme.surface_container)
                .border_1()
                .border_color(theme.outline_variant.opacity(0.35))
                .border_l_2()
                .border_color(theme.primary)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme.small_px))
                        .text_color(theme.on_surface)
                        .child(format!(
                            "{}님에게 답장: {}",
                            target.sender_name, target.preview_text
                        )),
                )
                .child(
                    div()
                        .id("reply-cancel-btn")
                        .w(px(24.))
                        .h(px(24.))
                        .rounded(px(999.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| on_cancel(window, cx))
                        .child(icon_svg(icons::CLOSE, px(14.), theme.on_surface_variant)),
                ),
        );
    }

    // Optional pending image attachment strip
    if !state.pending_attachments.is_empty() {
        let mut strip = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(12.))
            .bg(theme.surface_container)
            .border_1()
            .border_color(theme.outline_variant.opacity(0.30));

        for att in &state.pending_attachments {
            let att_id = att.id;
            let on_rem = callbacks.on_remove_attachment.clone();
            strip = strip.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(4.))
                    .pr(px(6.))
                    .py(px(4.))
                    .rounded(px(10.))
                    .bg(theme.surface_container_high)
                    .border_1()
                    .border_color(theme.outline_variant.opacity(0.35))
                    .child(
                        div()
                            .w(px(36.))
                            .h(px(36.))
                            .rounded(px(6.))
                            .overflow_hidden()
                            .bg(theme.surface_container)
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(att.thumb.as_ref(), |this, arc| {
                                this.child(
                                    img(arc.clone())
                                        .w(px(36.))
                                        .h(px(36.))
                                        .object_fit(ObjectFit::Cover),
                                )
                            })
                            .when(att.thumb.is_none(), |this| {
                                this.child(icon_svg(
                                    icons::IMAGE,
                                    px(16.),
                                    theme.on_surface_variant,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(120.))
                            .truncate()
                            .text_size(px(theme.tiny_px))
                            .text_color(theme.on_surface)
                            .child(att.name.clone()),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(format!("att-rm-{att_id}").into()))
                            .w(px(20.))
                            .h(px(20.))
                            .rounded(px(999.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(move |_, window, cx| on_rem(att_id, window, cx))
                            .child(icon_svg(icons::CLOSE, px(12.), theme.on_surface_variant)),
                    ),
            );
        }
        composer_outer = composer_outer.child(strip);
    }

    // Composer card (attach button + multiline IME-safe Textarea + send button)
    let on_pick = callbacks.on_pick_attachments.clone();
    let on_paste = callbacks.on_paste_clipboard.clone();
    let on_send = callbacks.on_send.clone();
    let attach_hover_bg = theme.secondary_container;
    let attach_hover_fg = theme.on_secondary_container;
    let attach_hover_border = theme.primary.opacity(0.40);
    let send_disabled = state.sending;

    let composer_card = div()
        .flex()
        .flex_row()
        .items_end()
        .gap(px(8.))
        .px(px(6.))
        .py(px(5.))
        .rounded(px(24.))
        .bg(theme.surface_container_high)
        .border_1()
        .border_color(theme.outline_variant.opacity(0.42))
        .child(
            div()
                .id("composer-attach-btn")
                .w(px(36.))
                .h(px(36.))
                .rounded(px(999.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.surface_container_highest)
                .border_1()
                .border_color(theme.outline_variant.opacity(0.28))
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| {
                    s.bg(attach_hover_bg)
                        .text_color(attach_hover_fg)
                        .border_color(attach_hover_border)
                })
                .on_click(move |_, window, cx| on_pick(window, cx))
                .child(icon_svg(icons::PLUS, px(17.), theme.on_surface_variant)),
        )
        .child(
            div().flex_1().min_w_0().py(px(2.)).child(
                Textarea::new(composer_state)
                    .appearance(false)
                    .bordered(false)
                    .disabled(send_disabled)
                    .on_paste(move |item, window, cx| on_paste(item, window, cx)),
            ),
        )
        .child(
            div()
                .id("composer-send-btn")
                .w(px(36.))
                .h(px(36.))
                .rounded(px(999.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(if send_disabled {
                    theme.primary.opacity(0.45)
                } else {
                    theme.primary
                })
                .when(!send_disabled, |this| {
                    this.cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(primary_hover))
                        .on_click(move |_, window, cx| on_send(window, cx))
                })
                .child(icon_svg(icons::SEND, px(16.), theme.on_primary)),
        );

    composer_outer = composer_outer.child(composer_card);

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.surface)
        .text_color(theme.on_surface)
        .child(header)
        .child(timeline_area)
        .child(composer_outer)
        .into_any_element()
}

/// Renders a single virtualized `TimelineItem` row for `gpui::list`.
pub fn render_timeline_item(
    state: &AppState,
    index: usize,
    shake_offset_px: f32,
    on_load_older: &Rc<dyn Fn(&mut Window, &mut App)>,
    row_callbacks: &MessageRowCallbacks,
) -> AnyElement {
    let theme = &state.ui_theme;
    let pad_x = if state.is_mobile { px(10.) } else { px(18.) };
    let Some(item) = state.timeline_items.get(index) else {
        return div().into_any_element();
    };

    let inner = match item {
        TimelineItem::LoadOlderHeader => {
            if state.loading_older {
                div()
                    .w_full()
                    .py(px(10.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(Spinner::new())
                    .child(
                        div()
                            .text_size(px(theme.small_px))
                            .text_color(theme.on_surface_variant)
                            .child("이전 메시지 불러오는 중..."),
                    )
                    .into_any_element()
            } else {
                let on_older = on_load_older.clone();
                let btn_hover_bg = theme.surface_container_high;
                let btn_hover_fg = theme.on_surface;
                div()
                    .w_full()
                    .py(px(8.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("load-more-older-btn")
                            .px(px(14.))
                            .py(px(5.))
                            .rounded(px(999.))
                            .bg(theme.surface_container)
                            .border_1()
                            .border_color(theme.outline_variant.opacity(0.38))
                            .text_size(px(theme.small_px))
                            .text_color(theme.on_surface_variant)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(btn_hover_bg).text_color(btn_hover_fg))
                            .on_click(move |_, window, cx| on_older(window, cx))
                            .child("이전 메시지 불러오기"),
                    )
                    .into_any_element()
            }
        }
        TimelineItem::EmptyHint => div()
            .w_full()
            .px(px(20.))
            .py(px(48.))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .max_w(px(420.))
                    .text_size(px(theme.small_px))
                    .text_color(theme.on_surface_variant)
                    .child(
                        "표시할 메시지가 없습니다.\n과거 알림톡·채널 대화는 모바일 클라이언트에서 한 번 열거나 새 메시지가 도착해야 동기화됩니다.",
                    ),
            )
            .into_any_element(),
        TimelineItem::DayDivider(label) => div()
            .w_full()
            .py(px(8.))
            .flex()
            .justify_center()
            .child(
                div()
                    .px(px(12.))
                    .py(px(3.))
                    .rounded(px(999.))
                    .bg(theme.surface_container)
                    .border_1()
                    .border_color(theme.outline_variant.opacity(0.28))
                    .text_size(px(theme.tiny_px))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.on_surface_variant)
                    .child(label.clone()),
            )
            .into_any_element(),
        TimelineItem::SystemPill { text, .. } => div()
            .w_full()
            .py(px(4.))
            .flex()
            .justify_center()
            .child(
                div()
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(999.))
                    .bg(theme.surface_container.opacity(0.9))
                    .border_1()
                    .border_color(theme.outline_variant.opacity(0.25))
                    .text_size(px(theme.small_px))
                    .text_color(theme.on_surface_variant)
                    .child(text.clone()),
            )
            .into_any_element(),
        TimelineItem::MessageRow {
            msg_index,
            show_header,
            show_time,
        } => {
            if let Some(msg) = state.messages.get(*msg_index) {
                let (display_name, _, avatar_img) = state.resolve_profile_for_message(msg);
                let quote = state.resolve_quote_for_message(msg);
                let is_highlighted = state.highlight_msg_id == Some(msg.log_id);
                let row_shake = if state.shake_msg_id == Some(msg.log_id) {
                    shake_offset_px
                } else {
                    0.0
                };
                render_message_row(
                    msg,
                    &display_name,
                    avatar_img.as_ref(),
                    quote.as_ref(),
                    &state.media_images,
                    theme,
                    *show_header,
                    *show_time,
                    is_highlighted,
                    row_shake,
                    row_callbacks,
                )
            } else {
                div().into_any_element()
            }
        }
    };

    let is_first = index == 0;
    let is_last = index + 1 == state.timeline_items.len();

    div()
        .w_full()
        .min_w_0()
        .px(pad_x)
        .when(is_first, |this| this.pt(px(10.)))
        .when(is_last, |this| this.pb(px(14.)))
        .child(inner)
        .into_any_element()
}
