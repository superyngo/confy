//! `Mutation::Insert`/`Move` — fragment parsing/adaptation and the
//! insert/move splice logic — split out of `cst_edit.rs` (Task 15,
//! 2026-08-11 audit remediation).

use super::aot_group::{aot_entry_member_fragments, aot_entry_section_body, aot_group_insert};
use super::convert::struct_node;
use super::dotted_table::{
    dotted_ancestor_prefix_len, inline_ancestor_len, inline_member_entries, is_headerless_table,
    strip_key_prefix,
};
use super::joinable_entry;
use super::keys::{key_path_text, mend_key, prefix_key, quote_key_seg};
use super::rename::key_seg_token;
use super::replace_delete::MemberSpan;
use super::replace_delete::{
    array_element_text, delete_many, insert_comment, key_path, path_key_display, reparse_document,
    table_fragment, table_member_spans, touching_comment_start,
};
use super::tree_nav::{
    extend_over_newline, fragment_key_segs, inline_raw_member_index, next_is_header, node_at,
    node_start_root_index, put_in, resolve_insert_at,
};
use crate::model::cst_project::{walk, CstIndex, Target};
use crate::model::document::{MutateError, OnCollision, Target as InsTarget};
use crate::model::node::{Format, Node, NodeKind, NodeTree, Seg};
use crate::model::slot::Slot;
use std::collections::HashMap;
use taplo::rowan::{Direction, NodeOrToken};
use taplo::syntax::{SyntaxKind, SyntaxNode};

/// Insert a keyed node fragment (`key = val`, `[table]…`) at the projected
/// `target`. The fragment's first key is collision-checked against the parent
/// scope's existing keys. (Overwrite/Rename collision modes and bare array-element
/// inserts are deferred; `Cancel` and the no-collision path are handled.)
///
/// `suggested_key` is the preferred synthesized key for a **bare** fragment that
/// needs one (`<arrayKey>_<index>` for a scalar moved out of a keyed array);
/// `None` keeps the generic `PLACEHOLDER_KEY`. Ignored when the fragment
/// already carries its own key.
///
/// Returns the new text when the tree was left as it is, see [`put_in`].
pub(crate) fn insert(
    tree: &SyntaxNode,
    target: &InsTarget,
    toml: &str,
    on_collision: OnCollision,
    suggested_key: Option<&str>,
) -> Result<Option<String>, MutateError> {
    let (proj, idx) = walk(tree, "");
    insert_with(
        tree,
        &proj,
        idx,
        target,
        toml,
        on_collision,
        suggested_key,
        false,
    )
}

