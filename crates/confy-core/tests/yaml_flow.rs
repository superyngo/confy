//! What enters a one-line YAML collection (`[…]`, `{…}`) arrives as one item
//! with its value intact, or is refused. The expected texts were checked
//! against PyYAML and ruamel.yaml.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::convert::convert;
use confy_core::model::document::{
    ConfigDocument, DocFormat, KindTarget, MutateError, Mutation, OnCollision, Target,
};
use confy_core::model::node::Seg;
use proptest::prelude::*;
use serde_json::{json, Value};

fn load(src: &str) -> AnyDocument {
    AnyDocument::from_str_as(src, DocFormat::Yaml).unwrap_or_else(|e| panic!("{src:?}: {e:?}"))
}

fn json_of(src: &str) -> Value {
    let out = convert(&load(src), DocFormat::Json).unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
    serde_json::from_str(&out.text).unwrap_or_else(|e| panic!("{src:?}: {e}"))
}

/// `a/0/b` as a path; a number is an index.
fn path(s: &str) -> Vec<Seg> {
    s.split('/')
        .map(|p| match p.parse() {
            Ok(i) => Seg::Index(i),
            Err(_) => Seg::Key(p.into()),
        })
        .collect()
}

type Edited = Result<String, MutateError>;

fn mv(src: &str, from: &str, on_collision: OnCollision) -> Edited {
    load(src).apply(Mutation::Move {
        sources: vec![path(from)],
        target: Target {
            parent: path("l"),
            index: 1,
        },
        on_collision,
    })
}

fn insert(src: &str, fragment: &str) -> Edited {
    load(src).apply(Mutation::Insert {
        target: Target {
            parent: path("l"),
            index: 1,
        },
        fragment: fragment.into(),
        on_collision: OnCollision::Cancel,
        suggested_key: None,
    })
}

fn replace(src: &str, at: &str, fragment: &str) -> Edited {
    load(src).apply(Mutation::Replace {
        path: path(at),
        fragment: fragment.into(),
    })
}

fn rename(src: &str, at: &str, new_key: &str) -> Edited {
    load(src).apply(Mutation::Rename {
        path: path(at),
        new_key: new_key.into(),
    })
}

fn to_flow(src: &str) -> Edited {
    load(src).apply(Mutation::ConvertKind {
        path: path("a"),
        target: KindTarget::Flow,
    })
}

#[test]
fn a_moved_row_stays_one_item() {
    for (src, from, want) in [
        (
            "s:\n  - alice, bob\n  - 0\nl: [1]\n",
            "s/0",
            "s:\n  - 0\nl: [1, \"alice, bob\"]\n",
        ),
        (
            "s:\n  - a{b\n  - 0\nl: {z: 1}\n",
            "s/0",
            "s:\n  - 0\nl: {z: 1, s_0: \"a{b\"}\n",
        ),
        (
            "s, t:\n  - 5\n  - 0\nl: {z: 1}\n",
            "s, t/0",
            "s, t:\n  - 0\nl: {z: 1, \"s, t_0\": 5}\n",
        ),
        (
            "a: alice, bob\nl: {z: 1}\n",
            "a",
            "l: {z: 1, a: \"alice, bob\"}\n",
        ),
        ("a: x\"]\nl: [1]\n", "a", "l: [1, {a: \"x\\\"]\"}]\n"),
        ("a: ?x\nl: [1]\n", "a", "l: [1, {a: \"?x\"}]\n"),
        (
            "a: http://h/p?q=1\nl: [1]\n",
            "a",
            "l: [1, {a: \"http://h/p?q=1\"}]\n",
        ),
        ("a: :x\nl: {z: 1}\n", "a", "l: {z: 1, a: \":x\"}\n"),
        ("a, b: 1\nl: {z: 1}\n", "a, b", "l: {z: 1, \"a, b\": 1}\n"),
        ("a{: 1\nl: {z: 1}\n", "a{", "l: {z: 1, \"a{\": 1}\n"),
        // Already fine: written as they were.
        ("a: 'x, y'\nl: [1]\n", "a", "l: [1, {a: 'x, y'}]\n"),
        ("a: [x, y]\nl: {z: 1}\n", "a", "l: {z: 1, a: [x, y]}\n"),
        ("a: http://h/p\nl: [1]\n", "a", "l: [1, {a: http://h/p}]\n"),
        ("a: -1\nl: [1]\n", "a", "l: [1, {a: -1}]\n"),
    ] {
        assert_eq!(mv(src, from, OnCollision::Cancel).unwrap(), want, "{src:?}");
    }
}

