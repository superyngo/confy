//! TOML comments and the rows they belong to: moving, deleting and commenting out.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{
    ConfigDocument, DocFormat, KindTarget, Mutation, OnCollision, Target,
};
use confy_core::model::node::{Node, NodeKind, Path, Seg};

mod common;
use common::{Gen, Rng};
use std::collections::HashMap;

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

fn insert(src: &str, parent: &str, index: usize, text: &str) -> Result<String, String> {
    let m = Mutation::Insert {
        target: Target {
            parent: path(parent),
            index,
        },
        fragment: text.into(),
        on_collision: OnCollision::Cancel,
        suggested_key: None,
    };
    apply(src, m)
}

const TWO: &str = "[a]\nx = 1\n# about b\n[b]\ny = 2\n";

#[test]
fn a_comment_touching_the_next_header_is_not_the_sections_own() {
    let rest = "# about b\n[b]\ny = 2\n";
    assert_eq!(delete(TWO, "a"), rest);
    let spaced = "[a]\nx = 1\n# last\n\n  # about b\n  # more\n  [b]\n";
    assert_eq!(delete(spaced, "a"), "  # about b\n  # more\n  [b]\n");
    assert_eq!(
        delete("[a]\r\nx = 1\r\n# b\r\n[b]\r\n", "a"),
        "# b\r\n[b]\r\n"
    );
    assert_eq!(
        move_to(TWO, "a", "", 9).unwrap(),
        format!("{rest}[a]\nx = 1\n")
    );
    let doc = AnyDocument::from_str_as(TWO, DocFormat::Toml).unwrap();
    assert_eq!(doc.serialize_fragment_relative(&path("a")), "[a]\nx = 1\n");
    assert_eq!(doc.node_text_spans(&path("a")), [(0, 10)]);
    let m = Mutation::SetTrailingBlankLines {
        path: path("a"),
        n: 1,
    };
    assert_eq!(apply(TWO, m).unwrap(), format!("[a]\nx = 1\n\n{rest}"));
    let m = Mutation::Replace {
        path: path("a"),
        fragment: "[a]\nx = 9\n".into(),
    };
    assert_eq!(apply(TWO, m).unwrap(), TWO.replace("x = 1", "x = 9"));
    let inline = |src: &str, at: &str, to| {
        let m = Mutation::ConvertKind {
            path: path(at),
            target: to,
        };
        apply(src, m).unwrap()
    };
    assert_eq!(
        inline(TWO, "a", KindTarget::TableInline),
        format!("a = {{ x = 1 }}\n{rest}")
    );
    assert_eq!(
        inline(&TWO.replace("[a]", "[[a]]"), "a", KindTarget::ArrayInline),
        format!("a = [{{ x = 1 }}]\n{rest}")
    );
}

#[test]
fn a_commented_out_section_stays_apart_from_the_comment_below() {
    let off = remark(TWO, "a");
    assert_eq!(off, "# [a]\n# x = 1\n\n# about b\n[b]\ny = 2\n");
    assert_eq!(remark(&off, "0"), TWO.replace("1\n", "1\n\n"));
    let spaced = TWO.replace("1\n", "1\n\n\n").replace('\n', "\r\n");
    let off = remark(&spaced, "a");
    assert_eq!(remark(&off, "0"), spaced);
}

#[test]
fn a_comment_shown_under_a_section_goes_with_it() {
    let sub = "[a]\nx = 1\n# about s\n[a.s]\ny = 1\n# about b\n[b]\n";
    assert_eq!(delete(sub, "a"), "# about b\n[b]\n");
    let apart = "[a]\nx = 1\n[b]\nz = 1\n# about s\n[a.s]\ny = 1\n";
    assert_eq!(delete(apart, "a"), "[b]\nz = 1\n");
    assert_eq!(delete(apart, "b"), apart.replace("[b]\nz = 1\n", ""));
    assert_eq!(
        move_to(apart, "a", "b", 9).unwrap(),
        "[b]\nz = 1\n[b.a]\nx = 1\n# about s\n[b.a.s]\ny = 1\n"
    );
    assert_eq!(delete("a.x = 1\n# about b\n[a.b]\n[t]\n", "a"), "[t]\n");
}

