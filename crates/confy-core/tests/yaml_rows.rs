//! Adding, moving and commenting out rows of a YAML block: exact text.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{
    ConfigDocument, DocFormat, KindTarget, Mutation, OnCollision, Target,
};
use confy_core::model::node::{Node, NodeKind, Path, Seg};

mod common;
use common::{Gen, Rng};

fn at(path: &str) -> Path {
    let seg = |s: &str| match s.parse() {
        Ok(i) => Seg::Index(i),
        Err(_) => Seg::Key(s.into()),
    };
    path.split('.').filter(|s| !s.is_empty()).map(seg).collect()
}

fn target(parent: &str, index: usize) -> Target {
    Target {
        parent: at(parent),
        index,
    }
}

fn apply(src: &str, m: Mutation) -> String {
    let mut doc = AnyDocument::from_str_as(src, DocFormat::Yaml).unwrap();
    let context = format!("{src}\n{m:?}");
    doc.apply(m).unwrap_or_else(|e| panic!("{e}\n{context}"))
}

fn insert(src: &str, parent: &str, index: usize, fragment: &str) -> String {
    insert_over(src, parent, index, fragment, OnCollision::Cancel)
}

fn insert_over(src: &str, parent: &str, i: usize, fragment: &str, how: OnCollision) -> String {
    let m = Mutation::Insert {
        target: target(parent, i),
        fragment: fragment.into(),
        on_collision: how,
        suggested_key: None,
    };
    apply(src, m)
}

fn comment(src: &str, parent: &str, index: usize) -> String {
    let m = Mutation::InsertComment {
        target: target(parent, index),
        text: "# c".into(),
    };
    apply(src, m)
}

fn mv(src: &str, from: &str, parent: &str, index: usize) -> String {
    let m = Mutation::Move {
        sources: vec![at(from)],
        target: target(parent, index),
        on_collision: OnCollision::Cancel,
    };
    apply(src, m)
}

fn remark(src: &str, path: &str) -> String {
    apply(src, Mutation::Remark { path: at(path) })
}

fn delete(src: &str, path: &str) -> String {
    apply(src, Mutation::Delete { path: at(path) })
}

const SVC: &str = "svc:\n  <<: *d\n  a: 1\n\n  # note\n  b: 2\n\nz: 9\n";

#[test]
fn merge_keys_and_blank_lines_stay() {
    assert_eq!(
        insert(SVC, "svc", 4, "n: 5"),
        "svc:\n  <<: *d\n  a: 1\n\n  # note\n  b: 2\n  n: 5\n\nz: 9\n"
    );
    assert_eq!(
        insert(SVC, "svc", 0, "n: 5"),
        "svc:\n  n: 5\n  <<: *d\n  a: 1\n\n  # note\n  b: 2\n\nz: 9\n"
    );
    assert_eq!(
        mv(SVC, "z", "svc", 2),
        "svc:\n  <<: *d\n  a: 1\n  z: 9\n\n  # note\n  b: 2\n\n"
    );
    assert_eq!(
        remark(SVC, "svc.a"),
        "svc:\n  <<: *d\n  # a: 1\n\n  # note\n  b: 2\n\nz: 9\n"
    );
    // Apart from the comment above it, or it would become part of that one.
    assert_eq!(
        comment("# top\na: 1\n\n# one\n\nb: 2\n", "", 3),
        "# top\na: 1\n\n# one\n\n# c\nb: 2\n"
    );
    // The blank lines at the end of a `|+` text are part of it.
    assert_eq!(
        insert("m:\n  t: |+\n    x\n\nz: 1\n", "m", 1, "n: 5"),
        "m:\n  t: |+\n    x\n\n  n: 5\nz: 1\n"
    );
}

#[test]
fn the_line_ending_and_the_end_of_the_file_stay() {
    assert_eq!(insert("port: 2", "", 1, "a: 1"), "port: 2\na: 1");
    assert_eq!(insert("port: 2", "", 0, "a: 1"), "a: 1\nport: 2");
    assert_eq!(comment("l:\n  - 1", "l", 1), "l:\n  - 1\n  # c");
    assert_eq!(remark("a: 1\nb: 2", "b"), "a: 1\n# b: 2");
    assert_eq!(
        insert("a: 1\r\n\r\nb: 2\r\n", "", 1, "n: 5"),
        "a: 1\r\nn: 5\r\n\r\nb: 2\r\n"
    );
}

