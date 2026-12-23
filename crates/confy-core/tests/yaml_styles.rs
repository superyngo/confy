//! Switching a YAML string's style (`K`) keeps its value, or is refused. The
//! expected texts were checked against PyYAML and ruamel.yaml.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::convert::convert;
use confy_core::model::document::{ConfigDocument, DocFormat, KindTarget, MutateError, Mutation};
use confy_core::model::node::Seg;
use proptest::prelude::*;
use DocFormat::{Json, Yaml};
use KindTarget::{StringDouble, StringFolded, StringLiteralBlock, StringPlain, StringSingle};

const STYLES: [KindTarget; 5] = [
    StringPlain,
    StringSingle,
    StringDouble,
    StringLiteralBlock,
    StringFolded,
];

fn load(src: &str) -> AnyDocument {
    AnyDocument::from_str_as(src, Yaml).unwrap_or_else(|e| panic!("{src:?}: {e:?}"))
}

fn json(src: &str) -> serde_json::Value {
    // Comments come out as `//` lines.
    let text = convert(&load(src), Json).unwrap().text;
    let values = text.lines().filter(|l| !l.trim_start().starts_with("//"));
    serde_json::from_str(&values.collect::<String>()).unwrap()
}

fn switch_at(src: &str, path: &[Seg], target: KindTarget) -> Result<String, MutateError> {
    load(src).apply(Mutation::ConvertKind {
        path: path.to_vec(),
        target,
    })
}

fn switch(src: &str, target: KindTarget) -> Result<String, MutateError> {
    switch_at(src, &[Seg::Key("a".into())], target)
}

#[test]
fn a_style_switch_writes_the_same_text() {
    for (src, target, want) in [
        // Folding.
        ("a: >\n  one\n  two\n", StringDouble, "a: \"one two\\n\"\n"),
        (
            "a: >\n  one\n  two\n",
            StringLiteralBlock,
            "a: |\n  one two\n",
        ),
        (
            "a: |\n  one\n  two\n",
            StringFolded,
            "a: >\n  one\n\n  two\n",
        ),
        (
            "a: >\n  one\n\n  two\n",
            StringLiteralBlock,
            "a: |\n  one\n  two\n",
        ),
        // Further-indented lines keep their own breaks.
        (
            "a: |\n  x\n    y\n  z\n",
            StringFolded,
            "a: >\n  x\n    y\n  z\n",
        ),
        // The final newline.
        ("a: |\n  x\n", StringDouble, "a: \"x\\n\"\n"),
        ("a: |-\n  x\n", StringPlain, "a: x\n"),
        ("a: x\n", StringLiteralBlock, "a: |-\n  x\n"),
        ("a: \"x\\n\"", StringLiteralBlock, "a: |\n  x\n"),
        ("a: x", StringLiteralBlock, "a: |-\n  x"),
        (
            "a: \"x\\n\\n\"\nb: 1\n",
            StringFolded,
            "a: >+\n  x\n\nb: 1\n",
        ),
        ("a: \"\\n\"\n", StringLiteralBlock, "a: |+\n\n"),
        (
            "a: |+\n  x\n\nb: 1\n",
            StringDouble,
            "a: \"x\\n\\n\"\nb: 1\n",
        ),
        ("a: ''\n", StringLiteralBlock, "a: |-\n"),
        // Text that starts with a space needs the indentation digit.
        (
            "a: \"  x\\ny\"\n",
            StringLiteralBlock,
            "a: |2-\n    x\n  y\n",
        ),
        ("a: |2\n    x\n   y\n", StringDouble, "a: \"  x\\n y\\n\"\n"),
        // Blank lines and comments below the block are not text.
        ("a: |\n  x\n\nb: 1\n", StringDouble, "a: \"x\\n\"\n\nb: 1\n"),
        (
            "a: |\n  x\n\n\nb: 1\n",
            StringFolded,
            "a: >\n  x\n\n\nb: 1\n",
        ),
        (
            "a: |\n    x\n  # note\nb: 1\n",
            StringDouble,
            "a: \"x\\n\"\n# note\nb: 1\n",
        ),
        (
            "a: | # head\n    x\n  # note\nb: 1\n",
            StringFolded,
            "a: > # head\n  x\n# note\nb: 1\n",
        ),
        ("a: |\n    x\n  # note", StringDouble, "a: \"x\\n\"\n# note"),
        // Windows line endings.
        (
            "a: |\r\n  x\r\n  y\r\nb: 1\r\n",
            StringDouble,
            "a: \"x\\ny\\n\"\r\nb: 1\r\n",
        ),
        (
            "a: \"x\\ny\\n\" # c\r\nb: 1\r\n",
            StringLiteralBlock,
            "a: | # c\r\n  x\r\n  y\r\nb: 1\r\n",
        ),
    ] {
        let got = switch(src, target).unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
        assert_eq!(got, want, "from {src:?}");
    }
}

