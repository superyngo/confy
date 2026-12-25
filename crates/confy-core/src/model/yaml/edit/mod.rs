//! YAML mutation helpers.
//!
//! The indent engine (`reindent`), path resolver (`resolve`), and opaque guard
//! (`is_opaque`) feed the atomic dispatcher (`apply`), which routes each
//! `Mutation` variant to its byte-splice + whole-document reparse (via
//! `splice_byte_range`). Out-of-subset constructs reject as `Unsupported`.

mod block;
mod convert;
pub(crate) mod flow;
mod mutations;
mod resolve;
mod rows;
pub(crate) mod spans;

// Re-exported so external callers (yaml/doc.rs, model/convert.rs,
// yaml/project.rs) keep their existing crate::model::yaml::edit::X paths --
// pure code motion, the split shouldn't ripple into unrelated files.
pub(crate) use block::parse_map_entry_fragment;
pub(crate) use convert::{decode_block, decode_double, encode_double, yaml_unprintable};
pub use mutations::serialize_fragment;

use crate::model::document::{MutateError, Mutation};
use crate::model::node::Seg;
use crate::model::yaml::project::{entry_key_name, walk};
use crate::model::yaml::syntax::{SyntaxKind, SyntaxNode};
use block::{delete_many, insert, replace};
use convert::convert_kind;
use mutations::{
    edit_comment, insert_comment, move_nodes, remark, rename, set_trailing_blank_lines,
    set_trailing_comment,
};
use resolve::is_opaque;

/// The `SetTrailingBlankLines` anchor, re-exported so `YamlDocument` serves
/// `ConfigDocument::trailing_blank_anchor` from the same one implementation
/// the mutation splices at.
pub(crate) use resolve::extent_end_offset as trailing_blank_anchor;

/// Backstop after a splice: re-parse and reject duplicate mapping keys
/// (Collision) or structural breakage (Illegal).
///
/// Returns the re-parsed **immutable** tree and its serialization. The mutation
/// runs on a `clone_for_update` tree that must be normalized back to an immutable
/// one anyway, and this re-parse already produces exactly that — so the caller
/// commits these instead of repeating the serialize + parse. The line ends
/// follow `before`.
pub(crate) fn validate_semantics(
    before: &SyntaxNode,
    text: String,
) -> Result<(SyntaxNode, String), MutateError> {
    let green = crate::model::yaml::parse::parse(&text).map_err(MutateError::Illegal)?;
    let reparsed = SyntaxNode::new_root(green);
    if let Some((key, _)) = repeated_key(&reparsed) {
        return Err(MutateError::Collision(key));
    }
    match crate::model::line_ends::follow(before, &reparsed, |_| false) {
        Some(text) => {
            let green = crate::model::yaml::parse::parse(&text).map_err(MutateError::Illegal)?;
            Ok((SyntaxNode::new_root(green), text))
        }
        None => Ok((reparsed, text)),
    }
}

/// The first key a mapping has twice, with the byte offset of the second one.
/// A merge key (`<<:`) may repeat.
pub(crate) fn repeated_key(root: &SyntaxNode) -> Option<(String, usize)> {
    root.descendants().find_map(|map| {
        let mut seen = std::collections::HashSet::new();
        map.children()
            .filter(|c| matches!(c.kind(), SyntaxKind::MAP_ENTRY | SyntaxKind::FLOW_ENTRY))
            .find_map(|entry| {
                let key = entry_key_name(&entry);
                let at = entry.text_range().start().into();
                (!seen.insert(key.clone())).then_some((key, at))
            })
    })
}