const STEPS: &str = "steps:\n  - name: one\n    if: x\n    run: go\n  - name: two\n";

#[test]
fn a_map_on_a_dash_line_takes_new_rows() {
    for (parent, index, want) in [
        (
            "steps.1",
            1,
            "steps:\n  - name: one\n    if: x\n    run: go\n  - name: two\n    n: 5\n",
        ),
        (
            "steps.1",
            0,
            "steps:\n  - name: one\n    if: x\n    run: go\n  - n: 5\n    name: two\n",
        ),
        (
            "steps.0",
            0,
            "steps:\n  - n: 5\n    name: one\n    if: x\n    run: go\n  - name: two\n",
        ),
        (
            "steps.0",
            1,
            "steps:\n  - name: one\n    n: 5\n    if: x\n    run: go\n  - name: two\n",
        ),
    ] {
        assert_eq!(insert(STEPS, parent, index, "n: 5"), want);
    }
    assert_eq!(insert("- - 1\n", "0", 1, "- 2"), "- - 1\n  - 2\n");
    assert_eq!(
        comment("- a: 1\n  b: 2\n", "0", 0),
        "-\n  # c\n  a: 1\n  b: 2\n"
    );
    assert_eq!(
        mv(STEPS, "steps.0.run", "steps.0", 0),
        "steps:\n  - run: go\n    name: one\n    if: x\n  - name: two\n"
    );
    // The only child there is a comment.
    assert_eq!(
        insert("a:\n  # b: 1\nc: 2\n", "a", 1, "n: 5"),
        "a:\n  # b: 1\n  n: 5\nc: 2\n"
    );
}

#[test]
fn the_row_on_a_dash_line_can_go_or_change() {
    assert_eq!(
        delete(STEPS, "steps.0.name"),
        "steps:\n  - if: x\n    run: go\n  - name: two\n"
    );
    // The dash stays, and does not swallow the next line.
    assert_eq!(delete("- a: 1\n- b: 2\n", "0.a"), "-\n- b: 2\n");
    assert_eq!(
        delete("- a: 1\n  # c\n  b: 2\n", "0.a"),
        "-\n  # c\n  b: 2\n"
    );
    // Commented out, it is still a row, and can come back.
    let src = "- a: 1\n  b: 2\n";
    let commented = remark(src, "0.a");
    assert_eq!(commented, "-\n  # a: 1\n  b: 2\n");
    assert_eq!(remark(&commented, "0.0"), "-\n  a: 1\n  b: 2\n");

    let replace = |path: &str, fragment: &str| {
        let m = Mutation::Replace {
            path: at(path),
            fragment: fragment.into(),
        };
        apply(src, m)
    };
    assert_eq!(
        replace("0.a", "a:\n  x: 1\n  y: 2\n"),
        "- a:\n    x: 1\n    y: 2\n  b: 2\n"
    );
    let to_block = Mutation::ConvertKind {
        path: at("0.a"),
        target: KindTarget::Block,
    };
    assert_eq!(
        apply("- a: {x: 1}\n  b: 2\n", to_block),
        "- a:\n    x: 1\n  b: 2\n"
    );
}

#[test]
fn overwriting_replaces_the_old_row() {
    let over = |src: &str, parent: &str, i: usize, fragment: &str| {
        insert_over(src, parent, i, fragment, OnCollision::Overwrite)
    };
    assert_eq!(over("a: 1\n\nb: 2\n", "", 2, "a: 5"), "\nb: 2\na: 5\n");
    assert_eq!(
        over("m:\n  a: 1\nz: 1\n", "m", 1, "a: 5"),
        "m:\n  a: 5\nz: 1\n"
    );
    assert_eq!(over("- a: 1\n  b: 2\n", "0", 0, "a: 5"), "- a: 5\n  b: 2\n");
    assert_eq!(over("- a: 1\n  b: 2\n", "0", 2, "a: 5"), "- b: 2\n  a: 5\n");
}

