//! `Mutation::ConvertKind` for YAML: container flow/block toggling and
//! scalar notation conversion — split out of `yaml/edit.rs` (Task 15,
//! 2026-08-11 audit remediation).

use super::block::{commit_reparse, entry_has_opaque_value, entry_key_text};
use super::flow::{flow_member_line, node_in_flow, one_item, row_splits};
use super::resolve::resolve_in;
use super::rows::{entry_column, replace_entry};
use crate::model::document::MutateError;
use crate::model::node::{NodeKind, ScalarType, Seg};
use crate::model::yaml::project::{trailing_comment_of_entry, Target, YamlIndex};
use crate::model::yaml::syntax::{SyntaxKind, SyntaxNode};

pub(crate) fn convert_kind(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    target: crate::model::document::KindTarget,
) -> Result<(), MutateError> {
    use crate::model::document::KindTarget as KT;
    match target {
        KT::Flow | KT::Block => convert_container(tree, idx, path, target),
        KT::StringPlain
        | KT::StringSingle
        | KT::StringDouble
        | KT::StringLiteralBlock
        | KT::StringFolded => convert_string(tree, idx, path, target),
        KT::IntDecimal | KT::IntHex | KT::IntOctal => convert_int(tree, idx, path, target),
        KT::FloatPlain | KT::FloatExponent => convert_float(tree, idx, path, target),
        _ => Err(MutateError::Unsupported),
    }
}

/// Resolve `path` to the MAP_ENTRY / SEQ_ENTRY node carrying the value, plus the
/// value-content child node (VALUE / MAPPING / SEQUENCE / FLOW_MAP / FLOW_SEQ /
/// BLOCK_SCALAR). Rejects opaque-valued entries (read-only).
/// Find the first PLAIN scalar token under `value` — the numeric leaf of an
/// int/float entry. `Unsupported` if there is none.
pub(crate) fn first_plain_token(
    value: &SyntaxNode,
) -> Result<crate::model::yaml::syntax::SyntaxToken, MutateError> {
    value
        .descendants_with_tokens()
        .find_map(|el| match el {
            rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::PLAIN => Some(t),
            _ => None,
        })
        .ok_or(MutateError::Unsupported)
}

pub(crate) fn resolve_value_node(
    idx: &YamlIndex,
    path: &[Seg],
) -> Result<(SyntaxNode, SyntaxNode), MutateError> {
    let entry = match resolve_in(idx, path).ok_or(MutateError::NotFound)? {
        // An *item* of a flow seq shares the whole FLOW_SEQ as its target and is
        // addressed by the path's trailing ordinal, so the resolved node is the
        // collection, not the item. Converting it here would retarget the edit
        // at the parent sequence; an item of a one-line collection has no
        // block-layout or block-scalar form anyway (`kind_options` offers none).
        Target::Element(e) if e.kind() == SyntaxKind::FLOW_SEQ => {
            return Err(MutateError::Unsupported);
        }
        Target::MapEntry(e) | Target::Element(e) => e,
        _ => return Err(MutateError::Unsupported),
    };
    if entry_has_opaque_value(&entry) {
        return Err(MutateError::Unsupported);
    }
    let value = entry
        .children()
        .find(|c| {
            matches!(
                c.kind(),
                SyntaxKind::MAPPING
                    | SyntaxKind::SEQUENCE
                    | SyntaxKind::FLOW_MAP
                    | SyntaxKind::FLOW_SEQ
                    | SyntaxKind::VALUE
                    | SyntaxKind::BLOCK_SCALAR
            )
        })
        .ok_or(MutateError::NotFound)?;
    Ok((entry, value))
}

/// Splice the one-line `new_value` over the value node's text range in the whole
/// document and reparse atomically as one splice.
pub(crate) fn splice_value_text(
    tree: &SyntaxNode,
    value: &SyntaxNode,
    new_value: &str,
) -> Result<(), MutateError> {
    let new_doc = with_value_text(&tree.to_string(), value, new_value, None, "");
    commit_reparse(tree, &new_doc, MutateError::Illegal)
}