#[test]
fn a_renamed_collision_keeps_its_quotes() {
    let src = "'a, b': 2\nl: {'a, b': 1}\n";
    let out = mv(src, "a, b", OnCollision::Rename).unwrap();
    let map = json_of(&out)["l"].as_object().unwrap().clone();
    assert_eq!(map.len(), 2, "{out}");
    assert_eq!(map["a, b"], json!(1), "{out}");
}

#[test]
fn a_typed_value_is_one_item() {
    let (seq, map) = ("l: [1, 2]\n", "l: {z: 1, y: 2}\n");
    for (got, want) in [
        (replace(seq, "l/0", "x, y"), "l: [\"x, y\", 2]\n"),
        (replace(seq, "l/0", "a,b"), "l: [\"a,b\", 2]\n"),
        (replace(seq, "l/0", "[x, y]"), "l: [[x, y], 2]\n"),
        (replace(seq, "l/0", "{p: 1}"), "l: [{p: 1}, 2]\n"),
        (replace(seq, "l/0", "k: x, y"), "l: [{k: \"x, y\"}, 2]\n"),
        (replace(map, "l/z", "x}"), "l: {z: \"x}\", y: 2}\n"),
        (replace(map, "l/z", "z: x, y"), "l: {z: \"x, y\", y: 2}\n"),
        (insert(seq, "x, y"), "l: [1, \"x, y\", 2]\n"),
        (insert(map, "x}"), "l: {z: 1, placeholder: \"x}\", y: 2}\n"),
    ] {
        assert_eq!(got.unwrap(), want);
    }
}

#[test]
fn text_that_would_still_split_is_refused() {
    let (seq, map) = ("l: [1, 2]\n", "l: {z: 1, y: 2}\n");
    // Two quoted values, an alias or an anchor with a comma after it, a
    // collection with text behind it, a comment.
    for text in [
        "'a', 'b'",
        "*x, y",
        "&x y, z",
        "[a], b",
        "{a: 1}, b",
        "x, y # c",
    ] {
        assert!(replace(seq, "l/0", text).is_err(), "{text}");
        assert!(replace(map, "l/z", text).is_err(), "{text}");
        assert!(insert(seq, text).is_err(), "{text}");
        assert!(insert(map, text).is_err(), "{text}");
    }
    let empty_block = "s:\n  k: >-\nl: [1]\n";
    let got = mv(empty_block, "s/k", OnCollision::Cancel);
    assert!(matches!(got, Err(MutateError::Unsupported)), "{got:?}");
    let src = "s:\n  - x, y # c\n  - 0\nl: [1]\n";
    assert!(mv(src, "s/0", OnCollision::Cancel).is_err());
}

#[test]
fn a_renamed_flow_key_is_one_key() {
    for (key, want) in [
        ("a, b", "l: {\"a, b\": 1}\n"),
        ("a{b", "l: {\"a{b\": 1}\n"),
        ("'a, b'", "l: {'a, b': 1}\n"),
        ("ab", "l: {ab: 1}\n"),
    ] {
        assert_eq!(rename("l: {z: 1}\n", "l/z", key).unwrap(), want);
    }
    // A block key needs no quotes.
    assert_eq!(rename("z: 1\n", "z", "a, b").unwrap(), "a, b: 1\n");
    assert!(rename("l: {z: 1, 'a, b': 2}\n", "l/z", "a, b").is_err());
}

