use crate::assets::{icon_svg, icons};
use crate::images::RenderImageCache;
use crate::markdown::render_markdown;
use crate::state::ResolvedQuote;
use crate::theme::UiTheme;
use crate::ui::avatar::render_avatar;
use gpui_kit::{
    AnyElement, App, CursorStyle, ElementId, FontStyle, FontWeight, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, RenderImage, SharedString, StatefulInteractiveElement,
    Styled, StyledImage, Window, div, img, prelude::FluentBuilder as _, px,
};
use irischat_core::formatting::{build_long_text_preview, format_time_hm, is_long_message};
use irischat_core::iris::{ChatMessage, ShareCard, MessageContent, PhotoItem};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone)]
pub struct MessageRowCallbacks {
    pub on_reply: Rc<dyn Fn(ChatMessage, &mut Window, &mut App)>,
    pub on_copy: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_open_photo: Rc<dyn Fn(String, &mut Window, &mut App)>,
    pub on_jump_to_quote: Rc<dyn Fn(i64, &mut Window, &mut App)>,
    pub on_open_full_message: Rc<dyn Fn(String, i64, String, &mut Window, &mut App)>,
}

#[allow(clippy::too_many_arguments)]
pub fn render_message_row(
    msg: &ChatMessage,
    display_name: &str,
    avatar_image: Option<&Arc<RenderImage>>,
    resolved_quote: Option<&ResolvedQuote>,
    media_images: &RenderImageCache,
    theme: &UiTheme,
    show_header: bool,
    show_time: bool,
    is_highlighted: bool,
    shake_offset_px: f32,
    callbacks: &MessageRowCallbacks,
) -> AnyElement {
    let group_name: SharedString = format!("msg-row-{}", msg.log_id).into();
    let is_mine = msg.is_mine;
    let is_share_card = matches!(&msg.content, MessageContent::ShareCard(_));
    let is_pure_emoticon = matches!(
        &msg.content,
        MessageContent::Emoticon {
            url: Some(u),
            text: None,
            ..
        } if irischat_core::iris::resolve_emoticon_url(u).is_some()
    ) && resolved_quote.is_none();

    // Avatar slot (fixed 38px width so continuations align cleanly)
    let avatar_slot = div()
        .w(px(38.))
        .flex_shrink_0()
        .pt(px(2.))
        .when(show_header, |this| {
            this.child(render_avatar(38., display_name, avatar_image, theme))
        });

    // Bubble container
    let bubble_fg = if is_mine {
        theme.on_secondary_container
    } else {
        theme.on_surface
    };

    let mut bubble = div().flex().flex_col().gap(px(4.)).min_w_0().max_w(px(540.));

    if is_share_card || is_pure_emoticon {
        bubble = bubble.p_0();
    } else {
        let bubble_bg = if is_mine {
            theme.secondary_container
        } else {
            theme.surface_container_high
        };
        let bubble_border = if is_mine {
            theme.primary.opacity(0.36)
        } else {
            theme.outline_variant.opacity(0.35)
        };
        bubble = bubble
            .bg(bubble_bg)
            .text_color(bubble_fg)
            .border_1()
            .border_color(bubble_border)
            .px(px(13.))
            .py(px(9.));
        if !show_header {
            bubble = bubble.rounded(px(18.));
        } else if is_mine {
            bubble = bubble
                .rounded_tl(px(18.))
                .rounded_tr(px(5.))
                .rounded_bl(px(18.))
                .rounded_br(px(18.));
        } else {
            bubble = bubble
                .rounded_tl(px(5.))
                .rounded_tr(px(18.))
                .rounded_bl(px(18.))
                .rounded_br(px(18.));
        }
    }

    // Optional quoted reply box inside the balloon
    if let Some(quote) = resolved_quote {
        let q_title = quote
            .sender_name
            .as_deref()
            .map(|n| format!("{n}님에게 답장"))
            .unwrap_or_else(|| "답장".to_string());

        let mut qbox = div()
            .id(ElementId::Name(format!("quote-{}", msg.log_id).into()))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(9.))
            .py(px(6.))
            .mb(px(4.))
            .rounded(px(7.))
            .bg(theme.surface.opacity(0.32))
            .border_l_2()
            .border_color(theme.primary)
            .min_w_0();

        if let Some(thumb_url) = &quote.thumb_url {
            let thumb_img = media_images.peek(thumb_url);
            qbox = qbox.child(
                div()
                    .w(px(38.))
                    .h(px(38.))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .flex_shrink_0()
                    .bg(theme.surface_container)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(thumb_img, |this, img_arc| {
                        this.child(
                            img(img_arc.clone())
                                .w(px(38.))
                                .h(px(38.))
                                .object_fit(ObjectFit::Cover),
                        )
                    })
                    .when(thumb_img.is_none(), |this| {
                        this.child(icon_svg(icons::IMAGE, px(16.), theme.on_surface_variant))
                    }),
            );
        }

        let preview_truncated = truncate_two_lines(&quote.preview_text, 76);
        qbox = qbox.child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .text_size(px(theme.tiny_px))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.primary)
                        .truncate()
                        .child(q_title),
                )
                .child(
                    div()
                        .text_size(px(theme.small_px))
                        .text_color(bubble_fg.opacity(0.82))
                        .max_w(px(280.))
                        .child(preview_truncated),
                ),
        );

        if let Some(src_id) = quote.src_log_id {
            let on_jump = callbacks.on_jump_to_quote.clone();
            let hover_bg = theme.primary.opacity(0.18);
            qbox = qbox
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| on_jump(src_id, window, cx));
        }

        bubble = bubble.child(qbox);
    }

    // Message content payload
    match &msg.content {
        MessageContent::Text(text) => {
            if is_long_message(text) {
                let preview = build_long_text_preview(text);
                bubble = bubble.child(render_markdown(
                    format!("msg-prev-{}", msg.log_id),
                    &preview,
                    theme,
                    is_mine,
                    bubble_fg,
                    theme.base_px,
                ));
                bubble = bubble.child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .mt(px(6.))
                        .mb(px(2.))
                        .bg(bubble_fg.opacity(0.14)),
                );
                let char_count = text.chars().count();
                let on_full = callbacks.on_open_full_message.clone();
                let sender_for_dialog = display_name.to_string();
                let created_at = msg.created_at;
                let full_text = text.clone();
                let hover_bg = bubble_fg.opacity(0.09);

                bubble = bubble.child(
                    div()
                        .id(ElementId::Name(format!("more-btn-{}", msg.log_id).into()))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .px(px(4.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(move |_, window, cx| {
                            on_full(
                                sender_for_dialog.clone(),
                                created_at,
                                full_text.clone(),
                                window,
                                cx,
                            );
                        })
                        .child(
                            div()
                                .text_size(px(theme.small_px))
                                .font_weight(FontWeight::BOLD)
                                .text_color(bubble_fg)
                                .child("전체보기"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(theme.tiny_px))
                                        .text_color(bubble_fg.opacity(0.72))
                                        .child(format!("{char_count}자")),
                                )
                                .child(icon_svg(
                                    icons::CHEVRON_RIGHT,
                                    px(14.),
                                    bubble_fg.opacity(0.85),
                                )),
                        ),
                );
            } else {
                bubble = bubble.child(render_markdown(
                    format!("msg-txt-{}", msg.log_id),
                    text,
                    theme,
                    is_mine,
                    bubble_fg,
                    theme.base_px,
                ));
            }
        }
        MessageContent::Deleted => {
            bubble = bubble.child(
                div()
                    .text_size(px(theme.base_px))
                    .italic()
                    .text_color(theme.on_surface_variant)
                    .child("삭제된 메시지입니다"),
            );
        }
        MessageContent::Photo(item) => {
            bubble = bubble.child(render_photo_tile(
                ElementId::Name(format!("photo-{}", msg.log_id).into()),
                item,
                280.0,
                320.0,
                false,
                media_images,
                theme,
                callbacks.on_open_photo.clone(),
            ));
        }
        MessageContent::MultiPhoto(items) => {
            let mut rows_col = div().flex().flex_col().gap(px(6.));
            let visible: Vec<&PhotoItem> = items.iter().take(9).collect();
            for (row_idx, chunk) in visible.chunks(2).enumerate() {
                let mut row = div().flex().flex_row().gap(px(6.));
                for (col_idx, item) in chunk.iter().enumerate() {
                    let tile_id = ElementId::Name(
                        format!("mphoto-{}-{}-{}", msg.log_id, row_idx, col_idx).into(),
                    );
                    row = row.child(render_photo_tile(
                        tile_id,
                        item,
                        148.0,
                        148.0,
                        true,
                        media_images,
                        theme,
                        callbacks.on_open_photo.clone(),
                    ));
                }
                rows_col = rows_col.child(row);
            }
            bubble = bubble.child(rows_col);
            if items.len() > 9 {
                bubble = bubble.child(
                    div()
                        .flex()
                        .justify_end()
                        .text_size(px(theme.chip_px))
                        .text_color(bubble_fg.opacity(0.8))
                        .child(format!("+{}장 더 있음", items.len() - 9)),
                );
            }
        }
        MessageContent::ShareCard(card) => {
            bubble = bubble.child(render_share_card(
                msg.log_id,
                card,
                media_images,
                theme,
                callbacks.on_open_photo.clone(),
            ));
        }
        MessageContent::Emoticon {
            url,
            alt,
            text,
            is_large,
        } => {
            let resolved_url = url
                .as_deref()
                .and_then(irischat_core::iris::resolve_emoticon_url);
            let emo_size = if *is_large { 172. } else { 132. };
            if let Some(u) = resolved_url {
                let emo_img = media_images.peek(&u);
                let mut emo_col = div().flex().flex_col().gap(px(6.));
                if is_pure_emoticon {
                    emo_col = emo_col.items_center();
                } else {
                    emo_col = emo_col.items_start();
                }
                emo_col = emo_col.child(
                    div()
                        .w(px(emo_size))
                        .h(px(emo_size))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(emo_img, |this, arc| {
                            this.child(
                                img(arc.clone())
                                    .id(ElementId::Name(format!("emo-img-{}", msg.log_id).into()))
                                    .w(px(emo_size))
                                    .h(px(emo_size))
                                    .object_fit(ObjectFit::Contain),
                            )
                        })
                        .when(emo_img.is_none(), |this| {
                            this.rounded(px(14.))
                                .bg(theme.surface_container_high.opacity(0.6))
                                .child(
                                    div()
                                        .text_size(px(28.))
                                        .text_color(theme.on_surface_variant)
                                        .child("😊"),
                                )
                        }),
                );
                if let Some(companion) = text.as_deref().filter(|s| !s.trim().is_empty()) {
                    emo_col = emo_col.child(render_markdown(
                        format!("msg-emo-txt-{}", msg.log_id),
                        companion,
                        theme,
                        is_mine,
                        bubble_fg,
                        theme.base_px,
                    ));
                }
                bubble = bubble.child(emo_col);
            } else {
                bubble = bubble.child(
                    div()
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(12.))
                        .bg(theme.primary.opacity(0.14))
                        .border_1()
                        .border_color(theme.primary.opacity(0.30))
                        .text_size(px(theme.small_px))
                        .text_color(bubble_fg)
                        .child(format!("😊 {alt}")),
                );
                if let Some(companion) = text.as_deref().filter(|s| !s.trim().is_empty()) {
                    bubble = bubble.child(render_markdown(
                        format!("msg-emo-txt-{}", msg.log_id),
                        companion,
                        theme,
                        is_mine,
                        bubble_fg,
                        theme.base_px,
                    ));
                }
            }
        }
        MessageContent::Other { label, text } => {
            bubble = bubble.child(
                div()
                    .text_size(px(theme.tiny_px))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if is_mine {
                        theme.on_secondary_container
                    } else {
                        theme.primary
                    })
                    .child(format!("[{label}]")),
            );
            if !text.is_empty() {
                bubble = bubble.child(render_markdown(
                    format!("msg-other-{}", msg.log_id),
                    text,
                    theme,
                    is_mine,
                    bubble_fg,
                    theme.base_px,
                ));
            }
        }
        MessageContent::System(_) => {}
    }

    // Apply horizontal shake transform via margin offset when targeted by quote/search jump
    let bubble_wrapper = if shake_offset_px.abs() > 0.1 {
        div()
            .flex_shrink_1()
            .min_w_0()
            .ml(px(shake_offset_px))
            .child(bubble)
    } else {
        div().flex_shrink_1().min_w_0().child(bubble)
    };

    // Timestamp + zero-shift hover action buttons
    let time_el = div()
        .text_size(px(theme.chip_px))
        .text_color(theme.on_surface_variant.opacity(0.85))
        .mb(px(2.))
        .flex_shrink_0()
        .when(show_time, |this| this.child(format_time_hm(msg.created_at)));

    let action_bg = theme.surface_container_highest.opacity(0.88);
    let action_border = theme.outline_variant.opacity(0.30);
    let action_hover_bg = theme.secondary_container;
    let action_hover_fg = theme.on_secondary_container;

    let reply_cb = callbacks.on_reply.clone();
    let reply_msg = msg.clone();
    let reply_btn = div()
        .id(ElementId::Name(format!("act-reply-{}", msg.log_id).into()))
        .w(px(24.))
        .h(px(24.))
        .rounded(px(999.))
        .flex()
        .items_center()
        .justify_center()
        .bg(action_bg)
        .border_1()
        .border_color(action_border)
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(action_hover_bg).text_color(action_hover_fg))
        .on_click(move |_, window, cx| reply_cb(reply_msg.clone(), window, cx))
        .child(icon_svg(icons::REPLY, px(13.), theme.on_surface_variant));

    let mut actions_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.))
        .mb(px(1.))
        .flex_shrink_0()
        .opacity(0.0)
        .group_hover(group_name.clone(), |s| s.opacity(1.0))
        .child(reply_btn);

    if let Some(copy_text) = msg.copyable_text() {
        let copy_cb = callbacks.on_copy.clone();
        let copy_btn = div()
            .id(ElementId::Name(format!("act-copy-{}", msg.log_id).into()))
            .w(px(24.))
            .h(px(24.))
            .rounded(px(999.))
            .flex()
            .items_center()
            .justify_center()
            .bg(action_bg)
            .border_1()
            .border_color(action_border)
            .cursor(CursorStyle::PointingHand)
            .hover(move |s| s.bg(action_hover_bg).text_color(action_hover_fg))
            .on_click(move |_, window, cx| copy_cb(copy_text.clone(), window, cx))
            .child(icon_svg(icons::COPY, px(13.), theme.on_surface_variant));
        actions_bar = actions_bar.child(copy_btn);
    }

    let bubble_and_meta = if is_mine {
        div()
            .flex()
            .flex_row()
            .items_end()
            .justify_end()
            .gap(px(6.))
            .w_full()
            .min_w_0()
            .child(actions_bar)
            .child(time_el)
            .child(bubble_wrapper)
    } else {
        div()
            .flex()
            .flex_row()
            .items_end()
            .justify_start()
            .gap(px(6.))
            .w_full()
            .min_w_0()
            .child(bubble_wrapper)
            .child(time_el)
            .child(actions_bar)
    };

    let mut content_col = div().flex().flex_col().gap(px(2.)).flex_1().min_w_0();
    if show_header {
        content_col = content_col.child(
            div()
                .flex()
                .flex_row()
                .when(is_mine, |this| this.justify_end())
                .text_size(px(theme.small_px))
                .font_weight(FontWeight::BOLD)
                .text_color(if is_mine {
                    theme.primary
                } else {
                    theme.on_surface_variant
                })
                .mb(px(2.))
                .child(display_name.to_string()),
        );
    }
    content_col = content_col.child(bubble_and_meta);

    let mut row = div()
        .id(ElementId::Name(format!("mrow-{}", msg.log_id).into()))
        .group(group_name)
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.))
        .w_full()
        .min_w_0()
        .px(px(4.))
        .rounded(px(14.))
        .when(show_header, |this| this.pt(px(6.)).pb(px(1.)))
        .when(!show_header, |this| this.py(px(1.)))
        .when(is_highlighted, |this| this.bg(theme.primary.opacity(0.18)));

    if is_mine {
        row = row.child(content_col).child(avatar_slot);
    } else {
        row = row.child(avatar_slot).child(content_col);
    }

    row.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_photo_tile(
    id: ElementId,
    item: &PhotoItem,
    max_w: f32,
    max_h: f32,
    square_cover: bool,
    media_images: &RenderImageCache,
    theme: &UiTheme,
    on_open_photo: Rc<dyn Fn(String, &mut Window, &mut App)>,
) -> AnyElement {
    let display_url = item.thumb_url.as_deref().unwrap_or(&item.url);
    let cached_img = media_images
        .peek(display_url)
        .or_else(|| media_images.peek(&item.url));

    let (w, h) = if square_cover {
        (max_w, max_h)
    } else if let (Some(rw), Some(rh)) = (item.width, item.height)
        && rw > 0
        && rh > 0
    {
        let scale = (max_w / rw as f32).min(max_h / rh as f32).min(1.0);
        (
            (rw as f32 * scale).clamp(96.0, max_w),
            (rh as f32 * scale).clamp(76.0, max_h),
        )
    } else {
        (220.0_f32.min(max_w), 165.0_f32.min(max_h))
    };

    let full_url = item.url.clone();
    div()
        .id(id)
        .w(px(w))
        .h(px(h))
        .rounded(px(12.))
        .overflow_hidden()
        .bg(theme.surface_container)
        .flex()
        .items_center()
        .justify_center()
        .cursor(CursorStyle::PointingHand)
        .on_click(move |_, window, cx| on_open_photo(full_url.clone(), window, cx))
        .when_some(cached_img, |this, arc| {
            this.child(
                img(arc.clone())
                    .w(px(w))
                    .h(px(h))
                    .rounded(px(12.))
                    .object_fit(if square_cover {
                        ObjectFit::Cover
                    } else {
                        ObjectFit::Contain
                    }),
            )
        })
        .when(cached_img.is_none(), |this| {
            this.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(icon_svg(icons::IMAGE, px(24.), theme.on_surface_variant))
                    .child(
                        div()
                            .text_size(px(theme.tiny_px))
                            .text_color(theme.on_surface_variant)
                            .child("사진 불러오는 중..."),
                    ),
            )
        })
        .into_any_element()
}