/// The document `full` with `head` (and, for a block scalar, `body`) in place of
/// `value`. `below` is what the old value's range held besides the value: whole
/// lines, which go under the new one.
fn with_value_text(
    full: &str,
    value: &SyntaxNode,
    head: &str,
    body: Option<&str>,
    below: &str,
) -> String {
    let start: usize = value.text_range().start().into();
    let end: usize = value.text_range().end().into();
    let old = &full[start..end];
    let line_end = |from: usize| {
        let at = full[from..].find('\n').map_or(full.len(), |i| from + i);
        at - usize::from(full[from..at].ends_with('\r'))
    };
    let eol = if full[line_end(start)..].starts_with('\r') {
        "\r\n"
    } else {
        "\n"
    };
    // `tail` is the spacing and `#` comment after the scalar. The parser puts
    // the spacing inside the value node, and a block scalar's comment on its
    // header line; `resume` is where the untouched text continues.
    let header = value
        .descendants_with_tokens()
        .filter_map(|el| el.into_token())
        .find(|t| t.kind() == SyntaxKind::BLOCK_HEADER);
    let (tail, resume) = if let Some(header) = header {
        (&full[start + header.text().len()..line_end(start)], end)
    } else {
        let spacing = start + old.trim_end().len();
        if !full[spacing..end].contains('\n')
            && full[end..line_end(end)].trim_start().starts_with('#')
        {
            (&full[spacing..line_end(end)], line_end(end))
        } else {
            (full[spacing..end].trim_end_matches(['\r', '\n']), end)
        }
    };
    let mut new = match body {
        // A comment is only legal on the header line.
        Some(_) => format!("{head}{}", tail.trim_end()),
        None => format!("{head}{tail}"),
    };
    if let Some(body) = body.filter(|b| !b.is_empty()) {
        new.push_str(eol);
        let body = body.strip_suffix('\n').unwrap_or(body);
        new.push_str(&body.replace('\n', eol));
    }
    // A final newline that is text has to be there, even at the end of the file.
    let needs_break = body.is_some() && !head.ends_with('-') && resume == full.len();
    if old.ends_with('\n') || !below.is_empty() || needs_break {
        new.push_str(eol);
    }
    format!("{}{new}{below}{}", &full[..start], &full[resume..])
}

