use chrono::{Datelike, Local, TimeZone, Timelike, Weekday};

pub const LONG_MESSAGE_CHAR_THRESHOLD: usize = 500;
pub const LONG_PREVIEW_MAX_LINES: usize = 3;
pub const LONG_PREVIEW_MAX_CHARS: usize = 120;

pub fn format_time_hm(epoch_secs: i64) -> String {
    if epoch_secs <= 0 {
        return String::new();
    }
    match Local.timestamp_opt(epoch_secs, 0).single() {
        Some(dt) => dt.format("%H:%M").to_string(),
        None => String::new(),
    }
}

pub fn format_date_key(epoch_secs: i64) -> String {
    if epoch_secs <= 0 {
        return String::new();
    }
    match Local.timestamp_opt(epoch_secs, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => String::new(),
    }
}

pub fn format_date_divider(epoch_secs: i64) -> String {
    let Some(dt) = Local.timestamp_opt(epoch_secs, 0).single() else {
        return String::new();
    };
    let weekday_ko = match dt.weekday() {
        Weekday::Mon => "월요일",
        Weekday::Tue => "화요일",
        Weekday::Wed => "수요일",
        Weekday::Thu => "목요일",
        Weekday::Fri => "금요일",
        Weekday::Sat => "토요일",
        Weekday::Sun => "일요일",
    };
    format!(
        "{}년 {}월 {}일 {}",
        dt.year(),
        dt.month(),
        dt.day(),
        weekday_ko
    )
}

pub fn format_full_datetime(epoch_secs: i64) -> String {
    if epoch_secs <= 0 {
        return String::new();
    }
    let Some(dt) = Local.timestamp_opt(epoch_secs, 0).single() else {
        return String::new();
    };
    format!(
        "{}년 {}월 {}일 {:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute()
    )
}

pub fn format_relative_time(epoch_secs: i64) -> String {
    if epoch_secs <= 0 {
        return String::new();
    }
    let Some(dt) = Local.timestamp_opt(epoch_secs, 0).single() else {
        return String::new();
    };
    let now = Local::now();
    if dt.date_naive() == now.date_naive() {
        dt.format("%H:%M").to_string()
    } else if dt.year() == now.year() {
        format!("{}/{}", dt.month(), dt.day())
    } else {
        format!("{}.{}.{}", dt.year() % 100, dt.month(), dt.day())
    }
}

pub fn is_long_message(text: &str) -> bool {
    text.chars().count() >= LONG_MESSAGE_CHAR_THRESHOLD
}

pub fn build_long_text_preview(text: &str) -> String {
    let mut out = String::new();
    let mut char_count = 0usize;
    let mut lines_taken = 0usize;

    for raw_line in text.lines() {
        let line = raw_line.trim_end();
        if lines_taken == 0 && line.is_empty() {
            continue;
        }
        if lines_taken >= LONG_PREVIEW_MAX_LINES || char_count >= LONG_PREVIEW_MAX_CHARS {
            break;
        }
        if lines_taken > 0 {
            out.push('\n');
            char_count += 1;
        }
        let remaining = LONG_PREVIEW_MAX_CHARS.saturating_sub(char_count);
        let taken: String = line.chars().take(remaining).collect();
        char_count += taken.chars().count();
        out.push_str(&taken);
        lines_taken += 1;
    }

    let trimmed = out.trim_end();
    if trimmed.is_empty() {
        let fallback: String = text.chars().take(LONG_PREVIEW_MAX_CHARS).collect();
        format!("{}…", fallback.trim_end())
    } else {
        format!("{trimmed}…")
    }
}

// ── Chat-safe Markdown AST (1:1 parity with main branch rules) ──────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdSpan {
    Text(String),
    Code(String),
    Link { label: String, url: String },
    Bold(Vec<MdSpan>),
    Strike(Vec<MdSpan>),
    Italic(Vec<MdSpan>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Paragraph(Vec<MdSpan>),
    Heading {
        level: usize,
        spans: Vec<MdSpan>,
    },
    Blockquote(Vec<MdSpan>),
    UnorderedItem {
        indent: String,
        spans: Vec<MdSpan>,
    },
    OrderedItem {
        indent: String,
        number: String,
        spans: Vec<MdSpan>,
    },
    HorizontalRule,
    CodeBlock {
        lang: Option<String>,
        lines: Vec<String>,
    },
}