#[test]
fn a_group_entry_leaves_the_comment_about_the_next_one() {
    let src = "[[g]]\nx = 1\n# about 2\n[[g]]\nx = 2\n# about t\n[t]\n";
    assert_eq!(
        delete(src, "g/0"),
        "# about 2\n[[g]]\nx = 2\n# about t\n[t]\n"
    );
    assert_eq!(delete(src, "g"), "# about t\n[t]\n");
    assert_eq!(
        move_to(src, "g/0", "g", 9).unwrap(),
        "# about 2\n[[g]]\nx = 2\n[[g]]\nx = 1\n# about t\n[t]\n"
    );
    let last = src.replace("x = 1\n", "x = 1\n# last\n\n");
    assert!(move_to(&last, "g/0", "g", 9)
        .unwrap()
        .ends_with("x = 1\n# last\n\n# about t\n[t]\n"));
}

/// A `[[g]]` group, `a.x = 1` and the `p` of `[p.q]` are gone with their last row.
#[test]
fn a_row_moves_out_to_just_before_its_own_table() {
    for (src, from, index, want) in [
        ("[[g]]\nx = 1\n[t]\n", "g/0", 0, "x = 1\n[t]\n"),
        ("[[g]]\nx = 1\n[t]\n", "g/0", 1, "x = 1\n[t]\n"),
        ("k = 1\na.x = 1\nm = 2\n", "a/x", 1, "k = 1\nx = 1\nm = 2\n"),
        ("a.x = 1\n[t]\n", "a/x", 0, "x = 1\n[t]\n"),
        ("[p.q]\n[t]\n", "p/q", 0, "[q]\n[t]\n"),
        (
            "a.x = 1\nk = 1\na.y = 2\n",
            "a/x",
            0,
            "x = 1\nk = 1\na.y = 2\n",
        ),
        (
            "a.x = 1\na.y = 2\nk = 1\n",
            "a/x",
            0,
            "x = 1\na.y = 2\nk = 1\n",
        ),
        ("# c\n[[g]]\nx = 1\n[t]\n", "g/0", 0, "x = 1\n# c\n[t]\n"),
        ("# c\n[[g]]\nx = 1\n[t]\n", "g/0", 1, "# c\nx = 1\n[t]\n"),
        (
            "[[g]]\nx = 1\n# 2\n[[g]]\n",
            "g/0",
            0,
            "x = 1\n# 2\n[[g]]\n",
        ),
    ] {
        assert_eq!(move_to(src, from, "", index).as_deref(), Ok(want), "{src}");
    }
    assert!(move_to("[[g]]\nx = 1\n[t]\n", "g/0", "", 2).is_err());
}

#[test]
fn a_key_never_lands_in_a_section_of_a_dotted_table() {
    let src = "a.x = 1\n# about b\n[a.b]\ny = 2\n[t]\nz = 2\n";
    let put = |new: &str| src.replace("# about b", &format!("{new}# about b"));
    assert_eq!(insert(src, "", 1, "n = 1").unwrap(), put("n = 1\n"));
    assert_eq!(insert(src, "", 1, "y = 1").unwrap(), put("y = 1\n"));
    assert_eq!(
        insert(src, "", 1, "n = 1\no = 1").unwrap(),
        put("n = 1\no = 1\n")
    );
    assert_eq!(
        insert(src, "", 1, "n = 1\n# n").unwrap(),
        put("n = 1\n# n\n\n")
    );
    assert_eq!(
        move_to(src, "t/z", "", 1).unwrap(),
        put("z = 2\n").replace("[t]\nz = 2\n", "[t]\n")
    );
    assert!(insert(src, "", 2, "n = 1").is_err());
    // Into the dotted table itself, before its comment.
    let src = "d.x = 1\n[b]\n# about e\n[d.e]\n";
    assert_eq!(
        insert(src, "d", 1, "n = 1").unwrap(),
        "d.x = 1\nd.n = 1\n[b]\n# about e\n[d.e]\n"
    );
}