pub(crate) fn convert_container(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    target: crate::model::document::KindTarget,
) -> Result<(), MutateError> {
    use crate::model::document::KindTarget as KT;
    let (entry, value) = resolve_value_node(idx, path)?;

    // A member sitting *inside* an inline flow collection can't be block-expanded
    // (it would break the one line); reject. The flow collection as a whole is
    // converted via its own block-level entry, which is not in-flow.
    if node_in_flow(&entry) {
        return Err(MutateError::Unsupported);
    }

    // Locate the actual collection node (FLOW_MAP/FLOW_SEQ/MAPPING/SEQUENCE):
    // it may be the value itself or a VALUE-wrapped flow collection.
    let coll = if matches!(
        value.kind(),
        SyntaxKind::MAPPING | SyntaxKind::SEQUENCE | SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ
    ) {
        value.clone()
    } else {
        value
            .children()
            .find(|c| {
                matches!(
                    c.kind(),
                    SyntaxKind::FLOW_MAP
                        | SyntaxKind::FLOW_SEQ
                        | SyntaxKind::MAPPING
                        | SyntaxKind::SEQUENCE
                )
            })
            .ok_or(MutateError::Unsupported)?
    };

    let is_flow = matches!(coll.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ);
    let is_map = matches!(coll.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::MAPPING);

    match target {
        KT::Flow if is_flow => return Err(MutateError::Unsupported),
        KT::Block if !is_flow => return Err(MutateError::Unsupported),
        _ => {}
    }

    // Build the new entry text and splice over the whole entry — block ↔ flow
    // changes the value's *line layout*, so a value-only splice would leave a
    // dangling `key:` line or stray space.
    let indent = entry_column(&entry);
    let is_map_entry = entry.kind() == SyntaxKind::MAP_ENTRY;
    let key_prefix = if is_map_entry {
        format!("{}{}", " ".repeat(indent), entry_key_text(&entry))
    } else {
        // Seq element: the `- ` is the prefix; the collection is its value.
        format!("{}-", " ".repeat(indent))
    };

    let new_entry_text = if target == KT::Flow {
        // Block → flow: reject comments / block scalars / multi-line members.
        // Scan the whole entry — a standalone comment in the block body attaches
        // to the outer entry, not the inner collection node. Checked (and
        // reported) separately since they're distinct causes.
        if entry
            .descendants_with_tokens()
            .any(|el| el.kind() == SyntaxKind::COMMENT)
        {
            return Err(MutateError::Illegal(
                "cannot collapse container with comments to flow".into(),
            ));
        }
        if entry
            .descendants_with_tokens()
            .any(|el| el.kind() == SyntaxKind::BLOCK_SCALAR)
        {
            return Err(MutateError::Illegal(
                "cannot collapse container to flow: a literal (|) or folded (>) block scalar can't be written on one line".into(),
            ));
        }
        let members = flow_members_from_block(&coll, is_map)?;
        let inner = members.join(", ");
        let flow = if is_map {
            format!("{{{inner}}}")
        } else {
            format!("[{inner}]")
        };
        if is_map_entry {
            format!("{key_prefix}: {flow}\n")
        } else {
            format!("{key_prefix} {flow}\n")
        }
    } else {
        // Flow → block. A comment behind the collection stays on the first line.
        let tail = trailing_comment_of_entry(&entry).map_or_else(String::new, |c| format!("  {c}"));
        let child_indent = indent + 2;
        let members = block_members_from_flow(&coll, is_map)?;
        if members.is_empty() {
            return Err(MutateError::Illegal(
                "cannot expand empty flow collection".into(),
            ));
        }
        let mut body = String::new();
        for m in &members {
            let line = if is_map {
                format!("{}{}\n", " ".repeat(child_indent), m)
            } else {
                format!("{}- {}\n", " ".repeat(child_indent), m)
            };
            body.push_str(&line);
        }
        if is_map_entry {
            format!("{key_prefix}:{tail}\n{body}")
        } else if is_map && tail.is_empty() {
            // Seq element holding a map: compact `- key: v` form — the first
            // member rides the dash line, the rest align under it. (An empty
            // dash line then an indented map parses fine but reads as a stray
            // blank line, so emit the canonical compact block mapping.)
            let mut s = format!("{key_prefix} {}\n", members[0]);
            for m in &members[1..] {
                s.push_str(&format!("{}{}\n", " ".repeat(child_indent), m));
            }
            s
        } else {
            // Seq element holding a nested sequence, `-\n  - ...`, or a map whose
            // comment needs the dash line.
            format!("{key_prefix}{tail}\n{body}")
        }
    };

    replace_entry(tree, &entry, &new_entry_text, MutateError::Illegal)
}

/// Build single-line flow members from a block collection's entries.
/// Map members are `key: value`; sequence members are bare `value`. Rejects a
/// member whose own text spans multiple lines.
pub(crate) fn flow_members_from_block(
    coll: &SyntaxNode,
    is_map: bool,
) -> Result<Vec<String>, MutateError> {
    let entry_kind = if is_map {
        SyntaxKind::MAP_ENTRY
    } else {
        SyntaxKind::SEQ_ENTRY
    };
    let mut out = Vec::new();
    for entry in coll.children().filter(|n| n.kind() == entry_kind) {
        let text = entry.text().to_string();
        let trimmed = text.trim();
        if trimmed.contains('\n') {
            return Err(MutateError::Illegal(
                "cannot collapse container with multi-line members to flow".into(),
            ));
        }
        // A bare plain-style value that's unsafe inside `{…}`/`[…]` (contains a
        // flow indicator, e.g. a comma) would silently truncate on reparse and
        // spawn a bogus sibling key — YAML flow context forbids an unescaped
        // `,{}[]` in a plain scalar even though block context allows it freely.
        // Reject the whole conversion rather than silently reformatting the
        // member to a quoted style behind the user's back; they can quote it
        // themselves first (`K` on that value → single/double) and retry.
        if let Some(content) = entry_plain_value(&entry) {
            if !flow_plain_safe(&content) {
                return Err(MutateError::Illegal(if is_map {
                    format!(
                        "cannot collapse container to flow: \"{}\" is a plain string containing a flow-unsafe character (, {{ }} [ ]) — quote it first",
                        entry_key_text(&entry)
                    )
                } else {
                    format!(
                        "cannot collapse container to flow: plain element {content:?} contains a flow-unsafe character (, {{ }} [ ]) — quote it first"
                    )
                }));
            }
        }
        // Strip the leading `- ` of a sequence element.
        let row = trimmed.strip_prefix("- ").filter(|_| !is_map);
        let row = row.unwrap_or(trimmed);
        // The same goes for a key, and for the first pair of a `- key: value` item.
        if row_splits(row) {
            return Err(MutateError::Illegal(format!(
                "cannot collapse container to flow: quote the key or value in `{row}` first — , {{ }} [ ] or a leading ? or : is not safe there"
            )));
        }
        one_item(row)?;
        out.push(row.to_string());
    }
    Ok(out)
}

