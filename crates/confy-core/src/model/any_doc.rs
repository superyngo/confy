//! Format dispatch: one enum wrapping every backend, so the TUI holds a single
//! concrete type and a new format is one more variant (spec §Phase 1.1).

use crate::model::cst_doc::CstDocument;
use crate::model::document::{
    ConfigDocument, DocFormat, KindTarget, MutateError, Mutation, ParseError,
};
use crate::model::json::JsonDocument;
use crate::model::node::{NodeTree, Seg};
use crate::model::yaml::YamlDocument;
use std::path::Path as FsPath;

pub enum AnyDocument {
    Toml(CstDocument),
    Json(JsonDocument),
    Yaml(YamlDocument),
}

/// Format from the file extension. `None` = unrecognized.
pub fn detect_format(path: &FsPath) -> Option<DocFormat> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("toml") => Some(DocFormat::Toml),
        Some("json") | Some("jsonc") => Some(DocFormat::Json),
        Some("yaml") | Some("yml") => Some(DocFormat::Yaml),
        _ => None,
    }
}

macro_rules! delegate {
    ($self:ident, $d:ident => $body:expr) => {
        match $self {
            AnyDocument::Toml($d) => $body,
            AnyDocument::Json($d) => $body,
            AnyDocument::Yaml($d) => $body,
        }
    };
}

impl AnyDocument {
    /// Parse `text` as `format` from memory — the sole, file-system-free
    /// constructor. The host reads the bytes and resolves `format` (extension or
    /// override), then calls this; the conversion reparse-net and future WASM/web
    /// hosts use it directly.
    pub fn from_str_as(text: &str, format: DocFormat) -> Result<Self, ParseError> {
        match format {
            DocFormat::Toml => Ok(Self::Toml(CstDocument::from_str(text)?)),
            DocFormat::Json => Ok(Self::Json(JsonDocument::from_str(text)?)),
            DocFormat::Yaml => Ok(Self::Yaml(YamlDocument::from_str(text)?)),
        }
    }

    /// Set the projection root's display label (the host derives it from the
    /// source path on load).
    pub fn set_filename(&mut self, name: String) {
        delegate!(self, d => d.set_filename(name))
    }

    /// Reset the dirty baseline so `is_dirty()` returns false.
    pub fn mark_saved(&mut self) {
        delegate!(self, d => d.mark_saved())
    }

    /// Set the dirty baseline to `text`, what the host actually wrote.
    pub fn mark_saved_as(&mut self, text: String) {
        delegate!(self, d => d.mark_saved_as(text))
    }

    /// Re-parse the document from a serialized snapshot string (undo/redo restore).
    pub fn replace_from_str(&mut self, s: &str) -> Result<(), MutateError> {
        delegate!(self, d => d.replace_from_str(s))
    }
}