/// `idx` is taken **by value**: the index is dropped before the ROOT splice at
/// the end. On a `clone_for_update` tree a splice has to renumber every live
/// handle under the spliced parent, and a whole-document index keeps thousands
/// of them alive — measured at 7k nodes (F10, 2026-09-09), the splice alone was
/// **95 ms of a 95 ms call** (the resolution work above it totals ~52 µs).
/// Owning the index is what makes dropping it here possible; every caller has
/// one to give.
///
/// `below_comment`: keep a slot between a comment and a header, see `move_nodes`.
#[allow(clippy::too_many_arguments)]
fn insert_with(
    tree: &SyntaxNode,
    proj: &NodeTree,
    idx: CstIndex,
    target: &InsTarget,
    toml: &str,
    on_collision: OnCollision,
    suggested_key: Option<&str>,
    below_comment: bool,
) -> Result<Option<String>, MutateError> {
    let frag_text = if toml.ends_with('\n') {
        toml.to_string()
    } else {
        format!("{toml}\n")
    };

    let parent = node_at(&proj.root, &target.parent).ok_or(MutateError::NotFound)?;
    let parent_is_array = matches!(parent.kind, crate::model::node::NodeKind::Array);
    let parent_is_inline = matches!(parent.kind, crate::model::node::NodeKind::InlineTable);

    // Member spans of a *table* parent (empty for root / arrays / inline tables):
    // they drive the headerless-table insert rules below.
    let parent_spans = if matches!(parent.kind, NodeKind::Table)
        && matches!(target.parent.last(), Some(Seg::Key(_)))
    {
        table_member_spans(&idx, &target.parent)
    } else {
        Vec::new()
    };
    let parent_entry_members = parent_spans
        .iter()
        .any(|s| matches!(s, MemberSpan::Entry(_)));
    let parent_section_members = parent_spans
        .iter()
        .any(|s| matches!(s, MemberSpan::Section(_)));
    let parent_headerless =
        !target.parent.is_empty() && is_headerless_table(&idx, &proj.root, &target.parent);
    // An *implicit* scope table (only `[a.sub]` sections were written, no dotted
    // members): an entry child gets the table's own `[a]` section synthesized at
    // its first definition instead of a dotted prefix.
    let implicit_scope_parent =
        parent_headerless && parent_section_members && !parent_entry_members;

    // Inserting into a headerless table (`[T/D]` dotted, or the dotted side of a
    // mixed table): the new entry has no header to live under, so it is written as
    // a dotted entry whose key carries the ancestor prefix (`x = v` into `a.b`
    // becomes `a.b.x = v`), placed next to its dotted siblings. The prefix is the
    // trailing run of headerless-table ancestors of the parent (down from the
    // nearest real scope / root); empty for a normal table.
    let dotted_prefix: Vec<String> = if implicit_scope_parent {
        Vec::new()
    } else {
        let mut segs = Vec::new();
        for i in (0..target.parent.len()).rev() {
            let anc_path = &target.parent[..=i];
            node_at(&proj.root, anc_path).ok_or(MutateError::NotFound)?;
            if !is_headerless_table(&idx, &proj.root, anc_path) {
                break;
            }
            if let Seg::Key(k) = &target.parent[i] {
                segs.push(k.clone());
            }
        }
        segs.reverse();
        segs
    };

    // D1 simple adaptation across container types:
    //  - into an ARRAY: a *keyless* bare value becomes the element as-is; a *keyed*
    //    fragment is wrapped as a `{ key = value }` inline-table element so the key is
    //    preserved (`key→{}`, below); a `[table]`/`[[aot]]` fragment is rejected.
    //  - into a TABLE/root we need a keyed entry: a bare element gets a synthesized
    //    `placeholder` key (`key+`).
    let (frag, synthesized_key) =
        parse_fragment_adapted(&frag_text, parent_is_array, suggested_key)?;
    if frag.children().next().is_none() && has_comment(&frag) {
        return insert_comment(tree, target, &frag_text).map(|()| None);
    }

    // A keyless `{ … }` element copied out of an array **unpacks** into its
    // member entries for a table/root/[A/T] destination — matching the cut path
    // in `move_nodes` (and packing into ONE `[[…]]` entry for an `[A/T]` group).
    // A bare scalar keeps the synthesized `placeholder` key; into a plain array
    // the element form is kept.
    if synthesized_key && !parent_is_array {
        if let Some(entries) = unpack_inline_table(frag_text.trim()) {
            return insert_with(
                tree,
                proj,
                idx,
                target,
                &entries.concat(),
                on_collision,
                None,
                below_comment,
            );
        }
    }

    // A `[table]`/`[[aot]]` **section** fragment is legal only into a real scope/root.
    // It cannot live inside an inline table, nor be nested under a synthetic `[T/D]`
    // dotted table (which opens no scope) — both surface a clear `Illegal`. Into a real
    // sub-scope its headers are re-prefixed with the destination path, so a `[T/S]`
    // table moved into another scope nests: `[a]` into `[b]` → `[b.a]`.
    let has_header = frag.descendants().any(|n| {
        matches!(
            n.kind(),
            SyntaxKind::TABLE_HEADER | SyntaxKind::TABLE_ARRAY_HEADER
        )
    });
    if has_header {
        if parent_is_inline {
            return Err(MutateError::Illegal(
                "a table cannot be inserted into an inline table".into(),
            ));
        }
        // A *pure* dotted table opens no scope a section could live in. A mixed
        // table (dotted members + existing sub-sections) does accept further
        // sub-sections — the TOML-spec `[fruit.apple.texture]` pattern.
        if parent_entry_members && !parent_section_members {
            return Err(MutateError::Illegal(
                "a scope table cannot be nested under a dotted table".into(),
            ));
        }
        if !target.parent.is_empty() {
            // The rows go in at one place, but these belong in two: the entries
            // before the table's sub-tables, the sections after them.
            if frag.children().next().map(|n| n.kind()) == Some(SyntaxKind::ENTRY) {
                return Err(MutateError::Illegal(
                    "keys followed by a [table] cannot be inserted here together — insert them one after the other".into(),
                ));
            }
            let prefix: Vec<String> = target
                .parent
                .iter()
                .filter_map(|s| match s {
                    Seg::Key(k) => Some(k.clone()),
                    _ => None,
                })
                .collect();
            prefix_section_headers(&frag, &prefix)?;
        }
    }

    if parent_is_array {
        // Into an array (no collision). A *keyless* bare value keeps its element form;
        // a *keyed* node is wrapped as a `{ key = value }` inline-table element so the
        // key is preserved (a keyed inline table becomes a nested inline table); a
        // multi-entry fragment (several pasted nodes, or a `[T/D]` table's members)
        // packs into ONE `{ a = 1, b = 2 }` element.
        // `[T/S]`/`[A/T]` headers are already rejected by `parse_fragment_adapted`.
        let element = if synthesized_key {
            frag
        } else {
            wrap_keyed_as_inline_element(&frag_text)?
        };
        // `target.index` counts comment rows; the array's elements do not.
        let element_index = parent
            .children
            .iter()
            .take(target.index)
            .filter(|c| !matches!(c.kind, NodeKind::Comment(_)))
            .count();
        return array_insert(&idx, &target.parent, element_index, &element).map(|()| None);
    }

    if matches!(parent.kind, NodeKind::ArrayOfTables) {
        // Into an `[A/T]` group: keyed entries land in a **new `[[…]]` entry**
        // synthesized at the target slot (multiple pasted nodes are joined into one
        // fragment by the caller, so they pack into the same entry). A
        // `[table]`/`[[aot]]` section cannot become an entry — `Illegal`.
        if has_header {
            return Err(MutateError::Illegal(
                "a table section cannot be inserted into an array of tables".into(),
            ));
        }
        return aot_group_insert(
            tree,
            &idx,
            parent,
            &target.parent,
            target.index,
            &frag,
            "",
            on_collision,
        );
    }

    // `[a.h]` may stand above `[a]`: `own_start` is the first row below the table's
    // own header, 0 in the usual order.
    let own = own_header(&idx, &target.parent);
    let own_index = own.as_ref().map(|h| h.index());
    let own_start = own_index.map_or(0, |own| {
        let above = |c: &Node| rows_start(&idx, c).is_some_and(|at| at < own);
        match parent.children.first() {
            Some(first) if above(first) => parent.children.partition_point(above),
            _ => 0,
        }
    });

    // A comment that touches a sub-table's header goes with it: nothing lands between.
    let index = match !below_comment && touching_row(tree, &idx, parent, target.index) {
        true => target.index - 1,
        false => target.index,
    };

    // A header-less **multi-entry** fragment (a copied `[T/D]` table block, whose
    // members are several flat dotted entries) is inserted one entry at a time, so the
    // dotted prefix and the per-leaf collision check apply to each member — a single
    // splice would only re-key the first (and an inline-table destination would drop
    // every member but the first). A `[table]`/`[[aot]]` section keeps its entries
    // together (they belong under the header) and is never split. The landing slot is
    // held by a stable **anchor path** (the first non-comment child at/after the
    // target index): inserted dotted members can merge into one projected child, so a
    // plain `index + k` would drift past later siblings after the first insert.
    let top_entries: Vec<SyntaxNode> = frag
        .children()
        .filter(|n| n.kind() == SyntaxKind::ENTRY)
        .collect();
    if !has_header && top_entries.len() > 1 {
        let anchor_path: Option<Vec<Seg>> = parent
            .children
            .iter()
            .skip(target.index.max(own_start))
            .find(|c| !matches!(c.kind, NodeKind::Comment(_)))
            .map(|c| c.path.clone());
        for entry_text in entry_texts(&frag) {
            let (proj2, idx2) = walk(tree, "");
            let index = {
                let parent2 = node_at(&proj2.root, &target.parent).ok_or(MutateError::NotFound)?;
                match &anchor_path {
                    Some(ap) => parent2
                        .children
                        .iter()
                        .position(|c| &c.path == ap)
                        .unwrap_or(parent2.children.len()),
                    None => parent2.children.len(),
                }
            };
            let text = insert_with(
                tree,
                &proj2,
                idx2,
                &InsTarget {
                    parent: target.parent.clone(),
                    index,
                },
                &entry_text,
                on_collision,
                None,
                below_comment,
            )?;
            debug_assert!(text.is_none(), "one row is spliced in");
        }
        return Ok(None);
    }

    // An inline-table destination: the parent is the `{ … }` itself, or a synthetic
    // `[T/D]` table nested inside one (its members are `x.y = 1` dotted keys). The
    // flat-ROOT splice machinery below must not reach through a `{ … }`, so both
    // route to `inline_table_insert` — the synthetic case with the key re-prefixed
    // scope-relative (`q = 9` into `t.x` becomes the member `x.q = 9`). Collision is
    // exact full path (like the flat path below): a dotted member sharing only a
    // prefix with an existing `[T/D]` chain merges instead of colliding.
    let inline_len = if parent_is_inline {
        Some(target.parent.len())
    } else if matches!(parent.kind, NodeKind::Table) {
        inline_ancestor_len(&proj.root, &target.parent)
    } else {
        None
    };
    if let Some(inline_len) = inline_len {
        if has_header {
            return Err(MutateError::Illegal(
                "a table cannot be inserted into an inline table".into(),
            ));
        }
        if has_comment(&frag) {
            return Err(comment_in_inline_table());
        }
        let prefix: Vec<String> = target.parent[inline_len..]
            .iter()
            .filter_map(|s| match s {
                Seg::Key(k) => Some(k.clone()),
                Seg::Index(_) => None,
            })
            .collect();
        if !prefix.is_empty() {
            prefix_entry_key(&frag, &prefix)?;
        }
        let new_segs = fragment_key_segs(&frag);
        if new_segs.is_empty() {
            return Err(MutateError::Fragment("fragment has no key".into()));
        }
        let mut full = target.parent[..inline_len].to_vec();
        full.extend(new_segs.iter().cloned().map(Seg::Key));
        if node_at(&proj.root, &full).is_some() {
            return Err(MutateError::Collision(new_segs.join(".")));
        }
        let raw_index = inline_raw_member_index(&idx, parent, target.index);
        return inline_table_insert(&idx, &target.parent[..inline_len], raw_index, &frag)
            .map(|()| None);
    }

    let frag_segs = fragment_key_segs(&frag);
    if frag_segs.is_empty() {
        return Err(MutateError::Fragment("fragment has no key".into()));
    }
    // A synthesized `placeholder` key is auto-renamed on collision — the user never
    // chose it, so a clash shouldn't surface as a prompt/error.
    let on_collision = if synthesized_key {
        OnCollision::Rename
    } else {
        on_collision
    };
    // Within a table the entry run and the sub-section run partition the layout
    // (D5). Targeting *this table* means the position can always be honored at the
    // nearest legal slot, so clamp instead of rejecting: an entry-like fragment
    // lands no further than the partition split (the end of the entry run — for a
    // headerless table, after the last dotted member; never inside a section), a
    // header-like one no earlier than it. The Root keeps explicit-position
    // semantics (out-of-partition inserts there still surface `Illegal`).
    // It starts at `own_start`.
    let split = parent.children[own_start..]
        .iter()
        .position(|c| {
            matches!(c.kind, NodeKind::Table | NodeKind::ArrayOfTables)
                && c.format != Format::Dotted
        })
        .map_or(parent.children.len(), |i| own_start + i);
    let split = match below_comment && !has_header && index == split {
        true => split,
        false => split - usize::from(touching_row(tree, &idx, parent, split)),
    };
    let parent_is_table = matches!(parent.kind, NodeKind::Table);
    // A table put right after the last of those rows goes above the own header.
    let above_own = has_header && own_start > 0 && index == own_start;
    let eff_index = if !parent_is_table || above_own {
        index
    } else if !has_header {
        index.clamp(own_start, split)
    } else if index < own_start {
        index
    } else {
        index.max(split)
    };
    // Carry the dotted ancestor prefix onto the key *before* the collision check, so
    // an Overwrite/splice keeps the destination prefix. Collision is decided on
    // `frag_segs` (the key relative to the parent), which equals the leaf's projected
    // path tail regardless of how the key is written.
    if !parent_is_table {
        check_partition(split, has_header, eff_index.min(parent.children.len()))?;
    }
    // The headers of a table already carry the whole path.
    if !has_header && !dotted_prefix.is_empty() {
        prefix_entry_key(&frag, &dotted_prefix)?;
    }
    // Collision is **exact full path** (`target.parent ++ frag_segs`): dotted siblings
    // that merely share a prefix (`a.x` beside `a.y`) merge into one `[T/D]` table
    // instead of colliding — only an identical full key clashes. A header fragment
    // bound for a sub-scope was already re-prefixed with the destination path
    // (`prefix_section_headers`), so its key segments are absolute from the root —
    // counting the parent's keys again would check a phantom `b.b.a` path and let a
    // duplicate `[b.a]` through.
    let parent_keys = if has_header {
        key_path(&target.parent).len()
    } else {
        0
    };
    let full_path = |segs: &[String]| -> Vec<Seg> {
        let mut p = target.parent.clone();
        p.extend(segs[parent_keys..].iter().cloned().map(Seg::Key));
        p
    };
    if node_at(&proj.root, &full_path(&frag_segs)).is_some() {
        match on_collision {
            OnCollision::Cancel => return Err(MutateError::Collision(frag_segs.join("."))),
            OnCollision::Overwrite => {
                // Replace the colliding leaf's element in place (keeps position).
                let victim_path = full_path(&frag_segs);
                let velem = match idx.iter().find(|(p, _)| p == &victim_path).map(|(_, t)| t) {
                    Some(Target::Entry(n)) => n.clone(),
                    _ => return Err(MutateError::Unsupported),
                };
                let vparent = velem.parent().ok_or(MutateError::NotFound)?;
                let mut new_els: Vec<_> = frag.children_with_tokens().collect();
                while matches!(new_els.last(), Some(NodeOrToken::Token(t)) if t.kind() == SyntaxKind::NEWLINE)
                {
                    new_els.pop();
                }
                for e in &new_els {
                    e.detach();
                }
                let i = velem.index();
                vparent.splice_children(i..i + 1, new_els);
                return Ok(None);
            }
            OnCollision::Rename => {
                // Append _2, _3, … to the **last** segment until the full path is free.
                let base = frag_segs.last().cloned().unwrap_or_default();
                let mut segs = frag_segs.clone();
                let last = segs.len() - 1;
                let candidate = crate::model::node::next_available_key(&base, |c| {
                    let mut cand = segs.clone();
                    cand[last] = c.to_string();
                    node_at(&proj.root, &full_path(&cand)).is_some()
                });
                segs[last] = candidate;
                rewrite_last_key(&frag, segs.last().unwrap())?;
            }
        }
    }

    let mut before_first_header = false;
    let at = if implicit_scope_parent && !has_header {
        // Synthesize the table's own `[…]` section at its first definition and
        // put the entry right under the new header.
        let parsed =
            crate::model::toml_parse::parse(&format!("[{}]\n", path_key_display(&target.parent)));
        if let Some(e) = parsed.errors.first() {
            return Err(MutateError::Fragment(e.to_string()));
        }
        let header = parsed.into_syntax().clone_for_update();
        let hdr_els: Vec<_> = header.children_with_tokens().collect();
        for e in &hdr_els {
            e.detach();
        }
        let n = hdr_els.len();
        let at = parent_spans.first().map(|s| s.start()).unwrap_or(0);
        tree.splice_children(at..at, hdr_els);
        at + n
    } else {
        let at = resolve_insert_at(
            tree,
            &proj.root,
            &idx,
            &InsTarget {
                parent: target.parent.clone(),
                index: eff_index,
            },
        )?;
        // The first header below the parent's own keys: past it, a key would be
        // that table's. Asked of the index, as a scan of the tree is slow
        // (`table_member_spans`).
        let next = idx.iter().find_map(|(_, t)| match t {
            Target::Header(h) | Target::AotEntry(h) if own_index < Some(h.index()) => Some(h),
            _ => None,
        });
        let last_dotted = parent_spans.iter().rev().find_map(|s| match s {
            MemberSpan::Entry(e) => Some(e.index()),
            MemberSpan::Section(_) => None,
        });
        match (next, own) {
            // Mixed table: the entry stays with the dotted members, never inside a
            // member section.
            _ if parent_headerless && !has_header && parent_section_members => {
                let last = last_dotted.ok_or(MutateError::Unsupported)?;
                at.min(extend_over_newline(tree, last + 1))
            }
            _ if has_header && !above_own && eff_index < parent.children.len() => {
                rows_start(&idx, &parent.children[eff_index]).unwrap_or(at)
            }
            (_, Some(header)) if above_own => touching_comment_start(&header, |_| true),
            (Some(next), Some(header)) if !has_header && at > next.index() => {
                own_section_end(tree, &header)
            }
            // `a.x = 1` is a table above every header, and `[a.b]` still part of it.
            (Some(next), None) if !has_header && target.parent.is_empty() && at > next.index() => {
                before_first_header = true;
                touching_comment_start(next, |_| true)
            }
            _ => at,
        }
    };
    // Release the index before the splice — see this function's doc comment.
    drop(idx);
    let mut els: Vec<_> = frag.children_with_tokens().collect();
    let holds_below =
        before_first_header || ((parent_is_table || has_header) && joins_a_comment(tree, at));
    if holds_below && ends_in_comment(&frag_text) {
        els.extend(trivia_tokens("\n"));
    }
    Ok(put_in(tree, at, els))
}