/// Build block members (each a single-line `key: value` or bare value) from a
/// flow collection by reusing the projection, which already parses flow members.
pub(crate) fn block_members_from_flow(
    coll: &SyntaxNode,
    is_map: bool,
) -> Result<Vec<String>, MutateError> {
    if is_map {
        return Ok(coll
            .children()
            .filter(|c| c.kind() == SyntaxKind::FLOW_ENTRY)
            .map(|c| flow_member_line(&c))
            .collect());
    }
    // Re-derive the members from the flow source between the braces/brackets.
    let src = coll.text().to_string();
    let inner = src.trim();
    let inner = inner
        .strip_prefix('{')
        .or_else(|| inner.strip_prefix('['))
        .unwrap_or(inner);
    let inner = inner
        .strip_suffix('}')
        .or_else(|| inner.strip_suffix(']'))
        .unwrap_or(inner);
    let inner = inner.trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    // Split on **top-level** commas (depth-aware): a nested `{…}`/`[…]` element
    // (an `[A/F]`/`[T/F]` inside this flow collection) is kept verbatim as one
    // member, so block-expanding the outer container leaves the inner flow form
    // intact — the symmetric inverse of `[A/B]`-nested-`[T/F]` → `[A/F]`.
    let members: Vec<String> = split_top_level_commas(inner)
        .into_iter()
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty())
        .collect();
    Ok(members)
}