/// Extract the primary path(s) from a mutation for the opaque pre-check.
pub(crate) fn mutation_paths(m: &Mutation) -> Vec<&Vec<Seg>> {
    match m {
        Mutation::Delete { path } => vec![path],
        Mutation::DeleteMany { paths } => paths.iter().collect(),
        Mutation::Insert { target, .. } => vec![&target.parent],
        Mutation::Replace { path, .. } => vec![path],
        Mutation::Rename { path, .. } => vec![path],
        Mutation::Remark { path } => vec![path],
        Mutation::EditComment { path, .. } => vec![path],
        Mutation::InsertComment { target, .. } => vec![&target.parent],
        Mutation::Move {
            sources, target, ..
        } => {
            let mut paths: Vec<&Vec<Seg>> = sources.iter().collect();
            paths.push(&target.parent);
            paths
        }
        Mutation::ConvertKind { path, .. } => vec![path],
        Mutation::SetTrailingComment { path, .. } => vec![path],
        Mutation::SetTrailingBlankLines { path, .. } => vec![path],
    }
}

/// Apply `m` to a copy of `syntax`, returning the new **immutable** tree and its
/// serialization — both produced by the single serialize + re-parse that
/// `validate_semantics` needs anyway, so the caller repeats neither.
pub fn apply(syntax: &SyntaxNode, m: Mutation) -> Result<(SyntaxNode, String), MutateError> {
    // Deletes cut text out of the original, so they need no mutable tree; they
    // run their own opaque check.
    let m = match m {
        Mutation::Delete { path } => {
            return validate_semantics(syntax, delete_many(syntax, &[path])?)
        }
        Mutation::DeleteMany { paths } => {
            return validate_semantics(syntax, delete_many(syntax, &paths)?)
        }
        m => m,
    };
    // One projection walk shared by the opaque pre-check and every variant's
    // initial (pre-mutation) resolve. Built on the clone so `Target`s point into
    // the tree the splices mutate. Post-splice lookups still re-resolve — the
    // index is stale once the tree changes.
    let tree = syntax.clone_for_update();
    let (proj, idx) = walk(&tree, "");

    // Opaque pre-check: any target path inside (or equal to) an opaque span → Unsupported.
    for path in mutation_paths(&m) {
        if !path.is_empty() && is_opaque(&idx, path) {
            return Err(MutateError::Unsupported);
        }
    }

    match m {
        Mutation::Replace { path, fragment } => replace(&tree, &idx, &path, &fragment)?,
        Mutation::Delete { .. } | Mutation::DeleteMany { .. } => unreachable!("handled above"),
        Mutation::Insert {
            target,
            fragment,
            on_collision,
            suggested_key,
        } => insert(
            &tree,
            &target,
            &fragment,
            suggested_key.as_deref(),
            on_collision,
        )?,
        Mutation::Rename { path, new_key } => rename(&idx, &path, &new_key)?,
        Mutation::Remark { path } => remark(&tree, &idx, &path)?,
        Mutation::EditComment { path, text } => edit_comment(&tree, &idx, &path, &text)?,
        Mutation::InsertComment { target, text } => insert_comment(&tree, &target, &text)?,
        Mutation::Move {
            sources,
            target,
            on_collision,
        } => {
            return validate_semantics(
                syntax,
                move_nodes(&tree, &proj, &idx, &sources, &target, on_collision)?,
            );
        }
        Mutation::ConvertKind { path, target } => convert_kind(&tree, &idx, &path, target)?,
        Mutation::SetTrailingComment { path, comment } => {
            set_trailing_comment(&tree, &idx, &path, comment.as_deref())?
        }
        Mutation::SetTrailingBlankLines { path, n } => {
            set_trailing_blank_lines(&tree, &idx, &path, n)?
        }
    }
    validate_semantics(syntax, tree.to_string())
}

// ── Test helpers (pub(crate) so later chunk tests can import them) ────────────

#[cfg(test)]
pub(crate) fn parse_syntax(src: &str) -> SyntaxNode {
    SyntaxNode::new_root(
        crate::model::yaml::parse::parse(src).unwrap_or_else(|e| panic!("parse failed: {e}")),
    )
}

/// Parse `src`, apply `m`, and return the serialized result.
/// Used by per-variant tests across later chunks.
#[cfg(test)]
pub(crate) fn apply_str(
    src: &str,
    m: crate::model::document::Mutation,
) -> Result<String, crate::model::document::MutateError> {
    let t = parse_syntax(src);
    apply(&t, m).map(|(_, text)| text)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