/// Whether `frag` holds a comment, on its own line or at the end of one.
fn has_comment(frag: &SyntaxNode) -> bool {
    frag.descendants_with_tokens()
        .any(|e| e.kind() == SyntaxKind::COMMENT)
}

fn comment_in_inline_table() -> MutateError {
    MutateError::Illegal("a comment cannot go into an inline table".into())
}

/// Whether the last line of `text` is a comment. Right above a header it would
/// belong to that header, so a blank line has to follow it.
pub(crate) fn ends_in_comment(text: &str) -> bool {
    let last = text.trim_end().lines().last();
    last.is_some_and(|l| l.trim_start().starts_with('#'))
}

/// Whether a comment written at `at` would join the one there, or a header's.
pub(crate) fn joins_a_comment(tree: &SyntaxNode, at: usize) -> bool {
    let next = tree.children_with_tokens().nth(at);
    next.is_some_and(|e| e.kind() == SyntaxKind::COMMENT) || next_is_header(tree, at)
}

/// The entries of a fragment without headers, each with the comment lines above
/// it; the ones below the last entry go with that one.
fn entry_texts(frag: &SyntaxNode) -> Vec<String> {
    let mut texts: Vec<String> = Vec::new();
    let mut comments = String::new();
    for e in frag.children_with_tokens() {
        match e.kind() {
            SyntaxKind::COMMENT => comments += &format!("{}\n", e.to_string().trim()),
            SyntaxKind::ENTRY => {
                let above = std::mem::take(&mut comments);
                texts.push(format!("{above}{}\n", e.to_string().trim()));
            }
            _ => {}
        }
    }
    if let Some(last) = texts.last_mut() {
        last.push_str(&comments);
    }
    texts
}

