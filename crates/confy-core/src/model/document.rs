use crate::model::node::{NodeKind, NodeTree, Path};
use serde::{Deserialize, Serialize};

pub trait ConfigDocument: Sized {
    fn project(&self) -> NodeTree;
    fn serialize(&self) -> String;
    fn is_dirty(&self) -> bool;
    fn apply(&mut self, m: Mutation) -> Result<String, MutateError>;

    /// Serialize the node at `path` as a standalone fragment (for the clipboard and
    /// `$EDITOR`), starting at the node's own header/value line — an adjacent
    /// standalone comment is an independent node and is never part of the fragment.
    /// The empty path returns the whole document.
    fn serialize_fragment(&self, path: &[crate::model::node::Seg]) -> String;

    /// Like [`serialize_fragment`](Self::serialize_fragment) but **scope-relative**:
    /// a node copied out of a `[T/D]` dotted table has its leading dotted-ancestor
    /// key segments dropped (`dotted.test.bool_true` → `bool_true`). Used by
    /// copy/cut so a paste re-prefixes only for the new destination.
    fn serialize_fragment_relative(&self, path: &[crate::model::node::Seg]) -> String {
        self.serialize_fragment(path)
    }

    /// The config syntax this document speaks (title bar, help text, comment
    /// validation).
    fn format(&self) -> DocFormat;
    /// Line-comment leader for this format ("#" / "//").
    fn comment_prefix(&self) -> &'static str;
    /// Whether this document already contained an authored comment when it was
    /// loaded (content-derived, fixed at construction — never a write
    /// permission). Used only to drive the one-shot "file already had
    /// comments" load-time toast. Defaults `false`; only `JsonDocument`
    /// overrides it, since TOML/YAML have no "this format silently accepted a
    /// foreign notation" surprise to report.
    fn had_comments_at_open(&self) -> bool {
        false
    }

    /// The kinds/notations the node at `path` can convert to via
    /// [`Mutation::ConvertKind`], as `(label, target)` pairs — the current
    /// notation excluded. Empty when the node's kind cannot be switched.
    /// Labels are format-specific notation names rendered verbatim in the
    /// `K` popup. Positional legality (capture rules…) is still checked by
    /// `apply`; this lists only what is legal *by kind*.
    fn kind_options(&self, path: &[crate::model::node::Seg]) -> Vec<(String, KindTarget)>;

    /// The byte offset just past the node at `path`'s **contiguous extent** —
    /// the anchor [`Mutation::SetTrailingBlankLines`] splices at, and the one
    /// place any consumer (the count query below, the re-parent guard) ever
    /// resolves it. Deliberately the same extent the node's `Delete` covers,
    /// so a `[table]`'s blank run sits after its last member (sub-tables
    /// included), not after its header. `None` when `path` does not resolve or
    /// the backend cannot anchor it (a YAML opaque node or flow member).
    fn trailing_blank_anchor(&self, path: &[crate::model::node::Seg]) -> Option<usize> {
        let _ = path;
        None
    }

    /// How many blank lines currently follow the node at `path` — the value
    /// [`Mutation::SetTrailingBlankLines`] sets, read back for display (the
    /// Detail popup's `Blank after:` line) and for turning a relative
    /// `Intent::SetTrailingBlank(±1)` into an absolute `n`. Defined purely in
    /// terms of [`Self::trailing_blank_anchor`], so a backend implements only
    /// the anchor and the counting rule stays shared.
    fn trailing_blank_lines(&self, path: &[crate::model::node::Seg]) -> Option<usize> {
        let end = self.trailing_blank_anchor(path)?;
        Some(crate::model::blank_lines::count_after(
            &self.serialize(),
            end,
        ))
    }

