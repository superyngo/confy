//! Flow-collection (`{ … }` / `[ … ]`) edits — split out of `yaml/edit.rs`
//! (Task 15, 2026-08-11 audit remediation). Already a clearly delimited
//! section per the original file's own `flow_*`/`*_flow_*` naming.

use super::block::{commit_reparse, entry_key_text, item_key_name, key_colon};
use super::convert::encode_double;
use super::resolve::resolve_in;
use crate::model::document::{MutateError, OnCollision, Target as MutTarget};
use crate::model::node::Seg;
use crate::model::yaml::parse::lex;
use crate::model::yaml::project::{walk, Target};
use crate::model::yaml::syntax::{SyntaxKind, SyntaxNode};

/// `true` if `node` sits inside an inline flow collection (so block-producing
/// edits — block expansion, literal/folded scalars — would break the one line).
pub(crate) fn node_in_flow(node: &SyntaxNode) -> bool {
    node.ancestors()
        .any(|a| matches!(a.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ))
}

/// The verbatim `key: value` texts of a FLOW_MAP's members, in order.
pub(crate) fn flow_map_member_texts(flow: &SyntaxNode) -> Vec<String> {
    flow.children()
        .filter(|c| c.kind() == SyntaxKind::FLOW_ENTRY)
        .map(|e| e.text().to_string())
        .collect()
}

/// A member's `key: value`, spaced so that it also stands on a line of its own
/// (`{"a":1}` needs no space after the `:`, a block entry does).
pub(crate) fn flow_member_line(member: &SyntaxNode) -> String {
    let text = member.text().to_string();
    let after =
        |t: rowan::SyntaxToken<_>| usize::from(t.text_range().end() - member.text_range().start());
    let colon = member
        .children_with_tokens()
        .filter_map(|c| c.into_token())
        .find(|t| t.kind() == SyntaxKind::COLON)
        .map(after);
    match colon.map(|at| text.split_at(at)) {
        Some((key, value)) if !value.trim().is_empty() => {
            format!("{key} {}", value.trim())
        }
        Some(_) => text.trim().to_string(),
        // `{a}`: a key without a value.
        None => format!("{}:", text.trim()),
    }
}

/// The verbatim element texts of a FLOW_SEQ (scalar tokens + nested flow nodes).
pub(crate) fn flow_seq_element_texts(flow: &SyntaxNode) -> Vec<String> {
    flow.children_with_tokens()
        .filter_map(|c| match c {
            rowan::NodeOrToken::Token(t)
                if matches!(
                    t.kind(),
                    SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE
                ) =>
            {
                Some(t.text().to_string())
            }
            rowan::NodeOrToken::Node(n)
                if matches!(n.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ) =>
            {
                Some(n.text().to_string())
            }
            _ => None,
        })
        .collect()
}

/// The `ord`-th element *node* of a FLOW_SEQ — counting scalar tokens **and**
/// nested flow nodes in document order (the same order the projection indexes
/// them), so this maps a path `Seg::Index` to its child. Returns `None` when the
/// element at `ord` is a scalar token (no collection to descend into) or `ord` is
/// out of range. Used by `find_container` to descend a path *through* a flow seq.
pub(crate) fn flow_seq_element_node(flow: &SyntaxNode, ord: usize) -> Option<SyntaxNode> {
    let mut i = 0usize;
    for c in flow.children_with_tokens() {
        match c {
            rowan::NodeOrToken::Token(t)
                if matches!(
                    t.kind(),
                    SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE
                ) =>
            {
                if i == ord {
                    return None; // scalar element: nothing to descend into
                }
                i += 1;
            }
            rowan::NodeOrToken::Node(n)
                if matches!(n.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ) =>
            {
                if i == ord {
                    return Some(n);
                }
                i += 1;
            }
            _ => {}
        }
    }
    None
}

/// A member/element span with its **trailing whitespace excluded**. A plain
/// scalar token swallows the spaces before the closing `}`/`]` — in
/// `{ a: 1, b: 2 }` the last member is `b: 2 ` — so splicing over the raw range
/// (or measuring the collection's padding from it) would eat that padding.
fn trimmed_span(tree_text: &str, range: rowan::TextRange) -> (usize, usize) {
    let start: usize = range.start().into();
    let end: usize = range.end().into();
    let slice = &tree_text[start..end];
    (start, end - (slice.len() - slice.trim_end().len()))
}

