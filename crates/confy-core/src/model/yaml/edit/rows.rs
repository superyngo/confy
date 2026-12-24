//! Where the rows of a block MAPPING/SEQUENCE are in the text, and the splices
//! that add or remove one. An edit touches only its own row: whatever else the
//! container holds (blank lines, read-only entries, comments) stays as it is.

use super::block::commit_reparse;
use super::mutations::comment_block_bounds;
use crate::model::blank_lines::retract_blank_lines;
use crate::model::document::MutateError;
use crate::model::yaml::syntax::{SyntaxKind, SyntaxNode};

/// One projected child of a block container: an entry, a read-only entry or a
/// block of `#` lines.
pub(crate) struct Row {
    /// The start of its line, or of its content when it follows a dash.
    start: usize,
    end: usize,
    /// `None` for a comment block.
    pub(crate) node: Option<SyntaxNode>,
}

/// The rows of `container` in projection order.
pub(crate) fn rows(container: &SyntaxNode) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for el in container.children_with_tokens() {
        match el {
            rowan::NodeOrToken::Node(n)
                if matches!(
                    n.kind(),
                    SyntaxKind::MAP_ENTRY | SyntaxKind::SEQ_ENTRY | SyntaxKind::OPAQUE
                ) =>
            {
                rows.push(Row {
                    start: n.text_range().start().into(),
                    end: n.text_range().end().into(),
                    node: Some(n),
                });
            }
            rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMENT => {
                let at = usize::from(t.text_range().start());
                let in_last = rows.last().is_some_and(|r| at < r.end);
                if !in_last {
                    let (start, end, _) = comment_block_bounds(&t);
                    rows.push(Row {
                        start,
                        end,
                        node: None,
                    });
                }
            }
            _ => {}
        }
    }
    rows
}

/// Where the content of `node` begins, past its indentation.
pub(crate) fn content_start(node: &SyntaxNode) -> usize {
    match node.first_token() {
        Some(t) if t.kind() == SyntaxKind::INDENT => t.text_range().end().into(),
        _ => node.text_range().start().into(),
    }
}

fn column_at(full: &str, at: usize) -> usize {
    let line = full[..at].rfind('\n').map_or(0, |i| i + 1);
    full[line..at].chars().count()
}

/// The column an entry begins at; its siblings are indented to the same one.
pub(crate) fn entry_column(entry: &SyntaxNode) -> usize {
    let root = entry
        .ancestors()
        .last()
        .expect("a node is its own ancestor");
    column_at(&root.to_string(), content_start(entry))
}

/// The column the rows of `container` begin at.
pub(crate) fn container_column(tree: &SyntaxNode, container: &SyntaxNode) -> usize {
    let rows = rows(container);
    // A comment can be indented differently from the entries around it.
    let at = match rows.iter().find_map(|r| r.node.as_ref()) {
        Some(entry) => content_start(entry),
        None => container
            .children_with_tokens()
            .find(|e| e.kind() == SyntaxKind::COMMENT)
            .map_or(0, |t| t.text_range().start().into()),
    };
    column_at(&tree.to_string(), at)
}

/// Does the entry at `at` share its line with the dash it belongs to (`- key: v`)?
/// Then it has no line, and no indentation, of its own.
fn after_dash(full: &str, at: usize) -> bool {
    let line = full[..at].rfind('\n').map_or(0, |i| i + 1);
    !full[line..at].trim().is_empty()
}

pub(crate) fn shares_dash_line(entry: &SyntaxNode) -> bool {
    let root = entry
        .ancestors()
        .last()
        .expect("a node is its own ancestor");
    after_dash(&root.to_string(), entry.text_range().start().into())
}

/// Just past the dash that the entry at `at` follows.
fn dash_end(full: &str, at: usize) -> usize {
    full[..at].trim_end().len()
}

