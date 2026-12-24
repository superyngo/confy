//! `Mutation::Replace`/`Delete`/`Remark`/`EditComment`/`InsertComment` and
//! the table/section/member-span machinery they share — split out of
//! `cst_edit.rs` (Task 15, 2026-08-11 audit remediation).

use super::aot_group::contiguous_span;
use super::convert::struct_node;
use super::dotted_table::{
    dotted_ancestor_prefix_len, dotted_member_entries, inline_ancestor_len, inline_member_entries,
    is_headerless_table, replace_dotted_table, replace_inline_dotted_table, strip_key_prefix,
};
use super::keys::{key_path_text, mend_key};
use super::move_paste::{joins_a_comment, own_header, own_section_end, trivia_tokens};
use super::rename::is_key_seg;
use super::tree_nav::{
    comment_block_range, comment_block_range_in, extend_over_newline_in, is_header, is_scalar_kind,
    next_is_header, node_at, node_start_root_index, resolve_insert_at, retract_over_line_indent,
};

use crate::model::cst_project::{header_path, walk, CstIndex, Target};
use crate::model::document::{MutateError, Target as InsTarget};
use crate::model::node::{Format, Node, NodeKind, Seg};
use std::collections::HashSet;
use taplo::rowan::NodeOrToken;
use taplo::syntax::{SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};

/// Empty-path `Replace`: reparse the edited text as a whole new document, rejecting
/// invalid TOML (the document is left untouched because the caller keeps the old
/// tree on `Err`).
pub(crate) fn reparse_document(toml: &str) -> Result<SyntaxNode, MutateError> {
    let parse = crate::model::toml_parse::parse(toml);
    if let Some(e) = parse.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    Ok(parse.into_syntax().clone_for_update())
}

/// Detach an `ENTRY` together with its trailing `NEWLINE` (removing the whole line).
pub(crate) fn detach_entry_line(entry: &SyntaxNode) {
    if let Some(nl) = entry.next_sibling_or_token() {
        if matches!(&nl, NodeOrToken::Token(t) if t.kind() == SyntaxKind::NEWLINE) {
            nl.detach();
        }
    }
    entry.detach();
}

/// One root-child piece of a table's member set, in document order. A table's
/// definition is an *open set* of lines — flat dotted member entries plus every
/// `[…]`/`[[…]]` section whose header path lies under the table (own header
/// included). `[T/D]`, `[T/S]` and mixed tables are the three compositions of
/// this one span list; serialize/delete/replace/move all fan out over it.
pub(crate) enum MemberSpan {
    /// A flat-ROOT dotted member entry (one line).
    Entry(SyntaxNode),
    /// A member section: its header line up to the next header, without a comment
    /// that touches that next header (the projection does not put it here). The
    /// one touching its own header is included when it is under the table.
    Section(SectionSpan),
}

/// Lengths, not indexes, so a span stays right after a splice elsewhere.
pub(crate) struct SectionSpan {
    pub(crate) header: SyntaxNode,
    /// ROOT children of the comment above the header.
    lead: usize,
    /// ROOT children from the header to the end.
    len: usize,
}

impl MemberSpan {
    pub(crate) fn start(&self) -> usize {
        match self {
            MemberSpan::Entry(n) => n.index(),
            MemberSpan::Section(s) => s.start(),
        }
    }
}

impl SectionSpan {
    /// `owned` holds the ROOT-child indexes of the table's own comments.
    fn new(header: &SyntaxNode, owned: &HashSet<usize>) -> Self {
        let at = header.index();
        let start = touching_comment_start(header, |c| owned.contains(&c));
        SectionSpan {
            header: header.clone(),
            lead: at - start,
            len: section_end(header) - at,
        }
    }

    pub(crate) fn start(&self) -> usize {
        self.header.index() - self.lead
    }

    pub(crate) fn end(&self) -> usize {
        self.header.index() + self.len
    }
}

/// The member spans of the table at `path`, in document order; of a `[[…]]` entry
/// or a whole array of tables, every section that belongs to it. Empty when `path`
/// addresses no root-level table content.
pub(crate) fn table_member_spans(idx: &CstIndex, path: &[Seg]) -> Vec<MemberSpan> {
    if path.is_empty() {
        return Vec::new();
    }
    // Headers come from the **index**, not from a `tree.children()` scan. Both
    // find the same nodes, but on a `clone_for_update` tree every child handle
    // a scan materializes is registered in the parent's live-children list, and
    // that registration is linear in the handles already live there — so a
    // whole-document index (which this function is always called under) turns
    // one root scan into a quadratic one. Measured at 7k nodes (F10,
    // 2026-09-09): `tree.children().count()` over 5,000 root children is
    // **32 ms with the index alive and 0.09 ms without it**, and that single
    // scan was the bulk of `Move`'s cost — it runs once per source in the
    // capture phase, once per `delete`, and once per `insert`. The index
    // already holds every header's live node keyed by its projected path, so
    // asking it costs a `Vec` filter and materializes nothing.
    let mut headers: Vec<&SyntaxNode> = Vec::new();
    let mut comments: HashSet<usize> = HashSet::new();
    for (p, t) in idx {
        match t {
            Target::Header(h) | Target::AotEntry(h) if p.starts_with(path) => headers.push(h),
            Target::Comment(c)
                if p.starts_with(path)
                    && c.parent().is_some_and(|n| n.kind() == SyntaxKind::ROOT) =>
            {
                comments.insert(c.index());
            }
            _ => {}
        }
    }
    let mut spans: Vec<MemberSpan> = headers
        .into_iter()
        .map(|h| MemberSpan::Section(SectionSpan::new(h, &comments)))
        .collect();
    spans.sort_by_key(|s| s.start());
    // A flat dotted member entry joins the set unless a member section already
    // covers it (an entry inside `[a.sub]` belongs to that section's span).
    let sec_ranges: Vec<(usize, usize)> = spans
        .iter()
        .map(|s| match s {
            MemberSpan::Section(s) => (s.start(), s.end()),
            MemberSpan::Entry(_) => unreachable!(),
        })
        .collect();
    for e in dotted_member_entries(idx, path) {
        let i = e.index();
        if !sec_ranges.iter().any(|(s, t)| (*s..*t).contains(&i)) {
            spans.push(MemberSpan::Entry(e));
        }
    }
    spans.sort_by_key(|s| s.start());
    spans
}

/// The source text of the ROOT children `start..end`, read off the **green** tree.
/// `tree.children_with_tokens()` materializes a live handle for every ROOT child,
/// and on a mutable tree that is quadratic (F10, 2026-09-09) — it was most of a
/// capture-phase `Move` source. The green children are plain immutable data in the
/// same order, so the slice is identical.
fn root_text(tree: &SyntaxNode, start: usize, end: usize) -> String {
    let green = tree.green();
    green
        .children()
        .skip(start)
        .take(end - start)
        .map(|e| match e {
            NodeOrToken::Node(n) => n.to_string(),
            NodeOrToken::Token(t) => t.text().to_string(),
        })
        .collect()
}

/// The dotted source form of a key path (`[s, a]` → `s.a`, quoting as needed).
pub(crate) fn path_key_display(path: &[Seg]) -> String {
    let keys: Vec<&String> = path
        .iter()
        .filter_map(|s| match s {
            Seg::Key(k) => Some(k),
            Seg::Index(_) => None,
        })
        .collect();
    key_path_text(&keys)
}

/// `path` as a header spells it: its keys, without the array indexes.
pub(crate) fn key_path(path: &[Seg]) -> Vec<Seg> {
    let is_key = |s: &&Seg| matches!(s, Seg::Key(_));
    path.iter().filter(is_key).cloned().collect()
}