impl ConfigDocument for AnyDocument {
    fn project(&self) -> NodeTree {
        delegate!(self, d => d.project())
    }
    fn serialize(&self) -> String {
        delegate!(self, d => d.serialize())
    }
    fn is_dirty(&self) -> bool {
        delegate!(self, d => d.is_dirty())
    }
    fn apply(&mut self, m: Mutation) -> Result<String, MutateError> {
        delegate!(self, d => d.apply(m))
    }
    fn serialize_fragment(&self, path: &[Seg]) -> String {
        delegate!(self, d => d.serialize_fragment(path))
    }
    fn serialize_fragment_relative(&self, path: &[Seg]) -> String {
        delegate!(self, d => d.serialize_fragment_relative(path))
    }
    fn format(&self) -> DocFormat {
        delegate!(self, d => d.format())
    }
    fn comment_prefix(&self) -> &'static str {
        delegate!(self, d => d.comment_prefix())
    }
    fn had_comments_at_open(&self) -> bool {
        delegate!(self, d => d.had_comments_at_open())
    }
    fn kind_options(&self, path: &[Seg]) -> Vec<(String, KindTarget)> {
        delegate!(self, d => d.kind_options(path))
    }
    fn trailing_blank_anchor(&self, path: &[Seg]) -> Option<usize> {
        delegate!(self, d => d.trailing_blank_anchor(path))
    }
    fn node_text_spans(&self, path: &[Seg]) -> Vec<(usize, usize)> {
        delegate!(self, d => d.node_text_spans(path))
    }
    fn fit_block_text(&self, path: &[Seg], buffer: &str) -> String {
        delegate!(self, d => d.fit_block_text(path, buffer))
    }
    fn scalar_fragment(&self, key: Option<&str>, value: &str) -> String {
        delegate!(self, d => d.scalar_fragment(key, value))
    }
    fn array_element_fragment(&self, value: &str) -> String {
        delegate!(self, d => d.array_element_fragment(value))
    }
    fn empty_container_fragment(
        &self,
        kind: &crate::model::node::NodeKind,
        key: Option<&str>,
    ) -> String {
        delegate!(self, d => d.empty_container_fragment(kind, key))
    }
    fn array_elements_addressable(&self) -> bool {
        delegate!(self, d => d.array_elements_addressable())
    }
    fn array_member_keys_addressable(&self) -> bool {
        delegate!(self, d => d.array_member_keys_addressable())
    }
    fn rename_can_change_type(&self) -> bool {
        delegate!(self, d => d.rename_can_change_type())
    }
    fn rename_key_segs(&self, new_key: &str) -> Vec<String> {
        delegate!(self, d => d.rename_key_segs(new_key))
    }
    fn value_kind(&self, value: &str) -> Result<crate::model::node::NodeKind, String> {
        delegate!(self, d => d.value_kind(value))
    }
    fn split_value_comment(&self, buffer: &str) -> (String, Option<String>) {
        delegate!(self, d => d.split_value_comment(buffer))
    }
    fn replace_preserves_trailing_comment(&self) -> bool {
        delegate!(self, d => d.replace_preserves_trailing_comment())
    }
    fn fragment_trailing_comment(
        &self,
        path: &[crate::model::node::Seg],
        fragment: &str,
    ) -> Option<String> {
        delegate!(self, d => d.fragment_trailing_comment(path, fragment))
    }
    fn to_value(
        &self,
    ) -> Result<
        (
            crate::model::value::Value,
            Vec<crate::model::convert::ConvertWarning>,
        ),
        crate::model::document::ConvertAbort,
    > {
        delegate!(self, d => d.to_value())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::document::{ConfigDocument, DocFormat};

    #[test]
    fn any_document_delegates_to_toml() {
        let doc = AnyDocument::from_str_as("a = 1\n", DocFormat::Toml).unwrap();
        assert_eq!(doc.format(), DocFormat::Toml);
        assert_eq!(doc.serialize(), "a = 1\n");
        assert!(!doc.is_dirty());
    }

    #[test]
    fn detect_format_rejects_unknown_extension() {
        // The host resolves the format from the extension before calling
        // `from_str_as`; an unrecognized extension is rejected here.
        assert_eq!(detect_format(FsPath::new("x.ini")), None);
    }

    #[test]
    fn any_document_loads_json() {
        let doc = AnyDocument::from_str_as("{ \"a\": 1 }\n", DocFormat::Json).unwrap();
        assert_eq!(doc.format(), DocFormat::Json);
        assert_eq!(doc.serialize(), "{ \"a\": 1 }\n");
    }

    #[test]
    fn any_document_loads_yaml() {
        let doc = AnyDocument::from_str_as("a: 1\n", DocFormat::Yaml).unwrap();
        assert_eq!(doc.format(), DocFormat::Yaml);
        assert_eq!(doc.serialize(), "a: 1\n");
    }

    #[test]
    fn from_str_as_parses_each_format_without_a_file() {
        // The headless primitive: construct from text only (no fs, no path),
        // serialize round-trips, and the doc is clean.
        for (fmt, src) in [
            (DocFormat::Toml, "a = 1\n"),
            (DocFormat::Json, "{ \"a\": 1 }\n"),
            (DocFormat::Yaml, "a: 1\n"),
        ] {
            let doc = AnyDocument::from_str_as(src, fmt).unwrap();
            assert_eq!(doc.format(), fmt);
            assert_eq!(doc.serialize(), src);
            assert!(!doc.is_dirty());
        }
    }

    #[test]
    fn from_str_as_rejects_invalid_input() {
        assert!(AnyDocument::from_str_as("a = = bad", DocFormat::Toml).is_err());
        assert!(AnyDocument::from_str_as("{ \"a\": }", DocFormat::Json).is_err());
    }

    #[test]
    fn json_from_str_content_only_sets_had_comments_at_open() {
        // `had_comments_at_open` keys off content only — no other trigger exists.
        let plain = JsonDocument::from_str("{}\n").unwrap();
        assert!(!plain.had_comments_at_open());
        let commented = JsonDocument::from_str("// hi\n{}\n").unwrap();
        assert!(commented.had_comments_at_open());
    }
}