/// Split a flow collection's inner text on commas that sit at brace/bracket depth
/// 0 and outside quotes — so a nested `{…}`/`[…]` element (whose own commas are
/// nested) stays a single member.
pub(crate) fn split_top_level_commas(inner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut start = 0usize;
    for (i, c) in inner.char_indices() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '{' | '[' if !in_single && !in_double => depth += 1,
            '}' | ']' if !in_single && !in_double => depth -= 1,
            ',' if depth == 0 && !in_single && !in_double => {
                out.push(inner[start..i].to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(inner[start..].to_string());
    out
}

pub(crate) fn convert_string(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    target: crate::model::document::KindTarget,
) -> Result<(), MutateError> {
    use crate::model::document::KindTarget as KT;
    let (entry, value) = resolve_value_node(idx, path)?;
    let indent = entry_column(&entry);

    // A literal/folded block scalar is multi-line — illegal for a member inside an
    // inline flow collection.
    if node_in_flow(&entry) && matches!(target, KT::StringLiteralBlock | KT::StringFolded) {
        return Err(MutateError::Illegal(
            "cannot use a block scalar inside an inline flow collection".into(),
        ));
    }

    let (content, below) = decode_text(&entry, &value)?;
    // `"\0"` and the like exist only in double quotes.
    if value.text().to_string().starts_with('"')
        && !matches!(target, KT::StringDouble)
        && content.contains(|c| yaml_unprintable(c) && !matches!(c, '\n' | '\t'))
    {
        return Err(MutateError::Illegal(
            "content holds a character only a double-quoted string can write".into(),
        ));
    }
    if matches!(target, KT::StringPlain | KT::StringSingle) && content.contains('\n') {
        return Err(MutateError::Illegal(
            "text with a line break (a final one counts) needs double quotes or a block".into(),
        ));
    }

    let (head, body) = match target {
        KT::StringPlain => {
            // Inside a flow collection, a flow indicator character (`,{}[]`)
            // can't survive unquoted anywhere in the scalar — stricter than
            // block context, which only forbids one when leading.
            let safe = if node_in_flow(&entry) {
                flow_plain_safe(&content)
            } else {
                plain_safe(&content)
            };
            if !safe {
                return Err(MutateError::Illegal(
                    "content cannot be represented as a plain scalar".into(),
                ));
            }
            (content.clone(), None)
        }
        KT::StringSingle => (format!("'{}'", content.replace('\'', "''")), None),
        KT::StringDouble => (format!("\"{}\"", encode_double(&content)), None),
        _ => {
            let marker = if target == KT::StringFolded { '>' } else { '|' };
            let (head, body) = encode_block(&content, indent, marker);
            (head, Some(body))
        }
    };
    // A comment under a block scalar can be as deep as a new block's text.
    let below: String = below
        .split_inclusive('\n')
        .map(|l| match l.trim_start() {
            "" => l.to_string(),
            comment => format!("{}{comment}", " ".repeat(indent)),
        })
        .collect();
    let new_doc = with_value_text(&tree.to_string(), &value, &head, body.as_deref(), &below);

    // What follows the value can become part of it: read it back.
    let green = crate::model::yaml::parse::parse(&new_doc).map_err(MutateError::Illegal)?;
    let (_, new_idx) = crate::model::yaml::project::walk(&SyntaxNode::new_root(green), "");
    let (new_entry, new_value) = resolve_value_node(&new_idx, path)?;
    if decode_text(&new_entry, &new_value)?.0 != content {
        return Err(MutateError::Illegal(
            "the text would read differently in this style".into(),
        ));
    }
    commit_reparse(tree, &new_doc, MutateError::Illegal)
}

/// The text of `entry`'s string `value`, and the lines below it that a block
/// scalar's node holds without being its text.
fn decode_text(entry: &SyntaxNode, value: &SyntaxNode) -> Result<(String, String), MutateError> {
    let block = value
        .descendants()
        .find(|n| n.kind() == SyntaxKind::BLOCK_SCALAR);
    let Some(block) = block else {
        return Ok((decode_string_value(value)?, String::new()));
    };
    let raw = block.text().to_string();
    let (content, below) = decode_block(&raw, entry_column(entry));
    Ok((content, below.to_string()))
}

/// Decode the value node of a string that is not a block scalar.
pub(crate) fn decode_string_value(value: &SyntaxNode) -> Result<String, MutateError> {
    // Find the scalar token.
    let tok = value
        .descendants_with_tokens()
        .find_map(|el| match el {
            rowan::NodeOrToken::Token(t)
                if matches!(
                    t.kind(),
                    SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE
                ) =>
            {
                Some(t)
            }
            _ => None,
        })
        .ok_or(MutateError::Unsupported)?;
    let text = tok.text();
    Ok(match tok.kind() {
        SyntaxKind::SINGLE => {
            let inner = text
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .unwrap_or(text);
            inner.replace("''", "'")
        }
        SyntaxKind::DOUBLE => {
            let inner = text
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(text);
            decode_double(inner)
        }
        // Inside a flow collection the PLAIN token runs up to the `,`.
        _ => text.trim_end().to_string(),
    })
}

/// Decode a block scalar's raw text (header line included), and return with it
/// the lines that are not part of the text: blank lines and comments below it.
/// `parent_column` is the column of the key or `-` the scalar belongs to.
pub(crate) fn decode_block(raw: &str, parent_column: usize) -> (String, &str) {
    let Some((header, body)) = raw.split_once('\n') else {
        return (String::new(), "");
    };
    let header = header.split_whitespace().next().unwrap_or("");
    let spaces = |l: &str| l.len() - l.trim_start_matches(' ').len();
    let indent = match header.chars().find_map(|c| c.to_digit(10)) {
        Some(n) => parent_column + n as usize,
        None => body
            .lines()
            .find(|l| spaces(l) < l.len())
            .map_or(usize::MAX, spaces),
    };
    // A shallower line cannot be text: it is a comment, and it ends the scalar.
    let text_end = body
        .split_inclusive('\n')
        .take_while(|l| l.trim().is_empty() || spaces(l) >= indent)
        .map(str::len)
        .sum();
    let (body, rest) = body.split_at(text_end);
    let lines: Vec<&str> = body.lines().map(|l| &l[spaces(l).min(indent)..]).collect();
    let kept = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    let mut out = if header.starts_with('>') {
        fold_lines(&lines[..kept])
    } else {
        lines[..kept].join("\n")
    };
    // Line breaks after the last text line: all, one or none of them stay.
    let mut breaks = lines.len() - kept + usize::from(kept > 0);
    if !body.ends_with('\n') {
        breaks = breaks.saturating_sub(1);
    }
    if header.contains('+') {
        out.push_str(&"\n".repeat(breaks));
        return (out, rest);
    }
    if !header.contains('-') && kept > 0 && breaks > 0 {
        out.push('\n');
    }
    let text_len: usize = body.split_inclusive('\n').take(kept).map(str::len).sum();
    (
        out,
        &raw[raw.len() - rest.len() - (body.len() - text_len)..],
    )
}

/// Fold a `>` scalar's lines: one line break between two plain lines is a space,
/// blank lines are breaks, and a further-indented line keeps its own breaks.
fn fold_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut prev: Option<&str> = None;
    let mut blanks = 0;
    for line in lines {
        if line.is_empty() {
            blanks += 1;
            continue;
        }
        let deeper = |l: &str| l.starts_with([' ', '\t']);
        match prev {
            Some(p) if deeper(p) || deeper(line) => blanks += 1,
            Some(_) if blanks == 0 => out.push(' '),
            _ => {}
        }
        out.push_str(&"\n".repeat(blanks));
        out.push_str(line);
        blanks = 0;
        prev = Some(line);
    }
    out
}

/// Encode `content` as a literal (`|`) or folded (`>`) block scalar of the key or
/// `-` at column `indent`, as `(header, body)`. The header says which final line
/// breaks are text (`-` none, `+` all), and how deep the text sits when it starts
/// with a space of its own.
fn encode_block(content: &str, indent: usize, marker: char) -> (String, String) {
    let text = content.trim_end_matches('\n');
    let breaks = content.len() - text.len();
    let digit = if text.trim_start_matches('\n').starts_with(' ') {
        "2"
    } else {
        ""
    };
    let chomp = match breaks {
        0 => "-",
        1 if !text.is_empty() => "",
        _ => "+",
    };
    let deeper = |l: &str| l.starts_with([' ', '\t']);
    let mut body = String::new();
    let mut prev: Option<&str> = None;
    let mut blanks = 0;
    for line in text.split('\n') {
        if line.is_empty() {
            blanks += 1;
            continue;
        }
        // A single break between two plain lines would fold into a space.
        if marker == '>' && prev.is_some_and(|p| !deeper(p) && !deeper(line)) {
            blanks += 1;
        }
        body.push_str(&"\n".repeat(blanks));
        body.push_str(&" ".repeat(indent + 2));
        body.push_str(line);
        body.push('\n');
        blanks = 0;
        prev = Some(line);
    }
    let blank_lines = if text.is_empty() {
        breaks
    } else {
        breaks.saturating_sub(1)
    };
    body.push_str(&"\n".repeat(blank_lines));
    (format!("{marker}{digit}{chomp}"), body)
}

/// A string is plain-safe if it needs no quoting: non-empty, no leading YAML
/// indicator, no `: ` / ` #`, no leading/trailing whitespace, no newline.
pub(crate) fn plain_safe(s: &str) -> bool {
    if s.is_empty() || s.contains('\n') {
        return false;
    }
    if s != s.trim() {
        return false;
    }
    if let Some(first) = s.chars().next() {
        if matches!(
            first,
            '-' | '?'
                | ':'
                | ','
                | '['
                | ']'
                | '{'
                | '}'
                | '#'
                | '&'
                | '*'
                | '!'
                | '|'
                | '>'
                | '\''
                | '"'
                | '%'
                | '@'
                | '`'
        ) {
            return false;
        }
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') {
        return false;
    }
    // A bare value that re-parses as a non-string type would change the type;
    // reject so the conversion stays string→string. Re-project the candidate
    // and require it to classify as a String. Fail closed: if the candidate
    // doesn't even parse, it is not plain-safe.
    let Ok(green) = crate::model::yaml::parse::parse(&format!("__k__: {s}\n")) else {
        return false;
    };
    matches!(
        crate::model::yaml::project::project(&SyntaxNode::new_root(green), "")
            .root
            .children
            .first()
            .map(|n| &n.kind),
        Some(NodeKind::Scalar(ScalarType::String))
    )
}

/// Whether `s` is safe as an unquoted (plain) *string* scalar **inside a flow
/// collection** (`{…}`/`[…]`) — `plain_safe` (block context) plus: a flow
/// indicator character (`,{}[]`) ends a plain scalar wherever it appears, not
/// just when leading.
pub(crate) fn flow_plain_safe(s: &str) -> bool {
    plain_safe(s) && !s.contains([',', '{', '}', '[', ']'])
}

/// If `entry`'s value is a bare single-line PLAIN scalar that the core schema
/// classifies as a **string** (not already quoted, not a nested
/// collection/block scalar, and not a plain int/float/bool/null — those are
/// always flow-safe as-is and must not be turned into strings by quoting),
/// return its decoded content. Used by `flow_members_from_block` to detect a
/// block-plain string value that needs quoting once it's collapsed into a
/// flow collection.
pub(crate) fn entry_plain_value(entry: &SyntaxNode) -> Option<String> {
    let value = entry.children().find(|c| c.kind() == SyntaxKind::VALUE)?;
    if value.children().any(|c| {
        matches!(
            c.kind(),
            SyntaxKind::MAPPING
                | SyntaxKind::SEQUENCE
                | SyntaxKind::FLOW_MAP
                | SyntaxKind::FLOW_SEQ
                | SyntaxKind::BLOCK_SCALAR
        )
    }) {
        return None;
    }
    let tok = value.descendants_with_tokens().find_map(|el| match el {
        rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::PLAIN => Some(t),
        _ => None,
    })?;
    let (kind, _) = crate::model::yaml::project::classify_plain_scalar(tok.text().trim());
    if !matches!(kind, NodeKind::Scalar(ScalarType::String)) {
        return None; // int/float/bool/null plain scalar — always flow-safe verbatim
    }
    decode_string_value(&value).ok()
}

/// A character YAML allows only as an escape in a double-quoted scalar (or, for
/// tabs and line breaks, does not read as plain content).
pub(crate) fn yaml_unprintable(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}'
        )
}

