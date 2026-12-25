use crate::theme::UiTheme;
use irischat_core::formatting::{MdBlock, MdSpan, parse_markdown_blocks};
use rune::{Color, Cursor, El, Link, Span, col, el, rich, row, text};

/// Renders Korean-safe chat Markdown (`parse_markdown_blocks`) using Rune's native `rich(...)`
/// spans, inline links (`El::link` + `El::on_link`), selectable text, and styled code blocks.
pub fn render_markdown(
    key_prefix: impl Into<String>,
    src: &str,
    theme: &UiTheme,
    is_mine: bool,
    fg: Color,
    font_px: f32,
) -> El {
    let prefix = key_prefix.into();
    let blocks = parse_markdown_blocks(src);
    let mut root = col()
        .key(prefix.clone())
        .min_w(0.0)
        .gap(6.0)
        .selection_group(true);

    for (bi, block) in blocks.into_iter().enumerate() {
        let block_key = format!("{prefix}-b{bi}");
        match block {
            MdBlock::Paragraph(inlines) => {
                root = root.child(render_inlines(
                    block_key, &inlines, theme, is_mine, fg, font_px, false,
                ));
            }
            MdBlock::Heading { level, spans } => {
                let scale = match level {
                    1 => 1.24,
                    2 => 1.14,
                    _ => 1.06,
                };
                let h_px = (font_px * scale).round();
                root = root.child(render_inlines(
                    block_key, &spans, theme, is_mine, fg, h_px, true,
                ));
            }
            MdBlock::UnorderedItem { indent, spans } => {
                let indent_px = (indent.len() as f32) * 6.0;
                let copy_prefix = format!("{indent}- ");
                root = root.child(
                    row()
                        .key(block_key.clone())
                        .min_w(0.0)
                        .pl(indent_px)
                        .gap(6.0)
                        .items_start()
                        .child(
                            text("•")
                                .font(theme.style(font_px, 600.0))
                                .color(fg.alpha(0.75)),
                        )
                        .child(
                            render_inlines(
                                format!("{block_key}-t"),
                                &spans,
                                theme,
                                is_mine,
                                fg,
                                font_px,
                                false,
                            )
                            .shrink()
                            .copy_prefix(copy_prefix),
                        ),
                );
            }
            MdBlock::OrderedItem {
                indent,
                number,
                spans,
            } => {
                let indent_px = (indent.len() as f32) * 6.0;
                let copy_prefix = format!("{indent}{number}. ");
                root = root.child(
                    row()
                        .key(block_key.clone())
                        .min_w(0.0)
                        .pl(indent_px)
                        .gap(6.0)
                        .items_start()
                        .child(
                            text(format!("{number}."))
                                .font(theme.style(font_px, 600.0))
                                .color(fg.alpha(0.75)),
                        )
                        .child(
                            render_inlines(
                                format!("{block_key}-t"),
                                &spans,
                                theme,
                                is_mine,
                                fg,
                                font_px,
                                false,
                            )
                            .shrink()
                            .copy_prefix(copy_prefix),
                        ),
                );
            }
            MdBlock::Blockquote(spans) => {
                root = root.child(
                    col()
                        .key(block_key.clone())
                        .min_w(0.0)
                        .pl(10.0)
                        .py(3.0)
                        .border_sides([0.0, 0.0, 0.0, 2.5], theme.primary.alpha(0.70))
                        .child(render_inlines(
                            format!("{block_key}-q"),
                            &spans,
                            theme,
                            is_mine,
                            fg.alpha(0.85),
                            font_px,
                            false,
                        )),
                );
            }
            MdBlock::CodeBlock { lang, lines } => {
                let code_bg = theme.code_bg_for_bubble(is_mine);
                let code = lines.join("\n");
                let mut box_col = col()
                    .key(block_key.clone())
                    .min_w(0.0)
                    .px(10.0)
                    .py(8.0)
                    .gap(4.0)
                    .radius(8.0)
                    .fill(code_bg)
                    .border(1.0, theme.outline_variant.alpha(0.30));

                if let Some(lang) = lang.filter(|l| !l.trim().is_empty()) {
                    box_col = box_col.child(
                        text(lang)
                            .font(theme.mono_style((font_px - 2.5).max(10.0)))
                            .color(fg.alpha(0.65)),
                    );
                }

                box_col = box_col.child(
                    text(code)
                        .key(format!("{block_key}-code"))
                        .min_w(0.0)
                        .font(theme.mono_style((font_px - 1.0).max(11.0)))
                        .color(fg)
                        .wrap()
                        .wrap_anywhere()
                        .selectable(true),
                );
                root = root.child(box_col);
            }
            MdBlock::HorizontalRule => {
                root = root.child(
                    el().key(block_key)
                        .w_full()
                        .h(1.0)
                        .my(2.0)
                        .fill(fg.alpha(0.22)),
                );
            }
        }
    }

    root
}

