//! Keys the TOML parser takes for a number (`0e0`, or the two segments of `0.0`
//! and `1.0x`) are written quoted wherever confy builds a key, and only those.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::convert::convert;
use confy_core::model::document::{
    ConfigDocument, DocFormat, KindTarget, Mutation, OnCollision, Target,
};
use confy_core::model::node::Seg;
use proptest::prelude::*;
use serde_json::{json, Value};

fn load(src: &str, format: DocFormat) -> AnyDocument {
    AnyDocument::from_str_as(src, format).unwrap_or_else(|e| panic!("{src:?}: {e:?}"))
}

fn json_of(toml: &str) -> Value {
    let out = convert(&load(toml, DocFormat::Toml), DocFormat::Json).unwrap();
    serde_json::from_str(&out.text).unwrap()
}

fn to_toml(v: &Value) -> String {
    convert(&load(&v.to_string(), DocFormat::Json), DocFormat::Toml)
        .unwrap_or_else(|e| panic!("{v}: {e:?}"))
        .text
}

fn keys(path: &[&str]) -> Vec<Seg> {
    path.iter()
        .map(|s| match s.strip_prefix('#') {
            Some(i) => Seg::Index(i.parse().unwrap()),
            None => Seg::Key(s.to_string()),
        })
        .collect()
}

fn apply(src: &str, m: Mutation) -> String {
    let what = format!("{src:?} {m:?}");
    let out = load(src, DocFormat::Toml)
        .apply(m)
        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
    load(&out, DocFormat::Toml);
    out
}

fn mv(src: &str, from: &[&str], to: &[&str], on_collision: OnCollision) -> String {
    let m = Mutation::Move {
        sources: vec![keys(from)],
        target: Target {
            parent: keys(to),
            index: 9,
        },
        on_collision,
    };
    apply(src, m)
}

fn rename(src: &str, path: &[&str], new_key: &str) -> String {
    let m = Mutation::Rename {
        path: keys(path),
        new_key: new_key.into(),
    };
    apply(src, m)
}

fn kind(src: &str, path: &[&str], target: KindTarget) -> String {
    let m = Mutation::ConvertKind {
        path: keys(path),
        target,
    };
    apply(src, m)
}

#[test]
fn conversion_quotes_only_the_keys_that_need_it() {
    for (v, want) in [
        (json!({"0e0": 1}), "\"0e0\" = 1\n"),
        (json!({"1e5": 1, "8080": 2}), "1e5 = 1\n8080 = 2\n"),
        (json!({"a": [{"0e0": 1}]}), "[[a]]\n\"0e0\" = 1\n"),
    ] {
        assert_eq!(to_toml(&v).trim_start(), want);
    }
    for v in [
        json!({"0": {"0": {"b": 1}}}),
        json!({"": {"0e0": false}}),
        json!({"1": {"0x": {"b": 1}}}),
        json!({"0e7": [{"0": {"1": {"b": 1}}}]}),
    ] {
        assert_eq!(json_of(&to_toml(&v)), v);
    }
    assert!(to_toml(&json!({"1": {"5": {"b": 1}}})).contains("[1.5]"));
}

#[test]
fn a_table_or_entry_moves_into_a_numeric_table() {
    use OnCollision::*;
    let out = mv("[\"0\"]\nx=1\n\n[a]\ny=2\n", &["a"], &["0"], Cancel);
    assert_eq!(json_of(&out), json!({"0": {"x": 1, "a": {"y": 2}}}));
    assert!(out.contains("[0.a]"), "{out}");
    let out = mv("[0]\nx=1\n\n[a.0]\ny=2\n", &["a", "0"], &["0"], Cancel);
    assert_eq!(json_of(&out)["0"], json!({"x": 1, "0": {"y": 2}}));
    let out = mv("[\"0e0\"]\nx=1\n\n[b]\ny=2\n", &["b"], &["0e0"], Cancel);
    assert_eq!(json_of(&out), json!({"0e0": {"x": 1, "b": {"y": 2}}}));
    let out = mv("0.x=1\n[t]\n0=2\n", &["t", "0"], &["0"], Cancel);
    assert_eq!(json_of(&out)["0"], json!({"x": 1, "0": 2}));
    let out = mv("i={0.x=1}\n[t]\n0=2\n", &["t", "0"], &["i", "0"], Cancel);
    assert_eq!(json_of(&out)["i"], json!({"0": {"x": 1, "0": 2}}));
    // The new name of a colliding key.
    let src = "\"0e0\"=2\n[t]\n\"0e0\"=1\n";
    let out = mv(src, &["0e0"], &["t"], Rename);
    assert_eq!(json_of(&out), json!({"t": {"0e0": 1, "0e0_2": 2}}));
}

