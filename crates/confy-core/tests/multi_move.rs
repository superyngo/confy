//! Moving rows: exactly the selected ones, to exactly the place asked for.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{
    ConfigDocument, DocFormat, MutateError, Mutation, OnCollision, Target,
};
use confy_core::model::node::{Node, NodeKind, Path, Seg};
use confy_core::session::state::PasteSlot;
use confy_core::session::Session;

mod common;
use common::{ids, Gen, Rng};

use DocFormat::{Json, Toml, Yaml};

/// `x[1].a` as a path; the empty string is the root.
fn at(path: &str) -> Path {
    path.split('.')
        .filter(|s| !s.is_empty())
        .map(|s| match s.parse() {
            Ok(i) => Seg::Index(i),
            Err(_) => Seg::Key(s.into()),
        })
        .collect()
}

fn target(parent: &str, index: usize) -> Target {
    Target {
        parent: at(parent),
        index,
    }
}

fn mv(format: DocFormat, src: &str, rows: &[&str], to: Target) -> Result<String, MutateError> {
    let mut doc = AnyDocument::from_str_as(src, format).unwrap();
    doc.apply(Mutation::Move {
        sources: rows.iter().map(|r| at(r)).collect(),
        target: to,
        on_collision: OnCollision::Cancel,
    })
}

fn copy(format: DocFormat, src: &str, row: &str, to: Target) -> Result<String, MutateError> {
    let mut doc = AnyDocument::from_str_as(src, format).unwrap();
    let fragment = doc.serialize_fragment_relative(&at(row));
    doc.apply(Mutation::Insert {
        target: to,
        fragment,
        on_collision: OnCollision::Cancel,
        suggested_key: None,
    })
}

#[test]
fn a_cut_row_and_a_later_comment_take_nothing_else() {
    let cases = [
        (
            Json,
            "{\n  \"x\": [\n    1,\n    // n1\n    2,\n    // n2\n    3\n  ],\n  \"o\": [\n    9\n  ]\n}\n",
            "{\n  \"x\": [\n    // n1\n    2,\n    3\n  ],\n  \"o\": [\n    9,\n    // n2\n    1\n  ]\n}\n",
        ),
        (
            Toml,
            "x = [\n  1,\n  # n1\n  2,\n  # n2\n  3,\n]\no = [\n  9,\n]\n",
            "x = [\n  # n1\n  2,\n  3,\n]\no = [\n  9,\n  # n2\n  1,\n]\n",
        ),
        (
            Yaml,
            "x:\n  - 1\n  # n1\n  - 2\n  # n2\n  - 3\no:\n  - 9\n",
            "x:\n  # n1\n  - 2\n  - 3\no:\n  - 9\n  # n2\n  - 1\n",
        ),
    ];
    for (format, src, want) in cases {
        let mut s = Session::new(AnyDocument::from_str_as(src, format).unwrap());
        s.expand_all();
        s.move_selection_to(vec![at("x.0"), at("x.3")], PasteSlot::Into(at("o")), true);
        // TOML ends an array with a trailing comma only where it had one.
        let got = s.serialize().unwrap().replace("1\n]", "1,\n]");
        assert_eq!(got, want, "{format:?}");
        s.undo();
        assert_eq!(s.serialize().unwrap(), src, "one undo step");
    }
}

#[test]
fn a_refused_cut_leaves_rows_and_comments_where_they_were() {
    let src = "a: 1 # one\n# note\nb: [9, 8]\n";
    let mut s = Session::new(AnyDocument::from_str_as(src, Yaml).unwrap());
    s.move_selection_to(vec![at("a"), at("1")], PasteSlot::Into(at("b")), true);
    assert_eq!(s.serialize().unwrap(), src);
}

