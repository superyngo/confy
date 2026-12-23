//! Deleting several rows at once: one edit, in document order, exactly the rows
//! that were selected.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, Mutation};
use confy_core::model::node::{Node, NodeKind, Path, Seg};
use confy_core::session::Session;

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

// ---- random documents, random selections ----

/// xorshift64: seeded, so a failure repeats.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

/// Builds documents in which every scalar and comment holds a unique
/// six-digit number, so what survived an edit can be read off the text.
struct Gen {
    rng: Rng,
    next: usize,
    out: String,
}

impl Gen {
    fn id(&mut self) -> usize {
        self.next += 1;
        self.next
    }
    fn comment(&mut self, pad: &str, mark: &str) {
        while self.rng.one_in(3) {
            let id = self.id();
            self.out.push_str(&format!("{pad}{mark} c{id}\n"));
        }
    }
    fn trailing(&mut self, mark: &str) {
        if self.rng.one_in(4) {
            let id = self.id();
            self.out.push_str(&format!(" {mark} t{id}"));
        }
    }

    /// `[…]` / `{…}` in JSON or TOML spelling.
    fn inline(&mut self, format: DocFormat, depth: usize) {
        let (mark, sep) = match format {
            Json => ("//", ": "),
            Toml => ("#", " = "),
            Yaml => ("#", ": "),
        };
        let table = self.rng.one_in(2);
        // TOML inline tables and YAML flow collections stay on one line.
        let multiline =
            format == Json && self.rng.one_in(2) || format == Toml && !table && self.rng.one_in(2);
        let pad = "  ".repeat(depth + 1);
        let n = self.rng.below(5);
        self.out.push(if table { '{' } else { '[' });
        if multiline {
            self.out.push('\n');
        }
        for i in 0..n {
            if multiline {
                self.comment(&pad, mark);
                self.out.push_str(&pad);
            }
            if table {
                let quote = if format == Json { "\"" } else { "" };
                self.out.push_str(&format!("{quote}k{i}{quote}{sep}"));
            }
            if depth < 3 && self.rng.one_in(3) {
                self.inline(format, depth + 1);
            } else {
                let id = self.id();
                self.out.push_str(&id.to_string());
            }
            if i + 1 < n {
                self.out.push(',');
                if !multiline {
                    self.out.push(' ');
                }
            }
            if multiline {
                self.trailing(mark);
                self.out.push('\n');
            }
        }
        if multiline {
            self.comment(&pad, mark);
            self.out.push_str(&"  ".repeat(depth));
        }
        self.out.push(if table { '}' } else { ']' });
    }

    fn toml_entries(&mut self) {
        for i in 0..self.rng.below(4) {
            self.comment("", "#");
            let dotted = ["", "d.", "d.e."][self.rng.below(3)];
            self.out.push_str(&format!("{dotted}k{i} = "));
            if self.rng.one_in(2) {
                self.inline(Toml, 0);
            } else {
                let id = self.id();
                self.out.push_str(&id.to_string());
            }
            self.trailing("#");
            self.out.push('\n');
            if self.rng.one_in(4) {
                self.out.push('\n');
            }
        }
    }

    fn toml(&mut self) {
        self.toml_entries();
        for i in 0..self.rng.below(5) {
            let header = match self.rng.below(4) {
                0 => format!("[s{i}]"),
                1 => format!("[p.s{i}]"),
                2 => format!("[p.t{i}]\nx = {}\n[p.t{i}.sub]", self.id()),
                _ => "[[g]]".to_string(),
            };
            self.out.push_str(&header);
            self.out.push('\n');
            self.toml_entries();
        }
    }

    fn yaml(&mut self, depth: usize) {
        let pad = "  ".repeat(depth);
        let map = self.rng.one_in(2);
        for i in 0..1 + self.rng.below(4) {
            self.comment(&pad, "#");
            let lead = if map { format!("k{i}:") } else { "-".into() };
            self.out.push_str(&format!("{pad}{lead}"));
            match self.rng.below(if depth < 3 { 4 } else { 2 }) {
                0 => {
                    let id = self.id();
                    self.out.push_str(&format!(" {id}"));
                    self.trailing("#");
                    self.out.push('\n');
                }
                1 => {
                    self.out.push(' ');
                    self.inline(Yaml, 0);
                    self.out.push('\n');
                }
                _ => {
                    self.out.push('\n');
                    self.yaml(depth + 1);
                }
            }
        }
    }
}

fn ids(text: &str) -> Vec<usize> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|w| w.len() == 6)
        .map(|w| w.parse().unwrap())
        .collect()
}

fn random_deletes(format: DocFormat, seed: u64) {
    let mut rng = Rng(seed);
    let mut cases = 0;
    for _ in 0..1500 {
        let mut g = Gen {
            rng: Rng(1 + rng.below(1 << 60) as u64),
            next: 100_000,
            out: String::new(),
        };
        match format {
            Json => {
                g.inline(Json, 0);
                g.out.push('\n');
            }
            Toml => g.toml(),
            Yaml => g.yaml(0),
        }
        let src = g.out;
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
