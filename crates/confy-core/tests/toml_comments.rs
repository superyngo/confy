//! TOML comments and the rows they belong to: moving, deleting and commenting out.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, Mutation, OnCollision, Target};
use confy_core::model::node::{Node, NodeKind, Path, Seg};

mod common;
use common::Gen;

fn path(p: &str) -> Path {
    let seg = |s: &str| match s.parse() {
        Ok(i) => Seg::Index(i),
        Err(_) => Seg::Key(s.into()),
    };
    p.split('/').filter(|s| !s.is_empty()).map(seg).collect()
}

fn apply(src: &str, m: Mutation) -> Result<String, String> {
    let mut doc = AnyDocument::from_str_as(src, DocFormat::Toml).unwrap();
    doc.apply(m).map_err(|e| {
        assert_eq!(doc.serialize(), src, "a refused edit changes nothing");
        e.to_string()
    })
}

fn move_to(src: &str, from: &str, parent: &str, index: usize) -> Result<String, String> {
    apply(
        src,
        Mutation::Move {
            sources: vec![path(from)],
            target: Target {
                parent: path(parent),
                index,
            },
            on_collision: OnCollision::Rename,
        },
    )
}

fn delete(src: &str, at: &str) -> String {
    apply(src, Mutation::Delete { path: path(at) }).unwrap()
}

fn remark(src: &str, at: &str) -> String {
    apply(src, Mutation::Remark { path: path(at) }).unwrap()
}

const GROUP: &str = "x = 0
[[g]] # head
# note
a = 1 # eol
# about b
b = 2
[g.sub] # sub
# in sub
c = 3
# last

[t]
z = 1
";

#[test]
fn a_group_entry_leaves_its_group_with_its_comments() {
    let rows =
        "# head\n# note\na = 1 # eol\n# about b\nb = 2\n# sub\n# in sub\nsub.c = 3\n# last\n";
    assert_eq!(
        move_to(GROUP, "g/0", "", 0).unwrap(),
        format!("{rows}x = 0\n[t]\nz = 1\n")
    );
    assert_eq!(
        move_to(GROUP, "g/0", "t", 1).unwrap(),
        format!("x = 0\n[t]\nz = 1\n{rows}")
    );
    let doc = AnyDocument::from_str_as(GROUP, DocFormat::Toml).unwrap();
    assert_eq!(doc.serialize_fragment_relative(&path("g/0")), rows);
}

#[test]
fn comments_keep_their_place_before_a_header() {
    // Right above `[u]`, `# last` would become a comment about `[u]`.
    let src = "[t]\nz = 1\n[u]\nx = 1\n[[g]]\na = 1\n# last\n";
    assert_eq!(
        move_to(src, "g/0", "t", 1).unwrap(),
        "[t]\nz = 1\na = 1\n# last\n\n[u]\nx = 1\n"
    );
    let src = "[[h]]\nx = 1\n[[g]] # head\na = 1\n[g.s] # sub\nb = 1\n# last\n";
    assert_eq!(
        move_to(src, "g/0", "h", 0).unwrap(),
        "[[h]] # head\na = 1\n[h.s] # sub\nb = 1\n# last\n\n[[h]]\nx = 1\n"
    );
}

#[test]
fn a_group_entry_of_only_comments_leaves_them() {
    let src = "x = 1\n[[g]]\n# note\n";
    assert_eq!(move_to(src, "g/0", "", 1).unwrap(), "x = 1\n# note\n");
}

#[test]
fn comments_are_refused_where_they_cannot_go() {
    let inline = "comment cannot go into an inline table";
    for (src, from, to) in [
        ("l = [1]\n[[g]]\n# note\na = 1\n", "g/0", "l"),
        ("l = [\n  1,\n]\n[[g]]\na = 1 # c\n", "g/0", "l"),
        ("t = { x = 1 }\n[[g]]\n# note\na = 1\n", "g/0", "t"),
        ("t = { x = 1 }\na = 1 # c\n", "a", "t"),
    ] {
        let e = move_to(src, from, to, 1).unwrap_err();
        assert!(e.contains(inline), "{e}");
    }
    let src = "a = [\n  1, # one\n  2 # two\n]\nb = [5]\n";
    for from in ["a/0", "a/1"] {
        let e = move_to(src, from, "b", 0).unwrap_err();
        assert!(
            e.contains("comment cannot go into an array on one line"),
            "{e}"
        );
    }
}