/// The number of key segments written in an entry's own `KEY` text.
pub(crate) fn entry_key_seg_count(entry: &SyntaxNode) -> usize {
    entry
        .children()
        .find(|c| c.kind() == SyntaxKind::KEY)
        .map(|k| {
            k.children_with_tokens()
                .filter(|c| matches!(c, NodeOrToken::Token(t) if is_key_seg(t.kind())))
                .count()
        })
        .unwrap_or(0)
}

/// Drop the first `strip` key segments (and their dots) from every header in a
/// section fragment — the inverse of `prefix_section_headers`, used to capture a
/// nested table scope-relative (`[a.sub]` captured as table `sub` → `[sub]`).
pub(crate) fn strip_section_header_prefix(frag: &SyntaxNode, strip: usize) {
    if strip == 0 {
        return;
    }
    let headers: Vec<SyntaxNode> = frag
        .descendants()
        .filter(|n| {
            matches!(
                n.kind(),
                SyntaxKind::TABLE_HEADER | SyntaxKind::TABLE_ARRAY_HEADER
            )
        })
        .collect();
    for h in headers {
        let key = match h.children().find(|c| c.kind() == SyntaxKind::KEY) {
            Some(k) => k,
            None => continue,
        };
        let els: Vec<_> = key.children_with_tokens().collect();
        let mut seen = 0usize;
        let mut keep_from = els.len();
        for (k, c) in els.iter().enumerate() {
            if let NodeOrToken::Token(t) = c {
                if is_key_seg(t.kind()) {
                    seen += 1;
                    if seen == strip + 1 {
                        keep_from = k;
                        break;
                    }
                }
            }
        }
        for c in &els[..keep_from] {
            c.detach();
        }
        mend_key(&key);
    }
}

/// Span-based fragment of the table at `path` (`None` when it has no member
/// spans). `relative` (clipboard capture) strips the table's ancestor key
/// segments from entries and headers so a paste re-prefixes only for the
/// destination. Non-relative (`$EDITOR` block edit) keeps full keys; a *mixed*
/// table (dotted members + sections) is canonicalized to scope form — a
/// synthesized `[full.key]` header with the dotted members folded under it,
/// followed by the member sections.
pub(crate) fn table_fragment(
    tree: &SyntaxNode,
    idx: &CstIndex,
    root: &Node,
    path: &[Seg],
    relative: bool,
) -> Option<String> {
    let spans = table_member_spans(idx, path);
    if spans.is_empty() {
        return None;
    }
    let ensure_nl = |s: String| {
        if s.ends_with('\n') {
            s
        } else {
            format!("{s}\n")
        }
    };
    let entry_strip = if relative {
        dotted_ancestor_prefix_len(idx, root, path)
    } else {
        0
    };
    let has_sections = spans.iter().any(|s| matches!(s, MemberSpan::Section(_)));
    // Pure `[T/D]`: the member lines — full keys for the block edit (which
    // splices back into the same scope), scope-relative for the clipboard.
    if !has_sections {
        return Some(
            spans
                .iter()
                .map(|s| match s {
                    MemberSpan::Entry(e) => ensure_nl(strip_key_prefix(e, entry_strip)),
                    MemberSpan::Section(_) => unreachable!(),
                })
                .collect(),
        );
    }
    let has_entries = spans.iter().any(|s| matches!(s, MemberSpan::Entry(_)));
    let mut text = String::new();
    if !relative && has_entries {
        // Mixed table, block edit: canonical scope form (the only header-form
        // a re-splice can produce without leaving dotted definitions behind).
        text.push_str(&format!("[{}]\n", path_key_display(path)));
    }
    for s in &spans {
        match s {
            MemberSpan::Entry(e) => {
                let strip = if relative {
                    entry_strip
                } else {
                    // Fold under the synthesized header: keep only the
                    // segments *below* the table.
                    let depth_below = idx
                        .iter()
                        .find(|(_, t)| matches!(t, Target::Entry(n) if n == e))
                        .map(|(p, _)| p.len() - path.len())
                        .unwrap_or(1);
                    entry_key_seg_count(e).saturating_sub(depth_below)
                };
                text.push_str(&ensure_nl(strip_key_prefix(e, strip)));
            }
            MemberSpan::Section(s) => text.push_str(&root_text(tree, s.start(), s.end())),
        }
    }
    if relative {
        let strip = path.iter().filter(|s| matches!(s, Seg::Key(_))).count() - 1;
        if strip > 0 {
            let parse = crate::model::toml_parse::parse(&text);
            if parse.errors.is_empty() {
                let f = parse.into_syntax().clone_for_update();
                strip_section_header_prefix(&f, strip);
                text = f.to_string();
            }
        }
    }
    Some(text)
}

/// Block-rewrite a table that has member *sections* (`$EDITOR` on a `[T/S]`,
/// scattered or not, or on a mixed table): remove every member span and splice
/// the edited block in at the first member **section**'s position. With more
/// than one span (a consolidation) the block must stay inside the table —
/// every header under the table's path, and header-led (a leading top-level
/// entry would attach to whatever section precedes the splice point).
pub(crate) fn replace_table_spans(
    tree: &SyntaxNode,
    path: &[Seg],
    spans: &[MemberSpan],
    toml: &str,
) -> Result<(), MutateError> {
    let parse = crate::model::toml_parse::parse(toml);
    if let Some(e) = parse.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    let frag = parse.into_syntax().clone_for_update();
    if spans.len() > 1 {
        for h in frag.descendants().filter(|n| {
            matches!(
                n.kind(),
                SyntaxKind::TABLE_HEADER | SyntaxKind::TABLE_ARRAY_HEADER
            )
        }) {
            if !header_path(&h).starts_with(&key_path(path)) {
                return Err(MutateError::Illegal(format!(
                    "the edited block defines `[{}]` outside this table",
                    path_key_display(&header_path(&h))
                )));
            }
        }
        let first_content = frag.children().find(|n| {
            matches!(
                n.kind(),
                SyntaxKind::ENTRY | SyntaxKind::TABLE_HEADER | SyntaxKind::TABLE_ARRAY_HEADER
            )
        });
        if matches!(&first_content, Some(n) if n.kind() == SyntaxKind::ENTRY) {
            return Err(MutateError::Illegal(
                "the edited block must start with a [header] line".into(),
            ));
        }
    }
    let anchor = spans
        .iter()
        .find_map(|s| match s {
            MemberSpan::Section(s) => Some(s),
            MemberSpan::Entry(_) => None,
        })
        .ok_or(MutateError::NotFound)?;
    // Remove the other spans in reverse document order (handles re-query their
    // positions, so earlier spans stay valid).
    for s in spans.iter().rev() {
        match s {
            MemberSpan::Entry(e) => detach_entry_line(e),
            MemberSpan::Section(s) if s.header != anchor.header => {
                tree.splice_children(s.start()..s.end(), vec![]);
            }
            MemberSpan::Section(_) => {}
        }
    }
    let els: Vec<_> = frag.children_with_tokens().collect();
    for e in &els {
        e.detach();
    }
    tree.splice_children(anchor.start()..anchor.end(), els);
    Ok(())
}