#[test]
fn an_element_takes_the_name_of_its_array() {
    for name in ["0e0", "a.b", "a b"] {
        let src = format!("\"{name}\"=[7]\n[t]\n");
        let out = mv(&src, &[name, "#0"], &["t"], OnCollision::Cancel);
        assert_eq!(json_of(&out)["t"], json!({ format!("{name}_0"): 7 }));
    }
}

#[test]
fn group_entries_keep_their_numeric_sections() {
    let src = "[[g]]\nx=1\n[g.0]\n0=2\n[g.0.a]\n1=3\n\n[[\"0\"]]\nz=1\n\n[t]\n";
    let entry = json!({"x": 1, "0": {"0": 2, "a": {"1": 3}}});
    let out = mv(src, &["g", "#0"], &["0"], OnCollision::Cancel);
    assert_eq!(json_of(&out)["0"], json!([{"z": 1}, entry]));
    let out = mv(src, &["g", "#0"], &["t"], OnCollision::Cancel);
    assert_eq!(json_of(&out)["t"], entry);
}

#[test]
fn rename_quotes_a_key_that_needs_it() {
    assert_eq!(rename("b=2\n", &["b"], "0e0"), "\"0e0\"=2\n");
    assert_eq!(rename("b=2\n", &["b"], "8080"), "8080=2\n");
    assert_eq!(rename("[0.b]\nx=2\n", &["0", "b"], "0"), "[0.\"0\"]\nx=2\n");
    assert_eq!(rename("a.0=2\n", &["a"], "0"), "0.\"0\"=2\n");
    // Two segments, as `foo.x` is.
    assert_eq!(rename("b=2\n", &["b"], "0.0"), "0.\"0\"=2\n");
    let doc = load("b=2\n", DocFormat::Toml);
    assert_eq!(doc.rename_key_segs("0e0"), ["0e0"]);
    assert_eq!(doc.rename_key_segs("0.0"), ["0", "0"]);
}

#[test]
fn a_table_changes_form_with_numeric_keys() {
    use KindTarget::*;
    let cases: [(&str, &[&str], &[KindTarget]); 4] = [
        (
            "[\"0\"]\n\"0\" = {0 = 1}\n",
            &["0", "0"],
            &[TableDotted, TableScope],
        ),
        ("[0]\n0 = 1\n", &["0"], &[TableDotted, TableInline]),
        ("a.b.\"0\".0 = 1\n", &["a", "b"], &[TableInline, TableScope]),
        ("\"0e0\" = [{a = 1}]\n", &["0e0"], &[ArrayOfTables]),
    ];
    for (src, path, targets) in cases {
        for t in targets {
            assert_eq!(json_of(&kind(src, path, *t)), json_of(src), "{src:?} {t:?}");
        }
    }
}

proptest! {
    /// Tables nested three deep under number-like keys.
    #[test]
    fn numeric_key_paths_survive(
        a in "[-01_ex.:T]{0,5}", b in "[-01_ex.:T]{0,5}", c in "[-01_ex.:T]{0,5}",
    ) {
        let v = json!({ &a: { &b: { &c: 1 } } });
        let toml = to_toml(&v);
        prop_assert_eq!(json_of(&toml), v, "{}", toml);
        let src = format!("[t.s]\nk=1\n[{}]\n", toml_quote(&a));
        let out = mv(&src, &["t", "s"], &[&a], OnCollision::Cancel);
        let out = rename(&out, &[&a, "s"], &toml_quote(&b));
        let out = rename(&out, &[&a, &b, "k"], &toml_quote(&c));
        prop_assert_eq!(&json_of(&out)[&a], &json!({ &b: { &c: 1 } }), "{}", out);
    }
}

fn toml_quote(s: &str) -> String {
    format!("\"{s}\"")
}
