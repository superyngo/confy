//! Phase 2/3 of the CST migration: a single `walk` over the flat `taplo` rowan
//! tree that produces both the hierarchical [`NodeTree`] (for display) and a
//! `path → syntax-element` index (for mutation resolution in `cst_edit`). Building
//! both in one traversal keeps the projection and the resolver from diverging.
//!
//! taplo's `ROOT` is a *flat, line-oriented* sequence of `COMMENT` / `NEWLINE` /
//! `ENTRY` / `TABLE_HEADER` / `TABLE_ARRAY_HEADER`. This module reconstructs the
//! nesting (tables, dotted headers, array-of-tables). Standalone comments are real
//! positioned tokens → ordered nodes addressed by `Seg::Index` (their child-vector
//! slot); consecutive `#` lines merge into one Comment node (a blank line splits).
//! A trailing end-of-line comment lives inside the entry's `VALUE` and projects as
//! `trailing_comment`, never a standalone node.

use crate::model::node::{Format, KeySign, Node, NodeKind, NodeTree, ScalarType, Seg};
use taplo::rowan::NodeOrToken;
use taplo::syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

/// The syntax element a projected node was built from, for mutation resolution.
#[derive(Clone)]
pub(crate) enum Target {
    /// An `ENTRY` node (leaf / array / inline-table / dotted leaf, and inline-table
    /// members).
    Entry(SyntaxNode),
    /// A `TABLE_HEADER` node (`[table]`).
    Header(SyntaxNode),
    /// A `TABLE_ARRAY_HEADER` node — one `[[x]]` entry.
    AotEntry(SyntaxNode),
    /// The synthetic array-of-tables group node (no single source element).
    AotGroup,
    /// The inner `VALUE` node of an array element.
    ArrayElement(SyntaxNode),
    /// The first `COMMENT` token of a (possibly multi-line) comment block.
    Comment(SyntaxToken),
}

pub(crate) type CstIndex = Vec<(Vec<Seg>, Target)>;

/// Convert a rowan `TextRange` (UTF-8 byte offsets, half-open) to a `Range<usize>`.
fn to_range(r: rowan::TextRange) -> std::ops::Range<usize> {
    let start: usize = r.start().into();
    let end: usize = r.end().into();
    start..end
}

pub fn project(syntax: &SyntaxNode, filename: &str) -> NodeTree {
    walk(syntax, filename).0
}

/// The shared traversal: build the `NodeTree` and the resolver index together.
pub(crate) fn walk(syntax: &SyntaxNode, filename: &str) -> (NodeTree, CstIndex) {
    let mut root = Node {
        key: filename.to_string(),
        path: Vec::new(),
        kind: NodeKind::Root,
        children: Vec::new(),
        value: None,
        format: Format::Plain,
        key_sign: KeySign::None,
        key_literal: None,
        trailing_comment: None,
        read_only: false,
        text_range: to_range(syntax.text_range()),
        key_text_range: None,
    };
    let mut idx: CstIndex = Vec::new();

    // Pending standalone-comment blocks not yet attached to a scope, each paired
    // with its first `COMMENT` token (for the index). `lines` is the block currently
    // accumulating; a blank line moves it into `blocks`. The destination scope is
    // decided by the next real item (entry / header / EOD).
    let mut blocks: Vec<(String, SyntaxToken)> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut first_tok: Option<SyntaxToken> = None;
    let mut current: Vec<Seg> = Vec::new();
    // Whether `current`'s node was freshly created by the header that opened
    // the current section. Only then do its directly-owned entries widen its
    // `text_range.end` (own header line + own entries — a section re-opening
    // an existing node, e.g. a super-table defined after its sub-tables or a
    // dotted-table redefinition, keeps that node's ADR 0006 anchor instead).
    let mut fresh_section = false;

    macro_rules! finalize_blocks {
        () => {{
            if !lines.is_empty() {
                blocks.push((lines.join("\n"), first_tok.take().expect("token for block")));
                lines.clear();
            }
            std::mem::take(&mut blocks)
        }};
    }

    // The block currently accumulating (`lines`) is *adjacent* to the next item —
    // no blank line separates them. At a header that means a leading comment for
    // the new section; the already-finalized `blocks` (each followed by a blank
    // line) instead trail the preceding scope.
    macro_rules! take_adjacent {
        () => {{
            if lines.is_empty() {
                Vec::new()
            } else {
                let block = vec![(lines.join("\n"), first_tok.take().expect("token for block"))];
                lines.clear();
                block
            }
        }};
    }

    for child in syntax.children_with_tokens() {
        match child {
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::COMMENT => {
                    if lines.is_empty() {
                        first_tok = Some(t.clone());
                    }
                    lines.push(t.text().trim().to_string());
                }
                SyntaxKind::NEWLINE if t.text().matches('\n').count() >= 2 && !lines.is_empty() => {
                    blocks.push((lines.join("\n"), first_tok.take().expect("token")));
                    lines.clear();
                }
                _ => {}
            },
            NodeOrToken::Node(n) => match n.kind() {
                SyntaxKind::ENTRY => {
                    let pending = finalize_blocks!();
                    flush_comments(&mut root, &current, pending, &mut idx, fresh_section);
                    project_entry_into(&mut root, &current, &n, &mut idx, fresh_section);
                }
                SyntaxKind::TABLE_HEADER => {
                    let path = resolve_header_path(&root, header_path(&n));
                    let signs = align(header_key_signs(&n), &path, KeySign::None);
                    let literals = align(header_key_literals(&n), &path, String::new());
                    let key_ranges = align(header_key_ranges(&n), &path, 0..0);
                    let parent = path[..path.len().saturating_sub(1)].to_vec();
                    // Blocks separated from this header by a blank line trail the
                    // PRECEDING scope (`current`); a block hugging the header (no
                    // blank) is its leading comment, attached to the header's parent.
                    let separated = std::mem::take(&mut blocks);
                    let adjacent = take_adjacent!();
                    ensure_table_path(&mut root, &parent, &signs, &literals, &key_ranges, &n);
                    flush_comments(&mut root, &current, separated, &mut idx, fresh_section);
                    flush_comments(&mut root, &parent, adjacent, &mut idx, false);
                    fresh_section =
                        ensure_table_path(&mut root, &path, &signs, &literals, &key_ranges, &n);
                    // A `[section]  # c` header carries its EOL comment as the
                    // table node's trailing comment (editable via SetTrailingComment).
                    if let Some(tc) = entry_trailing_comment(&n) {
                        if let Some(node) = node_at_mut(&mut root, &path) {
                            node.trailing_comment = Some(tc);
                        }
                    }
                    idx.push((path.clone(), Target::Header(n.clone())));
                    current = path;
                }
                SyntaxKind::TABLE_ARRAY_HEADER => {
                    let path = resolve_header_path(&root, header_path(&n));
                    let signs = align(header_key_signs(&n), &path, KeySign::None);
                    let literals = align(header_key_literals(&n), &path, String::new());
                    let key_ranges = align(header_key_ranges(&n), &path, 0..0);
                    let parent = path[..path.len().saturating_sub(1)].to_vec();
                    let aot_key = match path.last() {
                        Some(Seg::Key(k)) => k.clone(),
                        _ => continue,
                    };
                    // Same blank-line rule as TABLE_HEADER: blank-separated blocks
                    // trail the preceding scope; an adjacent block leads the new
                    // AoT entry (its group when the group already exists, else the
                    // group's parent).
                    let separated = std::mem::take(&mut blocks);
                    let adjacent = take_adjacent!();
                    ensure_table_path(&mut root, &parent, &signs, &literals, &key_ranges, &n);
                    let exists = node_at(&root, &path).is_some();
                    flush_comments(&mut root, &current, separated, &mut idx, fresh_section);
                    if exists {
                        flush_comments(&mut root, &path, adjacent, &mut idx, false);
                    } else {
                        flush_comments(&mut root, &parent, adjacent, &mut idx, false);
                        let aot = Node {
                            key: aot_key,
                            path: path.clone(),
                            kind: NodeKind::ArrayOfTables,
                            children: Vec::new(),
                            value: None,
                            format: Format::Plain,
                            key_sign: signs.last().copied().unwrap_or(KeySign::None),
                            key_literal: literals.last().cloned(),
                            trailing_comment: None,
                            read_only: false,
                            // Synthetic group (like a Dotted table): per ADR 0006 it
                            // anchors at the entry that created it — this header.
                            text_range: to_range(n.text_range()),
                            key_text_range: key_ranges.last().cloned(),
                        };
                        append_child(&mut root, &parent, aot);
                        idx.push((path.clone(), Target::AotGroup));
                    }
                    let aot = node_at_mut(&mut root, &path).expect("aot just ensured");
                    let ordinal = aot
                        .children
                        .iter()
                        .filter(|c| !matches!(c.kind, NodeKind::Comment(_)))
                        .count();
                    let mut entry_path = path.clone();
                    entry_path.push(Seg::Index(aot.children.len()));
                    aot.children.push(Node {
                        key: format!("[{ordinal}]"),
                        path: entry_path.clone(),
                        kind: NodeKind::Table,
                        children: Vec::new(),
                        value: None,
                        format: Format::Plain,
                        key_sign: KeySign::None,
                        key_literal: None,
                        // A `[[b]]  # c` header's EOL comment rides on the AoT entry.
                        trailing_comment: entry_trailing_comment(&n),
                        read_only: false,
                        text_range: to_range(n.text_range()),
                        key_text_range: None,
                    });
                    idx.push((entry_path.clone(), Target::AotEntry(n.clone())));
                    current = entry_path;
                    // Every `[[b]]` header creates a brand-new entry node, so
                    // the entries that follow it always widen it.
                    fresh_section = true;
                }
                _ => {}
            },
        }
    }
    let pending = finalize_blocks!();
    flush_comments(&mut root, &current, pending, &mut idx, fresh_section);

    (NodeTree { root }, idx)
}

