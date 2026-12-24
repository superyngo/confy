//! Deleting several rows at once: one edit, in document order, exactly the rows
//! that were selected.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, MutateError, Mutation};
use confy_core::model::node::{Node, NodeKind, Path, Seg};
use confy_core::session::Session;

mod common;
use common::{ids, Gen, Rng};

use DocFormat::{Json, Toml, Yaml};

fn k(s: &str) -> Seg {
    Seg::Key(s.into())
}

fn session(src: &str, format: DocFormat, selected: &[Path]) -> Session {
    let mut s = Session::new(AnyDocument::from_str_as(src, format).unwrap());
    s.expand_all();
    s.cursor = selected[0].clone();
    s.selection.set_all(selected.iter().cloned());
    s
}

const ARRAYS: [(DocFormat, &str); 4] = [
    (Json, "{\n  \"x\": [\"a\", \"b\", \"c\", \"d\"]\n}\n"),
    (Toml, "x = [\"a\", \"b\", \"c\", \"d\"]\n"),
    (Yaml, "x:\n  - a\n  - b\n  - c\n  - d\n"),
    (Yaml, "x: [a, b, c, d]\n"),
];

/// A `HashSet` picks a new order per instance, so repeat enough to see several.
const REPEATS: usize = 32;

#[test]
fn deletes_the_selected_array_elements_and_nothing_else() {
    let after = [
        "{\n  \"x\": [\"c\", \"d\"]\n}\n",
        "x = [\"c\", \"d\"]\n",
        "x:\n  - c\n  - d\n",
        "x: [c, d]\n",
    ];
    let ab = [vec![k("x"), Seg::Index(0)], vec![k("x"), Seg::Index(1)]];
    for ((format, src), want) in ARRAYS.into_iter().zip(after) {
        for _ in 0..REPEATS {
            let mut s = session(src, format, &ab);
            s.delete_selected();
            assert_eq!(s.serialize().unwrap(), want);
            // `x[0]`/`x[1]` resolve again, but to c and d: not selected.
            assert!(s.selection.is_empty());
            s.undo();
            assert_eq!(s.serialize().unwrap(), src, "one undo step");
        }
    }
}

#[test]
fn copy_and_cut_keep_document_order() {
    let cba = [2, 1, 0].map(|i| vec![k("x"), Seg::Index(i)]);
    for (format, src) in ARRAYS {
        for _ in 0..REPEATS {
            let mut s = session(src, format, &cba);
            s.copy_selected();
            let copied = s.clipboard.as_ref().unwrap().fragments.concat();
            let at = |c: &str| copied.find(c).unwrap();
            assert!(at("a") < at("b") && at("b") < at("c"), "{copied:?}");
        }
    }
}

#[test]
fn a_read_only_row_refuses_the_whole_delete() {
    let src = "a: 1\nb: &x 2\nc: 3\nd: 4\n";
    for _ in 0..REPEATS {
        let mut s = session(src, Yaml, &[vec![k("a")], vec![k("b")], vec![k("c")]]);
        s.delete_selected();
        assert_eq!(s.serialize().unwrap(), src);
        assert_eq!(s.selected_paths().len(), 3, "selection kept for a retry");
    }
}

#[test]
fn json_delete_takes_the_rows_own_trailing_comment() {
    let src = "{\n  \"a\": 1, // about a\n  \"b\": 2, // about b\n  // standalone\n  \"c\": 3 // about c\n}\n";
    let del = |key: &str| {
        let mut d = AnyDocument::from_str_as(src, Json).unwrap();
        d.apply(Mutation::Delete { path: vec![k(key)] }).unwrap()
    };
    assert_eq!(
        del("b"),
        "{\n  \"a\": 1, // about a\n  // standalone\n  \"c\": 3 // about c\n}\n"
    );
    assert_eq!(
        del("a"),
        "{\n  \"b\": 2, // about b\n  // standalone\n  \"c\": 3 // about c\n}\n"
    );
    assert!(!del("c").contains("about c"));
}

#[test]
fn json_delete_of_the_last_row_leaves_no_comma() {
    let del = |src: &str, p: &[Seg]| {
        let mut d = AnyDocument::from_str_as(src, Json).unwrap();
        d.apply(Mutation::Delete { path: p.to_vec() }).unwrap()
    };
    let src = "{\n  \"a\": 1, // about a\n  // note\n  \"b\": 2 // about b\n}\n";
    assert_eq!(
        del(src, &[k("b")]),
        "{\n  \"a\": 1 // about a\n  // note\n}\n"
    );
    let src = "{ \"a\": [1, /* x */ 2] }\n";
    assert_eq!(
        del(src, &[k("a"), Seg::Index(2)]),
        "{ \"a\": [1 /* x */ ] }\n"
    );
    // A file that ends its lists with a comma keeps doing so.
    let src = "{\n  \"a\": 1, // about a\n  \"b\": 2,\n}\n";
    assert_eq!(del(src, &[k("b")]), "{\n  \"a\": 1, // about a\n}\n");
}

// ---- random documents, random selections ----

fn random_deletes(format: DocFormat, seed: u64) {
    let mut rng = Rng(seed);
    let mut cases = 0;
    for _ in 0..1500 {
        let src = Gen::document(format, 1 + rng.below(1 << 60) as u64);
        let Ok(mut doc) = AnyDocument::from_str_as(&src, format) else {
            panic!("generated an invalid document:\n{src}");
        };
        fn pick(node: &Node, rng: &mut Rng, picked: &mut Vec<Path>) {
            for child in &node.children {
                if rng.one_in(4) {
                    picked.push(child.path.clone());
                } else {
                    pick(child, rng, picked);
                }
            }
        }
        let mut picked = Vec::new();
        pick(&doc.project().root, &mut rng, &mut picked);
        if picked.is_empty() {
            continue;
        }
        cases += 1;
        let tree = doc.project();
        let mut gone: Vec<usize> = Vec::new();
        for p in &picked {
            let node = tree.node_at(p).unwrap();
            // An array of tables split by another section has no fragment of its
            // own; its entries do.
            if matches!(node.kind, NodeKind::ArrayOfTables) {
                for entry in &node.children {
                    gone.extend(ids(&doc.serialize_fragment(&entry.path)));
                }
            } else {
                gone.extend(ids(&doc.serialize_fragment(p)));
            }
        }
        let mut want = ids(&src);
        want.retain(|id| !gone.contains(id));
        // The order the paths arrive in must not matter.
        for i in (1..picked.len()).rev() {
            picked.swap(i, rng.below(i + 1));
        }
        let got = doc.apply(Mutation::DeleteMany {
            paths: picked.clone(),
        });
        // Generated `<<:` entries are read-only, and so is a row that holds one.
        fn read_only(n: &Node) -> bool {
            n.read_only || n.children.iter().any(read_only)
        }
        if picked.iter().any(|p| read_only(tree.node_at(p).unwrap())) {
            assert!(matches!(got, Err(MutateError::Unsupported)), "{got:?}");
            continue;
        }
        let got = got.unwrap_or_else(|e| panic!("{e}\n{src}\n{picked:?}"));
        assert_eq!(ids(&got), want, "\n{src}\ndeleted {picked:?}\n{got}");
    }
    assert!(cases > 700, "only {cases} documents had anything to delete");
}

#[test]
fn random_deletes_json() {
    random_deletes(Json, 0x9e37_79b9);
}

#[test]
fn random_deletes_toml() {
    random_deletes(Toml, 0x7f4a_7c15);
}

#[test]
fn random_deletes_yaml() {
    random_deletes(Yaml, 0xbf58_476d);
}
