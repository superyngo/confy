//! Text half of a batch delete: every backend resolves the selected nodes to
//! byte ranges on the original document, then removes them all in one pass.

/// `text` without `cuts`. Ranges may arrive in any order and may overlap (a
/// node and something inside it).
pub(crate) fn apply(text: &str, mut cuts: Vec<(usize, usize)>) -> String {
    cuts.sort_unstable();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in cuts {
        if start > at {
            out.push_str(&text[at..start]);
        }
        at = at.max(end);
    }
    out.push_str(&text[at..]);
    out
}
