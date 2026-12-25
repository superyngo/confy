//! `Mutation::Replace` and `Mutation::Delete`/`DeleteMany` (plus the comment-token delete
//! path) — split out of `json/edit.rs` (F6, 2026-09-09).

use super::*;

pub(super) fn replace(tree: &SyntaxNode, path: &[Seg], fragment: &str) -> Result<(), MutateError> {
    if path.is_empty() {
        // Whole-document replace: parse fragment as a full JSON doc, splice its
        // ROOT children over the old ROOT children.
        // We need mutable SyntaxElements from a separate mutable tree.
        let green = crate::model::json::parse::parse(fragment).map_err(MutateError::Fragment)?;
        // Create an immutable root first, then clone_for_update to get mutable children.
        let new_root_immutable = SyntaxNode::new_root(green);
        let new_root = new_root_immutable.clone_for_update();
        let n = tree.children_with_tokens().count();
        // Children of a mutable node are already mutable — collect them directly.
        let new_children: Vec<_> = new_root.children_with_tokens().collect();
        tree.splice_children(0..n, new_children);
        return Ok(());
    }
    match resolve(tree, path).ok_or(MutateError::NotFound)? {
        Target::Member(member) => {
            let frag_comment = fragment_member_trailing_comment(fragment);
            if let Some(new_member) = parse_member_fragment(fragment) {
                replace_node(&member, new_member);
            } else {
                let value = member
                    .children()
                    .find(|n| n.kind() == SyntaxKind::VALUE)
                    .ok_or(MutateError::NotFound)?;
                let new_value = parse_value_fragment(fragment)?;
                replace_node(&value, new_value);
            }
            if let Some(c) = frag_comment {
                set_trailing_comment(tree, path, Some(&c))?;
            }
            Ok(())
        }
        Target::Element(value) => {
            let frag_comment = fragment_element_trailing_comment(fragment);
            let new_value = parse_value_fragment(fragment)?;
            replace_node(&value, new_value);
            if let Some(c) = frag_comment {
                set_trailing_comment(tree, path, Some(&c))?;
            }
            Ok(())
        }
        Target::Comment(_) | Target::Block(_) => Err(MutateError::Illegal(
            "use EditComment to edit a comment".into(),
        )),
    }
}

/// Replace a node in a mutable tree by splicing over its slot in its parent.
pub(super) fn replace_node(old: &SyntaxNode, new: SyntaxNode) {
    let parent = old.parent().expect("node has a parent");
    let idx = old.index();
    parent.splice_children(idx..idx + 1, vec![new.into()]);
}

type Element = rowan::NodeOrToken<SyntaxNode, SyntaxToken>;