    /// The byte spans of `path`'s **Block** — the text a multi-line edit owns
    /// (`Session::apply_block_text`). Offsets index [`Self::serialize`]'s
    /// output, sorted ascending and non-overlapping.
    ///
    /// A span covers the node's body, its trailing EOL comment, and its
    /// trailing blank-line run; a *preceding* standalone Comment is an
    /// independent node and is never included. Inside a flow collection the
    /// span is the node's own token range trimmed of surrounding whitespace,
    /// and the separating `,` stays **outside** it — a comma belongs to the
    /// container, not to any member.
    ///
    /// A node may own several spans (a scattered `[T/S]`, a `[T/D]` dotted
    /// table, a scattered `[A/T]` group). An empty `Vec` means the backend
    /// cannot express this node as a Block, and the caller must refuse the
    /// edit rather than guess.
    fn node_text_spans(&self, path: &[crate::model::node::Seg]) -> Vec<(usize, usize)> {
        let _ = path;
        Vec::new()
    }

    /// `buffer`, about to be written over the Block at `path`, in the form that
    /// place needs. Only YAML changes anything: a `k: v` in a one-line list gets
    /// its braces.
    fn fit_block_text(&self, path: &[crate::model::node::Seg], buffer: &str) -> String {
        let _ = path;
        buffer.to_string()
    }

    /// Wrap a value repr (and optional key) into a one-node fragment in this
    /// format, suitable for `Replace`/`Insert` from the inline editor and
    /// `nudge`: `key = value` (TOML) / `"key": value` (JSON). With `key: None`
    /// (an array element) it returns the bare value fragment the backend's
    /// element `Replace` expects. So the TUI never hard-codes a notation.
    fn scalar_fragment(&self, key: Option<&str>, value: &str) -> String;

    /// A fragment that, inserted into an array/sequence, yields a single
    /// **keyless** element holding `value`. Unlike `scalar_fragment(None, …)`
    /// — which produces a *value-Replace* fragment a backend may wrap with a
    /// synthetic key (TOML's `__elem__ = value`) — this is the bare element form
    /// the array `Insert` adapter expects, so all backends seed array elements
    /// uniformly. Default suits flat value syntaxes (TOML/JSON, where a bare
    /// value re-wraps and is spliced keyless); YAML overrides with its `- `
    /// element form.
    fn array_element_fragment(&self, value: &str) -> String {
        format!("{value}\n")
    }