/// Whether row `index` of `parent` is a sub-table with a comment touching its header,
/// which is then the row above.
fn touching_row(tree: &SyntaxNode, idx: &CstIndex, parent: &Node, index: usize) -> bool {
    let (Some(above), Some(table)) = (
        index.checked_sub(1).and_then(|i| parent.children.get(i)),
        parent.children.get(index),
    ) else {
        return false;
    };
    if !matches!(above.kind, NodeKind::Comment(_)) {
        return false;
    }
    let header = node_start_root_index(idx, table)
        .and_then(|i| tree.children_with_tokens().nth(i))
        .and_then(|e| e.into_node())
        .filter(super::tree_nav::is_header);
    let (Some(header), Some(comment)) = (header, node_start_root_index(idx, above)) else {
        return false;
    };
    (touching_comment_start(&header, |_| true)..header.index()).contains(&comment)
}

/// The header that opens the section of the table or `[[…]]` entry at `path`.
pub(crate) fn own_header(idx: &CstIndex, path: &[Seg]) -> Option<SyntaxNode> {
    idx.iter()
        .filter(|(p, _)| p == path)
        .find_map(|(_, t)| match t {
            Target::Header(h) | Target::AotEntry(h) => Some(h.clone()),
            _ => None,
        })
}

/// The ROOT-child index of the first row of `node`: its header, or a sub-table (with
/// its comment) above that header.
fn rows_start(idx: &CstIndex, node: &Node) -> Option<usize> {
    let own = node_start_root_index(idx, node);
    let first = match node.kind {
        NodeKind::Table => node.children.first().and_then(|c| rows_start(idx, c)),
        _ => None,
    };
    own.into_iter().chain(first).min()
}

/// The ROOT-child index past the last key of the section `header` opens.
pub(crate) fn own_section_end(tree: &SyntaxNode, header: &SyntaxNode) -> usize {
    let last = header
        .siblings(Direction::Next)
        .take_while(|n| n == header || n.kind() == SyntaxKind::ENTRY)
        .last()
        .map_or(header.index(), |n| n.index());
    extend_over_newline(tree, last + 1)
}

/// The synthesized key for a bare element pasted into a table (`key+`, D1).
pub(crate) const PLACEHOLDER_KEY: &str = "placeholder";

/// Parse a fragment for insertion into a table (`into_array == false`) or an array
/// (`true`), adapting across container types (D1 simple adaptation). Returns the
/// parsed fragment and whether a synthesized key was added for it.
///
/// `suggested_key` is given only for a former array element, which is read as a
/// value first. Any other fragment that parses as a TOML document is used as-is (a keyed entry, or a
/// `[table]`/`[[aot]]` section). A fragment that does not (a **bare array-element
/// value** like `42` or `{ a = 1 }`) is wrapped as `<key> = <value>` (the
/// caller's `suggested_key`, else `PLACEHOLDER_KEY`) so it
/// becomes a keyed entry — for a table dest the key is kept (`key+`); for an array
/// dest the synthesized key marks the value as keyless, so it stays a bare element
/// (a *real* keyed fragment is instead wrapped as `{ key = value }` by the caller to
/// preserve its key). A `[table]`/`[[aot]]` section cannot become an array element
/// (a hard coerce), so it is rejected for an array.
pub(crate) fn parse_fragment_adapted(
    frag_text: &str,
    into_array: bool,
    suggested_key: Option<&str>,
) -> Result<(SyntaxNode, bool), MutateError> {
    let as_value = || {
        let key = quote_key_seg(suggested_key.unwrap_or(PLACEHOLDER_KEY));
        crate::model::toml_parse::parse(&format!("{key} = {}\n", frag_text.trim_end()))
    };
    // `[1]` is a header too, but not when it was an array element.
    if suggested_key.is_some() {
        let parse = as_value();
        if parse.errors.is_empty() {
            let node = parse.into_syntax().clone_for_update();
            if node.children().count() == 1 {
                return Ok((node, true));
            }
        }
    }
    let parse = crate::model::toml_parse::parse(frag_text);
    if parse.errors.is_empty() {
        let node = parse.into_syntax().clone_for_update();
        if into_array
            && node.descendants().any(|n| {
                matches!(
                    n.kind(),
                    SyntaxKind::TABLE_HEADER | SyntaxKind::TABLE_ARRAY_HEADER
                )
            })
        {
            return Err(MutateError::Illegal(
                "a table cannot be pasted as an array element".into(),
            ));
        }
        return Ok((node, false));
    }
    // Not a standalone document — try treating it as a bare value with a key.
    let parse2 = as_value();
    match parse2.errors.first() {
        Some(e) => Err(MutateError::Fragment(e.to_string())),
        None => Ok((parse2.into_syntax().clone_for_update(), true)),
    }
}

/// Wrap a keyed fragment as a bare inline-table value (`__w = { k = v }`) so
/// inserting it into an array preserves the key as a `{ k = v }` element (a keyed
/// inline-table value becomes a nested inline table). A **multi-entry** fragment
/// packs all entries into ONE element (`{ a = 1, b = 2 }`, `, `-joined).
/// `array_insert` extracts the first VALUE descendant, which is the wrapping
/// inline table. A multi-line value (multiline string/array) can't live on the
/// inline table's single line, so it surfaces as a `Fragment` error.
pub(crate) fn wrap_keyed_as_inline_element(frag_text: &str) -> Result<SyntaxNode, MutateError> {
    let pre = crate::model::toml_parse::parse(frag_text);
    if pre.errors.is_empty() && has_comment(&pre.clone().into_syntax()) {
        return Err(comment_in_inline_table());
    }
    let inner = if pre.errors.is_empty() {
        let entries: Vec<String> = pre
            .into_syntax()
            .children()
            .filter(|n| n.kind() == SyntaxKind::ENTRY)
            .map(|e| e.to_string().trim().to_string())
            .collect();
        if entries.is_empty() {
            frag_text.trim().to_string()
        } else {
            entries.join(", ")
        }
    } else {
        frag_text.trim().to_string()
    };
    let parse = crate::model::toml_parse::parse(&format!("__w = {{ {inner} }}\n"));
    match parse.errors.first() {
        Some(e) => Err(MutateError::Fragment(e.to_string())),
        None => Ok(parse.into_syntax().clone_for_update()),
    }
}

