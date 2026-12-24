//! Parsing TOML text with taplo. taplo 0.14 takes a bare key such as `0e0`, `0.0`
//! or `1.0x` for a number and refuses it, and the value `0E2` too, though all of
//! them are valid. Text it refuses is parsed again with a plain key of the same
//! length in each such place, and the tree is then filled with the real text.

use taplo::parser::Parse;
use taplo::rowan::{GreenNodeBuilder, Language, NodeOrToken, WalkEvent};
use taplo::syntax::Lang;

/// Parse `source`. The errors of text that is refused both ways are those of the
/// second pass, which does not stop at a key that is fine.
pub(crate) fn parse(source: &str) -> Parse {
    let first = taplo::parser::parse(source);
    if first.errors.is_empty() {
        return first;
    }
    let plain = plain_text(source);
    if plain == source {
        return first;
    }
    let second = taplo::parser::parse(&plain);
    if !second.errors.is_empty() {
        return Parse {
            errors: second.errors,
            ..first
        };
    }
    let mut tree = GreenNodeBuilder::new();
    for step in second.into_syntax().preorder_with_tokens() {
        match step {
            WalkEvent::Enter(NodeOrToken::Node(n)) => tree.start_node(Lang::kind_to_raw(n.kind())),
            WalkEvent::Enter(NodeOrToken::Token(t)) => {
                let range = std::ops::Range::<usize>::from(t.text_range());
                tree.token(Lang::kind_to_raw(t.kind()), &source[range]);
            }
            WalkEvent::Leave(NodeOrToken::Node(_)) => tree.finish_node(),
            WalkEvent::Leave(NodeOrToken::Token(_)) => {}
        }
    }
    Parse {
        green_node: tree.finish(),
        errors: Vec::new(),
    }
}

/// `source` with its bare keys turned into `k`s, and the `E` of a
/// zero with an exponent into an `e`. Only ASCII is swapped for ASCII, so every
/// offset stays the same.
fn plain_text(source: &str) -> String {
    let is_bare = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    let mut out = source.as_bytes().to_vec();
    let b = source.as_bytes();
    // The open `[`s and `{`s of the value being read.
    let mut open: Vec<u8> = Vec::new();
    let mut in_key = true;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'#' => {
                i += b[i..].iter().take_while(|&&c| c != b'\n').count();
                continue;
            }
            q @ (b'"' | b'\'') => {
                i = string_end(b, i, q);
                continue;
            }
            b'\n' if open.is_empty() => in_key = true,
            b'=' => in_key = false,
            c @ (b'[' | b'{') if !in_key => {
                open.push(c);
                in_key = c == b'{';
            }
            b']' | b'}' if !open.is_empty() => {
                open.pop();
                in_key = false;
            }
            b',' => in_key = open.last() == Some(&b'{'),
            c if is_bare(c) => {
                let end = i + b[i..].iter().take_while(|&&c| is_bare(c)).count();
                if in_key {
                    out[i..end].fill(b'k');
                } else if let Some(at) = (i..end).find(|&j| b[j] == b'E') {
                    if b[i..at].strip_prefix(b"-").unwrap_or(&b[i..at]) == b"0" {
                        out[at] = b'e';
                    }
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    String::from_utf8(out).expect("ASCII swapped for ASCII")
}

/// The index past the string that the quote `q` at `start` opens.
fn string_end(b: &[u8], start: usize, q: u8) -> usize {
    let long = b[start..].starts_with(&[q; 3]);
    let mut i = start + if long { 3 } else { 1 };
    while i < b.len() {
        if b[i] == b'\\' && q == b'"' {
            i += 2;
        } else if long && b[i..].starts_with(&[q; 3]) {
            // Up to two more quotes belong to the text.
            return i + b[i..].iter().take(5).take_while(|&&c| c == q).count();
        } else if !long && (b[i] == q || b[i] == b'\n') {
            return i + 1;
        } else {
            i += 1;
        }
    }
    b.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &[&str] = &[
        "0e0 = 1\n",
        "0.0 = 1\n",
        "[0.0]\n",
        "[1.0x]\n",
        "[[0.1.0]]\nx = 1\n",
        "-0.1x = 1\n",
        "_._E = 1\n",
        "a.0.1 . 0e1 = 1 # 0.0\n",
        "a = { 0.0 = 1, b = [{ 0e0 = \"0.0 = 1\" }], 1.0x = 2 }\n",
        "a = [\n  { 0.0 = 1 }, # 0e0\n  0.5,\n]\n0e0 = 0.0\n",
        "s = \"\"\"\n0.0 = \\\"\"\"\"\"\n0.0 = '''\n[0.0]'''\n\"0.0\".0.0 = 2\r\n",
        "a = 0E2\nb = -0E2\nc = +0E+2\nd = [0E0, { 0E1 = 0E1 }]\n",
    ];

    #[test]
    fn number_like_keys_and_zero_exponents_parse() {
        for src in VALID {
            let got = parse(src);
            assert!(got.errors.is_empty(), "{src:?}: {:?}", got.errors);
            assert_eq!(got.into_syntax().to_string(), *src);
        }
    }

    #[test]
    fn invalid_text_is_still_refused() {
        for src in [
            "a = 00\n",
            "a = 00E2\n",
            "a = 01.5\n",
            "+1 = 2\n",
            "0. = 1\n",
            "07:32:00 = 1\n",
            "0.0 = \n",
            "0.0 0.0 = 1\n",
            "a = 0E\n",
            "a = [0.0 = 1]\n",
            "a = 0.0x\n",
            "ключ = 1\n",
        ] {
            assert!(!parse(src).errors.is_empty(), "{src:?}");
        }
    }

    #[test]
    fn the_error_shown_is_the_real_one() {
        let e = &parse("0.0 = 1\nb = 01\n").errors[0];
        assert_eq!(u32::from(e.range.start()), 12, "{e}");
    }
}