pub(crate) fn replace_value(
    tree: &SyntaxNode,
    path: &[Seg],
    toml: &str,
) -> Result<Option<String>, MutateError> {
    let (proj, idx) = walk(tree, "");
    // A table block-rewrites over its member spans: a pure `[T/D]` consolidates
    // its member lines at the first one; any table with member sections —
    // `[T/S]` (scattered or not) or mixed — consolidates at its first section.
    if node_at(&proj.root, path).is_some_and(|n| matches!(n.kind, NodeKind::Table))
        && matches!(path.last(), Some(Seg::Key(_)))
    {
        let spans = table_member_spans(&idx, path);
        if spans.iter().any(|s| matches!(s, MemberSpan::Section(_))) {
            return replace_table_spans(tree, path, &spans, toml).map(|()| None);
        }
        if !spans.is_empty() {
            return replace_dotted_table(tree, &idx, path, toml).map(|()| None);
        }
        if inline_ancestor_len(&proj.root, path).is_some() {
            return replace_inline_dotted_table(tree, &idx, &proj.root, path, toml).map(|()| None);
        }
    }
    let target = match idx.iter().find(|(p, _)| p == path).map(|(_, t)| t.clone()) {
        Some(t) => t,
        None => return Err(MutateError::NotFound),
    };
    // Replace of a whole `[[aot]]` entry or group, sub-sections included.
    if let Target::AotGroup | Target::AotEntry(_) = &target {
        let spans = table_member_spans(&idx, path);
        let Some((start, end)) = contiguous_span(&spans) else {
            return replace_table_spans(tree, path, &spans, toml).map(|()| None);
        };
        let parse = crate::model::toml_parse::parse(toml);
        if let Some(e) = parse.errors.first() {
            return Err(MutateError::Fragment(e.to_string()));
        }
        let frag = parse.into_syntax().clone_for_update();
        let els: Vec<_> = frag.children_with_tokens().collect();
        for e in &els {
            e.detach();
        }
        tree.splice_children(start..end, els);
        return Ok(None);
    }
    let is_keyed_entry = matches!(target, Target::Entry(_));
    let value = match target {
        Target::Entry(entry) => entry
            .children()
            .find(|c| c.kind() == SyntaxKind::VALUE)
            .ok_or(MutateError::NotFound)?,
        Target::ArrayElement(value) => value,
        _ => return Err(MutateError::Unsupported),
    };

    // The new scalar token from the fragment's first ENTRY's VALUE.
    let parse = crate::model::toml_parse::parse(toml);
    if let Some(e) = parse.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    let frag = parse.into_syntax().clone_for_update();
    // A keyed entry's fragment is the node's *complete* representation, so a
    // key it spells out must be the node's own: only the VALUE's content is
    // swapped below, so a differing key would be applied nowhere and reported
    // nowhere (MUTATIONS.md `Replace`, F14).
    //
    // The two synthetic carrier keys are exempt, because they mean "no key":
    // a value-only fragment is spelled `__k__ = <value>` (`cst_doc.rs:239`,
    // the kind-switch builders in `convert.rs`) and an array element's
    // `__elem__ = <value>` (`scalar_fragment(None, …)`). `inline_edit.rs`
    // already reads `__elem__` as keyless.
    if is_keyed_entry {
        if let Some(Seg::Key(want)) = path.last() {
            let frag_key = walk(&frag, "")
                .0
                .root
                .children
                .first()
                .map(|n| n.key.clone())
                .unwrap_or_default();
            let synthetic = frag_key.is_empty() || frag_key == "__k__" || frag_key == "__elem__";
            if !synthetic && &frag_key != want {
                return Err(MutateError::Fragment(format!(
                    "fragment key `{frag_key}` does not match `{want}`"
                )));
            }
        }
    }
    let new_value = frag
        .descendants()
        .find(|n| n.kind() == SyntaxKind::VALUE)
        .ok_or_else(|| MutateError::Fragment("fragment has no value".into()))?;

    // Swap the VALUE's content element — a scalar token OR an ARRAY / INLINE_TABLE
    // node — for the fragment's, preserving the VALUE wrapper and any trailing EOL
    // comment. Works for every combination, including a scalar↔structured *type
    // change* (e.g. `5` → `[1, 2]`).
    let is_content = |c: &taplo::syntax::SyntaxElement| match c {
        NodeOrToken::Token(t) => is_scalar_kind(t.kind()),
        NodeOrToken::Node(n) => matches!(n.kind(), SyntaxKind::ARRAY | SyntaxKind::INLINE_TABLE),
    };
    let old_content = value
        .children_with_tokens()
        .find(&is_content)
        .ok_or(MutateError::Unsupported)?;
    let new_content = new_value
        .children_with_tokens()
        .find(&is_content)
        .ok_or_else(|| MutateError::Fragment("fragment has no value".into()))?;
    let i = old_content.index();
    new_content.detach();
    value.splice_children(i..i + 1, vec![new_content]);
    let frag_comment = walk(&frag, "")
        .0
        .root
        .children
        .first()
        .and_then(|n| n.trailing_comment.clone());
    Ok(frag_comment)
}

/// `Mutation::SetTrailingComment` — set/change/clear the EOL comment of the keyed
/// scalar at `path`. The trailing `# …` is replaced textually between the value's
/// own content and the line's terminating newline (a comment can't span lines, so
/// the next `\n` is the safe right edge); the result is reparsed. Only a keyed
/// scalar entry is supported — array elements stay display-only.
pub(crate) fn set_trailing_comment(
    tree: &SyntaxNode,
    path: &[Seg],
    comment: Option<&str>,
) -> Result<SyntaxNode, MutateError> {
    let (_proj, idx) = walk(tree, "");
    let target = idx
        .iter()
        .find(|(p, _)| p == path)
        .map(|(_, t)| t.clone())
        .ok_or(MutateError::NotFound)?;
    // A `[section]` / `[[aot]]` header: the EOL comment sits after the closing
    // `]`, inside the header node (the NEWLINE is the header's sibling). Splice
    // there rather than through a VALUE.
    if let Target::Header(h) | Target::AotEntry(h) = &target {
        return set_header_trailing_comment(tree, h, comment);
    }
    let value = match target {
        Target::Entry(entry) => entry
            .children()
            .find(|c| c.kind() == SyntaxKind::VALUE)
            .ok_or(MutateError::NotFound)?,
        // A multiline-array element: the carried node is already its VALUE.
        Target::ArrayElement(value) => value,
        _ => return Err(MutateError::Unsupported),
    };
    // End of the value's *own* content (scalar token / array / inline table),
    // before any trailing whitespace + comment that the VALUE node also holds.
    let is_content = |c: &taplo::syntax::SyntaxElement| match c {
        NodeOrToken::Token(t) => is_scalar_kind(t.kind()),
        NodeOrToken::Node(n) => matches!(n.kind(), SyntaxKind::ARRAY | SyntaxKind::INLINE_TABLE),
    };
    let content = value
        .children_with_tokens()
        .find(&is_content)
        .ok_or(MutateError::Unsupported)?;
    let mut cut_start: usize = content.text_range().end().into();
    let full = tree.to_string();
    // Preserve a following separator comma (a multiline-array element is
    // `1,  # c`); a keyed entry has no comma, so this is a no-op for it.
    let rest = &full[cut_start..];
    let after_ws = rest.trim_start_matches([' ', '\t']);
    if after_ws.starts_with(',') {
        cut_start += (rest.len() - after_ws.len()) + 1;
    }
    let cut_end = crate::model::blank_lines::comment_slot_end(&full, cut_start, "#")?;
    let tail = match comment {
        Some(c) => format!("  {}", c.trim()),
        None => String::new(),
    };
    let new_text = format!("{}{}{}", &full[..cut_start], tail, &full[cut_end..]);
    reparse_document(&new_text)
}

/// Set/change/clear the EOL comment of a `[section]` / `[[aot]]` header. The
/// comment lives after the closing bracket(s), inside the header node; the splice
/// rewrites from the last `]` to the header node's end (the NEWLINE is outside it).
pub(crate) fn set_header_trailing_comment(
    tree: &SyntaxNode,
    header: &SyntaxNode,
    comment: Option<&str>,
) -> Result<SyntaxNode, MutateError> {
    let last_bracket = header
        .children_with_tokens()
        .filter_map(|c| c.into_token())
        .filter(|t| t.kind() == SyntaxKind::BRACKET_END)
        .last()
        .ok_or(MutateError::Unsupported)?;
    let cut_start: usize = last_bracket.text_range().end().into();
    let cut_end: usize = header.text_range().end().into();
    let full = tree.to_string();
    let tail = match comment {
        Some(c) => format!("  {}", c.trim()),
        None => String::new(),
    };
    let new_text = format!("{}{}{}", &full[..cut_start], tail, &full[cut_end..]);
    reparse_document(&new_text)
}