fn render_share_card(
    log_id: i64,
    card: &ShareCard,
    media_images: &RenderImageCache,
    theme: &UiTheme,
    on_open_photo: Rc<dyn Fn(String, &mut Window, &mut App)>,
) -> AnyElement {
    let mut container = div()
        .flex()
        .flex_col()
        .w(px(292.))
        .max_w(px(300.))
        .rounded(px(16.))
        .overflow_hidden()
        .bg(theme.surface_container_high)
        .text_color(theme.on_surface)
        .border_1()
        .border_color(theme.outline_variant.opacity(0.42));

    // 1. Optional Header (e.g. `# 미국 환율`)
    if let Some(header_text) = &card.header_title {
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .px(px(13.))
            .py(px(9.))
            .bg(theme.surface_container_highest)
            .border_b_1()
            .border_color(theme.outline_variant.opacity(0.30));
        if card.is_sharp {
            header = header.child(
                div()
                    .text_size(px(theme.title_px))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(theme.primary)
                    .child("#"),
            );
        }
        header = header.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(theme.base_px))
                .font_weight(FontWeight::EXTRA_BOLD)
                .text_color(theme.on_surface)
                .child(header_text.clone()),
        );
        container = container.child(header);
    }

    // 2. Optional Hero Banner Image (THL)
    if let Some(img_url) = &card.image_url {
        let target_w = 290.0_f32;
        let target_h = match (card.image_width, card.image_height) {
            (Some(rw), Some(rh)) if rw > 0 && rh > 0 => {
                (target_w * rh as f32 / rw as f32).round().clamp(115.0, 210.0)
            }
            _ => 145.0,
        };
        let hero_img = media_images.peek(img_url);
        let url_clone = img_url.clone();
        container = container.child(
            div()
                .id(ElementId::Name(format!("share-hero-{log_id}").into()))
                .w_full()
                .h(px(target_h))
                .bg(theme.surface_container)
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::PointingHand)
                .on_click(move |_, window, cx| on_open_photo(url_clone.clone(), window, cx))
                .when_some(hero_img, |this, arc| {
                    this.child(
                        img(arc.clone())
                            .w_full()
                            .h(px(target_h))
                            .object_fit(ObjectFit::Cover),
                    )
                })
                .when(hero_img.is_none(), |this| {
                    this.child(icon_svg(icons::IMAGE, px(24.), theme.on_surface_variant))
                }),
        );
    }

    // 3. Optional Item Header / Profile Block (IMT: left title+subtitle, right 50px circular thumb)
    if let Some(imt) = &card.item_header {
        let mut text_col = div().flex().flex_col().gap(px(2.)).flex_1().min_w_0().child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::EXTRA_BOLD)
                .text_color(theme.on_surface)
                .truncate()
                .child(imt.title.clone()),
        );
        if let Some(desc) = &imt.description {
            text_col = text_col.child(
                div()
                    .text_size(px(theme.small_px))
                    .text_color(theme.on_surface_variant)
                    .truncate()
                    .child(desc.clone()),
            );
        }

        let mut imt_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme.outline_variant.opacity(0.28))
            .child(text_col);

        if let Some(thumb_url) = &imt.thumb_url {
            let av_img = media_images.peek(thumb_url);
            imt_row = imt_row.child(render_avatar(50., &imt.title, av_img, theme));
        }

        container = container.child(imt_row);
    }

    // 4. Body (TI title/description + ITL smart stacked vs 2-col KV list up to 8)
    let has_body = card.title.is_some()
        || card.description.is_some()
        || !card.items.is_empty()
        || (card.header_title.is_none()
            && card.item_header.is_none()
            && !card.fallback_text.is_empty());

    if has_body {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(14.))
            .pt(px(11.))
            .pb(px(10.))
            .min_w_0();

        if let Some(title) = &card.title {
            let duplicate = card.header_title.as_deref() == Some(title.as_str())
                && card.description.is_none();
            if !duplicate {
                body = body.child(
                    div()
                        .text_size(px(theme.title_px))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.on_surface)
                        .child(title.clone()),
                );
            }
        } else if card.header_title.is_none()
            && card.item_header.is_none()
            && !card.fallback_text.is_empty()
        {
            body = body.child(
                div()
                    .text_size(px(theme.title_px))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.on_surface)
                    .child(card.fallback_text.clone()),
            );
        }

        if let Some(desc) = &card.description {
            body = body.child(
                div()
                    .text_size(px(theme.small_px))
                    .text_color(theme.on_surface_variant)
                    .child(desc.clone()),
            );
        }

        if !card.items.is_empty() {
            let is_stacked_list = card.items.iter().any(|it| it.title.chars().count() > 12);
            if is_stacked_list {
                let mut list_box = div().flex().flex_col().gap(px(8.)).py(px(2.));
                for item in card.items.iter().take(8) {
                    let mut col = div().flex().flex_col().gap(px(2.)).min_w_0().child(
                        div()
                            .text_size(px(theme.small_px))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.on_surface)
                            .child(truncate_two_lines(&item.title, 72)),
                    );
                    if let Some(val) = &item.description {
                        col = col.child(
                            div()
                                .text_size(px(theme.small_px))
                                .text_color(theme.on_surface_variant)
                                .truncate()
                                .child(val.clone()),
                        );
                    }
                    list_box = list_box.child(col);
                }
                body = body.child(list_box);
            } else {
                let mut kv_col = div().flex().flex_col().gap(px(6.)).py(px(2.));
                for item in card.items.iter().take(8) {
                    let mut row = div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(14.))
                        .min_w_0()
                        .child(
                            div()
                                .w(px(86.))
                                .flex_shrink_0()
                                .truncate()
                                .text_size(px(theme.small_px))
                                .text_color(theme.on_surface_variant)
                                .child(item.title.clone()),
                        );
                    if let Some(val) = &item.description {
                        row = row.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme.small_px))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.on_surface)
                                .child(val.clone()),
                        );
                    }
                    kv_col = kv_col.child(row);
                }
                body = body.child(kv_col);
            }
        }

        container = container.child(body);
    }

    // 5. Action Buttons (up to 2; horizontal when buttons_horizontal && len > 1, else vertical)
    if !card.buttons.is_empty() {
        let horizontal = card.buttons_horizontal && card.buttons.len() > 1;
        let mut btn_box = div()
            .flex()
            .gap(px(6.))
            .px(px(12.))
            .pt(px(2.))
            .pb(px(10.));
        btn_box = if horizontal {
            btn_box.flex_row()
        } else {
            btn_box.flex_col()
        };

        for (idx, sb) in card.buttons.iter().take(2).enumerate() {
            let hover_bg = theme.secondary_container;
            let hover_fg = theme.on_secondary_container;
            let hover_border = theme.primary.opacity(0.45);

            let mut btn = div()
                .id(ElementId::Name(format!("share-btn-{log_id}-{idx}").into()))
                .flex()
                .items_center()
                .justify_center()
                .px(px(12.))
                .py(px(7.))
                .min_h(px(32.))
                .rounded(px(10.))
                .bg(theme.surface_container_highest)
                .border_1()
                .border_color(theme.outline_variant.opacity(0.35))
                .text_size(px(theme.small_px))
                .font_weight(FontWeight::SEMIBOLD)
                .when(horizontal, |this| this.flex_1())
                .child(sb.label.clone());

            if let Some(url) = &sb.url {
                let target_url = url.clone();
                btn = btn
                    .text_color(theme.on_surface)
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| {
                        s.bg(hover_bg)
                            .text_color(hover_fg)
                            .border_color(hover_border)
                    })
                    .on_click(move |_, _, cx| cx.open_url(&target_url));
            } else {
                btn = btn.text_color(theme.on_surface_variant.opacity(0.6));
            }

            btn_box = btn_box.child(btn);
        }

        container = container.child(btn_box);
    }

    // 6. Optional Source Footer Bar (18px icon + source name)
    if card.source_name.is_some() || card.source_icon_url.is_some() {
        let mut footer = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.))
            .px(px(14.))
            .pt(px(7.))
            .pb(px(9.))
            .border_t_1()
            .border_color(theme.outline_variant.opacity(0.22));
        if let Some(icon_url) = &card.source_icon_url {
            let icon_img = media_images.peek(icon_url);
            footer = footer.child(render_avatar(
                18.,
                card.source_name.as_deref().unwrap_or("K"),
                icon_img,
                theme,
            ));
        }
        if let Some(src_name) = &card.source_name {
            footer = footer.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(theme.tiny_px))
                    .text_color(theme.on_surface_variant)
                    .child(src_name.clone()),
            );
        }
        container = container.child(footer);
    }

    container.into_any_element()
}

fn truncate_two_lines(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    for (lines, line) in s.lines().enumerate() {
        if lines >= 2 {
            out.push('…');
            return out;
        }
        if lines > 0 {
            out.push('\n');
        }
        for ch in line.chars() {
            if count >= max_chars {
                out.push('…');
                return out;
            }
            out.push(ch);
            count += 1;
        }
    }
    out
}

#[allow(dead_code)]
fn _keep_font_style_import(_: FontStyle) {}