#[test]
fn a_nested_block_indents_from_its_own_key_or_dash() {
    let l = |rest: &[Seg]| [&[Seg::Key("l".into())], rest].concat();
    for (src, path, want) in [
        (
            "l:\n  - \" x\"\n",
            l(&[Seg::Index(0)]),
            "l:\n  - |2-\n     x\n",
        ),
        (
            "l:\n- k: \" x\"\n  m: 1\n",
            l(&[Seg::Index(0), Seg::Key("k".into())]),
            "l:\n- k: |2-\n     x\n  m: 1\n",
        ),
    ] {
        let got = switch_at(src, &path, StringLiteralBlock).unwrap();
        assert_eq!(got, want);
        assert_eq!(json(&got), json(src));
        assert_eq!(switch_at(&got, &path, StringDouble).unwrap(), src);
    }
}

#[test]
fn a_switch_that_would_change_the_text_is_refused() {
    for (src, target) in [
        // Only double quotes and blocks hold a line break.
        ("a: |\n  x\n", StringPlain),
        ("a: >\n  x\n", StringSingle),
        // The lines below would become part of the text.
        ("a: \"x\\n\\n\"\n\nb: 1\n", StringLiteralBlock),
        ("a: x\n  # note\nb: 1\n", StringLiteralBlock),
    ] {
        let mut doc = load(src);
        let got = doc.apply(Mutation::ConvertKind {
            path: vec![Seg::Key("a".into())],
            target,
        });
        assert!(
            matches!(got, Err(MutateError::Illegal(_))),
            "{src:?}: {got:?}"
        );
        assert_eq!(doc.serialize(), src);
    }
}

fn text() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        "a", "b c", " ", "  ", "\t", "\n", "\n", "\n\n", "#", ": ", "- ", "'", "\"", "\\", "é",
    ]);
    prop::collection::vec(piece, 0..8).prop_map(|p| p.concat())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1500))]

    /// Any chain of switches leaves every value as it was.
    #[test]
    fn a_chain_of_switches_keeps_every_value(
        text in text(),
        below in prop::sample::select(vec!["", "\n", "# c\n", "\n  # c\n"]),
        crlf in any::<bool>(),
        nested in any::<bool>(),
        chain in prop::collection::vec(0usize..5, 1..5),
    ) {
        let quoted = serde_json::to_string(&text).unwrap();
        let (mut src, path) = if nested {
            (
                format!("l:\n  - a: {quoted}\n{below}    b: 1\n"),
                vec![Seg::Key("l".into()), Seg::Index(0), Seg::Key("a".into())],
            )
        } else {
            (format!("a: {quoted}\n{below}b: 1\n"), vec![Seg::Key("a".into())])
        };
        if crlf {
            src = src.replace('\n', "\r\n");
        }
        let want = json(&src);
        for i in chain {
            match switch_at(&src, &path, STYLES[i]) {
                Ok(next) => {
                    prop_assert_eq!(json(&next), want.clone(), "{:?} -> {:?}", src, next);
                    prop_assert_eq!(next.matches("# c").count(), src.matches("# c").count());
                    prop_assert_eq!(next.replace("\r\n", "").contains('\n'), !crlf);
                    src = next;
                }
                Err(MutateError::Illegal(_)) => {}
                Err(e) => prop_assert!(false, "{:?}: {:?}", src, e),
            }
        }
        // Double quotes hold any text.
        let last = switch_at(&src, &path, StringDouble).unwrap();
        prop_assert_eq!(json(&last), want);
    }
}
