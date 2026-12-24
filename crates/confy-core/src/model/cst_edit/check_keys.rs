//! The check for keys defined twice, run on every opened or edited document: the parser
//! looks at syntax only, so a repeated `[a]` parses clean. taplo's own check copies
//! a table's whole key map for every key it adds, which made each edit of a table
//! with thousands of keys take a second.

use crate::model::cst_project::{header_path, key_segments};
use crate::model::document::MutateError;
use crate::model::node::Seg;
use std::collections::HashMap;
use taplo::rowan::TextRange;
use taplo::syntax::{SyntaxKind, SyntaxNode};

/// What a key stands for, by the way it came to be.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Only named on the way to a longer header; `[a]` may still open it once.
    Implied,
    /// Opened by its own `[a]`, or one entry of a [`Kind::Group`].
    Table,
    /// Made by a dotted key; more dotted keys and sub-tables may join it.
    Dotted,
    /// `[[a]]`; its one child is the entry that was opened last.
    Group,
    Array,
    /// An inline table or a scalar, which nothing can be added to.
    Closed,
}

struct Item {
    kind: Kind,
    children: HashMap<String, usize>,
    /// The open entry of a [`Kind::Group`].
    entry: usize,
}

#[derive(Default)]
struct Keys(Vec<Item>);

impl Keys {
    fn add(&mut self, kind: Kind) -> usize {
        self.0.push(Item {
            kind,
            children: HashMap::new(),
            entry: 0,
        });
        self.0.len() - 1
    }

    fn add_child(&mut self, parent: usize, key: String, kind: Kind) -> usize {
        let id = self.add(kind);
        self.0[parent].children.insert(key, id);
        id
    }

    /// The table a header's `key` leads through, made if it is new.
    fn step(&mut self, at: usize, key: String) -> Result<usize, MutateError> {
        let Some(&next) = self.0[at].children.get(&key) else {
            return Ok(self.add_child(at, key, Kind::Implied));
        };
        match self.0[next].kind {
            Kind::Group => Ok(self.0[next].entry),
            Kind::Array => Err(not_a_group()),
            Kind::Closed => Err(MutateError::Illegal("expected table".into())),
            Kind::Implied | Kind::Table | Kind::Dotted => Ok(next),
        }
    }

    /// Open the table of a `[…]` or `[[…]]` header.
    fn open(&mut self, header: &SyntaxNode) -> Result<usize, MutateError> {
        let mut path = keys(header_path(header));
        let Some(last) = path.pop() else { return Ok(0) };
        let mut at = 0;
        for key in path {
            at = self.step(at, key)?;
        }
        let old = self.0[at].children.get(&last).copied();
        if header.kind() == SyntaxKind::TABLE_ARRAY_HEADER {
            let group = match old {
                Some(id) if self.0[id].kind == Kind::Group => id,
                Some(_) => return Err(not_a_group()),
                None => self.add_child(at, last, Kind::Group),
            };
            let entry = self.add(Kind::Table);
            self.0[group].entry = entry;
            return Ok(entry);
        }
        match old {
            Some(id) if self.0[id].kind == Kind::Implied => {
                self.0[id].kind = Kind::Table;
                Ok(id)
            }
            Some(_) => Err(MutateError::Collision(last)),
            None => Ok(self.add_child(at, last, Kind::Table)),
        }
    }

    /// Define the key of `entry` in the table `at`.
    fn define(&mut self, mut at: usize, entry: &SyntaxNode) -> Result<(), MutateError> {
        let child = |k| entry.children().find(|c| c.kind() == k);
        let mut path = child(SyntaxKind::KEY)
            .map(|k| keys(key_segments(&k)))
            .unwrap_or_default();
        let value = child(SyntaxKind::VALUE).and_then(|v| v.first_child());
        let Some(last) = path.pop() else {
            return Ok(());
        };
        for key in path {
            at = match self.0[at].children.get(&key) {
                Some(&id) if matches!(self.0[id].kind, Kind::Dotted | Kind::Implied) => {
                    // A later `[a]` may not open it any more.
                    self.0[id].kind = Kind::Dotted;
                    id
                }
                Some(_) => return Err(MutateError::Collision(key)),
                None => self.add_child(at, key, Kind::Dotted),
            };
        }
        if self.0[at].children.contains_key(&last) {
            return Err(MutateError::Collision(last));
        }
        let kind = match &value {
            Some(v) if v.kind() == SyntaxKind::ARRAY => Kind::Array,
            _ => Kind::Closed,
        };
        self.add_child(at, last, kind);
        value.map_or(Ok(()), |v| check_value(&v))
    }
}