/// Replace the text of the standalone comment block at `path`. The block is the run
/// of `COMMENT` tokens (separated by single newlines) starting at the indexed
/// token; it is spliced with `text`'s lines, each validated to start with `#`.
pub(crate) fn edit_comment(tree: &SyntaxNode, path: &[Seg], text: &str) -> Result<(), MutateError> {
    if text
        .lines()
        .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
    {
        return Err(MutateError::Fragment(
            "comment lines must start with #".into(),
        ));
    }
    let (_, idx) = walk(tree, "");
    let first = match idx.iter().find(|(p, _)| p == path).map(|(_, t)| t.clone()) {
        Some(Target::Comment(t)) => t,
        Some(_) => return Err(MutateError::Unsupported),
        None => return Err(MutateError::NotFound),
    };
    let parent = first.parent().ok_or(MutateError::NotFound)?;
    let (start, end) = comment_block_range(&parent, &first);

    // New COMMENT/NEWLINE elements from parsing the replacement (drop a trailing
    // newline — the block's following newline stays in place).
    let frag = crate::model::toml_parse::parse(text)
        .into_syntax()
        .clone_for_update();
    let mut els: Vec<_> = frag.children_with_tokens().collect();
    while matches!(els.last(), Some(NodeOrToken::Token(t)) if t.kind() == SyntaxKind::NEWLINE) {
        els.pop();
    }
    for e in &els {
        e.detach();
    }
    parent.splice_children(start..end, els);
    Ok(())
}

/// The document text without the nodes at `paths`, all of them addressed in
/// `syntax` as it stands. Covers the same extents as [`delete`], which `Move`
/// uses on its mutable tree.
pub(crate) fn delete_many(syntax: &SyntaxNode, paths: &[Vec<Seg>]) -> Result<String, MutateError> {
    let (proj, idx) = walk(syntax, "");
    let mut by_path = std::collections::HashMap::new();
    for (p, t) in &idx {
        by_path.entry(p.as_slice()).or_insert(t);
    }
    let full = syntax.to_string();
    let start_of = |e: &SyntaxElement| usize::from(e.text_range().start());
    let root: Vec<SyntaxElement> = syntax.children_with_tokens().collect();
    // Ranges of ROOT children (whole lines and sections) never affect each other.
    let mut lines: Vec<(usize, usize)> = Vec::new();
    // Items of an array or inline table share separators, so those are removed
    // one after another from the collection's child list:
    // `(is a comment, start offset)`.
    let mut nested: std::collections::HashMap<SyntaxNode, Vec<(bool, usize)>> = Default::default();
    for path in paths {
        if path.is_empty() {
            return Err(MutateError::Unsupported);
        }
        if node_at(&proj.root, path)
            .is_some_and(|n| matches!(n.kind, NodeKind::Table | NodeKind::ArrayOfTables))
        {
            let spans = table_member_spans(&idx, path);
            if !spans.is_empty() {
                lines.extend(spans.iter().map(|s| match s {
                    MemberSpan::Entry(e) => {
                        (e.index(), extend_over_newline_in(&root, e.index() + 1))
                    }
                    MemberSpan::Section(s) => (s.start(), s.end()),
                }));
                continue;
            }
            if inline_ancestor_len(&proj.root, path).is_some() {
                let members = inline_member_entries(&idx, path);
                if !members.is_empty() {
                    for m in members {
                        let parent = m.parent().ok_or(MutateError::NotFound)?;
                        let at = m.text_range().start().into();
                        nested.entry(parent).or_default().push((false, at));
                    }
                    continue;
                }
            }
        }
        match by_path.get(path.as_slice()).ok_or(MutateError::NotFound)? {
            Target::Comment(first) => {
                let parent = first.parent().ok_or(MutateError::NotFound)?;
                if parent == *syntax {
                    lines.push(comment_lines(&root, first.index()));
                } else {
                    let at = first.text_range().start().into();
                    nested.entry(parent).or_default().push((true, at));
                }
            }
            Target::Entry(n) | Target::ArrayElement(n) => {
                let parent = n.parent().ok_or(MutateError::NotFound)?;
                match parent.kind() {
                    SyntaxKind::ROOT => {
                        lines.push((n.index(), extend_over_newline_in(&root, n.index() + 1)))
                    }
                    SyntaxKind::INLINE_TABLE | SyntaxKind::ARRAY => {
                        let at = n.text_range().start().into();
                        nested.entry(parent).or_default().push((false, at));
                    }
                    _ => return Err(MutateError::Unsupported),
                }
            }
            // Tables all have member spans.
            Target::Header(_) | Target::AotEntry(_) | Target::AotGroup => {
                return Err(MutateError::NotFound)
            }
        }
    }
    let offset = |i: usize| root.get(i).map_or(full.len(), start_of);
    let mut cuts: Vec<(usize, usize)> = lines
        .into_iter()
        .map(|(start, end)| (offset(start), offset(end)))
        .collect();
    for (parent, mut targets) in nested {
        let mut els: Vec<SyntaxElement> = parent.children_with_tokens().collect();
        // Comments first: removing the element between two comments would join
        // them into one block, and deleting the first would then take both.
        targets.sort_unstable_by_key(|&(is_comment, at)| (!is_comment, std::cmp::Reverse(at)));
        targets.dedup();
        for (is_comment, at) in targets {
            let i = els
                .binary_search_by_key(&at, start_of)
                .map_err(|_| MutateError::NotFound)?;
            let (start, end) = if is_comment {
                comment_lines(&els, i)
            } else {
                seq_element_span(&els, i)
            };
            cuts.extend(els.drain(start..end).map(|e| {
                let r = e.text_range();
                (r.start().into(), r.end().into())
            }));
        }
    }
    Ok(crate::model::cuts::apply(&full, cuts))
}

/// The child range of the comment block starting at `first`, with its line indent
/// and closing newline.
fn comment_lines(els: &[SyntaxElement], first: usize) -> (usize, usize) {
    let (start, end) = comment_block_range_in(els, first);
    (
        retract_over_line_indent(els, start),
        extend_over_newline_in(els, end),
    )
}

/// The end (exclusive ROOT-child index) of the section `header` opens: the next
/// header of any kind, or the comment that touches it.
///
/// Walks from the header instead of collecting every ROOT child, which made a
/// single-section Move O(document) per member. `header` must be a direct child of
/// the tree the caller splices.
fn section_end(header: &SyntaxNode) -> usize {
    let mut k = header.index() + 1;
    let mut sib = header.next_sibling_or_token();
    while let Some(el) = sib {
        match &el {
            NodeOrToken::Node(n) if is_header(n) => return touching_comment_start(n, |_| true),
            _ => {}
        }
        k += 1;
        sib = el.next_sibling_or_token();
    }
    k
}

/// The ROOT-child index where the comment that touches `header` from above starts,
/// with its line indent. `header`'s own index when there is none, or when `wanted`
/// refuses the comment (asked with the index of its first `#` line).
pub(crate) fn touching_comment_start(header: &SyntaxNode, wanted: impl Fn(usize) -> bool) -> usize {
    let mut first = None;
    let mut start = header.index();
    let mut above = header.prev_sibling_or_token();
    while let Some(NodeOrToken::Token(t)) = above {
        match t.kind() {
            SyntaxKind::COMMENT => {
                first = Some(t.index());
                start = t.index();
            }
            SyntaxKind::WHITESPACE if first == Some(t.index() + 1) => start = t.index(),
            // A blank line: what is above belongs to the section before.
            SyntaxKind::NEWLINE if t.text().matches('\n').count() > 1 => break,
            _ => {}
        }
        above = t.prev_sibling_or_token();
    }
    match first {
        Some(c) if wanted(c) => start,
        _ => header.index(),
    }
}

