//! `Mutation::Insert` and `Mutation::Move` — split out of `json/edit.rs`
//! (F6, 2026-09-09).

use super::*;
use crate::model::slot::Slot;

pub(super) fn insert(
    tree: &SyntaxNode,
    target: &MutTarget,
    fragment: &str,
    on_collision: OnCollision,
    suggested_key: Option<&str>,
) -> Result<(), MutateError> {
    let row = (fragment.to_string(), suggested_key.map(str::to_string));
    insert_all(tree, target, &[row], Some(on_collision))
}

/// [`insert`] for several `(fragment, suggested key)` rows, in order, as one splice.
/// `None`: they were in that container before, so no key of theirs is new to it.
pub(super) fn insert_all(
    tree: &SyntaxNode,
    target: &MutTarget,
    rows: &[(String, Option<String>)],
    on_collision: Option<OnCollision>,
) -> Result<(), MutateError> {
    let Some(((first, first_key), rest)) = rows.split_first() else {
        return Ok(());
    };
    // ── 1. Locate the container OBJECT or ARRAY node ────────────────────────
    let container = match find_container(tree, &target.parent) {
        Ok(c) => c,
        Err(MutateError::NotFound) if target.parent.is_empty() => {
            insert_into_empty_document(tree, first, first_key.as_deref())?;
            // The rest follow the first, whatever comments are around it.
            let next = MutTarget {
                parent: Vec::new(),
                index: usize::MAX,
            };
            return insert_all(tree, &next, rest, on_collision);
        }
        Err(e) => return Err(e),
    };

    let is_object = container.kind() == SyntaxKind::OBJECT;

    // ── 2. Collect existing items as verbatim strings ───────────────────────
    // Items are MEMBER nodes (objects) or VALUE nodes (arrays), plus standalone
    // comment tokens (LINE_COMMENT / BLOCK_COMMENT). We capture them in
    // projected order — same slot ordering the TUI uses.
    // Each comes with its place in the container, a new one with none.
    let mut items: Vec<(Option<usize>, String)> = collect_items(&container)
        .into_iter()
        .enumerate()
        .map(|(i, it)| (Some(i), it))
        .collect();
    let mut existing_keys = existing_object_keys(&container);
    let old_len = items.len();
    let old_at = target.index.min(old_len);
    let mut at = old_at;

    for (fragment, suggested_key) in rows {
        // ── 3. Adapt the fragment to the destination ────────────────────────
        let (mut item, new_key) = adapt_fragment(fragment, is_object, suggested_key.as_deref())?;

        // ── 4. Collision check (objects only) ───────────────────────────────
        if let Some(mut key) = new_key.filter(|_| is_object) {
            if let Some(on_collision) = on_collision.filter(|_| existing_keys.contains(&key)) {
                match on_collision {
                    OnCollision::Cancel => return Err(MutateError::Collision(key)),
                    OnCollision::Overwrite => {
                        // The new member replaces every one with its key.
                        let hit = |it: &String| {
                            member_key_of_text(it).is_some_and(|k| decoded(&k) == key)
                        };
                        at -= items[..at].iter().filter(|(_, it)| hit(it)).count();
                        items.retain(|(_, it)| !hit(it));
                    }
                    OnCollision::Rename => {
                        let written = member_key_of_text(&item).unwrap_or(key);
                        let written = crate::model::node::next_available_key(&written, |c| {
                            existing_keys.contains(&decoded(c))
                        });
                        let value_part = bare_value_of_fragment(&item).unwrap_or(fragment);
                        item = format!("\"{written}\": {value_part}");
                        key = decoded(&written);
                    }
                }
            }
            existing_keys.push(key);
        }

        // ── 5. Insert at the projected index ────────────────────────────────
        items.insert(at, (None, item));
        at += 1;
    }

    // ── 6. Write the container's new text and splice ────────────────────────
    let new_container = if container.text().contains_char('\n') {
        let kept: std::collections::HashSet<usize> = items.iter().filter_map(|(i, _)| *i).collect();
        let new: Vec<String> = items
            .into_iter()
            .filter_map(|(i, it)| i.is_none().then_some(it))
            .collect();
        let text = with_rows(&container, old_at, &new);
        let grown = parse_container_text(&text, is_object)?;
        // The overwritten members go last, so that `old_at` still holds above.
        let gone: Vec<usize> = (0..old_len)
            .filter(|i| !kept.contains(i))
            .map(|i| if i < old_at { i } else { i + new.len() })
            .collect();
        if gone.is_empty() {
            grown
        } else {
            parse_container_text(&without_items(&grown, &gone)?, is_object)?
        }
    } else {
        let items: Vec<String> = items.into_iter().map(|(_, it)| it).collect();
        parse_container_text(&rebuild(&container, &items), is_object)?
    };
    replace_node(&container, new_container);
    Ok(())
}