#[test]
fn a_list_item_with_several_rows_goes_under_a_key() {
    assert_eq!(
        mv("l:\n  - a: 1\n    b: 2\n  - 3\nm:\n  k: 1\n", "l.0", "m", 1),
        "l:\n  - 3\nm:\n  k: 1\n  l_0:\n    a: 1\n    b: 2\n"
    );
    assert_eq!(
        mv(
            "l:\n  - |\n    t\n  - 3\nm:\n  k:\n    x: 1\n",
            "l.0",
            "m.k",
            1
        ),
        "l:\n  - 3\nm:\n  k:\n    x: 1\n    l_0: |\n      t\n"
    );
}

/// The keys and comments of the rows at `parent`.
fn rows_at(src: &str, parent: &str) -> Vec<String> {
    let doc = AnyDocument::from_str_as(src, DocFormat::Yaml).unwrap();
    let tree = doc.project();
    let rows = &tree.node_at(&at(parent)).unwrap().children;
    rows.iter().map(|n| n.key.clone()).collect()
}

#[test]
fn a_comment_above_the_next_row_belongs_to_that_row() {
    let src = "b:\n  y: 2\n# about c\nc: 1\n";
    assert_eq!(rows_at(src, ""), ["b", "# about c", "c"]);
    assert_eq!(rows_at(src, "b"), ["y"]);
    let delete = |src: &str, p: &str| apply(src, Mutation::Delete { path: at(p) });
    let remark = |src: &str, p: &str| apply(src, Mutation::Remark { path: at(p) });
    assert_eq!(delete(src, "b"), "# about c\nc: 1\n");
    assert_eq!(mv(src, "b", "", 3), "# about c\nc: 1\nb:\n  y: 2\n");
    assert_eq!(comment(src, "b", 1), "b:\n  y: 2\n  # c\n# about c\nc: 1\n");
    // Two comments without a blank line between them are still two.
    let both = "b:\n  y: 2\n  # in b\n# about c\nc: 1\n";
    assert_eq!(rows_at(both, "b"), ["y", "# in b"]);
    assert_eq!(delete(both, "b"), "# about c\nc: 1\n");
    assert_eq!(delete(both, "b.1"), src);
    // With a blank line, at any depth, below a list, and at the end of the file.
    assert_eq!(
        delete("b:\n  y: 2\n\n# about c\nc: 1\n", "b"),
        "# about c\nc: 1\n"
    );
    let deep = "a:\n  b:\n    x: 1\n  # about c\n  c: 1\n# end\n";
    assert_eq!(rows_at(deep, "a"), ["b", "# about c", "c"]);
    assert_eq!(rows_at(deep, ""), ["a", "# end"]);
    for list in ["b:\n- 1\n", "b:\n  - 1\n", "b:\n- x: 1\n  y: 2\n"] {
        let src = format!("{list}# about c\nc: 1\n");
        assert_eq!(delete(&src, "b"), "# about c\nc: 1\n", "{src}");
    }
    let items = "- a: 1\n# about the second\n- b: 1\n";
    assert_eq!(delete(items, "0"), "# about the second\n- b: 1\n");
    // A commented-out last row stays where it was.
    for (src, row) in [
        ("b:\n- 1\n- x: 1\n  y: 2\nc: 1\n", "b.1"),
        ("b:\n  x: 1\n# low\n  y: 2\nc: 1\n", "b.y"),
    ] {
        let out = remark(src, row);
        assert_eq!(rows_at(&out, ""), ["b", "c"], "{out}");
    }
    let out = remark("b:\n- 1\n- 2\nc: 1\n", "b.1");
    assert_eq!(remark(&out, "b.1"), "b:\n- 1\n- 2\nc: 1\n");
}

#[test]
fn a_comment_put_at_the_end_of_a_list_stays_in_the_list() {
    let src = "b:\n- 1\n- 2\nc: 1\n";
    let out = comment(src, "b", 2);
    assert_eq!(out, "b:\n- 1\n- 2\n  # c\nc: 1\n");
    assert_eq!(rows_at(&out, "b"), ["[0]", "[1]", "# c"]);
    assert_eq!(comment(src, "b", 1), "b:\n- 1\n# c\n- 2\nc: 1\n");
}