#[derive(Clone, Copy)]
struct InlineCtx {
    bold: bool,
    italic: bool,
    strike: bool,
}

fn render_inlines(
    key: String,
    inlines: &[MdSpan],
    theme: &UiTheme,
    is_mine: bool,
    fg: Color,
    font_px: f32,
    force_bold: bool,
) -> El {
    let link_color = theme.link_color_for_bubble(is_mine);
    let code_bg = theme.code_bg_for_bubble(is_mine);

    struct WalkEnv {
        fg: Color,
        link_color: Color,
        code_bg: Color,
        font_px: f32,
        full: String,
        spans: Vec<Span>,
        links: Vec<Link>,
    }

    fn walk(nodes: &[MdSpan], ctx: InlineCtx, env: &mut WalkEnv) {
        for node in nodes {
            match node {
                MdSpan::Text(s) => {
                    if s.is_empty() {
                        continue;
                    }
                    let start = env.full.len();
                    env.full.push_str(s);
                    let end = env.full.len();
                    if ctx.bold || ctx.italic || ctx.strike {
                        let mut span = Span::new(start, end);
                        if ctx.bold {
                            span = span.weight(700.0);
                        }
                        if ctx.italic {
                            span = span.italic();
                        }
                        if ctx.strike {
                            span = span.color(env.fg.alpha(0.55));
                        }
                        env.spans.push(span);
                    }
                }
                MdSpan::Code(code) => {
                    let start = env.full.len();
                    env.full.push_str(code);
                    let end = env.full.len();
                    env.spans.push(
                        Span::new(start, end)
                            .mono()
                            .size((env.font_px - 1.0).max(11.0))
                            .color(env.fg)
                            .bg(env.code_bg, 3.0),
                    );
                }
                MdSpan::Link { label, url } => {
                    let display = if label.is_empty() { url } else { label };
                    let start = env.full.len();
                    env.full.push_str(display);
                    let end = env.full.len();
                    let mut span = Span::new(start, end)
                        .color(env.link_color)
                        .underline(env.link_color);
                    if ctx.bold {
                        span = span.weight(700.0);
                    }
                    if ctx.italic {
                        span = span.italic();
                    }
                    env.spans.push(span);
                    env.links.push(Link::new(start..end, url.clone()));
                }
                MdSpan::Bold(children) => {
                    walk(children, InlineCtx { bold: true, ..ctx }, env);
                }
                MdSpan::Italic(children) => {
                    walk(
                        children,
                        InlineCtx {
                            italic: true,
                            ..ctx
                        },
                        env,
                    );
                }
                MdSpan::Strike(children) => {
                    walk(
                        children,
                        InlineCtx {
                            strike: true,
                            ..ctx
                        },
                        env,
                    );
                }
            }
        }
    }

    let mut env = WalkEnv {
        fg,
        link_color,
        code_bg,
        font_px,
        full: String::new(),
        spans: Vec::new(),
        links: Vec::new(),
    };

    walk(
        inlines,
        InlineCtx {
            bold: force_bold,
            italic: false,
            strike: false,
        },
        &mut env,
    );

    let full = env.full;
    let spans = env.spans;
    let links = env.links;

    let mut out = if spans.is_empty() {
        text(full)
    } else {
        rich(full, spans)
    };
    out = out
        .key(key)
        .min_w(0.0)
        .font(theme.style(font_px, if force_bold { 700.0 } else { 400.0 }))
        .color(fg)
        .wrap()
        .wrap_anywhere()
        .selectable(true);

    if !links.is_empty() {
        for link in links {
            out = out.link(link);
        }
        out = out
            .cursor(Cursor::Pointer)
            .on_link(|_: &mut crate::ui::app::IrisChatApp, url: &str, tx: &mut rune::Tx| {
                let _ = tx.open_url(url);
            });
    }

    out
}
