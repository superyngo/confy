//! One edit on a random document touches its own row and nothing else: the rest
//! of the text stays (blank lines and read-only rows included), and every other
//! row keeps its place in the tree.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{
    ConfigDocument, DocFormat, MutateError, Mutation, OnCollision, Target,
};
use confy_core::model::node::{Format, Node, NodeKind, Seg};

mod common;
use common::{Gen, Rng};
use DocFormat::{Json, Toml, Yaml};

const CASES: usize = 2000;
const NEW: &str = "999999";

/// The text without spaces and list commas, which an edit may put elsewhere.
fn squash(text: &str) -> String {
    text.replace([' ', ','], "")
}

fn blank_lines(text: &str) -> usize {
    // A TOML section comments out its blank lines too.
    let blank = |l: &&str| l.trim_matches([' ', '#']).is_empty();
    text.lines().filter(blank).count()
}

/// `text`, squashed, without the row that holds [`NEW`].
fn without_new(text: &str) -> Vec<String> {
    let text = text.replace(' ', "");
    let at = text.find(NEW).unwrap();
    let end = at + NEW.len();
    let word = |c: char| c.is_ascii_alphanumeric() || "_.\":=#/".contains(c);
    let mut start = text[..at].trim_end_matches(word).len();
    if start == at && text[..at].ends_with('-') {
        start -= 1;
    }
    let mut ways = vec![format!("{}{}", &text[..start], &text[end..])];
    if text[end..].starts_with('\n') {
        ways.push(format!("{}{}", &text[..start], &text[end + 1..]));
    }
    if text[end..].starts_with(",\n") {
        ways.push(format!("{}{}", &text[..start], &text[end + 2..]));
    }
    if text[..start].ends_with('\n') {
        ways.push(format!("{}{}", &text[..start - 1], &text[end..]));
        // A comment before the row on a dash's line: both get their own.
        if text[end..].starts_with('\n') {
            ways.push(format!("{}{}", &text[..start - 1], &text[end + 1..]));
        }
    }
    // A TOML table that had only sub-tables gets a header for its first key.
    if let Some((above, _)) = text[..start].trim_end().rsplit_once('\n') {
        ways.push(format!("{above}\n{}", &text[end..]));
    } else if text.starts_with('[') {
        ways.push(text[end..].to_string());
    }
    ways.iter().map(|w| squash(w)).collect()
}

/// The rows below `n` with their values, minus those `skip` picks out.
fn shape(n: &Node, skip: &dyn Fn(&Node) -> bool, out: &mut String) {
    for c in &n.children {
        if skip(c) {
            continue;
        }
        if let NodeKind::Comment(text) = &c.kind {
            // Neighbouring comments make up one row.
            let lines = text.lines().filter(|l| !l.contains(NEW));
            lines.for_each(|l| *out += &format!("{}\n", l.trim()));
            continue;
        }
        let key = match c.path.last() {
            Some(Seg::Key(k)) => k,
            _ => "-",
        };
        let value = c
            .value
            .as_deref()
            .filter(|_| matches!(c.kind, NodeKind::Scalar(_)));
        let value = squash(value.unwrap_or("")).replace('\n', "");
        let mut inner = String::new();
        shape(c, skip, &mut inner);
        // A dotted TOML table is there only through its members.
        if inner.is_empty() && c.format == Format::Dotted {
            continue;
        }
        *out += &format!("{key}={value} {:?} (\n{inner})\n", c.trailing_comment);
    }
}

fn shape_of(doc: &AnyDocument, skip: &dyn Fn(&Node) -> bool) -> String {
    let mut out = String::new();
    shape(&doc.project().root, skip, &mut out);
    if doc.format() == Toml {
        // Known: the comments in an array do not stay with their elements (B52).
        let cut = |l: &str| match l.split_once(' ') {
            Some((row, _)) => row.to_string(),
            None => l.to_string(),
        };
        out = out.lines().map(cut).collect::<Vec<_>>().join("\n");
    }
    out
}

fn is_comment(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Comment(_))
}

fn holds_new(n: &Node) -> bool {
    !is_comment(n) && n.children.is_empty() && n.value.as_deref().is_some_and(|v| v.contains(NEW))
}