#[test]
fn rows_at_different_depths_and_a_destination_that_shifts() {
    let deep = ["x.0", "x.1.0"];
    let docs = [
        (Json, "{\"x\": [[1, 2], [3, 4], [5, 6]], \"d\": []}"),
        (Yaml, "x: [[1, 2], [3, 4], [5, 6]]\nd: []\n"),
        (Toml, "x = [[1, 2], [3, 4], [5, 6]]\nd = []\n"),
    ];
    for (format, src) in docs {
        let got = mv(format, src, &deep, target("d", 0)).unwrap();
        assert!(got.contains("[[4], [5, 6]]"), "{got}");
        assert!(got.contains("[[1, 2], 3]"), "{got}");
    }
    for (format, src) in &docs[..2] {
        let got = mv(*format, src, &["x.0"], target("x.1", 1)).unwrap();
        assert!(got.contains("[[3, [1, 2], 4], [5, 6]]"), "{got}");
    }
    assert_eq!(
        mv(
            Toml,
            "[[g]]\na = 1\n[[g]]\nb = 2\n[[g]]\nc = 3\n",
            &["g.0"],
            target("g.1", 0)
        )
        .unwrap(),
        "[[g]]\na = 1\nb = 2\n[[g]]\nc = 3\n"
    );
    assert!(mv(Json, docs[0].1, &["x.0"], target("x.0.1", 0)).is_err());
}

#[test]
fn a_json_comment_goes_with_its_row() {
    let src = "{\n  \"a\": 1, // about a\n  \"b\": 2, // about b\n  \"c\": [\n    5, // five\n    6\n  ]\n}\n";
    assert_eq!(
        mv(Json, src, &["b"], target("", 0)).unwrap(),
        "{\n  \"b\": 2,  // about b\n  \"a\": 1,  // about a\n  \"c\": [\n    5, // five\n    6\n  ]\n}\n"
    );
    assert_eq!(
        mv(Json, src, &["c.0"], target("c", 2)).unwrap(),
        "{\n  \"a\": 1, // about a\n  \"b\": 2, // about b\n  \"c\": [\n    6,\n    5  // five\n  ]\n}\n"
    );
    let copied = copy(Json, src, "b", target("c", 1)).unwrap();
    assert!(
        copied.contains("    { \"b\": 2 },  // about b\n    6\n"),
        "{copied}"
    );
    // A comment that already shared its line with a block comment.
    let mixed = "{\n  \"a\": 1, /* x */ // c\n  \"b\": 2\n}\n";
    let got = mv(Json, mixed, &["b"], target("", 0)).unwrap();
    assert!(
        got.contains("/* x */  // c\n") && !got.contains('\0'),
        "{got}"
    );
}

#[test]
fn a_one_line_json_list_opens_up_for_a_comment() {
    let src = "{\n    \"a\": 1, // one\n    \"o\": { \"l\": [9, 8] }\n}\n";
    assert_eq!(
        mv(Json, src, &["a"], target("o.l", 1)).unwrap(),
        "{\n    \"o\": { \"l\": [\n        9,\n        { \"a\": 1 },  // one\n        8\n    ] }\n}\n"
    );
    // Nothing that needs a line of its own: it stays on one line.
    let got = mv(Json, "{\"a\": 1, \"l\": [9, 8]}", &["a"], target("l", 2)).unwrap();
    assert_eq!(got, "{\"l\": [9, 8, { \"a\": 1 }]}");
}

#[test]
fn a_comment_ahead_does_not_shift_the_element_a_path_names() {
    let json = "[\n  // c\n  { \"a\": 1 },\n  { \"b\": 2 }\n]\n";
    let yaml = "# c\n-\n  a: 1\n-\n  b: 2\n";
    for (format, src, fragment) in [(Json, json, "\"z\": 9"), (Yaml, yaml, "z: 9")] {
        let mut doc = AnyDocument::from_str_as(src, format).unwrap();
        doc.apply(Mutation::Insert {
            target: target("1", 1),
            fragment: fragment.into(),
            on_collision: OnCollision::Cancel,
            suggested_key: None,
        })
        .unwrap();
        assert!(
            doc.project().node_at(&at("1.z")).is_some(),
            "{}",
            doc.serialize()
        );
    }
}

#[test]
fn a_comment_never_swallows_the_rest_of_a_line() {
    let refused = |r: Result<String, MutateError>| matches!(r, Err(MutateError::Unsupported));
    let yaml = "a: 5 # five\nl: [9, 8]\nm: {q: 1}\n";
    assert!(refused(mv(Yaml, yaml, &["a"], target("l", 1))));
    assert!(refused(copy(Yaml, yaml, "a", target("m", 0))));
    // TOML: the comma goes before the last element's comment.
    assert_eq!(
        mv(
            Toml,
            "a = 3\nl = [\n  1,\n  2 # two\n]\nx = [\n  7,\n]\n",
            &["x.0"],
            target("l", 2)
        )
        .unwrap(),
        "a = 3\nl = [\n  1,\n  2, # two\n  7\n]\nx = [\n]\n"
    );
}

