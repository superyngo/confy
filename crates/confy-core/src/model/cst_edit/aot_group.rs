//! `[[array-of-tables]]` group span/insert/entry-extraction helpers — split
//! out of `cst_edit.rs` (Task 15, 2026-08-11 audit remediation).

use super::keys::prefix_entry_text;
use super::move_paste::rewrite_last_key;
use super::replace_delete::{
    key_path, path_key_display, section_end_strict_from, table_member_spans, MemberSpan,
};
use super::tree_nav::{element_root_index, fragment_key_segs};
use crate::model::cst_project::{header_path, CstIndex};
use crate::model::document::{MutateError, OnCollision};
use crate::model::node::{Node, Seg};
use taplo::rowan::NodeOrToken;
use taplo::syntax::{SyntaxKind, SyntaxNode};

/// The contiguous root-child span `[start, end)` covering every `[[x]]` entry of
/// the AoT group at `path` with its sub-sections. `None` if they are interleaved
/// with other sections (so a single splice would touch foreign content).
pub(crate) fn aot_group_span(idx: &CstIndex, path: &[Seg]) -> Option<(usize, usize)> {
    contiguous_span(&table_member_spans(idx, path))
}

/// The root-child span that `spans` cover without a gap, if they do.
pub(crate) fn contiguous_span(spans: &[MemberSpan]) -> Option<(usize, usize)> {
    let end = |s: &MemberSpan| match s {
        MemberSpan::Section(h) => Some(section_end_strict_from(h)),
        MemberSpan::Entry(_) => None,
    };
    let gap = |w: &[MemberSpan]| end(&w[0]) != Some(w[1].start());
    if spans.windows(2).any(gap) {
        return None;
    }
    Some((spans.first()?.start(), end(spans.last()?)?))
}

/// Insert keyed entries into an `[A/T]` group as a **new `[[…]]` entry** at child
/// slot `index` (over the group's full child sequence — comments share the slot
/// space). The fragment's source becomes the entry body verbatim, so trailing
/// comments travel. Keys never collide with sibling entries (each `[[…]]` opens a
/// fresh namespace); duplicate keys *within* the body (several pasted nodes
/// sharing a key) follow `on_collision`: Cancel surfaces `Collision`, Rename
/// suffixes later duplicates, Overwrite drops the earlier occurrence.
pub(crate) fn aot_group_insert(
    tree: &SyntaxNode,
    idx: &CstIndex,
    group: &Node,
    group_path: &[Seg],
    index: usize,
    frag: &SyntaxNode,
    on_collision: OnCollision,
) -> Result<(), MutateError> {
    let entries: Vec<SyntaxNode> = frag
        .children()
        .filter(|n| n.kind() == SyntaxKind::ENTRY)
        .collect();
    if entries.is_empty() {
        return Err(MutateError::Fragment("fragment has no entries".into()));
    }
    let mut keys: Vec<String> = entries
        .iter()
        .map(|e| fragment_key_segs(e).join("."))
        .collect();
    let mut dropped: Vec<usize> = Vec::new();
    for i in 0..keys.len() {
        let dup = keys[..i]
            .iter()
            .enumerate()
            .position(|(j, k)| !dropped.contains(&j) && k == &keys[i]);
        let Some(j) = dup else { continue };
        match on_collision {
            OnCollision::Cancel => return Err(MutateError::Collision(keys[i].clone())),
            OnCollision::Overwrite => {
                remove_entry_line(frag, &entries[j]);
                dropped.push(j);
            }
            OnCollision::Rename => {
                let segs = fragment_key_segs(&entries[i]);
                let base = segs.last().cloned().unwrap_or_default();
                let candidate = crate::model::node::next_available_key(&base, |c| {
                    let mut cand = segs.clone();
                    *cand.last_mut().unwrap() = c.to_string();
                    keys.contains(&cand.join("."))
                });
                let mut new_last = segs.clone();
                *new_last.last_mut().unwrap() = candidate;
                rewrite_last_key(&entries[i], new_last.last().unwrap())?;
                keys[i] = new_last.join(".");
            }
        }
    }

    // Splice slot among the flat ROOT children: before the element backing the
    // first group child at/after `index`, else appended after the last entry's
    // section span.
    let at = match group
        .children
        .iter()
        .skip(index)
        .find_map(|c| element_root_index(idx, c))
    {
        Some(i) => i,
        // Past everything the last entry owns, which can be sections further down.
        None => match table_member_spans(idx, group_path).last() {
            Some(MemberSpan::Section(h)) => section_end_strict_from(h),
            _ => return Err(MutateError::Unsupported),
        },
    };

    let body = frag.to_string();
    let text = format!("[[{}]]\n{}", path_key_display(group_path), body);
    let parse = taplo::parser::parse(&text);
    if let Some(e) = parse.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    let new = parse.into_syntax().clone_for_update();
    let els: Vec<_> = new.children_with_tokens().collect();
    for e in &els {
        e.detach();
    }
    tree.splice_children(at..at, els);
    Ok(())
}

/// Detach `entry` (a top-level `ENTRY` of `frag`) together with its trailing
/// `NEWLINE`, so the remaining body keeps clean lines.
pub(crate) fn remove_entry_line(frag: &SyntaxNode, entry: &SyntaxNode) {
    let i = entry.index();
    let els: Vec<_> = frag.children_with_tokens().collect();
    let end = if matches!(els.get(i + 1), Some(NodeOrToken::Token(t)) if t.kind() == SyntaxKind::NEWLINE)
    {
        i + 2
    } else {
        i + 1
    };
    frag.splice_children(i..end, Vec::new());
}

