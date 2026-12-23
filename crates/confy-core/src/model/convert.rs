//! Document-level cross-format conversion (spec §Phase 4).
//!
//! Pipeline: `source backend --to_value()--> Value (+warnings) --render(target)-->
//! String --(reparse check)--> result`. The source document is never modified.
//!
//! [`tree_to_value`] is the single generic walk shared by every backend's
//! `to_value`: it maps the projected [`NodeTree`] to the format-neutral
//! [`Value`] tree (containers by `NodeKind`, comments to `Item::Comment`,
//! trailing comments to `Item::Node.trailing`), gathers **normalization
//! warnings** from each node's writing style, and **aborts** on a YAML opaque
//! node. Scalar text is decoded per source format by the `decode_*` helpers.
//! [`tree_to_value_lenient`] is the same walk with the opaque node **skipped**
//! instead of aborting — schema validation's entry point (see its docs).
//!
//! The renderers emit each target's **default style only** (the documented lossy
//! contract): TOML scope tables + bare keys, JSON 2-space multiline (`//`
//! comments only when present ⇒ JSONC), YAML block + plain scalars.

use crate::model::any_doc::AnyDocument;
use crate::model::cst_edit::escape::{encode_basic_string, string_inner, unescape_basic};
use crate::model::document::{ConfigDocument, ConvertAbort, DocFormat};
use crate::model::node::{Format, Node, NodeKind, NodeTree, ScalarType, Seg};
use crate::model::value::{Item, Value};
use crate::model::yaml::edit::{decode_double, encode_double, yaml_unprintable};
use crate::model::yaml::project::classify_plain_scalar;
use crate::schema::{hints, SchemaSource};

/// One lossy-normalization note a conversion can report. Carried **structured**
/// through the pipeline and translated at the edge (`Session`'s convert
/// projection, the CLI) via [`ConvertWarning::catalog_key`] - `model/` has no
/// `Lang` and must not gain one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConvertWarning {
    HintDroppedJsonRoot,
    HintDroppedYamlRoot,
    HintDroppedTomlRoot,
    ArrayOfTablesStyle,
    NonDecimalInt,
    MultilineString,
    QuotedScalar,
    BlockScalar,
    ExponentFloat,
    DottedTable,
    InlineTable,
    DatetimeToString,
    NonFiniteToString,
    BigIntToString,
    LoneSurrogate,
    CommentDropped,
}

impl ConvertWarning {
    /// The `i18n` catalog key whose text this warning renders as.
    pub fn catalog_key(self) -> &'static str {
        match self {
            Self::HintDroppedJsonRoot => "core.convert.warn.hint-dropped-json-root",
            Self::HintDroppedYamlRoot => "core.convert.warn.hint-dropped-yaml-root",
            Self::HintDroppedTomlRoot => "core.convert.warn.hint-dropped-toml-root",
            Self::ArrayOfTablesStyle => "core.convert.warn.array-of-tables-style",
            Self::NonDecimalInt => "core.convert.warn.non-decimal-int",
            Self::MultilineString => "core.convert.warn.multiline-string",
            Self::QuotedScalar => "core.convert.warn.quoted-scalar",
            Self::BlockScalar => "core.convert.warn.block-scalar",
            Self::ExponentFloat => "core.convert.warn.exponent-float",
            Self::DottedTable => "core.convert.warn.dotted-table",
            Self::InlineTable => "core.convert.warn.inline-table",
            Self::DatetimeToString => "core.convert.warn.datetime-to-string",
            Self::NonFiniteToString => "core.convert.warn.non-finite-to-string",
            Self::BigIntToString => "core.convert.warn.big-int-to-string",
            Self::LoneSurrogate => "core.convert.warn.lone-surrogate",
            Self::CommentDropped => "core.convert.warn.comment-dropped",
        }
    }
}

/// The result of a successful conversion: the rendered output text plus the
/// up-front list of (deduplicated) lossy-normalization warnings.
#[derive(Debug)]
pub struct ConvertResult {
    pub text: String,
    pub warnings: Vec<ConvertWarning>,
}

/// Convert `doc` to `target`, applying the spec's loss & legality policy.
/// `Err(ConvertAbort)` (no output) when the source holds a construct the target
/// cannot represent (`null` → TOML, YAML opaque nodes) or the rendered output
/// fails to re-parse. The source document is untouched.
pub fn convert(doc: &AnyDocument, target: DocFormat) -> Result<ConvertResult, ConvertAbort> {
    let hint = hints::detect_hint(&doc.serialize(), doc.format());
    let (mut value, mut warnings) = doc.to_value()?;
    if hint.is_some() {
        strip_hint_item(&mut value, doc.format());
    }
    analyze(&value, target, &mut warnings)?;
    if let Some(src) = &hint {
        inject_hint(&mut value, target, hint_raw(src), &mut warnings);
    }

    let text = match target {
        DocFormat::Toml => render_toml(&value)?,
        DocFormat::Json => render_json(&value),
        DocFormat::Yaml => render_yaml(&value)?,
    };

    reparse_check(&text, target)?;

    warnings.sort();
    warnings.dedup();
    Ok(ConvertResult { text, warnings })
}

fn hint_raw(source: &SchemaSource) -> &str {
    match source {
        SchemaSource::Local(s) | SchemaSource::Url(s) => s,
    }
}

fn strip_hint_item(value: &mut Value, src_format: DocFormat) {
    match src_format {
        DocFormat::Json => {
            if let Value::Map(items) = value {
                if let Some(idx) = items
                    .iter()
                    .position(|it| matches!(it, Item::Node { key: Some(k), .. } if k == "$schema"))
                {
                    items.remove(idx);
                }
            }
        }
        DocFormat::Yaml => {
            strip_leading_comment_line(value, |line| hints::yaml_modeline_value(line).is_some())
        }
        DocFormat::Toml => {
            strip_first_line_comment(value, |line| hints::toml_hint_value(line).is_some())
        }
    }
}

/// YAML: the modeline may be any physical line within the leading run of
/// standalone comments (mirrors `hints::detect_yaml`'s scan). Removes just
/// that line, splitting its parent merged comment block when it shares one
/// with unrelated text (consecutive `#` lines with no blank line between
/// them merge into one `Item::Comment`); drops the whole `Item` only if the
/// block becomes empty. Stops at the first non-`Comment` item, matching
/// `detect_yaml`'s "first non-comment, non-blank line ends the run".
fn strip_leading_comment_line(value: &mut Value, is_hint_line: impl Fn(&str) -> bool) {
    let items = match value {
        Value::Map(items) | Value::Seq(items) => items,
        _ => return,
    };
    for item in items.iter_mut() {
        let Item::Comment(text) = item else { break };
        if let Some(pos) = text.lines().position(&is_hint_line) {
            remove_line(text, pos);
            break;
        }
    }
    items.retain(|it| !matches!(it, Item::Comment(t) if t.is_empty()));
}

/// TOML: the hint must be the file's literal first line (mirrors
/// `hints::detect_toml`), so only the root's first item's first line is
/// ever a candidate — no scan needed.
fn strip_first_line_comment(value: &mut Value, is_hint_line: impl Fn(&str) -> bool) {
    let items = match value {
        Value::Map(items) => items,
        _ => return,
    };
    if let Some(Item::Comment(text)) = items.first_mut() {
        if text.lines().next().is_some_and(&is_hint_line) {
            remove_line(text, 0);
        }
    }
    items.retain(|it| !matches!(it, Item::Comment(t) if t.is_empty()));
}