/// `[a.h]` above `[a]`: the keys of `a` start at its own header.
#[test]
fn rows_put_into_a_table_below_its_own_sub_table_stay_in_it() {
    let top = "[b]\nz = 3\n# about h\n[a.h]\nq = 1\n";
    let src = format!("{top}# about a\n[a]\nx = 1\ny = 2\n[a.t]\nr = 1\n");
    // The rows of `a`: `# about h`, `h`, `x`, `y`, `t`.
    let keys = |body: &str| format!("{top}# about a\n[a]\n{body}[a.t]\nr = 1\n");
    for (index, body) in [
        (0, "n = 9\nx = 1\ny = 2\n"),
        (1, "n = 9\nx = 1\ny = 2\n"),
        (2, "n = 9\nx = 1\ny = 2\n"),
        (3, "x = 1\nn = 9\ny = 2\n"),
        (4, "x = 1\ny = 2\nn = 9\n"),
        (9, "x = 1\ny = 2\nn = 9\n"),
    ] {
        assert_eq!(insert(&src, "a", index, "n = 9").unwrap(), keys(body));
    }
    for (index, body) in [
        (0, "n = 9\nm = 8\nx = 1\ny = 2\n"),
        (3, "x = 1\nn = 9\nm = 8\ny = 2\n"),
    ] {
        assert_eq!(
            insert(&src, "a", index, "n = 9\nm = 8").unwrap(),
            keys(body)
        );
    }
    assert_eq!(
        move_to(&src, "a/y", "a", 2).unwrap(),
        keys("y = 2\nx = 1\n")
    );
    // A table never takes the keys of `a`.
    let new = "[a.n]\nm = 9\n";
    let before = |line: &str| src.replacen(line, &format!("{new}{line}"), 1);
    for (index, line) in [
        (0, "# about h\n"),
        (2, "# about a\n"),
        (3, "[a.t]\n"),
        (4, "[a.t]\n"),
    ] {
        assert_eq!(
            insert(&src, "a", index, "[n]\nm = 9").unwrap(),
            before(line)
        );
    }
    assert_eq!(
        insert(&src, "a", 9, "[n]\nm = 9").unwrap(),
        format!("{src}{new}")
    );
    // A table put before `a` goes above all of it.
    let row = "[c]\nw = 4\n[a.h]\nq = 1\n# about a\n[a]\nx = 1\n";
    assert_eq!(
        insert(row, "", 1, "[n]\nm = 9").unwrap(),
        row.replace("[a.h]", "[n]\nm = 9\n[a.h]")
    );
    // No keys yet, and inside a `[[g]]` entry.
    assert_eq!(
        insert("[a.h]\nq = 1\n[a]\n", "a", 1, "n = 9").unwrap(),
        "[a.h]\nq = 1\n[a]\nn = 9\n"
    );
}

/// `d` has dotted keys and sections: a section put into it has its name once.
#[test]
fn a_table_put_into_a_dotted_table_with_sections_is_named_once() {
    let src = "d.x = 1\n[d.e]\ny = 1\n[d.f]\nz = 1\n";
    let put = |src: &str, parent: &str, text: &str| insert(src, parent, 9, text).unwrap();
    assert_eq!(
        put(src, "d", "[n]\nq = 1\n[n.s]\nr = 1"),
        format!("{src}[d.n]\nq = 1\n[d.n.s]\nr = 1\n")
    );
    assert_eq!(
        put(src, "d", "[[n]]\nq = 1"),
        format!("{src}[[d.n]]\nq = 1\n")
    );
    assert_eq!(
        move_to(src, "d/f", "d", 1).unwrap(),
        "d.x = 1\n[d.f]\nz = 1\n[d.e]\ny = 1\n"
    );
    let deep = "[a]\nd.k.x = 1\n[a.d.k.e]\ny = 1\n";
    assert_eq!(
        put(deep, "a/d/k", "[n]\nq = 1"),
        format!("{deep}[a.d.k.n]\nq = 1\n")
    );
    assert_eq!(
        put(deep, "a/d/k", "n = 1"),
        deep.replace("x = 1\n", "x = 1\nd.k.n = 1\n")
    );
}

