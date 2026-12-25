//! Windows line ends. The edits write `\n`; the last step of each backend's
//! `apply` turns those into `\r\n` in a file that had nothing else before.

use rowan::{Language, SyntaxNode};

/// `text` with `\r\n` for each `\n`, when `before` has only `\r\n` line ends;
/// `None` when nothing changes. `parsed` is the tree of `text`. The tokens that
/// `keep` names stay as they are and do not count.
pub(crate) fn follow<L: Language>(
    before: &SyntaxNode<L>,
    parsed: &SyntaxNode<L>,
    keep: fn(L::Kind) -> bool,
) -> Option<String> {
    if !only_windows(before, keep) {
        return None;
    }
    let mut out = String::new();
    let mut changed = false;
    for t in parsed
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
    {
        if keep(t.kind()) {
            out.push_str(t.text());
            continue;
        }
        for c in t.text().chars() {
            if c == '\n' && !out.ends_with('\r') {
                out.push('\r');
                changed = true;
            }
            out.push(c);
        }
    }
    changed.then_some(out)
}

/// Stops at the first `\n`, so a file with Unix line ends costs nothing.
fn only_windows<L: Language>(root: &SyntaxNode<L>, keep: fn(L::Kind) -> bool) -> bool {
    let mut found = false;
    let mut last = '\0';
    for t in root
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
    {
        for c in t.text().chars() {
            if c == '\n' && !keep(t.kind()) {
                if last != '\r' {
                    return false;
                }
                found = true;
            }
            last = c;
        }
    }
    found
}
