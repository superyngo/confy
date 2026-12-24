//! `CstDocument` — the lossless-CST backend (migration in progress; see
//! `docs/plan/2026-06-08-cst-backend-migration.md`).
//!
//! The source of truth is a [`taplo`] rowan syntax tree. Unlike `toml_edit`, every
//! byte — including `# comment`, whitespace and newlines — is a real token with a
//! position, so a standalone comment is a *first-class, independently-positioned
//! node* (not decor glued to the following item) and `serialize()` is a lossless
//! token concatenation.
//!
//! `load`/`serialize` guarantee a byte-identical round-trip; `project` rebuilds
//! the NodeTree and `apply` commits mutations atomically. `CstDocument` is the
//! shipping TOML backend (the original `toml_edit`-based `TomlDocument` was
//! retired after it reached parity).

use taplo::syntax::SyntaxNode;

use crate::model::document::{ConfigDocument, DocFormat, KindTarget, MutateError, Mutation};
use crate::model::node::{Format, NodeKind, NodeTree, Seg};

pub struct CstDocument {
    /// The rowan syntax tree root — the single source of truth.
    pub(crate) syntax: SyntaxNode,
    pub(crate) original: String,
    /// True while `syntax` differs from `original`. Recomputed at each of the
    /// four points that can change the text (`from_str`, `mark_saved`, `apply`,
    /// `replace_from_str`) — each already has the new serialization in hand, so
    /// this costs nothing and keeps `is_dirty` O(1) instead of re-serializing
    /// the whole document on every call (it is read once per keystroke via the
    /// session snapshot). An edit back to `original` still reads clean, because
    /// the comparison is against the baseline text, not a sticky flag.
    pub(crate) dirty: bool,
    /// Display label for the projection root (the host sets it from the source
    /// path on load); not a filesystem handle.
    pub(crate) filename: String,
}

impl ConfigDocument for CstDocument {
    fn project(&self) -> NodeTree {
        crate::model::cst_project::project(&self.syntax, &self.filename)
    }

    fn serialize(&self) -> String {
        self.syntax.to_string()
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn serialize_fragment(&self, path: &[crate::model::node::Seg]) -> String {
        if path.is_empty() {
            return self.serialize();
        }
        crate::model::cst_edit::serialize_fragment(&self.syntax, path)
    }

    fn serialize_fragment_relative(&self, path: &[crate::model::node::Seg]) -> String {
        if path.is_empty() {
            return self.serialize();
        }
        crate::model::cst_edit::serialize_fragment_relative(&self.syntax, path)
    }

    fn apply(&mut self, m: Mutation) -> Result<String, MutateError> {
        // Mutate a copy and commit only on success (free atomic rollback).
        // `cst_edit::apply` returns the already-normalized immutable tree and its
        // serialization, both produced by the single serialize + re-parse it needs
        // for its key check — so there is nothing left to recompute here.
        let (syntax, text) = crate::model::cst_edit::apply(&self.syntax, m)?;
        self.dirty = text != self.original;
        self.syntax = syntax;
        Ok(text)
    }

    fn format(&self) -> DocFormat {
        DocFormat::Toml
    }
    fn comment_prefix(&self) -> &'static str {
        "#"
    }

    fn trailing_blank_anchor(&self, path: &[Seg]) -> Option<usize> {
        crate::model::cst_edit::trailing_blank_anchor(&self.syntax, path).ok()
    }

    fn node_text_spans(&self, path: &[Seg]) -> Vec<(usize, usize)> {
        crate::model::cst_edit::spans::node_text_spans(&self.syntax, path)
    }