fn flush_comments(
    root: &mut Node,
    scope: &[Seg],
    blocks: Vec<(String, SyntaxToken)>,
    idx: &mut CstIndex,
    widen: bool,
) {
    if blocks.is_empty() {
        return;
    }
    let container = node_at_mut(root, scope).expect("scope must exist");
    for (text, tok) in blocks {
        let end = to_range(tok.text_range()).end;
        let i = container.children.len();
        let mut path = scope.to_vec();
        path.push(Seg::Index(i));
        container.children.push(Node {
            key: text.clone(),
            path: path.clone(),
            kind: NodeKind::Comment(text.clone()),
            children: Vec::new(),
            value: Some(text),
            format: Format::Plain,
            key_sign: KeySign::None,
            key_literal: None,
            trailing_comment: None,
            read_only: false,
            // A merged block anchors at its first line (never an envelope).
            text_range: to_range(tok.text_range()),
            key_text_range: None,
        });
        // A block trailing its own section (blank-separated before the next
        // header, or at end of document) is one of that section's directly-
        // owned entries and extends it; a block leading a new header never
        // extends the scope it was parked on.
        if widen {
            widen_end(container, end);
        }
        idx.push((path, Target::Comment(tok)));
    }
}

fn append_child(root: &mut Node, scope: &[Seg], node: Node) {
    node_at_mut(root, scope)
        .expect("scope must exist")
        .children
        .push(node);
}

/// Widen `node.text_range.end` to cover a directly-owned entry appended under
/// it — a section's range is its own header line plus the entries that
/// directly follow it before the next header, never an envelope over a
/// scattered descendant (ADR 0006). The start never moves.
fn widen_end(node: &mut Node, end: usize) {
    if end > node.text_range.end {
        node.text_range.end = end;
    }
}

/// Descend to `path`. Two properties of the projection make this cheap, and
/// both matter: at 1600 sections the naive form was ~60% of `project()`.
///
/// 1. Every child's path is its parent's path plus exactly one segment (a
///    projection invariant), so only the **last** segment can differ — the
///    leading `i` segments were already matched by the parent. Comparing the
///    full `path[..=i]` prefix re-walked them on every child visited.
/// 2. The walk fills the tree in source order, so the scope being descended
///    into is almost always the most recently appended child. Scanning from
///    the back makes the common case O(1) instead of O(children). Sibling
///    paths are unique, so the direction cannot change *which* node is found.
fn child_at(cur: &Node, seg: &Seg, depth: usize) -> Option<usize> {
    cur.children
        .iter()
        .rposition(|c| c.path.len() == depth + 1 && &c.path[depth] == seg)
}

fn node_at<'a>(root: &'a Node, path: &[Seg]) -> Option<&'a Node> {
    let mut cur = root;
    for (i, seg) in path.iter().enumerate() {
        let at = child_at(cur, seg, i)?;
        cur = &cur.children[at];
    }
    Some(cur)
}

fn node_at_mut<'a>(root: &'a mut Node, path: &[Seg]) -> Option<&'a mut Node> {
    let mut cur = root;
    for (i, seg) in path.iter().enumerate() {
        let at = child_at(cur, seg, i)?;
        cur = &mut cur.children[at];
    }
    Some(cur)
}

/// Ensure the chain of `Table` nodes named by `path` exists (creating implicit
/// intermediate tables for a dotted header like `[x.a]`). `signs` is the
/// per-segment `KeySign` of the header's KEY, aligned with `path`, and
/// `key_ranges` the per-segment key byte ranges (same alignment). Per ADR 0006
/// every synthetic table anchors at `source` — the single header node that
/// created it, never an envelope. No-op for the empty path. Returns whether
/// the **final** segment's node was freshly created here — a header that
/// re-opens an existing table (a dotted-table redefinition, or a super-table
/// defined after its sub-tables) must keep that node's ADR 0006 anchor, so its
/// later entries do not widen it.
fn ensure_table_path(
    root: &mut Node,
    path: &[Seg],
    signs: &[KeySign],
    literals: &[String],
    key_ranges: &[std::ops::Range<usize>],
    source: &SyntaxNode,
) -> bool {
    let mut fresh = false;
    for i in 0..path.len() {
        if node_at(root, &path[..=i]).is_some() {
            continue;
        }
        let key = match &path[i] {
            Seg::Key(k) => k.clone(),
            Seg::Index(_) => return fresh,
        };
        let node = Node {
            key,
            path: path[..=i].to_vec(),
            kind: NodeKind::Table,
            children: Vec::new(),
            value: None,
            format: Format::Scope,
            key_sign: signs.get(i).copied().unwrap_or(KeySign::None),
            key_literal: literals.get(i).cloned(),
            trailing_comment: None,
            read_only: false,
            text_range: to_range(source.text_range()),
            key_text_range: key_ranges.get(i).cloned(),
        };
        append_child(root, &path[..i], node);
        fresh = i == path.len() - 1;
    }
    fresh
}

/// Where a header named `keys` puts its section: a key that names an array of
/// tables stands for the array's latest entry, so `[fruit.physical]` belongs to
/// the `[[fruit]]` above it.
fn resolve_header_path(root: &Node, keys: Vec<Seg>) -> Vec<Seg> {
    let mut path: Vec<Seg> = Vec::with_capacity(keys.len());
    let last = keys.len().saturating_sub(1);
    for (i, key) in keys.into_iter().enumerate() {
        path.push(key);
        let latest = node_at(root, &path)
            .filter(|n| i < last && matches!(n.kind, NodeKind::ArrayOfTables))
            .and_then(|group| {
                let is_entry = |c: &Node| !matches!(c.kind, NodeKind::Comment(_));
                group.children.iter().rposition(is_entry)
            });
        path.extend(latest.map(Seg::Index));
    }
    path
}

/// `per_key` (one item per key of a header) lined up with `path`, which also has
/// the array indexes; those get `filler`.
fn align<T: Clone>(per_key: Vec<T>, path: &[Seg], filler: T) -> Vec<T> {
    let mut items = per_key.into_iter();
    path.iter()
        .filter_map(|seg| match seg {
            Seg::Key(_) => items.next(),
            Seg::Index(_) => Some(filler.clone()),
        })
        .collect()
}

