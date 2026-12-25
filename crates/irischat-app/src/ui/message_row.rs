use crate::assets::{icon_el, icons};
use crate::images::RuneImageCache;
use crate::markdown::render_markdown;
use crate::state::ResolvedQuote;
use crate::theme::UiTheme;
use crate::ui::app::IrisChatApp;
use crate::ui::avatar::render_avatar;
use irischat_core::formatting::{build_long_text_preview, format_time_hm, is_long_message};
use irischat_core::iris::{ChatMessage, MessageContent, PhotoItem, ShareCard, resolve_emoticon_url};
use rune::{Cursor, El, Image, SurfaceFit, Tx, col, el, row, text};

#[allow(clippy::too_many_arguments)]
pub fn render_message_row(
    msg: &ChatMessage,
    display_name: &str,
    avatar_image: Option<&Image>,
    resolved_quote: Option<&ResolvedQuote>,
    media_images: &RuneImageCache,
    theme: &UiTheme,
    show_header: bool,
    show_time: bool,
    is_highlighted: bool,
    shake_offset_px: f32,
) -> El {
    let is_mine = msg.is_mine;
    let is_share_card = matches!(&msg.content, MessageContent::ShareCard(_));
    let is_pure_emoticon = matches!(
        &msg.content,
        MessageContent::Emoticon {
            url: Some(u),
            text: None,
            ..
        } if resolve_emoticon_url(u).is_some()
    ) && resolved_quote.is_none();

    let is_pure_photo = matches!(
        &msg.content,
        MessageContent::Photo(_) | MessageContent::MultiPhoto(_)
    ) && resolved_quote.is_none();

    // Avatar slot (fixed 38px width so continuations align cleanly)
    let mut avatar_slot = el().w(38.0).pt(2.0);
    if show_header {
        avatar_slot = avatar_slot.child(render_avatar(38.0, display_name, avatar_image, theme));
    }

    let bubble_fg = if is_mine {
        theme.on_secondary_container
    } else {
        theme.on_surface
    };

    let mut bubble = col().gap(4.0).shrink().min_w(0.0).max_w(540.0);

    if !(is_share_card || is_pure_emoticon || is_pure_photo) {
        let bubble_bg = if is_mine {
            theme.secondary_container
        } else {
            theme.surface_container_high
        };
        let bubble_border = if is_mine {
            theme.primary.alpha(0.36)
        } else {
            theme.outline_variant.alpha(0.35)
        };
        bubble = bubble
            .fill(bubble_bg)
            .border(1.0, bubble_border)
            .px(13.0)
            .py(9.0);
        if !show_header {
            bubble = bubble.radius(18.0);
        } else if is_mine {
            bubble = bubble.corners([18.0, 5.0, 18.0, 18.0]);
        } else {
            bubble = bubble.corners([5.0, 18.0, 18.0, 18.0]);
        }
    }

    // Optional quoted reply box inside the balloon
    if let Some(quote) = resolved_quote {
        let q_title = quote
            .sender_name
            .as_deref()
            .map(|n| format!("{n}님에게 답장"))
            .unwrap_or_else(|| "답장".to_string());

        let mut qbox = row()
            .key(format!("quote-{}", msg.log_id))
            .items_center()
            .gap(8.0)
            .px(9.0)
            .py(6.0)
            .mb(4.0)
            .radius(7.0)
            .fill(theme.surface.alpha(0.32))
            .border_sides([0.0, 0.0, 0.0, 2.5], theme.primary)
            .min_w(0.0);

        if let Some(thumb_url) = &quote.thumb_url {
            let mut thumb_box = el()
                .size(38.0, 38.0)
                .radius(6.0)
                .clip_rounded(6.0)
                .center()
                .fill(theme.surface_container);
            if let Some(img) = media_images.peek(thumb_url) {
                thumb_box = thumb_box.pixels_fit(img.pixels(), SurfaceFit::Fill);
            } else {
                thumb_box = thumb_box.child(icon_el(&icons::IMAGE, 16.0, theme.on_surface_variant));
            }
            qbox = qbox.child(thumb_box);
        }

        let preview_truncated: String = if quote.preview_text.chars().count() > 80 {
            let mut s: String = quote.preview_text.chars().take(80).collect();
            s.push('…');
            s
        } else {
            quote.preview_text.clone()
        };

        qbox = qbox.child(
            col()
                .gap(2.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(
                    text(q_title)
                        .font(theme.style(theme.tiny_px, 700.0))
                        .color(theme.primary)
                        .truncate(),
                )
                .child(
                    text(preview_truncated)
                        .font(theme.small_style())
                        .color(bubble_fg.alpha(0.82))
                        .max_w(280.0)
                        .truncate(),
                ),
        );

        if let Some(src_id) = quote.src_log_id {
            qbox = qbox
                .cursor(Cursor::Pointer)
                .hover_fill(theme.primary.alpha(0.18))
                .on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
                    app.jump_to_message(src_id, tx);
                });
        }

        bubble = bubble.child(qbox);
    }

    // Message content payload
    match &msg.content {
        MessageContent::Text(body_text) => {
            if is_long_message(body_text) {
                let preview = build_long_text_preview(body_text);
                bubble = bubble.child(render_markdown(
                    format!("msg-prev-{}", msg.log_id),
                    &preview,
                    theme,
                    is_mine,
                    bubble_fg,
                    theme.base_px,
                ));
                bubble = bubble.child(
                    el().w_full()
                        .h(1.0)
                        .mt(6.0)
                        .mb(2.0)
                        .fill(bubble_fg.alpha(0.14)),
                );
                let char_count = body_text.chars().count();
                let sender_for_dialog = display_name.to_string();
                let created_at = msg.created_at;
                let full_text = body_text.clone();

                bubble = bubble.child(
                    row()
                        .key(format!("more-btn-{}", msg.log_id))
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(8.0)
                        .px(4.0)
                        .py(4.0)
                        .radius(8.0)
                        .cursor(Cursor::Pointer)
                        .hover_fill(bubble_fg.alpha(0.09))
                        .on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
                            app.open_full_message(
                                sender_for_dialog.clone(),
                                created_at,
                                full_text.clone(),
                                tx,
                            );
                        })
                        .child(
                            text("전체보기")
                                .font(theme.style(theme.small_px, 700.0))
                                .color(bubble_fg),
                        )
                        .child(
                            row()
                                .items_center()
                                .gap(4.0)
                                .child(
                                    text(format!("{char_count}자"))
                                        .font(theme.tiny_style())
                                        .color(bubble_fg.alpha(0.68)),
                                )
                                .child(icon_el(&icons::CHEVRON_RIGHT, 14.0, bubble_fg.alpha(0.75))),
                        ),
                );
            } else {
                bubble = bubble.child(render_markdown(
                    format!("msg-txt-{}", msg.log_id),
                    body_text,
                    theme,
                    is_mine,
                    bubble_fg,
                    theme.base_px,
                ));
            }
        }
        MessageContent::Deleted => {
            bubble = bubble.child(
                text("삭제된 메시지입니다")
                    .font(theme.style(theme.small_px, 400.0).italic())
                    .color(bubble_fg.alpha(0.65)),
            );
        }
        MessageContent::Photo(item) => {
            bubble = bubble.child(render_photo_tile(
                format!("photo-{}", msg.log_id),
                item,
                320.0,
                300.0,
                false,
                media_images,
                theme,
            ));
        }
        MessageContent::MultiPhoto(items) => {
            let count = items.len().min(9);
            let cols: usize = if count <= 2 { 2 } else { 3 };
            let tile_side: f32 = if cols == 2 { 134.0 } else { 96.0 };

            let mut rows_col = col().gap(4.0);
            for (ri, chunk) in items[..count].chunks(cols).enumerate() {
                let mut grid_row = row().gap(4.0);
                for (ci, item) in chunk.iter().enumerate() {
                    grid_row = grid_row.child(render_photo_tile(
                        format!("mphoto-{}-{ri}-{ci}", msg.log_id),
                        item,
                        tile_side,
                        tile_side,
                        true,
                        media_images,
                        theme,
                    ));
                }
                rows_col = rows_col.child(grid_row);
            }
            bubble = bubble.child(rows_col);
            if items.len() > 9 {
                bubble = bubble.child(
                    row().w_full().justify_end().child(
                        text(format!("+{}장 더 있음", items.len() - 9))
                            .font(theme.style(theme.chip_px, 500.0))
                            .color(bubble_fg.alpha(0.8)),
                    ),
                );
            }
        }
        MessageContent::ShareCard(card) => {
            bubble = bubble.child(render_share_card(msg.log_id, card, media_images, theme));
        }
        MessageContent::Emoticon {
            url,
            alt,
            text: companion_text,
            is_large,
        } => {
            let resolved_url = url.as_deref().and_then(resolve_emoticon_url);
            let emo_size = if *is_large { 172.0 } else { 132.0 };
            if let Some(u) = resolved_url {
                let emo_img = media_images.peek(&u);
                let mut emo_col = col().gap(6.0);
                emo_col = if is_pure_emoticon {
                    emo_col.items_center()
                } else {
                    emo_col.items_start()
                };

                let emo_box = if let Some(img) = emo_img {
                    el().key(format!("emo-img-{}", msg.log_id))
                        .size(emo_size, emo_size)
                        .pixels_fit(img.pixels(), SurfaceFit::Fit)
                } else {
                    el().key(format!("emo-ph-{}", msg.log_id))
                        .size(emo_size, emo_size)
                        .radius(14.0)
                        .center()
                        .fill(theme.surface_container_high.alpha(0.6))
                        .child(
                            text("😊")
                                .font(theme.style(28.0, 400.0))
                                .color(theme.on_surface_variant),
                        )
                };
                emo_col = emo_col.child(emo_box);

                if let Some(companion) = companion_text.as_deref().filter(|s| !s.trim().is_empty())
                {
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
                    el().px(10.0)
                        .py(6.0)
                        .radius(12.0)
                        .fill(theme.primary.alpha(0.14))
                        .border(1.0, theme.primary.alpha(0.30))
                        .child(
                            text(format!("😊 {alt}"))
                                .font(theme.small_style())
                                .color(bubble_fg),
                        ),
                );
                if let Some(companion) = companion_text.as_deref().filter(|s| !s.trim().is_empty())
                {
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
        MessageContent::Other { label, text: body } => {
            bubble = bubble.child(
                text(format!("[{label}]"))
                    .font(theme.style(theme.tiny_px, 700.0))
                    .color(if is_mine {
                        theme.on_secondary_container
                    } else {
                        theme.primary
                    }),
            );
            if !body.is_empty() {
                bubble = bubble.child(render_markdown(
                    format!("msg-other-{}", msg.log_id),
                    body,
                    theme,
                    is_mine,
                    bubble_fg,
                    theme.base_px,
                ));
            }
        }
        MessageContent::System(_) => {}
    }

    let mut bubble_wrapper = col()
        .key(format!("bubble-{}", msg.log_id))
        .shrink()
        .min_w(0.0)
        .max_w(540.0)
        .child(bubble);
    if shake_offset_px.abs() > 0.1 {
        bubble_wrapper = bubble_wrapper.ml(shake_offset_px);
    }

    // Timestamp
    let mut time_el = el().mb(2.0);
    if show_time {
        time_el = time_el.child(
            text(format_time_hm(msg.created_at))
                .font(theme.style(theme.chip_px, 400.0))
                .color(theme.on_surface_variant.alpha(0.85)),
        );
    }

    // Zero-rebuild hover action buttons (`[답장] [복사]`)
    let action_bg = theme.surface_container_highest.alpha(0.88);
    let action_border = theme.outline_variant.alpha(0.30);
    let action_hover_bg = theme.secondary_container;

    let reply_msg = msg.clone();
    let reply_btn = el()
        .key(format!("act-reply-{}", msg.log_id))
        .role("button")
        .label("답장")
        .size(24.0, 24.0)
        .radius(999.0)
        .center()
        .fill(action_bg)
        .border(1.0, action_border)
        .cursor(Cursor::Pointer)
        .hover_fill(action_hover_bg)
        .on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
            app.start_reply(reply_msg.clone(), tx);
        })
        .child(icon_el(&icons::REPLY, 13.0, theme.on_surface_variant));

    let mut actions_bar = row()
        .items_center()
        .gap(3.0)
        .mb(1.0)
        .group_opacity(0.0, 1.0)
        .child(reply_btn);

    if let Some(copy_text) = msg.copyable_text() {
        let copy_btn = el()
            .key(format!("act-copy-{}", msg.log_id))
            .role("button")
            .label("복사")
            .size(24.0, 24.0)
            .radius(999.0)
            .center()
            .fill(action_bg)
            .border(1.0, action_border)
            .cursor(Cursor::Pointer)
            .hover_fill(action_hover_bg)
            .on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
                tx.copy(copy_text.clone());
                app.show_toast("메시지를 복사했습니다", tx);
            })
            .child(icon_el(&icons::COPY, 13.0, theme.on_surface_variant));
        actions_bar = actions_bar.child(copy_btn);
    }

    let bubble_and_meta = if is_mine {
        row()
            .w_full()
            .min_w(0.0)
            .items_end()
            .justify_end()
            .gap(6.0)
            .child(actions_bar)
            .child(time_el)
            .child(bubble_wrapper)
    } else {
        row()
            .w_full()
            .min_w(0.0)
            .items_end()
            .justify_start()
            .gap(6.0)
            .child(bubble_wrapper)
            .child(time_el)
            .child(actions_bar)
    };

    let mut content_col = col().grow(1.0).shrink().min_w(0.0).gap(2.0);
    if show_header {
        let mut hdr = row().w_full().mb(2.0);
        if is_mine {
            hdr = hdr.justify_end();
        }
        hdr = hdr.child(
            text(display_name.to_string())
                .font(theme.style(theme.small_px, 700.0))
                .color(if is_mine {
                    theme.primary
                } else {
                    theme.on_surface_variant
                }),
        );
        content_col = content_col.child(hdr);
    }
    content_col = content_col.child(bubble_and_meta);

    let mut outer = row()
        .key(format!("msg-row-{}", msg.log_id))
        .hover_group()
        .w_full()
        .min_w(0.0)
        .items_start()
        .gap(10.0)
        .px(4.0)
        .radius(14.0);
    if show_header {
        outer = outer.pt(6.0).pb(1.0);
    } else {
        outer = outer.py(1.0);
    }
    if is_highlighted {
        outer = outer.fill(theme.primary.alpha(0.18));
    }

    if is_mine {
        outer.child(content_col).child(avatar_slot)
    } else {
        outer.child(avatar_slot).child(content_col)
    }
}