fn not_a_group() -> MutateError {
    MutateError::Illegal("expected array of tables".into())
}

fn keys(path: Vec<Seg>) -> Vec<String> {
    path.into_iter()
        .filter_map(|s| match s {
            Seg::Key(k) => Some(k),
            Seg::Index(_) => None,
        })
        .collect()
}

/// Check the inline tables in `value`, an array or an inline table.
fn check_value(value: &SyntaxNode) -> Result<(), MutateError> {
    if value.kind() == SyntaxKind::INLINE_TABLE {
        let mut table = Keys::default();
        let root = table.add(Kind::Table);
        for entry in value.children().filter(|c| c.kind() == SyntaxKind::ENTRY) {
            table.define(root, &entry)?;
        }
        return Ok(());
    }
    let items = value.children().filter_map(|v| v.first_child());
    items.into_iter().try_for_each(|v| check_value(&v))
}

/// Refuse a document that defines a key twice or adds to a value that is closed. The
/// range is that of the line at fault.
pub(crate) fn check_keys(syntax: &SyntaxNode) -> Result<(), (MutateError, TextRange)> {
    let mut doc = Keys::default();
    let mut at = doc.add(Kind::Table);
    for n in syntax.children() {
        match n.kind() {
            SyntaxKind::TABLE_HEADER | SyntaxKind::TABLE_ARRAY_HEADER => {
                at = doc.open(&n).map_err(|e| (e, n.text_range()))?;
            }
            SyntaxKind::ENTRY => doc.define(at, &n).map_err(|e| (e, n.text_range()))?,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(src: &str) -> Result<(), String> {
        let parse = taplo::parser::parse(src);
        assert!(parse.errors.is_empty(), "{src}");
        check_keys(&parse.into_syntax()).map_err(|(e, _)| e.to_string())
    }

    fn taplo_verdict(src: &str) -> Result<(), String> {
        let dom = taplo::parser::parse(src).into_dom();
        let first = dom.validate().err().and_then(|mut e| e.next());
        first.map_or(Ok(()), |e| Err(e.to_string()))
    }

    /// taplo misses these: it does not look below the entries of an array, and
    /// forgets that `[a]` was opened when `[a.b]` came first.
    #[test]
    fn repeats_that_taplo_misses_are_refused() {
        for src in [
            "[[a]]\n[a.b]\n[a.b]\n",
            "[[a]]\n[a.b]\nx = 1\nx = 2\n",
            "a = [[{ x = 1, x = 2 }]]\n",
            "[a.b]\n[a]\n[a]\n",
            "[a.b.c]\n[a]\nb.d = 1\n[a.b]\n",
        ] {
            assert_eq!(taplo_verdict(src), Ok(()), "{src}");
            assert!(verdict(src).is_err(), "{src}");
        }
        // Each entry of a group starts afresh.
        assert_eq!(verdict("[[a]]\n[a.b]\n[[a]]\n[a.b]\n"), Ok(()));
    }

    /// Random documents over few keys, so that they clash often.
    #[test]
    fn agrees_with_taplo() {
        let mut seed = 7u64;
        let mut pick = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let (mut same, mut refused) = (0, 0);
        for _ in 0..10_000 {
            let mut src = String::new();
            for _ in 0..1 + pick(6) {
                let key = (0..1 + pick(3))
                    .map(|_| ["a", "b", "'a'"][pick(3) as usize])
                    .collect::<Vec<_>>()
                    .join(".");
                src += &match pick(9) {
                    0..=2 => format!("[{key}]\n"),
                    3 => format!("[[{key}]]\n"),
                    4 => format!("{key} = {{ a = 1, {key} = 2 }}\n"),
                    5 => format!("{key} = {{}}\n"),
                    6 => format!("{key} = [1]\n"),
                    _ => format!("{key} = 1\n"),
                };
            }
            let (ours, theirs) = (verdict(&src), taplo_verdict(&src));
            if theirs.is_err() {
                assert!(ours.is_err(), "taplo: {theirs:?}\n{src}");
                refused += 1;
            }
            // Where taplo may have missed a repeat.
            let blind = src.contains("[[") || src.matches("\n[").count() > 1;
            if !blind {
                assert_eq!(ours.is_ok(), theirs.is_ok(), "{ours:?}\n{src}");
                same += 1;
            }
        }
        assert!(same > 2_000 && refused > 2_000, "{same} {refused}");
    }
}
