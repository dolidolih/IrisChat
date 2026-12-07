use crate::theme::UiTheme;
use gpui_kit::{
    AnyElement, ElementId, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveText,
    IntoElement, ParentElement, SharedString, StrikethroughStyle, Styled, StyledText,
    UnderlineStyle, base::SelectableText, div, px,
};
use irischat_core::formatting::{MdBlock, MdSpan, parse_markdown_blocks};
use std::ops::Range;

/// Renders a chat message body using the exact same Markdown parser as `main`
/// (`irischat_core::formatting`), producing selectable text and clickable URLs.
pub fn render_markdown(
    id_prefix: impl Into<SharedString>,
    raw: &str,
    theme: &UiTheme,
    is_mine: bool,
    base_color: Hsla,
    font_size_px: f32,
) -> AnyElement {
    let prefix: SharedString = id_prefix.into();
    let blocks = parse_markdown_blocks(raw);
    let link_color = theme.link_color_for_bubble(is_mine);
    let code_bg = theme.code_bg_for_bubble(is_mine);

    let mut container = div().flex().flex_col().gap(px(4.)).min_w_0();

    for (bi, block) in blocks.into_iter().enumerate() {
        let block_id = ElementId::Name(format!("{prefix}-b-{bi}").into());
        match block {
            MdBlock::Heading { level, spans } => {
                let heading_size = match level {
                    1 => font_size_px * 1.28,
                    2 => font_size_px * 1.18,
                    3 => font_size_px * 1.10,
                    _ => font_size_px * 1.04,
                };
                let el = render_inline_spans(
                    block_id,
                    &spans,
                    base_color,
                    link_color,
                    code_bg,
                    heading_size,
                    true,
                );
                container = container.child(div().pt(px(2.)).child(el));
            }
            MdBlock::Paragraph(spans) => {
                container = container.child(render_inline_spans(
                    block_id,
                    &spans,
                    base_color,
                    link_color,
                    code_bg,
                    font_size_px,
                    false,
                ));
            }
            MdBlock::CodeBlock { lang, lines } => {
                let code = lines.join("\n");
                let block_bg = if is_mine {
                    theme.surface.opacity(0.34)
                } else {
                    theme.surface_container.opacity(0.95)
                };
                let border_col = theme.outline_variant.opacity(0.35);
                let mut code_box = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .bg(block_bg)
                    .border_1()
                    .border_color(border_col)
                    .min_w_0();
                if let Some(lang_name) = lang {
                    code_box = code_box.child(
                        div()
                            .text_size(px(theme.tiny_px))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.on_surface_variant)
                            .child(lang_name),
                    );
                }
                let code_id = ElementId::Name(format!("{prefix}-code-{bi}").into());
                code_box = code_box.child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px((font_size_px - 1.0).max(11.0)))
                        .text_color(base_color)
                        .child(SelectableText::new(code_id, code)),
                );
                container = container.child(code_box);
            }
            MdBlock::Blockquote(spans) => {
                let quote_color = base_color.opacity(0.84);
                let el = render_inline_spans(
                    block_id,
                    &spans,
                    quote_color,
                    link_color,
                    code_bg,
                    font_size_px,
                    false,
                );
                container = container.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .pl(px(8.))
                        .py(px(2.))
                        .border_l_2()
                        .border_color(if is_mine {
                            theme.on_secondary_container.opacity(0.6)
                        } else {
                            theme.primary
                        })
                        .min_w_0()
                        .child(div().flex_1().min_w_0().child(el)),
                );
            }
            MdBlock::UnorderedItem { indent, spans } => {
                let extra_indent = (indent.len() as f32 * 6.0).min(36.0);
                let el = render_inline_spans(
                    block_id,
                    &spans,
                    base_color,
                    link_color,
                    code_bg,
                    font_size_px,
                    false,
                );
                container = container.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(6.))
                        .pl(px(2.0 + extra_indent))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(font_size_px))
                                .text_color(base_color.opacity(0.85))
                                .child("•"),
                        )
                        .child(div().flex_1().min_w_0().child(el)),
                );
            }
            MdBlock::OrderedItem {
                indent,
                number,
                spans,
            } => {
                let extra_indent = (indent.len() as f32 * 6.0).min(36.0);
                let el = render_inline_spans(
                    block_id,
                    &spans,
                    base_color,
                    link_color,
                    code_bg,
                    font_size_px,
                    false,
                );
                container = container.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(6.))
                        .pl(px(2.0 + extra_indent))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(font_size_px))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(base_color.opacity(0.85))
                                .child(format!("{number}.")),
                        )
                        .child(div().flex_1().min_w_0().child(el)),
                );
            }
            MdBlock::HorizontalRule => {
                container = container.child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(base_color.opacity(0.20)),
                );
            }
        }
    }

    container.into_any_element()
}