pub fn parse_markdown_blocks(text: &str) -> Vec<MdBlock> {
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let mut blocks: Vec<MdBlock> = Vec::with_capacity(raw_lines.len());
    let mut in_code_block = false;
    let mut code_lang: Option<String> = None;
    let mut code_lines: Vec<String> = Vec::new();

    for raw_line in raw_lines {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();

        if let Some(rest) = trimmed.strip_prefix("```") {
            if !in_code_block {
                in_code_block = true;
                let lang = rest.trim();
                code_lang = if lang.is_empty() {
                    None
                } else {
                    Some(lang.to_string())
                };
                code_lines.clear();
            } else {
                in_code_block = false;
                blocks.push(MdBlock::CodeBlock {
                    lang: code_lang.take(),
                    lines: std::mem::take(&mut code_lines),
                });
            }
            continue;
        }

        if in_code_block {
            code_lines.push(line.to_string());
            continue;
        }

        if is_horizontal_rule(trimmed) {
            blocks.push(MdBlock::HorizontalRule);
            continue;
        }

        if let Some((level, heading_text)) = parse_heading(line) {
            blocks.push(MdBlock::Heading {
                level,
                spans: parse_inline_markdown(heading_text),
            });
            continue;
        }

        if let Some(quote_rest) = line
            .strip_prefix("> ")
            .or_else(|| if line == ">" { Some("") } else { None })
        {
            blocks.push(MdBlock::Blockquote(parse_inline_markdown(quote_rest)));
            continue;
        }

        if let Some((indent, item_text)) = parse_unordered_list(line) {
            blocks.push(MdBlock::UnorderedItem {
                indent: indent.to_string(),
                spans: parse_inline_markdown(item_text),
            });
            continue;
        }

        if let Some((indent, num, item_text)) = parse_ordered_list(line) {
            blocks.push(MdBlock::OrderedItem {
                indent: indent.to_string(),
                number: num.to_string(),
                spans: parse_inline_markdown(item_text),
            });
            continue;
        }

        blocks.push(MdBlock::Paragraph(parse_inline_markdown(line)));
    }

    if in_code_block {
        blocks.push(MdBlock::CodeBlock {
            lang: code_lang.take(),
            lines: std::mem::take(&mut code_lines),
        });
    }

    blocks
}

