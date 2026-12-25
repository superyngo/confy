//! In JSON spread over lines, a row edit changes its own row and at most one comma
//! beside it: blank lines, rows that share a line, uneven indents, spaces before a
//! comment, commas at the start of a line and a trailing comma stay as written.

use confy_core::model::any_doc::AnyDocument;
use confy_core::model::document::{ConfigDocument, DocFormat, Mutation, OnCollision, Target};
use confy_core::model::node::{Node, NodeKind, Seg};

#[allow(dead_code)] // Only the random numbers are used here.
mod common;
use common::Rng;

const CASES: usize = 6000;
const NEW: &str = "999999";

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
    fn gap(&mut self, pad: &str) {
        while self.rng.one_in(4) {
            let id = self.id();
            self.out += &match self.rng.below(4) {
                0 => format!("{pad}// c{id}\n"),
                1 => format!("{pad}/* b{id} */\n"),
                _ => "\n".to_string(),
            };
        }
    }
    fn collection(&mut self, depth: usize) {
        let object = self.rng.one_in(2);
        let comma_first = self.rng.one_in(5);
        let trailing = !comma_first && self.rng.one_in(4);
        let n = self.rng.below(5);
        let pad = "  ".repeat(depth + 1);
        self.out += if object { "{\n" } else { "[\n" };
        let mut line_start = true;
        for i in 0..n {
            if line_start {
                self.gap(&pad);
                self.out += &pad;
                if self.rng.one_in(6) {
                    self.out += "   ";
                }
            }
            if comma_first && i > 0 {
                self.out += ", ";
            }
            if object {
                self.out += &format!("\"k{i}\"{}", [": ", " :  "][self.rng.below(2)]);
            }
            if depth < 2 && self.rng.one_in(3) {
                self.collection(depth + 1);
            } else {
                let id = self.id();
                self.out += &id.to_string();
            }
            if !comma_first && (i + 1 < n || trailing) {
                self.out += ",";
            }
            line_start = comma_first || i + 1 == n || !self.rng.one_in(4);
            if !line_start {
                self.out += " ";
                continue;
            }
            let id = self.id();
            match self.rng.below(8) {
                0 => self.out += &format!("{}// t{id}", " ".repeat(1 + id % 4)),
                1 => self.out += &format!(" /* t{id} */"),
                _ => {}
            }
            self.out += "\n";
        }
        self.gap(&pad);
        self.out += &"  ".repeat(depth);
        self.out += if object { "}" } else { "]" };
    }
}

fn is_comment(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Comment(_))
}

fn no_commas(text: &str) -> String {
    text.replace(',', "")
}

/// The one stretch in which two texts differ, as each of them has it.
fn changed<'a>(old: &'a str, new: &'a str) -> (&'a str, &'a str) {
    let same = |a: &mut dyn Iterator<Item = (u8, u8)>| a.take_while(|(a, b)| a == b).count();
    let head = same(&mut old.bytes().zip(new.bytes()));
    let (o, n) = (&old[head..], &new[head..]);
    let tail = same(&mut o.bytes().rev().zip(n.bytes().rev()));
    (&o[..o.len() - tail], &n[..n.len() - tail])
}

/// The text without comments and spaces.
fn bare(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let line = line.split("//").next().unwrap();
        let line = match line.split_once("/*") {
            Some((a, b)) => format!("{a}{}", b.split_once("*/").unwrap().1),
            None => line.to_string(),
        };
        out += &line.replace(' ', "");
    }
    // A key may end in a digit too.
    let parts = out.split('"').enumerate();
    let parts: Vec<_> = parts
        .map(|(i, p)| if i % 2 == 1 { "k" } else { p })
        .collect();
    parts.join("\"")
}

/// Every comma that has to be there is, and no other, but for trailing ones.
fn commas_are_right(text: &str) -> bool {
    let b = bare(text);
    let missing = b.as_bytes().windows(2).any(|w| {
        (w[0].is_ascii_digit() || b"}]".contains(&w[0])) && b"\"{[".contains(&w[1])
            || b"}]".contains(&w[0]) && w[1].is_ascii_digit()
    });
    !missing && ![",,", "[,", "{,"].iter().any(|bad| b.contains(bad))
}

fn trailing_commas(text: &str) -> usize {
    let b = bare(text);
    b.matches(",]").count() + b.matches(",}").count()
}

fn numbers(text: &str) -> Vec<String> {
    let mut all: Vec<String> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|w| w.len() == 6)
        .map(str::to_string)
        .collect();
    all.sort();
    all
}