fn comment(src: &str, parent: &str, index: usize) -> String {
    let m = Mutation::InsertComment {
        target: Target {
            parent: path(parent),
            index,
        },
        text: "# new".into(),
    };
    apply(src, m).unwrap()
}

/// Touching a header, a comment belongs to the parent of that header; with a blank
/// line below it, to the section above.
#[test]
fn a_comment_put_into_a_table_is_that_tables() {
    let put = |src: &str, line: &str, text: &str| src.replacen(line, &format!("{text}{line}"), 1);
    let two = "[a]\nx = 1\n[a.s]\ny = 1\n[a.t]\nz = 1\n[b]\nw = 1\n";
    for (index, line, text) in [
        (0, "x = 1\n", "# new\n"),
        (1, "[a.s]\n", "# new\n\n"),
        (2, "[a.t]\n", "# new\n"),
        (3, "[a.s]\n", "# new\n\n"),
    ] {
        assert_eq!(comment(two, "a", index), put(two, line, text));
    }
    assert_eq!(comment(two, "a/s", 1), put(two, "[a.t]\n", "# new\n\n"));
    // With `# about s` above `[a.s]`: beside it, it becomes a part of that comment.
    let about = put(two, "[a.s]\n", "# about s\n");
    for (index, line, text) in [
        (1, "# about s\n", "# new\n"),
        (2, "[a.s]\n", "# new\n"),
        (9, "# about s\n", "# new\n\n"),
    ] {
        assert_eq!(comment(&about, "a", index), put(&about, line, text));
    }
    // The comment below is about the next section.
    assert_eq!(comment(TWO, "a", 1), put(TWO, "# about b\n", "# new\n\n"));
    assert_eq!(
        insert(TWO, "a", 1, "k = 1\n# new").unwrap(),
        put(TWO, "# about b\n", "k = 1\n# new\n\n")
    );
    // Without a header of its own, and with one below a sub-table.
    let none = "[b]\nw = 1\n[a.s]\ny = 1\n[a.t]\nz = 1\n";
    for (index, line) in [(0, "[a.s]\n"), (1, "[a.t]\n"), (9, "[a.t]\n")] {
        assert_eq!(comment(none, "a", index), put(none, line, "# new\n"));
    }
    let late = "[b]\nw = 1\n[a.h]\nq = 1\n[a]\nx = 1\n";
    assert_eq!(comment(late, "a", 0), put(late, "[a.h]\n", "# new\n"));
    assert_eq!(comment(late, "a", 1), put(late, "x = 1\n", "# new\n"));
    assert_eq!(comment(late, "a", 2), format!("{late}# new\n"));
    // `[a.s.u]` has no header of a child of `a`.
    let deep = "[a]\nx = 1\n[a.r]\ny = 1\n[a.s.u]\nz = 1\n";
    assert_eq!(comment(deep, "a", 2), put(deep, "[a.r]\n", "# new\n\n"));
    let src = "# m\nk = 1\n[a]\nx = 1\n[a.s]\ny = 1\n[a.t]\nz = 1\n";
    assert_eq!(
        move_to(src, "0", "a", 2).unwrap(),
        put(&src[4..], "[a.t]\n", "# m\n")
    );
}