#[test]
fn a_comment_never_becomes_part_of_the_text_above_it() {
    let src = "a: |\n  t\nb: 1\n    # note\n\n      # more\nc: 1\n";
    let kept = "a: |\n  t\n# note\n\n# more\nc: 1\n";
    assert_eq!(delete(src, "b"), kept);
    assert_eq!(mv(src, "b", "", 5), format!("{kept}b: 1\n"));
    // In a nested list, and at the end of the file.
    assert_eq!(
        delete("l:\n  - >-\n    t\n  - 1\n      # note", "l.1"),
        "l:\n  - >-\n    t\n  # note"
    );
    // The text is deeper than the row that goes.
    assert_eq!(
        delete("a:\n  b: |\n    t\nc: 1\n     # note\n", "c"),
        "a:\n  b: |\n    t\n# note\n"
    );
    // A new text above the comment.
    let src = "b: 1\n    # note\nc: 1\n";
    assert_eq!(
        insert(src, "", 1, "n: |\n  t\n"),
        "b: 1\nn: |\n  t\n# note\nc: 1\n"
    );
    let replace = Mutation::Replace {
        path: at("b"),
        fragment: "b: |\n  t\n".into(),
    };
    assert_eq!(apply(src, replace), "b: |\n  t\n# note\nc: 1\n");
    assert_eq!(
        insert_over(
            "b: 1\n    # note\nc: 1\nd: 1\n",
            "",
            1,
            "d: |\n  t\n",
            OnCollision::Overwrite
        ),
        "b: 1\nd: |\n  t\n# note\nc: 1\n"
    );
    // Where it stays a comment, it stays in its place.
    assert_eq!(delete(src, "c"), "b: 1\n    # note\n");
    assert_eq!(
        delete("a: 1\nb: 1\n    # note\n", "b"),
        "a: 1\n    # note\n"
    );
}

/// Random files with comments indented deeper than the row above them.
#[test]
fn an_edit_beside_a_deep_comment_keeps_every_value() {
    /// The value of every row, by its text.
    fn values(src: &str) -> Vec<(String, String)> {
        fn walk(n: &Node, out: &mut Vec<(String, String)>) {
            if n.children.is_empty() {
                let kind = if matches!(n.kind, NodeKind::Comment(_)) {
                    "#"
                } else {
                    ""
                };
                let text = n.value.clone().unwrap_or_default();
                let text: Vec<&str> = text.split_whitespace().collect();
                out.push((kind.into(), text.join(" ")));
            }
            n.children.iter().for_each(|c| walk(c, out));
        }
        let doc = AnyDocument::from_str_as(src, DocFormat::Yaml).unwrap();
        let mut out = Vec::new();
        walk(&doc.project().root, &mut out);
        out
    }
    let mut rng = Rng(0x2f0e_11d5);
    let mut done = 0;
    for _ in 0..3000 {
        let n = 2 + rng.below(4);
        let list = rng.one_in(2);
        let mut src = String::new();
        for i in 0..n {
            let head = if list { "-".into() } else { format!("k{i}:") };
            let value = match rng.below(4) {
                0 => format!(" {i}\n"),
                1 => format!(" |\n   t{i}\n"),
                2 => format!(" >-\n  t{i}\n\n"),
                _ if list => format!("\n  - |\n    t{i}\n"),
                _ => format!("\n  x: |\n    t{i}\n"),
            };
            src.push_str(&format!("{head}{value}"));
            while rng.one_in(2) {
                let deep = if value.contains(['|', '>']) {
                    rng.below(2)
                } else {
                    rng.below(7)
                };
                src.push_str(&format!("{}# c{}\n", " ".repeat(deep), rng.below(1000)));
            }
        }
        let tree = AnyDocument::from_str_as(&src, DocFormat::Yaml)
            .unwrap()
            .project();
        let rows: Vec<_> = tree.root.children.iter().collect();
        let row = rows[rng.below(rows.len())];
        if matches!(row.kind, NodeKind::Comment(_)) {
            continue;
        }
        let edit = match rng.below(3) {
            0 => Mutation::Delete {
                path: row.path.clone(),
            },
            1 => Mutation::Insert {
                target: Target {
                    parent: Vec::new(),
                    index: rng.below(rows.len() + 1),
                },
                fragment: if list {
                    "- |\n  new\n"
                } else {
                    "new: |\n  new\n"
                }
                .into(),
                on_collision: OnCollision::Cancel,
                suggested_key: None,
            },
            _ => Mutation::Move {
                sources: vec![row.path.clone()],
                target: Target {
                    parent: Vec::new(),
                    index: rng.below(rows.len() + 1),
                },
                on_collision: OnCollision::Cancel,
            },
        };
        let is_delete = matches!(edit, Mutation::Delete { .. });
        let context = format!("{edit:?}\n{src}");
        let out = apply(&src, edit);
        let (before, after) = (values(&src), values(&out));
        let words = |v: &[(String, String)]| {
            let mut w: Vec<(bool, String)> = v
                .iter()
                .flat_map(|(k, t)| {
                    t.split_whitespace()
                        .filter(|w| !["#", "|", ">-", "new"].contains(w))
                        .map(move |w| (k == "#", w.to_string()))
                })
                .collect();
            w.sort();
            w
        };
        let (before, after) = (words(&before), words(&after));
        if is_delete {
            assert!(after.iter().all(|w| before.contains(w)), "{context}\n{out}");
        } else {
            assert_eq!(before, after, "{context}\n{out}");
        }
        done += 1;
    }
    assert!(done > 1500, "{done}");
}

