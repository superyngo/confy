//! `Mutation::Rename`/`Remark`/`EditComment`/`InsertComment`/`Move`/
//! `SetTrailingComment` — split out of `yaml/edit.rs` (Task 15, 2026-08-11
//! audit remediation).

use super::block::{
    commit_reparse, delete_many, ensure_newline, entry_has_opaque_value, find_container,
    fragment_indent, insert_all, parse_map_entry_fragment, parses_as_live_entries,
    root_prefix_offset,
};
use super::flow::flow_scalar;
use super::resolve::{reindent, resolve, resolve_in};
use super::rows::{
    container_column, entry_column, insert_at, replace_with_comment, rows, shares_dash_line, splice,
};
use crate::model::document::{MutateError, OnCollision, Target as MutTarget};
use crate::model::node::{NodeKind, NodeTree, Seg};
use crate::model::slot::Slot;
use crate::model::yaml::project::{entry_key_name, walk, Target, YamlIndex};
use crate::model::yaml::syntax::{SyntaxKind, SyntaxNode};

pub(crate) fn rename(idx: &YamlIndex, path: &[Seg], new_key: &str) -> Result<(), MutateError> {
    let entry = match resolve_in(idx, path).ok_or(MutateError::NotFound)? {
        Target::MapEntry(e) => e,
        _ => return Err(MutateError::Illegal("rename requires a key".into())),
    };

    // Build a replacement scalar token by parsing a probe `new_key: 0` up
    // front — both the collision check below and the token swap need it.
    // Parsing also *decodes* `new_key`, which the caller may now pass as a
    // literal quoted YAML key (e.g. `"a b"`, quotes included, straight from
    // the rename buffer) rather than a bare name, so the collision check can
    // compare it against siblings' *decoded* names on equal footing.
    // A key in a `{…}` is quoted when it would split there.
    let new_key = if entry.kind() == SyntaxKind::FLOW_ENTRY {
        flow_scalar(new_key)
    } else {
        new_key.to_string()
    };
    let probe = format!("{new_key}: 0\n");
    let new_entry = parse_map_entry_fragment(&probe).ok_or(MutateError::Illegal(
        "new key does not parse as a map entry".into(),
    ))?;
    let decoded_new_key = entry_key_name(&new_entry);

    // Sibling collision check against the other keyed members in the same parent
    // (block MAP_ENTRY or flow FLOW_ENTRY).
    let parent = entry.parent().expect("entry has parent");
    for sib in parent
        .children()
        .filter(|n| matches!(n.kind(), SyntaxKind::MAP_ENTRY | SyntaxKind::FLOW_ENTRY))
    {
        if sib == entry {
            continue;
        }
        if entry_key_name(&sib) == decoded_new_key {
            return Err(MutateError::Collision(decoded_new_key));
        }
    }

    // Locate the KEY node, then its scalar token.
    let key_node = entry
        .children()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .ok_or(MutateError::NotFound)?;
    let children: Vec<_> = key_node.children_with_tokens().collect();
    let tok_idx = children
        .iter()
        .position(|c| {
            matches!(c, rowan::NodeOrToken::Token(t)
                if matches!(t.kind(), SyntaxKind::PLAIN | SyntaxKind::SINGLE | SyntaxKind::DOUBLE))
        })
        .ok_or(MutateError::NotFound)?;

    let new_tok = new_entry
        .children()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .and_then(|kn| {
            kn.children_with_tokens().find_map(|c| match c {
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
        })
        .ok_or(MutateError::Illegal("new key has no scalar token".into()))?;

    key_node.splice_children(tok_idx..tok_idx + 1, vec![new_tok.into()]);
    Ok(())
}

/// Prefix `# ` to each non-blank line of `text`, after that line's leading
/// whitespace (so indentation is preserved). Blank lines stay blank.
pub(crate) fn comment_out(text: &str) -> String {
    text.lines()
        .map(|l| {
            if l.trim().is_empty() {
                l.to_string()
            } else {
                let indent_len = l.len() - l.trim_start().len();
                format!("{}# {}", &l[..indent_len], &l[indent_len..])
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Strip a `# ` (or `#`) prefix from each line of `text`, after that line's
/// leading whitespace. Lines without a `#` are left unchanged.
pub(crate) fn uncomment(text: &str) -> String {
    text.lines()
        .map(|l| {
            let indent_len = l.len() - l.trim_start().len();
            let (indent, rest) = l.split_at(indent_len);
            if let Some(r) = rest.strip_prefix("# ") {
                format!("{indent}{r}")
            } else if let Some(r) = rest.strip_prefix('#') {
                format!("{indent}{r}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn remark(tree: &SyntaxNode, idx: &YamlIndex, path: &[Seg]) -> Result<(), MutateError> {
    match resolve_in(idx, path).ok_or(MutateError::NotFound)? {
        Target::MapEntry(entry) | Target::Element(entry) => {
            if entry_has_opaque_value(&entry) {
                return Err(MutateError::Unsupported);
            }
            // Remark needs a line of its own. A `{ … }`/`[ … ]` flow member
            // shares its line with its siblings, so the gesture does not
            // apply — and it is `Unsupported`, not `NotFound`: the node is
            // perfectly addressable (`Delete` and `Replace` both reach it),
            // this one gesture just has nowhere to put a `#`
            // (`docs/reference/BEHAVIOR_MATRIX.md` §Remark). Test the node
            // itself too: a flow-seq element resolves to the whole FLOW_SEQ,
            // the same shape `extent_end_offset` rejects.
            if entry.kind() == SyntaxKind::FLOW_ENTRY
                || entry
                    .ancestors()
                    .any(|a| matches!(a.kind(), SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ))
            {
                return Err(MutateError::Unsupported);
            }
            let text = comment_out(&entry_text(&entry));
            replace_with_comment(tree, &entry, &text)
        }
        Target::Comment(first_tok) => {
            let block_text = comment_block_text(&first_tok);
            // Recover the live text by stripping the comment leader.
            let recovered = uncomment(&block_text);
            // Dedent to the block's own first-line indent: live entries parse
            // at column 0, and `splice_comment_block` reindents the dedented
            // text back to the block's indent — preserving inner, deeper
            // indentation (e.g. a remarked nested `subscribers:` subtree).
            let dedented = reindent(&recovered, fragment_indent(&recovered), 0);
            let recovered_nl = ensure_newline(&dedented);
            if !parses_as_live_entries(&recovered_nl) {
                let lines: Vec<&str> = recovered.lines().collect();
                let dedent = |text: &str| ensure_newline(&reindent(text, fragment_indent(text), 0));
                let starts =
                    |l: &str| !l.starts_with('#') && (l.contains(':') || l.starts_with('-'));
                let reads = |text: &str| parses_as_live_entries(&dedent(text));
                let Some((from, to)) = crate::model::uncomment::last_rows(&lines, starts, reads)
                else {
                    return Err(MutateError::Fragment(
                        "comment does not parse as a map entry or sequence element".into(),
                    ));
                };
                // Only those lines change; the others stay as they are.
                let (start, end, _) = comment_block_bounds(&first_tok);
                let full = tree.to_string();
                let old: Vec<&str> = full[start..end].split_inclusive('\n').collect();
                let offset = |n: usize| start + old[..n].iter().map(|l| l.len()).sum::<usize>();
                let column = old[from].len() - old[from].trim_start().len();
                let live = reindent(&dedent(&lines[from..to].join("\n")), 0, column);
                return splice(tree, offset(from), offset(to), &live, MutateError::Illegal)
                    .map(|_| ());
            }

            splice_comment_block(tree, &first_tok, &dedented)
        }
        Target::Opaque(_) => Err(MutateError::Unsupported),
    }
}

/// Byte range `[start, end)` covering the comment block beginning at `first`,
/// plus the block's leading-indent width. The range spans an optional leading
/// INDENT token through the NEWLINE that terminates the block's last comment
/// line, so replacing just that slice leaves every sibling — including a
/// ROOT-level MAPPING/SEQUENCE that sits beside a leading comment — untouched.
/// Mirrors the consecutive-comment grouping in `comment_block_text`.
pub(crate) fn comment_block_bounds(
    first: &crate::model::yaml::syntax::SyntaxToken,
) -> (usize, usize, usize) {
    use rowan::NodeOrToken;
    let mut start = usize::from(first.text_range().start());
    let mut indent = 0usize;
    if let Some(NodeOrToken::Token(prev)) = first.prev_sibling_or_token() {
        if prev.kind() == SyntaxKind::INDENT {
            start = usize::from(prev.text_range().start());
            indent = prev.text().chars().count();
        }
    }
    let mut end = usize::from(first.text_range().end());
    let mut sib = first.next_sibling_or_token();
    let mut newlines = 0u32;
    while let Some(el) = sib {
        match el.kind() {
            SyntaxKind::WHITESPACE | SyntaxKind::INDENT => {}
            SyntaxKind::NEWLINE => {
                newlines += 1;
                if newlines == 1 {
                    end = usize::from(el.text_range().end());
                }
                if newlines >= 2 {
                    break;
                }
            }
            SyntaxKind::COMMENT if newlines == 1 => {
                newlines = 0;
                end = usize::from(el.text_range().end());
            }
            _ => break,
        }
        sib = el.next_sibling_or_token();
    }
    (start, end, indent)
}

/// Replace the comment block beginning at `first` with `text` (reindented to the
/// block's own indentation) via a whole-document reparse. Container-agnostic:
/// unlike the slot-item rebuild, this preserves a ROOT-level MAPPING/SEQUENCE
/// sibling, so editing or remarking the leading comment never drops the body.
pub(crate) fn splice_comment_block(
    tree: &SyntaxNode,
    first: &crate::model::yaml::syntax::SyntaxToken,
    text: &str,
) -> Result<(), MutateError> {
    let (start, end, indent) = comment_block_bounds(first);
    let body = ensure_newline(&reindent(
        &ensure_newline(text),
        fragment_indent(text),
        indent,
    ));
    splice(tree, start, end, &body, MutateError::Illegal).map(|_| ())
}

pub(crate) fn edit_comment(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    text: &str,
) -> Result<(), MutateError> {
    // Validate: every non-blank line must start with `#` (after leading
    // whitespace). A blank line is allowed — it is the authored separator that
    // splits the block into several projected Comment nodes; rejecting it made
    // the multiline editor drop the whole edit.
    for line in text.lines() {
        if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            return Err(MutateError::Fragment(
                "every line of a comment must start with #".into(),
            ));
        }
    }

    let first_tok = match resolve_in(idx, path).ok_or(MutateError::NotFound)? {
        Target::Comment(t) => t,
        Target::Opaque(_) => return Err(MutateError::Unsupported),
        _ => {
            return Err(MutateError::Illegal(
                "path does not resolve to a comment".into(),
            ))
        }
    };

    splice_comment_block(tree, &first_tok, text)
}

pub(crate) fn insert_comment(
    tree: &SyntaxNode,
    target: &MutTarget,
    text: &str,
) -> Result<(), MutateError> {
    // Validate: every non-blank line must start with `#` (after leading
    // whitespace). A blank line is allowed so a fragment can carry a separator
    // (used to keep an inserted comment a distinct node, not merged into a
    // neighbour).
    for line in text.lines() {
        if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            return Err(MutateError::Fragment(
                "every line of a comment must start with #".into(),
            ));
        }
    }

    let container = find_container(tree, &target.parent)?;
    // A one-line flow collection holds no standalone comment (`docs/reference/glossary.md`
    // "Comment"). Reject, matching `set_trailing_comment`.
    if matches!(
        container.kind(),
        SyntaxKind::FLOW_MAP | SyntaxKind::FLOW_SEQ
    ) {
        return Err(MutateError::Unsupported);
    }
    let offset = root_prefix_offset(tree, &target.parent);
    let slot = target.index.saturating_sub(offset);
    // Reindent the comment block to the container's indentation. Below the last
    // element of a sequence that lines up with its key, only a deeper comment
    // belongs to the sequence. After a `|` or `>` text that would be text.
    let mut column = container_column(tree, &container);
    let rows = rows(&container);
    let last = !rows[slot.min(rows.len())..]
        .iter()
        .filter_map(|r| r.node.as_ref())
        .any(|n| !n.text().to_string().contains(STAND_IN));
    let after_text = rows[..slot.min(rows.len())]
        .iter()
        .rev()
        .find_map(|r| r.node.as_ref()?.last_token())
        .is_some_and(|t| {
            t.parent()
                .is_some_and(|p| p.kind() == SyntaxKind::BLOCK_SCALAR)
        });
    let parent = container
        .parent()
        .filter(|p| p.kind() == SyntaxKind::MAP_ENTRY);
    if last && !after_text && parent.is_some_and(|p| entry_column(&p) == column) {
        column += 2;
    }
    let reindented = ensure_newline(&reindent(
        &ensure_newline(text),
        fragment_indent(text),
        column,
    ));
    insert_at(tree, &container, slot, &reindented, MutateError::Illegal).map(|_| ())
}

pub(crate) fn move_nodes(
    syntax: &SyntaxNode,
    proj: &NodeTree,
    idx: &YamlIndex,
    sources: &[Vec<Seg>],
    target: &MutTarget,
    on_collision: OnCollision,
) -> Result<String, MutateError> {
    if sources.is_empty() {
        return Ok(syntax.to_string());
    }

    // Opaque sources are refused by `delete_many`.
    let mut by_path = std::collections::HashMap::new();
    for (p, t) in idx {
        by_path.entry(p).or_insert(t);
    }
    let mut rows: Vec<(String, Option<String>)> = Vec::new();
    let mut comments: Vec<String> = Vec::new();
    for path in sources {
        let t = *by_path.get(path).ok_or(MutateError::NotFound)?;
        let frag = fragment_of(Some(t.clone()), path);
        match t {
            Target::Comment(_) => {
                let text = ensure_newline(&frag);
                comments.push(reindent(&text, fragment_indent(&text), 0));
            }
            // Some(`<arrayKey>_<index>`) only when this source is a bare element
            // of a keyed array — exactly the source whose keyless fragment lands
            // in a mapping and needs a key synthesized. Every other source shape
            // (entry, header, nested/unkeyed array element) gets None and keeps
            // the generic placeholder; keyed fragments ignore the suggestion.
            _ => rows.push((frag, crate::model::node::array_element_suggested_key(path))),
        }
    }

    let reparse = |text: &str| {
        crate::model::yaml::parse::parse(text)
            .map(|green| SyntaxNode::new_root(green).clone_for_update())
            .map_err(MutateError::Illegal)
    };
    if crate::model::slot::stays(&proj.root, sources, target) {
        return Ok(syntax.to_string());
    }
    // A block collection that loses every row stops being one, and there would be
    // nothing left to insert into: a stand-in row at its end keeps it open.
    let dest = NodeTree::node_at(proj, &target.parent).ok_or(MutateError::NotFound)?;
    let mut rows_before = dest
        .children
        .iter()
        .filter(|c| !matches!(c.kind, NodeKind::Comment(_)))
        .peekable();
    let is_block = find_container(syntax, &target.parent)
        .is_ok_and(|c| matches!(c.kind(), SyntaxKind::MAPPING | SyntaxKind::SEQUENCE));
    let emptied =
        is_block && rows_before.peek().is_some() && rows_before.all(|c| sources.contains(&c.path));
    let (slot, text) = if emptied {
        let opened = reparse(&syntax.to_string())?;
        let end = MutTarget {
            parent: target.parent.clone(),
            index: dest.children.len(),
        };
        let row = (STAND_IN.to_string(), Some(STAND_IN.to_string()));
        insert_all(&opened, &end, &[row], OnCollision::Cancel)?;
        let slot = Slot::new(&walk(&opened, "").0.root, sources, target);
        (slot, delete_many(&opened, sources)?)
    } else {
        let slot = Slot::new(&proj.root, sources, target);
        (slot, delete_many(syntax, sources)?)
    };
    let tree = reparse(&text)?;
    let at = slot
        .and_then(|s| s.locate(&walk(&tree, "").0.root))
        .ok_or(MutateError::NotFound)?;

    insert_all(&tree, &at, &rows, on_collision)?;
    // In one piece: beside another comment, a second insert would find the
    // first one merged into it.
    if !comments.is_empty() {
        insert_comment(&tree, &at, &comments.concat())?;
    }
    if emptied {
        let (proj, _) = walk(&tree, "");
        let stand_in = NodeTree::node_at(&proj, &at.parent)
            .and_then(|n| {
                n.children
                    .iter()
                    .rfind(|c| c.value.as_deref() == Some(STAND_IN))
            })
            .ok_or(MutateError::NotFound)?;
        return delete_many(&tree, std::slice::from_ref(&stand_in.path));
    }
    Ok(tree.to_string())
}

const STAND_IN: &str = "__confy_slot__";

/// Collect the raw text of a merged standalone `#` comment block from its first
/// COMMENT token: consecutive COMMENT tokens separated only by a single NEWLINE
/// (+ optional INDENT/WHITESPACE) join with `\n`. A second consecutive NEWLINE
/// ends the block (matches project.rs comment-merge logic).
pub(crate) fn comment_block_text(first: &crate::model::yaml::syntax::SyntaxToken) -> String {
    use crate::model::yaml::syntax::SyntaxKind;
    use rowan::NodeOrToken;

    // The block's own leading indent (the INDENT token before `first`) opens
    // the first line, so every line carries consistent per-line indentation.
    let mut first_indent = String::new();
    if let Some(NodeOrToken::Token(prev)) = first.prev_sibling_or_token() {
        if prev.kind() == SyntaxKind::INDENT {
            first_indent.push_str(prev.text());
        }
    }
    let mut out = vec![format!("{}{}", first_indent, first.text().trim_end())];
    let mut sib = first.next_sibling_or_token();
    let mut newlines = 0u32;
    let mut pending_indent = String::new();
    while let Some(el) = sib {
        match el.kind() {
            SyntaxKind::WHITESPACE | SyntaxKind::INDENT => {
                if newlines == 1 {
                    if let NodeOrToken::Token(tok) = &el {
                        pending_indent.push_str(tok.text());
                    }
                }
            }
            SyntaxKind::NEWLINE => {
                newlines += 1;
                if newlines >= 2 {
                    break;
                }
                pending_indent.clear();
            }
            SyntaxKind::COMMENT if newlines == 1 => {
                if let NodeOrToken::Token(tok) = &el {
                    out.push(format!("{}{}", pending_indent, tok.text().trim_end()));
                }
                pending_indent.clear();
                newlines = 0;
            }
            _ => break,
        }
        sib = el.next_sibling_or_token();
    }
    out.join("\n")
}

/// Serialize the node at `path` as a standalone fragment (for clipboard / `$EDITOR`).
pub fn serialize_fragment(syntax: &SyntaxNode, path: &[Seg]) -> String {
    fragment_of(resolve(syntax, path), path)
}

/// The text of a block entry. The one on a dash's line gets the indentation its
/// siblings have, so the lines under it keep their distance from it.
fn entry_text(entry: &SyntaxNode) -> String {
    let text = entry.text().to_string().trim_end().to_string();
    match shares_dash_line(entry) {
        true => " ".repeat(entry_column(entry)) + &text,
        false => text,
    }
}

/// The fragment text of a resolved target (shared by `serialize_fragment` and
/// index-based lookups that already hold a `Target`). `path` is the target's own
/// path — needed for a flow-seq element, whose `Target` is the whole collection
/// and whose ordinal therefore only lives in the path's last `Seg::Index`.
pub(crate) fn fragment_of(target: Option<Target>, path: &[Seg]) -> String {
    match target {
        Some(Target::MapEntry(entry)) if entry.kind() == SyntaxKind::FLOW_ENTRY => {
            super::flow::flow_member_line(&entry)
        }
        Some(Target::MapEntry(entry)) => entry_text(&entry),
        Some(Target::Element(entry)) if entry.kind() == SyntaxKind::FLOW_SEQ => match path.last() {
            Some(Seg::Index(ord)) => super::flow::flow_item_text(&entry, *ord).unwrap_or_default(),
            _ => String::new(),
        },
        Some(Target::Element(entry)) => entry_text(&entry),
        Some(Target::Comment(tok)) => comment_block_text(&tok),
        Some(Target::Opaque(node)) => node.text().to_string().trim_end().to_string(),
        None => String::new(),
    }
}

/// `Mutation::SetTrailingComment` — set/change/clear the EOL `#` comment of the
/// keyed scalar at `path`. The comment lives inside the `MAP_ENTRY`, after the
/// value child; the splice rewrites from the value's end to the line's newline
/// and reparses. Only a single-line scalar map entry is supported.
pub(crate) fn set_trailing_comment(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    comment: Option<&str>,
) -> Result<(), MutateError> {
    // A block MAP_ENTRY or a block SEQ_ENTRY (array element): both hold their value
    // as a child node and end the line the same way. Flow members/elements are
    // single-line inline collections with no per-item EOL slot — rejected upstream.
    let entry = match resolve_in(idx, path).ok_or(MutateError::NotFound)? {
        Target::MapEntry(e) if e.kind() == SyntaxKind::MAP_ENTRY => e,
        Target::Element(e) if e.kind() == SyntaxKind::SEQ_ENTRY => e,
        _ => return Err(MutateError::Unsupported),
    };
    let value = entry
        .children()
        .find(|c| {
            matches!(
                c.kind(),
                SyntaxKind::MAPPING
                    | SyntaxKind::SEQUENCE
                    | SyntaxKind::VALUE
                    | SyntaxKind::FLOW_MAP
                    | SyntaxKind::FLOW_SEQ
            )
        })
        .ok_or(MutateError::Unsupported)?;
    let value_text = value.text().to_string();
    if value_text.contains('\n') {
        // A block-collection value (`key:\n  …`) keeps its comment on the entry's
        // own first line, after `key:`, before the newline that begins the block —
        // so a branch (nested map/seq) is editable. A multi-line block *scalar*
        // (`|` / `>`) has no such slot, and a block value reached through a
        // SEQ_ENTRY (`- key: v`) shares its dash line with content, so both reject.
        if entry.kind() == SyntaxKind::MAP_ENTRY
            && matches!(value.kind(), SyntaxKind::MAPPING | SyntaxKind::SEQUENCE)
        {
            return set_block_entry_trailing(tree, &entry, comment);
        }
        return Err(MutateError::Unsupported);
    }
    // The VALUE node may swallow the spaces before an existing comment; cut at the
    // value's last non-whitespace byte so we don't accumulate separator spaces.
    let value_start: usize = value.text_range().start().into();
    let cut_start = value_start + value_text.trim_end().len();
    let full = tree.to_string();
    let cut_end = full[cut_start..]
        .find('\n')
        .map(|i| cut_start + i)
        .unwrap_or(full.len());
    let tail = match comment {
        Some(c) => format!("  {}", c.trim()),
        None => String::new(),
    };
    let new_text = format!("{}{}{}", &full[..cut_start], tail, &full[cut_end..]);
    commit_reparse(tree, &new_text, MutateError::Fragment)
}

/// Set/change/clear the EOL comment of a block-map parent entry (`key:  # c`).
/// The comment slot is between the entry's `:` and the newline that starts the
/// nested block; the splice rewrites that span and reparses in place.
pub(crate) fn set_block_entry_trailing(
    tree: &SyntaxNode,
    entry: &SyntaxNode,
    comment: Option<&str>,
) -> Result<(), MutateError> {
    let colon = entry
        .children_with_tokens()
        .filter_map(|c| c.into_token())
        .find(|t| t.kind() == SyntaxKind::COLON)
        .ok_or(MutateError::Unsupported)?;
    let cut_start: usize = colon.text_range().end().into();
    let full = tree.to_string();
    let cut_end = full[cut_start..]
        .find('\n')
        .map(|i| cut_start + i)
        .unwrap_or(full.len());
    let tail = match comment {
        Some(c) => format!("  {}", c.trim()),
        None => String::new(),
    };
    let new_text = format!("{}{}{}", &full[..cut_start], tail, &full[cut_end..]);
    commit_reparse(tree, &new_text, MutateError::Fragment)
}

/// `Mutation::SetTrailingBlankLines` — rewrite the blank run after the node at
/// `path` to exactly `n` lines. The counting/normalization rule is the shared
/// `model::blank_lines` one; only the anchor is YAML's.
pub(crate) fn set_trailing_blank_lines(
    tree: &SyntaxNode,
    idx: &YamlIndex,
    path: &[Seg],
    n: usize,
) -> Result<(), MutateError> {
    let end = super::resolve::extent_end_offset(tree, idx, path)?;
    let full = tree.to_string();
    let new_text = crate::model::blank_lines::splice(&full, end, n);
    commit_reparse(tree, &new_text, MutateError::Fragment)
}
