# confy behavior matrix

A normalized, cross-backend (TOML / JSON / JSONC / YAML) account of how a node's **nesting scope**
governs each editing behavior in the TUI. This is the canonical, self-contained reference — there
is deliberately no condensed second copy anywhere. Vocabulary is in
[glossary.md](glossary.md), per-`Mutation` mechanics in [MUTATIONS.md](MUTATIONS.md), and the
per-row splice code in each backend's engine (`cst_edit/`, `json/edit/`, `yaml/edit/`).

The goal of the matrix is **one model for three formats**: the TUI implements each behavior *once* and
parameterizes the cross-backend differences through `ConfigDocument` facets — so the TUI never
name-checks a backend (see [§7 Abstraction](#7-abstraction--the-facet-layer)).

---

## 1. Governing rule

> Every behavior is governed by **exactly one container**, and the matrix column is always that
> *governing container's* scope — never the acted-on node's own kind, unless the behavior is about the
> node's own *insides* or *self-representation*.

So the **same node is looked up under different columns for different behaviors**:

- its **trailing comment** / **external-edit precision** / **add-a-sibling** → its **parent's** scope
  (tables **A** and **C**);
- what it may **hold**, how **children form on insert**, its **layout switch** → its **own** scope
  (table **B**).

Two governance classes fall out of this: **① parent-governed** (A, C) and **② self-governed** (B).

---

## 2. Scopes (the matrix columns)

Scope = **`kind × layout`** — five legal combinations. Each maps onto a concrete construct per backend:

| scope | TOML | JSON/JSONC | YAML |
|---|---|---|---|
| **global** (root, block-map) | top-level table | top object / array | top block map |
| **seq-flow** | `[A/I]` inline array | inline array | flow seq `[ … ]` |
| **seq-block** | `[A/M]` array · `[[AoT]]` group | multiline array | block seq `- ` |
| **map-flow** | `[T/I]` inline table · `[T/D]` dotted¹ | inline object `[T/I]` | flow map `[T/F]` |
| **map-block** | `[T/S]` scope · `[[AoT]]` entry | multiline object `[T/M]` | block map `[T/B]` |

¹ `[T/D]` dotted table: block *layout* but **map-flow rules** (rebuilds its members on edit, holds no
comments). It is the one construct whose layout and rule-set diverge.

**2×2 observation.** Of the two axes, **`layout` (flow vs block) is the primary discriminator** — it
decides trailing comments, insert forming, layout switch, and external-edit precision. **`kind` (seq
vs map) is secondary** — it only decides whether children are *keyed*: seq elements are keyless, so
they have no rename and no `Tab`-to-Name in the inline editor.

---

## 3. Table A — Branch node as a **child** (governed by parent; column = parent scope)

How a container behaves *as an item inside another container*.

| behavior \ parent scope | global | seq-flow | seq-block | map-flow | map-block |
|---|---|---|---|---|---|
| own trailing comment | ✓ | ✗ (flow) | ✓ | ✗ (flow) | ✓ |
| own external precise edit | ✓ | ✓ | ✓ | ✓ | ✓ |
| add: collapsed → sibling | ✓ | ✓ (rebuild) | ✓ | ✓ (rebuild) | ✓ |
| paste-in forming | — | see *Insert / move legality* in `MUTATIONS.md` | | | |

- **flow parents (seq-flow / map-flow)** hold their children on one line, so a child has no own line
  for a trailing comment (✗) — but it *is* precisely addressable: the splice patches or rebuilds the
  one-line `[ … ]` / `{ … }` around it, so an external edit captures and replaces that child alone
  (§6.3), keeping the collection's authored padding and separators byte-for-byte.
  A **nested** flow collection is an item like any other here — `g: [ {x: 1}, 2 ]` index 0 edits,
  replaces, deletes and moves as itself (it carried no projected `Target` at all until the
  registration landed, so every mutation on it returned `NotFound`). What a one-line item still
  cannot do is take a **block** layout: `kind_options` offers none and `ConvertKind` rejects it as
  `Unsupported`, since expanding it would break the line it lives on.
- **paste-in forming** is one instance of the cross-platform `PasteSlot` targeting model —
  ADR 0004.

---

## 4. Table B — Branch node as a **container** (governed by self; column = its own scope)

How a container behaves *toward its own children and its own shape*.

| behavior \ own scope | global | seq-flow | seq-block | map-flow / `[T/D]` | map-block |
|---|---|---|---|---|---|
| holds standalone comment node | ✓ | ✗ | ✓ | ✗ | ✓ |
| insert / append child forming | add line | rebuild `[ … ]` | add line | rebuild `{ … }` | add line / section |
| add: expanded → insert as **first** child (`index: 0`) | ✓ only on an empty document (there is no Root row — the host adds at `[]`) | ✓ bare elem (rebuild) | ✓ bare elem | ✓ member (rebuild) | ✓ scalar (clamp) |
| switch layout flow↔block (`K`) | ✗ (the document has no row) | ✓ → block | ✓ → flow² | ✓ → block; a `[T/D]` offers **both** (`[T/I]` flow and `[T/S]` block) | ✓ → flow² |

² **`K` layout switch** toggles a container between its flow and block layout (TOML `[A/I]`↔`[A/M]`
and `[T/I]`↔`[T/D]`↔`[T/S]`; JSON object/array Inline↔Multiline; YAML map/seq block↔flow). The
**collapse-to-flow** direction is rejected (`Illegal`) when the container **holds a comment** or a
**multi-line element**, because a flow layout can hold neither. The criterion is symmetric: every flow
scope can expand to block, and every block scope holding only inline-representable children can
collapse to flow.

- **flow containers** can hold no standalone comment node (✗); an insert **rebuilds** the one-line
  `[ … ]` / `{ … }` from its members plus the new one. The ✗ is enforced at the model layer —
  YAML's `InsertComment` answers `Unsupported` for a flow container, and a comment **paste** into
  one is refused outright rather than offered TOML/JSON's "reformat to multiline and insert?"
  prompt (which YAML's flow rebuild cannot honor).
- **block containers** add a child as a new line / section; a scalar appended into the root or a
  block-map branch is **clamped** to the leading region (before any `[table]`/`[[aot]]`) so it stays
  legal TOML.

---

## 5. Table C — Leaf node as a **child** (governed by parent; column = parent scope)

How a scalar (or comment) behaves *as an item inside a container*.

| behavior \ parent scope | global | seq-flow | seq-block | map-flow | map-block |
|---|---|---|---|---|---|
| own trailing comment | ✓ | ✗ (flow) | ✓ (multiline elem) | ✗ (flow) | ✓ |
| own external precise edit | ✓ | ✓ just the element | ✓ just the element | ✓ just the member | ✓ |
| inline editor | ✓ single-line | ✓ as repr | ✓ | ✓ | ✓ (multiline str → `$EDITOR`) |
| add: collapsed leaf → sibling | ✓ | ✓ | ✓ | ✓ | ✓ |

---

## 6. Criteria (the design goals the matrix must satisfy)

### 6.1 Universal scalar inline editing

> Every **single-line scalar** leaf is inline-editable with **precise (element-level) `Replace`** in
> *every scope*, independent of nesting depth.

This covers global, both seq layouts, both map layouts, TOML `[T/D]`/`[T/S]`, and AoT-entry members —
so the table-C "inline editor" row is ✓ across all columns for single-line scalars. The **only** route
to `$EDITOR` is a scalar's **Format**, never its scope: a multiline / literal `|` / folded `>` string
opens `$EDITOR` because it cannot round-trip through a one-line field.

A single-line **plain-array element** follows the same rule **wherever the array sits** — even nested
under a key (`array_int[1].vals[0]`); `Replace` addresses the element directly. The gate is simply
"immediate parent is a plain `Array`" (an AoT group is `ArrayOfTables`, not `Array`, so its entries
stay `$EDITOR`).

A **`bool`** leaf is the one single-line scalar that does *not* get a text field: `begin_inline_edit`
opens the two-option `true`/`false` picker (`Mode::SchemaEnum`, `from_schema: false`) instead, on
every host — the same widget a schema `enum` uses, since a bool's value domain is closed at two
members. Options follow the node's **authored casing** (YAML `True`/`TRUE` stay uppercase); a schema
`enum` on that same node outranks the fallback. Free-form text entry for a bool stays reachable
through the external editor (`BeginEditExternal` / TUI `E` / the panel's "Editor" button), which
never routes through the picker branch.

### 6.2 Symmetric layout switch

> Every flow scope can switch to block and back (`K`); collapse-to-flow is rejected only when the
> container holds something a flow layout can't represent (a comment or a multi-line element).

See table B, note ².

### 6.3 The multi-line editor edits a Block

> A multi-line edit is accepted if and only if its buffer parses, on its own, as a legal Node
> sequence at the edited Node's container level. Otherwise the whole commit is rejected and
> the document is untouched. Backends differ only where the format's grammar differs.

`e` / `E` opens the cursor Node's **Block** (glossary) — the text of the byte span(s) it owns —
and commits it by text-splicing it back and reparsing the whole file. So the buffer may **rename
the Node's key**, emit **several sibling Nodes**, or turn a Comment into live content and back;
the old 1:1 "one buffer = one Node's value" restriction is gone. A rejected buffer costs the
user nothing: the host keeps its editor open holding their text (TUI re-spawns `$EDITOR` seeded
with it), and the error travels on the notice channel, never inside the buffer
(`core.block.invalid` / `core.block.empty`, both `Warn`). An **empty** buffer is refused rather
than read as a deletion — `d` is the delete gesture.

A Block that does not end its line (an item of a one-line collection) gets its text back **without
the line break an editor adds** at the end of its file (`block_splice::without_added_break`), so
`3⏎` typed over `1` gives `[3, 2]`. TOML and JSON keep the break when the text needs it, after a
comment; a YAML collection over several lines is read-only, so there such a comment is refused. A
YAML `x: y` typed over an item of a one-line list gets braces, `[{x: y}, 2]`
(`flow::fit_block_text`), and commas still separate items.

A Block is **not truncated to a container**: a multi-span Node (a scattered `[T/S]`, a `[T/D]`
dotted table) hands over all of its spans joined, and the commit consolidates them at the first.

Precision is a property of the **span** each Node owns, not of a resolved fragment target — the
`Session::external_edit_path` redirection this section used to describe is retired:

- A standard-array **element** (`x[0]`, `x[0][1]`) owns its own token range, so its Block is that
  element's bare text. No synthetic carrier (`__elem__ = …`) and no wrap: the buffer is document
  text, spliced where the element sits.
- A key / index reached **through** an array index (`x[0].a`, `x[0].a.b`) owns its own span too,
  so the edit lands precisely instead of truncating to the whole array.
- An **item of a one-line flow collection** captures that item alone — the flow-map member
  (`b: 2`), the flow-seq element (`1`), the inline-table member (`y = 2`), the JSON object member
  (`"y": 2`) — and its commit splices over the item's own **trailing-whitespace-excluded** span, so
  the collection's authored padding survives an untouched round trip byte-for-byte. A YAML flow-seq
  *element* is the one item with no `Target` of its own (the projection indexes it as the whole
  collection plus an ordinal): `yaml::edit::spans::node_text_spans` resolves the element directly
  from the projected Node's `text_range`, and `flow::flow_item_text` survives only on the
  clipboard-copy path; without it the capture was the entire `[ … ]`. That holds for a
  **nested collection** element (`g: [ {x: 1}, 2 ]`) too — the projection registers the same
  ordinal-addressed target for it, which is what made it editable at all.

---

## 7. Abstraction — the facet layer

The matrix is realized as **single TUI implementations parameterized by `ConfigDocument` facets**,
not as per-backend branches. The trait carries every cross-backend difference, so adding a fourth
format is purely additive:

| facet | what it parameterizes | TOML | JSON | YAML |
|---|---|---|---|---|
| `scalar_fragment(key, value)` | value / member forming | `key = value` | `"key": value` | `key: value` |
| `array_element_fragment(value)` | bare keyless element | `value` | `value` | `- value` |
| `empty_container_fragment(kind, key)` | the `a`-add container seed | `[table]` / `[[aot]]` | `{}` / `[]` | `{}` / `[]` |
| `array_elements_addressable()` | array **element itself** `Replace` precision (direct-index inline routing) | `false` | `false` | `true` |
| `array_member_keys_addressable()` | a **member reached via `Key` under an array index** (`x[0].a`) inline-vs-`$EDITOR` routing | `false` | `true` | `true` |
| `rename_can_change_type()` | dotted-key rename → `[T/D]` type-change check | `true` | `false` | `false` |
| `rename_key_segs(new_key)` | rename literal decoded into path segments | multiple segments (dotted) | single segment | single segment |
| `kind_options(path)` | the `K` flow↔block popup list | per-node | per-node | per-node |
| `split_value_comment(buffer)` / `replace_preserves_trailing_comment()` | trailing-comment edit | `#` lexer / `true` | `//` lexer / `true` | `#` lexer / `false` |
| `fragment_trailing_comment(path, fragment)` | whether a replace fragment manages its own trailing comment | extracted from fragment | extracted from member fragment | `None` (default; `Replace` drops) |
| `value_kind(value)` | what an inline-editor buffer parses as — the type-change check before a `Replace` | TOML scalar grammar | JSON scalar grammar | YAML-subset scalar grammar |
| `trailing_blank_anchor(path)` | where a node's contiguous extent ends, so `SetTrailingBlankLines` splices after the right line | `cst_edit::trailing_blank_anchor` (section/AoT-group aware) | `json::edit::extent_end_offset` | `yaml::edit::trailing_blank_anchor` |
| `node_text_spans(path)` | which byte spans a Node owns, which is what Block edit captures | `cst_edit::spans` | `json::edit::spans` | `yaml::edit::spans` (includes opaque spans) |

**Not abstracted, by design:** the per-backend splice engines (`cst_edit/`, `json/edit/`,
`yaml/edit/`) share a **contract** (the `Mutation` enum), not a **mechanism** — the three `rowan`
green trees have different shapes (taplo vs hand-rolled JSON vs YAML reindent). The `Mutation` enum
*is* the abstraction; a shared splice core would add complexity for no behavior gain.

---

## 8. Invariants (not scope-dependent — hold everywhere)

- **Comment merging.** Consecutive `#` / `//` comment lines project as one multi-line Comment node; a
  blank or non-comment line breaks the group.
- **First-class comments.** A standalone comment is a real node in document order — navigable,
  selectable, movable, deletable — and moving/copying another node never drags a comment with it. An
  end-of-line comment is instead the owning node's `trailing_comment` decoration and travels with it.
- **YAML opaque nodes** (`&anchor`, `*alias`, `<<:` merge, `!tag`, multi-line flow, `[key: value]` pairs in a flow list) are read-only
  **structurally**: every *structural* behavior on or into them returns `Unsupported`, whatever the
  underlying kind. Their **Block** is text-editable (`e`), because that route reparses the whole
  file and recomputes opaque fencing from scratch. **Schema
  validation skips them** rather than giving up on the file — an opaque node carries no Violation of
  its own (confy cannot decode its value), while every other node in the document validates
  normally. Document **conversion** is the stricter case: an opaque node aborts it outright.
- **Atomic mutations.** Every mutation edits a scratch tree and commits only on success, with a
  semantic post-check — a failed edit leaves the document byte-for-byte untouched.
- **A fragment is exactly one node.** `Insert`/`Replace` take one node's text. JSON and YAML reject
  surplus text as `Fragment`, never silently dropping (which matters most in YAML, where a
  two-node fragment can parse happily and the surplus would vanish without a message). In TOML, `replace_value`
  swaps only the first entry's VALUE and drops surplus nodes after the first; that surplus gap no
  longer reaches a user because the multi-line editor commits a Block through the empty path.
- **Key-matching on value replace.** On a keyed path, `replace_value` checks the fragment's key
  against `path.last()` and returns `MutateError::Fragment` on a mismatch (synthetic carriers
  `__k__` and `__elem__` stay exempt), so a value `Replace` can no longer rename the key.
  `crates/confy-core/tests/format_parity.rs` does not cover this invariant.
- **Remark needs a line of its own.** `r` applies to any node that occupies its own line(s) — a
  keyed member, an **array element**, a whole table/section — in all three formats, and
  un-remarking restores the source byte-for-byte. It does **not** apply inside a single-line
  collection (`a = [1, 2]`, `{"x": 1, "y": 2}`, `a: {x: 1}`), where a comment leader would swallow
  the siblings; nor to a read-only node (a JSON `/* … */` block, a YAML opaque span). Every
  backend reports the inapplicable case as **`Unsupported`** — never `Illegal` (which means a rule
  was broken) and never `NotFound` (the node is perfectly addressable; `Delete` and `Replace` both
  reach it). Enforced across all three formats by `tests/format_parity.rs`.
- **The failure variant is part of the behavior, not an implementation detail** (F8). A host
  branches on it: `Fragment` keeps the inline editor open so the text can be retyped,
  `Collision` opens a prompt, and `NotFound`/`Illegal`/`Unsupported` just report and stop. So
  the same situation must yield the same variant in every format, or the identical typo behaves
  differently depending only on the file's extension. Two rules follow, both pinned by
  `tests/format_parity.rs`: **malformed fragment text is always `Fragment`**, never `Illegal`
  (a lenient lexer that lets the bad text through to the document-level backstop turns one into
  the other — the reason JSON's lexer marks an unterminated string as an error token); and **the
  Root is `Unsupported`, not `NotFound`** — it is not missing, it is undeletable.
- **What opens can be retyped, and what is refused is refused everywhere.** Load and `Replace` go
  through the same parser. A YAML value that is not YAML (`msg: Error: not found`, `"x" y`, `a: - b`,
  an unclosed quote or bracket) is refused in both, with a message asking for quotes; read on, it
  would lose everything after its first scalar.

---

## 9. Terminology

Use **Node** (recursive), never "Entry" (which is wenv's flat, line-based term and is a rename bug in
confy). Node subtypes: **Root**, **Branch node**, **Leaf node**, **Scalar**, **Comment**. The
operation toggling a live Node ↔ Comment is **Remark** (`r`). See `glossary.md` for the full glossary.
