//! Adding, moving and commenting out rows of a YAML block: exact text.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{
    ConfigDocument, DocFormat, KindTarget, Mutation, OnCollision, Target,
};
use confy_core::model::node::{Path, Seg};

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