#[test]
fn a_block_row_keeps_its_shape_in_yaml() {
    let src = "m:\n  k:\n    a: 1\n    b: 2\nl:\n  -\n    - 1\n  - 2\n";
    let got = mv(Yaml, src, &["m.k"], target("l", 2)).unwrap();
    assert!(
        got.contains("  - 2\n  - k:\n      a: 1\n      b: 2\n"),
        "{got}"
    );
    let got = mv(Yaml, src, &["l.0"], target("l", 2)).unwrap();
    assert!(got.contains("l:\n  - 2\n  -\n    - 1\n"), "{got}");
    // Every row of the list, back into the list.
    assert_eq!(mv(Yaml, src, &["l.0", "l.1"], target("l", 0)).unwrap(), src);
}

#[test]
fn whole_toml_group_entries_stay_apart_and_keep_their_comments() {
    assert_eq!(
        mv(
            Toml,
            "[[g]]\n# one\na = 1\n[[g]]\nb = 2\n[[g]]\nc = 3\n",
            &["g.0", "g.1"],
            target("g", 3)
        )
        .unwrap(),
        "[[g]]\nc = 3\n[[g]]\n# one\na = 1\n[[g]]\nb = 2\n"
    );
}

#[test]
fn a_toml_list_holding_a_table_moves_whole() {
    assert_eq!(
        mv(Toml, "x = [[1, { a = 2 }]]\n", &["x.0"], target("", 1)).unwrap(),
        "x = []\nx_0 = [1, { a = 2 }]\n"
    );
}

/// Rows put back where they were: the comments around them do not join, and a group
/// or dotted table does not go away with its last row.
#[test]
fn rows_put_back_in_place_change_nothing() {
    let key = |k: &str| Seg::Key(k.into());
    let at = |parent: &[Seg], indexes: std::ops::RangeInclusive<usize>, sources: Vec<Path>| {
        (parent.to_vec(), indexes, sources)
    };
    let (a, b) = (vec![key("a")], vec![key("b")]);
    let toml = "# a\na = 1\n\n# b\nb = 2\n# c\nc = 3\n";
    let sections = "k = 1\n# a\n[a]\nx = 1\n# b\n[b]\ny = 1\n";
    for (format, src, (parent, indexes, sources)) in [
        (Toml, toml, at(&[], 1..=2, vec![a.clone()])),
        (Toml, toml, at(&[], 1..=4, vec![a.clone(), b.clone()])),
        (Toml, sections, at(&[], 2..=3, vec![a.clone()])),
        (
            Yaml,
            "# a\na: 1\n# b\nb: 2\n",
            at(&[], 1..=2, vec![a.clone()]),
        ),
        (
            Json,
            "{\n  // a\n  \"a\": 1,\n  // b\n  \"b\": 2\n}\n",
            at(&[], 1..=2, vec![a.clone()]),
        ),
        (
            Toml,
            "[[a]]\nx = 1\n",
            at(&a, 0..=1, vec![vec![key("a"), Seg::Index(0)]]),
        ),
        (
            Toml,
            "a.x = 1\na.y = 2\n",
            at(
                &a,
                0..=2,
                vec![vec![key("a"), key("x")], vec![key("a"), key("y")]],
            ),
        ),
    ] {
        for index in indexes {
            let mut doc = AnyDocument::from_str_as(src, format).unwrap();
            let got = doc.apply(Mutation::Move {
                sources: sources.clone(),
                target: Target {
                    parent: parent.clone(),
                    index,
                },
                on_collision: OnCollision::Cancel,
            });
            assert_eq!(got.unwrap(), src, "{sources:?} to {index}");
        }
    }
}

// ---- random documents, random selections, random destinations ----

/// A projected row reduced to what a move must preserve: the numbers it holds
/// and its rows, keys left out because the destination may assign one.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// One per comment line: neighbouring comments merge into one row.
    Comment(Vec<usize>),
    Data(Vec<usize>, Vec<Row>),
}

fn is_comment(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Comment(_))
}

