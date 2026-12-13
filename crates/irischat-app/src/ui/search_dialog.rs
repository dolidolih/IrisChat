use crate::assets::{icon_el, icons};
use crate::ui::app::IrisChatApp;
use irischat_core::iris::SearchHit;
use rune::{Color, Cursor, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit_core::{ScrollBar, Spinner, TextInput};

pub const SEARCH_QUERY_INPUT_KEY: &str = "search-query-input";

pub struct SearchDialogState {
    pub open: bool,
    pub scope_current_room: bool,
    pub active_room_id: Option<String>,
    pub searching: bool,
    pub status_text: String,
    pub hits: Vec<SearchHit>,
}

impl SearchDialogState {
    pub fn new() -> Self {
        Self {
            open: false,
            scope_current_room: false,
            active_room_id: None,
            searching: false,
            status_text: "Iris 전문 검색 (/search)".to_string(),
            hits: Vec::new(),
        }
    }
}

pub fn render_search_dialog(app: &IrisChatApp) -> El {
    let dialog = &app.search_dialog;
    let theme = &app.state.ui_theme;

    let has_active_room = dialog.active_room_id.is_some();
    let hover_bg = theme.surface_container_highest;
    let tab_hover_bg = theme.surface_container_highest.alpha(0.7);
    let border_col = theme.outline_variant.alpha(0.35);

    let cur_selected = dialog.scope_current_room && has_active_room;
    let mut cur_tab = el()
        .key("search-scope-current")
        .role("tab")
        .label("현재 채팅방")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .center()
        .py(5.0)
        .radius(9.0);
    if cur_selected {
        cur_tab = cur_tab.fill(theme.secondary_container);
    } else if has_active_room {
        cur_tab = cur_tab
            .cursor(Cursor::Pointer)
            .hover_fill(tab_hover_bg)
            .on_press(|app: &mut IrisChatApp, tx: &mut Tx| app.set_search_scope(true, tx));
    }
    let cur_fg = if cur_selected {
        theme.on_secondary_container
    } else if has_active_room {
        theme.on_surface_variant
    } else {
        theme.on_surface_variant.alpha(0.45)
    };
    cur_tab = cur_tab.child(
        text("현재 채팅방")
            .font(theme.style(theme.small_px, 600.0))
            .color(cur_fg),
    );

    let all_selected = !dialog.scope_current_room;
    let mut all_tab = el()
        .key("search-scope-all")
        .role("tab")
        .label("전체 채팅방")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .center()
        .py(5.0)
        .radius(9.0);
    if all_selected {
        all_tab = all_tab.fill(theme.secondary_container);
    } else {
        all_tab = all_tab
            .cursor(Cursor::Pointer)
            .hover_fill(tab_hover_bg)
            .on_press(|app: &mut IrisChatApp, tx: &mut Tx| app.set_search_scope(false, tx));
    }
    let all_fg = if all_selected {
        theme.on_secondary_container
    } else {
        theme.on_surface_variant
    };
    all_tab = all_tab.child(
        text("전체 채팅방")
            .font(theme.style(theme.small_px, 600.0))
            .color(all_fg),
    );

    let scope_bar = row()
        .w_full()
        .items_center()
        .gap(3.0)
        .padding(3.0)
        .radius(12.0)
        .fill(theme.surface_container)
        .border(1.0, theme.outline_variant.alpha(0.32))
        .child(cur_tab)
        .child(all_tab);

    let search_input = TextInput::new(&app.search_query_edit)
        .label("메시지 검색어")
        .placeholder("검색어를 입력하고 Enter를 누르세요...")
        .plain()
        .width(None)
        .on_edit(|app: &mut IrisChatApp| &mut app.search_query_edit)
        .on_submit(|app: &mut IrisChatApp, tx| app.execute_search(tx))
        .build(&theme.kit)
        .key(SEARCH_QUERY_INPUT_KEY);

    let mut status_row = row().w_full().items_center().gap(6.0).px(4.0);
    if dialog.searching {
        status_row = status_row.child(
            Spinner::new()
                .size(14.0)
                .color(theme.primary)
                .build(&theme.kit),
        );
    }
    status_row = status_row.child(
        text(dialog.status_text.clone())
            .font(theme.small_style())
            .color(theme.on_surface_variant),
    );

    let mut hits_col = col().w_full().gap(4.0).px(10.0).pb(12.0);
    let row_hover = theme.surface_container_high;
    for hit in &dialog.hits {
        let title = match (&hit.room_name, &hit.sender_name) {
            (Some(r), Some(s)) => format!("{r} · {s}"),
            (Some(r), None) => r.clone(),
            (None, Some(s)) => s.clone(),
            (None, None) => format!("메시지 #{}", hit.id),
        };
        let time_str = hit.created_at.clone().unwrap_or_default();
        let jump_rid = hit
            .chat_id
            .clone()
            .or_else(|| hit.room_id.map(|id| id.to_string()));
        let jump_id = hit.id;

        let mut header_row = row()
            .w_full()
            .items_center()
            .justify_between()
            .gap(8.0)
            .child(
                text(title)
                    .font(theme.style(theme.base_px, 700.0))
                    .color(theme.on_surface)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .truncate(),
            );
        if !time_str.is_empty() {
            header_row = header_row.child(
                text(time_str)
                    .font(theme.tiny_style())
                    .color(theme.on_surface_variant),
            );
        }

        let mut row_el = col()
            .key(format!("search-hit-{}", hit.id))
            .role("button")
            .w_full()
            .gap(3.0)
            .px(12.0)
            .py(9.0)
            .radius(10.0)
            .cursor(Cursor::Pointer)
            .hover_fill(row_hover)
            .child(header_row)
            .child(
                text(hit.preview.clone())
                    .font(theme.small_style())
                    .color(theme.on_surface_variant)
                    .wrap(),
            );

        if let Some(rid) = jump_rid {
            row_el = row_el.on_press(move |app: &mut IrisChatApp, tx: &mut Tx| {
                app.search_dialog.open = false;
                app.jump_to_message_in_room(rid.clone(), jump_id, tx);
            });
        }

        hits_col = hits_col.child(row_el);
    }

    let card = col()
        .key("search-dialog-card")
        .role("dialog")
        .label("메시지 검색")
        .w(560.0)
        .max_w(560.0)
        .h(520.0)
        .max_h(520.0)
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
                .px(16.0)
                .py(12.0)
                .fill(theme.surface_container)
                .border_sides([0.0, 0.0, 1.0, 0.0], border_col)
                .child(
                    text("메시지 검색")
                        .font(theme.style(theme.title_px, 800.0))
                        .color(theme.on_surface),
                )
                .child(
                    el().key("search-dialog-close")
                        .role("button")
                        .label("닫기")
                        .size(30.0, 30.0)
                        .radius(999.0)
                        .center()
                        .cursor(Cursor::Pointer)
                        .hover_fill(hover_bg)
                        .on_press(|app: &mut IrisChatApp| {
                            app.search_dialog.open = false;
                        })
                        .child(icon_el(&icons::CLOSE, 16.0, theme.on_surface_variant)),
                ),
        )
        // Controls
        .child(
            col()
                .w_full()
                .gap(8.0)
                .px(14.0)
                .pt(12.0)
                .pb(8.0)
                .child(scope_bar)
                .child(
                    row()
                        .w_full()
                        .min_h(36.0)
                        .px(10.0)
                        .py(5.0)
                        .radius(11.0)
                        .fill(theme.surface_container)
                        .border(1.0, theme.outline_variant.alpha(0.40))
                        .items_center()
                        .gap(6.0)
                        .child(icon_el(&icons::SEARCH, 15.0, theme.on_surface_variant))
                        .child(el().grow(1.0).shrink().min_w(0.0).child(search_input)),
                )
                .child(status_row),
        )
        // Results list
        .child(
            col()
                .key("search-hits-scroller")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(hits_col)
                .scroll_bar(&theme.kit),
        );

    el().key("search-dialog-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::BLACK.alpha(0.55))
        .center()
        .padding(24.0)
        .on_press(|app: &mut IrisChatApp| {
            app.search_dialog.open = false;
        })
        .child(card)
}
