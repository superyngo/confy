//! The one blank-line rule shared by all three backends. A node's trailing
//! blank lines are pure inter-node trivia in every format, so the surgery is
//! format-neutral text work on the serialized document; the only per-backend
//! knowledge is the anchor — the byte offset just past the node's contiguous
//! extent — which each backend derives from the same span logic its `Delete`
//! uses. `Mutation::SetTrailingBlankLines`.

/// Normalize a node-extent offset to the **line boundary** `count_after` and
/// `splice` require: if `at` already sits just past a `\n` (or at the file
/// start) it is returned unchanged, otherwise it advances through the rest of
/// its line. Backends differ on whether a node's `text_range` includes its
/// terminating newline — YAML's `MAP_ENTRY` does, TOML's entries and JSON's
/// members do not — and advancing unconditionally would skip a whole line for
/// the former, putting the blank run after the *next* node.
pub(crate) fn line_boundary_at(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    if at == 0 || text.as_bytes()[at - 1] == b'\n' {
        return at;
    }
    match text[at..].find('\n') {
        Some(i) => at + i + 1,
        None => text.len(),
    }
}

/// Pull a line boundary back to just past the last **non-blank** line before
/// it: the one invariant every backend's anchor must satisfy — *an anchor never
/// sits inside a blank run*. A node's `text_range` may or may not already
/// swallow the blanks that follow it (a TOML section's extent runs to the next
/// header; a YAML `MAP_ENTRY` whose value is a block map/seq/scalar keeps the
/// blanks after its last line; a JSON comment token keeps them too), and an
/// anchor placed *after* a run makes that run invisible: `count_after` reports
/// 0, so the editor packages nothing while the node's own `Replace` still
/// overwrites the lines — silently deleting them and pulling the next node up.
/// Idempotent for spans that stop before their blanks (TOML entries, JSON
/// members), so every backend can apply it unconditionally.
pub(crate) fn retract_blank_lines(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && text.as_bytes()[at - 1] == b'\n' {
        let line_start = text[..at - 1].rfind('\n').map(|i| i + 1).unwrap_or(0);
        if !text[line_start..at - 1].trim().is_empty() {
            break;
        }
        at = line_start;
    }
    at
}

/// [`line_boundary_at`] followed by [`retract_blank_lines`] — the complete
/// extent-offset → anchor normalization, which every backend's
/// `ConfigDocument::trailing_blank_anchor` runs its raw span end through.
pub(crate) fn anchor_at(text: &str, at: usize) -> usize {
    retract_blank_lines(text, line_boundary_at(text, at))
}

/// Does the node whose span ends at `at` **own the rest of its line**? True when
/// `at` is already a line boundary, or when only its separator comma,
/// whitespace and/or a trailing comment follow it there.
///
/// False for a member of a single-line `{ … }` / `[ … ]`, whose line continues
/// with its siblings and the closing delimiter. Such a node has no line of its
/// own, so "the blank lines after it" could only ever mean the run after its
/// whole *container* — a silent mis-attribution where every member of
/// `t = { a = 1, b = 2 }` would claim (and rewrite) the same run. Backends
/// return `Unsupported` instead, exactly as YAML already does for a flow-map
/// member; the editor then packages the fragment verbatim and the hosts' "Blank
/// after" readout shows nothing rather than a number that belongs elsewhere.
///
/// `comment_starts` is the format's line-comment opener(s) (`#`, or `//`/`/*`).
pub(crate) fn owns_line_tail(text: &str, at: usize, comment_starts: &[&str]) -> bool {
    let at = at.min(text.len());
    if at == 0 || text.as_bytes()[at - 1] == b'\n' {
        return true;
    }
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let tail = text[at..line_end].trim_start();
    // A separator comma belongs to the node, not to what follows it.
    let tail = tail.strip_prefix(',').unwrap_or(tail).trim_start();
    tail.is_empty() || comment_starts.iter().any(|c| tail.starts_with(c))
}

/// Where the line that `at` is on ends, for a comment written from `at` up to
/// there. Refused when anything but a `marker` comment is in between: the new
/// comment would take its place.
pub(crate) fn comment_slot_end(
    text: &str,
    at: usize,
    marker: &str,
) -> Result<usize, crate::model::document::MutateError> {
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let tail = text[at..end].trim();
    if tail.is_empty() || tail.starts_with(marker) {
        return Ok(end);
    }
    Err(crate::model::document::MutateError::Illegal(format!(
        "no room for a `{marker}` comment: more follows on the same line"
    )))
}

/// How many blank lines follow the anchor `end` (a maximal run of lines that
/// are empty or whitespace-only). `end` must be a line boundary — the offset
/// just past a node's terminating newline.
pub(crate) fn count_after(text: &str, end: usize) -> usize {
    let (n, _) = measure(text, end);
    n
}

