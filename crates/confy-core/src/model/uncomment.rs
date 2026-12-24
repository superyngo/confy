//! Which lines of a comment become rows again.

/// How many bytes [`last_rows`] parses at most, or a long comment that holds no
/// rows would take minutes.
const LIMIT: usize = 8 << 20;

/// The last lines of a comment that read as rows, as `start..end`: a commented-out
/// row can touch a comment about it. `lines` come without their comment marks.
/// `starts` says whether a row can begin with a line, `reads` whether lines are
/// whole rows.
pub(crate) fn last_rows(
    lines: &[&str],
    starts: impl Fn(&str) -> bool,
    reads: impl Fn(&str) -> bool,
) -> Option<(usize, usize)> {
    let blank = |l: &str| l.trim().is_empty();
    let starts: Vec<usize> = (0..lines.len())
        .filter(|&i| !blank(lines[i]) && starts(lines[i].trim_start()))
        .collect();
    let ends = (1..=lines.len())
        .rev()
        .filter(|&end| !blank(lines[end - 1]));
    ends.flat_map(|end| {
        let starts = starts.iter().take_while(move |&&start| start < end);
        starts.map(move |&start| (start, end))
    })
    .map(|(start, end)| (start, end, lines[start..end].join("\n")))
    .scan(0, |parsed, (start, end, text)| {
        *parsed += text.len();
        (*parsed <= LIMIT).then_some((start, end, text))
    })
    .find(|(_, _, text)| reads(text))
    .map(|(start, end, _)| {
        // Blank lines at the end were commented out with the last row.
        let rest_blank = lines[end..].iter().all(|l| blank(l));
        (start, if rest_blank { lines.len() } else { end })
    })
}