    fn kind_options(&self, path: &[Seg]) -> Vec<(String, KindTarget)> {
        use crate::model::document::KindTarget as KT;
        use crate::model::kind_label::align_options;
        use crate::model::node::ScalarType as ST;
        /// Drop the notation the node already is, then align what's left.
        fn align<const N: usize>(
            rows: [(Format, &'static str, &'static str, KT); N],
            current: Format,
        ) -> Vec<(String, KT)> {
            align_options(
                rows.into_iter()
                    .filter(|(f, ..)| *f != current)
                    .map(|(_, name, sample, t)| (name, sample, t))
                    .collect(),
            )
        }
        let tree = self.project();
        let Some(node) = tree.node_at(path) else {
            return Vec::new();
        };
        // A scalar switches between notations of its own type; the current
        // notation is excluded. Bools/datetimes (and inf/nan floats) have one
        // notation — no options, reported below.
        let options: Vec<(String, KT)> = match &node.kind {
            NodeKind::Scalar(st) => match st {
                ST::String => align(
                    [
                        (
                            Format::BasicString,
                            "basic string",
                            "\"…\"",
                            KT::StringBasic,
                        ),
                        (Format::Literal, "literal string", "'…'", KT::StringLiteral),
                        (
                            Format::MultilineBasic,
                            "multiline string",
                            "\"\"\"…\"\"\"",
                            KT::StringMultiline,
                        ),
                        (
                            Format::MultilineLiteral,
                            "multiline literal",
                            "'''…'''",
                            KT::StringMultilineLiteral,
                        ),
                    ],
                    node.format,
                ),
                ST::Integer => align(
                    [
                        (Format::Decimal, "decimal", "", KT::IntDecimal),
                        (Format::Hex, "hex", "0x…", KT::IntHex),
                        (Format::Octal, "octal", "0o…", KT::IntOctal),
                        (Format::Binary, "binary", "0b…", KT::IntBinary),
                    ],
                    node.format,
                ),
                ST::Float if node.format == Format::Plain => {
                    // Exponent notation is told from the value text — `Format`
                    // has no variant for it.
                    let is_exp = node
                        .value
                        .as_deref()
                        .is_some_and(|v| v.contains(['e', 'E']));
                    if is_exp {
                        align_options(vec![("plain float", "1.5", KT::FloatPlain)])
                    } else {
                        align_options(vec![("exponent float", "1e5", KT::FloatExponent)])
                    }
                }
                _ => Vec::new(),
            },
            NodeKind::Array => {
                let mut rows: Vec<(&str, &str, KT)> = if node.value.is_some() {
                    vec![("multiline array", "[A/M]", KT::ArrayMultiline)]
                } else {
                    vec![("inline array", "[A/I]", KT::ArrayInline)]
                };
                // All-inline-table elements: the array can become an `[[…]]` group.
                let elems: Vec<_> = node
                    .children
                    .iter()
                    .filter(|c| !matches!(c.kind, NodeKind::Comment(_)))
                    .collect();
                if !elems.is_empty()
                    && elems
                        .iter()
                        .all(|c| matches!(c.kind, NodeKind::InlineTable))
                {
                    rows.push(("array of tables", "[A/T]", KT::ArrayOfTables));
                }
                align_options(rows)
            }
            NodeKind::ArrayOfTables => align_options(vec![
                ("inline array", "[A/I]", KT::ArrayInline),
                ("multiline array", "[A/M]", KT::ArrayMultiline),
            ]),
            NodeKind::InlineTable => align_options(vec![
                ("dotted table", "[T/D]", KT::TableDotted),
                ("table scope", "[T/S]", KT::TableScope),
            ]),
            NodeKind::Table if node.format == Format::Dotted => align_options(vec![
                ("inline table", "[T/I]", KT::TableInline),
                ("table scope", "[T/S]", KT::TableScope),
            ]),
            NodeKind::Table if matches!(path.last(), Some(Seg::Key(_))) => align_options(vec![
                ("dotted table", "[T/D]", KT::TableDotted),
                ("inline table", "[T/I]", KT::TableInline),
            ]),
            _ => Vec::new(),
        };
        options
    }

    fn scalar_fragment(&self, key: Option<&str>, value: &str) -> String {
        // An array element has no key; taplo can't parse a bare top-level value,
        // so it is wrapped under a synthetic key the element `Replace` ignores.
        let k = key.unwrap_or("__elem__");
        format!("{k} = {value}\n")
    }

