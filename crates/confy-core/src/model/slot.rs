//! Where a `Move` lands once its sources are gone. Deleting rows renumbers the
//! ones after them, and can merge the comments around them, so neither the
//! destination's path nor its index survives the delete as written.

use super::document::Target;
use super::node::{Node, NodeKind, Path, Seg};

/// One path step that survives a delete: a key as it is, an index as a rank
/// among the siblings that are not comments (only comments ever merge).
enum Step {
    Key(Seg),
    Rank(usize),
}

pub(crate) struct Slot {
    parent: Vec<Step>,
    /// The first surviving non-comment row at or after the target index.
    before: Option<Step>,
    /// Surviving comment lines between the target index and `before`.
    comment_lines: usize,
}

fn is_comment(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Comment(_))
}

fn lines(n: &Node) -> usize {
    match &n.kind {
        NodeKind::Comment(t) => t.lines().count(),
        _ => 0,
    }
}

fn step(siblings: &[Node], at: usize, gone: &impl Fn(&Node) -> bool) -> Step {
    match siblings[at].path.last() {
        Some(k @ Seg::Key(_)) => Step::Key(k.clone()),
        _ => Step::Rank(
            siblings[..at]
                .iter()
                .filter(|n| !is_comment(n) && !gone(n))
                .count(),
        ),
    }
}

fn find(siblings: &[Node], step: &Step) -> Option<usize> {
    match step {
        Step::Key(k) => siblings.iter().position(|n| n.path.last() == Some(k)),
        Step::Rank(r) => siblings
            .iter()
            .enumerate()
            .filter(|(_, n)| !is_comment(n))
            .nth(*r)
            .map(|(i, _)| i),
    }
}

impl Slot {
    /// Describe `target` on the tree that still holds `sources`. `None` when the
    /// destination does not exist or lies inside a source.
    pub(crate) fn new(root: &Node, sources: &[Path], target: &Target) -> Option<Slot> {
        let gone_paths: std::collections::HashSet<&Path> = sources.iter().collect();
        let gone = |n: &Node| gone_paths.contains(&n.path);
        let mut node = root;
        let mut parent = Vec::new();
        for len in 1..=target.parent.len() {
            let at = node
                .children
                .iter()
                .position(|c| c.path == target.parent[..len])?;
            if gone(&node.children[at]) {
                return None;
            }
            parent.push(step(&node.children, at, &gone));
            node = &node.children[at];
        }
        let rows = &node.children;
        let index = target.index.min(rows.len());
        let before = (index..rows.len()).find(|&i| !is_comment(&rows[i]) && !gone(&rows[i]));
        Some(Slot {
            parent,
            comment_lines: rows[index..before.unwrap_or(rows.len())]
                .iter()
                .filter(|n| !gone(n))
                .map(lines)
                .sum(),
            before: before.map(|i| step(rows, i, &gone)),
        })
    }

    /// The same place on the tree without the sources.
    pub(crate) fn locate(&self, root: &Node) -> Option<Target> {
        let mut node = root;
        for s in &self.parent {
            node = &node.children[find(&node.children, s)?];
        }
        let rows = &node.children;
        let mut index = self
            .before
            .as_ref()
            .and_then(|s| find(rows, s))
            .unwrap_or(rows.len());
        // Step back over the comments that belong after the slot. A block that
        // merged across the slot cannot be split, so the slot is after it.
        let mut left = self.comment_lines;
        while index > 0 && is_comment(&rows[index - 1]) && lines(&rows[index - 1]) <= left {
            index -= 1;
            left -= lines(&rows[index]);
        }
        Some(Target {
            parent: node.path.clone(),
            index,
        })
    }
}
