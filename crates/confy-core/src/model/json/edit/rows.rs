//! Row edits of a container that is spread over lines. The text around the row
//! stays as written; only a comma beside it may come or go.

use super::*;

/// Where one item of a container is in the container's text.
struct Row {
    start: usize,
    end: usize,
    /// A member or element, not a comment.
    live: bool,
    comma: Option<usize>,
}

fn rows_of(container: &SyntaxNode) -> Vec<Row> {
    let base = usize::from(container.text_range().start());
    let mut rows: Vec<Row> = Vec::new();
    for (_, anchor) in collect_items_with_anchors(container) {
        let (start, end): (usize, usize) = {
            let r = anchor.text_range();
            (r.start().into(), r.end().into())
        };
        let (start, end, live) = match &anchor {
            rowan::NodeOrToken::Node(n) => {
                let text = n.text().to_string();
                let lead = text.len() - text.trim_start().len();
                (start + lead, start + text.trim_end().len(), true)
            }
            rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::LINE_COMMENT => {
                (start, comment_block_end(t), false)
            }
            _ => (start, end, false),
        };
        rows.push(Row {
            start: start - base,
            end: end - base,
            live,
            comma: None,
        });
    }
    for t in container.children_with_tokens() {
        if t.kind() == SyntaxKind::COMMA {
            let at = usize::from(t.text_range().start()) - base;
            let before = rows.partition_point(|r| r.start < at);
            if let Some(row) = rows[..before].iter_mut().rfind(|r| r.live) {
                row.comma.get_or_insert(at);
            }
        }
    }
    rows
}

fn past_spaces(text: &str, at: usize) -> usize {
    text.len() - text[at..].trim_start_matches([' ', '\t']).len()
}

/// The end of the line, if there are only spaces from `at` to it.
fn line_end(text: &str, at: usize) -> Option<usize> {
    let end = past_spaces(text, at);
    let rest = &text[end..];
    (rest.starts_with('\n') || rest.starts_with("\r\n")).then_some(end)
}

/// Past the comma and the `//` comment that follow a row on its line.
fn past_tail(text: &str, end: usize) -> usize {
    let mut tail = end;
    let at = past_spaces(text, tail);
    if text[at..].starts_with(',') {
        tail = at + 1;
    }
    let at = past_spaces(text, tail);
    if text[at..].starts_with("//") {
        tail = at + text[at..].lines().next().map_or(0, str::len);
    }
    tail
}

/// The spaces before `at`, if nothing else is before it on its line.
fn indent_at(text: &str, at: usize) -> Option<&str> {
    let line = &text[text[..at].rfind('\n')? + 1..at];
    line.trim_matches([' ', '\t']).is_empty().then_some(line)
}

/// The indent for a row at `at`: that of the nearest live row above, else below.
fn indent_for(container: &SyntaxNode, text: &str, rows: &[Row], at: usize) -> String {
    let (above, below) = rows.split_at(at);
    above
        .iter()
        .rev()
        .chain(below)
        .filter(|r| r.live)
        .find_map(|r| indent_at(text, r.start))
        .map_or_else(|| detect_indent(container), str::to_string)
}

/// `text` with each `(from, to)` range replaced; the ranges do not overlap.
fn patched(text: &str, mut patches: Vec<(usize, usize, String)>) -> String {
    patches.sort_by_key(|p| p.0);
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for (from, to, new) in patches {
        out.push_str(&text[at..from]);
        out.push_str(&new);
        at = to;
    }
    out.push_str(&text[at..]);
    out
}

/// Whether the last new live row between `above` and `below`, written at `at`, needs
/// a comma, and where the row above it needs one.
fn commas(above: &[Row], below: &[Row], at: usize) -> (bool, Option<usize>) {
    match above.iter().rfind(|r| r.live) {
        Some(r) if r.comma.is_some_and(|c| c < at) => (true, None),
        Some(r) => (false, Some(r.end)),
        None => (below.iter().any(|r| r.live), None),
    }
}

