//! Uncommenting a row that touches another comment.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, Mutation};
use confy_core::model::node::{Node, NodeKind, Path, Seg};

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

fn remark(src: &str, format: DocFormat, path: &Path) -> Result<String, String> {
    let mut doc = AnyDocument::from_str_as(src, format).unwrap();
    doc.apply(Mutation::Remark { path: path.clone() })
        .map_err(|e| {
            assert_eq!(doc.serialize(), src, "a refused edit changes nothing");
            e.to_string()
        })
}

/// Uncomments the comment at `path` in `src`.
#[track_caller]
fn live(format: DocFormat, src: &str, path: &str, want: &str) {
    assert_eq!(remark(src, format, &at(path)).as_deref(), Ok(want), "{src}");
}

#[test]
fn a_row_comes_back_from_under_a_note() {
    live(
        Toml,
        "# about k\n# k = 1\nz = 2\n",
        "0",
        "# about k\nk = 1\nz = 2\n",
    );
    live(
        Yaml,
        "# about k\n# k: 1\nz: 2\n",
        "0",
        "# about k\nk: 1\nz: 2\n",
    );
    live(
        Json,
        "{\n  // about k\n  // \"k\": 1\n  \"z\": 2\n}\n",
        "0",
        "{\n  // about k\n  \"k\": 1,\n  \"z\": 2\n}\n",
    );
    // A note below, and lines that are already double comments.
    live(
        Toml,
        "# k = 1\n# about z\nz = 2\n",
        "0",
        "k = 1\n# about z\nz = 2\n",
    );
    live(
        Yaml,
        "# k: 1\n# about z\nz: 2\n",
        "0",
        "k: 1\n# about z\nz: 2\n",
    );
    live(
        Json,
        "{\n  \"z\": 2\n  // \"k\": 1\n  // the end\n}\n",
        "1",
        "{\n  \"z\": 2,\n  \"k\": 1\n  // the end\n}\n",
    );
    live(
        Toml,
        "# # see k\n# k: no\n# k = 1\n",
        "0",
        "# # see k\n# k: no\nk = 1\n",
    );
}

#[test]
fn the_last_rows_come_back_first() {
    let src = "# one\n# a = 1\n# two\n# b = 2\n# c = 3\n";
    let once = "# one\n# a = 1\n# two\nb = 2\nc = 3\n";
    live(Toml, src, "0", once);
    live(Toml, once, "0", "# one\na = 1\n# two\nb = 2\nc = 3\n");
    // The whole of a table or a text with several lines.
    live(
        Toml,
        "x = 1\n# about t\n# [t]\n# a = [\n#   1,\n# ]\n",
        "1",
        "x = 1\n# about t\n[t]\na = [\n  1,\n]\n",
    );
    live(
        Yaml,
        "m:\n  # about l\n  # l:\n    # - a: 1\n    #   b: |\n    #     t: x\n  z: 1\n",
        "m/0",
        "m:\n  # about l\n  l:\n    - a: 1\n      b: |\n        t: x\n  z: 1\n",
    );
    live(
        Json,
        "{\n  // about o\n  // \"o\": {\n  //     \"a\": [1]\n  //   } // end\n  // \"p\": 1\n}\n",
        "0",
        "{\n  // about o\n  \"o\": {\n    \"a\": [1]\n  },  // end\n  \"p\": 1\n}\n",
    );
}

#[test]
fn elements_come_back_too() {
    live(
        Toml,
        "x = [\n  # about one\n  # 1, # first\n  2,\n]\n",
        "x/0",
        "x = [\n  # about one\n  1, # first\n  2,\n]\n",
    );
    live(
        Yaml,
        "x:\n  # about one\n  # - 1\n  - 2\n",
        "x/0",
        "x:\n  # about one\n  - 1\n  - 2\n",
    );
    live(
        Json,
        "[\n  // about one\n  // 1\n  2\n]\n",
        "0",
        "[\n  // about one\n  1,\n  2\n]\n",
    );
}