#[test]
fn a_comment_above_a_sub_table_stays_with_it() {
    let src = "x = 1\n# about s\n[s]\ny = 1\n# about u\n[u]\nw = 1\n";
    let sub = "[a]\nx = 1\n# about s\n[a.s]\ny = 1\n# about u\n[a.u]\nw = 1\n";
    let put = |src: &str, line: &str, text: &str| src.replacen(line, &format!("{text}{line}"), 1);
    for index in [1, 2] {
        let key = put(src, "# about s\n", "k = 1\n");
        assert_eq!(insert(src, "", index, "k = 1").unwrap(), key);
        let table = put(src, "# about s\n", "[n]\nq = 1\n");
        assert_eq!(insert(src, "", index, "[n]\nq = 1").unwrap(), table);
    }
    // `# new` touching `[p.q]` would be a comment of `p`.
    let own = "k = 1\n[p.q]\n";
    assert_eq!(comment(own, "", 1), "k = 1\n# new\n\n[p.q]\n");
    assert!(insert(src, "", 0, "[n]\nq = 1").is_err());
    assert!(insert(src, "", 3, "k = 1").is_err());
    for index in [1, 2, 3, 9] {
        let key = put(sub, "# about s\n", "k = 1\n");
        assert_eq!(insert(sub, "a", index, "k = 1").unwrap(), key);
    }
    for (index, line) in [
        (0, "# about s\n"),
        (2, "# about s\n"),
        (3, "# about u\n"),
        (4, "# about u\n"),
    ] {
        let table = put(sub, line, "[a.n]\nq = 1\n");
        assert_eq!(insert(sub, "a", index, "[n]\nq = 1").unwrap(), table);
    }
    assert_eq!(
        insert(sub, "a", 1, "k = 1\nm = 2").unwrap(),
        put(sub, "# about s\n", "k = 1\nm = 2\n")
    );
    // Put back in its own place, a table stays below its comment.
    for index in [2, 3] {
        let sub = sub.replace("# about u\n", "");
        assert_eq!(move_to(&sub, "a/s", "a", index).unwrap(), sub);
        let src = src.replace("# about u\n", "");
        assert_eq!(move_to(&src, "s", "", index).unwrap(), src);
    }
}

/// A document with a number for every value and comment, so each is one of a kind.
fn random_document(rng: &mut Rng) -> String {
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let mut out = String::new();
    let filler = |rng: &mut Rng, out: &mut String, n: &mut dyn FnMut() -> usize| {
        for _ in 0..rng.below(3) {
            match rng.below(4) {
                0 => out.push('\n'),
                1 => *out += &format!("# c{}\n\n", n()),
                _ => *out += &format!("# c{}\n", n()),
            }
        }
    };
    let dotted = rng.below(2) == 0;
    for _ in 0..rng.below(4) {
        filler(rng, &mut out, &mut next);
        let v = next();
        match rng.below(2) {
            0 if dotted => out += &format!("d.k{v} = {v}\n"),
            _ => out += &format!("k{v} = {v}\n"),
        }
    }
    let mut used = Vec::new();
    for _ in 0..2 + rng.below(5) {
        let header = [
            "[a]", "[a.s]", "[b]", "[p.q]", "[[g]]", "[g.s]", "[d.e]", "[[a.h]]",
        ][rng.below(8)];
        if used.contains(&header) && !header.starts_with("[[") {
            continue;
        }
        // Not TOML: `[g.s]` makes `g` a table.
        if header == "[[g]]" && used.contains(&"[g.s]") && !used.contains(&header) {
            continue;
        }
        used.push(header);
        filler(rng, &mut out, &mut next);
        out += &format!("{header}\n");
        for _ in 0..rng.below(3) {
            filler(rng, &mut out, &mut next);
            let v = next();
            out += &format!("k{v} = {v}\n");
        }
    }
    filler(rng, &mut out, &mut next);
    out
}

fn keys(path: &[Seg]) -> Vec<String> {
    path.iter()
        .filter_map(|s| match s {
            Seg::Key(k) => Some(k.clone()),
            Seg::Index(_) => None,
        })
        .collect()
}