/// The container's text with `items` as new rows before the row at `at`.
pub(super) fn with_rows(container: &SyntaxNode, at: usize, items: &[String]) -> String {
    let text = container.text().to_string();
    let rows = rows_of(container);
    let (above, below) = rows.split_at(at);
    let tail = above.last().map_or(1, |r| past_tail(&text, r.end));
    let next = below.first();
    let indent = indent_for(container, &text, &rows, at);
    let live = |it: &String| !is_comment_item(it);
    let plain = |it: &String| live(it) && !it.contains(TRAILING_MARKER);

    let end = line_end(&text, tail);
    let beside = end.is_none() && items.iter().all(plain) && next.is_none_or(|r| r.live);
    let from = match (end, next) {
        (Some(end), _) => end,
        (None, Some(next)) if beside => next.start,
        _ => tail,
    };
    let (last_comma, missing) = commas(above, below, from);
    let (to, new) = if beside {
        let comma = if last_comma { "," } else { "" };
        let row = format!("{}{comma}", items.join(", "));
        let new = match next {
            Some(_) => format!("{row} "),
            None => format!(" {row}"),
        };
        (from, new)
    } else {
        let body = item_lines(items, &indent, last_comma);
        match (end, next) {
            (Some(_), _) => (from, format!("\n{body}")),
            // What follows on the line gets its own.
            (None, Some(_)) => (past_spaces(&text, from), format!("\n{body}\n{indent}")),
            (None, None) => {
                let close = detect_close_indent(container);
                (past_spaces(&text, from), format!("\n{body}\n{close}"))
            }
        }
    };
    let mut patches = Vec::new();
    if let Some(at) = missing.filter(|_| items.iter().any(live)) {
        patches.push((at, at, ",".to_string()));
    }
    patches.push((from, to, new));
    patched(&text, patches)
}

/// The container's text with `items` in place of the `//` block at `at`.
pub(super) fn with_comment_replaced(container: &SyntaxNode, at: usize, items: &[String]) -> String {
    let text = container.text().to_string();
    let rows = rows_of(container);
    let Row { start, end, .. } = rows[at];
    let live = items.iter().any(|it| !is_comment_item(it));
    let own = indent_at(&text, start);
    let indent = match own {
        Some(own) if !live => own.to_string(),
        _ => indent_for(container, &text, &rows, at),
    };
    let (last_comma, missing) = commas(&rows[..at], &rows[at + 1..], start);
    let body = item_lines(items, &indent, last_comma);
    let mut patches = Vec::new();
    if let Some(at) = missing.filter(|_| live) {
        patches.push((at, at, ",".to_string()));
    }
    patches.push(match own {
        Some(own) if body.is_empty() => {
            let past = text[end..].find('\n').map_or(end, |i| end + i + 1);
            (start - own.len(), past, body)
        }
        Some(own) => (start - own.len(), end, body),
        None => (start, end, body.trim_start().to_string()),
    });
    patched(&text, patches)
}

/// The container's text with the live row at `at` commented out.
pub(super) fn with_row_commented(container: &SyntaxNode, at: usize) -> String {
    let text = container.text().to_string();
    let rows = rows_of(container);
    let row = &rows[at];
    let blank = |from: usize, to: usize| text[from..to].trim_matches([' ', '\t']).is_empty();
    let above = rows[..at].iter().rfind(|r| r.live).and_then(|r| r.comma);
    let mut patches = Vec::new();
    let (mut from, mut to) = (row.start, row.end);

    // One comma goes: the one that starts the row's line, else the row's own.
    match (above, row.comma) {
        (Some(c), _) if indent_at(&text, c).is_some() && blank(c + 1, from) => from = c,
        (_, Some(c)) if blank(to, c) => to = c + 1,
        (_, Some(c)) | (Some(c), None) => patches.push((c, c + 1, String::new())),
        (None, None) => {}
    }

    let own = indent_at(&text, from).map(str::to_string);
    let indent = match &own {
        Some(own) => own.clone(),
        None => indent_for(container, &text, &rows, at),
    };
    let lines = text[row.start..row.end].lines();
    let commented: Vec<String> = lines.map(|l| format!("// {l}")).collect();
    let mut new = commented.join(&format!("\n{indent}"));
    if own.is_none() {
        from = text[..from].trim_end_matches([' ', '\t']).len();
        new = format!("\n{indent}{new}");
    }
    let rest = past_spaces(&text, to);
    if line_end(&text, to).is_none() && !text[rest..].starts_with("//") {
        // What follows on the line gets its own.
        to = rest;
        new.push('\n');
        new.push_str(&match rows.get(at + 1) {
            Some(_) => indent,
            None => detect_close_indent(container),
        });
    }
    patches.push((from, to, new));
    patched(&text, patches)
}