#[test]
fn a_comment_without_rows_is_refused() {
    for (format, src) in [
        (Toml, "# just\n# a note\nz = 1\n"),
        (Yaml, "# just\n# a note\nz: 1\n"),
        (Json, "{\n  // just\n  // a note\n  \"z\": 1\n}\n"),
    ] {
        assert!(remark(src, format, &at("0")).is_err(), "{src}");
    }
    // Also when it is long and every line could be the start of a row.
    let long = "# x = = 1\n".repeat(3000);
    let start = std::time::Instant::now();
    assert!(remark(&long, Toml, &at("0")).is_err());
    assert!(start.elapsed().as_secs() < 20);
}

/// Every row of random files, commented out right below a note, and back.
#[test]
fn random_rows_under_a_note_come_back() {
    fn paths(n: &Node, out: &mut Vec<Path>) {
        for c in &n.children {
            if !matches!(c.kind, NodeKind::Comment(_)) {
                out.push(c.path.clone());
            }
            paths(c, out);
        }
    }
    let mut rng = Rng(0x7137_4491);
    for format in [Toml, Yaml, Json] {
        let mark = if format == Json { "//" } else { "#" };
        let mut done = 0;
        for _ in 0..150 {
            let src = Gen::document(format, 1 + rng.below(1 << 60) as u64);
            let mut rows = Vec::new();
            paths(
                &AnyDocument::from_str_as(&src, format)
                    .unwrap()
                    .project()
                    .root,
                &mut rows,
            );
            for path in rows {
                let Ok(commented) = remark(&src, format, &path) else {
                    continue;
                };
                // The first line that changed is the row's.
                let (old, new): (Vec<&str>, Vec<&str>) =
                    (src.split('\n').collect(), commented.split('\n').collect());
                // (In JSON, the row above can lose its comma.)
                let changed = |i: usize| old[i] != new[i] && new[i].trim_start().starts_with(mark);
                let Some(i) = (0..old.len().min(new.len())).find(|&i| changed(i)) else {
                    continue;
                };
                // A split table has several blocks, and a row can move off its line.
                if old.len() != new.len() {
                    continue;
                }
                let last = (i..new.len()).rev().find(|&j| old[j] != new[j]).unwrap();
                if (i..last).any(|j| old[j] == new[j]) {
                    continue;
                }
                let pad = &new[i][..new[i].len() - new[i].trim_start().len()];
                let note = format!("{pad}{mark} a note");
                let with = |lines: &[&str]| {
                    let mut lines = lines.to_vec();
                    lines.insert(i, &note);
                    lines.join("\n")
                };
                // Below a comment or above one, the rows of both come back.
                let is_comment =
                    |j: usize| old.get(j).is_some_and(|l| l.trim_start().starts_with(mark));
                if is_comment(last + 1) {
                    continue;
                }
                let noted = with(&new);
                let doc = AnyDocument::from_str_as(&noted, format).unwrap();
                let mut nodes = vec![doc.project().root];
                let mut comment = None;
                while let Some(n) = nodes.pop() {
                    let text = n.value.clone().unwrap_or_default();
                    if matches!(n.kind, NodeKind::Comment(_)) && text.contains("a note") {
                        comment = Some(n.path.clone());
                    }
                    nodes.extend(n.children);
                }
                let Some(comment) = comment else { continue };
                let back = remark(&noted, format, &comment);
                let back = back.unwrap_or_else(|e| panic!("{e} {path:?}\n{noted}"));
                // JSON lays the rows out again, as it does for any uncommented row.
                let form = |t: &str| match format {
                    Json => t.split_whitespace().collect::<Vec<_>>().join(" "),
                    _ => t.to_string(),
                };
                assert_eq!(form(&back), form(&with(&old)), "{path:?}\n{noted}");
                done += 1;
            }
        }
        assert!(done > 100, "{format:?} {done}");
    }
}