/// If `value_text` is an inline table (`{ k = v, … }`), return its member entries
/// (`k = v`, one per element). The inverse of `wrap_keyed_as_inline_element`:
/// moving such an element out of an array into a table **unpacks** it back into
/// keyed entries (each insert runs the per-leaf collision check). An empty `{}`
/// or any other value returns `None` and gets a synthesized key instead. The
/// element's own comment becomes a line above the first entry.
pub(crate) fn unpack_inline_table(value_text: &str) -> Option<Vec<String>> {
    let parse = crate::model::toml_parse::parse(&format!("__w = {}\n", value_text.trim()));
    if !parse.errors.is_empty() {
        return None;
    }
    let entry = parse.into_syntax().first_child()?;
    let it = entry
        .children()
        .find(|n| n.kind() == SyntaxKind::VALUE)
        .and_then(|v| struct_node(&v))
        .filter(|n| n.kind() == SyntaxKind::INLINE_TABLE)?;
    let mut entries: Vec<String> = it
        .children()
        .filter(|c| c.kind() == SyntaxKind::ENTRY)
        .map(|e| format!("{}\n", e.to_string().trim()))
        .collect();
    let comment = entry
        .children_with_tokens()
        .find(|e| e.kind() == SyntaxKind::COMMENT);
    if let Some(comment) = comment {
        entries
            .first_mut()?
            .insert_str(0, &format!("{}\n", comment.to_string().trim()));
    }
    (!entries.is_empty()).then_some(entries)
}

/// D5 (TOML table-capture): within the root the legal layout is partitioned —
/// a leading region (scalars / arrays / inline tables) then a header region
/// (sub-`[table]` / `[[aot]]`). A `[table]`/`[[aot]]` header placed before the
/// keys that follow it would capture them; a plain key after a header would be
/// re-keyed into that section. So a header-like fragment may only land at index
/// `>= split`, a leaf-like one only at index `<= split`, where `split` is the first
/// row of the header region (or the row count when it has none).
fn check_partition(split: usize, header_like: bool, index: usize) -> Result<(), MutateError> {
    if header_like && index < split {
        return Err(MutateError::Illegal(
            "a table here would capture the keys below it".into(),
        ));
    }
    if !header_like && index > split {
        return Err(MutateError::Illegal(
            "a key here would be captured by the table above it".into(),
        ));
    }
    Ok(())
}

/// Insert a bare value into the array at `array_path`, at element `index` (or
/// appended). The separator follows the array's **own** layout, measured by
/// `array_element_lead`: `, ` for a single-line array, `,` + the authored
/// newline+indent for a multiline one (inserting a single-line separator into a
/// multiline array degraded its style — the new element landed on its neighbour's
/// line, so repeated adds collapsed the array).
pub(crate) fn array_insert(
    idx: &CstIndex,
    array_path: &[Seg],
    index: usize,
    frag: &SyntaxNode,
) -> Result<(), MutateError> {
    let arr = match idx.iter().find(|(p, _)| p == array_path).map(|(_, t)| t) {
        Some(Target::Entry(entry)) => entry
            .children()
            .find(|c| c.kind() == SyntaxKind::VALUE)
            .and_then(|v| struct_node(&v))
            .filter(|n| n.kind() == SyntaxKind::ARRAY)
            .ok_or(MutateError::Unsupported)?,
        _ => return Err(MutateError::Unsupported),
    };
    let new_val = frag
        .descendants()
        .find(|n| n.kind() == SyntaxKind::VALUE)
        .ok_or_else(|| MutateError::Fragment("fragment has no value".into()))?;
    let mut new_tail = detach_value_tail(&new_val);
    new_val.detach();

    let els: Vec<_> = arr.children_with_tokens().collect();
    let value_pos: Vec<usize> = els
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, NodeOrToken::Node(n) if n.kind() == SyntaxKind::VALUE))
        .map(|(i, _)| i)
        .collect();

    let lead = array_element_lead(&arr);
    let is_commented = |tail: &[taplo::syntax::SyntaxElement]| {
        tail.iter().any(|e| e.kind() == SyntaxKind::COMMENT)
    };
    let own_line = trivia_tokens("\n");
    // The element's own `#` comment goes after its comma, and needs the rest of
    // the line, which a one-line array does not have.
    if !is_commented(&new_tail) {
        new_tail.clear();
    } else if !arr.to_string().contains('\n') {
        return Err(MutateError::Illegal(
            "a comment cannot go into an array on one line".into(),
        ));
    }
    if index < value_pos.len() {
        // Land before the existing element, *after* its own lead trivia: the new
        // value then reuses that indent and hands its own separator to the old one.
        let at = value_pos[index];
        let lead = match lead.contains('\n') || new_tail.is_empty() {
            true => lead,
            false => "\n  ".to_string(),
        };
        let mut ins = vec![NodeOrToken::Node(new_val)];
        ins.extend(array_sep_with(&lead));
        ins.splice(2..2, new_tail);
        arr.splice_children(at..at, ins);
    } else if let Some(comma) = value_pos.last().and_then(|&last| comma_after(&els, last)) {
        // After the last element's comma and comment, with a comma of its own.
        let comment = els[comma + 1..]
            .iter()
            .position(|e| e.kind() != SyntaxKind::WHITESPACE)
            .map(|i| comma + 1 + i)
            .filter(|&i| els[i].kind() == SyntaxKind::COMMENT);
        let lead = match lead.contains('\n') || comment.is_none() {
            true => lead,
            false => "\n  ".to_string(),
        };
        let mut ins = array_sep_with(&lead);
        let sep = ins.remove(0);
        ins.push(NodeOrToken::Node(new_val));
        ins.push(sep);
        let at = comment.unwrap_or(comma) + 1;
        if !new_tail.is_empty() {
            ins.extend(new_tail);
            if els[at].kind() != SyntaxKind::NEWLINE {
                ins.extend(own_line);
            }
        }
        arr.splice_children(at..at, ins);
    } else if let Some(&last) = value_pos.last() {
        // taplo bakes what follows the last element up to the end of its line *into*
        // that element's VALUE node (`[ 1 ]` → VALUE "1 "), so appending after the
        // VALUE put the separator behind that space (`[ 1 , 9]`), or inside the
        // comment. Move it out: a comment stays with its element, after the comma;
        // padding goes after the new element, where it belongs (`[ 1, 9 ]`).
        let tail = els[last].as_node().map_or(vec![], detach_value_tail);
        let (mut ins, pad) = if is_commented(&tail) {
            let lead = match lead.contains('\n') {
                true => lead,
                false => "\n  ".to_string(),
            };
            let mut sep = array_sep_with(&lead);
            sep.splice(1..1, tail);
            (sep, vec![])
        } else {
            (array_sep_with(&lead), tail)
        };
        ins.push(NodeOrToken::Node(new_val));
        if new_tail.is_empty() {
            ins.extend(pad);
        } else {
            ins.extend(new_tail);
            if arr
                .children_with_tokens()
                .nth(last + 1)
                .is_none_or(|e| e.kind() != SyntaxKind::NEWLINE)
            {
                ins.extend(own_line);
            }
        }
        arr.splice_children(last + 1..last + 1, ins);
    } else {
        // No elements — insert before the closing bracket. A truly empty `[]`/`[ ]`
        // takes the value bare, but an array holding only comments already ends in
        // a NEWLINE, and the new element needs that line's indent or it lands in
        // column 0 (`a = [\n  # only\n0]`).
        let be = els
            .iter()
            .position(|e| matches!(e, NodeOrToken::Token(t) if t.kind() == SyntaxKind::BRACKET_END))
            .ok_or(MutateError::Unsupported)?;
        let mut ins = if matches!(els.get(be.wrapping_sub(1)), Some(NodeOrToken::Token(t))
            if t.kind() == SyntaxKind::NEWLINE)
        {
            trivia_tokens(&array_comment_indent(&arr))
        } else {
            vec![]
        };
        ins.push(NodeOrToken::Node(new_val));
        if !new_tail.is_empty() {
            ins.extend(new_tail);
            ins.extend(own_line);
        }
        arr.splice_children(be..be, ins);
    }
    Ok(())
}