#[test]
fn an_array_elements_comment_goes_with_it() {
    let src = "a = [\n  6, # six\n  7, # seven\n  # own\n  8 # eight\n]\nb = [\n  1,\n]\n";
    assert_eq!(delete(src, "a/0"), src.replace("  6, # six\n", ""));
    assert_eq!(delete(src, "a/1"), src.replace("  7, # seven\n", ""));
    assert_eq!(
        delete(src, "a/3"),
        "a = [\n  6, # six\n  7, # seven\n  # own\n]\nb = [\n  1,\n]\n"
    );
    assert_eq!(
        move_to(src, "a/1", "b", 1).unwrap(),
        "a = [\n  6, # six\n  # own\n  8 # eight\n]\nb = [\n  1,\n  7, # seven\n]\n"
    );
    assert_eq!(
        move_to(src, "a/1", "a", 0).unwrap(),
        "a = [\n  7, # seven\n  6, # six\n  # own\n  8 # eight\n]\nb = [\n  1,\n]\n"
    );
    assert!(move_to(src, "a/1", "", 0)
        .unwrap()
        .starts_with("a_1 = 7 # seven\na = [\n  6, # six\n  # own\n"));
    let doc = AnyDocument::from_str_as(src, DocFormat::Toml).unwrap();
    assert_eq!(doc.serialize_fragment_relative(&path("a/1")), "7 # seven\n");
}

#[test]
fn a_shared_lines_comment_belongs_to_its_last_element() {
    let src = "a = [\n  1, 2, # both\n  # own\n  3,\n]\n";
    assert_eq!(delete(src, "a/0"), "a = [\n  2, # both\n  # own\n  3,\n]\n");
    assert_eq!(delete(src, "a/1"), "a = [\n  1,\n  # own\n  3,\n]\n");
}

#[test]
fn an_unpacked_element_keeps_its_comment() {
    let src = "t = [\n  { a = 1, c = 1 }, # one\n  { b = 2 } # two\n]\n";
    assert!(move_to(src, "t/0", "", 0)
        .unwrap()
        .starts_with("# one\na = 1\nc = 1\nt = ["));
    assert_eq!(
        move_to(src, "t/1", "", 0).unwrap(),
        "# two\nb = 2\nt = [\n  { a = 1, c = 1 }, # one\n]\n"
    );
}

#[test]
fn a_multi_line_element_comments_out_and_back() {
    let src = "a = [\n  1,\n  [\n    2, # two\n\n    3\n  ], # end\n  \"\"\"x\ny\n  z\n\"\"\"\n]\n";
    let off = remark(src, "a/1");
    assert_eq!(
        off,
        "a = [\n  1,\n  # [\n  #   2, # two\n#\n  #   3\n  # ], # end\n  \"\"\"x\ny\n  z\n\"\"\"\n]\n"
    );
    assert_eq!(remark(&off, "a/1"), src);
    let off = remark(src, "a/2");
    assert_eq!(remark(&off, "a/2"), src);
}

#[test]
fn commenting_out_an_element_leaves_its_line_neighbours() {
    let src = "a = [\n  1, 2, 3, # c\n]\n";
    assert_eq!(remark(src, "a/0"), "a = [\n  # 1,\n  2, 3, # c\n]\n");
    assert_eq!(remark(src, "a/1"), "a = [\n  1,\n  # 2,\n  3, # c\n]\n");
    assert_eq!(remark(src, "a/2"), "a = [\n  1, 2,\n  # 3, # c\n]\n");
    let src = "a = [1,\n  2]\n";
    assert_eq!(remark(src, "a/0"), "a = [# 1,\n  2]\n");
    assert_eq!(remark(src, "a/1"), "a = [1,\n  # 2\n]\n");
    let src = "a = [\r\n  [\r\n    1\r\n  ], 2,\r\n]\r\n";
    assert_eq!(
        remark(src, "a/0"),
        "a = [\r\n  # [\r\n  #   1\r\n  # ],\r\n  2,\r\n]\r\n"
    );
    let src = "a = [\r\n  # 1,\r\n  # 2,\r\n  3,\r\n]\r\n";
    assert_eq!(remark(src, "a/0"), src.replace("# ", ""));
}