#[derive(Clone, Copy, Default)]
struct SpanStyleFlags {
    bold: bool,
    italic: bool,
    strike: bool,
}

#[allow(clippy::too_many_arguments)]
fn flatten_spans(
    spans: &[MdSpan],
    flags: SpanStyleFlags,
    link_color: Hsla,
    code_bg: Hsla,
    plain: &mut String,
    highlights: &mut Vec<(Range<usize>, HighlightStyle)>,
    link_ranges: &mut Vec<Range<usize>>,
    link_urls: &mut Vec<String>,
) {
    for span in spans {
        match span {
            MdSpan::Text(t) => {
                let start = plain.len();
                plain.push_str(t);
                let end = plain.len();
                if end > start && (flags.bold || flags.italic || flags.strike) {
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            font_weight: flags.bold.then_some(FontWeight::BOLD),
                            font_style: flags.italic.then_some(FontStyle::Italic),
                            strikethrough: flags.strike.then_some(StrikethroughStyle {
                                thickness: px(1.),
                                color: None,
                            }),
                            ..Default::default()
                        },
                    ));
                }
            }
            MdSpan::Bold(children) => {
                let mut next = flags;
                next.bold = true;
                flatten_spans(
                    children,
                    next,
                    link_color,
                    code_bg,
                    plain,
                    highlights,
                    link_ranges,
                    link_urls,
                );
            }
            MdSpan::Italic(children) => {
                let mut next = flags;
                next.italic = true;
                flatten_spans(
                    children,
                    next,
                    link_color,
                    code_bg,
                    plain,
                    highlights,
                    link_ranges,
                    link_urls,
                );
            }
            MdSpan::Strike(children) => {
                let mut next = flags;
                next.strike = true;
                flatten_spans(
                    children,
                    next,
                    link_color,
                    code_bg,
                    plain,
                    highlights,
                    link_ranges,
                    link_urls,
                );
            }
            MdSpan::Code(t) => {
                let start = plain.len();
                plain.push_str(t);
                let end = plain.len();
                if end > start {
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            background_color: Some(code_bg),
                            font_weight: flags.bold.then_some(FontWeight::BOLD),
                            font_style: flags.italic.then_some(FontStyle::Italic),
                            strikethrough: flags.strike.then_some(StrikethroughStyle {
                                thickness: px(1.),
                                color: None,
                            }),
                            ..Default::default()
                        },
                    ));
                }
            }
            MdSpan::Link { label, url } => {
                let start = plain.len();
                plain.push_str(label);
                let end = plain.len();
                if end > start {
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(link_color),
                            font_weight: flags.bold.then_some(FontWeight::BOLD),
                            font_style: flags.italic.then_some(FontStyle::Italic),
                            underline: Some(UnderlineStyle {
                                thickness: px(1.),
                                color: Some(link_color),
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    ));
                    link_ranges.push(start..end);
                    link_urls.push(url.clone());
                }
            }
        }
    }
}

fn render_inline_spans(
    id: ElementId,
    spans: &[MdSpan],
    base_color: Hsla,
    link_color: Hsla,
    code_bg: Hsla,
    font_size_px: f32,
    force_bold: bool,
) -> AnyElement {
    let mut plain = String::new();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut link_ranges: Vec<Range<usize>> = Vec::new();
    let mut link_urls: Vec<String> = Vec::new();

    flatten_spans(
        spans,
        SpanStyleFlags::default(),
        link_color,
        code_bg,
        &mut plain,
        &mut highlights,
        &mut link_ranges,
        &mut link_urls,
    );

    let wrapper = div()
        .text_size(px(font_size_px))
        .line_height(px((font_size_px * 1.42).round()))
        .text_color(base_color)
        .min_w_0();
    let wrapper = if force_bold {
        wrapper.font_weight(FontWeight::BOLD)
    } else {
        wrapper
    };

    if link_ranges.is_empty() {
        wrapper
            .child(SelectableText::new(id, plain).highlights(highlights))
            .into_any_element()
    } else {
        let styled = StyledText::new(plain).with_highlights(highlights);
        wrapper
            .child(InteractiveText::new(id, styled).on_click(
                link_ranges,
                move |range_idx, _window, cx| {
                    if let Some(url) = link_urls.get(range_idx) {
                        cx.open_url(url);
                    }
                },
            ))
            .into_any_element()
    }
}