/// Put `text`, whole lines, in the place of `start..end`. It takes over the line
/// ending of the file, and a file without a final newline stays without one.
/// Returns how much longer the document got.
pub(crate) fn splice(
    tree: &SyntaxNode,
    start: usize,
    end: usize,
    text: &str,
    on_err: fn(String) -> MutateError,
) -> Result<isize, MutateError> {
    let full = tree.to_string();
    let mut text = text.to_string();
    if end == full.len() && !full.is_empty() && !full.ends_with('\n') {
        if start == end {
            text.insert(0, '\n');
        }
        if text.ends_with('\n') {
            text.pop();
        }
    }
    if full.contains("\r\n") {
        text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    let new = format!("{}{text}{}", &full[..start], &full[end..]);
    let col = column_at(&new, start + text.len() - text.trim_start().len());
    let below = comments_from(&new, start + text.len())
        .map(|at| (at, col))
        .collect();
    let new = keep_comments(new, below);
    commit_reparse(tree, &new, on_err)?;
    Ok(new.len() as isize - full.len() as isize)
}

/// `full` without `entries` and `cuts`, the comment blocks and flow items that go
/// as well.
pub(crate) fn remove(full: &str, entries: &[SyntaxNode], cuts: Vec<(usize, usize)>) -> String {
    let cuts = crate::model::cuts::merged(entry_cuts(full, entries, cuts));
    let (mut below, mut removed) = (Vec::new(), 0);
    for (i, &(start, end)) in cuts.iter().enumerate() {
        removed += end - start;
        let indent = full[start..].len() - full[start..].trim_start().len();
        let col = column_at(full, start + indent);
        let next = cuts.get(i + 1).map_or(full.len(), |c| c.0);
        let comments = comments_from(full, end).take_while(|&at| at < next);
        below.extend(comments.map(|at| (at - removed, col)));
    }
    keep_comments(crate::model::cuts::apply(full, cuts), below)
}

/// Where the indented comments start that are between `at` and the next row.
fn comments_from(text: &str, at: usize) -> impl Iterator<Item = usize> + '_ {
    let mut next = at;
    let starts = text[at..].split_inclusive('\n').map_while(move |line| {
        let content = line.trim_start();
        let start = next + line.len() - content.len();
        next += line.len();
        match content.chars().next() {
            None => Some(None),
            Some('#') => Some((start > next - line.len()).then_some(start)),
            Some(_) => None,
        }
    });
    starts.flatten()
}

/// `text`, the document after an edit, with its comments still comments. `below`
/// has those under the edited rows and the column of these rows. Right under a
/// `|` / `>` text, one that is indented as deep as the text would be part of it:
/// it goes back to the column of the rows.
fn keep_comments(mut text: String, below: Vec<(usize, usize)>) -> String {
    if below.is_empty() {
        return text;
    }
    // The caller reports an error in the text.
    let Ok(green) = crate::model::yaml::parse::parse(&text) else {
        return text;
    };
    let root = SyntaxNode::new_root(green);
    for (at, col) in below.into_iter().rev() {
        let token = root.token_at_offset((at as u32).into()).right_biased();
        let Some(token) = token.filter(|t| t.kind() != SyntaxKind::COMMENT) else {
            continue;
        };
        let entry = token
            .parent_ancestors()
            .find(|n| matches!(n.kind(), SyntaxKind::MAP_ENTRY | SyntaxKind::SEQ_ENTRY));
        if let Some(entry) = entry {
            let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
            text.replace_range(line..at, &" ".repeat(col.min(entry_column(&entry))));
        }
    }
    text
}