    /// An empty-container seed for `a` (add): the backend's notation for an empty
    /// Array / inline table / scope table / array-of-tables named `key` (keyless
    /// when `key` is `None` → the bare element form). Keeps the TUI from
    /// hard-coding a notation. Default suits flat map/array syntaxes (JSON/YAML):
    /// `[]` for an array, `{}` for any map. TOML overrides the header forms
    /// (`Table → [key]`, `ArrayOfTables → [[key]]`).
    fn empty_container_fragment(&self, kind: &NodeKind, key: Option<&str>) -> String {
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

    /// Whether an array **element itself** (the node a bare sequence `Index` path
    /// resolves to, not a member reached further through it) is individually
    /// `Replace`-addressable as a bare fragment. YAML's block/flow elements are
    /// (`true`); TOML/JSON elements are not (`false`), so an inline value edit
    /// truncates to the whole array instead. Drives the direct-index
    /// inline-vs-`$EDITOR` routing. (The `$EDITOR`/pop-up route is unaffected:
    /// it edits the element's **Block** text, which needs no addressability.)
    fn array_elements_addressable(&self) -> bool {
        false
    }

    /// Whether a scalar **member reached via a `Key` nested under an array
    /// index** (e.g. `arr[0].a`) is individually `Replace`/`Rename`-addressable,
    /// independent of whether the array *element* itself
    /// ([`array_elements_addressable`](Self::array_elements_addressable)) is.
    /// Defaults to mirroring `array_elements_addressable` (true for YAML, false
    /// for the TOML CST backend, whose `ArrayOfTables` entries splice whole
    /// sections); JSON overrides this to `true` while keeping
    /// `array_elements_addressable` `false`, since its member-lookup index
    /// resolves such nested keys precisely even though the bare element form
    /// still needs external-edit wrapping. Drives the nested-key inline routing.
    fn array_member_keys_addressable(&self) -> bool {
        self.array_elements_addressable()
    }

    /// Whether a key **rename** can change the node's *type* — TOML only, where a
    /// dotted key (`foo` → `foo.x`) turns a scalar into a `[T/D]` table, so the
    /// inline editor must run a type-change check on rename. JSON/YAML keys never
    /// carry structure, so a rename never changes type (`false`).
    fn rename_can_change_type(&self) -> bool {
        false
    }

    /// The **decoded** path segments a successful `Mutation::Rename { new_key }`
    /// produces. `new_key` arrives as the rename buffer's literal text (quotes
    /// and escapes included, per [`Node::key_literal`]) and is written to the
    /// document verbatim, but a *projected* path is built from decoded keys — so
    /// the session must decode it before re-anchoring the cursor/selection.
    ///
    /// Backends answer with their own key lexer (never a `split('.')`, which
    /// would shatter a quoted key containing a dot). One segment for JSON/YAML;
    /// TOML returns several for a dotted rename (`foo` -> `foo.x`).
    fn rename_key_segs(&self, new_key: &str) -> Vec<String> {
        vec![new_key.to_string()]
    }

    /// The [`NodeKind`] a bare `value` repr projects to in this format — used by
    /// the inline editor's type-change detection. `Err` (with the parse message)
    /// when the value doesn't parse, so the editor can stay open on a bad edit.
    fn value_kind(&self, value: &str) -> Result<NodeKind, String>;

    /// Split an inline-editor buffer of the form `value  # comment` into its
    /// `(value, Option<comment>)` parts using the backend's own lexer, so a
    /// `#`/`//` *inside* a string value (`"a # b"  # note`) is not mistaken for
    /// the trailing comment. The returned comment keeps its `#`/`//` prefix; the
    /// value is the exact source text. A buffer with no trailing comment returns
    /// `(buffer, None)`.
    fn split_value_comment(&self, buffer: &str) -> (String, Option<String>) {
        // Backend-agnostic fallback: no split (overridden by comment-capable
        // backends). Keeps a hypothetical comment-less backend correct.
        (buffer.to_string(), None)
    }

    /// Whether a value-scoped `Replace` keeps an existing trailing inline comment.
    /// TOML/JSON `Replace` rewrites only the value token and leaves the comment in
    /// place (`true`); YAML `Replace` swaps the whole `key: value` entry and drops
    /// it (`false`), so the inline editor must re-assert the comment via
    /// `SetTrailingComment` even when the comment text is unchanged.
    fn replace_preserves_trailing_comment(&self) -> bool {
        true
    }

    /// Whether `fragment` (as it would be passed to `Mutation::Replace` at
    /// `path`) explicitly writes its own trailing same-line comment. `Some`
    /// means the fragment carries one (its text, prefix included); `None`
    /// means it doesn't say anything about a comment either way. Used by the
    /// external/pop-up editor's replace-resolution path (`Intent::ApplyReplace`)
    /// to tell "the user explicitly cleared the comment" (fragment omits one)
    /// apart from "this fragment never carries comments to begin with" (e.g.
    /// the inline editor's value-only fragment, which manages the comment
    /// separately via `Mutation::SetTrailingComment`/`pending_trailing`).
    /// Default: never (a comment-less backend, or one where `Replace` already
    /// derives the comment fresh from the fragment either way — see YAML's
    /// `replace_preserves_trailing_comment() == false`).
    fn fragment_trailing_comment(
        &self,
        path: &[crate::model::node::Seg],
        fragment: &str,
    ) -> Option<String> {
        let _ = (path, fragment);
        None
    }

    /// Lower the whole document to the format-neutral [`Value`](crate::model::value::Value)
    /// tree for document-level conversion (spec §Phase 4), decoding every scalar
    /// to typed data and carrying standalone + trailing comments in order.
    /// Returns `(value, warnings)` where `warnings` are normalization notes
    /// gathered during the walk (notation that the default-style render will
    /// drop). `Err(ConvertAbort)` when the document holds a construct that cannot
    /// be represented at all (a YAML opaque node). The source is never modified.
    fn to_value(
        &self,
    ) -> Result<
        (
            crate::model::value::Value,
            Vec<crate::model::convert::ConvertWarning>,
        ),
        ConvertAbort,
    > {
        crate::model::convert::tree_to_value(&self.project(), self.format(), &self.serialize())
    }
}

/// A document-level conversion aborted before any output: the source holds a
/// construct that cannot be represented in the neutral [`Value`] tree, or (added
/// by the target-format loss check in `convert.rs`) a value the target format
/// has no notation for. No file is written.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct ConvertAbort(pub String);

/// Which config syntax a document speaks. Backends report it via
/// [`ConfigDocument::format`]; the TUI uses it for the title bar, help text
/// and comment validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocFormat {
    Toml,
    Json,
    Yaml,
}

