use super::{LspPosition, LspRange};

pub(super) fn first_line_range(text: &str) -> LspRange {
    let first_len = text
        .lines()
        .next()
        .map(|l| l.encode_utf16().count() as u32)
        .unwrap_or(1)
        .max(1);
    LspRange {
        start: LspPosition {
            line: 0,
            character: 0,
        },
        end: LspPosition {
            line: 0,
            character: first_len,
        },
    }
}

pub(super) fn byte_span_to_range(text: &str, start_byte: usize, end_byte: usize) -> LspRange {
    let start_b = start_byte.min(text.len());
    let end_b = end_byte.max(start_b).min(text.len());
    let start = byte_offset_to_pos(text, start_b);
    let mut end = byte_offset_to_pos(text, end_b);
    if end == start {
        end.character += 1;
    }
    LspRange { start, end }
}

pub(super) fn byte_offset_to_pos(text: &str, byte_offset: usize) -> LspPosition {
    let mut clamped = byte_offset.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    let prefix = &text[..clamped];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let character = text[line_start..clamped].encode_utf16().count() as u32;
    LspPosition { line, character }
}

pub(super) fn utf16_col_to_byte(line: &str, col: u32) -> usize {
    let mut units = 0u32;
    for (idx, ch) in line.char_indices() {
        if units >= col {
            return idx;
        }
        units += ch.len_utf16() as u32;
    }
    line.len()
}

pub(super) fn line_byte_range(line: &str, line_idx: u32, start_b: usize, end_b: usize) -> LspRange {
    let s = start_b.min(line.len());
    let e = end_b.max(s).min(line.len());
    LspRange {
        start: LspPosition {
            line: line_idx,
            character: line[..s].encode_utf16().count() as u32,
        },
        end: LspPosition {
            line: line_idx,
            character: line[..e].encode_utf16().count() as u32,
        },
    }
}

pub(super) fn strip_starlark_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && (in_single || in_double) {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if ch == '#' && !in_single && !in_double {
            return &line[..idx];
        }
    }
    line
}

pub(super) fn extract_first_string_arg(slice: &str) -> Option<(String, usize, usize)> {
    let trimmed_start = slice.len() - slice.trim_start().len();
    let rest = &slice[trimmed_start..];
    let quote = rest.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let after_open = &rest[1..];
    let close = after_open.find(quote as char)?;
    let lit = after_open[..close].to_string();
    Some((lit, trimmed_start + 1, trimmed_start + 1 + close))
}

pub(super) fn is_inside_quotes(prefix: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for ch in prefix.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && (in_single || in_double) {
            escaped = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        }
    }
    in_single || in_double
}

pub(super) fn quoted_literal_at(line: &str, col_bytes: usize) -> Option<(String, usize, usize)> {
    let mut in_quote: Option<(char, usize)> = None;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quote.is_some() {
            escaped = true;
            continue;
        }
        match in_quote {
            None if ch == '"' || ch == '\'' => {
                in_quote = Some((ch, idx + ch.len_utf8()));
            }
            Some((q, start)) if ch == q => {
                if col_bytes >= start && col_bytes <= idx {
                    return Some((line[start..idx].to_string(), start, idx));
                }
                in_quote = None;
            }
            _ => {}
        }
    }
    None
}

pub(super) fn identifier_at(line: &str, col_bytes: usize) -> Option<(String, usize, usize)> {
    let bytes = line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let mut idx = col_bytes.min(bytes.len());
    if idx == bytes.len() && idx > 0 {
        idx -= 1;
    }
    let is_id = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    if !is_id(bytes[idx]) {
        if idx > 0 && is_id(bytes[idx - 1]) {
            idx -= 1;
        } else {
            return None;
        }
    }
    let mut start = idx;
    while start > 0 && is_id(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < bytes.len() && is_id(bytes[end]) {
        end += 1;
    }
    Some((line[start..end].to_string(), start, end))
}

pub(super) fn enclosing_toml_section(text: &str, line_idx: usize) -> String {
    let mut current = String::new();
    for (idx, line) in text.lines().enumerate() {
        if idx > line_idx {
            break;
        }
        let t = line.trim();
        if t.starts_with("[[") && t.ends_with("]]") {
            current = t[2..t.len() - 2].trim().to_string();
        } else if t.starts_with('[') && t.ends_with(']') {
            current = t[1..t.len() - 1].trim().to_string();
        }
    }
    current
}

pub(super) fn find_value_occurrence(text: &str, key: &str, val: &str) -> Option<LspRange> {
    let quoted = format!("\"{val}\"");
    for (idx, line) in text.lines().enumerate() {
        if line.contains(key)
            && let Some(pos) = line.find(&quoted)
        {
            return Some(line_byte_range(line, idx as u32, pos, pos + quoted.len()));
        }
    }
    None
}

pub(super) fn find_quoted_literal(text: &str, val: &str) -> Option<LspRange> {
    let quoted = format!("\"{val}\"");
    for (idx, line) in text.lines().enumerate() {
        if let Some(pos) = line.find(&quoted) {
            return Some(line_byte_range(line, idx as u32, pos, pos + quoted.len()));
        }
    }
    None
}
