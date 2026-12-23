//! What a YAML value reads as, and what is refused. The expected values and the
//! invalid cases were checked against PyYAML.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::convert::convert;
use confy_core::model::document::{ConfigDocument, DocFormat, KindTarget, MutateError, Mutation};
use confy_core::model::node::Seg;
use DocFormat::{Json, Yaml};

fn load(src: &str) -> AnyDocument {
    AnyDocument::from_str_as(src, Yaml).unwrap_or_else(|e| panic!("{src}: {e:?}"))
}

fn json(src: &str) -> serde_json::Value {
    let text = convert(&load(src), Json).unwrap().text;
    serde_json::from_str(&text).unwrap()
}

/// The final newline is not compared: conversion drops it.
#[test]
fn a_block_scalar_is_plain_text() {
    for (src, want) in [
        (
            "msg: |\n  a [ b {\nto: alice, bob\n",
            r#"{"msg": "a [ b {", "to": "alice, bob"}"#,
        ),
        (
            "s: |\n  ---\n  x\n  ---\nk: 1\n",
            r#"{"s": "---\nx\n---", "k": 1}"#,
        ),
        (
            "- a: |\n    'x\n    # y\n  b: 2\n- |\n  - z: [\n- 3\n",
            r#"[{"a": "'x\n# y", "b": 2}, "- z: [", 3]"#,
        ),
        // Less indented than the text, but still inside the dash.
        ("- - |\n   x: [\n  - 1\n", r#"[["x: [", 1]]"#),
    ] {
        let want: serde_json::Value = serde_json::from_str(want).unwrap();
        assert_eq!(json(src), want, "{src}");
        assert_eq!(load(src).serialize(), src);
    }
    // The body of an anchored one is not read as brackets either.
    let doc = load("a: &x |\n  [ y\nb: 1, 2\n");
    assert_eq!(
        doc.project().root.children[1].value.as_deref(),
        Some("1, 2")
    );
}

#[test]
fn dashes_and_angle_brackets_are_text_where_no_marker_can_be() {
    for (src, want) in [
        ("a: ---\nb: ---\n", r#"{"a": "---", "b": "---"}"#),
        ("a: ...\n", r#"{"a": "..."}"#),
        ("a: <<EOF\nb: <<\n", r#"{"a": "<<EOF", "b": "<<"}"#),
        ("a: {\"b\":1, 'c':[2]}\n", r#"{"a": {"b": 1, "c": [2]}}"#),
    ] {
        let want: serde_json::Value = serde_json::from_str(want).unwrap();
        assert_eq!(json(src), want, "{src}");
    }
    assert!(AnyDocument::from_str_as("a: 1\n---\nb: 2\n", Yaml).is_err());
}

const INVALID: &[&str] = &[
    "Error: not found",
    "\"x\" y",
    "- b",
    "{b: c: d}",
    "[\"b\" c]",
    "[1}",
    "\"open",
    "[1, 2",
];

#[test]
fn a_value_that_is_not_yaml_is_refused() {
    for value in INVALID {
        let e = AnyDocument::from_str_as(&format!("k: 1\nmsg: {value}\n"), Yaml);
        let e = format!("{:?}", e.err().unwrap_or_else(|| panic!("{value} opened")));
        assert!(e.contains("line 2: "), "{value}: {e}");

        for (src, key) in [("msg: ok\n", "msg: "), ("- ok\n", "- "), ("- ok\n", "")] {
            let mut doc = load(src);
            assert!(doc.value_kind(value).is_err(), "{value}");
            let got = doc.apply(Mutation::Replace {
                path: doc.project().root.children[0].path.clone(),
                fragment: format!("{key}{value}\n"),
            });
            if (key, *value) == ("- ", "- b") || (key, *value) == ("", "- b") {
                continue; // A list in a list.
            }
            if key == "- " && *value == "Error: not found" {
                assert_eq!(got.unwrap(), "- Error: not found\n"); // A map.
                continue;
            }
            assert!(
                matches!(got, Err(MutateError::Fragment(_) | MutateError::Illegal(_))),
                "{key}{value}: {got:?}"
            );
            assert_eq!(doc.serialize(), src);
        }
    }
}

#[test]
fn valid_yaml_without_a_tree_shape_is_read_only() {
    for src in [
        "a: [x: 1, y: 2]\nb: 1\n",
        "a: {{ x }}\nb: 1\n",
        "a: [*x]\nb: 1\n",
        "a: [\n  1, 2\n]\nb: 1\n",
    ] {
        let mut doc = load(src);
        let rows = doc.project().root.children;
        assert_eq!(rows.len(), 2, "{src}");
        assert!(rows[0].read_only && !rows[1].read_only, "{src}");
        assert!(matches!(
            doc.apply(Mutation::Delete {
                path: rows[0].path.clone()
            }),
            Err(MutateError::Unsupported)
        ));
        assert_eq!(doc.serialize(), src);
    }
}

#[test]
fn json_style_members_can_leave_their_braces() {
    let mut doc = load("a: {\"b\":1,\"c\":{\"d\":2}}\n");
    let member = [Seg::Key("a".into()), Seg::Key("b".into())];
    assert_eq!(doc.serialize_fragment(&member), "\"b\": 1");
    let got = doc.apply(Mutation::ConvertKind {
        path: vec![Seg::Key("a".into())],
        target: KindTarget::Block,
    });
    assert_eq!(got.unwrap(), "a:\n  \"b\": 1\n  \"c\": {\"d\":2}\n");
}