impl DocFormat {
    /// Human-readable name for status/error messages ("TOML", "JSON", "YAML").
    pub fn name(self) -> &'static str {
        match self {
            DocFormat::Toml => "TOML",
            DocFormat::Json => "JSON",
            DocFormat::Yaml => "YAML",
        }
    }
}

/// Where an insert/move lands: insert as a child of `parent` at `index`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Target {
    pub parent: Path,
    pub index: usize,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum OnCollision {
    Overwrite,
    Rename, // append _2, _3, ...
    Cancel,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Mutation {
    Delete {
        path: Path,
    },
    /// Delete several nodes as one edit. Every path addresses the document as it
    /// is *before* the edit, so the order of `paths` never matters; if any of
    /// them can't be deleted, none is.
    DeleteMany {
        paths: Vec<Path>,
    },
    Insert {
        target: Target,
        fragment: String,
        on_collision: OnCollision,
        /// Preferred key for a bare-scalar fragment that needs one synthesized
        /// (a table/object/mapping destination, no key of its own) — e.g.
        /// `<arrayKey>_<index>` for a scalar moved/copied out of an array
        /// element. `None` falls back to the format's generic placeholder key.
        /// In TOML it also says that the fragment is a value: `[1]` could be a
        /// header.
        /// Ignored when the fragment already carries its own key.
        suggested_key: Option<String>,
    },
    Replace {
        path: Path,
        fragment: String,
    },
    /// Rename the key at `path` to `new_key`, preserving its position and decor.
    Rename {
        path: Path,
        new_key: String,
    },
    Remark {
        path: Path,
    },
    /// Replace the text of the (multi-line) comment node at `path` with `text`,
    /// rewriting it in place within the owning decor slot.
    EditComment {
        path: Path,
        text: String,
    },
    /// Move `sources` (rows and standalone comments) to `target` as one edit. Every
    /// path and `target.index` address the document as it is before the edit; the
    /// comments land ahead of the rows, each group in the order given.
    Move {
        sources: Vec<Path>,
        target: Target,
        on_collision: OnCollision,
    },
    /// Insert a standalone comment block (`# …` lines) into `target.parent`'s
    /// decor at the projected `target.index`. Comments live in decor — no key,
    /// no collision.
    InsertComment {
        target: Target,
        text: String,
    },
    /// Convert the node at `path` to another notation of the same kind in place
    /// (the `K` kind-switch): a scalar to another notation of its type (string
    /// basic/literal/multiline forms, integer radix, float plain ↔ exponent), an
    /// array between inline, multiline and `[[…]]` group form, a table between
    /// `[T/I]`/`[T/D]`/`[T/S]` writing styles. Illegal conversions (a value the
    /// target notation can't represent, a position that would break the
    /// table-capture rule, comments that can't survive the target form) reject
    /// with the document untouched.
    ConvertKind {
        path: Path,
        target: KindTarget,
    },
    /// Set, change, or clear the **trailing inline comment** of the keyed scalar
    /// at `path` (`host: x  # bind`). `Some(text)` sets/changes it (the text
    /// carries its own `#`/`//` prefix); `None` clears it. Independent of the
    /// value `Replace` so a plain value edit / `nudge` / paste still *preserve*
    /// the comment (they never issue this), while the inline editor issues it
    /// only when the comment portion of the buffer changed.
    SetTrailingComment {
        path: Path,
        comment: Option<String>,
    },
    /// Set the number of **blank lines immediately after** the node at `path`
    /// to exactly `n` (0 removes them entirely). Pure inter-node trivia in
    /// every format, so it is a text splice on the serialized document
    /// (`model::blank_lines`) anchored at
    /// [`ConfigDocument::trailing_blank_anchor`] — the same extent the node's
    /// `Delete` covers, so a `[table]`'s blank lines land after its last
    /// member, not after its header. Independent of every other mutation:
    /// `Replace`, `nudge`, paste and the `$EDITOR` round-trip all leave the
    /// run alone, and it never touches `serialize_fragment`.
    SetTrailingBlankLines {
        path: Path,
        n: usize,
    },
}

/// The target of a [`Mutation::ConvertKind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KindTarget {
    StringBasic,
    StringLiteral,
    StringMultiline,
    StringMultilineLiteral,
    IntDecimal,
    IntHex,
    IntOctal,
    IntBinary,
    FloatPlain,
    FloatExponent,
    ArrayInline,
    ArrayMultiline,
    ArrayOfTables,
    TableInline,
    TableDotted,
    TableScope,
    /// A JSON object spread over multiple lines (`[T/M]`). TOML's scope table
    /// stays `[T/S]`; this is the JSON multiline-object form.
    TableMultiline,
    /// YAML flow collection (single-line `{ }` / `[ ]`).
    Flow,
    /// YAML block collection (`key:\n  …` / `- …`).
    Block,
    /// YAML plain (unquoted) scalar.
    StringPlain,
    /// YAML 'single quoted' scalar.
    StringSingle,
    /// YAML "double quoted" scalar.
    StringDouble,
    /// YAML literal block scalar `|`.
    StringLiteralBlock,
    /// YAML folded block scalar `>`.
    StringFolded,
}

