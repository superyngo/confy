//! JSON allows a key twice in one object, and `package.json` files use `"//"` that
//! way. Every row of such a file can be edited, and an edit changes that row.
use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, Mutation, OnCollision, Target};
use confy_core::model::node::{Path, Seg};
use confy_core::schema::SchemaSource;
use confy_core::session::{Intent, Session};

const SRC: &str = "{\n  \"a\": 1,\n  \"a\": 2,\n  \"z\": 3,\n  \"a\": 4,\n  \"o\": {}\n}\n";

fn json(src: &str) -> AnyDocument {
    AnyDocument::from_str_as(src, DocFormat::Json).unwrap()
}

fn key(k: &str) -> Path {
    vec![Seg::Key(k.into())]
}

/// The rows of `SRC` with their paths, as `(path, line)`.
fn rows() -> [(Path, &'static str); 4] {
    [
        (key("a"), "  \"a\": 1,\n"),
        (vec![Seg::Index(1)], "  \"a\": 2,\n"),
        (key("z"), "  \"z\": 3,\n"),
        (vec![Seg::Index(3)], "  \"a\": 4,\n"),
    ]
}

fn apply(src: &str, m: Mutation) -> Result<String, String> {
    json(src).apply(m).map_err(|e| e.to_string())
}

#[test]
fn every_row_has_its_own_path() {
    let paths: Vec<Path> = json(SRC)
        .project()
        .root
        .children
        .iter()
        .map(|n| n.path.clone())
        .collect();
    let want: Vec<Path> = rows()
        .into_iter()
        .map(|(p, _)| p)
        .chain([key("o")])
        .collect();
    assert_eq!(paths, want);
}

#[test]
fn an_edit_changes_the_row_it_is_for() {
    for (path, line) in rows() {
        let with = |new: &str| Ok(SRC.replace(line, new));
        let value = line.trim_end_matches(",\n").rsplit(' ').next().unwrap();
        assert_eq!(
            apply(SRC, Mutation::Delete { path: path.clone() }),
            with("")
        );
        assert_eq!(
            apply(
                SRC,
                Mutation::Replace {
                    path: path.clone(),
                    fragment: "9".into()
                }
            ),
            with(&line.replace(value, "9"))
        );
        assert_eq!(
            apply(
                SRC,
                Mutation::Rename {
                    path: path.clone(),
                    new_key: "n".into()
                }
            ),
            with(&format!("  \"n\": {value},\n"))
        );
        assert_eq!(
            apply(SRC, Mutation::Remark { path: path.clone() }),
            with(&format!("  // {}\n", line.trim().trim_end_matches(',')))
        );
        assert_eq!(
            apply(
                SRC,
                Mutation::SetTrailingComment {
                    path: path.clone(),
                    comment: Some("// c".into())
                }
            ),
            with(&line.replace('\n', "  // c\n"))
        );
        let member = line.trim().trim_end_matches(',');
        assert_eq!(
            apply(
                SRC,
                Mutation::Move {
                    sources: vec![path],
                    target: Target {
                        parent: key("o"),
                        index: 0
                    },
                    on_collision: OnCollision::Cancel,
                }
            ),
            Ok(SRC
                .replace(line, "")
                .replace("{}", &format!("{{ {member} }}")))
        );
    }
    let paths = rows().into_iter().map(|(p, _)| p).collect();
    assert_eq!(
        apply(SRC, Mutation::DeleteMany { paths }),
        Ok("{\n  \"o\": {}\n}\n".into())
    );
}

#[test]
fn a_repeated_key_can_change_places() {
    for (path, line) in rows() {
        let to = |index| Mutation::Move {
            sources: vec![path.clone()],
            target: Target {
                parent: vec![],
                index,
            },
            on_collision: OnCollision::Cancel,
        };
        let rest = SRC.replace(line, "");
        assert_eq!(
            apply(SRC, to(0)),
            Ok(rest.replacen("{\n", &format!("{{\n{line}"), 1))
        );
        assert_eq!(
            apply(SRC, to(4)),
            Ok(rest.replace("  \"o\"", &format!("{line}  \"o\"")))
        );
    }
}

#[test]
fn rows_below_a_repeated_key_can_be_edited() {
    let src = "{\n  \"p\": {\"x\": 1},\n  \"p\": {\"x\": 2, \"y\": [5]}\n}\n";
    let second = |rest: Vec<Seg>| [vec![Seg::Index(1)], rest].concat();
    assert_eq!(
        apply(
            src,
            Mutation::Delete {
                path: second(key("x"))
            }
        ),
        Ok(src.replace("\"x\": 2, ", ""))
    );
    let insert = |parent: Path, fragment: &str| Mutation::Insert {
        target: Target { parent, index: 0 },
        fragment: fragment.into(),
        on_collision: OnCollision::Cancel,
        suggested_key: None,
    };
    assert_eq!(
        apply(src, insert(second(vec![]), "\"n\": 0")),
        Ok(src.replace("{\"x\": 2", "{\"n\": 0, \"x\": 2"))
    );
    assert_eq!(
        apply(src, insert(second(key("y")), "4")),
        Ok(src.replace("[5]", "[4, 5]"))
    );
}

#[test]
fn an_edit_may_not_add_a_repeated_key() {
    let insert = |on_collision| Mutation::Insert {
        target: Target {
            parent: vec![],
            index: 4,
        },
        fragment: "\"a\": 7".into(),
        on_collision,
        suggested_key: None,
    };
    let clash = Err("key collision: a".to_string());
    assert_eq!(apply(SRC, insert(OnCollision::Cancel)), clash);
    let whole = |fragment: &str| Mutation::Replace {
        path: vec![],
        fragment: fragment.into(),
    };
    assert_eq!(apply("{\"a\": 1}", whole("{\"a\": 1, \"a\": 2}")), clash);
    assert_eq!(
        apply(
            SRC,
            Mutation::Rename {
                path: key("z"),
                new_key: "a".into()
            }
        ),
        clash
    );
    // Overwriting replaces them all.
    assert_eq!(
        apply(SRC, insert(OnCollision::Overwrite)),
        Ok("{\n  \"z\": 3,\n  \"a\": 7,\n  \"o\": {}\n}\n".into())
    );
}

fn text(s: &Session) -> String {
    s.doc.as_ref().unwrap().serialize()
}

fn commit(value: &str, name: Option<&str>) -> Intent {
    Intent::CommitEdit {
        value: Some(value.into()),
        name: name.map(str::to_string),
    }
}

#[test]
fn a_session_edits_a_repeated_key_like_any_other() {
    let mut s = Session::new(json(SRC));
    s.dispatch(Intent::SetCursor(vec![Seg::Index(3)]));
    s.dispatch(commit("6", Some("b")));
    assert_eq!(text(&s), SRC.replace("\"a\": 4", "\"b\": 6"));

    // The keyboard gets past the second row.
    s.dispatch(Intent::CursorHome);
    let mut seen = vec![s.cursor.clone()];
    for _ in 0..4 {
        s.dispatch(Intent::CursorDown);
        seen.push(s.cursor.clone());
    }
    let want = [key("a"), vec![Seg::Index(1)], key("z"), key("b"), key("o")];
    assert_eq!(seen, want);
}

#[test]
fn a_schema_knows_a_repeated_key_by_name() {
    let src = "{\n  \"$schema\": \"./s.json\",\n  \"a\": 1,\n  \"a\": 2\n}\n";
    let mut s = Session::new(json(src));
    let schema = r#"{"type": "object", "properties": {"a": {"type": "integer", "maximum": 5}}}"#;
    s.apply_schema_text(SchemaSource::Local("./s.json".into()), Ok(schema.into()));
    let last = vec![Seg::Index(2)];
    assert_eq!(s.edit_hint(&last), s.edit_hint(&key("a")));
    assert!(s.schema_info(&last).is_some());

    // The last one is the value a reader takes, so it is the one checked.
    s.dispatch(Intent::SetCursor(last.clone()));
    s.dispatch(commit("9", None));
    assert_eq!(text(&s), src.replace('2', "9"));
    let paths: Vec<_> = s.schema_violations().into_iter().map(|v| v.path).collect();
    assert_eq!(paths, [last]);
    s.dispatch(commit("5", None));
    assert!(s.schema_violations().is_empty());
}

#[test]
fn a_schema_knows_an_escaped_key_by_name() {
    let src = r#"{
  "$schema": "./s.json",
  "\u006f": {
    "\u0061": 1
  }
}
"#;
    let mut s = Session::new(json(src));
    let schema = r#"{"properties": {"o": {"properties": {
        "a": {"type": "integer", "maximum": 5, "description": "how many"}}}}}"#;
    s.apply_schema_text(SchemaSource::Local("./s.json".into()), Ok(schema.into()));
    let a = vec![Seg::Key("\\u006f".into()), Seg::Key("\\u0061".into())];
    assert!(matches!(
        s.edit_hint(&a),
        confy_core::schema::EditHint::Bounded { .. }
    ));
    assert!(s.schema_info(&a).unwrap().contains("how many"));
    // An edit is checked again, both ways.
    s.dispatch(Intent::ExpandAll);
    s.dispatch(Intent::SetCursor(a.clone()));
    s.dispatch(commit("9", None));
    assert_eq!(text(&s), src.replace(": 1", ": 9"));
    assert_eq!(s.schema_violations().len(), 1);
    s.dispatch(commit("5", None));
    assert!(s.schema_violations().is_empty());
}

