//! Where a `Move` lands once its sources are gone. Deleting rows renumbers the
//! ones after them, and can merge the comments around them, so neither the
//! destination's path nor its index survives the delete as written.

use super::document::Target;
use super::node::{Format, Node, NodeKind, Path, Seg};

/// One path step that survives a delete: a key as it is, an index as a rank
/// among the siblings that are not comments (only comments ever merge).
enum Step {
    Key(Seg),
    Rank(usize),
}

pub(crate) struct Slot {
    parent: Vec<Step>,
    /// The first row at or after the target index once the sources are gone.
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

/// A TOML table that nothing but its members' own lines define: `a.x = 1`, the `p`
/// of `[p.q]`, a `[[g]]` group. It is where its first member is, and gone with the
/// last one.
fn has_no_own_line(n: &Node) -> bool {
    let shares_start = || {
        let first = n.children.iter().find(|c| !is_comment(c));
        first.is_some_and(|c| c.text_range.start == n.text_range.start)
    };
    match n.kind {
        NodeKind::ArrayOfTables => true,
        NodeKind::Table => matches!(n.format, Format::Dotted | Format::Scope) && shares_start(),
        _ => false,
    }
}

/// Where `n` starts without the rows that are `gone`; `None` when it is gone too.
fn start_without(n: &Node, gone: &impl Fn(&Node) -> bool) -> Option<usize> {
    if gone(n) || is_comment(n) {
        return None;
    }
    if !has_no_own_line(n) {
        return Some(n.text_range.start);
    }
    n.children
        .iter()
        .filter_map(|c| start_without(c, gone))
        .min()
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

/// Whether the move leaves every row where it is: `sources` are neighbours, in order,
/// and `target` is beside or between them. Comments between them that are not
/// sources do not count. Taking such rows out first would join the comments around
/// them for good.
pub(crate) fn stays(root: &Node, sources: &[Path], target: &Target) -> bool {
    let mut node = root;
    for len in 1..=target.parent.len() {
        let parent = &target.parent[..len];
        let Some(next) = node.children.iter().find(|c| c.path == parent) else {
            return false;
        };
        node = next;
    }
    let rows = &node.children;
    let Some(first) = rows.iter().position(|c| Some(&c.path) == sources.first()) else {
        return false;
    };
    let mut left = sources.iter().peekable();
    let mut end = first;
    for (i, row) in rows.iter().enumerate().skip(first) {
        if left.next_if_eq(&&row.path).is_some() {
            end = i + 1;
        } else if left.peek().is_none() || !is_comment(row) {
            break;
        }
    }
    left.peek().is_none() && (first..=end).contains(&target.index.min(rows.len()))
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
        // A row whose first line is a source can end up below the rows after it.
        let mut before: Option<(usize, usize)> = None;
        for (i, row) in rows.iter().enumerate().skip(index) {
            let Some(start) = start_without(row, &gone) else {
                continue;
            };
            if before.is_none_or(|(_, s)| start < s) {
                before = Some((i, start));
            }
            if !has_no_own_line(row) {
                break;
            }
        }
        // What is above the first entry of a `[[g]]` group is beside the group, so
        // a comment in it gets there when the entries above it are gone.
        let comment_lines = rows[index..]
            .iter()
            .flat_map(|n| {
                let inside: &[Node] = match n.kind {
                    NodeKind::ArrayOfTables => &n.children,
                    _ => &[],
                };
                std::iter::once(n).chain(inside)
            })
            .filter(|n| before.is_none_or(|(_, start)| n.text_range.start < start) && !gone(n))
            .map(lines)
            .sum();
        Some(Slot {
            parent,
            comment_lines,
            before: before.map(|(i, _)| step(rows, i, &gone)),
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