/// The spans of a flow collection's members (FLOW_MAP) or elements (FLOW_SEQ),
/// in document order — the same order the projection indexes them.
fn flow_item_spans(tree_text: &str, flow: &SyntaxNode) -> Vec<(usize, usize)> {
    if flow.kind() == SyntaxKind::FLOW_MAP {
        flow.children()
            .filter(|c| c.kind() == SyntaxKind::FLOW_ENTRY)
            .map(|e| trimmed_span(tree_text, e.text_range()))
            .collect()
    } else {
        flow.children_with_tokens()
            .filter_map(|c| match c {
                rowan::NodeOrToken::Token(t)
                    if matches!(
                        t.kind(),
                        SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE
                    ) =>
                {
                    Some(t.text_range())
                }
                rowan::NodeOrToken::Node(n)
                    if matches!(n.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ) =>
                {
                    Some(n.text_range())
                }
                _ => None,
            })
            .map(|r| trimmed_span(tree_text, r))
            .collect()
    }
}

/// The verbatim text of a flow collection's `ord`-th item, **trailing
/// whitespace excluded**. A flow-seq *scalar* element has no `Target` of its
/// own — the projection indexes it as `Target::Element(<the whole FLOW_SEQ>)`,
/// since every edit needs the collection plus an ordinal — so a fragment
/// capture (copy, `$EDITOR`, `Move`) resolving that path would otherwise take
/// the entire `[ … ]` and nest the collection into its own element.
pub(crate) fn flow_item_text(flow: &SyntaxNode, ord: usize) -> Option<String> {
    let root = flow.ancestors().last().unwrap_or_else(|| flow.clone());
    let text = root.to_string();
    let (s, e) = flow_item_spans(&text, flow).into_iter().nth(ord)?;
    Some(text[s..e].to_string())
}

/// The author's own inner spacing of a flow collection, so a rebuild re-emits
/// their style instead of a canonical `{a, b}`: the padding after the opener,
/// the padding before the closer, and the member separator (`, ` / `,`).
struct FlowStyle {
    open: String,
    sep: String,
    close: String,
}

fn flow_style(tree_text: &str, flow: &SyntaxNode, spans: &[(usize, usize)]) -> FlowStyle {
    // Inner bounds: just inside the delimiters (an unterminated collection keeps
    // the node's own end). Nested collections are child nodes, so only this
    // collection's own delimiters are direct token children.
    let mut inner_start: usize = flow.text_range().start().into();
    let mut inner_end: usize = flow.text_range().end().into();
    for c in flow.children_with_tokens() {
        if let rowan::NodeOrToken::Token(t) = &c {
            match t.kind() {
                SyntaxKind::L_BRACE | SyntaxKind::L_BRACK => {
                    inner_start = t.text_range().end().into()
                }
                SyntaxKind::R_BRACE | SyntaxKind::R_BRACK => {
                    inner_end = t.text_range().start().into()
                }
                _ => {}
            }
        }
    }
    let slice = |a: usize, b: usize| tree_text.get(a..b).unwrap_or("").to_string();
    let sep = match (spans.first(), spans.get(1)) {
        (Some(first), Some(second)) => {
            let gap = slice(first.1, second.0);
            // A gap with no comma means the source is not a comma list; don't
            // propagate it as a separator.
            if gap.contains(',') {
                gap
            } else {
                ", ".to_string()
            }
        }
        _ => ", ".to_string(),
    };
    FlowStyle {
        open: spans
            .first()
            .map(|s| slice(inner_start, s.0))
            .unwrap_or_default(),
        sep,
        close: spans
            .last()
            .map(|s| slice(s.1, inner_end))
            .unwrap_or_default(),
    }
}

