//! `[fruit.physical]` and `[[fruit.variety]]` belong to the `[[fruit]]` entry
//! above them: where they are in the tree, and what an edit does to them.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::convert::convert;
use confy_core::model::document::{
    ConfigDocument, DocFormat, KindTarget, MutateError, Mutation, OnCollision, Target,
};
use confy_core::model::node::{Path, Seg};

fn at(path: &str) -> Path {
    let seg = |s: &str| match s.parse() {
        Ok(i) => Seg::Index(i),
        Err(_) => Seg::Key(s.into()),
    };
    path.split('.').filter(|s| !s.is_empty()).map(seg).collect()
}

fn load(src: &str) -> AnyDocument {
    AnyDocument::from_str_as(src, DocFormat::Toml).unwrap()
}

fn apply(src: &str, m: Mutation) -> Result<String, MutateError> {
    load(src).apply(m)
}

fn delete(path: &str) -> Mutation {
    Mutation::Delete { path: at(path) }
}

fn insert(parent: &str, index: usize, fragment: &str) -> Mutation {
    Mutation::Insert {
        target: Target {
            parent: at(parent),
            index,
        },
        fragment: fragment.into(),
        on_collision: OnCollision::Cancel,
        suggested_key: None,
    }
}

fn mv(from: &str, parent: &str, index: usize) -> Mutation {
    Mutation::Move {
        sources: vec![at(from)],
        target: Target {
            parent: at(parent),
            index,
        },
        on_collision: OnCollision::Cancel,
    }
}

const APPLE: &str = "[[fruit]]\nname = \"apple\"\n[fruit.physical]\ncolor = \"red\"\n";
const BANANA: &str = "[[fruit]]\nname = \"banana\"\n[fruit.physical]\ncolor = \"green\"\n";
const PEAR: &str = "[[fruit]]\nname = \"pear\"\n";

fn fruit() -> String {
    [APPLE, BANANA, PEAR].concat()
}

#[test]
fn a_sub_table_is_in_the_entry_above_it() {
    let json = |src: &str| -> serde_json::Value {
        let text = convert(&load(src), DocFormat::Json).unwrap().text;
        serde_json::from_str(&text).unwrap()
    };
    assert_eq!(
        json(&fruit()),
        serde_json::json!({"fruit": [
            {"name": "apple", "physical": {"color": "red"}},
            {"name": "banana", "physical": {"color": "green"}},
            {"name": "pear"},
        ]})
    );
    let nested =
        "[[a]]\n[[a.b]]\nn = 1\n[a.b.c]\nm = 2\n[[a.b]]\nn = 3\n[[a]]\n[x]\n[[a.b]]\nn = 4\n";
    assert_eq!(
        json(nested),
        serde_json::json!({
            "a": [
                {"b": [{"n": 1, "c": {"m": 2}}, {"n": 3}]},
                {"b": [{"n": 4}]},
            ],
            "x": {},
        })
    );
}

#[test]
fn an_edit_of_a_sub_table_leaves_the_other_entries_alone() {
    let src = fruit();
    let bare = "[[fruit]]\nname = \"apple\"\n";
    assert_eq!(
        apply(&src, delete("fruit.0.physical")).unwrap(),
        [bare, BANANA, PEAR].concat()
    );
    let rename = Mutation::Rename {
        path: at("fruit.1.physical"),
        new_key: "look".into(),
    };
    let renamed = BANANA.replace("physical", "look");
    assert_eq!(
        apply(&src, rename).unwrap(),
        [APPLE, &renamed, PEAR].concat()
    );

    // To another entry, unless that has one already.
    assert_eq!(
        apply(&src, mv("fruit.0.physical", "fruit.2", 1)).unwrap(),
        [bare, BANANA, PEAR, "[fruit.physical]\ncolor = \"red\"\n"].concat()
    );
    assert!(matches!(
        apply(&src, mv("fruit.0.physical", "fruit.1", 2)),
        Err(MutateError::Collision(_))
    ));
    // To the root, under its own name.
    assert_eq!(
        apply(&src, mv("fruit.0.physical", "", 1)).unwrap(),
        [bare, BANANA, PEAR, "[physical]\ncolor = \"red\"\n"].concat()
    );
    let inline = Mutation::ConvertKind {
        path: at("fruit.0.physical"),
        target: KindTarget::TableInline,
    };
    let inlined = "[[fruit]]\nname = \"apple\"\nphysical = { color = \"red\" }\n";
    assert_eq!(
        apply(&src, inline).unwrap(),
        [inlined, BANANA, PEAR].concat()
    );
}