/// Remove physical line `idx` from a (possibly multi-line, `\n`-joined)
/// comment block's text in place.
fn remove_line(text: &mut String, idx: usize) {
    *text = text
        .lines()
        .enumerate()
        .filter(|(i, _)| *i != idx)
        .map(|(_, l)| l)
        .collect::<Vec<_>>()
        .join("\n");
}

fn inject_hint(
    value: &mut Value,
    target: DocFormat,
    raw: &str,
    warnings: &mut Vec<ConvertWarning>,
) {
    match target {
        DocFormat::Json => match value {
            Value::Map(items) => items.insert(
                0,
                Item::Node {
                    key: Some("$schema".into()),
                    value: Value::Str(raw.to_string()),
                    trailing: None,
                },
            ),
            _ => warnings.push(ConvertWarning::HintDroppedJsonRoot),
        },
        DocFormat::Yaml => match value {
            Value::Map(items) | Value::Seq(items) => items.insert(
                0,
                Item::Comment(format!("yaml-language-server: $schema={raw}")),
            ),
            _ => warnings.push(ConvertWarning::HintDroppedYamlRoot),
        },
        DocFormat::Toml => match value {
            Value::Map(items) => items.insert(0, Item::Comment(format!(":schema {raw}"))),
            _ => warnings.push(ConvertWarning::HintDroppedTomlRoot),
        },
    }
}

// ── source → Value (generic walk) ──────────────────────────────────────────────

/// Lower a projected [`NodeTree`] to the neutral [`Value`] tree, decoding scalars
/// as `src` and gathering normalization warnings. Shared by every backend's
/// `to_value`.
///
/// `text` is the source the tree was projected from: the tree alone cannot say
/// whether an empty root is a list, nor where a YAML block's parent starts.
pub fn tree_to_value(
    tree: &NodeTree,
    src: DocFormat,
    text: &str,
) -> Result<(Value, Vec<ConvertWarning>), ConvertAbort> {
    lower(tree, src, text, false)
}

/// What the walk needs to know about the document it lowers.
struct Source<'a> {
    format: DocFormat,
    text: &'a str,
    skip_opaque: bool,
}

/// Same walk as [`tree_to_value`], but a YAML **opaque** node (anchor, alias,
/// `<<:` merge, tag) is *omitted* from the produced tree instead of aborting
/// the whole document.
///
/// This is what **schema validation** lowers through
/// (`Session::revalidate_schema`): a single anchor anywhere used to abort
/// `to_value()` and silence every violation marker in the file, even though
/// confy can validate everything around it. `value_bridge::walk` omits the
/// same nodes when pairing the `Node` tree with this `Value` tree, so the two
/// walks stay positionally 1:1 and a sibling *after* an opaque node still
/// resolves to its own path. The opaque node itself is simply not validated —
/// confy cannot decode its value.
///
/// Never used by `convert()`: dropping data silently is fine for an advisory
/// validation pass, but not for writing a converted file (which keeps
/// aborting — the documented lossy contract).
pub fn tree_to_value_lenient(
    tree: &NodeTree,
    src: DocFormat,
    text: &str,
) -> Result<(Value, Vec<ConvertWarning>), ConvertAbort> {
    lower(tree, src, text, true)
}

fn lower(
    tree: &NodeTree,
    format: DocFormat,
    text: &str,
    skip_opaque: bool,
) -> Result<(Value, Vec<ConvertWarning>), ConvertAbort> {
    let mut warnings = Vec::new();
    let src = Source {
        format,
        text,
        skip_opaque,
    };
    let value = root_to_value(&tree.root, &src, &mut warnings)?;
    warnings.sort();
    warnings.dedup();
    Ok((value, warnings))
}

fn is_comment(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Comment(_))
}

/// The Root projects as a Map (keyed children), a Seq (keyless value children),
/// or, for a bare-scalar JSON document, that scalar directly.
fn root_to_value(
    root: &Node,
    src: &Source,
    warnings: &mut Vec<ConvertWarning>,
) -> Result<Value, ConvertAbort> {
    let mut nodes = root.children.iter().filter(|c| !is_comment(c));
    let is_list = match src.format {
        DocFormat::Toml => false,
        DocFormat::Json => match json_root_char(src.text) {
            Some('[') => true,
            Some('{') | None => false,
            // A bare scalar: the one value node, with nowhere to put a comment.
            Some(_) => {
                let Some(node) = nodes.next() else {
                    return Ok(Value::Null);
                };
                if root.children.len() > 1 || node.trailing_comment.is_some() {
                    warnings.push(ConvertWarning::CommentDropped);
                }
                return node_value(node, src, warnings);
            }
        },
        // The YAML parser takes no scalar root and no root flow collection.
        DocFormat::Yaml => {
            nodes.clone().next().is_some()
                && !nodes.any(|c| matches!(c.path.last(), Some(Seg::Key(_))))
        }
    };
    let items = items_of(&root.children, src, warnings)?;
    Ok(if is_list {
        Value::Seq(items)
    } else {
        Value::Map(items)
    })
}

/// The first character of a JSON / JSONC document's value, past any comments.
fn json_root_char(text: &str) -> Option<char> {
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        if let Some(line) = rest.strip_prefix("//") {
            rest = line.split_once('\n').map_or("", |(_, r)| r).trim_start();
        } else if let Some(block) = rest.strip_prefix("/*") {
            rest = block.split_once("*/").map_or("", |(_, r)| r).trim_start();
        } else {
            return rest.chars().next();
        }
    }
}

/// The neutral value of one node (container or scalar). Aborts on a YAML opaque
/// node (read-only and not a comment); records the node's style warning.
fn node_value(
    node: &Node,
    src: &Source,
    warnings: &mut Vec<ConvertWarning>,
) -> Result<Value, ConvertAbort> {
    if is_opaque(node) {
        return Err(ConvertAbort(
            "file contains unsupported YAML constructs (anchors, aliases, merge keys, tags, or a [ ] / { } that spans lines or holds `key: value` pairs in a list)"
                .into(),
        ));
    }
    if let Some(note) = style_note(node) {
        warnings.push(note);
    }
    match &node.kind {
        NodeKind::Table | NodeKind::InlineTable => {
            Ok(Value::Map(items_of(&node.children, src, warnings)?))
        }
        NodeKind::Array | NodeKind::ArrayOfTables => {
            Ok(Value::Seq(items_of(&node.children, src, warnings)?))
        }
        NodeKind::Scalar(_) => Ok(decode_scalar(src, node, warnings)),
        NodeKind::Root => root_to_value(node, src, warnings),
        NodeKind::Comment(_) => Ok(Value::Str(String::new())), // unreachable via items_of
    }
}

/// A YAML out-of-subset node (anchor/alias/merge/tag): read-only and not a
/// comment. `value_bridge::walk` mirrors this predicate.
pub(crate) fn is_opaque(node: &Node) -> bool {
    node.read_only && !is_comment(node)
}

/// Project a node's children into ordered [`Item`]s (comments interleaved).
fn items_of(
    children: &[Node],
    src: &Source,
    warnings: &mut Vec<ConvertWarning>,
) -> Result<Vec<Item>, ConvertAbort> {
    let mut out = Vec::with_capacity(children.len());
    for child in children {
        if is_comment(child) {
            let raw = child.value.as_deref().unwrap_or(&child.key);
            out.push(Item::Comment(strip_markers(raw)));
            continue;
        }
        if src.skip_opaque && is_opaque(child) {
            continue;
        }
        let value = node_value(child, src, warnings)?;
        let key = match child.path.last() {
            // A JSON path keeps the key as written; the other two decode it.
            Some(Seg::Key(k)) if src.format == DocFormat::Json => Some(unescape_json(k, warnings)),
            Some(Seg::Key(k)) => Some(k.clone()),
            _ => None,
        };
        let trailing = child.trailing_comment.as_deref().map(strip_markers);
        out.push(Item::Node {
            key,
            value,
            trailing,
        });
    }
    Ok(out)
}