pub fn parse_inline_markdown(input: &str) -> Vec<MdSpan> {
    let mut spans: Vec<MdSpan> = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    let flush_plain = |plain: &mut String, spans: &mut Vec<MdSpan>| {
        if !plain.is_empty() {
            spans.push(MdSpan::Text(std::mem::take(plain)));
        }
    };

    while i < bytes.len() {
        let rest = &input[i..];

        // 1. Inline code: `...`
        if bytes[i] == b'`'
            && let Some(end_rel) = rest[1..].find('`')
            && end_rel > 0
        {
            flush_plain(&mut plain, &mut spans);
            let code_raw = &rest[1..1 + end_rel];
            spans.push(MdSpan::Code(code_raw.to_string()));
            i += 2 + end_rel;
            continue;
        }

        // 2. Markdown link: [label](http(s)://...)
        if bytes[i] == b'['
            && let Some((label, url, consumed)) = parse_md_link(rest)
        {
            flush_plain(&mut plain, &mut spans);
            spans.push(MdSpan::Link {
                label: label.to_string(),
                url: url.to_string(),
            });
            i += consumed;
            continue;
        }

        // 3. Bare http(s):// URL
        if (rest.starts_with("https://") || rest.starts_with("http://"))
            && let Some((url_part, trailing, consumed)) = split_bare_url(rest)
        {
            flush_plain(&mut plain, &mut spans);
            spans.push(MdSpan::Link {
                label: url_part.to_string(),
                url: url_part.to_string(),
            });
            if !trailing.is_empty() {
                plain.push_str(trailing);
            }
            i += consumed;
            continue;
        }

        // 4. Bold: **...**
        if rest.starts_with("**")
            && let Some((inner, consumed)) = parse_delimited(rest, "**")
        {
            flush_plain(&mut plain, &mut spans);
            spans.push(MdSpan::Bold(parse_inline_markdown(inner)));
            i += consumed;
            continue;
        }

        // 5. Strikethrough: ~~...~~
        if rest.starts_with("~~")
            && let Some((inner, consumed)) = parse_delimited(rest, "~~")
        {
            flush_plain(&mut plain, &mut spans);
            spans.push(MdSpan::Strike(parse_inline_markdown(inner)));
            i += consumed;
            continue;
        }

        // 6. Italic: *...* (strict word boundaries to avoid false positives in Korean names / math)
        if bytes[i] == b'*'
            && !rest.starts_with("**")
            && is_left_italic_boundary(input, i)
            && let Some((inner, consumed)) = parse_boundary_italic(rest)
        {
            flush_plain(&mut plain, &mut spans);
            spans.push(MdSpan::Italic(parse_inline_markdown(inner)));
            i += consumed;
            continue;
        }

        let ch = rest.chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }

    flush_plain(&mut plain, &mut spans);
    spans
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let bytes = trimmed.as_bytes();
    if bytes.len() < 3 {
        return false;
    }
    let first = bytes[0];
    matches!(first, b'-' | b'*' | b'_') && bytes.iter().all(|&b| b == first)
}

fn parse_heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=4).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    let after_space = rest.strip_prefix(' ')?;
    let text = after_space.trim();
    if text.is_empty() {
        None
    } else {
        Some((hashes, text))
    }
}

fn parse_unordered_list(line: &str) -> Option<(&str, &str)> {
    let spaces = line.bytes().take_while(|&b| b == b' ').count();
    let rest = &line[spaces..];
    let after = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* "))?;
    if after.trim().is_empty() {
        None
    } else {
        Some((&line[..spaces], after))
    }
}

fn parse_ordered_list(line: &str) -> Option<(&str, &str, &str)> {
    let spaces = line.bytes().take_while(|&b| b == b' ').count();
    let rest = &line[spaces..];
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || digits > 4 {
        return None;
    }
    let after_num = &rest[digits..];
    let after = after_num.strip_prefix(". ")?;
    if after.trim().is_empty() {
        None
    } else {
        Some((&line[..spaces], &rest[..digits], after))
    }
}

fn parse_md_link(rest: &str) -> Option<(&str, &str, usize)> {
    let close_bracket = rest[1..].find(']')? + 1;
    let label = &rest[1..close_bracket];
    if label.is_empty() || label.contains('[') {
        return None;
    }
    let after_bracket = &rest[close_bracket + 1..];
    if !after_bracket.starts_with('(') {
        return None;
    }
    let close_paren = after_bracket[1..].find(')')? + 1;
    let url = after_bracket[1..close_paren].trim();
    if !(url.starts_with("https://") || url.starts_with("http://"))
        || url.contains(char::is_whitespace)
    {
        return None;
    }
    Some((label, url, close_bracket + 1 + close_paren + 1))
}

fn split_bare_url(from_url: &str) -> Option<(&str, &str, usize)> {
    let end = from_url
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\''))
        .unwrap_or(from_url.len());
    let mut url_part = &from_url[..end];
    let mut trailing = "";
    while let Some(last) = url_part.chars().last() {
        if matches!(last, '.' | ',' | ')' | ']' | ';' | '!' | '?') {
            let split = url_part.len() - last.len_utf8();
            trailing = &from_url[split..end];
            url_part = &from_url[..split];
        } else {
            break;
        }
    }
    if url_part.len() > 8 {
        Some((url_part, trailing, end))
    } else {
        None
    }
}