/// The byte offset just past the node at `path`'s **contiguous extent** — the
/// anchor `Mutation::SetTrailingBlankLines` splices at. Deliberately the same
/// extent [`delete_many`] covers (nested sub-tables are inside a `[table]` or a
/// `[[aot]]` entry; a comment touching the next header is not),
/// so "the blank lines after this node" means the same thing as "the lines a
/// delete of this node would remove".
pub(crate) fn extent_end_offset(tree: &SyntaxNode, path: &[Seg]) -> Result<usize, MutateError> {
    let (_proj, idx) = walk(tree, "");
    let target = idx
        .iter()
        .find(|(p, _)| p == path)
        .map(|(_, t)| t.clone())
        .ok_or(MutateError::NotFound)?;
    let full = tree.to_string();
    // The header-anchored targets express their extent as an index into the
    // ROOT's own child list; convert it to the byte offset where the first
    // element *after* the extent starts (or EOF).
    let els: Vec<_> = tree.children_with_tokens().collect();
    let idx_to_offset = |i: usize| -> usize {
        els.get(i)
            .map(|e| usize::from(e.text_range().start()))
            .unwrap_or_else(|| full.len())
    };
    let end = match &target {
        // A section's extent already includes any blank separator below it; the
        // shared `anchor_at` retraction pulls back over it so an existing run
        // stays after the anchor and is therefore replaceable.
        Target::Header(header) | Target::AotEntry(header) => {
            let mut end = None;
            for s in table_member_spans(&idx, path) {
                let MemberSpan::Section(s) = s else { continue };
                if s.header == *header || end == Some(s.start()) {
                    end = Some(s.end());
                }
            }
            idx_to_offset(end.ok_or(MutateError::NotFound)?)
        }
        Target::AotGroup => {
            let spans = table_member_spans(&idx, path);
            let Some(MemberSpan::Section(last)) = spans.last() else {
                return Err(MutateError::NotFound);
            };
            idx_to_offset(last.end())
        }
        // A keyed entry or an array element: its own span.
        Target::Entry(n) | Target::ArrayElement(n) => usize::from(n.text_range().end()),
        // A comment *block*: past its last `#` line, not its first. Consecutive
        // lines project as one Comment node, so the run follows the whole block.
        Target::Comment(t) => {
            let parent = t.parent().ok_or(MutateError::NotFound)?;
            let (_, blk_end) = comment_block_range(&parent, t);
            parent
                .children_with_tokens()
                .nth(blk_end.saturating_sub(1))
                .map_or_else(
                    || usize::from(t.text_range().end()),
                    |e| usize::from(e.text_range().end()),
                )
        }
    };
    // A node sharing its line with an inline collection's other members has no
    // run of its own (`blank_lines::owns_line_tail`).
    if !crate::model::blank_lines::owns_line_tail(&full, end, &["#"]) {
        return Err(MutateError::Unsupported);
    }
    Ok(crate::model::blank_lines::anchor_at(&full, end))
}

/// Remove the comma-separated element at child index `vi` from an `ARRAY` or
/// `INLINE_TABLE`, taking one `,` separator with it (the one after the element, or —
/// for the last element — the one before) plus the adjacent run of whitespace/
/// newlines, so `[1, 2, 3]` → `[1, 3]` and `{ x = 1, y = 2 }` → `{ y = 2 }`. The
/// element's own `#` comment goes too.
///
/// The **last** element of a *trailing-comma* multiline array takes the comma
/// after it, which leaves that element's own indent stranded in front of the `]`
/// (`[\n  1,\n  2,\n]` → `[\n  1,\n  ]`). So when nothing follows, the span also
/// retracts back over the plain whitespace before the element — stopping at the
/// newline, which the `]` still needs.
pub(crate) fn delete_seq_element(arr: &SyntaxNode, vi: usize) {
    let els: Vec<_> = arr.children_with_tokens().collect();
    let (start, end) = seq_element_span(&els, vi);
    arr.splice_children(start..end, vec![]);
}

/// The child range [`delete_seq_element`] removes.
fn seq_element_span(els: &[SyntaxElement], vi: usize) -> (usize, usize) {
    let kind = |i: usize| els.get(i).map(|e| e.kind());
    let is_trivia =
        |i: usize| matches!(kind(i), Some(SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE));
    let comment = trailing_comment_index(els, vi);
    // Comma after the element (skipping trivia)?
    let mut j = vi + 1;
    while is_trivia(j) {
        j += 1;
    }
    if kind(j) == Some(SyntaxKind::COMMA) {
        let mut start = vi;
        let mut end = comment.map_or(j, |c| c.max(j)) + 1;
        let shares_line = els[..vi]
            .iter()
            .rev()
            .take_while(|e| e.kind() != SyntaxKind::NEWLINE)
            .any(|e| e.kind() == SyntaxKind::VALUE);
        if comment.is_some() && shares_line {
            // The line stays with the elements ahead of this one.
            while kind(start - 1) == Some(SyntaxKind::WHITESPACE) {
                start -= 1;
            }
            return (start, end);
        }
        while is_trivia(end) {
            end += 1;
        }
        // Only the very tail: nothing but trivia and the closing bracket left. A
        // surviving element *or comment* after the cut still owns that indent.
        let tail_is_bracket = els[end..].iter().all(|e| {
            matches!(
                e.kind(),
                SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE | SyntaxKind::BRACKET_END
            )
        });
        if tail_is_bracket {
            while start > 0 && kind(start - 1) == Some(SyntaxKind::WHITESPACE) {
                start -= 1;
            }
        }
        return (start, end);
    }
    // Last element: take the preceding comma + trivia.
    let mut start = vi;
    while start > 0 && is_trivia(start - 1) {
        start -= 1;
    }
    if start > 0 && kind(start - 1) == Some(SyntaxKind::COMMA) {
        start -= 1;
    }
    (start, comment.unwrap_or(vi) + 1)
}

/// The index of the `#` comment on the line of the array element at `vi`, after its
/// comma or, for the last element, right after it. taplo keeps the comment of a
/// scalar that has no comma inside the element.
fn trailing_comment_index(els: &[SyntaxElement], vi: usize) -> Option<usize> {
    let is_gap = |e: &SyntaxElement| matches!(e.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMA);
    let next = vi + 1 + els[vi + 1..].iter().position(|e| !is_gap(e))?;
    (els[next].kind() == SyntaxKind::COMMENT).then_some(next)
}

/// An array element as source, with its `#` comment.
pub(crate) fn array_element_text(value: &SyntaxNode) -> String {
    let text = value.to_string().trim().to_string();
    let els: Vec<SyntaxElement> = match value.parent() {
        Some(arr) => arr.children_with_tokens().collect(),
        None => return text,
    };
    let Some(comment) = trailing_comment_index(&els, value.index()) else {
        return text;
    };
    let gap: String = els[value.index() + 1..comment]
        .iter()
        .filter(|e| e.kind() == SyntaxKind::WHITESPACE)
        .map(|e| e.to_string())
        .collect();
    let gap = if gap.is_empty() { " " } else { gap.as_str() };
    format!("{text}{gap}{}", els[comment].to_string().trim_end())
}