/// Insert `text`, whole lines at the container's column, as row `slot`. Returns
/// the offset it went to and how much longer the document got.
pub(crate) fn insert_at(
    tree: &SyntaxNode,
    container: &SyntaxNode,
    slot: usize,
    text: &str,
    on_err: fn(String) -> MutateError,
) -> Result<(usize, isize), MutateError> {
    let full = tree.to_string();
    let rows = rows(container);
    let is_comment = text.trim_start().starts_with('#');
    let slot = slot.min(rows.len());
    let Some(before) = slot.checked_sub(1).map(|i| &rows[i]) else {
        let Some(first) = rows.first() else {
            return Err(MutateError::NotFound);
        };
        let start = first.start;
        if !after_dash(&full, start) {
            return splice(tree, start, start, text, on_err).map(|grown| (start, grown));
        }
        // The new row takes the dash's line, and the row there gets its own. A
        // comment cannot take it: there it would belong to the dash.
        let indent = " ".repeat(column_at(&full, start));
        let (at, text) = if is_comment {
            (dash_end(&full, start), format!("\n{text}{indent}"))
        } else {
            (start, format!("{}{indent}", text.trim_start()))
        };
        return splice(tree, at, start, &text, on_err).map(|grown| (at, grown));
    };
    let at = match rows.get(slot) {
        // Next to the comment above it, a comment would become part of it.
        Some(after) if is_comment && before.node.is_none() => after.start,
        _ if keeps_blank_lines(before) => before.end,
        _ => retract_blank_lines(&full, before.end),
    };
    splice(tree, at, at, text, on_err).map(|grown| (at, grown))
}

/// Does the row end in a `|+` / `>+` text, whose blank lines are part of it?
fn keeps_blank_lines(row: &Row) -> bool {
    let tokens = row.node.iter().flat_map(|n| n.descendants_with_tokens());
    tokens
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::BLOCK_HEADER)
        .last()
        .is_some_and(|t| t.text().contains('+'))
}

/// Replace `entry` with `text`, which is written at the entry's column.
pub(crate) fn replace_entry(
    tree: &SyntaxNode,
    entry: &SyntaxNode,
    text: &str,
    on_err: fn(String) -> MutateError,
) -> Result<(), MutateError> {
    let (start, end): (usize, usize) = {
        let r = entry.text_range();
        (r.start().into(), r.end().into())
    };
    let text = match after_dash(&tree.to_string(), start) {
        true => text.trim_start_matches(' '),
        false => text,
    };
    splice(tree, start, end, text, on_err).map(|_| ())
}

/// Put `text`, a comment written at the entry's column, in the place of `entry`.
pub(crate) fn replace_with_comment(
    tree: &SyntaxNode,
    entry: &SyntaxNode,
    text: &str,
) -> Result<(), MutateError> {
    let full = tree.to_string();
    let start = usize::from(entry.text_range().start());
    let end = start + entry.text().to_string().trim_end().len();
    let text = text.trim_end();
    if after_dash(&full, start) {
        let at = dash_end(&full, start);
        splice(tree, at, end, &format!("\n{text}"), MutateError::Illegal)?;
    } else {
        splice(tree, start, end, text, MutateError::Illegal)?;
    }
    Ok(())
}

/// The byte ranges that remove `entries`. `cuts` holds the comment blocks that go
/// as well. When the entry on a dash's line goes, the next one takes its place.
fn entry_cuts(
    full: &str,
    entries: &[SyntaxNode],
    mut cuts: Vec<(usize, usize)>,
) -> Vec<(usize, usize)> {
    let mut on_dash = Vec::new();
    for entry in entries {
        let r = entry.text_range();
        let (start, end) = (usize::from(r.start()), usize::from(r.end()));
        cuts.push((start, end));
        if after_dash(full, start) {
            on_dash.push(entry);
        }
    }
    let gone: std::collections::HashSet<(usize, usize)> = cuts.iter().copied().collect();
    let mut dash_cuts = Vec::new();
    for entry in on_dash {
        let rows = rows(&entry.parent().expect("entry has a container"));
        let first = &rows[0];
        let kept = rows.iter().position(|r| !gone.contains(&(r.start, r.end)));
        let next = kept.filter(|&i| {
            // Nothing in between, such as a blank line.
            rows[..=i].windows(2).all(|w| w[0].end == w[1].start)
        });
        let cut = match next.and_then(|i| rows[i].node.as_ref()) {
            Some(next) => (first.start, content_start(next)),
            None => {
                let text = &full[first.start..first.end];
                (
                    dash_end(full, first.start),
                    first.start + text.trim_end().len(),
                )
            }
        };
        dash_cuts.push(((first.start, first.end), cut));
    }
    cuts.retain(|c| !dash_cuts.iter().any(|(first, _)| first == c));
    cuts.extend(dash_cuts.into_iter().map(|(_, cut)| cut));
    cuts
}