/// A node's writing style that the default-style render will drop, as a warning
/// (or `None` when the style is already the target-neutral default).
fn style_note(node: &Node) -> Option<ConvertWarning> {
    if matches!(node.kind, NodeKind::ArrayOfTables) {
        return Some(ConvertWarning::ArrayOfTablesStyle);
    }
    match node.format {
        Format::Hex | Format::Octal | Format::Binary => Some(ConvertWarning::NonDecimalInt),
        Format::MultilineBasic | Format::Literal | Format::MultilineLiteral => {
            Some(ConvertWarning::MultilineString)
        }
        Format::SingleQuoted | Format::DoubleQuoted => Some(ConvertWarning::QuotedScalar),
        Format::LiteralBlock | Format::Folded => Some(ConvertWarning::BlockScalar),
        Format::Exponent => Some(ConvertWarning::ExponentFloat),
        Format::Dotted => Some(ConvertWarning::DottedTable),
        Format::Inline if matches!(node.kind, NodeKind::InlineTable) => {
            Some(ConvertWarning::InlineTable)
        }
        _ => None,
    }
}

/// Strip comment markers (`#`, `//`, `/* */`) and one leading space per line.
fn strip_markers(text: &str) -> String {
    let t = text.trim();
    if t.starts_with("/*") {
        let inner = t.trim_start_matches("/*").trim_end_matches("*/");
        return inner.trim().to_string();
    }
    text.lines()
        .map(|l| {
            let l = l.trim_start();
            let l = l
                .strip_prefix("//")
                .or_else(|| l.strip_prefix('#'))
                .unwrap_or(l);
            l.strip_prefix(' ').unwrap_or(l).to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ── scalar decoders (per source format) ─────────────────────────────────────────

fn decode_scalar(src: &Source, node: &Node, warnings: &mut Vec<ConvertWarning>) -> Value {
    match src.format {
        DocFormat::Toml => decode_toml(node),
        DocFormat::Json => decode_json(node, warnings),
        DocFormat::Yaml => decode_yaml(node, src.text, warnings),
    }
}

fn decode_toml(node: &Node) -> Value {
    let raw = node.value.as_deref().unwrap_or("").trim();
    match node.kind {
        NodeKind::Scalar(ScalarType::Bool) => Value::Bool(raw == "true"),
        NodeKind::Scalar(ScalarType::Integer) => decode_int(raw, node.format),
        NodeKind::Scalar(ScalarType::Float) => decode_float(raw, node.format),
        NodeKind::Scalar(ScalarType::String) => Value::Str(decode_toml_string(raw, node.format)),
        NodeKind::Scalar(ScalarType::Null) => Value::Null,
        NodeKind::Scalar(
            ScalarType::OffsetDatetime
            | ScalarType::LocalDatetime
            | ScalarType::LocalDate
            | ScalarType::LocalTime,
        ) => Value::Datetime(raw.to_string()),
        _ => Value::Str(raw.to_string()),
    }
}

fn decode_json(node: &Node, warnings: &mut Vec<ConvertWarning>) -> Value {
    let raw = node.value.as_deref().unwrap_or("").trim();
    match node.kind {
        NodeKind::Scalar(ScalarType::Bool) => Value::Bool(raw == "true"),
        NodeKind::Scalar(ScalarType::Integer) => decode_int(raw, node.format),
        NodeKind::Scalar(ScalarType::Float) => decode_float(raw, node.format),
        NodeKind::Scalar(ScalarType::String) => {
            Value::Str(unescape_json(strip_quotes(raw, '"'), warnings))
        }
        NodeKind::Scalar(ScalarType::Null) => Value::Null,
        _ => Value::Str(raw.to_string()),
    }
}

fn decode_yaml(node: &Node, text: &str, warnings: &mut Vec<ConvertWarning>) -> Value {
    let raw = node.value.as_deref().unwrap_or("");
    match node.kind {
        NodeKind::Scalar(ScalarType::Null) => Value::Null,
        NodeKind::Scalar(ScalarType::Bool) => {
            Value::Bool(matches!(raw.trim(), "true" | "True" | "TRUE"))
        }
        NodeKind::Scalar(ScalarType::Integer) => decode_int(raw.trim(), node.format),
        NodeKind::Scalar(ScalarType::Float) => decode_float(raw.trim(), node.format),
        NodeKind::Scalar(ScalarType::String) => {
            Value::Str(decode_yaml_string(raw, node, text, warnings))
        }
        _ => Value::Str(raw.trim().to_string()),
    }
}

/// Shared integer decode (radix prefixes, `_` group separators). One outside
/// `i64` keeps its digits as text.
fn decode_int(raw: &str, fmt: Format) -> Value {
    let body = raw.trim_start_matches(['+', '-']).replace('_', "");
    let (digits, radix) = match fmt {
        Format::Hex => (strip_radix(&body, "0x", "0X"), 16),
        Format::Octal => (strip_radix(&body, "0o", "0O"), 8),
        Format::Binary => (strip_radix(&body, "0b", "0B"), 2),
        _ => (&*body, 10),
    };
    let Some(digits) = decimal_digits(digits, radix) else {
        return Value::Str(raw.to_string());
    };
    let sign = if raw.starts_with('-') { "-" } else { "" };
    let text = format!("{sign}{digits}");
    match text.parse() {
        Ok(v) => Value::Int(v),
        Err(_) => Value::BigInt(text),
    }
}

/// `digits` (base `radix`, any length) in decimal, without leading zeros.
fn decimal_digits(digits: &str, radix: u32) -> Option<String> {
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    if radix == 10 {
        let trimmed = digits.trim_start_matches('0');
        return Some(if trimmed.is_empty() { "0" } else { trimmed }.to_string());
    }
    // Little-endian base-10⁹ limbs.
    let mut limbs = vec![0u64];
    for d in digits.chars().filter_map(|c| c.to_digit(radix)) {
        let mut carry = u64::from(d);
        for limb in &mut limbs {
            let v = *limb * u64::from(radix) + carry;
            *limb = v % 1_000_000_000;
            carry = v / 1_000_000_000;
        }
        if carry > 0 {
            limbs.push(carry);
        }
    }
    let mut out = limbs.pop()?.to_string();
    for limb in limbs.iter().rev() {
        out.push_str(&format!("{limb:09}"));
    }
    Some(out)
}

fn strip_radix<'a>(s: &'a str, lo: &str, hi: &str) -> &'a str {
    s.strip_prefix(lo)
        .or_else(|| s.strip_prefix(hi))
        .unwrap_or(s)
}

/// Shared float decode (handles inf/nan formats; `_` group separators).
fn decode_float(raw: &str, fmt: Format) -> Value {
    match fmt {
        Format::Inf => Value::Float(if raw.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        }),
        Format::Nan => Value::Float(f64::NAN),
        _ => {
            let body = raw.replace('_', "");
            match body.parse::<f64>() {
                // `f64` holds the written number: any shortest form will do.
                Ok(f) if significant(&body) == significant(&format!("{f:e}")) => Value::Float(f),
                Ok(_) => Value::Decimal(decimal_text(&body)),
                Err(_) => Value::Str(raw.to_string()),
            }
        }
    }
}