/// The keys above every value and comment line, by its text.
fn owners(root: &Node) -> HashMap<String, Vec<String>> {
    fn walk(n: &Node, out: &mut HashMap<String, Vec<String>>) {
        for c in &n.children {
            let lines: Vec<String> = match (&c.kind, &c.value) {
                (NodeKind::Comment(t), _) => t
                    .lines()
                    .filter(|l| l.contains(|c: char| c.is_ascii_digit()))
                    .map(str::to_string)
                    .collect(),
                (NodeKind::Scalar(_), Some(v)) => vec![format!("={v}")],
                _ => vec![],
            };
            for line in lines {
                assert!(
                    out.insert(line.clone(), keys(&n.path)).is_none(),
                    "twice: {line}"
                );
            }
            walk(c, out);
        }
    }
    let mut out = HashMap::new();
    walk(root, &mut out);
    out
}

fn all_rows<'a>(n: &'a Node, out: &mut Vec<&'a Node>) {
    for c in &n.children {
        out.push(c);
        all_rows(c, out);
    }
}

/// Every comment line that touches a header from above, with that header's line and
/// its offset.
fn above_headers(src: &str) -> HashMap<&str, (&str, usize)> {
    let mut out = HashMap::new();
    let mut block = Vec::new();
    let mut at = 0;
    for line in src.split_inclusive('\n') {
        let text = line.trim_end();
        match text.chars().next() {
            Some('#') => block.push(text),
            Some('[') => out.extend(block.drain(..).map(|c| (c, (text, at)))),
            _ => block.clear(),
        }
        at += line.len();
    }
    out
}