/// The document text without the nodes at `paths`, all of them addressed in
/// `syntax` as it stands. Nothing is spliced: a mutable rowan tree scans its
/// live children on every step, which made one delete quadratic in the row count.
pub(super) fn delete_many(syntax: &SyntaxNode, paths: &[Vec<Seg>]) -> Result<String, MutateError> {
    struct Group {
        children: Vec<Element>,
        /// `(is a comment, start offset)`
        targets: Vec<(bool, usize)>,
    }
    let start_of = |e: &Element| usize::from(e.text_range().start());
    let (_, idx) = walk(syntax, "");
    let mut by_path = std::collections::HashMap::new();
    for (p, t) in &idx {
        by_path.entry(p.as_slice()).or_insert(t);
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut group_of = std::collections::HashMap::new();
    for path in paths {
        if path.is_empty() {
            return Err(MutateError::Unsupported);
        }
        let (is_comment, el): (bool, Element) =
            match by_path.get(path.as_slice()).ok_or(MutateError::NotFound)? {
                Target::Member(n) | Target::Element(n) => (false, n.clone().into()),
                Target::Comment(t) | Target::Block(t) => (true, t.clone().into()),
            };
        let parent = el.parent().ok_or(MutateError::NotFound)?;
        let g = *group_of.entry(parent.clone()).or_insert_with(|| {
            groups.push(Group {
                children: parent.children_with_tokens().collect(),
                targets: Vec::new(),
            });
            groups.len() - 1
        });
        groups[g].targets.push((is_comment, start_of(&el)));
    }
    let mut cuts = Vec::new();
    for g in groups {
        cuts.extend(cuts_of(g.children, g.targets)?);
    }
    Ok(crate::model::cuts::apply(&syntax.to_string(), cuts))
}

/// The text of `container`, a document's top-level value, without its members or
/// elements at `items`.
pub(super) fn without_items(
    container: &SyntaxNode,
    items: &[usize],
) -> Result<String, MutateError> {
    let all = collect_items_with_anchors(container);
    let targets = items
        .iter()
        .map(|&i| (false, usize::from(all[i].1.text_range().start())))
        .collect();
    let cuts = cuts_of(container.children_with_tokens().collect(), targets)?;
    Ok(crate::model::cuts::apply(&container.to_string(), cuts))
}

/// The byte ranges to cut for `targets`, each `(is a comment, start offset)`, among
/// the `children` of one container.
fn cuts_of(
    mut children: Vec<Element>,
    mut targets: Vec<(bool, usize)>,
) -> Result<Vec<(usize, usize)>, MutateError> {
    let start_of = |e: &Element| usize::from(e.text_range().start());
    let mut cuts = Vec::new();
    // Comments first: removing the key between two comments would join them
    // into one block, and deleting the first would then take both.
    targets.sort_unstable_by_key(|&(is_comment, at)| (!is_comment, std::cmp::Reverse(at)));
    targets.dedup();
    for (is_comment, at) in targets {
        let i = children
            .binary_search_by_key(&at, start_of)
            .map_err(|_| MutateError::NotFound)?;
        let (start, end, comma) = if is_comment {
            let (start, end) = comment_span(&children, i);
            (start, end, None)
        } else {
            let (start, end, comma) = item_span(&children, i);
            (start, past_trailing_comment(&children, end), comma)
        };
        let mut cut = |e: Element| {
            let r = e.text_range();
            cuts.push((r.start().into(), r.end().into()));
        };
        // A comma below the range goes first, so that the range keeps its place.
        if let Some(i) = comma.filter(|&i| i >= end) {
            cut(children.remove(i));
        }
        children.drain(start..end).for_each(&mut cut);
        if let Some(i) = comma.filter(|&i| i < start) {
            cut(children.remove(i));
        }
    }
    Ok(cuts)
}

/// The child range a member or array element at `node_idx` occupies: the node, its
/// comma, and the newline + indent before it, unless something else stays on its
/// line. Its trailing comment is not included
/// (see [`past_trailing_comment`]). The third value is the comma that ends up
/// first or last when a comment or blank line, which stays, is between it and the range.
fn item_span(children: &[Element], node_idx: usize) -> (usize, usize, Option<usize>) {
    let n = children.len();
    let mut start = node_idx;
    let mut end = node_idx + 1; // exclusive

    // --- Forward scan: look for a trailing comma (and an optional space after it). ---
    let mut found_trailing_comma = false;
    let mut scan = end;
    while scan < n {
        match &children[scan] {
            rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::WHITESPACE => {
                scan += 1;
            }
            rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMA => {
                // Include everything from `end` through this comma.
                end = scan + 1;
                found_trailing_comma = true;
                // Also eat one trailing WHITESPACE (space after comma in inline arrays).
                if end < n {
                    if let rowan::NodeOrToken::Token(next) = &children[end] {
                        if next.kind() == SyntaxKind::WHITESPACE {
                            end += 1;
                        }
                    }
                }
                break;
            }
            _ => break,
        }
    }

    // --- Backward scan: if no trailing comma, remove the preceding comma (last item). ---
    let mut lone_comma = None;
    if !found_trailing_comma {
        let mut past_comment = false;
        let mut newlines = 0;
        let mut scan_back = start;
        while scan_back > 0 {
            scan_back -= 1;
            match &children[scan_back] {
                rowan::NodeOrToken::Token(t)
                    if matches!(t.kind(), SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE) =>
                {
                    // keep scanning over whitespace/newlines between node and comma
                    newlines += usize::from(t.kind() == SyntaxKind::NEWLINE);
                }
                rowan::NodeOrToken::Token(t)
                    if matches!(
                        t.kind(),
                        SyntaxKind::LINE_COMMENT | SyntaxKind::BLOCK_COMMENT
                    ) =>
                {
                    past_comment = true;
                }
                rowan::NodeOrToken::Token(t)
                    if (past_comment || newlines > 1) && t.kind() == SyntaxKind::COMMA =>
                {
                    lone_comma = Some(scan_back);
                    break;
                }
                rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMA => {
                    // Set start to the comma — include it in deletion range.
                    start = scan_back;
                    break;
                }
                _ => break,
            }
        }
        // The first row, with the commas at the start of the lines: its comma is further down.
        if start == node_idx && lone_comma.is_none() {
            let gap = past_trailing_comment(children, end);
            let next = |from: usize, skip: &[SyntaxKind]| {
                (from..n).find(|&i| !skip.contains(&children[i].kind()))
            };
            let blank = [SyntaxKind::WHITESPACE, SyntaxKind::NEWLINE];
            let comments = [SyntaxKind::LINE_COMMENT, SyntaxKind::BLOCK_COMMENT];
            let comma = next(gap, &[blank, comments].concat())
                .filter(|&i| children[i].kind() == SyntaxKind::COMMA);
            if let Some(comma) = comma {
                let newlines = children[gap..comma]
                    .iter()
                    .filter(|e| e.kind() == SyntaxKind::NEWLINE)
                    .count();
                let after = next(comma + 1, &blank[..1]).unwrap_or(n);
                let comment_between = next(gap, &blank) != Some(comma)
                    || children
                        .get(after)
                        .is_some_and(|e| comments.contains(&e.kind()));
                if newlines > 1 || comment_between {
                    lone_comma = Some(comma);
                } else {
                    // The next row takes this one's place.
                    end = after;
                }
            }
        }
    }

    // --- Backward scan: swallow the leading newline + indent (multiline containers). ---
    // Only for multiline: if the token immediately before `start` is WHITESPACE (indent)
    // and before that is a NEWLINE, absorb them.
    let after = past_trailing_comment(children, end);
    let next = children[after..]
        .iter()
        .map(|e| e.kind())
        .find(|k| *k != SyntaxKind::WHITESPACE);
    let line_stays = match next {
        None | Some(SyntaxKind::NEWLINE) => false,
        // The bracket may join the line above, but not a `//` comment there.
        Some(SyntaxKind::R_BRACE | SyntaxKind::R_BRACK) => children[..start]
            .iter()
            .rev()
            .map(|e| e.kind())
            .find(|k| !matches!(k, SyntaxKind::WHITESPACE | SyntaxKind::NEWLINE))
            .is_some_and(|k| k == SyntaxKind::LINE_COMMENT),
        Some(_) => true,
    };
    if start > 0 && !line_stays {
        let prev = start - 1;
        match &children[prev] {
            rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::WHITESPACE => {
                // Check if the token before the whitespace is a NEWLINE.
                if prev > 0 {
                    if let rowan::NodeOrToken::Token(t2) = &children[prev - 1] {
                        if t2.kind() == SyntaxKind::NEWLINE {
                            start = prev - 1; // include NEWLINE + WHITESPACE
                        }
                    }
                }
            }
            rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::NEWLINE => {
                start = prev; // just a NEWLINE (no indent)
            }
            _ => {}
        }
    }

    (start, end, lone_comma)
}

/// `end`, moved past the `//` comment that follows it on the same line, if any:
/// a deleted row takes its own trailing comment along.
fn past_trailing_comment(children: &[Element], end: usize) -> usize {
    let rest = &children[end..];
    match rest
        .iter()
        .position(|e| e.kind() != SyntaxKind::WHITESPACE)
        .filter(|&i| rest[i].kind() == SyntaxKind::LINE_COMMENT)
    {
        Some(i) => end + i + 1,
        None => end,
    }
}

/// The child range of the comment block starting at `tok_idx`.
fn comment_span(children: &[Element], tok_idx: usize) -> (usize, usize) {
    let n = children.len();
    let mut start = tok_idx;
    let mut end = tok_idx + 1;

    // Extend `end` forward over the entire LINE_COMMENT block (consecutive // lines
    // joined by NEWLINE + optional WHITESPACE) and a BLOCK_COMMENT's trailing NEWLINE.
    if children[tok_idx].kind() == SyntaxKind::LINE_COMMENT {
        // Walk forward consuming consecutive `// …` lines:
        // each NEWLINE followed by optional WHITESPACE + LINE_COMMENT extends the block.
        let mut scan = end;
        while scan < n {
            // Expect a NEWLINE token next.
            let is_newline = matches!(
                &children[scan],
                rowan::NodeOrToken::Token(t) if t.kind() == SyntaxKind::NEWLINE
            );
            if !is_newline {
                break;
            }
            // Look past the NEWLINE for optional WS then another LINE_COMMENT.
            let mut s2 = scan + 1;
            while s2 < n {
                match &children[s2] {
                    rowan::NodeOrToken::Token(t2) if t2.kind() == SyntaxKind::WHITESPACE => {
                        s2 += 1;
                    }
                    rowan::NodeOrToken::Token(t2) if t2.kind() == SyntaxKind::LINE_COMMENT => {
                        // Continuation comment — extend end through it.
                        end = s2 + 1;
                        scan = end;
                        break;
                    }
                    _ => {
                        // The NEWLINE terminates the last comment line — include it.
                        end = scan + 1;
                        scan = n; // stop outer loop
                        break;
                    }
                }
            }
            if s2 >= n {
                // NEWLINE at EOF — include it.
                end = scan + 1;
                break;
            }
        }
    } else {
        // BLOCK_COMMENT: include the trailing NEWLINE.
        if end < n {
            if let rowan::NodeOrToken::Token(t) = &children[end] {
                if t.kind() == SyntaxKind::NEWLINE {
                    end += 1;
                }
            }
        }
    }

    // Extend `start` backward over the leading WHITESPACE (indent).
    if start > 0 {
        if let rowan::NodeOrToken::Token(t) = &children[start - 1] {
            if t.kind() == SyntaxKind::WHITESPACE {
                start -= 1;
            }
        }
    }

    (start, end)
}