/// Every array element that has its lines to itself, in random documents.
#[test]
fn random_elements_comment_out_and_back() {
    fn elements(n: &Node, out: &mut Vec<Path>) {
        for c in &n.children {
            if matches!(n.kind, NodeKind::Array) && !matches!(c.kind, NodeKind::Comment(_)) {
                out.push(c.path.clone());
            }
            elements(c, out);
        }
    }
    let mut done = 0;
    for seed in 1..150 {
        let src = Gen::document(DocFormat::Toml, seed);
        let mut doc = AnyDocument::from_str_as(&src, DocFormat::Toml).unwrap();
        let mut paths = Vec::new();
        elements(&doc.project().root, &mut paths);
        let rows = |d: &AnyDocument, p: &[Seg]| {
            let root = d.project();
            root.node_at(&p[..p.len() - 1]).unwrap().children.len()
        };
        for p in paths {
            doc.replace_from_str(&src).unwrap();
            let before = rows(&doc, &p);
            if doc.apply(Mutation::Remark { path: p.clone() }).is_err() {
                continue;
            }
            let off = doc.serialize();
            // Beside another comment it becomes a part of that one, and an element
            // that shares a line gets a new one.
            if rows(&doc, &p) != before || off.lines().count() != src.lines().count() {
                continue;
            }
            doc.apply(Mutation::Remark { path: p.clone() })
                .unwrap_or_else(|e| panic!("{e}\n{src}\n{p:?}\n{off}"));
            assert_eq!(doc.serialize(), src, "{p:?}\n{off}");
            done += 1;
        }
    }
    assert!(done > 100, "{done}");
}

#[test]
fn number_like_keys_open_and_edit() {
    let src = "0e0 = 1\n0.0 = 0E2 # z\n[0.1.0]\nx = 1\n[1.0x]\ny = { 0.0 = 2 }\n";
    let doc = AnyDocument::from_str_as(src, DocFormat::Toml).unwrap();
    assert_eq!(doc.serialize(), src);
    let tree = doc.project();
    let at = |keys: &[&str]| {
        let p: Path = keys.iter().map(|k| Seg::Key((*k).into())).collect();
        tree.node_at(&p)
            .map(|n| n.value.clone().unwrap_or_default())
    };
    assert_eq!(at(&["0", "0"]).as_deref(), Some("0E2"));
    assert_eq!(at(&["0", "1", "0", "x"]).as_deref(), Some("1"));
    assert_eq!(at(&["1", "0x", "y", "0", "0"]).as_deref(), Some("2"));

    let key = |k: &str| Seg::Key(k.into());
    let new = apply(
        src,
        Mutation::Replace {
            path: vec![key("0e0")],
            fragment: "0e0 = 5\n".into(),
        },
    );
    assert_eq!(new.unwrap(), src.replace("0e0 = 1", "0e0 = 5"));
    let new = apply(
        src,
        Mutation::Delete {
            path: vec![key("0e0")],
        },
    );
    assert_eq!(new.unwrap(), src.replace("0e0 = 1\n", ""));
}

#[test]
fn a_new_last_element_leaves_the_comment_above_it() {
    let add = |src: &str, text: &str| {
        let target = Target {
            parent: path("a"),
            index: 9,
        };
        let m = Mutation::Insert {
            target,
            fragment: text.into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        };
        apply(src, m).unwrap()
    };
    let src = "a = [\n  1, # one\n]\n";
    assert_eq!(add(src, "9"), "a = [\n  1, # one\n  9,\n]\n");
    assert_eq!(add(src, "9 # n"), "a = [\n  1, # one\n  9, # n\n]\n");
    assert_eq!(add("a = [ 1, ]\n", "9"), "a = [ 1, 9, ]\n");
    assert_eq!(
        add("a = [1, # one\n]\n", "9 # n"),
        "a = [1, # one\n  9, # n\n]\n"
    );
}