/// Insert a standalone comment line into a *multiline* array at the projected
/// full-sequence `index` (counting elements + standalone comments alike). The
/// comment lands on its own line before the slot's element/comment, indented to
/// match the array's existing lines; an out-of-range index appends before `]`.
pub(crate) fn array_insert_comment(
    idx: &CstIndex,
    array_path: &[Seg],
    index: usize,
    text: &str,
) -> Result<(), MutateError> {
    let arr = entry_array(idx, array_path)?;
    let els: Vec<_> = arr.children_with_tokens().collect();

    // Indent = the whitespace before the first element/comment line, else two spaces.
    let indent = els
        .iter()
        .enumerate()
        .find_map(|(i, e)| match e {
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::WHITESPACE => match els.get(i + 1) {
                Some(NodeOrToken::Node(n)) if n.kind() == SyntaxKind::VALUE => {
                    Some(t.text().to_string())
                }
                Some(NodeOrToken::Token(c)) if c.kind() == SyntaxKind::COMMENT => {
                    Some(t.text().to_string())
                }
                _ => None,
            },
            _ => None,
        })
        .unwrap_or_else(|| "  ".to_string());

    // Slot anchors: each VALUE node + each standalone COMMENT token (a COMMENT with a
    // NEWLINE since the last value), in order, by their `els` position — matching the
    // projection's full-sequence indexing.
    let mut slots: Vec<usize> = Vec::new();
    let mut newline_since_value = true;
    for (i, e) in els.iter().enumerate() {
        match e {
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::VALUE => {
                slots.push(i);
                newline_since_value = false;
            }
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::NEWLINE => newline_since_value = true,
                SyntaxKind::COMMENT if newline_since_value => slots.push(i),
                _ => {}
            },
            _ => {}
        }
    }

    let mut line = comment_line_elements(&indent, text)?;
    let at = if let Some(&ci) = slots.get(index) {
        // Before the slot's line: its leading indent WS if present, else the token.
        if ci > 0
            && matches!(els.get(ci - 1), Some(NodeOrToken::Token(t)) if t.kind() == SyntaxKind::WHITESPACE)
        {
            ci - 1
        } else {
            ci
        }
    } else {
        // Append before the closing bracket.
        els.iter()
            .position(|e| matches!(e, NodeOrToken::Token(t) if t.kind() == SyntaxKind::BRACKET_END))
            .ok_or(MutateError::Unsupported)?
    };
    // Elements can share a line; the comment needs its own, or it becomes the
    // trailing comment of the element before it.
    let shares_line = els[..at]
        .iter()
        .rev()
        .take_while(|e| e.kind() != SyntaxKind::NEWLINE)
        .any(|e| matches!(e.kind(), SyntaxKind::VALUE | SyntaxKind::COMMENT));
    if shares_line {
        line.splice(0..0, trivia_tokens("\n"));
    }
    arr.splice_children(at..at, line);
    Ok(())
}

/// Resolve a keyed-array path to its `ARRAY` syntax node (via the entry's VALUE).
pub(crate) fn entry_array(idx: &CstIndex, array_path: &[Seg]) -> Result<SyntaxNode, MutateError> {
    match idx.iter().find(|(p, _)| p == array_path).map(|(_, t)| t) {
        Some(Target::Entry(entry)) => entry
            .children()
            .find(|c| c.kind() == SyntaxKind::VALUE)
            .and_then(|v| struct_node(&v))
            .filter(|n| n.kind() == SyntaxKind::ARRAY)
            .ok_or(MutateError::Unsupported),
        _ => Err(MutateError::Unsupported),
    }
}

/// Rewrite a single-line array as multiline — one element per line with a
/// trailing comma, two-space indent — so it can hold standalone comment lines.
/// Elements keep their exact source repr; a trailing comment after the array on
/// the entry line is outside the `ARRAY` node and stays put.
pub(crate) fn array_make_multiline(arr: &SyntaxNode) -> Result<(), MutateError> {
    let elems: Vec<String> = arr
        .children_with_tokens()
        .filter_map(|c| match c {
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::VALUE => {
                Some(n.to_string().trim().to_string())
            }
            _ => None,
        })
        .collect();
    let mut s = String::from("[\n");
    for e in &elems {
        s.push_str("  ");
        s.push_str(e);
        s.push_str(",\n");
    }
    s.push(']');
    let parse = crate::model::toml_parse::parse(&format!("x = {s}\n"));
    if let Some(e) = parse.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    let root = parse.into_syntax().clone_for_update();
    let new_arr = root
        .descendants()
        .find(|n| n.kind() == SyntaxKind::ARRAY)
        .ok_or(MutateError::Unsupported)?;
    new_arr.detach();
    let parent = arr.parent().ok_or(MutateError::NotFound)?;
    let i = arr.index();
    parent.splice_children(i..i + 1, vec![NodeOrToken::Node(new_arr)]);
    Ok(())
}

/// Fresh `WHITESPACE COMMENT NEWLINE` elements for each line of `text`, indented.
pub(crate) fn comment_line_elements(
    indent: &str,
    text: &str,
) -> Result<Vec<taplo::syntax::SyntaxElement>, MutateError> {
    let mut s = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with('#') {
            return Err(MutateError::Fragment(
                "comment lines must start with #".into(),
            ));
        }
        s.push_str(indent);
        s.push_str(line);
        s.push('\n');
    }
    let frag = crate::model::toml_parse::parse(&s)
        .into_syntax()
        .clone_for_update();
    let els: Vec<_> = frag.children_with_tokens().collect();
    for e in &els {
        e.detach();
    }
    Ok(els)
}

/// Insert a standalone comment block at the projected `target` position. Comments
/// are independent nodes — no key, no collision.
pub(crate) fn insert_comment(
    tree: &SyntaxNode,
    target: &InsTarget,
    text: &str,
) -> Result<(), MutateError> {
    if text
        .lines()
        .any(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
    {
        return Err(MutateError::Fragment(
            "comment lines must start with #".into(),
        ));
    }
    let (proj, idx) = walk(tree, "");
    use crate::model::node::NodeKind;
    let parent = node_at(&proj.root, &target.parent).ok_or(MutateError::NotFound)?;
    // A synthetic `[T/D]` table *inside an inline table* projects as `Table`, but
    // its members live in a `{ … }`, which holds no comments.
    if matches!(parent.kind, NodeKind::Table)
        && inline_ancestor_len(&proj.root, &target.parent).is_some()
    {
        return Err(MutateError::Illegal(
            "comments can only be inserted into a table, the document, or a multiline array".into(),
        ));
    }
    match parent.kind {
        NodeKind::Root | NodeKind::Table => {} // decor slot — handled below
        // A multiline array can hold a standalone comment line; a single-line array
        // can't (a `#` would comment out the closing bracket), so it is upgraded to
        // multiline first. Inline tables / AoT groups never hold comments.
        NodeKind::Array if parent.value.is_none() => {
            return array_insert_comment(&idx, &target.parent, target.index, text);
        }
        NodeKind::Array => {
            let arr = entry_array(&idx, &target.parent)?;
            array_make_multiline(&arr)?;
            // The entry in `idx` is still live; array_insert_comment re-resolves
            // the (now multiline) ARRAY through it.
            return array_insert_comment(&idx, &target.parent, target.index, text);
        }
        _ => {
            return Err(MutateError::Illegal(
                "comments can only be inserted into a table, the document, or a multiline array"
                    .into(),
            ));
        }
    }
    let in_table = matches!(parent.kind, NodeKind::Table);
    // A table of only `[a.s]` sections is not one: its comments go above those.
    let members = match in_table && matches!(target.parent.last(), Some(Seg::Key(_))) {
        true => table_member_spans(&idx, &target.parent),
        false => Vec::new(),
    };
    let only_sections =
        !members.is_empty() && members.iter().all(|s| matches!(s, MemberSpan::Section(_)));
    // A synthetic `[T/D]` table holds no comments: a comment pasted "into" it
    // lands at the scope level directly above the table's first member, as an
    // independent node.
    let dotted_anchor =
        if in_table && !only_sections && is_headerless_table(&idx, &proj.root, &target.parent) {
            dotted_member_entries(&idx, &target.parent)
                .first()
                .map(|e| e.index())
        } else {
            None
        };
    let (at, apart) = match dotted_anchor {
        Some(i) => (i, false),
        None if in_table => table_comment_at(tree, &proj.root, &idx, parent, target)?,
        None => {
            let at = resolve_insert_at(tree, &proj.root, &idx, target)?;
            // Touching `[p.q]`, it would be a comment of `p`.
            let first = idx.iter().find_map(|(_, t)| match t {
                Target::Header(h) | Target::AotEntry(h) => Some(h),
                _ => None,
            });
            let apart = first.is_some_and(|h| {
                header_path(h).len() > 1 && touching_comment_start(h, |_| true) == at
            });
            (at, apart)
        }
    };
    // `# …\n` per line, so each comment lands on its own line before the anchor.
    let mut frag_text = if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    };
    if apart {
        frag_text.push('\n');
    }
    let frag = crate::model::toml_parse::parse(&frag_text)
        .into_syntax()
        .clone_for_update();
    let els: Vec<_> = frag.children_with_tokens().collect();
    for e in &els {
        e.detach();
    }
    tree.splice_children(at..at, els);
    Ok(())
}