/// `(blank line count, byte length of the run)` starting at `end`. The byte
/// length is what a **Block** span adds to its anchor to swallow its own
/// trailing run (`ConfigDocument::node_text_spans`).
pub(crate) fn measure(text: &str, end: usize) -> (usize, usize) {
    let rest = &text[end.min(text.len())..];
    let mut n = 0usize;
    let mut consumed = 0usize;
    for line in rest.split_inclusive('\n') {
        // A final fragment with no `\n` is the file's last, unterminated line;
        // it is content-or-nothing, never a blank *line*.
        if !line.ends_with('\n') || !line.trim().is_empty() {
            break;
        }
        n += 1;
        consumed += line.len();
    }
    (n, consumed)
}

/// Rewrite the blank run after `end` to exactly `n` clean blank lines.
/// Whitespace-only lines are normalized to empty ones. When `end` is EOF on an
/// unterminated last line, a terminating newline is emitted first so `n`
/// really is a count of *blank lines* and not of line terminators.
pub(crate) fn splice(text: &str, end: usize, n: usize) -> String {
    let end = end.min(text.len());
    let (_, consumed) = measure(text, end);
    let head = &text[..end];
    let tail = &text[end + consumed..];
    let mut out = String::with_capacity(text.len() + n);
    out.push_str(head);
    if n > 0 && !head.is_empty() && !head.ends_with('\n') {
        out.push('\n');
    }
    for _ in 0..n {
        out.push('\n');
    }
    out.push_str(tail);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // `end` is the offset just past a node's extent, i.e. just past its
    // terminating newline — the anchor every backend hands us.
    const SRC: &str = "a = 1\n\n\nb = 2\n";

    #[test]
    fn counts_the_blank_run_after_the_anchor() {
        let end = SRC.find("\n\n").unwrap() + 1; // just past `a = 1\n`
        assert_eq!(count_after(SRC, end), 2);
        assert_eq!(count_after(SRC, SRC.len()), 0, "EOF has no blank run");
        assert_eq!(count_after("a = 1\nb = 2\n", 6), 0);
    }

    #[test]
    fn anchor_never_sits_inside_a_blank_run() {
        // A span that already swallowed the run (a YAML block entry, a TOML
        // section) is pulled back before it, so `count_after` can see it.
        let src = "m:\n  a: 1\n\n\nz: 3\n";
        let swallowed = src.find("z: 3").unwrap();
        assert_eq!(anchor_at(src, swallowed), src.find("\n\n").unwrap() + 1);
        assert_eq!(count_after(src, anchor_at(src, swallowed)), 2);
        // Idempotent for a span that stops before its blanks.
        let stops = src.find("\n\n").unwrap() + 1;
        assert_eq!(anchor_at(src, stops), stops);
        // And for a mid-line span end (TOML's `a = 1` excludes its newline).
        assert_eq!(anchor_at(SRC, 5), 6);
    }

    #[test]
    fn owns_line_tail_rejects_an_inline_collection_member() {
        let toml = "t = { a = 1, b = 2 }\n\n\nc = 3\n";
        // `a = 1` ends at 11, mid-line: `, b = 2 }` follows.
        assert!(!owns_line_tail(toml, 11, &["#"]));
        // The whole entry does own the line.
        assert!(owns_line_tail(toml, 20, &["#"]));
        // A separator comma and a trailing comment belong to the node.
        assert!(owns_line_tail("arr = [\n  1,\n\n  2,\n]\n", 11, &["#"]));
        assert!(owns_line_tail("a = 1 # note\n\n", 5, &["#"]));
        assert!(owns_line_tail(
            "{\n  \"a\": 1, // n\n\n}\n",
            11,
            &["//", "/*"]
        ));
        // A line boundary is trivially owned.
        assert!(owns_line_tail(SRC, 6, &["#"]));
    }

    #[test]
    fn counts_a_whitespace_only_line_as_blank() {
        assert_eq!(count_after("a = 1\n   \n\t\nb = 2\n", 6), 2);
    }

    #[test]
    fn splice_sets_grows_and_clears_the_run() {
        let end = 6;
        assert_eq!(splice(SRC, end, 2), SRC, "no-op is byte-identical");
        assert_eq!(splice(SRC, end, 0), "a = 1\nb = 2\n");
        assert_eq!(splice(SRC, end, 1), "a = 1\n\nb = 2\n");
        assert_eq!(splice(SRC, end, 4), "a = 1\n\n\n\n\nb = 2\n");
    }

    #[test]
    fn splice_replaces_whitespace_only_lines_with_clean_blanks() {
        assert_eq!(splice("a = 1\n   \nb = 2\n", 6, 1), "a = 1\n\nb = 2\n");
    }

    #[test]
    fn splice_at_eof_terminates_the_last_line_first() {
        // No trailing newline: adding a blank line means terminating `a = 1`
        // and then emitting the blanks.
        assert_eq!(splice("a = 1", 5, 1), "a = 1\n\n");
        assert_eq!(splice("a = 1", 5, 0), "a = 1");
    }
}