/// Re-emit a flow collection from member texts and splice it over `flow`'s
/// range, keeping the author's inner spacing (`flow_style`).
pub(crate) fn rebuild_flow(
    tree: &SyntaxNode,
    flow: &SyntaxNode,
    members: &[String],
) -> Result<(), MutateError> {
    let full = tree.to_string();
    let style = flow_style(&full, flow, &flow_item_spans(&full, flow));
    let items: Vec<&str> = members.iter().map(|m| m.trim()).collect();
    let inner = if items.is_empty() {
        String::new()
    } else {
        format!("{}{}{}", style.open, items.join(&style.sep), style.close)
    };
    let text = if flow.kind() == SyntaxKind::FLOW_MAP {
        format!("{{{inner}}}")
    } else {
        format!("[{inner}]")
    };
    let start: usize = flow.text_range().start().into();
    let end: usize = flow.text_range().end().into();
    let new_doc = format!("{}{}{}", &full[..start], text, &full[end..]);
    commit_reparse(tree, &new_doc, MutateError::Illegal)
}

/// Refuse a fragment that carries a `#` comment: on a flow collection's one line
/// it would swallow everything after it.
fn refuse_comment(fragment: &str) -> Result<(), MutateError> {
    let text = format!("{}\n", fragment.trim());
    // By token: `x, y # c` alone is not a document, but its comment is still one.
    if lex(&text).iter().any(|(k, _)| *k == SyntaxKind::COMMENT) {
        return Err(MutateError::Unsupported);
    }
    Ok(())
}

/// Is `text` a quoted scalar, a collection, or an anchor, alias or tag?
fn not_plain(text: &str) -> bool {
    text.starts_with(['"', '\'', '[', '{', '&', '*', '!'])
}

/// Is `text`, a key or a value, a plain scalar that cannot stand inside
/// `{…}`/`[…]`? A flow indicator ends one there, and a leading `?` or `:` reads
/// as a key or a value mark.
fn splits_in_flow(text: &str) -> bool {
    !not_plain(text) && (text.starts_with(['?', ':']) || text.contains([',', '{', '}', '[', ']']))
}

/// Does a one-line row (`key: value`, or a bare value) split in a flow collection?
pub(crate) fn row_splits(row: &str) -> bool {
    match row_colon(row) {
        Some(c) => splits_in_flow(&row[..c]) || splits_in_flow(row[c + 1..].trim()),
        None => splits_in_flow(row),
    }
}

/// `text`, a key or a value, as a flow collection can hold it: double-quoted when
/// it is a plain scalar that would split, or holds a `?`, which PyYAML does not
/// read there. What is not plain stays as it is; [`one_item`] judges it.
pub(crate) fn flow_scalar(text: &str) -> String {
    if splits_in_flow(text) || !not_plain(text) && text.contains('?') {
        format!("\"{}\"", encode_double(text.trim()))
    } else {
        text.to_string()
    }
}

/// The key/value colon of a one-line row. Quotes and brackets inside a plain key
/// (`a{: 1`) are text, which `key_colon` would take for structure.
fn row_colon(row: &str) -> Option<usize> {
    if not_plain(row) {
        return key_colon(row);
    }
    row.match_indices(':')
        .map(|(i, _)| i)
        .find(|i| matches!(row.as_bytes().get(i + 1), None | Some(b' ' | b'\t')))
}

/// A row (`key: value`, or a bare value) as one flow item; the flag says keyed.
fn flow_row(row: &str) -> (String, bool) {
    match row_colon(row) {
        Some(c) => {
            let value = row[c + 1..].trim_start();
            let gap = &row[c + 1..row.len() - value.len()];
            let (key, value) = (flow_scalar(&row[..c]), flow_scalar(value));
            (format!("{key}:{gap}{value}"), true)
        }
        None => (flow_scalar(row), false),
    }
}

/// Refuse `item` when a flow collection would read it as several items, or close
/// on it. The reparse cannot tell: `[a, b]` is as valid as `["a, b"]`.
pub(crate) fn one_item(item: &str) -> Result<(), MutateError> {
    use SyntaxKind::*;
    let mut depth = 0usize;
    for (kind, _) in lex(&format!("[{item}\n")) {
        match kind {
            L_BRACK | L_BRACE => depth += 1,
            R_BRACK | R_BRACE if depth > 1 => depth -= 1,
            R_BRACK | R_BRACE => depth = 0,
            COMMA if depth == 1 => depth = 0,
            // An empty block scalar (`k: >-`) needs lines of its own.
            BLOCK_HEADER => return Err(MutateError::Unsupported),
            _ => {}
        }
        if depth == 0 {
            return Err(MutateError::Illegal(format!(
                "`{item}` is not one value: put it in quotes"
            )));
        }
    }
    Ok(())
}