/// The absolute key path named by a `TABLE_HEADER` / `TABLE_ARRAY_HEADER`'s `KEY`.
/// As written: it does not say which entry of an array of tables it is in, so it
/// is not the path of the node (that is in the index).
pub(crate) fn header_path(header: &SyntaxNode) -> Vec<Seg> {
    header
        .children()
        .find(|c| c.kind() == SyntaxKind::KEY)
        .map(|k| key_segments(&k))
        .unwrap_or_default()
}

/// Per-segment `KeySign` of a `KEY` node, aligned with `key_segments`. taplo
/// lexes a quoted key as an `IDENT` whose text keeps the quotes, so the sign
/// comes from the text, not the token kind.
fn key_signs(key: &SyntaxNode) -> Vec<KeySign> {
    key.children_with_tokens()
        .filter_map(|c| match c {
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::IDENT | SyntaxKind::IDENT_WITH_GLOB => {
                    Some(if t.text().starts_with(['"', '\'']) {
                        KeySign::Quoted
                    } else {
                        KeySign::Bare
                    })
                }
                SyntaxKind::STRING | SyntaxKind::STRING_LITERAL => Some(KeySign::Quoted),
                _ => None,
            },
            NodeOrToken::Node(_) => None,
        })
        .collect()
}

/// Per-segment `KeySign`s of a header's `KEY` (empty if the header has none).
fn header_key_signs(header: &SyntaxNode) -> Vec<KeySign> {
    header
        .children()
        .find(|c| c.kind() == SyntaxKind::KEY)
        .map(|k| key_signs(&k))
        .unwrap_or_default()
}

/// Per-segment byte range of a `KEY` node's tokens, aligned with `key_segments`
/// / `key_signs` — the `a` / `b` / `c` of `a.b.c`.
fn key_segment_ranges(key: &SyntaxNode) -> Vec<std::ops::Range<usize>> {
    key.children_with_tokens()
        .filter_map(|c| match c {
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::IDENT
                | SyntaxKind::IDENT_WITH_GLOB
                | SyntaxKind::STRING
                | SyntaxKind::STRING_LITERAL => Some(to_range(t.text_range())),
                _ => None,
            },
            NodeOrToken::Node(_) => None,
        })
        .collect()
}

/// Per-segment key byte ranges of a header's `KEY` (empty if the header has
/// none).
fn header_key_ranges(header: &SyntaxNode) -> Vec<std::ops::Range<usize>> {
    header
        .children()
        .find(|c| c.kind() == SyntaxKind::KEY)
        .map(|k| key_segment_ranges(&k))
        .unwrap_or_default()
}

/// `KeySign` of an entry's own key: a dotted key (`a.b.c = 1`) collapses into
/// one `Dotted` node; a single segment is `Bare` or `Quoted` by its token kind.
fn key_sign_of(key: &SyntaxNode) -> KeySign {
    let signs = key_signs(key);
    match signs.as_slice() {
        [] => KeySign::None,
        [one] => *one,
        _ => KeySign::Dotted,
    }
}

/// The `Seg::Key` segments of a `KEY` node — the **decoded** key text (quotes
/// stripped, basic-string escapes resolved), so a path segment is the key's
/// semantic identity and never its source spelling. Use `key_literals` for the
/// spelling.
///
/// taplo lexes a quoted key as an `IDENT` whose text *keeps* the quotes, so the
/// `IDENT` arm must decode too — reading it raw is what used to leak `"a b"`
/// (quotes included) into `Seg::Key`, corrupting schema lookups and conversion.
pub(crate) fn key_segments(key: &SyntaxNode) -> Vec<Seg> {
    key.children_with_tokens()
        .filter_map(|c| match c {
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::IDENT
                | SyntaxKind::IDENT_WITH_GLOB
                | SyntaxKind::STRING
                | SyntaxKind::STRING_LITERAL => Some(Seg::Key(unquote(t.text()))),
                _ => None,
            },
            NodeOrToken::Node(_) => None,
        })
        .collect()
}