/// The index of the comma after the element at `value`, if it has one.
fn comma_after(els: &[taplo::syntax::SyntaxElement], value: usize) -> Option<usize> {
    let is_trivia = |k| matches!(k, SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE);
    let next = value + 1 + els[value + 1..].iter().position(|e| !is_trivia(e.kind()))?;
    (els[next].kind() == SyntaxKind::COMMA).then_some(next)
}

/// Insert a keyed `ENTRY` into the inline table at `table_path`, at member `index`
/// (or appended). taplo bakes the closing `}`'s leading whitespace into the last
/// entry, so token surgery is brittle — instead the table is rebuilt from its
/// members' verbatim source with normalized `, ` separators (`{ … }` padding), each
/// existing member kept byte-for-byte. An empty `{}` becomes `{ k = v }`.
pub(crate) fn inline_table_insert(
    idx: &CstIndex,
    table_path: &[Seg],
    index: usize,
    frag: &SyntaxNode,
) -> Result<(), MutateError> {
    // The inline table is either a keyed entry's value (`t = { … }`) or an array
    // **element** (`x = [{ … }]`, a `Target::ArrayElement` whose own node is the
    // `VALUE`) — both reach their `INLINE_TABLE` through `struct_node`.
    let it = match idx.iter().find(|(p, _)| p == table_path).map(|(_, t)| t) {
        Some(Target::Entry(entry)) => entry
            .children()
            .find(|c| c.kind() == SyntaxKind::VALUE)
            .and_then(|v| struct_node(&v))
            .filter(|n| n.kind() == SyntaxKind::INLINE_TABLE)
            .ok_or(MutateError::Unsupported)?,
        Some(Target::ArrayElement(value)) => struct_node(value)
            .filter(|n| n.kind() == SyntaxKind::INLINE_TABLE)
            .ok_or(MutateError::Unsupported)?,
        _ => return Err(MutateError::Unsupported),
    };
    let new_entry = frag
        .descendants()
        .find(|n| n.kind() == SyntaxKind::ENTRY)
        .ok_or_else(|| MutateError::Fragment("fragment has no entry".into()))?;

    let mut texts: Vec<String> = it
        .children()
        .filter(|c| c.kind() == SyntaxKind::ENTRY)
        .map(|e| e.to_string().trim().to_string())
        .collect();
    let new_text = new_entry.to_string().trim().to_string();
    if index < texts.len() {
        texts.insert(index, new_text);
    } else {
        texts.push(new_text);
    }
    let built = format!("__v__ = {{ {} }}\n", texts.join(", "));
    let parse = crate::model::toml_parse::parse(&built);
    if let Some(e) = parse.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    let new_it = parse
        .into_syntax()
        .clone_for_update()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::INLINE_TABLE)
        .ok_or(MutateError::Unsupported)?;
    new_it.detach();
    let value = it.parent().ok_or(MutateError::Unsupported)?;
    let i = it.index();
    value.splice_children(i..i + 1, vec![NodeOrToken::Node(new_it)]);
    Ok(())
}

/// The trivia an array puts in **front of its elements**, i.e. its layout: the
/// first newline-bearing run found before a `VALUE` (a multiline array's authored
/// newline + indent), else `" "` (single-line). Measured rather than assumed so an
/// insert reproduces the author's own spelling — 2-space, 4-space and tab indents
/// all come back verbatim.
fn array_element_lead(arr: &SyntaxNode) -> String {
    let mut run = String::new();
    for e in arr.children_with_tokens() {
        match e {
            NodeOrToken::Token(t)
                if matches!(t.kind(), SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE) =>
            {
                run.push_str(t.text());
            }
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::VALUE => {
                if run.contains('\n') {
                    return run;
                }
                run.clear();
            }
            // A comma or an EOL comment ends the run without being part of it.
            _ => run.clear(),
        }
    }
    " ".to_string()
}

/// Detach and return what taplo baked onto the **end** of a `VALUE` node: the
/// padding between the last element and the `]`, or that element's `#` comment and
/// the space before it. The comment of an array or inline table is not in its node
/// but next to it. Empty for every value that has none.
fn detach_value_tail(value: &SyntaxNode) -> Vec<taplo::syntax::SyntaxElement> {
    let kids: Vec<taplo::syntax::SyntaxElement> = value.children_with_tokens().collect();
    let keep = kids
        .iter()
        .rposition(|c| !matches!(c, NodeOrToken::Token(t) if matches!(t.kind(), SyntaxKind::WHITESPACE | SyntaxKind::COMMENT)))
        .map_or(0, |i| i + 1);
    let mut pad = kids[keep..].to_vec();
    if pad.is_empty() {
        let after: Vec<_> = value
            .siblings_with_tokens(Direction::Next)
            .skip(1)
            .collect();
        let next = after
            .iter()
            .position(|e| e.kind() != SyntaxKind::WHITESPACE)
            .filter(|&i| after[i].kind() == SyntaxKind::COMMENT);
        if let Some(comment) = next {
            pad = after[..=comment].to_vec();
        }
    }
    for p in &pad {
        p.detach();
    }
    pad
}

/// A fresh detached separator run for an array element: a `,` followed by the
/// trivia tokens spelling `lead`. Parsed from a sample document so the tokens are
/// lexed exactly as taplo would lex them in place (a newline+indent is two tokens,
/// not one).
fn array_sep_with(lead: &str) -> Vec<taplo::syntax::SyntaxElement> {
    let frag = crate::model::toml_parse::parse(&format!("x = [0,{lead}0]\n"))
        .into_syntax()
        .clone_for_update();
    let arr = frag
        .descendants()
        .find(|n| n.kind() == SyntaxKind::ARRAY)
        .expect("sample array");
    let els: Vec<_> = arr.children_with_tokens().collect();
    let ci = els
        .iter()
        .position(|e| matches!(e, NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMA))
        .expect("sample comma");
    let vi = ci
        + els[ci..]
            .iter()
            .position(|e| matches!(e, NodeOrToken::Node(n) if n.kind() == SyntaxKind::VALUE))
            .expect("sample value");
    let out: Vec<_> = els[ci..vi].to_vec();
    for e in &out {
        e.detach();
    }
    out
}

/// The trivia tokens spelling `text`, lexed by taplo (a newline+indent is two
/// tokens, not one) and detached, ready to splice in front of a value.
pub(crate) fn trivia_tokens(text: &str) -> Vec<taplo::syntax::SyntaxElement> {
    if text.is_empty() {
        return vec![];
    }
    let frag = crate::model::toml_parse::parse(&format!("x = [{text}0]\n"))
        .into_syntax()
        .clone_for_update();
    let arr = frag
        .descendants()
        .find(|n| n.kind() == SyntaxKind::ARRAY)
        .expect("sample array");
    let els: Vec<_> = arr.children_with_tokens().collect();
    let vi = els
        .iter()
        .position(|e| matches!(e, NodeOrToken::Node(n) if n.kind() == SyntaxKind::VALUE))
        .expect("sample value");
    let out: Vec<_> = els[1..vi].to_vec();
    for e in &out {
        e.detach();
    }
    out
}