    fn empty_container_fragment(&self, kind: &NodeKind, key: Option<&str>) -> String {
        // TOML's scope table / array-of-tables are header forms with no `key = …`
        // notation; everything else (inline table, array) uses the default.
        match kind {
            NodeKind::Table => format!("[{}]\n", key.unwrap_or("placeholder")),
            NodeKind::ArrayOfTables => format!("[[{}]]\n", key.unwrap_or("placeholder")),
            _ => {
                let v = if matches!(kind, NodeKind::Array) {
                    "[]"
                } else {
                    "{}"
                };
                match key {
                    None => self.array_element_fragment(v),
                    Some(k) => self.scalar_fragment(Some(k), v),
                }
            }
        }
    }

    fn rename_can_change_type(&self) -> bool {
        true
    }

    /// TOML accepts a **dotted** rename (`foo` -> `foo.x`), so this can return
    /// several segments; each is unquoted by the projection's own decoder.
    fn rename_key_segs(&self, new_key: &str) -> Vec<String> {
        crate::model::cst_project::decode_key_source(new_key)
    }

    fn value_kind(&self, value: &str) -> Result<NodeKind, String> {
        let parse = crate::model::toml_parse::parse(&format!("__k__ = {value}\n"));
        if let Some(err) = parse.errors.first() {
            return Err(err.to_string());
        }
        crate::model::cst_project::project(&parse.into_syntax(), "")
            .root
            .children
            .into_iter()
            .next()
            .map(|n| n.kind)
            .ok_or_else(|| "fragment has no value".into())
    }

    fn split_value_comment(&self, buffer: &str) -> (String, Option<String>) {
        split_value_comment(buffer)
    }

    fn fragment_trailing_comment(
        &self,
        path: &[crate::model::node::Seg],
        fragment: &str,
    ) -> Option<String> {
        // Only meaningful for a plain-scalar `Entry`/`ArrayElement` target —
        // mirrors `cst_edit::replace_delete::replace_value`'s own extraction
        // of a fragment's explicit trailing comment, minus the actual splice.
        use crate::model::cst_project::{walk, Target};
        let (_, idx) = walk(&self.syntax, "");
        match idx.iter().find(|(p, _)| p == path).map(|(_, t)| t.clone()) {
            Some(Target::Entry(_)) | Some(Target::ArrayElement(_)) => {
                fragment_trailing_comment(fragment)
            }
            _ => None,
        }
    }
}

/// Split `value  # comment` via taplo's lexer (a `#` inside a string is not a
/// comment). Returns `(value, Option<comment-with-#>)`; on parse failure or no
/// comment, `(buffer, None)`.
pub(crate) fn split_value_comment(buffer: &str) -> (String, Option<String>) {
    let parse = crate::model::toml_parse::parse(&format!("__k__ = {buffer}\n"));
    if !parse.errors.is_empty() {
        return (buffer.to_string(), None);
    }
    match crate::model::cst_project::project(&parse.into_syntax(), "")
        .root
        .children
        .into_iter()
        .next()
    {
        Some(n) => (
            n.value.unwrap_or_else(|| buffer.to_string()),
            n.trailing_comment,
        ),
        None => (buffer.to_string(), None),
    }
}

/// The fragment's own explicit trailing comment (a full `key = value  # c`
/// or `__elem__ = value  # c` TOML entry, as passed to `Mutation::Replace`),
/// if it wrote one. Mirrors `cst_edit::replace_delete::replace_value`'s own
/// extraction, minus the splice — used by `ConfigDocument::fragment_trailing_comment`.
pub(crate) fn fragment_trailing_comment(fragment: &str) -> Option<String> {
    let parse = crate::model::toml_parse::parse(fragment);
    if !parse.errors.is_empty() {
        return None;
    }
    let frag = parse.into_syntax();
    crate::model::cst_project::walk(&frag, "")
        .0
        .root
        .children
        .first()
        .and_then(|n| n.trailing_comment.clone())
}