fn blank_lines(text: &str) -> usize {
    // A row that is commented out takes the blank lines in it along.
    let blank = |l: &&str| matches!(l.trim(), "" | "//");
    text.lines().filter(blank).count()
}

#[test]
fn an_edit_leaves_the_text_around_its_row_alone() {
    let mut rng = Rng(0x3c6e_f372);
    let mut done = [0; 6];
    for _ in 0..CASES {
        let mut g = Gen {
            rng: Rng(1 + rng.below(1 << 60) as u64),
            next: 100_000,
            out: String::new(),
        };
        g.collection(0);
        let src = g.out + "\n";
        let mut doc = AnyDocument::from_str_as(&src, DocFormat::Json).unwrap();
        let tree = doc.project();
        let (mut nodes, mut at) = (vec![&tree.root], 0);
        while at < nodes.len() {
            nodes.extend(&nodes[at].children);
            at += 1;
        }
        let what = rng.below(6);
        let homes: Vec<_> = nodes
            .iter()
            .filter(|n| {
                n.path.is_empty() || matches!(n.kind, NodeKind::Array) || !n.children.is_empty()
            })
            .collect();
        let home = homes[rng.below(homes.len())];
        let target = Target {
            parent: home.path.clone(),
            index: rng.below(home.children.len() + 1),
        };
        let line_comments: Vec<_> = nodes
            .iter()
            .filter(|n| is_comment(n) && !n.read_only)
            .collect();
        let lives: Vec<_> = nodes
            .iter()
            .filter(|n| !is_comment(n) && !n.path.is_empty())
            .collect();
        // What of the old text may change.
        let mut own = String::new();
        let edit = match what {
            0 => Mutation::Insert {
                target,
                fragment: NEW.into(),
                on_collision: OnCollision::Cancel,
                suggested_key: Some("new".into()),
            },
            1 => Mutation::InsertComment {
                target,
                text: format!("// {NEW}"),
            },
            2 | 5 if !lives.is_empty() => {
                let path = lives[rng.below(lives.len())].path.clone();
                own = doc.serialize_fragment(&path);
                Mutation::Remark { path }
            }
            3 if !line_comments.is_empty() => {
                let path = line_comments[rng.below(line_comments.len())].path.clone();
                own = doc.serialize_fragment(&path);
                let text = format!("// {NEW}");
                Mutation::EditComment { path, text }
            }
            4 if !lives.is_empty() => {
                let path = lives[rng.below(lives.len())].path.clone();
                if target.parent.starts_with(&path) {
                    continue;
                }
                Mutation::Move {
                    sources: vec![path],
                    target,
                    on_collision: OnCollision::Rename,
                }
            }
            _ => continue,
        };
        let mut before = src.clone();
        let mut context = format!("\n{src}\n{edit:?}");
        let mut got = match doc.apply(edit) {
            Ok(got) => got,
            Err(e) => panic!("{e}{context}"),
        };
        if what == 5 {
            // And back again: the comment that holds the row.
            let first = own.lines().next().unwrap().trim();
            let tree = doc.project();
            let (mut nodes, mut at) = (vec![&tree.root], 0);
            while at < nodes.len() {
                nodes.extend(&nodes[at].children);
                at += 1;
            }
            let held = nodes.iter().find(|n| {
                matches!(&n.kind, NodeKind::Comment(t) if t.starts_with(&format!("// {}", first.split(' ').next().unwrap())))
            });
            let Some(path) = held.map(|n| n.path.clone()) else {
                continue;
            };
            own = doc.serialize_fragment(&path);
            before = got.clone();
            context = format!("\n{before}\nback: {path:?}");
            if doc.apply(Mutation::Remark { path }).is_err() {
                continue;
            }
            got = doc.serialize();
        }
        done[what] += 1;
        let context = format!("{context}\n{got}");
        assert!(commas_are_right(&got), "commas{context}");
        let blank = (blank_lines(&got), blank_lines(&before));
        assert_eq!(blank.0, blank.1, "blank lines{context}");
        if what == 2 || what == 4 {
            assert!(
                trailing_commas(&got) <= trailing_commas(&before),
                "{context}"
            );
        }
        if what == 4 {
            assert_eq!(numbers(&got), numbers(&before), "{context}");
            continue;
        }
        let (a, b) = (no_commas(&before), no_commas(&got));
        let (old, _) = changed(&a, &b);
        let ink = |t: &str| t.split_whitespace().map(str::len).sum::<usize>();
        assert!(ink(old) <= ink(&own), "{old:?}{context}");
        if own.is_empty() {
            assert!(old.trim().is_empty() && old.len() <= 1, "{old:?}{context}");
        }
        if what != 5 && what != 2 {
            assert_eq!(trailing_commas(&got), trailing_commas(&before), "{context}");
        }
        let added = numbers(&got).len() as isize - numbers(&before).len() as isize;
        let lost = numbers(&own).len() as isize;
        let want = match what {
            0 | 1 => 1,
            3 => 1 - lost,
            _ => 0,
        };
        assert_eq!(added, want, "{context}");
    }
    assert!(done.iter().all(|n| *n > CASES / 30), "only {done:?}");
}