/// Where a comment put into the table `parent` is still that table's, and whether a
/// blank line has to follow it. A comment touching a header belongs to the parent of
/// that header, any other one to the section above.
fn table_comment_at(
    tree: &SyntaxNode,
    root: &Node,
    idx: &CstIndex,
    parent: &Node,
    target: &InsTarget,
) -> Result<(usize, bool), MutateError> {
    let is_table = |c: &Node| {
        matches!(c.kind, NodeKind::Table | NodeKind::ArrayOfTables) && c.format != Format::Dotted
    };
    let own = own_header(idx, &target.parent);
    let rows = &parent.children;
    let append = target.index >= rows.len();
    // Below the last sub-table there is no place that is still the parent's.
    let index = match (append, &own) {
        (false, _) => target.index,
        (true, None) => rows.iter().rposition(is_table).unwrap_or(rows.len()),
        (true, Some(own)) => rows
            .iter()
            .position(|c| {
                is_table(c) && node_start_root_index(idx, c).is_some_and(|i| i > own.index())
            })
            .unwrap_or(rows.len()),
    };
    let target = InsTarget {
        parent: target.parent.clone(),
        index,
    };
    let mut at = resolve_insert_at(tree, root, idx, &target)?;
    if append && next_is_header(tree, at) {
        if let Some(header) = tree
            .children_with_tokens()
            .nth(at)
            .and_then(|e| e.into_node())
        {
            at = touching_comment_start(&header, |_| true);
        }
    }
    let Some(own) = own else {
        return Ok((at, false));
    };
    let below = |h: &&SyntaxNode| h.index() > own.index();
    let next = idx.iter().find_map(|(_, t)| match t {
        Target::Header(h) | Target::AotEntry(h) => Some(h).filter(below),
        _ => None,
    });
    let past_own = next.is_some_and(|n| at > n.index()) || at < own.index();
    let has_own_header = |c: &Node| {
        idx.iter()
            .any(|(p, t)| *p == c.path && matches!(t, Target::Header(_) | Target::AotGroup))
    };
    if past_own {
        if rows
            .get(index)
            .is_some_and(|c| !is_table(c) || has_own_header(c))
        {
            return Ok((at, false));
        }
        at = own_section_end(tree, &own);
        return Ok((at, joins_a_comment(tree, at)));
    }
    let apart = match next.filter(|n| n.index() == at) {
        // Below a comment that touches the header, it becomes a part of that one.
        Some(n) => touching_comment_start(n, |_| true) == at,
        None => append && joins_a_comment(tree, at),
    };
    Ok((at, apart))
}

/// Toggle the node at `path` between live and commented-out. A live entry becomes a
/// `# …` comment of its source line; a comment is uncommented by stripping the `#`
/// and reparsing as live TOML. Gives back the new document text.
pub(crate) fn remark(tree: &SyntaxNode, path: &[Seg]) -> Result<String, MutateError> {
    let (proj, idx) = walk(tree, "");
    let target = match idx.iter().find(|(p, _)| p == path).map(|(_, t)| t.clone()) {
        Some(t) => t,
        // No single syntax element addresses `path` directly — an implicit or
        // mixed table exists only via child section headers/dotted members, no
        // `[table]` header of its own (`docs/reference/MUTATIONS.md` *Member spans*: e.g. `[profile]`
        // absent, only `[profile.release]` written). Fan out over its member
        // spans instead, mirroring `delete()`'s `table_member_spans` fallback.
        None => {
            let is_table =
                node_at(&proj.root, path).is_some_and(|n| matches!(n.kind, NodeKind::Table));
            if is_table && matches!(path.last(), Some(Seg::Key(_))) {
                let spans = table_member_spans(&idx, path);
                if !spans.is_empty() {
                    return Ok(remark_table_spans(tree, &spans));
                }
            }
            return Err(MutateError::NotFound);
        }
    };
    match target {
        // Comment out a single entry, line by line.
        Target::Entry(entry) => {
            let parent = entry.parent().ok_or(MutateError::NotFound)?;
            if parent.kind() != SyntaxKind::ROOT {
                return Err(MutateError::Unsupported);
            }
            Ok(remark_table_spans(tree, &[MemberSpan::Entry(entry)]))
        }
        // An element of a multiline array: its lines (with the `,` and the EOL
        // comment) become `#` lines. Elements it shares a line with move to lines
        // of their own, or they would be commented out too.
        Target::ArrayElement(value) => {
            let arr = value.parent().ok_or(MutateError::NotFound)?;
            if arr.kind() != SyntaxKind::ARRAY || !arr.text().to_string().contains('\n') {
                return Err(MutateError::Unsupported);
            }
            let base: usize = arr.text_range().start().into();
            let mut start: usize = value.text_range().start().into();
            let mut end = array_element_line_end(&arr, &value);
            let src = arr.text().to_string();
            let line = src[..start - base].rfind('\n').map_or(0, |i| i + 1);
            let ahead = &src[line..start - base];
            let indent = match line {
                0 => "  ",
                _ => &ahead[..ahead.len() - ahead.trim_start_matches([' ', '\t']).len()],
            };
            let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
            let mut text = String::new();
            if ahead != indent && ahead.trim() != "[" {
                text = format!("{newline}{indent}");
            }
            let block = src[start - base..end - base].trim_end();
            text += &comment_out_element(block, indent);
            if text.starts_with(newline) {
                start = base + ahead.trim_end().len() + line;
            }
            match src[end - base..].trim_start_matches([' ', '\t']) {
                "]" => text += newline,
                rest if rest.starts_with(['\r', '\n']) => {}
                rest => {
                    end = base + src.len() - rest.len();
                    text += &format!("{newline}{indent}");
                }
            }
            array_rewrite_span(tree, &arr, start, end, &text)
        }
        // A comment INSIDE an array: the recovered text is element source, not
        // a document, so it goes back through the array rewrite rather than
        // the ROOT splice below.
        Target::Comment(first)
            if first
                .parent()
                .is_some_and(|p| p.kind() == SyntaxKind::ARRAY) =>
        {
            let arr = first.parent().expect("checked by the guard");
            let (start, end, recovered) = array_comment_block(&arr, &first);
            let whole = array_rewrite_span(tree, &arr, start, end, recovered.trim_end());
            if !matches!(whole, Err(MutateError::Fragment(_))) {
                return whole;
            }
            let reads = |text: &str| {
                let parse = crate::model::toml_parse::parse(&format!("a = [\n{text}\n]\n"));
                let root = parse.clone().into_syntax();
                let arr = root.descendants().find(|n| n.kind() == SyntaxKind::ARRAY);
                parse.errors.is_empty()
                    && arr.is_some_and(|a| a.children().any(|c| c.kind() == SyntaxKind::VALUE))
            };
            let old = &tree.to_string()[start..end];
            match last_rows_live(old, &recovered, |l| !l.starts_with('#'), reads) {
                Some(new) => array_rewrite_span(tree, &arr, start, end, new.trim_end()),
                None => whole,
            }
        }
        // Uncomment a comment block: strip `#` and reparse the lines as live TOML.
        Target::Comment(first) => {
            let parent = first.parent().ok_or(MutateError::NotFound)?;
            let (start, end) = comment_block_range(&parent, &first);
            let els: Vec<_> = parent.children_with_tokens().collect();
            let stripped: String = els[start..end].iter().map(uncommented).collect();
            let full = tree.to_string();
            let from = usize::from(els[start].text_range().start());
            let to = els
                .get(end)
                .map_or(full.len(), |e| e.text_range().start().into());
            let parse = crate::model::toml_parse::parse(&stripped);
            let stripped = match parse.errors.first() {
                None => stripped,
                Some(e) => {
                    let starts =
                        |l: &str| l.starts_with('[') || !l.starts_with('#') && l.contains('=');
                    let reads =
                        |text: &str| crate::model::toml_parse::parse(text).errors.is_empty();
                    last_rows_live(&full[from..to], &stripped, starts, reads)
                        .ok_or_else(|| MutateError::Fragment(e.to_string()))?
                }
            };
            Ok(format!("{}{stripped}{}", &full[..from], &full[to..]))
        }
        // Comment out a whole `[table]` / `[[aot]]` entry, line by line.
        Target::Header(_) | Target::AotEntry(_) => {
            Ok(remark_table_spans(tree, &table_member_spans(&idx, path)))
        }
        _ => Err(MutateError::Unsupported),
    }
}