/// Parse a whole document, refusing what other TOML readers refuse too: a key
/// defined twice is not an error of syntax.
fn parse_file(text: &str) -> Result<SyntaxNode, String> {
    if crate::model::bracket_depth_exceeds(text) {
        return Err(crate::model::nesting_error());
    }
    let parse = crate::model::toml_parse::parse(text);
    if let Some(e) = parse.errors.first() {
        return Err(e.to_string());
    }
    let syntax = parse.into_syntax();
    crate::model::cst_edit::check_keys::check_keys(&syntax)
        .map_err(|(e, at)| format!("{e} ({at:?})"))?;
    Ok(syntax)
}

impl CstDocument {
    /// Parse a document from in-memory text (no file system). The sole headless
    /// constructor: WASM/web hosts, the TUI loader, and the conversion reparse-net
    /// all read the bytes themselves and call this. The projection root label
    /// (`filename`) starts empty; the host sets it via [`set_filename`](Self::set_filename).
    // Named `from_str` per `docs/spec/2026-06-17-headless-core-port.md` so it reads `CstDocument::from_str(text)`
    // without importing `FromStr`; a real `FromStr` impl is a poor fit (anyhow
    // error, JSON's content-derived state on the sibling backend).
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Result<Self, crate::model::document::ParseError> {
        Ok(CstDocument {
            syntax: parse_file(text).map_err(crate::model::document::ParseError::Toml)?,
            original: text.to_string(),
            dirty: false,
            filename: String::new(),
        })
    }

    /// Set the projection root's display label (the host derives it from the
    /// source path). Purely cosmetic — the core never touches the filesystem.
    pub fn set_filename(&mut self, name: String) {
        self.filename = name;
    }

    /// Reset the dirty baseline so `is_dirty()` returns false.
    pub fn mark_saved(&mut self) {
        self.mark_saved_as(self.serialize());
    }

    /// Set the dirty baseline to `text`, what the host actually wrote. Edits made
    /// since then stay dirty.
    pub fn mark_saved_as(&mut self, text: String) {
        self.dirty = self.serialize() != text;
        self.original = text;
    }