fn after(src: &str, m: Mutation) -> String {
    let mut doc = AnyDocument::from_str_as(src, DocFormat::Json).unwrap();
    doc.apply(m).unwrap();
    doc.serialize()
}

fn key(k: &str) -> Vec<Seg> {
    vec![Seg::Key(k.into())]
}

fn insert(index: usize, fragment: &str, on_collision: OnCollision) -> Mutation {
    Mutation::Insert {
        target: Target {
            parent: vec![],
            index,
        },
        fragment: fragment.into(),
        on_collision,
        suggested_key: None,
    }
}

const ROWS: &str =
    "{\n  // note\n\n  \"a\": 1,   // x\n\n  \"b\": 2, \"c\": 3,\n\n    \"d\": 4,\n}\n";

#[test]
fn a_new_row_goes_right_below_the_row_above_it() {
    let new = insert(2, "\"n\": 0", OnCollision::Cancel);
    let want = ROWS.replace("// x\n", "// x\n  \"n\": 0,\n");
    assert_eq!(after(ROWS, new), want);
    let new = insert(3, "\"n\": 0", OnCollision::Cancel);
    let want = ROWS.replace("\"c\"", "\"n\": 0, \"c\"");
    assert_eq!(after(ROWS, new), want);
    let new = insert(9, "\"n\": 0", OnCollision::Cancel);
    let want = ROWS.replace("\"d\": 4,\n", "\"d\": 4,\n    \"n\": 0,\n");
    assert_eq!(after(ROWS, new), want);
}

#[test]
fn a_row_commented_out_and_back_leaves_the_rest() {
    let out = after(ROWS, Mutation::Remark { path: key("d") });
    assert_eq!(out, ROWS.replace("\"d\": 4,", "// \"d\": 4"));
    let out = after(ROWS, Mutation::Remark { path: key("b") });
    let want = ROWS.replace("\"b\": 2, \"c\"", "// \"b\": 2\n  \"c\"");
    assert_eq!(out, want);
}

#[test]
fn commas_at_the_start_of_a_line_stay_there() {
    let src = "{\n    \"a\": 1\n  , \"b\": 2\n  , \"c\": 3\n}\n";
    let out = after(src, Mutation::Remark { path: key("b") });
    assert_eq!(out, "{\n    \"a\": 1\n  // \"b\": 2\n  , \"c\": 3\n}\n");
    let out = after(src, Mutation::Remark { path: key("c") });
    assert_eq!(out, "{\n    \"a\": 1\n  , \"b\": 2\n  // \"c\": 3\n}\n");
}

#[test]
fn overwriting_a_row_leaves_the_rest() {
    let new = insert(2, "\"d\": 9", OnCollision::Overwrite);
    let want = ROWS
        .replace("// x\n", "// x\n  \"d\": 9,\n")
        .replace("    \"d\": 4,\n", "");
    assert_eq!(after(ROWS, new), want);
}

/// With the commas at the start of the lines, the first row's comma is on the next row's line.
#[test]
fn the_first_row_goes_when_commas_start_the_lines() {
    for (src, want) in [
        (
            "{\n    \"a\": 1\n  , \"b\": 2\n  , \"c\": 3\n}\n",
            "{\n    \"b\": 2\n  , \"c\": 3\n}\n",
        ),
        (
            "{\n    \"a\": 1 // x\n  , \"b\": 2\n}\n",
            "{\n    \"b\": 2\n}\n",
        ),
        (
            "{\n    \"a\": 1\n  ,\n    \"b\": 2\n}\n",
            "{\n    \"b\": 2\n}\n",
        ),
        (
            "{\n    \"a\": 1\n\n    // about b\n  , \"b\": 2\n}\n",
            "{\n\n    // about b\n   \"b\": 2\n}\n",
        ),
        (
            "{\n    \"a\": 1\n  , // about b\n    \"b\": 2\n}\n",
            "{\n   // about b\n    \"b\": 2\n}\n",
        ),
    ] {
        let mut doc = AnyDocument::from_str_as(src, DocFormat::Json).unwrap();
        let path = vec![Seg::Key("a".into())];
        assert_eq!(doc.apply(Mutation::Delete { path }).unwrap(), want, "{src}");
    }
}