// ── Helpers for insert ───────────────────────────────────────────────────────

/// Fallback for a root-level Insert when the document has no top-level VALUE
/// node yet (empty or comment-only file) — `find_container` has nothing to
/// walk into, so a root Insert always failed with `NotFound` even though
/// appending the first key/element is exactly what "Add" on an empty
/// document should do. Mirrors YAML's `insert_into_empty_document`
/// (`yaml/edit/block.rs`). Defaults to an object root (`{}`), matching
/// TOML's root-is-always-Table convention — a brand-new JSON config is
/// overwhelmingly the common case; a bare-array fragment still adapts
/// correctly via `adapt_fragment`'s `is_object` branch.
pub(super) fn insert_into_empty_document(
    tree: &SyntaxNode,
    fragment: &str,
    suggested_key: Option<&str>,
) -> Result<(), MutateError> {
    let (item_text, _) = adapt_fragment(fragment, true, suggested_key)?;
    let new_text = match split_trailing_marker(&item_text) {
        (main, Some(comment)) => format!("{{\n  {main}  {comment}\n}}"),
        (main, None) => format!("{{ {main} }}"),
    };
    let green = crate::model::json::parse::parse(&new_text).map_err(MutateError::Fragment)?;
    let new_root = SyntaxNode::new_root(green).clone_for_update();
    let n = tree.children_with_tokens().count();
    let new_children: Vec<_> = new_root.children_with_tokens().collect();
    tree.splice_children(0..n, new_children);
    Ok(())
}

pub(super) fn move_nodes(
    syntax: &SyntaxNode,
    sources: &[Vec<Seg>],
    target: &MutTarget,
    on_collision: OnCollision,
) -> Result<String, MutateError> {
    if sources.is_empty() {
        return Ok(syntax.to_string());
    }
    let (proj, idx) = walk(syntax, "");
    if crate::model::slot::stays(&proj.root, sources, target) {
        return Ok(syntax.to_string());
    }
    let mut by_path = std::collections::HashMap::new();
    for (p, t) in &idx {
        by_path.entry(p).or_insert(t);
    }
    let mut rows: Vec<(String, Option<String>)> = Vec::new();
    let mut comments: Vec<String> = Vec::new();
    for path in sources {
        let t = *by_path.get(path).ok_or(MutateError::NotFound)?;
        let frag = fragment_of(Some(t.clone()));
        match t {
            Target::Comment(_) | Target::Block(_) => comments.push(frag),
            // A bare scalar lifted out of a keyed array needs a synthesized member
            // key on the object side; prefer `<arrayKey>_<index>` over the generic
            // "placeholder". Non-array sources (and unkeyed/nested arrays) get None
            // and keep the old placeholder fallback.
            _ => rows.push((frag, crate::model::node::array_element_suggested_key(path))),
        }
    }
    let slot = Slot::new(&proj.root, sources, target).ok_or(MutateError::NotFound)?;

    let green = crate::model::json::parse::parse(&delete_many(syntax, sources)?)
        .map_err(MutateError::Illegal)?;
    let tree = SyntaxNode::new_root(green).clone_for_update();
    let at = slot
        .locate(&crate::model::json::project::project(&tree, "").root)
        .ok_or(MutateError::NotFound)?;

    let same_parent = |p: &Vec<Seg>| p[..p.len() - 1] == target.parent[..];
    let on_collision = (!sources.iter().all(same_parent)).then_some(on_collision);
    insert_all(&tree, &at, &rows, on_collision)?;
    // In one piece: beside another comment, a second insert would find the
    // first one merged into it.
    if !comments.is_empty() {
        insert_comment(&tree, &at, &comments.join("\n"))?;
    }
    Ok(tree.to_string())
}