/// Replace a flow-map member (`FLOW_ENTRY`) with `fragment`, keeping it inline.
pub(crate) fn replace_flow_entry(
    tree: &SyntaxNode,
    member: &SyntaxNode,
    fragment: &str,
) -> Result<(), MutateError> {
    refuse_comment(fragment)?;
    let frag = fragment.trim();
    if frag.contains('\n') {
        return Err(MutateError::Unsupported);
    }
    // A keyed `k: v` fragment is used as-is; a bare value re-uses the member's key.
    let new_text = match flow_row(frag) {
        (row, true) => row,
        (value, false) => format!("{}: {value}", entry_key_text(member)),
    };
    one_item(&new_text)?;
    let full = tree.to_string();
    // Splice over the member's span *without* its trailing whitespace, so the
    // collection's closing padding (`{ a: 1, b: 2 }`) survives the rewrite.
    let (start, end) = trimmed_span(&full, member.text_range());
    let new_doc = format!("{}{}{}", &full[..start], new_text, &full[end..]);
    commit_reparse(tree, &new_doc, MutateError::Illegal)
}

/// The byte ranges that remove items `ords` from a flow collection, each with one
/// separator: the one after it, or the one before it when nothing after it survives.
pub(crate) fn flow_item_cuts(
    tree_text: &str,
    flow: &SyntaxNode,
    ords: &[usize],
) -> Result<Vec<(usize, usize)>, MutateError> {
    let spans = flow_item_spans(tree_text, flow);
    if ords.iter().any(|&o| o >= spans.len()) {
        return Err(MutateError::NotFound);
    }
    let gone: std::collections::HashSet<usize> = ords.iter().copied().collect();
    let Some(last_kept) = (0..spans.len()).rev().find(|i| !gone.contains(i)) else {
        // Nothing survives: empty the brackets, padding included.
        let r = flow.text_range();
        let (start, end) = (usize::from(r.start()), usize::from(r.end()));
        return Ok(vec![(start + 1, end - 1)]);
    };
    let mut cuts: Vec<(usize, usize)> = gone
        .iter()
        .filter(|&&i| i < last_kept)
        .map(|&i| (spans[i].0, spans[i + 1].0))
        .collect();
    if last_kept + 1 < spans.len() {
        cuts.push((spans[last_kept].1, spans[spans.len() - 1].1));
    }
    Ok(cuts)
}

/// Replace the `ord`-th element of a FLOW_SEQ with `fragment`, keeping the
/// `[…]` inline. A keyed fragment becomes a one-key map, as on insert.
pub(crate) fn replace_flow_seq_element(
    tree: &SyntaxNode,
    flow: &SyntaxNode,
    ord: usize,
    fragment: &str,
) -> Result<(), MutateError> {
    refuse_comment(fragment)?;
    // The inline editor may hand back a `- value` element fragment; strip the dash.
    let frag = fragment.trim();
    let frag = frag.strip_prefix("- ").unwrap_or(frag).trim();
    if frag.contains('\n') {
        return Err(MutateError::Unsupported);
    }
    let (row, keyed) = flow_row(frag);
    one_item(&row)?;
    let elem = if keyed { format!("{{{row}}}") } else { row };
    // Splice over the element's own span (trailing whitespace excluded) rather
    // than rebuilding the whole `[…]`, so an untouched element round-trips and
    // the collection's padding and separators are left exactly as authored.
    let full = tree.to_string();
    let (start, end) = *flow_item_spans(&full, flow)
        .get(ord)
        .ok_or(MutateError::NotFound)?;
    let new_doc = format!("{}{}{}", &full[..start], elem, &full[end..]);
    commit_reparse(tree, &new_doc, MutateError::Illegal)
}