/// Split a decimal literal into integer digits, fraction digits and exponent.
fn decimal_parts(s: &str) -> (&str, &str, &str) {
    let body = s.trim_start_matches(['+', '-']);
    let (mantissa, exp) = body.split_once(['e', 'E']).unwrap_or((body, ""));
    let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    (int, frac, exp)
}

/// The exact number a decimal literal states: its significant digits and the
/// power of ten of the last one. `None` when the exponent itself is off the scale.
fn significant(s: &str) -> Option<(String, i64)> {
    let (int, frac, exp) = decimal_parts(s);
    let all = format!("{int}{frac}");
    let digits = all.trim_start_matches('0').trim_end_matches('0');
    if digits.is_empty() {
        return Some((String::new(), 0));
    }
    let exp = if exp.is_empty() {
        0
    } else {
        exp.parse::<i64>().ok()?
    };
    let zeros = all.len() - all.trim_end_matches('0').len();
    let shift = zeros as i64 - frac.len() as i64;
    Some((digits.to_string(), exp.checked_add(shift)?))
}

/// A decimal literal in the one spelling JSON, TOML and YAML all read as a float.
fn decimal_text(s: &str) -> String {
    let (int, frac, exp) = decimal_parts(s);
    let sign = if s.starts_with('-') { "-" } else { "" };
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let frac = if frac.is_empty() { "0" } else { frac };
    if exp.is_empty() {
        return format!("{sign}{int}.{frac}");
    }
    let exp_sign = if exp.starts_with('-') { '-' } else { '+' };
    let exp = exp.trim_start_matches(['+', '-']);
    format!("{sign}{int}.{frac}e{exp_sign}{exp}")
}