#[test]
fn rows_outside_an_edit_keep_their_value_and_owner() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut done = [0usize; 6];
    let mut failures = Vec::new();
    for _ in 0..4_000 {
        let src = random_document(&mut rng);
        let Ok(doc) = AnyDocument::from_str_as(&src, DocFormat::Toml) else {
            continue;
        };
        let tree = doc.project();
        let mut rows = Vec::new();
        all_rows(&tree.root, &mut rows);
        if rows.is_empty() {
            continue;
        }
        let picked = rows[rng.below(rows.len())];
        let path = picked.path.clone();
        let mut parents: Vec<Path> = vec![vec![]];
        parents.extend(
            rows.iter()
                .filter(|r| matches!(r.kind, NodeKind::Table | NodeKind::ArrayOfTables))
                .map(|r| r.path.clone()),
        );
        let to = parents[rng.below(parents.len())].clone();
        let kind = rng.below(6);
        let m = match kind {
            0 => Mutation::Delete { path: path.clone() },
            1 => Mutation::Move {
                sources: vec![path.clone()],
                target: Target {
                    parent: to.clone(),
                    index: rng.below(6),
                },
                on_collision: OnCollision::Cancel,
            },
            2 => Mutation::Remark { path: path.clone() },
            3 => Mutation::SetTrailingBlankLines {
                path: path.clone(),
                n: rng.below(3),
            },
            4 => Mutation::InsertComment {
                target: Target {
                    parent: to.clone(),
                    index: rng.below(6),
                },
                text: "# c999".into(),
            },
            _ => Mutation::Insert {
                target: Target {
                    parent: to.clone(),
                    index: rng.below(6),
                },
                fragment: match rng.below(2) {
                    0 => "[new]\nin = 999",
                    _ => "new = 999",
                }
                .into(),
                on_collision: OnCollision::Cancel,
                suggested_key: None,
            },
        };
        let mut before = owners(&tree.root);
        let mut inside = HashMap::new();
        if kind < 3 {
            let wrapped = Node {
                children: vec![picked.clone()],
                path: path[..path.len() - 1].to_vec(),
                ..tree.root.clone()
            };
            inside = owners(&wrapped);
            before.retain(|line, _| !inside.contains_key(line));
        }
        let mut doc = AnyDocument::from_str_as(&src, DocFormat::Toml).unwrap();
        let what = format!("{m:?}");
        if doc.apply(m.clone()).is_err() {
            assert_eq!(doc.serialize(), src);
            continue;
        }
        done[kind] += 1;
        let out = doc.serialize();
        let after = owners(
            &AnyDocument::from_str_as(&out, DocFormat::Toml)
                .unwrap()
                .project()
                .root,
        );
        let edited: Vec<usize> = match kind {
            0..3 => {
                let mut nodes = vec![picked];
                all_rows(picked, &mut nodes);
                nodes.iter().map(|n| n.text_range.start).collect()
            }
            _ => vec![],
        };
        let below_comment = kind == 3 && matches!(picked.kind, NodeKind::Comment(_));
        // Without the row between them, two comments are one block.
        let (above, below) = src.split_at(picked.text_range.start);
        let joined = above.lines().last().is_some_and(|l| l.starts_with('#'))
            && below.lines().nth(1).is_some_and(|l| l.starts_with('#'));
        let touching = above_headers(&src);
        let touching_after = above_headers(&out);
        for (line, was) in &before {
            let mut kept = after.contains_key(line);
            if line.starts_with('=') {
                kept = after.get(line) == Some(was);
            } else if let Some((header, at)) = touching.get(line.as_str()) {
                // The header of a table whose sub-table comes first is not its start.
                let own = kind < 3 && *header == format!("[{}]", keys(&path).join("."));
                if !own && !edited.contains(at) && !below_comment && !joined {
                    kept = touching_after
                        .get(line.as_str())
                        .is_some_and(|(h, _)| h == header);
                }
            }
            if !kept {
                failures.push(format!(
                    "{what}\n{line} was in {was:?}, now {:?}\n{src}----\n{out}",
                    after.get(line)
                ));
            }
        }
        if kind == 1 {
            for line in inside.keys().filter(|l| !after.contains_key(*l)) {
                failures.push(format!("{what}\n{line} lost\n{src}----\n{out}"));
            }
        }
        let mut new_owner = keys(&to);
        if matches!(&m, Mutation::Insert { fragment, .. } if fragment.starts_with('[')) {
            new_owner.push("new".into());
        }
        let new = if kind == 4 { "# c999" } else { "=999" };
        // No place for a comment of its own: the top level below a section, and the
        // dotted keys of `d`.
        let nowhere = kind == 4
            && match to.as_slice() {
                [] => out[..out.find("# c999").unwrap()]
                    .lines()
                    .any(|l| l.starts_with('[')),
                _ => to == [Seg::Key("d".into())] && src.contains("d.k"),
            };
        if kind > 3
            && !nowhere
            && after.get(new) != Some(&new_owner)
            && !matches!(
                rows.iter().find(|r| r.path == to).map(|r| &r.kind),
                Some(NodeKind::ArrayOfTables)
            )
        {
            failures.push(format!(
                "{what}\nnew row in {:?}\n{src}----\n{out}",
                after.get(new)
            ));
        }
    }
    assert!(done.iter().all(|n| *n > 300), "{done:?}");
    failures.sort_by_key(String::len);
    assert!(
        failures.is_empty(),
        "{}",
        failures[..failures.len().min(12)].join("\n=========\n")
    );
}

#[test]
fn keys_and_a_section_do_not_go_into_a_table_together() {
    // It hung, or crashed.
    let src = "[p.q]\nk = 1\n[p.q.s]\nx = 1\n";
    for text in ["a = 1\n[t]\nb = 2\n", "a.b.c = 1\n[t]\n"] {
        for (parent, index) in [("p/q", 0), ("p/q", 2), ("p", 1)] {
            assert!(insert(src, parent, index, text).is_err(), "{parent} {text}");
        }
        let at_the_top = insert(src, "", 0, text).unwrap();
        assert!(at_the_top.starts_with(text), "{at_the_top}");
    }
}