#[test]
fn keys_that_differ_only_in_how_they_are_written_clash() {
    let src = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"o\": {\"\\u0061\": 7, \"q\\\"r\": 8}\n}\n";
    let clash = Err("key collision: a".to_string());
    let edits = [
        Mutation::Rename {
            path: key("b"),
            new_key: "\"\\u0061\"".into(),
        },
        Mutation::Replace {
            path: key("b"),
            fragment: "\"\\u0061\": 2".into(),
        },
        Mutation::Replace {
            path: vec![],
            fragment: "{\"a\": 1, \"\\u0061\": 2}".into(),
        },
    ];
    for m in edits {
        assert_eq!(apply(src, m), clash);
    }

    let from_o = |on_collision| Mutation::Move {
        sources: vec![[key("o"), key("\\u0061")].concat()],
        target: Target {
            parent: vec![],
            index: 3,
        },
        on_collision,
    };
    assert_eq!(apply(src, from_o(OnCollision::Cancel)), clash);
    let rest = "  \"b\": 2,\n  \"o\": {\"q\\\"r\": 8},\n";
    assert_eq!(
        apply(src, from_o(OnCollision::Overwrite)),
        Ok(format!("{{\n{rest}  \"\\u0061\": 7\n}}\n"))
    );
    // The new name keeps the spelling.
    assert_eq!(
        apply(src, from_o(OnCollision::Rename)),
        Ok(format!("{{\n  \"a\": 1,\n{rest}  \"\\u0061_2\": 7\n}}\n"))
    );

    // A quote in a key does not end it.
    let quoted = Mutation::Insert {
        target: Target {
            parent: key("o"),
            index: 0,
        },
        fragment: "\"q\\\"r\": 5".into(),
        on_collision: OnCollision::Overwrite,
        suggested_key: None,
    };
    assert_eq!(
        apply(src, quoted),
        Ok(src.replace(
            "{\"\\u0061\": 7, \"q\\\"r\": 8}",
            "{\"q\\\"r\": 5, \"\\u0061\": 7}"
        ))
    );
}