/// Encode `content` for a double-quoted scalar: `"`, `\`, and every character
/// that cannot be written as itself.
pub(crate) fn encode_double(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    for c in content.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if yaml_unprintable(c) && (c as u32) < 0x100 => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c if yaml_unprintable(c) => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// Decode a double-quoted scalar's inner content (every YAML 1.2 escape).
pub(crate) fn decode_double(inner: &str) -> String {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('0') => out.push('\0'),
                Some('a') => out.push('\u{7}'),
                Some('b') => out.push('\u{8}'),
                Some('v') => out.push('\u{b}'),
                Some('f') => out.push('\u{c}'),
                Some('r') => out.push('\r'),
                Some('e') => out.push('\u{1b}'),
                Some(c @ (' ' | '/' | '\t')) => out.push(c),
                Some('N') => out.push('\u{85}'),
                Some('_') => out.push('\u{a0}'),
                Some('L') => out.push('\u{2028}'),
                Some('P') => out.push('\u{2029}'),
                Some('x') => match decode_hex_escape('x', 2, &mut chars) {
                    Ok(ch) => out.push(ch),
                    Err(raw) => out.push_str(&raw),
                },
                Some('u') => match decode_hex_escape('u', 4, &mut chars) {
                    Ok(ch) => out.push(ch),
                    Err(raw) => out.push_str(&raw),
                },
                Some('U') => match decode_hex_escape('U', 8, &mut chars) {
                    Ok(ch) => out.push(ch),
                    Err(raw) => out.push_str(&raw),
                },
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn decode_hex_escape(
    prefix: char,
    count: usize,
    chars: &mut std::str::Chars,
) -> Result<char, String> {
    let mut buf = String::with_capacity(count);
    for _ in 0..count {
        if let Some(c) = chars.next() {
            buf.push(c);
        } else {
            return Err(format!("\\{prefix}{buf}"));
        }
    }
    if buf.chars().all(|c| c.is_ascii_hexdigit()) {
        if let Ok(val) = u32::from_str_radix(&buf, 16) {
            if let Some(ch) = char::from_u32(val) {
                return Ok(ch);
            }
        }
    }
    Err(format!("\\{prefix}{buf}"))
}

pub(crate) fn convert_int(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    target: crate::model::document::KindTarget,
) -> Result<(), MutateError> {
    use crate::model::document::KindTarget as KT;
    let (_, value) = resolve_value_node(idx, path)?;
    let tok = first_plain_token(&value)?;
    let text = tok.text().trim().to_string();

    // Parse the integer, honoring sign / radix prefix / `_` separators.
    let (neg, body) = match text.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, text.strip_prefix('+').unwrap_or(&text)),
    };
    let body_clean = body.replace('_', "");
    let magnitude: i128 = if let Some(h) = body_clean
        .strip_prefix("0x")
        .or_else(|| body_clean.strip_prefix("0X"))
    {
        i128::from_str_radix(h, 16).map_err(|_| MutateError::Illegal("not an integer".into()))?
    } else if let Some(o) = body_clean
        .strip_prefix("0o")
        .or_else(|| body_clean.strip_prefix("0O"))
    {
        i128::from_str_radix(o, 8).map_err(|_| MutateError::Illegal("not an integer".into()))?
    } else {
        body_clean
            .parse()
            .map_err(|_| MutateError::Illegal("not an integer".into()))?
    };

    if neg && matches!(target, KT::IntHex | KT::IntOctal) {
        return Err(MutateError::Illegal(
            "negative integers have no hex/octal form".into(),
        ));
    }

    let rendered = match target {
        KT::IntDecimal => format!("{magnitude}"),
        KT::IntHex => format!("0x{magnitude:x}"),
        KT::IntOctal => format!("0o{magnitude:o}"),
        _ => unreachable!(),
    };
    let sign = if neg { "-" } else { "" };
    splice_value_text(tree, &value, &format!("{sign}{rendered}"))
}