#[test]
fn a_block_with_an_unsafe_key_does_not_collapse() {
    for src in [
        "a:\n  p, q: 1\n",
        "a:\n  p}: 1\n",
        "a:\n  ?p: 1\n",
        "a:\n  :p: 1\n",
        "a:\n  - ?p: 1\n",
        "a:\n  - p{q: 1\n",
        "a:\n  - p, q: 1\n",
        "a:\n  - p: x, y\n",
    ] {
        assert!(to_flow(src).is_err(), "{src:?}: {:?}", to_flow(src));
    }
    assert_eq!(to_flow("a:\n  'p, q': 1\n").unwrap(), "a: {'p, q': 1}\n");
}

proptest! {
    /// Any text confy reads as a string, by every way in.
    #[test]
    fn every_way_in_keeps_the_value(text in "[a?:,{}\\[\\]\"'\\\\ -]{1,7}", key in "[a?,{}\\[\\]\"' -]{1,5}") {
        let one = |v: Value| json!({ "l": [1, v] });
        let block = format!("s:\n  - {text}\n  - 0\nl: [1]\n");
        let doc = AnyDocument::from_str_as(&block, DocFormat::Yaml);
        let value = doc
            .ok()
            .filter(|d| convert(d, DocFormat::Json).is_ok())
            .map(|_| json_of(&block)["s"][0].clone());
        if let Some(v @ Value::String(_)) = value {
            if let Ok(out) = mv(&block, "s/0", OnCollision::Cancel) {
                prop_assert_eq!(&json_of(&out)["l"], &one(v.clone())["l"], "{}", out);
            }
            if let Ok(out) = insert("l: [1]\n", &text) {
                prop_assert_eq!(json_of(&out), one(v.clone()), "{}", out);
            }
            if let Ok(out) = replace("l: [1, 2]\n", "l/1", &text) {
                prop_assert_eq!(json_of(&out), one(v.clone()), "{}", out);
            }
            if let Ok(out) = replace("l: {z: 1, y: 2}\n", "l/z", &text) {
                prop_assert_eq!(json_of(&out), json!({"l": {"z": v, "y": 2}}), "{}", out);
            }
        }
        let block = format!("{key}: 5\nl: {{z: 1}}\n");
        if let Ok(doc) = AnyDocument::from_str_as(&block, DocFormat::Yaml) {
            let name = doc.project().root.children[0].key.clone();
            if name != "l" && name != "z" && !name.ends_with(' ') {
                let want = json!({"l": {"z": 1, name.clone(): 5}});
                let moved = doc.serialize_fragment(&[Seg::Key(name.clone())]);
                if let Ok(out) = insert("l: {z: 1}\n", &moved) {
                    prop_assert_eq!(json_of(&out), want, "{}", out);
                }
                if let Ok(out) = rename("l: {z: 5}\n", "l/z", &key) {
                    prop_assert_eq!(json_of(&out), json!({"l": {name: 5}}), "{}", out);
                }
            }
        }
    }
}

#[test]
fn a_keyed_row_typed_over_a_list_item_becomes_a_map() {
    for (src, at, typed, want) in [
        ("l: [1, 2]\n", "l/0", "x: y", "l: [{x: y}, 2]\n"),
        ("l: [1, 2]\n", "l/1", "- x : y\n", "l: [1, {x : y}]\n"),
        (
            "l: [[1], 2]\n",
            "l/0/0",
            "x: a, b",
            "l: [[{x: \"a, b\"}], 2]\n",
        ),
        ("l: [1, 2]\n", "l/0", "{x: y}", "l: [{x: y}, 2]\n"),
        ("l: [1, 2]\n", "l/0", "http://x", "l: [http://x, 2]\n"),
    ] {
        let out = replace(src, at, typed).unwrap();
        assert_eq!(out, want, "{typed:?}");
        json_of(&out);
    }
}

#[test]
fn a_key_with_a_space_before_its_colon_still_collides() {
    for src in ["l: {a : 1}\n", "l:\n  a : 1\n"] {
        for typed in ["a: 2", "a : 2", "\"a\" : 2"] {
            let got = insert(src, typed);
            assert!(
                matches!(got, Err(MutateError::Collision(_))),
                "{typed}: {got:?}"
            );
        }
    }
}