fn row(n: &Node) -> Vec<Row> {
    if let NodeKind::Comment(text) = &n.kind {
        return text.lines().map(|l| Row::Comment(ids(l))).collect();
    }
    let mut own = if n.children.is_empty() {
        ids(n.value.as_deref().unwrap_or(""))
    } else {
        Vec::new()
    };
    own.extend(ids(n.trailing_comment.as_deref().unwrap_or("")));
    vec![Row::Data(own, n.children.iter().flat_map(row).collect())]
}

/// `rows` without their comment rows, and without the numbers in `skip`.
fn data(rows: &[Row], skip: &[usize]) -> Vec<Row> {
    rows.iter()
        .filter_map(|r| match r {
            Row::Comment(_) => None,
            Row::Data(own, inner) => Some(Row::Data(
                own.iter()
                    .copied()
                    .filter(|id| !skip.contains(id))
                    .collect(),
                data(inner, skip),
            )),
        })
        .collect()
}

/// The numbers in `rows` in the order the text has them; a container's own is
/// its trailing comment.
fn in_order(rows: &[Row]) -> Vec<usize> {
    rows.iter()
        .flat_map(|r| match r {
            Row::Comment(own) => own.clone(),
            Row::Data(own, inner) => [in_order(inner), own.clone()].concat(),
        })
        .collect()
}

/// `n` after the move, its new rows put `late` places further down.
fn moved(n: &Node, picked: &[Path], new: &[Row], target: &Target, late: usize) -> Vec<Row> {
    if is_comment(n) {
        return row(n);
    }
    let mut rows = Vec::new();
    let mut at = None;
    for (i, c) in n.children.iter().enumerate() {
        if n.path == target.parent && i == target.index {
            at = Some(rows.len());
        }
        if !picked.contains(&c.path) {
            rows.extend(moved(c, picked, new, target, late));
        }
    }
    if n.path == target.parent {
        let at = (at.unwrap_or(rows.len()) + late).min(rows.len());
        rows.splice(at..at, new.iter().cloned());
    }
    let Some(Row::Data(own, _)) = row(n).pop() else {
        unreachable!("a comment was handled above")
    };
    vec![Row::Data(own, rows)]
}

/// Whether the picked rows are neighbours but for comments, and `target` is beside
/// or between them.
fn in_place(dest: &Node, picked: &[Path], target: &Target) -> bool {
    let at: Vec<usize> = (0..dest.children.len())
        .filter(|&i| picked.contains(&dest.children[i].path))
        .collect();
    let (Some(&first), Some(&last)) = (at.first(), at.last()) else {
        return false;
    };
    at.len() == picked.len()
        && (first..=last + 1).contains(&target.index)
        && (first..=last).all(|i| at.contains(&i) || is_comment(&dest.children[i]))
}

const CASES: usize = 1500;