fn parse_delimited<'a>(rest: &'a str, delim: &str) -> Option<(&'a str, usize)> {
    let dlen = delim.len();
    let after_open = rest.strip_prefix(delim)?;
    if after_open.is_empty() || after_open.starts_with(char::is_whitespace) {
        return None;
    }
    let close_rel = after_open.find(delim)?;
    if close_rel == 0 {
        return None;
    }
    let inner = &after_open[..close_rel];
    if inner.ends_with(char::is_whitespace) {
        return None;
    }
    Some((inner, dlen + close_rel + dlen))
}

fn is_left_italic_boundary(full: &str, idx: usize) -> bool {
    if idx == 0 {
        return true;
    }
    full[..idx]
        .chars()
        .next_back()
        .map(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{' | '"' | '\''))
        .unwrap_or(true)
}

fn parse_boundary_italic(rest: &str) -> Option<(&str, usize)> {
    let after_open = rest.strip_prefix('*')?;
    if after_open.is_empty()
        || after_open.starts_with(char::is_whitespace)
        || after_open.starts_with('*')
    {
        return None;
    }
    for (idx, ch) in after_open.char_indices() {
        if ch == '*' && idx > 0 {
            let inner = &after_open[..idx];
            if inner.ends_with(char::is_whitespace) {
                continue;
            }
            let after_close = &after_open[idx + 1..];
            let right_ok = after_close
                .chars()
                .next()
                .map(|c| !c.is_ascii_alphanumeric() && c != '*')
                .unwrap_or(true);
            if right_ok {
                return Some((inner, 1 + idx + 1));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_long_message_by_char_count_and_builds_compact_preview() {
        let short_ko = "가".repeat(499);
        assert!(!is_long_message(&short_ko));

        let long_ko = "가".repeat(500);
        assert!(is_long_message(&long_ko));

        let multiline = "첫 번째 줄입니다\n두 번째 줄입니다\n세 번째 줄입니다\n네 번째 줄은 잘려야 합니다\n다섯 번째 줄";
        let preview = build_long_text_preview(multiline);
        assert_eq!(preview.lines().count(), 3);
        assert!(preview.contains("첫 번째 줄입니다"));
        assert!(preview.contains("세 번째 줄입니다"));
        assert!(!preview.contains("네 번째"));
        assert!(preview.ends_with('…'));

        let single_long = "안녕하세요 ".repeat(120);
        let p2 = build_long_text_preview(&single_long);
        assert!(p2.chars().count() <= LONG_PREVIEW_MAX_CHARS + 1);
        assert!(p2.ends_with('…'));
    }

    #[test]
    fn parses_markdown_without_korean_or_math_false_positives() {
        let md = "# 제목\n## 소제목\n**굵게**와 *기울임*과 ~~취소~~와 `cargo test`\n- 항목 1\n1. 순서 1\n> 인용문\n[러스트](https://rust-lang.org)\n```rust\nlet x = a < b && c > d;\n```\n---";
        let blocks = parse_markdown_blocks(md);
        assert!(matches!(&blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(&blocks[1], MdBlock::Heading { level: 2, .. }));
        assert!(matches!(&blocks[3], MdBlock::UnorderedItem { .. }));
        assert!(matches!(&blocks[4], MdBlock::OrderedItem { number, .. } if number == "1"));
        assert!(matches!(&blocks[5], MdBlock::Blockquote(_)));
        assert!(matches!(
            &blocks[7],
            MdBlock::CodeBlock {
                lang: Some(l),
                lines
            } if l == "rust" && lines == &["let x = a < b && c > d;"]
        ));
        assert_eq!(blocks[8], MdBlock::HorizontalRule);

        let plain = "가*호고객님, 나*호고객님 #날씨 3 * 4 = 12 snake_case_var";
        let plain_blocks = parse_markdown_blocks(plain);
        assert_eq!(
            plain_blocks,
            vec![MdBlock::Paragraph(vec![MdSpan::Text(plain.to_string())])]
        );
    }
}
