//! Writing TOML keys. The parser takes a bare `0e0`, or two joined segments such
//! as `0.0` and `1.0x`, for a number and refuses them, though they are valid
//! keys. Every key confy builds goes through here: it is written as asked when
//! the parser reads it, and otherwise the segments in the way are quoted.

use super::escape::encode_basic_string;
use super::rename::is_key_seg;
use crate::model::document::MutateError;
use taplo::rowan::NodeOrToken;
use taplo::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

/// Whether `s` holds only the characters of a bare key.
fn is_bare(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Whether the parser takes `key` (source text) both in a header and in an entry.
fn parses(key: &str) -> bool {
    // Only a segment that starts like a number can be taken for one.
    !key.split('.')
        .any(|s| s.starts_with(|c: char| c.is_ascii_digit() || c == '_' || c == '-'))
        || taplo::parser::parse(&format!("[{key}]\n{key} = 0\n"))
            .errors
            .is_empty()
}

/// A decoded key segment as source: bare where that is legal, else quoted.
pub(crate) fn quote_key_seg(s: &str) -> String {
    if is_bare(s) && parses(s) {
        s.to_string()
    } else {
        encode_basic_string(s)
    }
}

/// Decoded segments as a dotted key.
pub(crate) fn key_path_text<S: AsRef<str>>(segs: &[S]) -> String {
    join_segs(segs.iter().map(|s| quote_key_seg(s.as_ref())).collect())
}

/// Join segments that are already source text.
pub(crate) fn join_segs(mut segs: Vec<String>) -> String {
    if !parses(&segs.join(".")) {
        quote_number_like(&mut segs);
    }
    segs.join(".")
}

/// Quote each segment the parser refuses by itself, or takes for the decimals of
/// the segment before it.
fn quote_number_like(segs: &mut [String]) {
    let digit = |c: char| c.is_ascii_digit() || c == '_';
    for i in 0..segs.len() {
        let decimals = i > 0
            && segs[i].starts_with(digit)
            && segs[i - 1].trim_start_matches('-').chars().all(digit);
        if is_bare(&segs[i]) && (decimals || !parses(&segs[i])) {
            segs[i] = encode_basic_string(&segs[i]);
        }
    }
}

fn seg_tokens(key: &SyntaxNode) -> Vec<SyntaxToken> {
    key.children_with_tokens()
        .filter_map(|c| c.into_token().filter(|t| is_key_seg(t.kind())))
        .collect()
}

/// Quote what must be in a `KEY` node put together from other keys' tokens.
pub(crate) fn mend_key(key: &SyntaxNode) {
    if parses(key.to_string().trim()) {
        return;
    }
    let old = seg_tokens(key);
    let mut segs: Vec<String> = old.iter().map(|t| t.text().to_string()).collect();
    quote_number_like(&mut segs);
    for (t, seg) in old.iter().zip(&segs).filter(|(t, seg)| t.text() != *seg) {
        let quoted = taplo::parser::parse(&format!("{seg} = 0\n"))
            .into_syntax()
            .clone_for_update()
            .descendants()
            .find(|n| n.kind() == SyntaxKind::KEY)
            .and_then(|k| seg_tokens(&k).into_iter().next());
        if let Some(quoted) = quoted {
            quoted.detach();
            key.splice_children(t.index()..t.index() + 1, vec![NodeOrToken::Token(quoted)]);
        }
    }
}

/// A key as the user typed it, dots separating segments, checked and quoted
/// where it must be.
pub(crate) fn typed_key(key: &str) -> Result<String, MutateError> {
    let parse = taplo::parser::parse(&format!("{key} = 0\n"));
    match parse.errors.first() {
        Some(_) if key.trim().split('.').all(is_bare) => {
            Ok(key_path_text(&key.trim().split('.').collect::<Vec<_>>()))
        }
        Some(e) => Err(MutateError::Fragment(e.to_string())),
        None => Ok(key.to_string()),
    }
}

/// Put `prefix` (source text) in front of `key`, which keeps its own spelling.
pub(crate) fn prefix_key(key: &SyntaxNode, prefix: &str) -> Result<(), MutateError> {
    let parsed = taplo::parser::parse(&format!("{prefix}.k = 0\n"));
    if let Some(e) = parsed.errors.first() {
        return Err(MutateError::Fragment(e.to_string()));
    }
    let pkey = parsed
        .into_syntax()
        .clone_for_update()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .ok_or_else(|| MutateError::Fragment("invalid key".into()))?;
    let toks: Vec<_> = pkey.children_with_tokens().collect();
    let last = toks
        .iter()
        .rposition(|c| matches!(c, NodeOrToken::Token(t) if is_key_seg(t.kind())))
        .ok_or_else(|| MutateError::Fragment("invalid key".into()))?;
    for e in &toks[..last] {
        e.detach();
    }
    key.splice_children(0..0, toks[..last].to_vec());
    mend_key(key);
    Ok(())
}

/// The entry `text` (`x = 1`) with `prefix` in front of its key.
pub(crate) fn prefix_entry_text(prefix: &str, text: &str) -> Result<String, MutateError> {
    let entry = crate::model::toml_parse::parse(text)
        .into_syntax()
        .clone_for_update();
    let key = entry
        .descendants()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .ok_or_else(|| MutateError::Fragment("fragment has no key".into()))?;
    prefix_key(&key, prefix)?;
    Ok(entry.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::cst_project::decode_key_source;

    /// Every pair of short number-like segments reads back, and is left bare
    /// whenever the parser takes both that way, alone and joined.
    #[test]
    fn number_like_segments_read_back() {
        let max = std::env::var("CONFY_KEY_LEN").map_or(2, |n| n.parse().unwrap());
        let mut all = vec![String::new()];
        let mut from = 0;
        for _ in 0..max {
            let to = all.len();
            for i in from..to {
                for c in "01e_-ax".chars() {
                    all.push(format!("{}{c}", all[i]));
                }
            }
            from = to;
        }
        for a in &all {
            for b in &all {
                let text = key_path_text(&[a, b]);
                assert!(parses(&text), "{text}");
                assert_eq!(decode_key_source(&text), [a.as_str(), b], "{text}");
                let bare = format!("{a}.{b}");
                if [a, b, &bare].iter().all(|k| parses(k)) && is_bare(a) && is_bare(b) {
                    assert_eq!(text, bare);
                }
            }
        }
    }
}
