//! `YamlDocument` — the lossless YAML-subset backend (mirrors `json/doc.rs`).

use crate::model::document::{ConfigDocument, DocFormat, KindTarget, MutateError, Mutation};
use crate::model::node::{NodeKind, NodeTree, Seg};
use crate::model::yaml::syntax::SyntaxNode;

pub struct YamlDocument {
    pub(crate) syntax: SyntaxNode,
    pub(crate) original: String,
    /// True while `syntax` differs from `original`. Recomputed at each of the
    /// four points that can change the text (`from_str`, `mark_saved`, `apply`,
    /// `replace_from_str`), each of which already has the new serialization in
    /// hand — so `is_dirty` is O(1) rather than re-serializing the whole
    /// document per call. See `cst_doc.rs` for the full rationale.
    pub(crate) dirty: bool,
    /// Display label for the projection root (host sets it from the source path).
    pub(crate) filename: String,
}

impl ConfigDocument for YamlDocument {
    fn project(&self) -> NodeTree {
        crate::model::yaml::project::project(&self.syntax, &self.filename)
    }

    fn serialize(&self) -> String {
        self.syntax.to_string()
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn serialize_fragment(&self, path: &[Seg]) -> String {
        if path.is_empty() {
            return self.serialize();
        }
        crate::model::yaml::edit::serialize_fragment(&self.syntax, path)
    }

    /// A YAML key is always one segment, but a quoted one must be decoded (its
    /// quotes stripped, `\xNN`/`\uNNNN` escapes resolved) exactly as
    /// `Mutation::Rename` decodes it for its own collision check.
    fn rename_key_segs(&self, new_key: &str) -> Vec<String> {
        crate::model::yaml::edit::parse_map_entry_fragment(&format!("{new_key}: 0\n"))
            .map(|e| vec![crate::model::yaml::project::entry_key_name(&e)])
            .unwrap_or_default()
    }

    fn apply(&mut self, m: Mutation) -> Result<String, MutateError> {
        // `edit::apply` returns the already-normalized immutable tree and its
        // serialization (or an error, leaving `self` untouched), both produced by
        // the single serialize + re-parse it needs for its duplicate-key check —
        // so there is nothing left to recompute here.
        let (syntax, text) = crate::model::yaml::edit::apply(&self.syntax, m)?;
        self.dirty = text != self.original;
        self.syntax = syntax;
        Ok(text)
    }

    fn format(&self) -> DocFormat {
        DocFormat::Yaml
    }

    fn comment_prefix(&self) -> &'static str {
        "#"
    }

    fn trailing_blank_anchor(&self, path: &[Seg]) -> Option<usize> {
        let (_, idx) = crate::model::yaml::project::walk(&self.syntax, "");
        crate::model::yaml::edit::trailing_blank_anchor(&self.syntax, &idx, path).ok()
    }

    fn node_text_spans(&self, path: &[Seg]) -> Vec<(usize, usize)> {
        crate::model::yaml::edit::spans::node_text_spans(&self.syntax, path)
    }

    fn fit_block_text(&self, path: &[Seg], buffer: &str) -> String {
        crate::model::yaml::edit::flow::fit_block_text(&self.syntax, path, buffer)
    }

    fn kind_options(&self, path: &[Seg]) -> Vec<(String, KindTarget)> {
        kind_options(&self.project(), path)
    }

    fn scalar_fragment(&self, key: Option<&str>, value: &str) -> String {
        match key {
            Some(k) => format!("{k}: {value}\n"),
            None => format!("- {value}\n"),
        }
    }

    fn array_element_fragment(&self, value: &str) -> String {
        format!("- {value}\n")
    }

