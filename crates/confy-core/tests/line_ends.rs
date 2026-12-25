//! A file with Windows line ends keeps them: every kind of edit gives the same
//! text as in the same file with Unix ones, apart from the line ends.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{
    ConfigDocument, DocFormat, KindTarget, Mutation, OnCollision, Target,
};
use confy_core::model::node::{Node, Path, Seg};

const TOML: &str = "# top\na = { x = 1, y = 2 }\n\nb = [1, 2] # c\nc = [\n  1, # one\n  { k = 2 }, # two\n  3,\n]\ns = \"q\\nr\"\nd.x = 1\nd.y = 2\n\n[t]\nz = 1\n\n[t.u]\nw = 1\n\n[[g]]\nn = 1\n\n[[g]]\nn = 2\n";
const JSON: &str = "{\n  // top\n  \"a\": { \"x\": 1, \"y\": 2 },\n  \"b\": [1, 2],\n\n  \"c\": [\n    1, // one\n    { \"k\": 2 },\n    3\n  ],\n  \"t\": {\n    \"z\": 1\n  }\n}\n";
const YAML: &str = "# top\na: { x: 1, y: 2 }\nb: [1, 2] # c\n\nc:\n  - 1 # one\n  - k: 2\n  - 3\ns: \"q\\nr\"\nt:\n  z: 1\n\nl: |\n  a\n  b\n";

fn paths(n: &Node, out: &mut Vec<Path>) {
    for c in &n.children {
        out.push(c.path.clone());
        paths(c, out);
    }
}

fn edits(doc: &AnyDocument) -> Vec<Mutation> {
    use KindTarget::*;
    let mut rows = Vec::new();
    paths(&doc.project().root, &mut rows);
    let mut targets = Vec::new();
    for parent in std::iter::once(&Vec::new()).chain(&rows) {
        targets.extend((0..4).map(|index| Target {
            parent: parent.clone(),
            index,
        }));
    }
    let comment = format!("{} hi", doc.comment_prefix());
    let on_collision = OnCollision::Rename;
    let insert = |target: &Target, fragment: String| Mutation::Insert {
        target: target.clone(),
        fragment,
        on_collision,
        suggested_key: None,
    };
    let mut out = Vec::new();
    for path in rows {
        for target in [
            StringMultiline,
            StringMultilineLiteral,
            ArrayInline,
            ArrayMultiline,
            ArrayOfTables,
            TableInline,
            TableDotted,
            TableScope,
            TableMultiline,
            Flow,
            Block,
            StringLiteralBlock,
            StringFolded,
        ] {
            out.push(Mutation::ConvertKind {
                path: path.clone(),
                target,
            });
        }
        let text = doc.serialize_fragment(&path).replace("\r\n", "\n");
        for t in &targets {
            out.push(insert(t, text.clone()));
            out.push(Mutation::Move {
                sources: vec![path.clone()],
                target: t.clone(),
                on_collision,
            });
        }
        out.push(Mutation::Replace {
            path: path.clone(),
            fragment: text,
        });
        out.push(Mutation::Replace {
            path: path.clone(),
            fragment: doc.scalar_fragment(Some("__k__"), "7"),
        });
        out.push(Mutation::SetTrailingComment {
            path: path.clone(),
            comment: Some(comment.clone()),
        });
        for n in [0, 2] {
            out.push(Mutation::SetTrailingBlankLines {
                path: path.clone(),
                n,
            });
        }
        out.push(Mutation::EditComment {
            path: path.clone(),
            text: format!("{comment}\n{comment}"),
        });
        out.push(Mutation::Rename {
            path: path.clone(),
            new_key: "nn".into(),
        });
        out.push(Mutation::Remark { path: path.clone() });
        out.push(Mutation::Delete { path });
    }
    for t in &targets {
        out.push(insert(t, doc.scalar_fragment(Some("nw"), "7")));
        out.push(insert(t, doc.array_element_fragment("7")));
        out.push(Mutation::InsertComment {
            target: t.clone(),
            text: comment.clone(),
        });
    }
    out.push(Mutation::Replace {
        path: vec![],
        fragment: doc.serialize().replace("\r\n", "\n"),
    });
    out
}

fn apply(f: DocFormat, src: &str, m: &Mutation) -> Option<String> {
    let mut d = AnyDocument::from_str_as(src, f).unwrap();
    d.apply(m.clone()).ok()
}

fn has_unix_end(text: &str) -> bool {
    text.replace("\r\n", "").contains('\n')
}

fn check(f: DocFormat, src: &str) {
    let windows = src.replace('\n', "\r\n");
    let doc = AnyDocument::from_str_as(src, f).unwrap();
    let mut wrong = Vec::new();
    for m in edits(&doc) {
        let unix = apply(f, src, &m);
        let got = apply(f, &windows, &m);
        // The text of a TOML multi-line string is not touched.
        let in_string = got
            .as_ref()
            .is_some_and(|t| t.contains("\"\"\"") || t.contains("'''"));
        if got.as_ref().map(|t| t.replace("\r\n", "\n")) != unix
            || got.as_deref().is_some_and(has_unix_end) && !in_string
        {
            wrong.push(format!("{m:?}\n  {got:?}\n  {unix:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(8)].join("\n")
    );
}

#[test]
fn toml_edits_keep_windows_line_ends() {
    check(DocFormat::Toml, TOML);
}

#[test]
fn json_edits_keep_windows_line_ends() {
    check(DocFormat::Json, JSON);
}

#[test]
fn yaml_edits_keep_windows_line_ends() {
    check(DocFormat::Yaml, YAML);
}

#[test]
fn a_toml_multi_line_string_keeps_its_text() {
    let f = DocFormat::Toml;
    let k = |target| Mutation::ConvertKind {
        path: vec![Seg::Key("s".into())],
        target,
    };
    let src = "s = \"q\\nr\"\r\nb = 1\r\n";
    let text = apply(f, src, &k(KindTarget::StringMultiline)).unwrap();
    assert_eq!(text, "s = \"\"\"q\nr\"\"\"\r\nb = 1\r\n");
    assert_eq!(apply(f, &text, &k(KindTarget::StringBasic)).unwrap(), src);
    // Such a string does not make the file a mixed one.
    let add = Mutation::Insert {
        target: Target {
            parent: vec![],
            index: 2,
        },
        fragment: "c = 2\n".into(),
        on_collision: OnCollision::Cancel,
        suggested_key: None,
    };
    assert_eq!(apply(f, &text, &add).unwrap(), format!("{text}c = 2\r\n"));
}

#[test]
fn a_file_with_both_line_ends_is_left_as_it_is() {
    for (f, src) in [
        (DocFormat::Toml, "a = 1\r\nb = 2\n"),
        (DocFormat::Json, "{\r\n  \"a\": 1,\n  \"b\": 2\n}\n"),
        (DocFormat::Yaml, "a: 1\r\nb: 2\n"),
    ] {
        let m = Mutation::SetTrailingBlankLines {
            path: vec![Seg::Key("b".into())],
            n: 1,
        };
        let text = apply(f, src, &m).unwrap();
        assert_eq!(text.matches("\r\n").count(), 1, "{text:?}");
    }
}
