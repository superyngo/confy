//! Text half of a batch delete: every backend resolves the selected nodes to
//! byte ranges on the original document, then removes them all in one pass.

/// `text` without `cuts`. Ranges may arrive in any order and may overlap (a
/// node and something inside it).
pub(crate) fn apply(text: &str, cuts: Vec<(usize, usize)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in merged(cuts) {
        out.push_str(&text[at..start]);
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

/// `cuts` in order, with those that touch or overlap as one.
pub(crate) fn merged(mut cuts: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    cuts.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(cuts.len());
    for (start, end) in cuts {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}