#[test]
fn an_entry_and_the_group_take_their_sub_tables_along() {
    let src = fruit();
    assert_eq!(
        apply(&src, delete("fruit.0")).unwrap(),
        [BANANA, PEAR].concat()
    );
    assert_eq!(
        apply(&format!("{src}[z]\n"), delete("fruit")).unwrap(),
        "[z]\n"
    );
    assert_eq!(
        apply(&src, mv("fruit.1", "fruit", 0)).unwrap(),
        [BANANA, APPLE, PEAR].concat()
    );
    assert_eq!(load(&src).serialize_fragment(&at("fruit.0")), APPLE);
    assert_eq!(load(&src).serialize_fragment(&at("fruit")), src);

    let commented: String = APPLE.lines().map(|l| format!("# {l}\n")).collect();
    let remark = |path: &str| Mutation::Remark { path: at(path) };
    let text = apply(&src, remark("fruit.0")).unwrap();
    assert_eq!(text, [&commented, BANANA, PEAR].concat());
    assert_eq!(apply(&text, remark("0")).unwrap(), src);

    let replace = Mutation::Replace {
        path: at("fruit.0"),
        fragment: PEAR.into(),
    };
    assert_eq!(apply(&src, replace).unwrap(), [PEAR, BANANA, PEAR].concat());
}

#[test]
fn new_rows_stay_ahead_of_the_sub_table() {
    let src = fruit();
    let grown = APPLE.replace("[fruit.ph", "n = 1\n[fruit.ph");
    assert_eq!(
        apply(&src, insert("fruit.0", 2, "n = 1\n")).unwrap(),
        [&grown, BANANA, PEAR].concat()
    );
    // A new entry goes past what the last one owns.
    let src = [PEAR, APPLE].concat();
    assert_eq!(
        apply(&src, insert("fruit", 2, "n = 1\n")).unwrap(),
        format!("{src}[[fruit]]\nn = 1\n")
    );
}

#[test]
fn sections_further_down_still_belong_to_their_entry() {
    let src = "[[g]]\na = 1\n[s]\n[g.t]\nb = 2\n[[g]]\nc = 3\n";
    assert_eq!(apply(src, delete("g.0")).unwrap(), "[s]\n[[g]]\nc = 3\n");
    assert_eq!(apply(src, delete("g")).unwrap(), "[s]\n");
    let src = "[[g]]\na = 1\n[s]\n[g.t]\nb = 2\n";
    assert_eq!(
        apply(src, insert("g", 1, "c = 3\n")).unwrap(),
        format!("{src}[[g]]\nc = 3\n")
    );
    assert_eq!(
        load(src).serialize_fragment(&at("g.0")),
        "[[g]]\na = 1\n[g.t]\nb = 2\n"
    );
    // A group split by another section is copied whole.
    let src = "[[g]]\na = 1\n[s]\n[[g]]\nb = 2\n";
    assert_eq!(
        load(src).serialize_fragment(&at("g")),
        "[[g]]\na = 1\n[[g]]\nb = 2\n"
    );
}

#[test]
fn a_new_key_stays_out_of_the_table_in_between() {
    let src = "[a]\nk = 1\n\n[b]\nm = 2\n[a.c]\nx = 3\n";
    assert_eq!(
        apply(src, insert("a", 2, "n = 4\n")).unwrap(),
        "[a]\nk = 1\n\nn = 4\n[b]\nm = 2\n[a.c]\nx = 3\n"
    );
}

#[test]
fn renaming_a_table_renames_the_groups_under_it() {
    let rename = |src: &str| {
        let m = Mutation::Rename {
            path: at("a"),
            new_key: "z".into(),
        };
        apply(src, m).unwrap()
    };
    assert_eq!(rename("[a]\n[[a.b]]\nn = 1\n"), "[z]\n[[z.b]]\nn = 1\n");
    assert_eq!(
        rename("[[a]]\n[[a.b]]\n[a.b.c]\n[[a]]\n"),
        "[[z]]\n[[z.b]]\n[z.b.c]\n[[z]]\n"
    );
}