fn strip_quotes(s: &str, q: char) -> &str {
    let s = s.trim();
    if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn decode_toml_string(raw: &str, fmt: Format) -> String {
    // A line break inside a string reads as `\n` whatever the file uses.
    let raw = raw.trim().replace("\r\n", "\n");
    let delim = match fmt {
        Format::MultilineLiteral | Format::MultilineBasic => 3,
        _ => 1,
    };
    let inner = string_inner(&raw, delim);
    match fmt {
        Format::Literal | Format::MultilineLiteral => inner,
        // The parser has already checked every escape.
        _ => unescape_basic(&inner, delim == 3).unwrap_or(inner),
    }
}

fn decode_yaml_string(
    raw: &str,
    node: &Node,
    text: &str,
    warnings: &mut Vec<ConvertWarning>,
) -> String {
    match node.format {
        Format::SingleQuoted => strip_quotes(raw, '\'').replace("''", "'"),
        Format::DoubleQuoted => decode_double(strip_quotes(raw, '"')),
        Format::LiteralBlock | Format::Folded => {
            decode_block(raw, parent_column(node, text), warnings)
        }
        _ => raw.trim().to_string(),
    }
}

/// The column of the key or `-` a block scalar belongs to: its indentation
/// digit (`|2`) counts from there.
fn parent_column(node: &Node, text: &str) -> usize {
    let column = |at: usize| at - text[..at].rfind('\n').map_or(0, |i| i + 1);
    match &node.key_text_range {
        Some(key) => column(key.start),
        None => column(text[..node.text_range.start].trim_end().len()).saturating_sub(1),
    }
}

/// Decode a YAML block scalar's raw text (header line included).
fn decode_block(raw: &str, parent_column: usize, warnings: &mut Vec<ConvertWarning>) -> String {
    let raw = raw.replace("\r\n", "\n");
    let Some((header, body)) = raw.split_once('\n') else {
        return String::new();
    };
    let header = header.split([' ', '\t']).next().unwrap_or("");
    let spaces = |l: &str| l.len() - l.trim_start_matches(' ').len();
    let indent = match header.chars().find_map(|c| c.to_digit(10)) {
        Some(n) => parent_column + n as usize,
        None => body
            .lines()
            .find(|l| spaces(l) < l.len())
            .map_or(usize::MAX, spaces),
    };
    // A shallower line cannot be text: it is a comment, and it ends the scalar.
    let text_end = body
        .split_inclusive('\n')
        .take_while(|l| l.trim().is_empty() || spaces(l) >= indent)
        .map(str::len)
        .sum();
    if text_end < body.len() {
        warnings.push(ConvertWarning::CommentDropped);
    }
    let body = &body[..text_end];
    let lines: Vec<&str> = body.lines().map(|l| &l[spaces(l).min(indent)..]).collect();
    let kept = lines
        .iter()
        .rposition(|l| !l.is_empty())
        .map_or(0, |i| i + 1);
    let mut out = if header.starts_with('>') {
        fold_lines(&lines[..kept])
    } else {
        lines[..kept].join("\n")
    };
    // Line breaks after the last text line: all, one or none of them stay.
    let mut breaks = lines.len() - kept + usize::from(kept > 0);
    if !body.ends_with('\n') {
        breaks = breaks.saturating_sub(1);
    }
    let keep = match (header.contains('+'), header.contains('-')) {
        (true, _) => breaks,
        (_, true) => 0,
        _ => breaks.min(usize::from(kept > 0)),
    };
    out.push_str(&"\n".repeat(keep));
    out
}

/// Fold a `>` scalar's lines: one line break between two plain lines is a space,
/// blank lines are breaks, and a further-indented line keeps its own breaks.
fn fold_lines(lines: &[&str]) -> String {
    let mut out = String::new();
    let mut prev: Option<&str> = None;
    let mut blanks = 0;
    for line in lines {
        if line.is_empty() {
            blanks += 1;
            continue;
        }
        let deeper = |l: &str| l.starts_with([' ', '\t']);
        match prev {
            Some(p) if deeper(p) || deeper(line) => blanks += 1,
            Some(_) if blanks == 0 => out.push(' '),
            _ => {}
        }
        out.push_str(&"\n".repeat(blanks));
        out.push_str(line);
        blanks = 0;
        prev = Some(line);
    }
    out
}

/// Decode a JSON string body. Half of a surrogate pair stands for no character:
/// it stays as written, with a warning.
fn unescape_json(s: &str, warnings: &mut Vec<ConvertWarning>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let Some(c) = rest.chars().next() else {
            out.push('\\');
            break;
        };
        if c == 'u' {
            let second = rest
                .get(5..)
                .and_then(|r| r.strip_prefix('\\'))
                .and_then(hex_unit);
            let decoded = hex_unit(rest)
                .and_then(|first| char::decode_utf16([first].into_iter().chain(second)).next());
            match decoded {
                Some(Ok(ch)) => {
                    out.push(ch);
                    rest = &rest[if ch.len_utf16() == 2 { 11 } else { 5 }..];
                    continue;
                }
                _ => warnings.push(ConvertWarning::LoneSurrogate),
            }
        }
        match c {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            '"' | '\\' | '/' => out.push(c),
            other => out.extend(['\\', other]),
        }
        rest = &rest[c.len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// The code unit of a `uXXXX` escape body at the start of `s`.
fn hex_unit(s: &str) -> Option<u16> {
    let hex = s.strip_prefix('u')?.get(..4)?;
    hex.bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then(|| u16::from_str_radix(hex, 16).ok())?
}

// ── target loss policy ───────────────────────────────────────────────────────

fn analyze(
    value: &Value,
    target: DocFormat,
    warnings: &mut Vec<ConvertWarning>,
) -> Result<(), ConvertAbort> {
    if target == DocFormat::Toml && value.has_null() {
        let mut paths = Vec::new();
        collect_null_paths(value, String::new(), &mut paths);
        return Err(ConvertAbort(format!(
            "cannot convert to TOML: TOML has no null; null at: {}",
            paths.join(", ")
        )));
    }
    if target != DocFormat::Toml && value.has_datetime() {
        warnings.push(ConvertWarning::DatetimeToString);
    }
    if target == DocFormat::Json
        && any_scalar(value, &|v| matches!(v, Value::Float(f) if !f.is_finite()))
    {
        warnings.push(ConvertWarning::NonFiniteToString);
    }
    // TOML promises 64-bit integers only.
    if target == DocFormat::Toml && any_scalar(value, &|v| matches!(v, Value::BigInt(_))) {
        warnings.push(ConvertWarning::BigIntToString);
    }
    if drops_comment(value, target) {
        warnings.push(ConvertWarning::CommentDropped);
    }
    Ok(())
}

fn collect_null_paths(value: &Value, prefix: String, out: &mut Vec<String>) {
    match value {
        Value::Null => out.push(if prefix.is_empty() {
            "<root>".into()
        } else {
            prefix
        }),
        Value::Map(items) => {
            for it in items {
                if let Item::Node { key, value, .. } = it {
                    let k = key.as_deref().unwrap_or("?");
                    let p = if prefix.is_empty() {
                        k.to_string()
                    } else {
                        format!("{prefix}.{k}")
                    };
                    collect_null_paths(value, p, out);
                }
            }
        }
        Value::Seq(items) => {
            let mut i = 0;
            for it in items {
                if let Item::Node { value, .. } = it {
                    collect_null_paths(value, format!("{prefix}[{i}]"), out);
                    i += 1;
                }
            }
        }
        _ => {}
    }
}

fn any_scalar(value: &Value, test: &impl Fn(&Value) -> bool) -> bool {
    match value {
        Value::Map(items) | Value::Seq(items) => items.iter().any(|it| match it {
            Item::Node { value, .. } => any_scalar(value, test),
            Item::Comment(_) => false,
        }),
        scalar => test(scalar),
    }
}

/// Whether `target`'s renderer has no place for some comment below `value`,
/// whose own comments it does write.
fn drops_comment(value: &Value, target: DocFormat) -> bool {
    let (Value::Map(items) | Value::Seq(items)) = value else {
        return false;
    };
    items.iter().any(|it| {
        let Item::Node {
            value: child,
            trailing,
            ..
        } = it
        else {
            return false;
        };
        match (target, child) {
            (DocFormat::Json, _) => false,
            // An entry with a block body: its header line takes no comment.
            (DocFormat::Yaml, Value::Map(inner) | Value::Seq(inner)) if has_node(inner) => {
                trailing.is_some() || drops_comment(child, target)
            }
            // A list here is a `[[group]]`, whose entries are all sections.
            (DocFormat::Toml, _) if toml_is_section(child) || matches!(value, Value::Seq(_)) => {
                trailing.is_some() || drops_comment(child, target)
            }
            // Written on one line: only the trailing comment stays.
            _ => has_comment(child),
        }
    })
}

fn has_comment(value: &Value) -> bool {
    match value {
        Value::Map(items) | Value::Seq(items) => items.iter().any(|it| match it {
            Item::Comment(_) => true,
            Item::Node {
                value, trailing, ..
            } => trailing.is_some() || has_comment(value),
        }),
        _ => false,
    }
}

// ── reparse safety net ───────────────────────────────────────────────────────

fn reparse_check(text: &str, target: DocFormat) -> Result<(), ConvertAbort> {
    AnyDocument::from_str_as(text, target)
        .map_err(|e| ConvertAbort(format!("internal: converted output did not re-parse: {e}")))?;
    Ok(())
}

// ── renderers (default style) ──────────────────────────────────────────────────

// JSON ----------------------------------------------------------------------------

fn render_json(value: &Value) -> String {
    let mut s = String::new();
    render_json_value(value, 0, &mut s);
    s.push('\n');
    s
}

fn render_json_value(value: &Value, indent: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&json_float(*f)),
        Value::BigInt(n) | Value::Decimal(n) => out.push_str(n),
        Value::Str(s) => {
            out.push('"');
            out.push_str(&json_escape(s));
            out.push('"');
        }
        Value::Datetime(d) => {
            out.push('"');
            out.push_str(&json_escape(d));
            out.push('"');
        }
        Value::Map(items) | Value::Seq(items) => {
            let is_map = matches!(value, Value::Map(_));
            let (open, close) = if is_map { ('{', '}') } else { ('[', ']') };
            let total_nodes = items
                .iter()
                .filter(|i| matches!(i, Item::Node { .. }))
                .count();
            if total_nodes == 0 && items.is_empty() {
                out.push(open);
                out.push(close);
                return;
            }
            out.push(open);
            out.push('\n');
            let pad = "  ".repeat(indent + 1);
            let mut seen = 0;
            for it in items {
                match it {
                    Item::Comment(text) => {
                        for line in text.split('\n') {
                            out.push_str(&pad);
                            out.push_str("// ");
                            out.push_str(line);
                            out.push('\n');
                        }
                    }
                    Item::Node {
                        key,
                        value,
                        trailing,
                    } => {
                        out.push_str(&pad);
                        if is_map {
                            out.push('"');
                            out.push_str(&json_escape(key.as_deref().unwrap_or("")));
                            out.push_str("\": ");
                        }
                        render_json_value(value, indent + 1, out);
                        seen += 1;
                        if seen < total_nodes {
                            out.push(',');
                        }
                        if let Some(t) = trailing {
                            out.push_str(" // ");
                            out.push_str(t);
                        }
                        out.push('\n');
                    }
                }
            }
            out.push_str(&"  ".repeat(indent));
            out.push(close);
        }
    }
}

fn json_float(f: f64) -> String {
    if f.is_finite() {
        let s = f.to_string();
        if s.contains('.') || s.contains('e') || s.contains('E') {
            s
        } else {
            format!("{s}.0")
        }
    } else if f.is_nan() {
        "\"nan\"".into()
    } else if f < 0.0 {
        "\"-inf\"".into()
    } else {
        "\"inf\"".into()
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

// YAML ----------------------------------------------------------------------------

fn render_yaml(value: &Value) -> Result<String, ConvertAbort> {
    let mut s = String::new();
    // An empty map root renders as an empty document: the YAML backend (like
    // taplo for TOML) treats an empty file as a valid, empty mapping. It accepts
    // neither a root-level flow collection nor a scalar root.
    match value {
        Value::Map(items) => render_yaml_map(items, 0, &mut s),
        Value::Seq(items) if has_node(items) => render_yaml_seq(items, 0, &mut s),
        _ => {
            return Err(ConvertAbort(
                "cannot convert to YAML: the document root must be a table or a non-empty list"
                    .into(),
            ))
        }
    }
    Ok(s)
}

fn render_yaml_map(items: &[Item], indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    for it in items {
        match it {
            Item::Comment(text) => {
                for line in text.split('\n') {
                    out.push_str(&pad);
                    out.push_str("# ");
                    out.push_str(line);
                    out.push('\n');
                }
            }
            Item::Node {
                key,
                value,
                trailing,
            } => {
                let key = yaml_key(key.as_deref().unwrap_or(""));
                yaml_entry(
                    &pad,
                    &format!("{key}:"),
                    value,
                    trailing.as_deref(),
                    indent,
                    out,
                );
            }
        }
    }
}

fn render_yaml_seq(items: &[Item], indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    for it in items {
        match it {
            Item::Comment(text) => {
                for line in text.split('\n') {
                    out.push_str(&pad);
                    out.push_str("# ");
                    out.push_str(line);
                    out.push('\n');
                }
            }
            Item::Node {
                value, trailing, ..
            } => match value {
                Value::Map(inner) if has_node(inner) => {
                    // Compact block: first entry on the dash line.
                    render_yaml_seq_map(inner, indent, out);
                }
                Value::Seq(inner) if has_node(inner) => {
                    out.push_str(&pad);
                    out.push_str("-\n");
                    render_yaml_seq(inner, indent + 1, out);
                }
                _ => {
                    out.push_str(&pad);
                    out.push_str("- ");
                    out.push_str(&yaml_scalar_or_empty(value));
                    if let Some(t) = trailing {
                        out.push_str("  # ");
                        out.push_str(t);
                    }
                    out.push('\n');
                }
            },
        }
    }
}

/// A map as a sequence element: first entry on the `- ` line, rest aligned under it.
fn render_yaml_seq_map(items: &[Item], indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    let cont = "  ".repeat(indent + 1); // aligned past "- "
    let mut first = true;
    for it in items {
        match it {
            Item::Comment(text) => {
                for line in text.split('\n') {
                    out.push_str(&cont);
                    out.push_str("# ");
                    out.push_str(line);
                    out.push('\n');
                }
            }
            Item::Node {
                key,
                value,
                trailing,
            } => {
                let key = yaml_key(key.as_deref().unwrap_or(""));
                let prefix = if first {
                    format!("{pad}- ")
                } else {
                    cont.clone()
                };
                first = false;
                yaml_entry(
                    &prefix,
                    &format!("{key}:"),
                    value,
                    trailing.as_deref(),
                    indent + 1,
                    out,
                );
            }
        }
    }
}

/// Emit one `key:`-style entry (`prefix` already holds indent + any `- `).
fn yaml_entry(
    prefix: &str,
    label: &str,
    value: &Value,
    trailing: Option<&str>,
    indent: usize,
    out: &mut String,
) {
    match value {
        Value::Map(inner) if has_node(inner) => {
            out.push_str(prefix);
            out.push_str(label);
            out.push('\n');
            render_yaml_map(inner, indent + 1, out);
        }
        Value::Seq(inner) if has_node(inner) => {
            out.push_str(prefix);
            out.push_str(label);
            out.push('\n');
            render_yaml_seq(inner, indent + 1, out);
        }
        _ => {
            out.push_str(prefix);
            out.push_str(label);
            out.push(' ');
            out.push_str(&yaml_scalar_or_empty(value));
            if let Some(t) = trailing {
                out.push_str("  # ");
                out.push_str(t);
            }
            out.push('\n');
        }
    }
}

fn yaml_scalar_or_empty(value: &Value) -> String {
    match value {
        Value::Map(_) => "{}".into(),
        Value::Seq(_) => "[]".into(),
        other => yaml_scalar(other),
    }
}

fn yaml_scalar(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => yaml_float(*f),
        Value::BigInt(n) | Value::Decimal(n) => n.clone(),
        Value::Str(s) => yaml_string(s),
        Value::Datetime(d) => yaml_quoted(d),
        Value::Map(_) => "{}".into(),
        Value::Seq(_) => "[]".into(),
    }
}

fn yaml_float(f: f64) -> String {
    if f.is_nan() {
        ".nan".into()
    } else if f.is_infinite() {
        if f < 0.0 {
            "-.inf".into()
        } else {
            ".inf".into()
        }
    } else {
        let s = f.to_string();
        if s.contains('.') || s.contains('e') || s.contains('E') {
            s
        } else {
            format!("{s}.0")
        }
    }
}

fn yaml_string(s: &str) -> String {
    if yaml_plain_safe(s) {
        s.to_string()
    } else {
        yaml_quoted(s)
    }
}

fn yaml_quoted(s: &str) -> String {
    format!("\"{}\"", encode_double(s))
}

fn yaml_key(s: &str) -> String {
    yaml_string(s)
}

/// Conservative plain-scalar safety: no quoting needed and re-parses as a string.
fn yaml_plain_safe(s: &str) -> bool {
    if s.is_empty() || s != s.trim() || s.contains(yaml_unprintable) {
        return false;
    }
    if let Some(first) = s.chars().next() {
        if matches!(
            first,
            '-' | '?'
                | ':'
                | ','
                | '['
                | ']'
                | '{'
                | '}'
                | '#'
                | '&'
                | '*'
                | '!'
                | '|'
                | '>'
                | '\''
                | '"'
                | '%'
                | '@'
                | '`'
        ) {
            return false;
        }
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') {
        return false;
    }
    // Would re-parse as a non-string scalar (number/bool/null) → must quote.
    !looks_like_nonstring(s)
}

fn looks_like_nonstring(s: &str) -> bool {
    let typed = |s: &str| classify_plain_scalar(s).0 != NodeKind::Scalar(ScalarType::String);
    typed(s) || s.parse::<f64>().is_ok() || {
        // YAML 1.1 readers know more notations: `yes`, `1_000`, `0b11`, `+0x1F`,
        // `1:30`, dates and the special keys.
        let word = s.to_ascii_lowercase();
        let digits = s.replace('_', "");
        let digits = digits.strip_prefix('+').unwrap_or(&digits);
        let binary = digits.strip_prefix("0b");
        matches!(
            word.as_str(),
            "y" | "n" | "yes" | "no" | "on" | "off" | "=" | "<<"
        ) || typed(digits)
            || binary.is_some_and(|b| !b.is_empty() && b.bytes().all(|c| matches!(c, b'0' | b'1')))
            || is_clock_or_date(digits)
    }
}

/// `1:30`, `12:30:45.5`, `2024-01-01`, `2024-01-01T10:00:00Z`: digits plus the
/// punctuation of a time, or a date with whatever time follows it.
fn is_clock_or_date(s: &str) -> bool {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let made_of = |extra: &str| s.chars().all(|c| c.is_ascii_digit() || extra.contains(c));
    let lead = digits(s);
    (lead > 0 && s.contains(':') && made_of(":."))
        || (lead == 4 && s[4..].starts_with('-') && digits(&s[5..]) > 0 && made_of("-:.+TtZz "))
}

fn has_node(items: &[Item]) -> bool {
    items.iter().any(|i| matches!(i, Item::Node { .. }))
}

// TOML ----------------------------------------------------------------------------

fn render_toml(value: &Value) -> Result<String, ConvertAbort> {
    let items = match value {
        Value::Map(items) => items,
        _ => {
            return Err(ConvertAbort(
                "cannot convert to TOML: the document root is not a table".into(),
            ))
        }
    };
    let mut out = String::new();
    render_toml_table(items, &[], &mut out);
    if out.is_empty() {
        // an empty document is valid TOML
        return Ok(out);
    }
    Ok(out)
}

/// Render the body of a table at `prefix`: scalar/inline entries first, then
/// `[sub]` / `[[aot]]` sections (TOML requires keys before sub-table headers).
fn render_toml_table(items: &[Item], prefix: &[String], out: &mut String) {
    // Phase A: comments + inline (scalar/array/empty) entries.
    for it in items {
        match it {
            Item::Comment(text) => {
                for (i, line) in text.split('\n').enumerate() {
                    if i == 0 && out.is_empty() && hints::toml_hint_value(line).is_some() {
                        out.push('#'); // schema hint: no space after `#` (Taplo convention)
                    } else {
                        out.push_str("# ");
                    }
                    out.push_str(line);
                    out.push('\n');
                }
            }
            Item::Node {
                key,
                value,
                trailing,
            } => {
                if toml_is_section(value) {
                    continue;
                }
                let k = toml_key(key.as_deref().unwrap_or(""));
                out.push_str(&k);
                out.push_str(" = ");
                out.push_str(&toml_inline_value(value));
                if let Some(t) = trailing {
                    out.push_str("  # ");
                    out.push_str(t);
                }
                out.push('\n');
            }
        }
    }
    // Phase B: sections.
    for it in items {
        let Item::Node { key, value, .. } = it else {
            continue;
        };
        if !toml_is_section(value) {
            continue;
        }
        let key = key.as_deref().unwrap_or("");
        let mut path = prefix.to_vec();
        path.push(key.to_string());
        match value {
            Value::Map(inner) => {
                out.push('\n');
                out.push('[');
                out.push_str(&toml_path(&path));
                out.push_str("]\n");
                render_toml_table(inner, &path, out);
            }
            Value::Seq(inner) => {
                for el in inner {
                    match el {
                        Item::Comment(text) => {
                            for line in text.split('\n') {
                                out.push_str("# ");
                                out.push_str(line);
                                out.push('\n');
                            }
                        }
                        Item::Node {
                            value: Value::Map(body),
                            ..
                        } => {
                            out.push('\n');
                            out.push_str("[[");
                            out.push_str(&toml_path(&path));
                            out.push_str("]]\n");
                            render_toml_table(body, &path, out);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// A value rendered as a `[table]` / `[[aot]]` section rather than inline:
/// a non-empty map, or a non-empty sequence whose every element is a map.
fn toml_is_section(value: &Value) -> bool {
    match value {
        Value::Map(items) => has_node(items),
        Value::Seq(items) => {
            let nodes: Vec<&Value> = items
                .iter()
                .filter_map(|i| match i {
                    Item::Node { value, .. } => Some(value),
                    Item::Comment(_) => None,
                })
                .collect();
            !nodes.is_empty() && nodes.iter().all(|v| matches!(v, Value::Map(_)))
        }
        _ => false,
    }
}

fn toml_inline_value(value: &Value) -> String {
    match value {
        Value::Null => "\"\"".into(), // unreachable (null→TOML aborts); defensive
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => toml_float(*f),
        Value::Decimal(n) => n.clone(),
        Value::BigInt(n) => encode_basic_string(n),
        Value::Str(s) => encode_basic_string(s),
        Value::Datetime(d) => d.clone(),
        Value::Seq(items) => {
            let parts: Vec<String> = items
                .iter()
                .filter_map(|i| match i {
                    Item::Node { value, .. } => Some(toml_inline_value(value)),
                    Item::Comment(_) => None,
                })
                .collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Map(items) => {
            let parts: Vec<String> = items
                .iter()
                .filter_map(|i| match i {
                    Item::Node { key, value, .. } => Some(format!(
                        "{} = {}",
                        toml_key(key.as_deref().unwrap_or("")),
                        toml_inline_value(value)
                    )),
                    Item::Comment(_) => None,
                })
                .collect();
            if parts.is_empty() {
                "{}".into()
            } else {
                format!("{{ {} }}", parts.join(", "))
            }
        }
    }
}

fn toml_float(f: f64) -> String {
    if f.is_nan() {
        "nan".into()
    } else if f.is_infinite() {
        if f < 0.0 {
            "-inf".into()
        } else {
            "inf".into()
        }
    } else {
        let s = f.to_string();
        if s.contains('.') || s.contains('e') || s.contains('E') {
            s
        } else {
            format!("{s}.0")
        }
    }
}

/// A single key segment: bare if it matches `[A-Za-z0-9_-]+`, else quoted. So is
/// one that starts like a date: the parser refuses it bare in a `[header]`.
fn toml_key(s: &str) -> String {
    if !s.is_empty()
        && !is_clock_or_date(s.get(..10).unwrap_or(""))
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        s.to_string()
    } else {
        encode_basic_string(s)
    }
}

fn toml_path(path: &[String]) -> String {
    path.iter()
        .map(|s| toml_key(s))
        .collect::<Vec<_>>()
        .join(".")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::document::ConfigDocument;

    fn load(src: &str, fmt: DocFormat) -> AnyDocument {
        AnyDocument::from_str_as(src, fmt).unwrap()
    }

    fn convert_str(src: &str, from: DocFormat, to: DocFormat) -> ConvertResult {
        convert(&load(src, from), to).unwrap()
    }

    #[test]
    fn toml_to_json_basic() {
        let r = convert_str(
            "a = 1\nb = \"x\"\nc = true\n",
            DocFormat::Toml,
            DocFormat::Json,
        );
        assert_eq!(
            r.text,
            "{\n  \"a\": 1,\n  \"b\": \"x\",\n  \"c\": true\n}\n"
        );
    }

    #[test]
    fn empty_document_converts_to_every_target() {
        // An empty TOML/YAML file and an empty JSON object are all "empty
        // map" roots; every (from, to) pair must survive the reparse net.
        let sources = [
            ("", DocFormat::Toml),
            ("", DocFormat::Yaml),
            ("{}\n", DocFormat::Json),
        ];
        for (src, from) in sources {
            for to in [DocFormat::Toml, DocFormat::Json, DocFormat::Yaml] {
                let r = convert(&load(src, from), to)
                    .unwrap_or_else(|e| panic!("{from:?} -> {to:?} must convert: {e}"));
                let expected = match to {
                    DocFormat::Json => "{}\n",
                    DocFormat::Toml | DocFormat::Yaml => "",
                };
                assert_eq!(r.text, expected, "{from:?} -> {to:?}");
            }
        }
    }

    #[test]
    fn toml_to_yaml_nested_table() {
        let r = convert_str(
            "[server]\nhost = \"localhost\"\nport = 8080\n",
            DocFormat::Toml,
            DocFormat::Yaml,
        );
        assert_eq!(r.text, "server:\n  host: localhost\n  port: 8080\n");
    }

    #[test]
    fn json_to_toml_scope_tables() {
        let r = convert_str(
            "{ \"x\": 1, \"o\": { \"y\": 2 } }\n",
            DocFormat::Json,
            DocFormat::Toml,
        );
        assert_eq!(r.text, "x = 1\n\n[o]\ny = 2\n");
    }

    #[test]
    fn json_schema_hint_becomes_yaml_modeline() {
        let r = convert_str(
            "{ \"$schema\": \"./s.json\", \"a\": 1 }\n",
            DocFormat::Json,
            DocFormat::Yaml,
        );
        assert!(r
            .text
            .starts_with("# yaml-language-server: $schema=./s.json\n"));
        assert!(!r.text["# yaml-language-server: $schema=./s.json\n".len()..].contains("$schema"));
        assert!(r.warnings.is_empty());
    }

    #[test]
    fn json_schema_hint_becomes_toml_first_line() {
        let r = convert_str(
            "{ \"$schema\": \"./s.json\", \"a\": 1 }\n",
            DocFormat::Json,
            DocFormat::Toml,
        );
        assert!(r.text.starts_with("#:schema ./s.json\n"));
    }

    #[test]
    fn yaml_modeline_becomes_json_schema_field() {
        let r = convert_str(
            "# yaml-language-server: $schema=./s.json\na: 1\n",
            DocFormat::Yaml,
            DocFormat::Json,
        );
        let v: serde_json::Value = serde_json::from_str(&r.text).unwrap();
        assert_eq!(v.get("$schema").and_then(|s| s.as_str()), Some("./s.json"));
        assert!(!r.text.contains("yaml-language-server"));
    }

    #[test]
    fn toml_schema_hint_becomes_yaml_modeline() {
        let r = convert_str(
            "#:schema ./s.json\nport = 1\n",
            DocFormat::Toml,
            DocFormat::Yaml,
        );
        assert!(r
            .text
            .starts_with("# yaml-language-server: $schema=./s.json\n"));
    }

    #[test]
    fn yaml_modeline_becomes_toml_first_line() {
        let r = convert_str(
            "# yaml-language-server: $schema=./s.json\nport: 1\n",
            DocFormat::Yaml,
            DocFormat::Toml,
        );
        assert!(r.text.starts_with("#:schema ./s.json\n"));
    }

    #[test]
    fn toml_schema_hint_becomes_json_schema_field() {
        let r = convert_str(
            "#:schema ./s.json\nport = 1\n",
            DocFormat::Toml,
            DocFormat::Json,
        );
        let v: serde_json::Value = serde_json::from_str(&r.text).unwrap();
        assert_eq!(v.get("$schema").and_then(|s| s.as_str()), Some("./s.json"));
    }

    #[test]
    fn yaml_modeline_dropped_with_warning_on_sequence_root_to_json() {
        let r = convert_str(
            "# yaml-language-server: $schema=./s.json\n- 1\n- 2\n",
            DocFormat::Yaml,
            DocFormat::Json,
        );
        assert_eq!(r.text, "[\n  1,\n  2\n]\n");
        assert_eq!(r.warnings, vec![ConvertWarning::HintDroppedJsonRoot]);
    }

    #[test]
    fn no_hint_present_is_unaffected() {
        let r = convert_str(
            "a = 1\nb = \"x\"\nc = true\n",
            DocFormat::Toml,
            DocFormat::Json,
        );
        assert!(r.warnings.is_empty());
        assert_eq!(
            r.text,
            "{\n  \"a\": 1,\n  \"b\": \"x\",\n  \"c\": true\n}\n"
        );
    }

    #[test]
    fn toml_hint_line_split_from_merged_leading_comment_block() {
        let r = convert_str(
            "#:schema ./s.json\n# keep me\nport = 1\n",
            DocFormat::Toml,
            DocFormat::Yaml,
        );
        assert!(r
            .text
            .starts_with("# yaml-language-server: $schema=./s.json\n"));
        assert!(r.text.contains("keep me"));
    }

    #[test]
    fn yaml_modeline_not_first_leading_comment_still_translates() {
        let r = convert_str(
            "# header\n# yaml-language-server: $schema=./s.json\nport: 1\n",
            DocFormat::Yaml,
            DocFormat::Json,
        );
        assert!(r.text.contains("\"$schema\": \"./s.json\""));
        assert!(r.text.contains("header"));
        assert!(!r.text.contains("yaml-language-server"));
    }

    #[test]
    fn yaml_modeline_after_blank_line_still_translates() {
        let r = convert_str(
            "# header\n\n# yaml-language-server: $schema=./s.json\nport: 1\n",
            DocFormat::Yaml,
            DocFormat::Toml,
        );
        assert!(r.text.starts_with("#:schema ./s.json\n"));
        assert!(r.text.contains("header"));
        assert!(!r.text.contains("yaml-language-server"));
    }

    #[test]
    fn json_array_of_objects_to_toml_aot() {
        let r = convert_str(
            "{ \"items\": [ { \"n\": 1 }, { \"n\": 2 } ] }\n",
            DocFormat::Json,
            DocFormat::Toml,
        );
        assert_eq!(r.text, "\n[[items]]\nn = 1\n\n[[items]]\nn = 2\n");
    }

    #[test]
    fn comments_carry_toml_to_json() {
        let r = convert_str("# hi\na = 1\n", DocFormat::Toml, DocFormat::Json);
        assert_eq!(r.text, "{\n  // hi\n  \"a\": 1\n}\n");
    }

    #[test]
    fn trailing_comment_carries_to_yaml() {
        let r = convert_str("a = 1 # note\n", DocFormat::Toml, DocFormat::Yaml);
        assert_eq!(r.text, "a: 1  # note\n");
    }

    #[test]
    fn null_to_toml_aborts_with_path() {
        let err = convert(
            &load("{ \"a\": { \"b\": null } }\n", DocFormat::Json),
            DocFormat::Toml,
        )
        .unwrap_err();
        assert!(err.0.contains("null"));
        assert!(err.0.contains("a.b"));
    }

    #[test]
    fn null_survives_json_to_yaml() {
        let r = convert_str("{ \"a\": null }\n", DocFormat::Json, DocFormat::Yaml);
        assert_eq!(r.text, "a: null\n");
    }

    #[test]
    fn datetime_to_json_warns_and_stringifies() {
        let r = convert_str(
            "when = 2021-01-01T00:00:00Z\n",
            DocFormat::Toml,
            DocFormat::Json,
        );
        assert_eq!(r.text, "{\n  \"when\": \"2021-01-01T00:00:00Z\"\n}\n");
        assert!(r.warnings.contains(&ConvertWarning::DatetimeToString));
    }

    #[test]
    fn radix_int_normalized_and_warned() {
        let r = convert_str("n = 0xFF\n", DocFormat::Toml, DocFormat::Json);
        assert_eq!(r.text, "{\n  \"n\": 255\n}\n");
        assert!(r.warnings.contains(&ConvertWarning::NonDecimalInt));
    }

    #[test]
    fn yaml_opaque_aborts() {
        let err = convert(
            &load("a: &anchor 1\nb: *anchor\n", DocFormat::Yaml),
            DocFormat::Json,
        )
        .unwrap_err();
        assert!(err.0.contains("unsupported YAML"));
    }

    #[test]
    fn lenient_lowering_skips_opaque_where_strict_aborts() {
        // `convert()` keeps aborting (writing a file must never drop data
        // silently), while the validation-only lowering skips just the opaque
        // entry and keeps the rest of the document.
        let doc = load("a: &anchor 1\nb: 2\n", DocFormat::Yaml);
        assert!(doc.to_value().is_err(), "strict lowering still aborts");
        let (value, _w) =
            tree_to_value_lenient(&doc.project(), DocFormat::Yaml, &doc.serialize()).unwrap();
        let Value::Map(items) = &value else {
            panic!("root is a map: {value:?}")
        };
        let keys: Vec<Option<&str>> = items
            .iter()
            .filter_map(|i| match i {
                Item::Node { key, .. } => Some(key.as_deref()),
                Item::Comment(_) => None,
            })
            .collect();
        assert_eq!(keys, vec![Some("b")], "only the anchored entry is dropped");
    }

    #[test]
    fn json_to_yaml_array_of_objects() {
        let r = convert_str(
            "{ \"xs\": [ { \"a\": 1, \"b\": 2 } ] }\n",
            DocFormat::Json,
            DocFormat::Yaml,
        );
        assert_eq!(r.text, "xs:\n  - a: 1\n    b: 2\n");
    }

    #[test]
    fn roundtrip_value_equality_json_yaml() {
        // JSON → YAML → JSON preserves the decoded Value tree.
        let src = "{ \"a\": 1, \"b\": [true, \"hi\"], \"c\": { \"d\": 2.5 } }\n";
        let (v0, _) = load(src, DocFormat::Json).to_value().unwrap();
        let yaml = convert_str(src, DocFormat::Json, DocFormat::Yaml).text;
        let (v1, _) = load(&yaml, DocFormat::Yaml).to_value().unwrap();
        assert_eq!(v0, v1);
    }

    #[test]
    fn yaml_string_that_looks_numeric_is_quoted() {
        let r = convert_str("{ \"v\": \"123\" }\n", DocFormat::Json, DocFormat::Yaml);
        assert_eq!(r.text, "v: \"123\"\n");
    }
}