/// The indent of the **last comment line** in an array that holds no elements —
/// the column a first element should join. Empty when there is none.
fn array_comment_indent(arr: &SyntaxNode) -> String {
    let els: Vec<_> = arr.children_with_tokens().collect();
    let last_comment = els
        .iter()
        .rposition(|e| matches!(e, NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMENT));
    match last_comment {
        Some(i) => match els.get(i.wrapping_sub(1)) {
            Some(NodeOrToken::Token(t)) if t.kind() == SyntaxKind::WHITESPACE => {
                t.text().to_string()
            }
            _ => String::new(),
        },
        None => String::new(),
    }
}

/// Swap the **last** key-segment token of a node fragment to `new_seg` (`a.b` →
/// `a.b_2`), used to de-collide an entry on `OnCollision::Rename` (for a bare key the
/// last segment is the only one).
pub(crate) fn rewrite_last_key(frag: &SyntaxNode, new_seg: &str) -> Result<(), MutateError> {
    let key = frag
        .descendants()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .ok_or_else(|| MutateError::Fragment("fragment has no key".into()))?;
    let last = key
        .children_with_tokens()
        .filter_map(key_seg_token)
        .last()
        .ok_or_else(|| MutateError::Fragment("fragment key has no segment".into()))?;
    let parse = crate::model::toml_parse::parse(&format!("{} = 0\n", quote_key_seg(new_seg)));
    if let Some(e) = parse.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    let nk = parse
        .into_syntax()
        .clone_for_update()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .and_then(|k| k.children_with_tokens().find_map(key_seg_token))
        .ok_or_else(|| MutateError::Fragment("invalid key".into()))?;
    nk.detach();
    let i = last.index();
    key.splice_children(i..i + 1, vec![NodeOrToken::Token(nk)]);
    mend_key(&key);
    Ok(())
}

/// Prefix the fragment's (single-segment) key with a dotted ancestor path, so an
/// insert into a synthetic `[T/D]` table is written as a dotted entry: `x = v`
/// with prefix `[a, b]` becomes `a.b.x = v`. Replaces the whole `KEY` node,
/// preserving the original final segment's source (quoting intact); non-bare
/// prefix segments are re-quoted.
pub(crate) fn prefix_entry_key(frag: &SyntaxNode, prefix: &[String]) -> Result<(), MutateError> {
    let key = frag
        .descendants()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .ok_or_else(|| MutateError::Fragment("fragment has no key".into()))?;
    prefix_key(&key, &key_path_text(prefix))
}

/// Prefix every `[table]`/`[[aot]]` header in a section fragment with `prefix`, so a
/// `[T/S]` scope table moved into another scope nests: `[a]` (with a nested `[a.sub]`)
/// dropped under `[b]` becomes `[b.a]` (and `[b.a.sub]`). Mirrors `prefix_entry_key`'s
/// front-splice, applied to each header's `KEY` (a fresh token copy per header, since a
/// token can only live in one tree).
pub(crate) fn prefix_section_headers(
    frag: &SyntaxNode,
    prefix: &[String],
) -> Result<(), MutateError> {
    if prefix.is_empty() {
        return Ok(());
    }
    let joined = key_path_text(prefix);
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
        let key = h
            .children()
            .find(|c| c.kind() == SyntaxKind::KEY)
            .ok_or_else(|| MutateError::Fragment("header has no key".into()))?;
        prefix_key(&key, &joined)?;
    }
    Ok(())
}