pub(crate) fn convert_float(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    target: crate::model::document::KindTarget,
) -> Result<(), MutateError> {
    use crate::model::document::KindTarget as KT;
    let (_, value) = resolve_value_node(idx, path)?;
    let tok = first_plain_token(&value)?;
    let parsed: f64 = tok
        .text()
        .trim()
        .parse()
        .map_err(|_| MutateError::Illegal("not a float".into()))?;
    let rendered = match target {
        KT::FloatExponent => format!("{parsed:e}"),
        KT::FloatPlain => {
            // Rust's Display drops a whole float's `.0` (`1500.0` → "1500"),
            // which YAML's core schema would re-read as an Integer — a type
            // change in a float→float convert. Force a float-recognizable form.
            let s = format!("{parsed}");
            if s.contains('.') || s.contains('e') || s.contains('E') {
                s
            } else {
                format!("{s}.0")
            }
        }
        _ => unreachable!(),
    };
    splice_value_text(tree, &value, &rendered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_double_escapes() {
        assert_eq!(decode_double(r#"a\x20b"#), "a b");
        assert_eq!(decode_double(r#"a\u0020b"#), "a b");
        assert_eq!(decode_double(r#"\U0001F600"#), "😀");
        assert_eq!(decode_double(r#"a\xZZb"#), r#"a\xZZb"#);
    }
}