/// `old`, the lines of a comment, with the last of them that read as rows taken
/// from `live`, the same lines without their `#`.
fn last_rows_live(
    old: &str,
    live: &str,
    starts: impl Fn(&str) -> bool,
    reads: impl Fn(&str) -> bool,
) -> Option<String> {
    let live: Vec<&str> = live.split('\n').collect();
    let (start, end) = crate::model::uncomment::last_rows(&live, starts, reads)?;
    let lines = old.split('\n').enumerate();
    let new = lines.map(|(i, l)| {
        if (start..end).contains(&i) {
            live[i]
        } else {
            l
        }
    });
    Some(new.collect::<Vec<_>>().join("\n"))
}

/// Comment out each of a table's member spans, each in its own place. The text
/// is rebuilt at once, as a splice per span would go through the whole tree each time.
fn remark_table_spans(tree: &SyntaxNode, spans: &[MemberSpan]) -> String {
    let full = tree.to_string();
    let root: Vec<SyntaxElement> = tree.children_with_tokens().collect();
    let offset = |i: usize| {
        root.get(i)
            .map_or(full.len(), |e| usize::from(e.text_range().start()))
    };
    let ranges: Vec<(usize, usize)> = spans
        .iter()
        .map(|s| match s {
            MemberSpan::Entry(e) => (e.index(), e.index() + 1),
            MemberSpan::Section(s) => (s.start(), s.end()),
        })
        .collect();
    let mut out = String::with_capacity(full.len() * 2);
    let mut from = 0;
    for (nth, (s, &(i, end))) in spans.iter().zip(&ranges).enumerate() {
        // What follows is a comment of the next section: two touching
        // comments would be one, and could not be uncommented apart.
        let apart = matches!(s, MemberSpan::Section(_))
            && ranges.get(nth + 1).map(|r| r.0) != Some(end)
            && matches!(root.get(end), Some(NodeOrToken::Token(_)));
        out.push_str(&full[from..offset(i)]);
        out.push_str(&commented_lines(&full[offset(i)..offset(end)], apart));
        from = offset(end);
    }
    out.push_str(&full[from..]);
    out
}

/// `raw` with `# ` before each line. `apart` leaves the blank lines below as they
/// are, and adds one if there is none.
fn commented_lines(raw: &str, apart: bool) -> String {
    let body = match apart {
        true => raw.trim_end(),
        false => raw.strip_suffix('\n').unwrap_or(raw),
    };
    let commented: String = body
        .split('\n')
        .map(|l| {
            if l.is_empty() {
                "#".to_string()
            } else {
                format!("# {l}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut newline = raw[body.len()..].to_string();
    if apart && newline.matches('\n').count() < 2 {
        newline = newline.repeat(2);
    }
    commented + &newline
}

/// The document with `start..end`, a piece of the array `arr`, replaced by
/// `new_text`. The array is parsed by itself first, so the error is about the
/// fragment.
fn array_rewrite_span(
    tree: &SyntaxNode,
    arr: &SyntaxNode,
    start: usize,
    end: usize,
    new_text: &str,
) -> Result<String, MutateError> {
    let full = tree.to_string();
    let range = arr.text_range();
    let head = &full[usize::from(range.start())..start];
    let tail = &full[end..usize::from(range.end())];
    let parse = crate::model::toml_parse::parse(&format!("__a__ = {head}{new_text}{tail}\n"));
    match parse.errors.first() {
        Some(err) => Err(MutateError::Fragment(err.to_string())),
        None => Ok(format!("{}{new_text}{}", &full[..start], &full[end..])),
    }
}

/// The byte offset just past an array element's line content: the element,
/// its `,` separator, and its own EOL comment — but not the newline. That is
/// the span the remark direction turns into one `#` line, so a trailing
/// comment travels with the element instead of being stranded live.
fn array_element_line_end(arr: &SyntaxNode, value: &SyntaxNode) -> usize {
    let els: Vec<_> = arr.children_with_tokens().collect();
    let mut end: usize = value.text_range().end().into();
    for e in els.iter().skip(value.index() + 1) {
        match e {
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::COMMA | SyntaxKind::COMMENT => end = t.text_range().end().into(),
                SyntaxKind::WHITESPACE => {}
                _ => break,
            },
            _ => break,
        }
    }
    end
}

/// `block`, an array element's lines, as `#` lines: a line indented like the
/// element keeps that indent in front of the `#`, any other gets it in column 0,
/// so [`array_comment_block`] gives every line back as it was.
fn comment_out_element(block: &str, indent: &str) -> String {
    let lines = block.split('\n').enumerate().map(|(i, l)| {
        let (lead, rest) = match l.strip_prefix(indent) {
            Some(rest) if i > 0 => (indent, rest),
            _ => ("", l),
        };
        match rest.trim_end_matches('\r') {
            "" => format!("{lead}#{rest}"),
            _ => format!("{lead}# {rest}"),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The byte span of the `#` block starting at `first` inside an array, plus the
/// text under its `# ` leaders. The block is one projected node, so un-remarking it
/// restores every element that was remarked into it.
fn array_comment_block(arr: &SyntaxNode, first: &SyntaxToken) -> (usize, usize, String) {
    let els: Vec<_> = arr.children_with_tokens().collect();
    let (start, end) = comment_block_range_in(&els, first.index());
    let text = els[start..end].iter().map(uncommented).collect();
    (
        els[start].text_range().start().into(),
        els[end - 1].text_range().end().into(),
        text,
    )
}

/// A comment's text without its `# `; the file's own line ends and indents as is.
fn uncommented(e: &SyntaxElement) -> String {
    let text = e.to_string();
    if e.kind() != SyntaxKind::COMMENT {
        return text;
    }
    let text = text.strip_prefix('#').unwrap_or(&text);
    text.strip_prefix(' ').unwrap_or(text).to_string()
}