/// Decode a key's **source text** — as typed into the rename buffer — into its
/// decoded segments. Runs the real lexer and the same `key_segments` projection
/// reads, so a rename's re-anchored path can never disagree with the path
/// projection is about to produce. Empty when `new_key` doesn't parse as a key
/// (the caller's `Mutation::Rename` rejects it on the same grounds).
pub(crate) fn decode_key_source(new_key: &str) -> Vec<String> {
    let Ok(key) = crate::model::cst_edit::keys::typed_key(new_key) else {
        return Vec::new();
    };
    crate::model::toml_parse::parse(&format!("{key} = 0\n"))
        .into_syntax()
        .descendants()
        .find(|n| n.kind() == SyntaxKind::KEY)
        .map(|k| {
            key_segments(&k)
                .into_iter()
                .filter_map(|s| match s {
                    Seg::Key(k) => Some(k),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Per-segment **source spelling** of a `KEY` node's tokens — quote characters
/// and escape sequences exactly as authored — aligned with `key_segments` /
/// `key_signs` / `key_segment_ranges`. Feeds `Node.key_literal`.
fn key_literals(key: &SyntaxNode) -> Vec<String> {
    key.children_with_tokens()
        .filter_map(|c| match c {
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::IDENT
                | SyntaxKind::IDENT_WITH_GLOB
                | SyntaxKind::STRING
                | SyntaxKind::STRING_LITERAL => Some(t.text().trim().to_string()),
                _ => None,
            },
            NodeOrToken::Node(_) => None,
        })
        .collect()
}

/// Per-segment key spellings of a header's `KEY` (empty if the header has none).
fn header_key_literals(header: &SyntaxNode) -> Vec<String> {
    header
        .children()
        .find(|c| c.kind() == SyntaxKind::KEY)
        .map(|k| key_literals(&k))
        .unwrap_or_default()
}

/// The dotted display join of a `KEY` (e.g. `a.b.c`).
fn key_display(key: &SyntaxNode) -> String {
    key_segments(key)
        .iter()
        .map(|s| match s {
            Seg::Key(k) => k.clone(),
            Seg::Index(_) => String::new(),
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// Decode a key token's source text: drop matching surrounding quotes and, for a
/// basic (`"…"`) string, resolve its escape sequences. A malformed escape falls
/// back to the quote-stripped text rather than failing — projection must never
/// reject a document the parser accepted.
pub(crate) fn unquote(s: &str) -> String {
    let t = s.trim();
    let b = t.as_bytes();
    if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
        let inner = &t[1..t.len() - 1];
        if b[0] == b'"' {
            return crate::model::cst_edit::escape::unescape_basic(inner, false)
                .unwrap_or_else(|_| inner.to_string());
        }
        inner.to_string()
    } else {
        t.to_string()
    }
}

/// An EOL comment that taplo attaches **directly to the ENTRY** (a sibling of the
/// VALUE) rather than inside the VALUE. That is where an inline table's / array's
/// trailing comment lives (`x = { a = 1 }  # note`) — a scalar's sits inside its
/// VALUE and is picked up by `project_value_node`, so this is only consulted as a
/// fallback when the value node didn't already carry one.
fn entry_trailing_comment(entry: &SyntaxNode) -> Option<String> {
    entry
        .children_with_tokens()
        .find_map(|c| match c {
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMENT => {
                Some(t.text().trim().to_string())
            }
            _ => None,
        })
        .filter(|s| s.starts_with('#'))
}

fn project_entry(entry: &SyntaxNode, scope: &[Seg], idx: &mut CstIndex) -> Node {
    let key_node = entry.children().find(|c| c.kind() == SyntaxKind::KEY);
    let (display, segs, sign) = match &key_node {
        Some(k) => (key_display(k), key_segments(k), key_sign_of(k)),
        None => (String::new(), Vec::new(), KeySign::None),
    };
    // A single-segment key's spelling; a dotted key has no single literal (its
    // `key` is the joined display form), matching `key_range` below.
    let key_literal = key_node
        .as_ref()
        .and_then(|k| match key_literals(k).as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        });
    // The entry node spans its whole `key = value` (not just the VALUE); the key
    // range is the sole key segment's token (`project_entry` only ever sees
    // single-segment keys — dotted ones go through `project_entry_into`).
    let entry_range = to_range(entry.text_range());
    let key_range = key_node
        .as_ref()
        .and_then(|k| match key_segment_ranges(k).as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        });
    let mut path = scope.to_vec();
    path.extend(segs);
    idx.push((path.clone(), Target::Entry(entry.clone())));
    let value = entry.children().find(|c| c.kind() == SyntaxKind::VALUE);
    let mut node = match value {
        Some(v) => {
            let mut n = project_value_node(&v, &display, path, idx);
            n.text_range = entry_range;
            n.key_text_range = key_range;
            n
        }
        None => leaf(
            &display,
            NodeKind::Scalar(ScalarType::String),
            path,
            None,
            None,
            entry_range,
            key_range,
        ),
    };
    node.key_sign = sign;
    node.key_literal = key_literal;
    // An inline table / array attaches its EOL comment to the ENTRY, not the VALUE,
    // so pick it up here as a fallback (a scalar already has it from its VALUE).
    if node.trailing_comment.is_none() {
        node.trailing_comment = entry_trailing_comment(entry);
    }
    node
}

/// Project a top-level / scope-level `ENTRY` into `root`, decomposing a
/// multi-segment dotted key (`a.b.c = 1`) into a chain of synthetic `Dotted`
/// `Table` nodes with the value as the leaf — so dotted keys nest like real
/// tables and offer an insertion target. A single-segment key behaves exactly as
/// before (one leaf appended under `scope`). The leaf keeps the **full** path for
/// `Target::Entry`, so mutation addressing is unchanged; the synthetic
/// intermediates carry no index target (like an implicit header table). Inline
/// table members keep using `project_entry` (their dotted keys are not split).
/// When `widen_scope` is set (the scope's node was freshly created by the
/// header that opened the current section), a directly-owned entry — single-
/// or dotted-key alike — widens the scope's `text_range.end`. The synthetic
/// `Dotted` chain node created for a multi-segment key stays anchor-only
/// (ADR 0006); only the enclosing `scope` is widened here.
fn project_entry_into(
    root: &mut Node,
    scope: &[Seg],
    entry: &SyntaxNode,
    idx: &mut CstIndex,
    widen_scope: bool,
) {
    let key_node = entry.children().find(|c| c.kind() == SyntaxKind::KEY);
    let segs = key_node.as_ref().map(key_segments).unwrap_or_default();
    let seg_ranges = key_node
        .as_ref()
        .map(key_segment_ranges)
        .unwrap_or_default();
    let seg_literals = key_node.as_ref().map(key_literals).unwrap_or_default();

    // Single (or zero) segment: unchanged — one node directly under `scope`.
    if segs.len() <= 1 {
        let node = project_entry(entry, scope, idx);
        let end = node.text_range.end;
        append_child(root, scope, node);
        if widen_scope {
            if let Some(container) = node_at_mut(root, scope) {
                widen_end(container, end);
            }
        }
        return;
    }
    let mut full = scope.to_vec();
    full.extend(segs.iter().cloned());
    idx.push((full.clone(), Target::Entry(entry.clone())));

    let leaf_key = match segs.last() {
        Some(Seg::Key(k)) => k.clone(),
        _ => String::new(),
    };
    // The dotted leaf spans the whole entry and keys on its LAST segment; the
    // synthetic chain segments (below / `ensure_dotted_chain`) each key on
    // their own segment.
    let entry_range = to_range(entry.text_range());
    let entry_end = entry_range.end;
    let leaf_key_range = seg_ranges.last().cloned();
    let leaf_key_literal = seg_literals.last().cloned();
    let value = entry.children().find(|c| c.kind() == SyntaxKind::VALUE);
    let mut node = match value {
        Some(v) => {
            let mut n = project_value_node(&v, &leaf_key, full.clone(), idx);
            n.text_range = entry_range;
            n.key_text_range = leaf_key_range;
            n
        }
        None => leaf(
            &leaf_key,
            NodeKind::Scalar(ScalarType::String),
            full.clone(),
            None,
            None,
            entry_range,
            leaf_key_range,
        ),
    };
    node.key_sign = KeySign::Dotted;
    node.key_literal = leaf_key_literal;
    if node.trailing_comment.is_none() {
        node.trailing_comment = entry_trailing_comment(entry);
    }

    ensure_dotted_chain(root, scope.len(), &full, entry, &seg_ranges, &seg_literals);
    append_child(root, &full[..full.len() - 1], node);
    if widen_scope {
        if let Some(container) = node_at_mut(root, scope) {
            widen_end(container, entry_end);
        }
    }

    // A `[T/D]` table projects at the position of its **first** definition in the
    // scope (where a consolidating block-rewrite will place it) — the chain node
    // stays where `ensure_dotted_chain` first created it.
}

/// Ensure the synthetic `Dotted` `Table` chain for a dotted-key entry exists under
/// an already-projected scope. `full` is the entry's absolute path, `scope_len`
/// the count of leading segments the enclosing scope already provides (never
/// recreated). Creates every segment from `scope_len` up to but **excluding** the
/// last (the leaf, appended by the caller). Every synthetic node reads
/// `KeySign::Dotted` — the whole decomposed chain signals its dotted-key origin.
/// Per ADR 0006 each synthetic table anchors at its FIRST member's entry
/// (`source` — the only definition seen at creation time, never an envelope);
/// `key_ranges` holds the entry's own key-segment ranges, aligned with
/// `full[scope_len..]`.
fn ensure_dotted_chain(
    root: &mut Node,
    scope_len: usize,
    full: &[Seg],
    source: &SyntaxNode,
    key_ranges: &[std::ops::Range<usize>],
    key_literals: &[String],
) {
    for i in scope_len..full.len().saturating_sub(1) {
        if node_at(root, &full[..=i]).is_some() {
            continue;
        }
        let key = match &full[i] {
            Seg::Key(k) => k.clone(),
            Seg::Index(_) => return,
        };
        let node = Node {
            key,
            path: full[..=i].to_vec(),
            kind: NodeKind::Table,
            children: Vec::new(),
            value: None,
            format: Format::Dotted,
            key_sign: KeySign::Dotted,
            key_literal: key_literals.get(i - scope_len).cloned(),
            trailing_comment: None,
            read_only: false,
            text_range: to_range(source.text_range()),
            key_text_range: key_ranges.get(i - scope_len).cloned(),
        };
        append_child(root, &full[..i], node);
    }
}

/// Project a `VALUE` node — a scalar token, an `ARRAY`, or an `INLINE_TABLE`.
fn project_value_node(value: &SyntaxNode, key: &str, path: Vec<Seg>, idx: &mut CstIndex) -> Node {
    let trailing = value
        .children_with_tokens()
        .find_map(|c| match c {
            NodeOrToken::Token(t) if t.kind() == SyntaxKind::COMMENT => {
                Some(t.text().trim().to_string())
            }
            _ => None,
        })
        .filter(|s| s.starts_with('#'));

    for c in value.children_with_tokens() {
        match c {
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::ARRAY => {
                return project_array(&n, key, path, idx);
            }
            NodeOrToken::Node(n) if n.kind() == SyntaxKind::INLINE_TABLE => {
                return project_inline(&n, key, path, idx);
            }
            NodeOrToken::Token(t) => {
                if let Some((st, fmt)) = scalar_kind(t.kind()) {
                    // `inf`/`nan` are FLOAT tokens; only the text tells them apart.
                    let fmt = if st == ScalarType::Float {
                        match t.text().trim_start_matches(['+', '-']) {
                            "inf" => Format::Inf,
                            "nan" => Format::Nan,
                            _ => fmt,
                        }
                    } else {
                        fmt
                    };
                    return leaf(
                        key,
                        NodeKind::Scalar(st),
                        path,
                        Some(t.text().to_string()),
                        trailing,
                        to_range(t.text_range()),
                        None,
                    )
                    .with_format(fmt);
                }
            }
            _ => {}
        }
    }
    leaf(
        key,
        NodeKind::Scalar(ScalarType::String),
        path,
        None,
        trailing,
        to_range(value.text_range()),
        None,
    )
}

fn project_array(arr: &SyntaxNode, key: &str, path: Vec<Seg>, idx: &mut CstIndex) -> Node {
    let mut n = branch(
        key,
        NodeKind::Array,
        path.clone(),
        to_range(arr.text_range()),
        None,
    );
    // A single-line array carries its one-line repr as `value` so the VALUE column
    // shows it and it is inline-editable; a multiline array leaves `value` None.
    // The same distinction is the array's Format facet.
    let repr = arr.to_string();
    if !repr.contains('\n') {
        n.value = Some(repr);
        n.format = Format::Inline;
    } else {
        n.format = Format::Multiline;
    }
    // Array children — elements and *standalone* interior comments — share one
    // `Seg::Index` slot sequence (like a table's children). A COMMENT on the same
    // line as the preceding element (no NEWLINE since it) is that element's trailing
    // comment; a COMMENT after a NEWLINE is a standalone Comment node.
    let mut k = 0usize;
    let mut newline_since_value = true; // a comment before any element is standalone
                                        // Consecutive standalone `#` lines (one NEWLINE apart, no blank line, no
                                        // element between) merge into ONE multi-line Comment node — mirroring the
                                        // table/root-level projection. `merge_into` is the child index of the last
                                        // standalone comment still eligible to absorb the next line; a blank line
                                        // (2+ NEWLINEs) or any element clears it.
                                        // `nl_since` counts `\n` characters since the last content token (taplo lexes
                                        // a blank line as one NEWLINE token holding `\n\n`, so count chars, not tokens).
    let mut nl_since = 0usize;
    let mut merge_into: Option<usize> = None;
    for c in arr.children_with_tokens() {
        match c {
            NodeOrToken::Node(node) if node.kind() == SyntaxKind::VALUE => {
                let mut p = path.clone();
                p.push(Seg::Index(k));
                idx.push((p.clone(), Target::ArrayElement(node.clone())));
                n.children
                    .push(project_value_node(&node, &format!("[{k}]"), p, idx));
                k += 1;
                newline_since_value = false;
                nl_since = 0;
                merge_into = None;
            }
            NodeOrToken::Token(t) => match t.kind() {
                SyntaxKind::NEWLINE => {
                    newline_since_value = true;
                    nl_since += t.text().matches('\n').count();
                    // A blank line (2+ newlines) breaks a comment group.
                    if nl_since >= 2 {
                        merge_into = None;
                    }
                }
                SyntaxKind::COMMENT => {
                    let text = t.text().trim().to_string();
                    let attached = if newline_since_value {
                        false
                    } else if let Some(last) = n.children.last_mut() {
                        // Trailing comment of the element on this line.
                        last.trailing_comment = Some(text.clone());
                        true
                    } else {
                        false
                    };
                    if !attached {
                        if let Some(mi) = merge_into.filter(|_| nl_since == 1) {
                            // Merge into the preceding standalone comment node.
                            let node = &mut n.children[mi];
                            let merged =
                                format!("{}\n{}", node.value.as_deref().unwrap_or(""), text);
                            node.key = merged.clone();
                            node.kind = NodeKind::Comment(merged.clone());
                            node.value = Some(merged);
                        } else {
                            let mut p = path.clone();
                            p.push(Seg::Index(k));
                            idx.push((p.clone(), Target::Comment(t.clone())));
                            n.children.push(Node {
                                key: text.clone(),
                                path: p,
                                kind: NodeKind::Comment(text.clone()),
                                children: Vec::new(),
                                value: Some(text),
                                format: Format::Plain,
                                key_sign: KeySign::None,
                                key_literal: None,
                                trailing_comment: None,
                                read_only: false,
                                // Anchors at this line (a merged group keeps its
                                // first line's range — never an envelope).
                                text_range: to_range(t.text_range()),
                                key_text_range: None,
                            });
                            merge_into = Some(n.children.len() - 1);
                            k += 1;
                        }
                    }
                    nl_since = 0;
                }
                _ => {}
            },
            _ => {}
        }
    }
    n
}

fn project_inline(it: &SyntaxNode, key: &str, path: Vec<Seg>, idx: &mut CstIndex) -> Node {
    let mut n = branch(
        key,
        NodeKind::InlineTable,
        path.clone(),
        to_range(it.text_range()),
        None,
    );
    n.format = Format::Inline;
    // Inline tables are single-line; carry the one-line repr as `value` for display
    // and inline editing (guard on newline anyway, for safety).
    let repr = it.to_string();
    if !repr.contains('\n') {
        n.value = Some(repr);
    }
    for c in it.children() {
        if c.kind() != SyntaxKind::ENTRY {
            continue;
        }
        let key_node = c.children().find(|k| k.kind() == SyntaxKind::KEY);
        let segs = key_node.as_ref().map(key_segments).unwrap_or_default();
        if segs.len() <= 1 {
            n.children.push(project_entry(&c, &path, idx));
            continue;
        }
        // A multi-segment dotted key nests as a synthetic `[T/D]` chain, mirroring
        // `project_entry_into`: members sharing a prefix merge under one table, the
        // leaf keeps the full path for `Target::Entry`, the intermediates carry no
        // index target, and the whole chain reads `KeySign::Dotted`.
        let mut full = path.clone();
        full.extend(segs.iter().cloned());
        idx.push((full.clone(), Target::Entry(c.clone())));
        let leaf_key = match segs.last() {
            Some(Seg::Key(k)) => k.clone(),
            _ => String::new(),
        };
        // Same span policy as `project_entry_into`: the leaf spans the whole
        // (inline) entry and keys on its LAST segment.
        let seg_ranges = key_node
            .as_ref()
            .map(key_segment_ranges)
            .unwrap_or_default();
        let seg_literals = key_node.as_ref().map(key_literals).unwrap_or_default();
        let entry_range = to_range(c.text_range());
        let leaf_key_range = seg_ranges.last().cloned();
        let value = c.children().find(|v| v.kind() == SyntaxKind::VALUE);
        let mut node = match value {
            Some(v) => {
                let mut n = project_value_node(&v, &leaf_key, full.clone(), idx);
                n.text_range = entry_range;
                n.key_text_range = leaf_key_range;
                n
            }
            None => leaf(
                &leaf_key,
                NodeKind::Scalar(ScalarType::String),
                full.clone(),
                None,
                None,
                entry_range,
                leaf_key_range,
            ),
        };
        node.key_sign = KeySign::Dotted;
        node.key_literal = seg_literals.last().cloned();
        let mut cur = &mut n;
        for i in path.len()..full.len() - 1 {
            let sub = &full[..=i];
            let pos = match cur.children.iter().position(|ch| ch.path == sub) {
                Some(p) => p,
                None => {
                    let key = match &full[i] {
                        Seg::Key(k) => k.clone(),
                        Seg::Index(_) => unreachable!("key segments only"),
                    };
                    cur.children.push(Node {
                        key,
                        path: sub.to_vec(),
                        kind: NodeKind::Table,
                        children: Vec::new(),
                        value: None,
                        format: Format::Dotted,
                        key_sign: KeySign::Dotted,
                        key_literal: seg_literals.get(i - path.len()).cloned(),
                        trailing_comment: None,
                        read_only: false,
                        // ADR 0006: anchor at the first member's whole entry.
                        text_range: to_range(c.text_range()),
                        key_text_range: seg_ranges.get(i - path.len()).cloned(),
                    });
                    cur.children.len() - 1
                }
            };
            cur = &mut cur.children[pos];
        }
        cur.children.push(node);
    }
    n
}

/// Map a scalar token kind to (`ScalarType`, `Format`).
fn scalar_kind(k: SyntaxKind) -> Option<(ScalarType, Format)> {
    use ScalarType as S;
    use SyntaxKind as K;
    Some(match k {
        K::STRING => (S::String, Format::BasicString),
        K::MULTI_LINE_STRING => (S::String, Format::MultilineBasic),
        K::STRING_LITERAL => (S::String, Format::Literal),
        K::MULTI_LINE_STRING_LITERAL => (S::String, Format::MultilineLiteral),
        K::INTEGER => (S::Integer, Format::Decimal),
        K::INTEGER_HEX => (S::Integer, Format::Hex),
        K::INTEGER_OCT => (S::Integer, Format::Octal),
        K::INTEGER_BIN => (S::Integer, Format::Binary),
        K::FLOAT => (S::Float, Format::Plain),
        K::BOOL => (S::Bool, Format::Plain),
        K::DATE_TIME_OFFSET => (S::OffsetDatetime, Format::Plain),
        K::DATE_TIME_LOCAL => (S::LocalDatetime, Format::Plain),
        K::DATE => (S::LocalDate, Format::Plain),
        K::TIME => (S::LocalTime, Format::Plain),
        _ => return None,
    })
}

fn leaf(
    key: &str,
    kind: NodeKind,
    path: Vec<Seg>,
    value: Option<String>,
    trailing_comment: Option<String>,
    text_range: std::ops::Range<usize>,
    key_text_range: Option<std::ops::Range<usize>>,
) -> Node {
    Node {
        key: key.to_string(),
        path,
        kind,
        children: Vec::new(),
        value,
        format: Format::Plain,
        key_sign: KeySign::None,
        key_literal: None,
        trailing_comment,
        read_only: false,
        text_range,
        key_text_range,
    }
}

fn branch(
    key: &str,
    kind: NodeKind,
    path: Vec<Seg>,
    text_range: std::ops::Range<usize>,
    key_text_range: Option<std::ops::Range<usize>>,
) -> Node {
    Node {
        key: key.to_string(),
        path,
        kind,
        children: Vec::new(),
        value: None,
        format: Format::Plain,
        key_sign: KeySign::None,
        key_literal: None,
        trailing_comment: None,
        read_only: false,
        text_range,
        key_text_range,
    }
}

impl Node {
    fn with_format(mut self, f: Format) -> Self {
        self.format = f;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::document::ConfigDocument;

    fn cst_tree(src: &str) -> NodeTree {
        crate::model::cst_doc::CstDocument::from_str(src)
            .unwrap()
            .project()
    }

    #[test]
    fn array_interior_comments_project() {
        // #6a: standalone interior comments become Comment nodes (sharing the
        // element index slots); a same-line comment is the element's trailing.
        let t = cst_tree("arr = [\n  1,  # one\n  2,\n  # standalone\n  3,\n]\n");
        let arr = &t.root.children[0];
        assert_eq!(arr.kind, NodeKind::Array);
        assert_eq!(arr.children.len(), 4, "3 elements + 1 standalone comment");
        assert_eq!(
            arr.children[0].trailing_comment.as_deref(),
            Some("# one"),
            "same-line comment is the element's trailing"
        );
        assert!(
            matches!(arr.children[2].kind, NodeKind::Comment(_))
                && arr.children[2].key == "# standalone",
            "standalone comment is a node at slot [2]"
        );
        assert_eq!(
            arr.children[3].key, "[3]",
            "element after a comment keeps full-sequence index"
        );
    }

    #[test]
    fn array_consecutive_comments_merge() {
        // Adjacent standalone `#` lines inside a multiline array merge into ONE
        // multi-line Comment node; a blank line splits the group.
        let t = cst_tree("arr = [\n  # a\n  # b\n\n  # c\n  1,\n]\n");
        let arr = &t.root.children[0];
        assert_eq!(arr.kind, NodeKind::Array);
        // children: [merged "# a\n# b"], [# c], [1]
        assert_eq!(arr.children.len(), 3, "two comment nodes + one element");
        assert!(
            matches!(arr.children[0].kind, NodeKind::Comment(_))
                && arr.children[0].value.as_deref() == Some("# a\n# b"),
            "consecutive comments merge: {:?}",
            arr.children[0].value
        );
        assert!(
            matches!(arr.children[1].kind, NodeKind::Comment(_))
                && arr.children[1].value.as_deref() == Some("# c"),
            "blank line starts a new comment node"
        );
        assert_eq!(
            arr.children[2].key, "[2]",
            "element keeps full-sequence index"
        );
    }

    /// One-line-per-node rendering of a projection for the golden tests below.
    /// The expected strings were frozen from toml_edit-parity output when that
    /// legacy backend was retired (plus the CST-only one-line Array/InlineTable
    /// `value` reprs, which the old backend left `None`; `sign=`/container
    /// `fmt=` facets were regenerated when KeySign and container Formats landed).
    fn norm(n: &Node, depth: usize, out: &mut String) {
        let pad = "  ".repeat(depth);
        out.push_str(&format!(
            "{pad}{:?} key={:?} sign={:?} val={:?} fmt={:?} trail={:?}\n",
            n.kind,
            n.key,
            n.key_sign,
            n.value.as_deref().map(str::trim),
            n.format,
            n.trailing_comment
        ));
        for c in &n.children {
            norm(c, depth + 1, out);
        }
    }

    #[track_caller]
    fn assert_projection(src: &str, expected: &str) {
        let t = cst_tree(src);
        let mut a = String::new();
        for c in &t.root.children {
            norm(c, 0, &mut a);
        }
        assert_eq!(a, expected, "projection mismatch for:\n{src}\n--got--\n{a}");
    }

    #[test]
    fn golden_scalars_and_tables() {
        assert_projection(
            "title = \"x\"\n[server]\nport = 8080\n",
            r##"Scalar(String) key="title" sign=Bare val=Some("\"x\"") fmt=BasicString trail=None
Table key="server" sign=Bare val=None fmt=Scope trail=None
  Scalar(Integer) key="port" sign=Bare val=Some("8080") fmt=Decimal trail=None
"##,
        );
    }

    #[test]
    fn golden_comments_all_positions() {
        assert_projection(
            "# top\na = 1\n# mid\nb = 2\n# tail\n",
            r##"Comment("# top") key="# top" sign=None val=Some("# top") fmt=Plain trail=None
Scalar(Integer) key="a" sign=Bare val=Some("1") fmt=Decimal trail=None
Comment("# mid") key="# mid" sign=None val=Some("# mid") fmt=Plain trail=None
Scalar(Integer) key="b" sign=Bare val=Some("2") fmt=Decimal trail=None
Comment("# tail") key="# tail" sign=None val=Some("# tail") fmt=Plain trail=None
"##,
        );
        assert_projection(
            "# about\n[server]\nport = 8080\n",
            r##"Comment("# about") key="# about" sign=None val=Some("# about") fmt=Plain trail=None
Table key="server" sign=Bare val=None fmt=Scope trail=None
  Scalar(Integer) key="port" sign=Bare val=Some("8080") fmt=Decimal trail=None
"##,
        );
        assert_projection(
            "[s]\np = 1\n# mid\n[d]\nn = \"t\"\n",
            r##"Table key="s" sign=Bare val=None fmt=Scope trail=None
  Scalar(Integer) key="p" sign=Bare val=Some("1") fmt=Decimal trail=None
Comment("# mid") key="# mid" sign=None val=Some("# mid") fmt=Plain trail=None
Table key="d" sign=Bare val=None fmt=Scope trail=None
  Scalar(String) key="n" sign=Bare val=Some("\"t\"") fmt=BasicString trail=None
"##,
        );
        assert_projection(
            "[server]\n# explain\nport = 8080\n",
            r##"Table key="server" sign=Bare val=None fmt=Scope trail=None
  Comment("# explain") key="# explain" sign=None val=Some("# explain") fmt=Plain trail=None
  Scalar(Integer) key="port" sign=Bare val=Some("8080") fmt=Decimal trail=None
"##,
        );
    }

    #[test]
    fn dotted_member_adjacent_comment_stays_independent() {
        // A comment directly above a dotted member is an independent scope-level
        // node — comments are never inside a [T/D] table.
        assert_projection(
            "x = 0\n# why\na.b = 1\na.c = 2\n",
            r##"Scalar(Integer) key="x" sign=Bare val=Some("0") fmt=Decimal trail=None
Comment("# why") key="# why" sign=None val=Some("# why") fmt=Plain trail=None
Table key="a" sign=Dotted val=None fmt=Dotted trail=None
  Scalar(Integer) key="b" sign=Dotted val=Some("1") fmt=Decimal trail=None
  Scalar(Integer) key="c" sign=Dotted val=Some("2") fmt=Decimal trail=None
"##,
        );
    }

    #[test]
    fn dotted_member_blank_separated_comment_stays_outside() {
        // A blank line breaks adjacency too: the comment stays a scope-level node.
        assert_projection(
            "# free\n\na.b = 1\n",
            r##"Comment("# free") key="# free" sign=None val=Some("# free") fmt=Plain trail=None
Table key="a" sign=Dotted val=None fmt=Dotted trail=None
  Scalar(Integer) key="b" sign=Dotted val=Some("1") fmt=Decimal trail=None
"##,
        );
    }

    #[test]
    fn golden_comment_grouping() {
        assert_projection(
            "# one\n# two\na = 1\n",
            r##"Comment("# one\n# two") key="# one\n# two" sign=None val=Some("# one\n# two") fmt=Plain trail=None
Scalar(Integer) key="a" sign=Bare val=Some("1") fmt=Decimal trail=None
"##,
        );
        assert_projection(
            "# a1\n# a2\n\n# b1\na = 1\n",
            r##"Comment("# a1\n# a2") key="# a1\n# a2" sign=None val=Some("# a1\n# a2") fmt=Plain trail=None
Comment("# b1") key="# b1" sign=None val=Some("# b1") fmt=Plain trail=None
Scalar(Integer) key="a" sign=Bare val=Some("1") fmt=Decimal trail=None
"##,
        );
        assert_projection(
            "# just\n# comments\n",
            r##"Comment("# just\n# comments") key="# just\n# comments" sign=None val=Some("# just\n# comments") fmt=Plain trail=None
"##,
        );
    }

    #[test]
    fn trailing_eol_comment_extracted_not_lumped_into_value() {
        let t = cst_tree("port = 8080  # http\n");
        let port = &t.root.children[0];
        assert_eq!(port.value.as_deref(), Some("8080"));
        assert_eq!(port.trailing_comment.as_deref(), Some("# http"));
    }

    #[test]
    fn golden_arrays_inline_aot() {
        assert_projection(
            "nums = [1, 2]\npt = { x = 1 }\n[[item]]\nn = 1\n[[item]]\nn = 2\n",
            r##"Array key="nums" sign=Bare val=Some("[1, 2]") fmt=Inline trail=None
  Scalar(Integer) key="[0]" sign=None val=Some("1") fmt=Decimal trail=None
  Scalar(Integer) key="[1]" sign=None val=Some("2") fmt=Decimal trail=None
InlineTable key="pt" sign=Bare val=Some("{ x = 1 }") fmt=Inline trail=None
  Scalar(Integer) key="x" sign=Bare val=Some("1") fmt=Decimal trail=None
ArrayOfTables key="item" sign=Bare val=None fmt=Plain trail=None
  Table key="[0]" sign=None val=None fmt=Plain trail=None
    Scalar(Integer) key="n" sign=Bare val=Some("1") fmt=Decimal trail=None
  Table key="[1]" sign=None val=None fmt=Plain trail=None
    Scalar(Integer) key="n" sign=Bare val=Some("2") fmt=Decimal trail=None
"##,
        );
        assert_projection(
            "[[s]]\na = 1\n# mid\n[[s]]\nb = 2\n",
            r##"ArrayOfTables key="s" sign=Bare val=None fmt=Plain trail=None
  Table key="[0]" sign=None val=None fmt=Plain trail=None
    Scalar(Integer) key="a" sign=Bare val=Some("1") fmt=Decimal trail=None
  Comment("# mid") key="# mid" sign=None val=Some("# mid") fmt=Plain trail=None
  Table key="[1]" sign=None val=None fmt=Plain trail=None
    Scalar(Integer) key="b" sign=Bare val=Some("2") fmt=Decimal trail=None
"##,
        );
    }

    #[test]
    fn golden_dotted_key_and_header() {
        // A multi-segment dotted key nests into synthetic `Dotted` tables; the
        // whole decomposed chain (tables + leaf) reads `Dotted`.
        assert_projection(
            "a.b.c = 1\n",
            r##"Table key="a" sign=Dotted val=None fmt=Dotted trail=None
  Table key="b" sign=Dotted val=None fmt=Dotted trail=None
    Scalar(Integer) key="c" sign=Dotted val=Some("1") fmt=Decimal trail=None
"##,
        );
        // Scattered dotted entries sharing a prefix merge under one Dotted table,
        // which sits at its **first** member's scope position (before `x` here),
        // matching where a consolidating block-rewrite lands.
        assert_projection(
            "a.b = 1\nx = 0\na.c = 2\n",
            r##"Table key="a" sign=Dotted val=None fmt=Dotted trail=None
  Scalar(Integer) key="b" sign=Dotted val=Some("1") fmt=Decimal trail=None
  Scalar(Integer) key="c" sign=Dotted val=Some("2") fmt=Decimal trail=None
Scalar(Integer) key="x" sign=Bare val=Some("0") fmt=Decimal trail=None
"##,
        );
        // Dotted keys under a `[scope]` nest below it; the scope stays `Scope`.
        assert_projection(
            "[server]\nhost.name = \"h\"\nhost.port = 80\n",
            r##"Table key="server" sign=Bare val=None fmt=Scope trail=None
  Table key="host" sign=Dotted val=None fmt=Dotted trail=None
    Scalar(String) key="name" sign=Dotted val=Some("\"h\"") fmt=BasicString trail=None
    Scalar(Integer) key="port" sign=Dotted val=Some("80") fmt=Decimal trail=None
"##,
        );
        // A dotted key *inside an inline table* decomposes into a `[T/D]` chain too;
        // members sharing a prefix merge under one synthetic table.
        assert_projection(
            "p = { x.y = 1, x.z = 2, w = 3 }\n",
            r##"InlineTable key="p" sign=Bare val=Some("{ x.y = 1, x.z = 2, w = 3 }") fmt=Inline trail=None
  Table key="x" sign=Dotted val=None fmt=Dotted trail=None
    Scalar(Integer) key="y" sign=Dotted val=Some("1") fmt=Decimal trail=None
    Scalar(Integer) key="z" sign=Dotted val=Some("2") fmt=Decimal trail=None
  Scalar(Integer) key="w" sign=Bare val=Some("3") fmt=Decimal trail=None
"##,
        );
        assert_projection(
            "[x.a]\nname = \"A\"\n\n[x.b]\nname = \"B\"\n",
            r##"Table key="x" sign=Bare val=None fmt=Scope trail=None
  Table key="a" sign=Bare val=None fmt=Scope trail=None
    Scalar(String) key="name" sign=Bare val=Some("\"A\"") fmt=BasicString trail=None
  Table key="b" sign=Bare val=None fmt=Scope trail=None
    Scalar(String) key="name" sign=Bare val=Some("\"B\"") fmt=BasicString trail=None
"##,
        );
    }

    #[test]
    fn golden_scalar_types_and_formats() {
        assert_projection(
            "dec = 255\nhx = 0xFF\noc = 0o377\nbn = 0b1111_1111\n",
            r##"Scalar(Integer) key="dec" sign=Bare val=Some("255") fmt=Decimal trail=None
Scalar(Integer) key="hx" sign=Bare val=Some("0xFF") fmt=Hex trail=None
Scalar(Integer) key="oc" sign=Bare val=Some("0o377") fmt=Octal trail=None
Scalar(Integer) key="bn" sign=Bare val=Some("0b1111_1111") fmt=Binary trail=None
"##,
        );
        assert_projection(
            "b = \"hi\"\nl = 'hi'\nmb = \"\"\"hi\"\"\"\nml = '''hi'''\n",
            r##"Scalar(String) key="b" sign=Bare val=Some("\"hi\"") fmt=BasicString trail=None
Scalar(String) key="l" sign=Bare val=Some("'hi'") fmt=Literal trail=None
Scalar(String) key="mb" sign=Bare val=Some("\"\"\"hi\"\"\"") fmt=MultilineBasic trail=None
Scalar(String) key="ml" sign=Bare val=Some("'''hi'''") fmt=MultilineLiteral trail=None
"##,
        );
        assert_projection(
            "odt = 2021-01-01T00:00:00Z\nldt = 2021-01-01T00:00:00\nld = 2021-01-01\nlt = 12:34:56\n",
            r##"Scalar(OffsetDatetime) key="odt" sign=Bare val=Some("2021-01-01T00:00:00Z") fmt=Plain trail=None
Scalar(LocalDatetime) key="ldt" sign=Bare val=Some("2021-01-01T00:00:00") fmt=Plain trail=None
Scalar(LocalDate) key="ld" sign=Bare val=Some("2021-01-01") fmt=Plain trail=None
Scalar(LocalTime) key="lt" sign=Bare val=Some("12:34:56") fmt=Plain trail=None
"##,
        );
    }

    #[test]
    fn golden_key_signs_and_new_formats() {
        // Quoted key (projects DECODED — the literal spelling lives in
        // `key_literal`), inf/nan float formats, and the Inline/Multiline
        // array facet.
        assert_projection(
            "\"q k\" = 1\npi = inf\nnn = -nan\nml = [\n  1,\n]\n",
            r##"Scalar(Integer) key="q k" sign=Quoted val=Some("1") fmt=Decimal trail=None
Scalar(Float) key="pi" sign=Bare val=Some("inf") fmt=Inf trail=None
Scalar(Float) key="nn" sign=Bare val=Some("-nan") fmt=Nan trail=None
Array key="ml" sign=Bare val=None fmt=Multiline trail=None
  Scalar(Integer) key="[0]" sign=None val=Some("1") fmt=Decimal trail=None
"##,
        );
    }

    /// Every repo fixture must parse and project without panicking (the
    /// byte-identical round-trip lives in `tests/roundtrip.rs`).
    #[test]
    fn repo_fixtures_project() {
        // `test.toml` now lives under tests/fixtures/ and is picked up by the scan.
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        let fx = std::path::Path::new("tests/fixtures");
        if fx.is_dir() {
            for e in std::fs::read_dir(fx).unwrap() {
                let p = e.unwrap().path();
                if p.extension().map(|x| x == "toml").unwrap_or(false) {
                    files.push(p);
                }
            }
        }
        for f in &files {
            let src = std::fs::read_to_string(f).unwrap();
            let t = cst_tree(&src);
            assert!(
                !t.root.children.is_empty(),
                "fixture {f:?} projected to an empty tree"
            );
        }
    }

    #[test]
    fn comments_use_index_addressing_not_synthetic_keys() {
        let t = cst_tree("# top\na = 1\n");
        let c = &t.root.children[0];
        assert!(matches!(c.kind, NodeKind::Comment(_)));
        assert_eq!(c.path, vec![Seg::Index(0)]);
        assert_eq!(t.root.children[1].path, vec![Seg::Key("a".into())]);
    }

    /// The index must contain an element for every projected node's path (the
    /// resolver and the projection agree), and synthetic AoT-group paths aside,
    /// the path sets match.
    /// Every projected node must be resolvable via the index, *except* an implicit
    /// `Table` branch (one created by a dotted header like `[a.b]` with no `[a]`),
    /// which has no source header element. This ties the resolver to the projection.
    #[test]
    fn index_covers_every_projected_path() {
        fn collect<'a>(n: &'a Node, out: &mut Vec<(&'a Vec<Seg>, &'a NodeKind)>) {
            if !n.path.is_empty() {
                out.push((&n.path, &n.kind));
            }
            for c in &n.children {
                collect(c, out);
            }
        }
        let src = std::fs::read_to_string("tests/fixtures/test.toml").unwrap();
        let doc = crate::model::cst_doc::CstDocument::from_str(&src).unwrap();
        let (tree, idx) = walk(&doc.syntax, "test.toml");
        let mut paths = Vec::new();
        collect(&tree.root, &mut paths);
        for (p, kind) in &paths {
            if idx.iter().any(|(ip, _)| &ip == p) {
                continue;
            }
            assert!(
                matches!(kind, NodeKind::Table),
                "index missing non-table path {p:?} ({kind:?})"
            );
        }
    }

    #[test]
    fn text_range_slices_expected_substring() {
        let src = "[server]\nhost = \"localhost\"\nport = 8080\n";
        let t = cst_tree(src);
        let server = &t.root.children[0];
        // A section's range is its own header line plus its directly-owned
        // entries (through the end of `port = 8080`, no trailing newline).
        assert_eq!(
            &src[server.text_range.clone()],
            "[server]\nhost = \"localhost\"\nport = 8080"
        );
        assert_eq!(
            server.key_text_range.clone().map(|r| &src[r]),
            Some("server")
        );
        let port = &server.children[1];
        assert_eq!(&src[port.text_range.clone()], "port = 8080");
        assert_eq!(port.key_text_range.clone().map(|r| &src[r]), Some("port"));
    }

    #[test]
    fn aot_entry_text_range_covers_own_entries_only() {
        let src = "[[item]]\nn = 1\n[[item]]\nn = 2\n";
        let t = cst_tree(src);
        let group = &t.root.children[0];
        assert!(matches!(group.kind, NodeKind::ArrayOfTables));
        // Each entry covers its own header + its own entries; the synthetic
        // group keeps its ADR 0006 anchor at the header that created it.
        let first = &group.children[0];
        assert_eq!(&src[first.text_range.clone()], "[[item]]\nn = 1");
        let second = &group.children[1];
        assert_eq!(&src[second.text_range.clone()], "[[item]]\nn = 2");
        assert_eq!(&src[group.text_range.clone()], "[[item]]");
    }

    #[test]
    fn scattered_subsection_keeps_parent_range_scoped() {
        // `[fruit.apple]` sits after `[other]`: a scattered descendant — the
        // parent's range must stay its own header + directly-owned entries.
        let src = "[fruit]\ncolor = \"red\"\n\n[other]\nx = 1\n\n[fruit.apple]\nsweet = true\n";
        let t = cst_tree(src);
        let fruit = &t.root.children[0];
        assert_eq!(&src[fruit.text_range.clone()], "[fruit]\ncolor = \"red\"");
        let apple = &fruit.children[1];
        assert!(matches!(apple.kind, NodeKind::Table));
        assert_eq!(
            &src[apple.text_range.clone()],
            "[fruit.apple]\nsweet = true"
        );
    }

    #[test]
    fn supertable_defined_after_subtable_stays_anchored() {
        // `[x]` after `[x.y]` re-opens the implicit `x` (legal out-of-order
        // TOML): `x` keeps its `[x.y]`-header anchor — its later direct entry
        // must not turn that anchor into an envelope over `y`'s section.
        let src = "[x.y]\na = 1\n\n[x]\nb = 2\n";
        let t = cst_tree(src);
        let x = &t.root.children[0];
        assert_eq!(x.key, "x");
        assert_eq!(&src[x.text_range.clone()], "[x.y]");
        let y = &x.children[0];
        assert_eq!(&src[y.text_range.clone()], "[x.y]\na = 1");
    }

    #[test]
    fn trailing_comment_block_extends_section_range() {
        // A blank-separated block trails its own section (a directly-owned
        // comment entry); a block hugging the next header leads that header
        // instead and never extends the scope it was parked on.
        let src = "[s]\na = 1\n# trail\n\n[o]\nb = 2\n";
        let t = cst_tree(src);
        let s = &t.root.children[0];
        assert_eq!(&src[s.text_range.clone()], "[s]\na = 1\n# trail");
    }

    #[test]
    fn dotted_table_text_range_anchors_first_member() {
        let src = "a.b = 1\nx = 0\na.c = 2\n";
        let t = cst_tree(src);
        let a = &t.root.children[0];
        // ADR 0006: anchors at the FIRST member (`a.b = 1`), not an envelope.
        assert_eq!(&src[a.text_range.clone()], "a.b = 1");
        assert_eq!(a.key_text_range.clone().map(|r| &src[r]), Some("a"));
    }

    #[test]
    fn table_widens_to_include_trailing_dotted_entry() {
        // A dotted-key entry (`a.b = 1`) directly owned by a real `[server]`
        // table must widen that table's own range too, same as a plain
        // single-segment entry already does -- it's a directly-owned,
        // contiguous, non-container child, just like `host`.
        let src = "[server]\nhost = \"localhost\"\na.b = 1\n";
        let t = cst_tree(src);
        let server = &t.root.children[0];
        assert_eq!(
            &src[server.text_range.clone()],
            "[server]\nhost = \"localhost\"\na.b = 1"
        );
    }
}
