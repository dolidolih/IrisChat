use crate::assets::{icon_svg, icons};
use crate::theme::UiTheme;
use gpui_kit::{
    AnyElement, App, CursorStyle, ElementId, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, Window,
    component::{
        input::{Input, InputState},
        scroll::ScrollableElement,
        spinner::Spinner,
    },
    div, prelude::FluentBuilder as _, px,
};
use irischat_core::iris::SearchHit;
use std::rc::Rc;

pub struct SearchDialogState {
    pub open: bool,
    pub scope_current_room: bool,
    pub active_room_id: Option<String>,
    pub searching: bool,
    pub status_text: String,
    pub hits: Vec<SearchHit>,
    pub scroll_handle: ScrollHandle,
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
            scroll_handle: ScrollHandle::new(),
        }
    }
}

#[derive(Clone)]
pub struct SearchDialogCallbacks {
    pub on_set_scope: Rc<dyn Fn(bool, &mut Window, &mut App)>,
    pub on_jump_hit: Rc<dyn Fn(String, i64, &mut Window, &mut App)>,
    pub on_close: Rc<dyn Fn(&mut Window, &mut App)>,
}

pub fn render_search_dialog(
    dialog: &SearchDialogState,
    search_input: &Entity<InputState>,
    theme: &UiTheme,
    callbacks: &SearchDialogCallbacks,
) -> AnyElement {
    let close_backdrop = callbacks.on_close.clone();
    let close_btn = callbacks.on_close.clone();
    let has_active_room = dialog.active_room_id.is_some();
    let hover_bg = theme.surface_container_highest;
    let tab_hover_bg = theme.surface_container_highest.opacity(0.7);
    let tab_hover_fg = theme.on_surface;

    let on_scope_cur = callbacks.on_set_scope.clone();
    let on_scope_all = callbacks.on_set_scope.clone();

    let scope_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(3.))
        .p(px(3.))
        .rounded(px(12.))
        .bg(theme.surface_container)
        .border_1()
        .border_color(theme.outline_variant.opacity(0.32))
        .child(
            div()
                .id("search-scope-current")
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .py(px(5.))
                .rounded(px(9.))
                .text_size(px(theme.small_px))
                .font_weight(FontWeight::SEMIBOLD)
                .when(dialog.scope_current_room && has_active_room, |this| {
                    this.bg(theme.secondary_container)
                        .text_color(theme.on_secondary_container)
                })
                .when(!dialog.scope_current_room && has_active_room, |this| {
                    this.text_color(theme.on_surface_variant)
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(tab_hover_bg).text_color(tab_hover_fg))
                        .on_click(move |_, window, cx| on_scope_cur(true, window, cx))
                })
                .when(!has_active_room, |this| {
                    this.text_color(theme.on_surface_variant.opacity(0.45))
                })
                .child("현재 채팅방"),
        )
        .child(
            div()
                .id("search-scope-all")
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .py(px(5.))
                .rounded(px(9.))
                .text_size(px(theme.small_px))
                .font_weight(FontWeight::SEMIBOLD)
                .when(!dialog.scope_current_room, |this| {
                    this.bg(theme.secondary_container)
                        .text_color(theme.on_secondary_container)
                })
                .when(dialog.scope_current_room, |this| {
                    this.text_color(theme.on_surface_variant)
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| s.bg(tab_hover_bg).text_color(tab_hover_fg))
                        .on_click(move |_, window, cx| on_scope_all(false, window, cx))
                })
                .child("전체 채팅방"),
        );

    let mut hits_col = div().flex().flex_col().gap(px(4.)).w_full();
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
        let on_jump = callbacks.on_jump_hit.clone();
        let row_hover = theme.surface_container_high;

        hits_col = hits_col.child(
            div()
                .id(ElementId::Name(format!("search-hit-{}", hit.id).into()))
                .w_full()
                .flex()
                .flex_col()
                .gap(px(3.))
                .px(px(12.))
                .py(px(9.))
                .rounded(px(10.))
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| s.bg(row_hover))
                .on_click(move |_, window, cx| {
                    if let Some(rid) = jump_rid.clone() {
                        on_jump(rid, jump_id, window, cx);
                    }
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme.base_px))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.on_surface)
                                .child(title),
                        )
                        .when(!time_str.is_empty(), |this| {
                            this.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(theme.tiny_px))
                                    .text_color(theme.on_surface_variant)
                                    .child(time_str),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(theme.small_px))
                        .text_color(theme.on_surface_variant)
                        .child(hit.preview.clone()),
                ),
        );
    }

    div()
        .id("search-dialog-backdrop")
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
                .id("search-dialog-card")
                .w(px(560.))
                .max_w_full()
                .h(px(520.))
                .max_h_full()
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
                        .px(px(16.))
                        .py(px(12.))
                        .bg(theme.surface_container)
                        .border_b_1()
                        .border_color(theme.outline_variant.opacity(0.35))
                        .child(
                            div()
                                .text_size(px(theme.title_px))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(theme.on_surface)
                                .child("메시지 검색"),
                        )
                        .child(
                            div()
                                .id("search-dialog-close")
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
                // Controls
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .px(px(14.))
                        .pt(px(12.))
                        .pb(px(8.))
                        .child(scope_bar)
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(5.))
                                .min_h(px(36.))
                                .rounded(px(11.))
                                .bg(theme.surface_container)
                                .border_1()
                                .border_color(theme.outline_variant.opacity(0.40))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(icon_svg(icons::SEARCH, px(15.), theme.on_surface_variant))
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(search_input)
                                            .appearance(false)
                                            .bordered(false)
                                            .cleanable(true),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.))
                                .px(px(4.))
                                .when(dialog.searching, |this| this.child(Spinner::new()))
                                .child(
                                    div()
                                        .text_size(px(theme.small_px))
                                        .text_color(theme.on_surface_variant)
                                        .child(dialog.status_text.clone()),
                                ),
                        ),
                )
                // Results list
                .child(
                    div()
                        .id("search-hits-scroller")
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&dialog.scroll_handle)
                        .vertical_scrollbar(&dialog.scroll_handle)
                        .px(px(10.))
                        .pb(px(12.))
                        .child(hits_col),
                ),
        )
        .into_any_element()
}