    fn value_kind(&self, value: &str) -> Result<NodeKind, String> {
        // Project the value as the sole member of a mapping and read its kind.
        let green = crate::model::yaml::parse::parse(&format!("__k__: {value}\n"))?;
        crate::model::yaml::project::project(&SyntaxNode::new_root(green), "")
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

    fn replace_preserves_trailing_comment(&self) -> bool {
        // YAML `Replace` swaps the whole `key: value` entry, dropping the comment.
        false
    }

    fn array_elements_addressable(&self) -> bool {
        // `resolve` descends `Index`→`Key`, so every block/flow element and the
        // scalars under it are individually `Replace`-addressable.
        true
    }
}

/// Split `value  # comment` via the YAML lexer (a `#` inside a quoted string is
/// not a comment). Returns `(value, Option<comment-with-#>)`; on a parse failure
/// or no comment, `(buffer, None)`.
pub(crate) fn split_value_comment(buffer: &str) -> (String, Option<String>) {
    let Ok(green) = crate::model::yaml::parse::parse(&format!("__k__: {buffer}\n")) else {
        return (buffer.to_string(), None);
    };
    match crate::model::yaml::project::project(&SyntaxNode::new_root(green), "")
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

/// Parse a whole file and refuse a key defined twice, naming the line in the error.
fn parse_file(text: &str) -> Result<rowan::GreenNode, String> {
    let green = crate::model::yaml::parse::parse_file(text)
        .map_err(|(line, message)| format!("line {line}: {message}"))?;
    match crate::model::yaml::edit::repeated_key(&SyntaxNode::new_root(green.clone())) {
        Some((key, at)) => {
            let line = text[..at].matches('\n').count() + 1;
            Err(format!("line {line}: key collision: {key}"))
        }
        None => Ok(green),
    }
}

impl YamlDocument {
    /// Parse a document from in-memory text (no file system). The projection root
    /// label (`filename`) starts empty; the host sets it via
    /// [`set_filename`](Self::set_filename).
    #[allow(clippy::should_implement_trait)] // named per `docs/spec/2026-06-17-headless-core-port.md`; see cst_doc.rs
    pub fn from_str(text: &str) -> Result<Self, crate::model::document::ParseError> {
        let green = parse_file(text).map_err(crate::model::document::ParseError::Yaml)?;
        Ok(YamlDocument {
            syntax: SyntaxNode::new_root(green),
            original: text.to_string(),
            dirty: false,
            filename: String::new(),
        })
    }

    /// Set the projection root's display label (host derives it from the source path).
    pub fn set_filename(&mut self, name: String) {
        self.filename = name;
    }

    pub fn mark_saved(&mut self) {
        self.mark_saved_as(self.serialize());
    }

    /// Set the dirty baseline to `text`, what the host actually wrote. Edits made
    /// since then stay dirty.
    pub fn mark_saved_as(&mut self, text: String) {
        self.dirty = self.serialize() != text;
        self.original = text;
    }

    pub fn replace_from_str(&mut self, s: &str) -> Result<(), MutateError> {
        let green = parse_file(s).map_err(MutateError::Fragment)?;
        self.syntax = SyntaxNode::new_root(green);
        self.dirty = s != self.original;
        Ok(())
    }
}

/// Per-node convertible-kind list (current notation excluded).
pub(crate) fn kind_options(tree: &NodeTree, path: &[Seg]) -> Vec<(String, KindTarget)> {
    use crate::model::node::{Format, NodeKind, ScalarType};
    let Some(node) = tree.node_at(path) else {
        return Vec::new();
    };
    if node.read_only {
        return Vec::new();
    }
    // A member sitting inside an inline flow collection can't take a block layout
    // (block expansion, literal/folded scalars) without breaking the one line.
    let in_flow = inside_inline_collection(tree, path);
    use crate::model::kind_label::align_options;
    match &node.kind {
        NodeKind::Table | NodeKind::InlineTable | NodeKind::Array => {
            if node.format == Format::Inline {
                if in_flow {
                    Vec::new() // can't expand an inline member to block
                } else {
                    align_options(vec![("block", "[_/B]", KindTarget::Block)])
                }
            } else {
                align_options(vec![("flow", "[_/F]", KindTarget::Flow)])
            }
        }
        NodeKind::Scalar(ScalarType::String) => {
            let all = [
                (Format::Plain, "plain", "", KindTarget::StringPlain),
                (
                    Format::SingleQuoted,
                    "single quoted",
                    "'…'",
                    KindTarget::StringSingle,
                ),
                (
                    Format::DoubleQuoted,
                    "double quoted",
                    "\"…\"",
                    KindTarget::StringDouble,
                ),
                (
                    Format::LiteralBlock,
                    "literal block",
                    "|",
                    KindTarget::StringLiteralBlock,
                ),
                (
                    Format::Folded,
                    "folded block",
                    ">",
                    KindTarget::StringFolded,
                ),
            ];
            // A quoted string inside a flow collection that contains a flow
            // indicator character (`,{}[]`) can't become Plain — unquoted, that
            // character would end the scalar mid-flow. `node.value` is the raw
            // repr (quotes included for a quoted string), so this substring
            // check covers the decoded content without needing to decode it.
            let plain_unsafe_in_flow = in_flow
                && node
                    .value
                    .as_deref()
                    .is_some_and(|v| v.contains([',', '{', '}', '[', ']']));
            align_options(
                all.into_iter()
                    .filter(|(f, ..)| *f != node.format)
                    // Block scalars are multi-line: not available inside a flow line.
                    .filter(|(f, ..)| {
                        !(in_flow && matches!(f, Format::LiteralBlock | Format::Folded))
                    })
                    .filter(|(f, ..)| !(plain_unsafe_in_flow && *f == Format::Plain))
                    .map(|(_, name, sample, t)| (name, sample, t))
                    .collect(),
            )
        }
        NodeKind::Scalar(ScalarType::Integer) => {
            let all = [
                (Format::Decimal, "decimal", "", KindTarget::IntDecimal),
                (Format::Hex, "hex", "0x…", KindTarget::IntHex),
                (Format::Octal, "octal", "0o…", KindTarget::IntOctal),
            ];
            align_options(
                all.into_iter()
                    .filter(|(f, ..)| *f != node.format)
                    .map(|(_, name, sample, t)| (name, sample, t))
                    .collect(),
            )
        }
        NodeKind::Scalar(ScalarType::Float) => {
            if node.format == Format::Exponent {
                align_options(vec![("plain float", "1.5", KindTarget::FloatPlain)])
            } else if node.format == Format::Plain {
                align_options(vec![("exponent float", "1e5", KindTarget::FloatExponent)])
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

/// `true` if any strict ancestor of `path` is an inline flow collection.
fn inside_inline_collection(tree: &NodeTree, path: &[Seg]) -> bool {
    use crate::model::node::{Format, NodeKind};
    (1..path.len()).any(|len| {
        tree.node_at(&path[..len]).is_some_and(|n| {
            matches!(n.kind, NodeKind::InlineTable)
                || (matches!(n.kind, NodeKind::Array) && n.format == Format::Inline)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::document::{ConfigDocument, DocFormat};

    /// Parse `s` (the extension is irrelevant for YAML; kept for call-site parity).
    fn yaml_from_str(_ext: &str, s: &str) -> YamlDocument {
        YamlDocument::from_str(s).unwrap()
    }

    #[test]
    fn roundtrip_and_facets() {
        let src = "a: 1\nb: two\n";
        let doc = yaml_from_str(".yaml", src);
        assert_eq!(doc.serialize(), src);
        assert!(!doc.is_dirty());
        assert_eq!(doc.format(), DocFormat::Yaml);
        assert_eq!(doc.comment_prefix(), "#");
    }

    #[test]
    fn from_str_rejects_multi_doc() {
        assert!(YamlDocument::from_str("---\na: 1\n---\nb: 2\n").is_err());
    }

    #[test]
    fn a_key_defined_twice_is_refused_with_its_line() {
        for (src, line) in [
            ("a: 1\na: 2\n", 2),
            ("z: 0\r\na: 1\r\n'a': 2\r\n", 3),
            ("m:\n  a: 1\n  \"\\x61\": 2\n", 3),
            ("z: 0\nm: {a: 1, a: 2}\n", 2),
            ("l:\n  - a: 1\n    # note\n    a: 2\n", 4),
        ] {
            let want = format!("line {line}: key collision: a");
            let e = YamlDocument::from_str(src).err().expect(src).to_string();
            assert!(e.ends_with(&want), "{src:?}: {e}");
            let mut doc = yaml_from_str(".yaml", "k: 1\n");
            let e = doc.replace_from_str(src).unwrap_err().to_string();
            assert!(e.ends_with(&want), "{src:?}: {e}");
            assert_eq!(doc.serialize(), "k: 1\n");
        }
        for src in [
            "a: 1\nm:\n  a: 2\nl:\n  - a: 3\n  - a: 4\n",
            "m:\n  <<: *x\n  <<: *y\n",
        ] {
            assert!(YamlDocument::from_str(src).is_ok(), "{src:?}");
        }
    }

    #[test]
    fn kind_options_per_node() {
        use crate::model::document::KindTarget as KT;
        let src = "blk:\n  x: 1\nflow: {a: 1}\nq: 'hi'\nh: 0xff\ne: 1.5e3\n";
        let doc = yaml_from_str(".yaml", src);
        let opts =
            |p: &[Seg]| -> Vec<KT> { doc.kind_options(p).into_iter().map(|(_, t)| t).collect() };
        // block mapping -> flow
        assert_eq!(opts(&[Seg::Key("blk".into())]), vec![KT::Flow]);
        // flow mapping -> block
        assert_eq!(opts(&[Seg::Key("flow".into())]), vec![KT::Block]);
        // single-quoted string -> plain/double/literal/folded (single excluded)
        assert_eq!(
            opts(&[Seg::Key("q".into())]),
            vec![
                KT::StringPlain,
                KT::StringDouble,
                KT::StringLiteralBlock,
                KT::StringFolded
            ]
        );
        // hex int -> dec/oct (hex excluded)
        assert_eq!(
            opts(&[Seg::Key("h".into())]),
            vec![KT::IntDecimal, KT::IntOctal]
        );
        // exponent float -> plain
        assert_eq!(opts(&[Seg::Key("e".into())]), vec![KT::FloatPlain]);
    }

    #[test]
    fn kind_options_inside_flow_hides_block_forms() {
        use crate::model::document::KindTarget as KT;
        let src = "pt: {s: hi, n: {x: 1}}\n";
        let doc = yaml_from_str(".yaml", src);
        let opts =
            |p: &[Seg]| -> Vec<KT> { doc.kind_options(p).into_iter().map(|(_, t)| t).collect() };
        // A plain string member of a flow map: single/double only (plain is the
        // current form; the literal/folded block scalars are dropped inside flow).
        assert_eq!(
            opts(&[Seg::Key("pt".into()), Seg::Key("s".into())]),
            vec![KT::StringSingle, KT::StringDouble]
        );
        // A nested flow map member can't expand to block while inline.
        assert!(opts(&[Seg::Key("pt".into()), Seg::Key("n".into())]).is_empty());
    }

    #[test]
    fn split_value_comment_splits_yaml() {
        let doc = yaml_from_str(".yaml", "a: 1\n");
        assert_eq!(doc.split_value_comment("x"), ("x".into(), None));
        assert_eq!(
            doc.split_value_comment("x  # bind"),
            ("x".into(), Some("# bind".into()))
        );
        // a `#` inside a quoted string is not the comment
        assert_eq!(
            doc.split_value_comment("\"a # b\""),
            ("\"a # b\"".into(), None)
        );
    }

    #[test]
    fn scalar_fragment_uses_yaml_forms() {
        let doc = yaml_from_str(".yaml", "a: 1\n");
        assert_eq!(doc.scalar_fragment(Some("k"), "v"), "k: v\n");
        assert_eq!(doc.scalar_fragment(None, "v"), "- v\n");
    }

    #[test]
    fn yaml_facets_have_no_scope_table_and_address_elements() {
        use crate::model::node::NodeKind;
        let doc = yaml_from_str(".yaml", "a: 1\n");
        // No scope table / AoT — an empty map is `{}`, an array `[]`.
        assert_eq!(
            doc.empty_container_fragment(&NodeKind::Table, Some("t")),
            "t: {}\n"
        );
        assert_eq!(
            doc.empty_container_fragment(&NodeKind::Array, Some("xs")),
            "xs: []\n"
        );
        assert!(doc.array_elements_addressable());
        assert!(!doc.rename_can_change_type());
    }
}