/// Move `sources` to `target`, returning the new document text. A source comment
/// moves as a comment; the comments beside the other sources stay put. Entry,
/// `[table]` and **array-element** sources are supported. An AoT-entry source
/// (`Target::AotEntry`) splits into dotted member fragments for a
/// table/root/plain-array destination; into another `[A/T]` group it moves
/// atomically (nested sections preserved) — a nested `[[…]]` sub-group has
/// neither form (`Unsupported`, ADR 0004 §3).
pub(crate) fn move_nodes(
    syntax: &SyntaxNode,
    sources: &[Vec<Seg>],
    target: &InsTarget,
    on_collision: OnCollision,
) -> Result<String, MutateError> {
    let (proj, idx) = walk(syntax, "");
    if crate::model::slot::stays(&proj.root, sources, target) {
        return Ok(syntax.to_string());
    }
    let slot = Slot::new(&proj.root, sources, target).ok_or(MutateError::NotFound)?;

    // Destination kind, computed up front (before the capture loop) since
    // `Target::AotEntry` sources need to know it to decide between flattening
    // and the atomic reconstruction below (ADR 0004 §3) — `target.parent`'s
    // kind doesn't depend on `frags`. Only a real `[A/T]` group can host the
    // atomic form: a plain array's elements are inline values and cannot
    // carry `[table]` headers, so a plain-array destination keeps the flatten
    // + pack-into-`{ … }` path below.
    let dest_kind = node_at(&proj.root, &target.parent).map(|n| &n.kind);
    let dest_is_aot = matches!(dest_kind, Some(NodeKind::ArrayOfTables));
    let dest_packs = matches!(dest_kind, Some(NodeKind::ArrayOfTables | NodeKind::Array));

    // Capture each source's source text before any removal. Each fragment
    // carries its *suggested* synthesized key alongside the text (`Some` only
    // for a bare scalar pulled out of a keyed array — `<arrayKey>_<index>`;
    // every other source already carries its own key, so the generic
    // placeholder remains the fallback).
    let mut frags: Vec<(String, Option<String>)> = Vec::new();
    // Indices into `frags` whose text is a composite AoT-entry body carrying
    // its own nested `[table]` headers (ADR 0004 §3) — these splice via
    // `aot_group_insert` directly, bypassing `insert`'s generic
    // `has_header -> Illegal` gate (correct for a *bare* section paste, wrong
    // here: this is an entry's *own* body, whose sub-section headers belong
    // inside the destination group). Stays valid across the `dest_packs`-join
    // below, which is skipped when there is a composite.
    // The value is the comment on the entry's `[[…]]` line.
    let mut aot_heads: HashMap<usize, String> = HashMap::new();
    let mut comments: Vec<String> = Vec::new();
    for p in sources {
        if let Some(NodeKind::Comment(text)) = node_at(&proj.root, p).map(|n| &n.kind) {
            comments.push(text.clone());
            continue;
        }
        // A table — `[T/D]`, `[T/S]` (scattered or not), implicit, or mixed — is an
        // open set of member spans: capture them all, scope-relative (entry keys
        // drop the headerless-ancestor prefix, headers drop the ancestor path), so
        // the re-insert re-prefixes only for the destination. A pure `[T/D]` table
        // fans out to one fragment per member line so the per-leaf collision check
        // applies; a sectioned capture stays one fragment (its entries belong under
        // their headers). The source side is removed by `delete`, which fans out
        // over the same spans.
        if node_at(&proj.root, p).is_some_and(|n| matches!(n.kind, NodeKind::Table))
            && matches!(p.last(), Some(Seg::Key(_)))
        {
            let spans = table_member_spans(&idx, p);
            if spans.iter().any(|s| matches!(s, MemberSpan::Section(_))) {
                if let Some(text) = table_fragment(syntax, &idx, &proj.root, p, true) {
                    frags.push((text, None));
                    continue;
                }
            } else if !spans.is_empty() {
                let strip = dotted_ancestor_prefix_len(&idx, &proj.root, p);
                for s in &spans {
                    if let MemberSpan::Entry(m) = s {
                        frags.push((strip_key_prefix(m, strip), None));
                    }
                }
                continue;
            } else if let Some(inline_len) = inline_ancestor_len(&proj.root, p) {
                // A synthetic `[T/D]` table *inside an inline table* fans out to
                // its `{ … }` member entries, captured scope-relative (drop the
                // segments between the inline table and the node, keep its own
                // key) — the source side is removed by `delete`'s inline fan-out.
                let members = inline_member_entries(&idx, p);
                if !members.is_empty() {
                    let strip = p.len() - 1 - inline_len;
                    for m in &members {
                        frags.push((format!("{}\n", strip_key_prefix(m, strip).trim()), None));
                    }
                    continue;
                }
            }
        }
        let t = match idx.iter().find(|(ip, _)| ip == p).map(|(_, t)| t.clone()) {
            Some(t) => t,
            None => return Err(MutateError::NotFound),
        };
        match t {
            // Scope-relative capture: drop the source's dotted-ancestor prefix so the
            // re-insert re-prefixes only for the destination (matching copy/paste).
            Target::Entry(n) => {
                let strip = dotted_ancestor_prefix_len(&idx, &proj.root, p);
                frags.push((strip_key_prefix(&n, strip), None));
            }
            // Moving an array element out: into another array it stays a bare element;
            // into a table/root an inline table `{ k = v, … }` **unpacks** into its
            // member entries (keys preserved, one node each — the per-leaf collision
            // check applies), anything else gets a synthesized key on insert —
            // `<arrayKey>_<index>` for a keyed source array (below), else the
            // generic `placeholder`. The destination format is then applied by
            // `insert` (dotted prefix, inline-table splice, …).
            Target::ArrayElement(value) => {
                let text = array_element_text(&value);
                let dest_is_array = node_at(&proj.root, &target.parent)
                    .map(|n| matches!(n.kind, crate::model::node::NodeKind::Array))
                    .unwrap_or(false);
                let suggested = crate::model::node::array_element_suggested_key(p);
                match (dest_is_array, unpack_inline_table(&text)) {
                    // Unpacked `{ k = v }` members carry their own keys.
                    (false, Some(entries)) => frags.extend(entries.into_iter().map(|e| (e, None))),
                    _ => frags.push((format!("{}\n", text.trim()), suggested)),
                }
            }
            // Moving a `[[…]]` entry out of its array: into a table/root/plain
            // array it still splits into member nodes (unchanged, `[T/D]`-parity
            // — one fragment per line, sub-sections flattened to dotted; a plain
            // array then packs them into ONE `{ … }` element below, the only
            // lossless form an inline element can take). Into another `[A/T]`
            // group it now moves *atomically* instead (ADR 0004 §3): the body
            // keeps its nested `[table]` sub-sections as relative headers
            // (`aot_entry_section_body`) rather than flattening them, and the
            // composite branch below re-qualifies each header against the
            // destination before splicing it in as a new entry.
            Target::AotEntry(_) => {
                if dest_is_aot {
                    let (head, body) = aot_entry_section_body(syntax, &idx, p)?;
                    aot_heads.insert(frags.len(), head);
                    frags.push((body, None));
                } else {
                    frags.extend(
                        aot_entry_member_fragments(syntax, &idx, p)?
                            .into_iter()
                            .map(|f| (f, None)),
                    );
                }
            }
            _ => return Err(MutateError::Unsupported),
        }
    }

    // Destination `[A/T]` group or plain array: several moved nodes pack into ONE
    // new `[[…]]` entry / `{ … }` element, so join the fragments when every one is
    // a header-less keyed entry (bare values / sections keep the per-fragment path
    // and its own handling). Whole `[[…]]` entries stay entries of their own.
    let frags = if dest_packs
        && aot_heads.is_empty()
        && frags.len() > 1
        && frags.iter().all(|f| joinable_entry(&f.0))
    {
        // Packing only fires for array/AoT destinations, where no key is
        // synthesized at all — the joined fragment carries no suggested key.
        vec![(
            frags
                .iter()
                .map(|f| format!("{}\n", f.0.trim_end()))
                .collect::<String>(),
            None,
        )]
    } else {
        frags
    };

    let mut tree = crate::model::toml_parse::parse(&delete_many(syntax, sources)?)
        .into_syntax()
        .clone_for_update();
    let (walked, new_idx) = walk(&tree, "");
    let start = slot.locate(&walked.root).ok_or(MutateError::NotFound)?;
    let dest = node_at(&walked.root, &start.parent).ok_or(MutateError::NotFound)?;
    let is_element = |c: &Node| !matches!(c.kind, NodeKind::Comment(_));
    let elements_before = dest.children[..start.index]
        .iter()
        .filter(|c| is_element(c))
        .count();
    let rows_after = dest.children.len() - start.index;
    // A comment that touches the next header only now that a source is gone was about
    // that source: the slot below it stays below it.
    let below_comment = touching_row(&tree, &new_idx, dest, start.index) && {
        let next = dest.children[start.index].path.last();
        let rows = node_at(&proj.root, &target.parent).ok_or(MutateError::NotFound)?;
        let was = rows.children.iter().position(|c| c.path.last() == next);
        !was.is_some_and(|i| touching_row(syntax, &idx, rows, i))
    };
    // A live index makes every splice below slow, see `insert_with`.
    drop(new_idx);

    for (i, (frag, frag_key)) in frags.into_iter().enumerate() {
        let (proj2, idx2) = walk(&tree, "");
        let parent = start.parent.clone();
        let rows = &node_at(&proj2.root, &parent)
            .ok_or(MutateError::NotFound)?
            .children;
        // In order, wherever the ones before it ended up. An array places an
        // element by the elements ahead of it. Elsewhere the slot is counted from
        // the end: dotted members can merge into one projected row, so counting up
        // from the start would drift.
        let index = if matches!(dest.kind, NodeKind::Array) {
            rows.iter()
                .enumerate()
                .filter(|(_, c)| is_element(c))
                .nth(elements_before + i)
                .map_or(rows.len(), |(at, _)| at)
        } else {
            rows.len().saturating_sub(rows_after)
        };
        let text = if let Some(head) = aot_heads.get(&i) {
            let parsed = crate::model::toml_parse::parse(&frag);
            if let Some(e) = parsed.errors.first() {
                return Err(MutateError::Fragment(e.to_string()));
            }
            let node = parsed.into_syntax().clone_for_update();
            // Re-qualify the body's *relative* sub-section headers against the
            // destination (`[physical]` → `[items.physical]`): TOML headers are
            // absolute, so splicing them verbatim after the new `[[…]]` header
            // would strand each sub-section at the top level instead of nesting
            // it inside the moved entry.
            let prefix: Vec<String> = parent
                .iter()
                .filter_map(|s| match s {
                    Seg::Key(k) => Some(k.clone()),
                    _ => None,
                })
                .collect();
            prefix_section_headers(&node, &prefix)?;
            aot_group_insert(
                &tree,
                &idx2,
                node_at(&proj2.root, &parent).ok_or(MutateError::NotFound)?,
                &parent,
                index,
                &node,
                head,
                on_collision,
            )?
        } else {
            insert_with(
                &tree,
                &proj2,
                idx2,
                &InsTarget { parent, index },
                &frag,
                on_collision,
                frag_key.as_deref(),
                below_comment,
            )?
        };
        if let Some(text) = text {
            tree = reparse_document(&text)?;
        }
    }
    // In one piece: beside another comment, a second insert would find the
    // first one merged into it.
    if !comments.is_empty() {
        insert_comment(&tree, &start, &comments.join("\n"))?;
    }
    Ok(tree.to_string())
}
