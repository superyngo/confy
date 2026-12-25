//! JSON rowan splice helpers: one fn per `Mutation` variant (mirrors
//! `cst_edit`). Split by construct (F6, 2026-09-09) — `resolve` (path lookup),
//! `fragment` (what the caller's text means), `container` (destination
//! machinery), then one file per `Mutation` family.

mod container;
mod convert;
mod fragment;
mod insert;
mod mutations;
mod replace_delete;
mod resolve;
mod rows;
pub(crate) mod spans;

use container::*;
use convert::*;
use fragment::*;
pub(crate) use fragment::{fragment_element_trailing_comment, fragment_member_trailing_comment};
use insert::*;
pub(crate) use mutations::extent_end_offset;
use mutations::*;
use replace_delete::*;
use resolve::*;
pub(crate) use resolve::{resolve, serialize_fragment};
use rows::*;

use crate::model::document::{KindTarget, MutateError, Mutation, OnCollision, Target as MutTarget};
use crate::model::json::project::{trailing_comment_of_node, walk, Target};
use crate::model::json::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};
use crate::model::node::Seg;

/// Backstop after a splice: re-parse and reject structural breakage (Illegal) or
/// an object key that `before` did not repeat as often (Collision). JSON allows
/// a repeated key, so a file may have some; an edit may not add one.
///
/// Returns the re-parsed **immutable** tree and its serialization. The mutation
/// runs on a `clone_for_update` tree that must be normalized back to an immutable
/// one anyway, and this re-parse already produces exactly that — so the caller
/// commits these instead of repeating the serialize + parse. The line ends
/// follow `before`.
fn validate_semantics(
    before: &SyntaxNode,
    text: String,
) -> Result<(SyntaxNode, String), MutateError> {
    let green = crate::model::json::parse::parse(&text).map_err(MutateError::Illegal)?;
    let reparsed = SyntaxNode::new_root(green);
    let after = repeated_keys(&reparsed);
    if !after.is_empty() {
        let before = repeated_keys(before);
        for (key, n) in after {
            if n > before.get(&key).copied().unwrap_or(0) {
                return Err(MutateError::Collision(key));
            }
        }
    }
    match crate::model::line_ends::follow(before, &reparsed, |_| false) {
        Some(text) => {
            let green = crate::model::json::parse::parse(&text).map_err(MutateError::Illegal)?;
            Ok((SyntaxNode::new_root(green), text))
        }
        None => Ok((reparsed, text)),
    }
}

/// Per key, how many members come after another one of that key in their object.
fn repeated_keys(root: &SyntaxNode) -> std::collections::BTreeMap<String, usize> {
    let mut out = std::collections::BTreeMap::new();
    for obj in root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::OBJECT)
    {
        let mut seen = std::collections::HashSet::new();
        for key in existing_object_keys(&obj) {
            if !seen.insert(key.clone()) {
                *out.entry(key).or_insert(0) += 1;
            }
        }
    }
    out
}

// ── Per-variant stubs (filled in by later tasks) ────────────────────────────

/// Apply `m` to a copy of `syntax`, returning the new **immutable** tree and its
/// serialization — both produced by the single serialize + re-parse that
/// `validate_semantics` needs anyway, so the caller repeats neither.
pub fn apply(syntax: &SyntaxNode, m: Mutation) -> Result<(SyntaxNode, String), MutateError> {
    let tree = syntax.clone_for_update();
    match m {
        Mutation::Replace { path, fragment } => replace(&tree, &path, &fragment)?,
        Mutation::Delete { path } => {
            return validate_semantics(syntax, delete_many(syntax, &[path])?)
        }
        Mutation::DeleteMany { paths } => {
            return validate_semantics(syntax, delete_many(syntax, &paths)?)
        }
        Mutation::Insert {
            target,
            fragment,
            on_collision,
            suggested_key,
        } => insert(
            &tree,
            &target,
            &fragment,
            on_collision,
            suggested_key.as_deref(),
        )?,
        Mutation::Rename { path, new_key } => rename(&tree, &path, &new_key)?,
        Mutation::Remark { path } => remark(&tree, &path)?,
        Mutation::EditComment { path, text } => edit_comment(&tree, &path, &text)?,
        Mutation::InsertComment { target, text } => insert_comment(&tree, &target, &text)?,
        Mutation::Move {
            sources,
            target,
            on_collision,
        } => {
            return validate_semantics(
                syntax,
                move_nodes(syntax, &sources, &target, on_collision)?,
            );
        }
        Mutation::ConvertKind { path, target } => convert_kind(&tree, &path, target)?,
        Mutation::SetTrailingComment { path, comment } => {
            set_trailing_comment(&tree, &path, comment.as_deref())?
        }
        Mutation::SetTrailingBlankLines { path, n } => set_trailing_blank_lines(&tree, &path, n)?,
    }
    validate_semantics(syntax, tree.to_string())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