/// Why a `Mutation` did not commit. The document is always left untouched.
///
/// The variants split into two groups, and which group a case belongs to is
/// part of the contract (F8) — a host reads it to decide whether to keep the
/// user in the interaction or abandon it:
///
/// - **Recoverable / interactive** — `Collision` (answer a prompt: overwrite,
///   rename, cancel) and `Fragment` (the text is malformed; keep the editor
///   open so it can be retyped).
/// - **Terminal** — `NotFound` (the path is gone), `Illegal` (this position
///   would break the format's rules) and `Unsupported` (the gesture does not
///   apply to this node, or the format has no such notation). Report and stop.
///
/// Picking the wrong variant is a real defect, not a cosmetic one: an
/// unterminated JSON fragment used to surface as `Illegal` and close the
/// editor, where the identical TOML input surfaced as `Fragment` and kept it
/// open. `tests/format_parity.rs` pins the taxonomy across all three backends.
#[derive(Debug, thiserror::Error)]
pub enum MutateError {
    #[error("path not found")]
    NotFound,
    #[error("key collision: {0}")]
    Collision(String),
    #[error("invalid fragment: {0}")]
    Fragment(String),
    /// The node type is incompatible with the destination container, or the
    /// position would break TOML's table-capture rule (a scalar after a `[table]`
    /// header, or a `[table]` before the keys it would capture). Source-order /
    /// semantic legality — see the cross-layer-ops plan (D1/D5).
    #[error("{0}")]
    Illegal(String),
    /// The gesture does not apply here — an undeletable Root, a read-only
    /// opaque YAML span, or a notation the format simply doesn't have. Worded
    /// without "by this format" because the first two cases are about the
    /// *node*, not the backend.
    #[error("operation not supported here")]
    Unsupported,
}

/// A document failed to parse. One variant per backend, carrying the
/// underlying parser's message. Returned by `AnyDocument::from_str_as` and
/// each backend's `from_str`, replacing an untyped `anyhow::Result` so
/// library consumers can match on it without downcasting.
#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("parsing TOML: {0}")]
    Toml(String),
    #[error("parsing JSON: {0}")]
    Json(String),
    #[error("parsing YAML: {0}")]
    Yaml(String),
}