fn random_edits(format: DocFormat, seed: u64) {
    let mut rng = Rng(seed);
    let mut done = [0; 3];
    for _ in 0..CASES {
        let src = Gen::document(format, 1 + rng.below(1 << 60) as u64);
        let mut doc = AnyDocument::from_str_as(&src, format).unwrap();
        let before = AnyDocument::from_str_as(&src, format).unwrap();
        let tree = doc.project();
        let (mut nodes, mut at) = (vec![&tree.root], 0);
        while at < nodes.len() {
            nodes.extend(&nodes[at].children);
            at += 1;
        }
        let what = rng.below(3);
        let mut picked = None;
        let edit = if what == 2 {
            let n = nodes[rng.below(nodes.len())];
            if n.path.is_empty() || is_comment(n) {
                continue;
            }
            // Known: a TOML entry over several lines keeps only its first (B53).
            fn is_long(doc: &AnyDocument, n: &Node) -> bool {
                match n.format {
                    Format::Dotted => n.children.iter().any(|c| is_long(doc, c)),
                    Format::Scope | Format::Plain => false,
                    _ => doc.serialize_fragment(&n.path).trim_end().contains('\n'),
                }
            }
            if format == Toml && is_long(&doc, n) {
                continue;
            }
            picked = Some(n.path.clone());
            Mutation::Remark {
                path: n.path.clone(),
            }
        } else {
            let holds_rows = |n: &&&Node| {
                matches!(
                    n.kind,
                    NodeKind::Root | NodeKind::Table | NodeKind::InlineTable | NodeKind::Array
                )
            };
            let places: Vec<_> = nodes.iter().filter(holds_rows).collect();
            let place = places[rng.below(places.len())];
            let target = Target {
                parent: place.path.clone(),
                index: rng.below(place.children.len() + 1),
            };
            let text = format!("{} {NEW}", doc.comment_prefix());
            let root_list = place.path.is_empty() && format == Json && src.starts_with('[');
            let is_list = matches!(place.kind, NodeKind::Array)
                || root_list
                || place.children.iter().any(|c| {
                    !is_comment(c) && !c.read_only && matches!(c.path.last(), Some(Seg::Index(_)))
                });
            match what {
                1 => Mutation::InsertComment { target, text },
                _ => Mutation::Insert {
                    target,
                    fragment: match is_list {
                        true => doc.array_element_fragment(NEW),
                        false if format == Json => format!("\"new\": {NEW}"),
                        false => doc.scalar_fragment(Some("new"), NEW),
                    },
                    on_collision: OnCollision::Cancel,
                    suggested_key: None,
                },
            }
        };
        let context = format!("\n{src}\n{edit:?}");
        let parent = match &edit {
            Mutation::Insert { target, .. } => Some(target.parent.clone()),
            _ => None,
        };
        let got = match doc.apply(edit) {
            Ok(got) => got,
            Err(e) => {
                // TOML refuses a key that a header would capture.
                let allowed = matches!(e, MutateError::Unsupported) || format == Toml;
                assert!(allowed, "{e}{context}");
                assert_eq!(doc.serialize(), src);
                continue;
            }
        };
        done[what] += 1;
        let context = format!("{context}\n{got}");
        let final_newline = src.is_empty() || src.ends_with('\n');
        assert_eq!(got.ends_with('\n'), final_newline, "{context}");
        if let Some(picked) = picked {
            let bare = |t: &str| squash(t).replace(['#', '/', '\n'], "");
            assert_eq!(bare(&got), bare(&src), "{context}");
            assert_eq!(blank_lines(&got), blank_lines(&src), "{context}");
            // In TOML a split group moves in the tree with its first section, and a
            // table without a header is there only through its members.
            let rows = |shape: String| {
                let mut rows: Vec<String> = shape.lines().map(str::to_string).collect();
                if format == Toml {
                    rows.retain(|r| r.contains(|c: char| c.is_ascii_digit()));
                    rows.sort();
                }
                rows
            };
            let have = rows(shape_of(&doc, &is_comment));
            let want = rows(shape_of(&before, &|n| is_comment(n) || n.path == picked));
            assert_eq!(have, want, "{context}");
            continue;
        }
        // A one-line JSON or TOML collection may open up over several lines.
        let lines = |t: String| match format {
            Yaml => t,
            _ => t.replace('\n', ""),
        };
        let blank = (blank_lines(&got), blank_lines(&src));
        // TOML sets a comment apart from the header below it.
        assert!(blank.0 == blank.1 || format == Toml && blank.0 > blank.1);
        let rest = without_new(&got).into_iter().map(lines);
        assert!(
            rest.into_iter().any(|r| r == lines(squash(&src))),
            "{context}"
        );
        assert_eq!(
            shape_of(&doc, &|n| holds_new(n) || format == Toml && is_comment(n)),
            shape_of(&before, &|n| format == Toml && is_comment(n)),
            "{context}"
        );
        if let Some(parent) = parent {
            let tree = doc.project();
            let home = tree.node_at(&parent).unwrap();
            assert!(home.children.iter().any(holds_new), "{context}");
        }
    }
    let enough = |n: usize| n > CASES / 12;
    assert!(done.into_iter().all(enough), "only {done:?} went through");
}

#[test]
fn random_edits_json() {
    random_edits(Json, 0x1f3d_5b79);
}

#[test]
fn random_edits_toml() {
    random_edits(Toml, 0x6a09_e667);
}

#[test]
fn random_edits_yaml() {
    random_edits(Yaml, 0xbb67_ae85);
}