fn random_moves(format: DocFormat, seed: u64) {
    let mut rng = Rng(seed);
    let (mut done, mut stayed) = (0, 0);
    for _ in 0..CASES {
        let src = Gen::document(format, 1 + rng.below(1 << 60) as u64);
        let mut doc = AnyDocument::from_str_as(&src, format).unwrap();
        let tree = doc.project();
        fn pick(node: &Node, rng: &mut Rng, picked: &mut Vec<Path>, places: &mut Vec<Path>) {
            if matches!(node.kind, NodeKind::Scalar(_) | NodeKind::Comment(_)) {
                return;
            }
            places.push(node.path.clone());
            for child in &node.children {
                if rng.one_in(5) {
                    picked.push(child.path.clone());
                } else {
                    pick(child, rng, picked, places);
                }
            }
        }
        let (mut picked, mut places) = (Vec::new(), Vec::new());
        pick(&tree.root, &mut rng, &mut picked, &mut places);
        if picked.is_empty() {
            continue;
        }
        let parent = places[rng.below(places.len())].clone();
        let dest = tree.node_at(&parent).unwrap();
        let target = Target {
            index: rng.below(dest.children.len() + 1),
            parent,
        };
        let context = format!("\n{src}\nmove {picked:?} to {target:?}");
        let before = AnyDocument::from_str_as(&src, format).unwrap();
        let got = match doc.apply(Mutation::Move {
            sources: picked.clone(),
            target: target.clone(),
            on_collision: OnCollision::Rename,
        }) {
            Ok(got) => got,
            Err(e) => {
                assert_eq!(doc.serialize(), src, "a refused move changes nothing");
                let limit = matches!(e, MutateError::Unsupported) || format == Toml;
                assert!(limit && format != Json, "{e}{context}");
                continue;
            }
        };
        done += 1;
        if in_place(dest, &picked, &target) {
            assert_eq!(got, src, "{context}");
            stayed += 1;
            continue;
        }
        assert!(!got.contains('\0'), "{context}\n{got}");
        let sorted = |text: &str| {
            let mut v = ids(text);
            v.sort_unstable();
            v
        };
        assert_eq!(sorted(&got), sorted(&src), "{context}\n{got}");

        // TOML re-forms what enters or leaves a table (dotted keys, sections,
        // packed entries), so only moves between arrays keep the row's shape.
        let in_array = |p: &Path| matches!(p.last(), Some(Seg::Index(_)));
        let to_array = match dest.kind {
            NodeKind::Root => {
                src.starts_with('[') && format == Json
                    || tree
                        .root
                        .children
                        .iter()
                        .any(|c| !is_comment(c) && !c.read_only && in_array(&c.path))
            }
            _ => matches!(dest.kind, NodeKind::Array),
        };
        let from_group = |p: &Path| {
            let holder = tree.node_at(&p[..p.len() - 1]).unwrap();
            matches!(holder.kind, NodeKind::ArrayOfTables)
        };
        let keeps_shape = |p: &Path| in_array(p) && !from_group(p);
        if format == Toml && !(to_array && picked.iter().all(keeps_shape)) {
            continue;
        }
        let (comments, rows): (Vec<&Node>, Vec<&Node>) = picked
            .iter()
            .map(|p| tree.node_at(p).unwrap())
            .partition(|n| is_comment(n));
        let mut new: Vec<Row> = comments.into_iter().flat_map(row).collect();
        for n in rows {
            // A keyed row becomes a one-key object inside an array.
            new.extend(match n.path.last() {
                Some(Seg::Key(_)) if to_array => {
                    // Its comment stays at the end of the line.
                    let comment = ids(n.trailing_comment.as_deref().unwrap_or(""));
                    let mut inner = row(n);
                    if let (Json, Row::Data(own, _)) = (format, &mut inner[0]) {
                        own.truncate(own.len() - comment.len());
                        vec![Row::Data(comment, inner)]
                    } else {
                        vec![Row::Data(Vec::new(), inner)]
                    }
                }
                // A `- key: value` with no other key is that member in a map.
                Some(Seg::Index(_))
                    if format == Yaml
                        && !to_array
                        && matches!(n.kind, NodeKind::Table)
                        && n.children.iter().filter(|c| !is_comment(c)).count() == 1
                        && !before
                            .serialize_fragment(&n.path)
                            .trim_start()
                            .starts_with("-\n") =>
                {
                    n.children.iter().flat_map(row).collect()
                }
                _ => row(n),
            });
        }
        let have = row(&doc.project().root);
        // Comments that merged across the slot stay whole, ahead of it. Rows are
        // compared by structure; comments by their place in the text, because
        // the parent of a comment can depend on the rows around it.
        let kept = |v: Vec<usize>| -> Vec<usize> {
            let new = in_order(&new);
            v.into_iter().filter(|id| !new.contains(id)).collect()
        };
        let fits = (0..8).any(|late| {
            let want = moved(&tree.root, &picked, &new, &target, late);
            match format {
                Json => data(&want, &[]) == data(&have, &[]) && in_order(&want) == ids(&got),
                // A comment can belong to the block above it, which then ends
                // after the comment.
                Yaml => data(&want, &[]) == data(&have, &[]) && kept(ids(&got)) == kept(ids(&src)),
                Toml => data(&want, &[]) == data(&have, &[]),
            }
        });
        let want = moved(&tree.root, &picked, &new, &target, 0);
        assert!(fits, "{context}\n{got}\nwant {want:?}\nhave {have:?}");
    }
    assert!(done > CASES / 4, "only {done} moves went through");
    assert!(stayed > 10, "only {stayed} moves back in place");
}

#[test]
fn random_moves_json() {
    random_moves(Json, 0x51ed_270b);
}

#[test]
fn random_moves_toml() {
    random_moves(Toml, 0x2545_f491);
}

#[test]
fn random_moves_yaml() {
    random_moves(Yaml, 0x94d0_49bb);
}