/// End (exclusive ROOT-child index) of the **full extent** of the `[[…]]` entry
/// starting at the header **node**: its own strict section plus any following
/// sub-sections under the group path (`[fruit.physical]` after `[[fruit]]`
/// belongs to that entry), stopping at the group's next `[[…]]` entry or a
/// foreign header. Walks forward from the header rather than collecting every
/// ROOT child first — see `replace_delete::section_end_strict_from` for why.
pub(crate) fn aot_entry_end_from(header: &SyntaxNode, group_path: &[Seg]) -> usize {
    let mut k = header.index() + 1;
    let mut sib = header.next_sibling_or_token();
    while let Some(el) = sib {
        if let NodeOrToken::Node(n) = &el {
            if matches!(
                n.kind(),
                SyntaxKind::TABLE_HEADER | SyntaxKind::TABLE_ARRAY_HEADER
            ) {
                let p = header_path(n);
                if p == group_path || !p.starts_with(group_path) {
                    return k;
                }
            }
        }
        k += 1;
        sib = el.next_sibling_or_token();
    }
    k
}

/// One member event within a `[[…]]` entry's body span: a nested `[table]`
/// header (path relative to the entry's own group-path ancestor — empty
/// means "back at the entry's own top level") or a `key = value` entry
/// line's own source text. Shared by `aot_entry_member_fragments` (flattens
/// to dotted form for a table/root destination) and `aot_entry_section_body`
/// (keeps headers verbatim for an atomic AoT-group-destination move, ADR
/// 0004 §3) — the two output shapes each insert engine needs, over the
/// identical tree walk.
enum EntryEvent {
    Header(Vec<Seg>),
    Entry(String),
    /// A comment line. The flattened form has no place for it and drops it.
    Comment(String),
}

fn walk_aot_entry_body(
    tree: &SyntaxNode,
    idx: &CstIndex,
    entry_path: &[Seg],
) -> Result<Vec<EntryEvent>, MutateError> {
    let group_keys = key_path(entry_path).len();
    let els: Vec<_> = tree.children_with_tokens().collect();
    let mut events = Vec::new();
    for (nth, span) in table_member_spans(idx, entry_path).iter().enumerate() {
        let MemberSpan::Section(header) = span else {
            continue;
        };
        if nth > 0 {
            if idx_target_is_aot(header) {
                return Err(MutateError::Unsupported);
            }
            let below = header_path(header)[group_keys..].to_vec();
            events.push(EntryEvent::Header(below));
        }
        for el in &els[header.index() + 1..section_end_strict_from(header)] {
            match el {
                NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMENT => {
                    events.push(EntryEvent::Comment(t.text().trim_end().to_string()));
                }
                NodeOrToken::Node(n) if n.kind() == SyntaxKind::ENTRY => {
                    events.push(EntryEvent::Entry(n.to_string().trim().to_string()));
                }
                _ => {}
            }
        }
    }
    Ok(events)
}

/// The member fragments of the `[[…]]` AoT entry at `entry_path` — an `[A/T]`
/// group is equivalent to an array of inline tables, so moving/copying an entry
/// out of its array **splits it into member nodes**: the body `ENTRY` lines
/// verbatim (one fragment each), and every sub-section flattened to dotted
/// entries (`[fruit.physical]` + `color = "red"` → `physical.color = "red"`; the
/// prefix is the section's header path relative to the entry, deeper nesting the
/// same). `Err(Unsupported)` when the entry holds a nested `[[…]]` sub-group,
/// which has no dotted form.
pub(crate) fn aot_entry_member_fragments(
    tree: &SyntaxNode,
    idx: &CstIndex,
    entry_path: &[Seg],
) -> Result<Vec<String>, MutateError> {
    let mut prefix = String::new();
    let mut frags = Vec::new();
    for ev in walk_aot_entry_body(tree, idx, entry_path)? {
        match ev {
            EntryEvent::Header(rel) => prefix = path_key_display(&rel),
            EntryEvent::Entry(text) => frags.push(if prefix.is_empty() {
                format!("{text}\n")
            } else {
                format!("{}\n", prefix_entry_text(&prefix, &text)?)
            }),
            EntryEvent::Comment(_) => {}
        }
    }
    Ok(frags)
}

/// The full body of the `[[…]]` AoT entry at `entry_path`, preserving
/// nested `[table]` sub-sections as *relative* headers (`[physical]`,
/// stripped of the entry's own group-path ancestor) instead of flattening
/// them to dotted keys — used when the destination is itself an `[A/T]`
/// group (ADR 0004 §3), so the caller's `prefix_section_headers`
/// pass re-qualifies each relative header against the *destination's* key,
/// reconstructing the same nested structure atomically instead of losing it
/// to a dotted-key rewrite. `Err(Unsupported)` on a nested `[[…]]` sub-group,
/// same as `aot_entry_member_fragments` (it has no dotted/atomic form either).
pub(crate) fn aot_entry_section_body(
    tree: &SyntaxNode,
    idx: &CstIndex,
    entry_path: &[Seg],
) -> Result<String, MutateError> {
    let mut body = String::new();
    for ev in walk_aot_entry_body(tree, idx, entry_path)? {
        match ev {
            EntryEvent::Header(rel) => body.push_str(&format!("[{}]\n", path_key_display(&rel))),
            EntryEvent::Entry(text) | EntryEvent::Comment(text) => {
                body.push_str(&text);
                body.push('\n');
            }
        }
    }
    Ok(body)
}

/// Whether a header node is a `[[aot]]` entry (vs a `[table]`).
pub(crate) fn idx_target_is_aot(header: &SyntaxNode) -> bool {
    header.kind() == SyntaxKind::TABLE_ARRAY_HEADER
}