/// Every row of random files, deleted on its own: the comments that go are the ones
/// indented deeper than the row, up to the next line that is not.
#[test]
fn a_deleted_row_takes_only_the_comments_inside_it() {
    fn paths(node: &Node, out: &mut Vec<(Path, usize)>) {
        for n in &node.children {
            if !matches!(n.kind, NodeKind::Comment(_)) {
                out.push((n.path.clone(), n.text_range.start));
                paths(n, out);
            }
        }
    }
    let mut rng = Rng(0x3c6e_f372);
    let (mut deleted, mut kept_below) = (0, 0);
    for _ in 0..1500 {
        let src = Gen::document(DocFormat::Yaml, 1 + rng.below(1 << 60) as u64);
        let doc = AnyDocument::from_str_as(&src, DocFormat::Yaml).unwrap();
        let mut rows = Vec::new();
        paths(&doc.project().root, &mut rows);
        for (path, start) in rows {
            let span = doc.node_text_spans(&path);
            let Some(&(from, _)) = span.first() else {
                continue;
            };
            let line = src[..from].rfind('\n').map_or(0, |i| i + 1);
            // Rows on a dash's line, in a flow collection, or read-only.
            if !src[line..from].trim().is_empty() || src[line..start.max(line)].contains('{') {
                continue;
            }
            let mut doc = AnyDocument::from_str_as(&src, DocFormat::Yaml).unwrap();
            let Ok(out) = doc.apply(Mutation::Delete { path: path.clone() }) else {
                continue;
            };
            let indent = |l: &str| l.len() - l.trim_start().len();
            let lines: Vec<&str> = src[line..].lines().collect();
            let list = lines[0].trim_end().ends_with(':');
            let deeper = |l: &str| indent(l) > indent(lines[0]);
            let inside = |l: &str| {
                l.trim().is_empty()
                    || l.trim_start().starts_with("# c")
                    || deeper(l)
                    || list && indent(l) == indent(lines[0]) && l.trim_start().starts_with('-')
            };
            let end = (1..lines.len()).find(|&i| !inside(lines[i]));
            let below = lines[1..end.unwrap_or(lines.len())].iter().rev();
            // Right above the next row, and not indented like the inside of this one.
            let below = below.take_while(|l| {
                l.trim().is_empty() || l.trim_start().starts_with("# c") && !deeper(l)
            });
            for next in below.filter(|l| !l.trim().is_empty()) {
                kept_below += 1;
                let id = common::ids(next);
                assert!(
                    common::ids(&out).contains(&id[0]),
                    "{path:?} took {next}\n{src}\n---\n{out}"
                );
            }
            deleted += 1;
        }
    }
    assert!(deleted > 5000 && kept_below > 500, "{deleted} {kept_below}");
}