    /// Re-parse the document from a serialized snapshot string (undo/redo restore).
    /// Propagates a parse error rather than silently no-op'ing.
    pub fn replace_from_str(&mut self, s: &str) -> Result<(), MutateError> {
        self.syntax = parse_file(s).map_err(MutateError::Fragment)?;
        self.dirty = s != self.original;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn cst_from_str(s: &str) -> CstDocument {
        CstDocument::from_str(s).unwrap()
    }

    /// The Phase 1 contract: parse → serialize is byte-identical for every fixture
    /// and the project's own `test.toml`. This is the go/no-go gate for the backend.
    #[test]
    fn roundtrip_is_byte_identical() {
        // `test.toml` now lives under tests/fixtures/ and is picked up by the scan.
        let mut files: Vec<PathBuf> = Vec::new();
        let fx = Path::new("tests/fixtures");
        if fx.is_dir() {
            for e in std::fs::read_dir(fx).unwrap() {
                let p = e.unwrap().path();
                if p.extension().map(|x| x == "toml").unwrap_or(false) {
                    files.push(p);
                }
            }
        }
        for f in &files {
            let text = std::fs::read_to_string(f).unwrap();
            let doc = CstDocument::from_str(&text).unwrap();
            assert_eq!(
                doc.serialize(),
                text,
                "round-trip not byte-identical for {f:?}"
            );
        }
    }

    #[test]
    fn scalar_fragment_uses_toml_assignment() {
        let doc = cst_from_str("a = 1\n");
        assert_eq!(doc.scalar_fragment(Some("tags"), "\"x\""), "tags = \"x\"\n");
        // An element wraps under the synthetic key the element Replace ignores.
        assert_eq!(doc.scalar_fragment(None, "42"), "__elem__ = 42\n");
    }

    #[test]
    fn empty_container_fragment_uses_toml_headers() {
        let doc = cst_from_str("a = 1\n");
        assert_eq!(
            doc.empty_container_fragment(&NodeKind::Table, Some("cfg")),
            "[cfg]\n"
        );
        assert_eq!(
            doc.empty_container_fragment(&NodeKind::ArrayOfTables, Some("item")),
            "[[item]]\n"
        );
        assert_eq!(
            doc.empty_container_fragment(&NodeKind::Array, Some("tags")),
            "tags = []\n"
        );
        assert_eq!(
            doc.empty_container_fragment(&NodeKind::InlineTable, Some("t")),
            "t = {}\n"
        );
        // keyless (array element) → bare element form
        assert_eq!(doc.empty_container_fragment(&NodeKind::Array, None), "[]\n");
        assert!(doc.rename_can_change_type());
        assert!(!doc.array_elements_addressable());
    }

    #[test]
    fn split_value_comment_splits_toml() {
        let doc = cst_from_str("a = 1\n");
        assert_eq!(doc.split_value_comment("8080"), ("8080".into(), None));
        assert_eq!(
            doc.split_value_comment("8080  # http"),
            ("8080".into(), Some("# http".into()))
        );
        // a `#` inside a string is not the comment
        assert_eq!(
            doc.split_value_comment("\"a # b\""),
            ("\"a # b\"".into(), None)
        );
    }

    #[test]
    fn value_kind_classifies_toml_values() {
        use crate::model::node::ScalarType;
        let doc = cst_from_str("a = 1\n");
        assert_eq!(
            doc.value_kind("\"hi\"").unwrap(),
            NodeKind::Scalar(ScalarType::String)
        );
        assert_eq!(
            doc.value_kind("42").unwrap(),
            NodeKind::Scalar(ScalarType::Integer)
        );
        assert_eq!(doc.value_kind("[1, 2]").unwrap(), NodeKind::Array);
        assert!(doc.value_kind("= bad").is_err());
    }

    #[test]
    fn from_str_rejects_invalid_toml() {
        assert!(CstDocument::from_str("this is = = not toml").is_err());
    }

    /// Valid by syntax alone, and refused by other TOML readers.
    #[test]
    fn from_str_rejects_keys_that_clash() {
        for (src, why) in [
            ("a = 1\na = 2\n", "key collision: a (6..11)"),
            ("[a]\nx = 1\n[a]\n", "key collision: a (10..13)"),
            ("[g.s]\nx = 1\n[[g]]\n", "expected array of tables (12..17)"),
            ("a = { x = 1 }\n[a.b]\n", "expected table (14..19)"),
        ] {
            let Err(e) = CstDocument::from_str(src) else {
                panic!("opened: {src}");
            };
            assert_eq!(e.to_string(), format!("parsing TOML: {why}"), "{src}");
            let mut doc = cst_from_str("k = 1\n");
            assert!(doc.replace_from_str(src).is_err(), "{src}");
            assert_eq!(doc.serialize(), "k = 1\n");
        }
        assert!(CstDocument::from_str("[g.s]\n[g]\nx = 1\n[[g.t]]\n[[g.t]]\n").is_ok());
    }

    #[test]
    fn toml_format_facets() {
        let doc = cst_from_str("a = 1\n");
        assert_eq!(doc.format(), DocFormat::Toml);
        assert_eq!(doc.comment_prefix(), "#");
    }

    #[test]
    fn serialize_roundtrips_a_small_doc() {
        let src = "# top\nbasic = \"x\"\n\n# sec\n[srv]\nport = 8080\n";
        let doc = cst_from_str(src);
        assert_eq!(doc.serialize(), src);
    }

    #[test]
    fn dirty_flag_falls_back_to_text_compare_after_change_and_undo() {
        let src = "a = 1\n";
        let mut doc = cst_from_str(src);
        assert!(!doc.is_dirty(), "fresh load is clean");
        // A change makes it dirty and clears the fast-path flag.
        doc.replace_from_str("a = 2\n").unwrap();
        assert!(doc.is_dirty());
        // Changing back to the original text must read clean even though the
        // flag is now false — the text-compare fallback catches it.
        doc.replace_from_str(src).unwrap();
        assert!(!doc.is_dirty(), "undo back to baseline is clean");
        // mark_saved re-establishes the baseline at the current (edited) text.
        doc.replace_from_str("a = 3\n").unwrap();
        doc.mark_saved();
        assert!(!doc.is_dirty(), "just-saved is clean");
    }
}
