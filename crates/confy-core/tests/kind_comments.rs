//! `K` keeps every comment of the row it rewrites, or refuses.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, KindTarget as K, Mutation};
use confy_core::model::node::{Node, Path, Seg};

mod common;
use common::{Gen, Rng};
use DocFormat::{Json, Toml, Yaml};

fn at(p: &str) -> Path {
    let seg = |s: &str| match s.parse() {
        Ok(i) => Seg::Index(i),
        Err(_) => Seg::Key(s.into()),
    };
    p.split('/').map(seg).collect()
}

fn switch(src: &str, format: DocFormat, path: &str, target: K) -> Result<String, String> {
    let mut doc = AnyDocument::from_str_as(src, format).unwrap();
    let path = at(path);
    doc.apply(Mutation::ConvertKind { path, target })
        .map_err(|e| e.to_string())
}

#[test]
fn a_toml_table_keeps_the_comment_on_its_line() {
    let forms = [
        (K::TableInline, "t = { a = 1, b = 2 }  # c\n"),
        (K::TableScope, "[t]  # c\na = 1\nb = 2\n"),
        // No line stands for a dotted table.
        (K::TableDotted, "# c\nt.a = 1\nt.b = 2\n"),
    ];
    for from in [0, 1] {
        for (i, (target, want)) in forms.into_iter().enumerate() {
            if i != from {
                let src = forms[from].1;
                assert_eq!(switch(src, Toml, "t", target).as_deref(), Ok(want), "{src}");
            }
        }
    }
    let nested = "[p]\nt = { a = 1 } # c\n[z]\n";
    assert_eq!(
        switch(nested, Toml, "p/t", K::TableDotted).as_deref(),
        Ok("[p]\n# c\nt.a = 1\n[z]\n")
    );
    assert_eq!(
        switch(nested, Toml, "p/t", K::TableScope).as_deref(),
        Ok("[p]\n[p.t]  # c\na = 1\n[z]\n")
    );
}

#[test]
fn a_toml_group_keeps_the_comment_of_its_only_header() {
    let (group, array) = ("[[x]]  # c\na = 1\n", "x = [{ a = 1 }]  # c\n");
    assert_eq!(
        switch(group, Toml, "x", K::ArrayInline).as_deref(),
        Ok(array)
    );
    assert_eq!(
        switch(group, Toml, "x", K::ArrayMultiline).as_deref(),
        Ok("x = [\n  { a = 1 },\n]  # c\n")
    );
    assert_eq!(
        switch(array, Toml, "x", K::ArrayOfTables).as_deref(),
        Ok(group)
    );
    assert_eq!(
        switch("x = [{a = 1}, {a = 2}] # c\n", Toml, "x", K::ArrayOfTables).as_deref(),
        Ok("[[x]]  # c\na = 1\n[[x]]\na = 2\n")
    );
    // Of several headers, each comment is about its own entry.
    let two = "[[x]]\na = 1\n[[x]] # c\na = 2\n";
    assert!(switch(two, Toml, "x", K::ArrayInline)
        .unwrap_err()
        .contains("comments"));
}

#[test]
fn a_yaml_collection_keeps_the_comment_on_its_line() {
    for (src, path, want) in [
        ("t: {a: 1, b: 2} # c\n", "t", "t:  # c\n  a: 1\n  b: 2\n"),
        (
            "t: [1, 2] # c\nz: 1\n",
            "t",
            "t:  # c\n  - 1\n  - 2\nz: 1\n",
        ),
        ("- {a: 1, b: 2} # c\n", "0", "-  # c\n  a: 1\n  b: 2\n"),
        ("- [1, 2] # c\n- 3\n", "0", "-  # c\n  - 1\n  - 2\n- 3\n"),
        // Without a comment, the first row goes on the dash's line.
        ("- {a: 1, b: 2}\n", "0", "- a: 1\n  b: 2\n"),
    ] {
        let out = switch(src, Yaml, path, K::Block).unwrap();
        assert_eq!(out, want);
        let tree = AnyDocument::from_str_as(&out, Yaml).unwrap().project();
        let row = tree.node_at(&at(path)).unwrap();
        assert_eq!(row.trailing_comment.is_some(), src.contains('#'), "{out}");
        assert!(row.children.len() == 2, "{out}");
    }
}

/// Every switch offered in random files.
#[test]
fn no_switch_drops_a_comment() {
    fn paths(n: &Node, out: &mut Vec<Path>) {
        for c in &n.children {
            out.push(c.path.clone());
            paths(c, out);
        }
    }
    /// The number of every comment, sorted.
    fn comments(text: &str) -> Vec<&str> {
        let marks = [" c", " t"].into_iter().flat_map(|m| text.match_indices(m));
        let mut found: Vec<&str> = marks.filter_map(|(i, _)| text.get(i + 1..i + 8)).collect();
        found.retain(|s| s[1..].bytes().all(|b| b.is_ascii_digit()));
        found.sort_unstable();
        found
    }
    let mut rng = Rng(0x51_7cc1);
    for format in [Toml, Yaml, Json] {
        let (mut done, mut with_comment) = (0, 0);
        for _ in 0..80 {
            let mut src = Gen::document(format, 1 + rng.below(1 << 60) as u64);
            // Comments the generator does not write: after a header or a collection.
            if format != Json {
                let lines: Vec<String> = src
                    .split('\n')
                    .enumerate()
                    .map(|(i, l)| match l.ends_with([']', '}']) && rng.one_in(2) {
                        true if format == Yaml || l.starts_with('[') || l.contains(" = {") => {
                            format!("{l} # t{}", 900_000 + i)
                        }
                        _ => l.to_string(),
                    })
                    .collect();
                src = lines.join("\n");
            }
            let doc = AnyDocument::from_str_as(&src, format).unwrap();
            let mut rows = Vec::new();
            paths(&doc.project().root, &mut rows);
            for path in rows {
                for (label, target) in doc.kind_options(&path) {
                    let mut doc = AnyDocument::from_str_as(&src, format).unwrap();
                    let path = path.clone();
                    let Ok(out) = doc.apply(Mutation::ConvertKind { path, target }) else {
                        continue;
                    };
                    assert_eq!(comments(&src), comments(&out), "{label}\n{src}\n---\n{out}");
                    done += 1;
                    with_comment += usize::from(!comments(&src).is_empty());
                }
            }
        }
        assert!(
            done > 50 && with_comment > 40,
            "{format:?} {done} {with_comment}"
        );
    }
}