/// `buffer`, about to be written over the Block at `path`. In place of a
/// FLOW_SEQ element, each `k: v` in it gets the braces a one-key map needs here;
/// commas in the buffer keep separating items. Anywhere else it stays as it is.
pub(crate) fn fit_block_text(tree: &SyntaxNode, path: &[Seg], buffer: &str) -> String {
    let (_, idx) = walk(tree, "");
    let in_flow_seq = matches!(path.last(), Some(Seg::Index(_)))
        && matches!(
            resolve_in(&idx, path),
            Some(Target::Element(n)) if matches!(n.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ)
        );
    if !in_flow_seq || buffer.contains('\n') {
        return buffer.to_string();
    }
    let mut items = vec![String::new()];
    let mut depth = 0usize;
    // Lexed behind a bracket, so that `,` and `]` are marks and not text.
    for (kind, text) in lex(&format!("[{buffer}\n")).into_iter().skip(1) {
        match kind {
            SyntaxKind::L_BRACK | SyntaxKind::L_BRACE => depth += 1,
            SyntaxKind::R_BRACK | SyntaxKind::R_BRACE => depth = depth.saturating_sub(1),
            SyntaxKind::COMMENT => return buffer.to_string(),
            SyntaxKind::COMMA if depth == 0 => {
                items.push(String::new());
                continue;
            }
            SyntaxKind::NEWLINE => continue,
            _ => {}
        }
        items.last_mut().expect("starts with one").push_str(&text);
    }
    let fit = |item: &String| {
        let row = item.trim();
        if row_colon(row).is_none() {
            return item.clone();
        }
        let lead = &item[..item.len() - item.trim_start().len()];
        format!("{lead}{{{row}}}")
    };
    items.iter().map(fit).collect::<Vec<_>>().join(",")
}

/// Insert a new member/element into a flow collection at `target`.
///
/// `suggested_key` names the key synthesized for a bare value landed in a
/// FLOW_MAP (`<arrayKey>_<index>` for a moved scalar array element); `None`
/// keeps the generic `placeholder`.
pub(crate) fn insert_flow(
    tree: &SyntaxNode,
    flow: &SyntaxNode,
    target: &MutTarget,
    fragment: &str,
    suggested_key: Option<&str>,
    on_collision: OnCollision,
) -> Result<(), MutateError> {
    refuse_comment(fragment)?;
    // A sequence element leaves its dash behind. What needs a second line, or a
    // dash, has no place here.
    let frag = fragment.trim();
    let frag = frag.strip_prefix("- ").unwrap_or(frag).trim();
    if frag.contains('\n') || frag == "-" || frag.starts_with("- ") {
        return Err(MutateError::Unsupported);
    }
    let (row, keyed) = flow_row(frag);
    one_item(&row)?;
    if flow.kind() == SyntaxKind::FLOW_MAP {
        // Build a single-line `key: value` member; a bare value gets a
        // suggested-or-placeholder key.
        let member = if keyed {
            row
        } else {
            let key = flow_scalar(suggested_key.unwrap_or("placeholder"));
            format!("{key}: {row}")
        };
        let mut members = flow_map_member_texts(flow);
        let new_key = item_key_name(&member);
        let mut final_member = member;
        if let Some(key) = &new_key {
            let existing: Vec<String> = members.iter().filter_map(|m| item_key_name(m)).collect();
            if existing.iter().any(|k| k == key) {
                match on_collision {
                    OnCollision::Cancel => return Err(MutateError::Collision(key.clone())),
                    OnCollision::Overwrite => {
                        if let Some(ci) = members
                            .iter()
                            .position(|m| item_key_name(m).as_deref() == Some(key))
                        {
                            members.remove(ci);
                        }
                    }
                    OnCollision::Rename => {
                        let colon = key_colon(&final_member).unwrap_or(final_member.len());
                        let candidate = crate::model::node::next_available_key(key, |c| {
                            existing.iter().any(|k| k == c)
                        });
                        let candidate = flow_scalar(&candidate);
                        final_member = format!("{candidate}{}", &final_member[colon..]);
                    }
                }
            }
        }
        let idx = target.index.min(members.len());
        members.insert(idx, final_member);
        rebuild_flow(tree, flow, &members)
    } else {
        // A keyed row keeps its key in a one-key map, as in the other formats.
        let elem = if keyed { format!("{{{row}}}") } else { row };
        let mut elems = flow_seq_element_texts(flow);
        let idx = target.index.min(elems.len());
        elems.insert(idx, elem);
        rebuild_flow(tree, flow, &elems)
    }
}