fn render_photo_tile(
    key: String,
    item: &PhotoItem,
    max_w: f32,
    max_h: f32,
    square_cover: bool,
    media_images: &RuneImageCache,
    theme: &UiTheme,
) -> El {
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
    let mut tile = el()
        .key(key)
        .size(w, h)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(theme.surface_container)
        .center()
        .cursor(Cursor::Pointer)
        .on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
            app.open_photo_lightbox(full_url.clone(), tx);
        });

    if let Some(img) = cached_img {
        tile = tile.pixels_fit(
            img.pixels(),
            if square_cover {
                SurfaceFit::Fill
            } else {
                SurfaceFit::Fit
            },
        );
    } else {
        tile = tile.child(
            col()
                .items_center()
                .gap(4.0)
                .child(icon_el(&icons::IMAGE, 24.0, theme.on_surface_variant))
                .child(
                    text("사진 불러오는 중...")
                        .font(theme.tiny_style())
                        .color(theme.on_surface_variant),
                ),
        );
    }
    tile
}

fn render_share_card(
    log_id: i64,
    card: &ShareCard,
    media_images: &RuneImageCache,
    theme: &UiTheme,
) -> El {
    let mut container = col()
        .key(format!("share-card-{log_id}"))
        .w(292.0)
        .max_w(300.0)
        .radius(16.0)
        .clip_rounded(16.0)
        .fill(theme.surface_container_high)
        .border(1.0, theme.outline_variant.alpha(0.42));

    // 1. Optional Header
    if let Some(header_text) = &card.header_title {
        let mut header = row()
            .w_full()
            .items_center()
            .gap(6.0)
            .px(13.0)
            .py(9.0)
            .fill(theme.surface_container_highest)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.outline_variant.alpha(0.30));
        if card.is_sharp {
            header = header.child(
                text("#")
                    .font(theme.style(theme.title_px, 800.0))
                    .color(theme.primary),
            );
        }
        header = header.child(
            text(header_text.clone())
                .font(theme.style(theme.base_px, 800.0))
                .color(theme.on_surface)
                .grow(1.0)
                .truncate(),
        );
        container = container.child(header);
    }

    // 2. Optional Hero Banner Image
    if let Some(img_url) = &card.image_url {
        let target_w = 290.0_f32;
        let target_h = match (card.image_width, card.image_height) {
            (Some(rw), Some(rh)) if rw > 0 && rh > 0 => {
                (target_w * rh as f32 / rw as f32).round().clamp(115.0, 210.0)
            }
            _ => 145.0,
        };
        let url_clone = img_url.clone();
        let mut hero = el()
            .key(format!("share-hero-{log_id}"))
            .w_full()
            .h(target_h)
            .fill(theme.surface_container)
            .center()
            .cursor(Cursor::Pointer)
            .on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
                app.open_photo_lightbox(url_clone.clone(), tx);
            });
        if let Some(img) = media_images.peek(img_url) {
            hero = hero.pixels_fit(img.pixels(), SurfaceFit::Fill);
        } else {
            hero = hero.child(icon_el(&icons::IMAGE, 24.0, theme.on_surface_variant));
        }
        container = container.child(hero);
    }

    // 3. Optional Item Header (IMT)
    if let Some(imt) = &card.item_header {
        let mut text_col = col().gap(2.0).grow(1.0).shrink().min_w(0.0).child(
            text(imt.title.clone())
                .font(theme.style(16.0, 800.0))
                .color(theme.on_surface)
                .truncate(),
        );
        if let Some(desc) = &imt.description {
            text_col = text_col.child(
                text(desc.clone())
                    .font(theme.small_style())
                    .color(theme.on_surface_variant)
                    .truncate(),
            );
        }
        let mut imt_row = row()
            .w_full()
            .items_center()
            .gap(12.0)
            .px(14.0)
            .py(12.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.outline_variant.alpha(0.28))
            .child(text_col);
        if let Some(thumb_url) = &imt.thumb_url {
            let av_img = media_images.peek(thumb_url);
            imt_row = imt_row.child(render_avatar(50.0, &imt.title, av_img, theme));
        }
        container = container.child(imt_row);
    }

    // 4. Body
    let has_body = card.title.is_some()
        || card.description.is_some()
        || !card.items.is_empty()
        || (card.header_title.is_none()
            && card.item_header.is_none()
            && !card.fallback_text.is_empty());

    if has_body {
        let mut body = col()
            .w_full()
            .gap(6.0)
            .px(14.0)
            .pt(11.0)
            .pb(10.0)
            .min_w(0.0);

        if let Some(title) = &card.title {
            let duplicate = card.header_title.as_deref() == Some(title.as_str())
                && card.description.is_none();
            if !duplicate {
                body = body.child(
                    text(title.clone())
                        .font(theme.title_style())
                        .color(theme.on_surface)
                        .w_full()
                        .wrap(),
                );
            }
        } else if card.header_title.is_none()
            && card.item_header.is_none()
            && !card.fallback_text.is_empty()
        {
            body = body.child(
                text(card.fallback_text.clone())
                    .font(theme.title_style())
                    .color(theme.on_surface)
                    .w_full()
                    .wrap(),
            );
        }

        if let Some(desc) = &card.description {
            body = body.child(
                text(desc.clone())
                    .font(theme.small_style())
                    .color(theme.on_surface_variant)
                    .w_full()
                    .wrap(),
            );
        }

        if !card.items.is_empty() {
            let is_stacked_list = card.items.iter().any(|it| it.title.chars().count() > 12);
            if is_stacked_list {
                let mut list_box = col().w_full().gap(8.0).py(2.0);
                for item in card.items.iter().take(8) {
                    let mut c = col().w_full().gap(2.0).min_w(0.0).child(
                        text(truncate_two_lines(&item.title, 72))
                            .font(theme.style(theme.small_px, 600.0))
                            .color(theme.on_surface)
                            .w_full()
                            .wrap(),
                    );
                    if let Some(val) = &item.description {
                        c = c.child(
                            text(val.clone())
                                .font(theme.small_style())
                                .color(theme.on_surface_variant)
                                .truncate(),
                        );
                    }
                    list_box = list_box.child(c);
                }
                body = body.child(list_box);
            } else {
                let mut kv_col = col().w_full().gap(6.0).py(2.0);
                for item in card.items.iter().take(8) {
                    let mut r = row().w_full().items_start().gap(14.0).min_w(0.0).child(
                        text(item.title.clone())
                            .font(theme.small_style())
                            .color(theme.on_surface_variant)
                            .w(86.0)
                            .truncate(),
                    );
                    if let Some(val) = &item.description {
                        r = r.child(
                            text(val.clone())
                                .font(theme.style(theme.small_px, 600.0))
                                .color(theme.on_surface)
                                .grow(1.0)
                                .truncate(),
                        );
                    }
                    kv_col = kv_col.child(r);
                }
                body = body.child(kv_col);
            }
        }
        container = container.child(body);
    }

    // 5. Action Buttons
    if !card.buttons.is_empty() {
        let horizontal = card.buttons_horizontal && card.buttons.len() > 1;
        let mut btn_box = if horizontal { row() } else { col() }
            .w_full()
            .gap(6.0)
            .px(12.0)
            .pt(2.0)
            .pb(10.0);

        for (idx, sb) in card.buttons.iter().take(2).enumerate() {
            let mut btn = el()
                .key(format!("share-btn-{log_id}-{idx}"))
                .role("button")
                .label(sb.label.clone())
                .center()
                .px(12.0)
                .py(7.0)
                .min_h(32.0)
                .radius(10.0)
                .fill(theme.surface_container_highest)
                .border(1.0, theme.outline_variant.alpha(0.35));
            if horizontal {
                btn = btn.grow(1.0).shrink().min_w(0.0);
            } else {
                btn = btn.w_full();
            }

            if let Some(url) = &sb.url {
                let target_url = url.clone();
                btn = btn
                    .cursor(Cursor::Pointer)
                    .hover_fill(theme.secondary_container)
                    .hover_border(theme.primary.alpha(0.45))
                    .on_press(move |_: &mut IrisChatApp, tx: &mut Tx| {
                        let _ = tx.open_url(&target_url);
                    })
                    .child(
                        text(sb.label.clone())
                            .font(theme.style(theme.small_px, 600.0))
                            .color(theme.on_surface),
                    );
            } else {
                btn = btn.child(
                    text(sb.label.clone())
                        .font(theme.style(theme.small_px, 600.0))
                        .color(theme.on_surface_variant.alpha(0.6)),
                );
            }
            btn_box = btn_box.child(btn);
        }
        container = container.child(btn_box);
    }

    // 6. Optional Source Footer Bar
    if card.source_name.is_some() || card.source_icon_url.is_some() {
        let mut footer = row()
            .w_full()
            .items_center()
            .gap(6.0)
            .px(14.0)
            .pt(7.0)
            .pb(9.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], theme.outline_variant.alpha(0.22));
        if let Some(icon_url) = &card.source_icon_url {
            let icon_img = media_images.peek(icon_url);
            footer = footer.child(render_avatar(
                18.0,
                card.source_name.as_deref().unwrap_or("I"),
                icon_img,
                theme,
            ));
        }
        if let Some(src_name) = &card.source_name {
            footer = footer.child(
                text(src_name.clone())
                    .font(theme.tiny_style())
                    .color(theme.on_surface_variant)
                    .grow(1.0)
                    .truncate(),
            );
        }
        container = container.child(footer);
    }

    container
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
