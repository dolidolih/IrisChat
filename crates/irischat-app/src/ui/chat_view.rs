use crate::assets::{icon_el, icons};
use crate::state::TimelineItem;
use crate::ui::app::IrisChatApp;
use crate::ui::avatar::render_avatar;
use crate::ui::message_row::render_message_row;
use rune::{Cursor, El, ScrollSpec, SurfaceFit, Tx, col, el, row, text};
use rune_kit_core::{ScrollBar, Spinner, TextArea};

pub const CHAT_TIMELINE_KEY: &str = "chat-timeline-scroller";

pub fn render_chat_pane(app: &IrisChatApp) -> El {
    let state = &app.state;
    let theme = &state.ui_theme;

    // Empty / Welcome State when no active room
    let Some(room) = state.active_room() else {
        let needs_setup = !state.config.has_iris_url();
        let mut root = col()
            .key("chat-empty-root")
            .w_full()
            .h_full()
            .fill(theme.surface);

        if !state.sidebar_visible && !state.is_mobile {
            root = root.child(
                row()
                    .w_full()
                    .min_h(52.0)
                    .px(12.0)
                    .items_center()
                    .fill(theme.surface_container)
                    .border_sides([0.0, 0.0, 1.0, 0.0], theme.outline_variant.alpha(0.35))
                    .child(
                        el().key("empty-show-sidebar-btn")
                            .role("button")
                            .label("사이드바 열기")
                            .size(34.0, 34.0)
                            .radius(10.0)
                            .center()
                            .cursor(Cursor::Pointer)
                            .hover_fill(theme.surface_container_highest)
                            .on_press(|app: &mut IrisChatApp| app.toggle_sidebar_or_back())
                            .child(icon_el(&icons::PANEL_LEFT_OPEN, 18.0, theme.on_surface)),
                    ),
            );
        }

        let mut center_col = col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .px(24.0)
            .child(
                text("IrisChat")
                    .font(theme.style(20.0, 800.0))
                    .color(theme.on_surface),
            )
            .child(
                text(if needs_setup {
                    "Iris 서버 URL을 설정해 대화를 시작하세요"
                } else {
                    "채팅방을 선택해 대화를 시작하세요"
                })
                .font(theme.body_style())
                .color(theme.on_surface_variant),
            );

        if needs_setup {
            center_col = center_col.child(
                el().key("welcome-setup-btn")
                    .role("button")
                    .label("Iris 서버 설정")
                    .mt(4.0)
                    .px(18.0)
                    .py(9.0)
                    .radius(999.0)
                    .fill(theme.primary)
                    .hover_fill(theme.primary_container)
                    .cursor(Cursor::Pointer)
                    .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                        app.open_settings_dialog(false, tx)
                    })
                    .child(
                        text("Iris 서버 설정")
                            .font(theme.style(theme.base_px, 700.0))
                            .color(theme.on_primary),
                    ),
            );
        }

        return root.child(center_col);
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
    let nav_icon = if state.is_mobile {
        &icons::ARROW_LEFT
    } else if state.sidebar_visible {
        &icons::PANEL_LEFT_CLOSE
    } else {
        &icons::PANEL_LEFT_OPEN
    };

    // Header
    let mut header_right = row().items_center().gap(4.0);
    if !state.is_mobile {
        header_right = header_right.child(
            row()
                .items_center()
                .gap(6.0)
                .pl(3.0)
                .pr(10.0)
                .py(2.0)
                .mr(4.0)
                .max_w(160.0)
                .radius(999.0)
                .fill(theme.surface_container_high.alpha(0.85))
                .border(1.0, theme.outline_variant.alpha(0.32))
                .child(render_avatar(22.0, &own_name, own_avatar_img.as_ref(), theme))
                .child(
                    text(own_name)
                        .font(theme.style(theme.small_px, 600.0))
                        .color(theme.on_surface)
                        .truncate(),
                ),
        );
    }
    header_right = header_right
        .child(
            el().key("chat-room-search-btn")
                .role("button")
                .label("현재 채팅방 검색")
                .size(32.0, 32.0)
                .radius(10.0)
                .center()
                .cursor(Cursor::Pointer)
                .hover_fill(hover_bg)
                .on_press(|app: &mut IrisChatApp, tx: &mut Tx| app.open_search_dialog(true, tx))
                .child(icon_el(&icons::SEARCH, 16.0, theme.on_surface)),
        )
        .child(
            el().key("chat-menu-btn")
                .role("button")
                .label("채팅 메뉴")
                .size(32.0, 32.0)
                .radius(10.0)
                .center()
                .cursor(Cursor::Pointer)
                .hover_fill(hover_bg)
                .on_press(|app: &mut IrisChatApp| app.toggle_chat_menu())
                .child(icon_el(&icons::ELLIPSIS_VERTICAL, 16.0, theme.on_surface)),
        );

    let header = row()
        .key("chat-header")
        .w_full()
        .min_h(52.0)
        .px(12.0)
        .py(6.0)
        .gap(8.0)
        .items_center()
        .justify_between()
        .fill(theme.surface_container)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.outline_variant.alpha(0.35))
        .child(
            row()
                .items_center()
                .gap(10.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(
                    el().key("chat-nav-toggle-btn")
                        .role("button")
                        .label("사이드바 토글")
                        .size(34.0, 34.0)
                        .radius(10.0)
                        .center()
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp| app.toggle_sidebar_or_back())
                        .child(icon_el(nav_icon, 17.0, theme.on_surface)),
                )
                .child(render_avatar(34.0, &room.name, room_avatar_img, theme))
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            text(room.name.clone())
                                .font(theme.style(theme.title_px, 800.0))
                                .color(theme.on_surface)
                                .truncate(),
                        )
                        .child(
                            text(subtitle)
                                .font(theme.tiny_style())
                                .color(theme.on_surface_variant)
                                .truncate(),
                        ),
                ),
        )
        .child(header_right);

    // Chat Timeline (bottom-anchored `ScrollSpec::chat()` + auto-load-older near top)
    let pad_x = if state.is_mobile { 10.0 } else { 18.0 };
    let shake_px = state.current_shake_offset();

    let mut rows_col = col()
        .key(format!("timeline-items-{}", room.id))
        .w_full()
        .px(pad_x)
        .pt(10.0)
        .pb(14.0)
        .gap(2.0);

    for (idx, item) in state.timeline_items.iter().enumerate() {
        let row_el = match item {
            TimelineItem::LoadOlderHeader => {
                if state.loading_older {
                    row()
                        .key("load-older-spinner")
                        .w_full()
                        .py(10.0)
                        .justify_center()
                        .items_center()
                        .gap(8.0)
                        .child(Spinner::new().build(&theme.kit))
                        .child(
                            text("이전 메시지 불러오는 중...")
                                .font(theme.small_style())
                                .color(theme.on_surface_variant),
                        )
                } else {
                    row()
                        .key("load-older-row")
                        .w_full()
                        .py(8.0)
                        .justify_center()
                        .child(
                            el().key("load-more-older-btn")
                                .role("button")
                                .label("이전 메시지 불러오기")
                                .px(14.0)
                                .py(5.0)
                                .radius(999.0)
                                .fill(theme.surface_container)
                                .border(1.0, theme.outline_variant.alpha(0.38))
                                .hover_fill(theme.surface_container_high)
                                .cursor(Cursor::Pointer)
                                .on_press(|app: &mut IrisChatApp| app.request_load_older())
                                .child(
                                    text("이전 메시지 불러오기")
                                        .font(theme.small_style())
                                        .color(theme.on_surface_variant),
                                ),
                        )
                }
            }
            TimelineItem::EmptyHint => row()
                .key("empty-hint")
                .w_full()
                .px(20.0)
                .py(48.0)
                .justify_center()
                .child(
                    text("표시할 메시지가 없습니다.\n과거 알림톡·채널 대화는 모바일 클라이언트에서 한 번 열거나 새 메시지가 도착해야 동기화됩니다.")
                        .font(theme.small_style())
                        .color(theme.on_surface_variant)
                        .max_w(420.0)
                        .wrap(),
                ),
            TimelineItem::DayDivider(label) => row()
                .key(format!("day-div-{idx}-{label}"))
                .w_full()
                .py(8.0)
                .justify_center()
                .child(
                    el().px(12.0)
                        .py(3.0)
                        .radius(999.0)
                        .fill(theme.surface_container)
                        .border(1.0, theme.outline_variant.alpha(0.28))
                        .child(
                            text(label.clone())
                                .font(theme.style(theme.tiny_px, 600.0))
                                .color(theme.on_surface_variant),
                        ),
                ),
            TimelineItem::SystemPill { log_id, text: s } => row()
                .key(format!("sys-pill-{log_id}"))
                .w_full()
                .py(4.0)
                .justify_center()
                .child(
                    el().px(12.0)
                        .py(4.0)
                        .radius(999.0)
                        .fill(theme.surface_container.alpha(0.9))
                        .border(1.0, theme.outline_variant.alpha(0.25))
                        .child(
                            text(s.clone())
                                .font(theme.small_style())
                                .color(theme.on_surface_variant),
                        ),
                ),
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
                        shake_px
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
                    )
                } else {
                    el()
                }
            }
        };
        rows_col = rows_col.child(row_el);
    }

    let timeline_scroller = col()
        .key(CHAT_TIMELINE_KEY)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .on_at_bottom(|app: &mut IrisChatApp, at_bottom| {
            app.state.at_bottom = at_bottom;
            app.state.show_jump_bottom = !at_bottom;
        })
        .on_near_top(120.0, |app: &mut IrisChatApp, near_top| {
            if near_top && app.state.has_more && !app.state.loading_older {
                app.request_load_older();
            }
        })
        .child(rows_col)
        .scroll_bar(&theme.kit);

    let mut timeline_area = el()
        .key("chat-timeline-area")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0)
        .child(timeline_scroller);

    if state.show_jump_bottom {
        timeline_area = timeline_area.child(
            row()
                .pin(Some(0.0), None, Some(0.0), Some(14.0))
                .justify_center()
                .child(
                    row()
                        .key("jump-bottom-btn")
                        .role("button")
                        .label("최신 메시지로 이동")
                        .items_center()
                        .gap(5.0)
                        .px(14.0)
                        .py(6.0)
                        .radius(999.0)
                        .fill(theme.primary)
                        .hover_fill(theme.primary_container)
                        .cursor(Cursor::Pointer)
                        .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                            app.state.show_jump_bottom = false;
                            app.state.at_bottom = true;
                            tx.scroll_to_bottom(CHAT_TIMELINE_KEY);
                        })
                        .child(icon_el(&icons::ARROW_DOWN, 14.0, theme.on_primary))
                        .child(
                            text("최신 메시지")
                                .font(theme.style(theme.small_px, 700.0))
                                .color(theme.on_primary),
                        ),
                ),
        );
    }

    // Bottom Composer Dock
    let composer_pad_x = if state.is_mobile { 10.0 } else { 16.0 };
    let mut composer_outer = col()
        .key("composer-outer")
        .w_full()
        .gap(6.0)
        .px(composer_pad_x)
        .pt(8.0)
        .pb(14.0)
        .fill(theme.surface);

    // Optional reply banner
    if let Some(target) = &state.reply_target {
        composer_outer = composer_outer.child(
            row()
                .key("reply-banner")
                .w_full()
                .items_center()
                .justify_between()
                .gap(8.0)
                .px(10.0)
                .py(6.0)
                .radius(12.0)
                .fill(theme.surface_container)
                .border_sides([0.0, 0.0, 0.0, 2.5], theme.primary)
                .child(
                    text(format!(
                        "{}님에게 답장: {}",
                        target.sender_name, target.preview_text
                    ))
                    .font(theme.small_style())
                    .color(theme.on_surface)
                    .grow(1.0)
                    .truncate(),
                )
                .child(
                    el().key("reply-cancel-btn")
                        .role("button")
                        .label("답장 취소")
                        .size(24.0, 24.0)
                        .radius(999.0)
                        .center()
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp| {
                            app.state.reply_target = None;
                        })
                        .child(icon_el(&icons::CLOSE, 14.0, theme.on_surface_variant)),
                ),
        );
    }

    // Optional pending image attachment strip
    if !state.pending_attachments.is_empty() {
        let mut strip = row()
            .key("attachment-strip")
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(8.0)
            .px(10.0)
            .py(6.0)
            .radius(12.0)
            .fill(theme.surface_container)
            .border(1.0, theme.outline_variant.alpha(0.30));

        for att in &state.pending_attachments {
            let att_id = att.id;
            let mut thumb_el = el()
                .size(36.0, 36.0)
                .radius(6.0)
                .clip_rounded(6.0)
                .fill(theme.surface_container)
                .center();
            if let Some(img) = &att.thumb {
                thumb_el = thumb_el.pixels_fit(img.pixels(), SurfaceFit::Fill);
            } else {
                thumb_el = thumb_el.child(icon_el(&icons::IMAGE, 16.0, theme.on_surface_variant));
            }

            strip = strip.child(
                row()
                    .key(format!("att-chip-{att_id}"))
                    .items_center()
                    .gap(6.0)
                    .pl(4.0)
                    .pr(6.0)
                    .py(4.0)
                    .radius(10.0)
                    .fill(theme.surface_container_high)
                    .border(1.0, theme.outline_variant.alpha(0.35))
                    .child(thumb_el)
                    .child(
                        text(att.name.clone())
                            .font(theme.tiny_style())
                            .color(theme.on_surface)
                            .max_w(120.0)
                            .truncate(),
                    )
                    .child(
                        el().key(format!("att-rm-{att_id}"))
                            .role("button")
                            .label("첨부 삭제")
                            .size(20.0, 20.0)
                            .radius(999.0)
                            .center()
                            .cursor(Cursor::Pointer)
                            .hover_fill(hover_bg)
                            .on_press(move |app: &mut IrisChatApp| {
                                app.state.remove_pending_attachment(att_id);
                            })
                            .child(icon_el(&icons::CLOSE, 12.0, theme.on_surface_variant)),
                    ),
            );
        }
        composer_outer = composer_outer.child(strip);
    }

    // Composer card (attach + IME-safe auto-growing TextArea + send)
    let send_disabled = state.sending;
    let composer_input = TextArea::new(&app.composer_edit)
        .label("메시지 입력")
        .placeholder("메시지를 입력하세요... (Enter 전송, Shift+Enter 줄바꿈)")
        .plain()
        .width(None)
        .auto_grow(1, 5)
        .on_edit(|app: &mut IrisChatApp| &mut app.composer_edit)
        .on_submit(|app: &mut IrisChatApp, tx| {
            app.send_current_message(tx);
        })
        .build(&theme.kit)
        .key("composer-input");

    let mut send_btn = el()
        .key("composer-send-btn")
        .role("button")
        .label("전송")
        .size(36.0, 36.0)
        .radius(999.0)
        .center()
        .fill(if send_disabled {
            theme.primary.alpha(0.45)
        } else {
            theme.primary
        })
        .child(icon_el(&icons::SEND, 16.0, theme.on_primary));
    if !send_disabled {
        send_btn = send_btn
            .cursor(Cursor::Pointer)
            .hover_fill(theme.primary_container)
            .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                app.send_current_message(tx);
            });
    }

    let composer_card = row()
        .key("composer-card")
        .w_full()
        .items_end()
        .gap(8.0)
        .px(6.0)
        .py(5.0)
        .radius(24.0)
        .fill(theme.surface_container_high)
        .border(1.0, theme.outline_variant.alpha(0.42))
        .child(
            el().key("composer-attach-btn")
                .role("button")
                .label("사진 첨부")
                .size(36.0, 36.0)
                .radius(999.0)
                .center()
                .fill(theme.surface_container_highest)
                .border(1.0, theme.outline_variant.alpha(0.28))
                .cursor(Cursor::Pointer)
                .hover_fill(theme.secondary_container)
                .hover_border(theme.primary.alpha(0.40))
                .on_press(|app: &mut IrisChatApp, tx: &mut Tx| {
                    app.pick_attachments(tx);
                })
                .child(icon_el(&icons::PLUS, 17.0, theme.on_surface_variant)),
        )
        .child(
            el().key("composer-input-wrap")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .py(2.0)
                .child(composer_input),
        )
        .child(send_btn);

    composer_outer = composer_outer.child(composer_card);

    col()
        .key("chat-pane-root")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(theme.surface)
        .child(header)
        .child(timeline_area)
        .child(composer_outer)
}
