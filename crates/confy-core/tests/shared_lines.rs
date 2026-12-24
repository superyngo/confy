//! Rows that share a line with others: an edit of one leaves the others alone.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, Mutation, OnCollision, Target};
use confy_core::model::node::Seg;
use confy_core::session::Session;

fn key(k: &str) -> Seg {
    Seg::Key(k.into())
}

fn apply(f: DocFormat, src: &str, m: Mutation) -> Result<String, String> {
    let mut d = AnyDocument::from_str_as(src, f).unwrap();
    let r = d.apply(m);
    if r.is_err() {
        assert_eq!(d.serialize(), src);
    }
    r.map(|_| d.serialize()).map_err(|e| e.to_string())
}

fn set(path: &[Seg], comment: Option<&str>) -> Mutation {
    Mutation::SetTrailingComment {
        path: path.to_vec(),
        comment: comment.map(Into::into),
    }
}

fn replace(path: &[Seg], fragment: &str) -> Mutation {
    Mutation::Replace {
        path: path.to_vec(),
        fragment: fragment.into(),
    }
}

fn refused(r: Result<String, String>) {
    match r {
        Err(m) => assert!(m.contains("same line"), "{m}"),
        r => panic!("{r:?}"),
    }
}

#[test]
fn a_json_comment_does_not_replace_the_rows_after_it() {
    let f = DocFormat::Json;
    let a = [key("a")];
    for src in [
        "{\n  \"a\": 1, \"b\": 2,\n  \"z\": 3\n}\n",
        "{\n  \"a\": 1, /* k */ \"b\": 2\n}\n",
        "{\n  \"a\": 1 /* k */\n}\n",
        "{\n  \"a\": 1 }\n",
        "{\"a\": 1, \"b\": 2}\n",
    ] {
        refused(apply(f, src, set(&a, Some("// c"))));
        refused(apply(f, src, set(&a, None)));
        refused(apply(f, src, replace(&a, "\"a\": 7 // c")));
        let value_only = apply(f, src, replace(&a, "\"a\": 7"));
        assert_eq!(value_only, Ok(src.replace("\"a\": 1", "\"a\": 7")));
    }
    let list = "{\"a\": [\n  1, 2\n]}\n";
    refused(apply(
        f,
        list,
        set(&[key("a"), Seg::Index(0)], Some("// c")),
    ));
    // The last one on the line has room.
    assert_eq!(
        apply(f, list, set(&[key("a"), Seg::Index(1)], Some("// c"))),
        Ok("{\"a\": [\n  1, 2  // c\n]}\n".into())
    );
}

#[test]
fn a_toml_comment_does_not_replace_the_elements_after_it() {
    let f = DocFormat::Toml;
    let first = [key("a"), Seg::Index(0)];
    for src in [
        "a = [\n  1, 2,\n  3\n]\n",
        "a = [\n  1, 2, # old\n]\n",
        "a = [1, 2]\n",
    ] {
        refused(apply(f, src, set(&first, Some("# c"))));
        refused(apply(f, src, set(&first, None)));
        refused(apply(f, src, replace(&first, "__elem__ = 7 # c\n")));
        let value_only = apply(f, src, replace(&first, "__elem__ = 7\n"));
        assert_eq!(value_only, Ok(src.replacen('1', "7", 1)));
    }
    assert_eq!(
        apply(
            f,
            "a = [\n  1, 2, # old\n]\n",
            set(&[key("a"), Seg::Index(1)], Some("# c"))
        ),
        Ok("a = [\n  1, 2,  # c\n]\n".into())
    );
}

#[test]
fn a_json_delete_or_move_keeps_the_row_after_it_on_its_line() {
    let f = DocFormat::Json;
    let del = |path: &[Seg]| Mutation::Delete {
        path: path.to_vec(),
    };
    let src = "{\n  \"a\": 0,\n  // note\n  \"b\": 1, \"c\": 2,\n  \"z\": 3\n}\n";
    let gone = "{\n  \"a\": 0,\n  // note\n  \"c\": 2,\n  \"z\": 3\n}\n";
    assert_eq!(apply(f, src, del(&[key("b")])), Ok(gone.into()));
    let moved = Mutation::Move {
        sources: vec![vec![key("b")]],
        target: Target {
            parent: vec![],
            index: 5,
        },
        on_collision: OnCollision::Cancel,
    };
    assert_eq!(
        apply(f, src, moved),
        Ok(gone.replace("\"z\": 3", "\"z\": 3,\n  \"b\": 1"))
    );
    // Without a comment above, the rest of the line stays a line too.
    assert_eq!(
        apply(
            f,
            "{\"l\": [\n  1,\n  2, 3\n]}\n",
            del(&[key("l"), Seg::Index(1)])
        ),
        Ok("{\"l\": [\n  1,\n  3\n]}\n".into())
    );
    // A closing bracket does not end up in the comment.
    let out = apply(
        f,
        "{\"l\": [\n  1, // n\n  2 ]}\n",
        del(&[key("l"), Seg::Index(1)]),
    )
    .unwrap();
    assert!(out.contains("// n\n"), "{out}");
}

#[test]
fn a_refused_comment_is_reported_and_the_value_is_kept() {
    for (f, src, path, typed) in [
        (
            DocFormat::Json,
            "{\n  \"a\": 1, \"b\": 2\n}\n",
            vec![key("a")],
            "7 // c",
        ),
        (
            DocFormat::Toml,
            "a = [\n  1, 2\n]\n",
            vec![key("a"), Seg::Index(0)],
            "7 # c",
        ),
    ] {
        let mut s = Session::new(AnyDocument::from_str_as(src, f).unwrap());
        s.expand_all();
        s.cursor = path;
        s.commit_edit(Some(typed.into()), None);
        let text = s.doc.as_ref().unwrap().serialize();
        assert_eq!(text, src.replacen('1', "7", 1));
        let notice = s.notice.as_ref().expect("a notice");
        assert!(format!("{notice:?}").contains("same line"), "{notice:?}");
    }
}
