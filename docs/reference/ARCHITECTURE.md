# Architecture — workspace shape, module map, and dependency surface

Where the code lives: which crate owns what, which side of the core/host seam a responsibility
sits on, every module in the tree, and what the third-party surface is. Behavior contracts live
in the sibling reference documents ([`README.md`](README.md) indexes them); this file answers
*where does this code live* and *what does it depend on*. The commands and the release process
are in [`development.md`](development.md); the review gate that enforces the invariants in
[§Invariants](#invariants) is a repo rule in [`../../AGENTS.md`](../../AGENTS.md).

## Workspace shape

The shape in one paragraph: a **headless, filesystem-free core** (`confy-core`) owns the
document model and all editor state; every host — TUI, web, Tauri desktop/Android, VS Code —
drives it through one command channel (`Session::dispatch(Intent) -> SessionSnapshot`) and owns
only its own I/O and presentation. Three concrete backends (TOML via `taplo`, JSON/JSONC and a
YAML subset via hand-rolled lossless parsers) sit behind one `ConfigDocument` trait, all on
`rowan` green trees, all atomic-commit, so an untouched file round-trips byte-identically.

Cargo **workspace** (the extraction design record is
[`../spec/2026-06-17-headless-core-port.md`](../spec/2026-06-17-headless-core-port.md)):
`confy-core` is the headless model crate; `confy-tui`
is the ratatui TUI + CLI binary (`confy`) that depends on it and re-exports `model` so its UI
modules keep their `crate::model::…` paths. `confy-ffi` is the WASM wrapper (Web UI); `confy-tauri`
is the Tauri v2 shell over that same web UI — desktop (macOS/Windows) and, since Mobile M1,
Android — adding only native file I/O. `tauri-plugin-confy-picker` is a small first-party mobile
plugin `confy-tauri` depends on for the one Android gap stock Tauri plugins don't cover (see
below).

## Invariants

Two properties this layout exists to protect; breaking either fails review.

1. **`confy-core` is filesystem-free at runtime** — no `fs`/`process`/`env`/`tempfile`, no
   terminal deps; the sole constructor is `from_str`/`AnyDocument::from_str_as`, and
   `crates/confy-core/tests/no_fs_gate.rs` enforces it. The host owns all file I/O
   (`confy_tui::load_document` / `write_document`, which also handle the UTF-8 BOM and the atomic
   temp-file rename — see [§Host file I/O](#host-file-io)).
2. **Every mutation is atomic and semantically validated before commit** — edited on a
   `clone_for_update` copy, committed only on success, so a failure leaves the document
   untouched.

## Module map

```
i18n/                     translation catalogs — root i18n/en.json (canonical, en-fallback
                          source) + i18n/zh-TW.json; flat core.*/tui.*/web.* keys, embedded in
                          confy-core via include_str! and imported directly by web/i18n.ts
                          (esbuild bundles JSON)

crates/confy-core/src/   headless core — pure, no terminal/UI/`tempfile` runtime deps
  lib.rs           `pub mod model; pub mod schema; pub mod session;`
  model/
    mod.rs         re-exports
    text_range.rs  TextRange (byte-offset spans for source ranges) shared by rowan projections
    blank_lines.rs the one format-neutral trailing-blank-run text splice
                   (measure/count_after/splice), shared by all three backends'
                   SetTrailingBlankLines
    cuts.rs        the text half of a batch delete: remove a set of byte ranges in one pass
    block_splice.rs splice_spans: the format-agnostic multi-span text splice a **Block** commit
                   runs — later spans cut in reverse document order, the replacement text
                   inserted at the first, then committed as one `Replace { path: [] }`;
                   without_added_break takes off the line break an editor added
    line_ends.rs   keeps Windows line ends in a file that has only those, for all three backends
    kind_label.rs  align_options: the one `"<name>  <sample>"` picker-label format, name column
                   padded in display cells (unicode-width, so a translated CJK name still lines
                   up). Used by all three backends' kind_options AND the datetime type picker
    node.rs        Seg, ScalarType, Format, NodeKind, Node, NodeTree (+ node_at lookup)
    slot.rs        where a `Move` lands once its sources are deleted
    document.rs    ConfigDocument trait (+ to_value), DocFormat, Mutation, Target, OnCollision, ConvertAbort, errors
    value.rs       format-neutral Value/Item tree for conversion (has_null/has_datetime)
    convert.rs     document-level conversion: tree_to_value walk (+ tree_to_value_lenient, the
                   opaque-skipping variant schema validation lowers through) + per-format scalar
                   decoders + default-style renderers + loss policy
    any_doc.rs     AnyDocument enum: per-format dispatch + detect_format/from_str_as/set_filename (TOML/JSON/YAML)
    cst_doc.rs     CstDocument holding the taplo/rowan tree: from_str (sole headless ctor) / serialize / apply (atomic commit) / set_filename
    toml_parse.rs  the way in to taplo's parser: also reads the number-like keys (`0.0`) and the
                   `0E2` it refuses
    cst_project.rs CST → NodeTree projection (comments as real nodes; golden tests)
    cst_edit/      rowan splice helpers, split by Mutation family (Task 15, 2026-08-11 audit
                   remediation) — mod.rs (dispatch + the path→element walk index),
                   move_paste.rs (Insert/Move), replace_delete.rs (Replace/Delete/Remark/
                   EditComment/InsertComment + table/section/member-span machinery),
                   rename.rs (Rename), convert.rs (ConvertKind), dotted_table.rs (synthetic
                   `[T/D]` table helpers), aot_group.rs (`[[array-of-tables]]` group spans),
                   tree_nav.rs (shared projected-tree/CST-index navigation), escape.rs
                   (basic-string escape helpers), keys.rs (the one place a TOML key is
                   written, quoting what the parser would refuse), check_keys.rs (refuses a
                   key defined twice, on open and after every edit), spans.rs (node_text_spans: the byte ranges a
                   Node's Block owns — table/AoT member spans, EOL comment and trailing blank
                   run included, a preceding standalone Comment excluded)
    json/
      mod.rs       re-exports for the JSON/JSONC backend
      syntax.rs    SyntaxKind enum + rowan Language impl (hand-rolled JSON token/node kinds)
      parse.rs     lossless lexer + recursive-descent parser → rowan GreenTree (JSONC-aware)
      doc.rs       JsonDocument: from_str/serialize/apply (atomic commit + validate_semantics)
      project.rs   GreenTree → NodeTree projection (// comments as real nodes; golden tests)
      edit/        rowan splice helpers, split by construct (F6, 2026-09-09) — mod.rs
                   (atomic dispatch + validate_semantics), resolve.rs (path→Target +
                   fragment serialization), fragment.rs (fragment parsing/adaptation +
                   trailing-comment extraction), container.rs (destination OBJECT/ARRAY
                   lookup, item read-back, one-line rebuild + indent detection), rows.rs (row
                   edits over several lines, in place),
                   replace_delete.rs (Replace/Delete/DeleteMany), insert.rs (Insert/Move),
                   mutations.rs (Rename/Remark/EditComment/InsertComment/
                   SetTrailingComment/SetTrailingBlankLines + extent helpers),
                   convert.rs (ConvertKind: Inline↔Multiline, float Plain↔Exponent),
                   spans.rs (node_text_spans; line-extent vs flow-member trimming)
    yaml/
      mod.rs       re-exports for the YAML-subset backend
      syntax.rs    SyntaxKind enum + rowan Language impl (hand-rolled YAML token/node kinds)
      parse.rs     lossless lexer + recursive-descent parser → rowan GreenTree (subset; multi-doc reject)
      doc.rs       YamlDocument: from_str (refuses a key defined twice)/serialize/apply (atomic commit +
                   validate_semantics)
      project.rs   GreenTree → NodeTree projection (# comments real nodes; opaque read-only nodes; golden tests)
      edit/        rowan splice helpers, split by construct (Task 15, 2026-08-11 audit
                    remediation) — mod.rs (indent engine/resolver/opaque-guard re-exports +
                    atomic dispatch), block.rs (block-style map/seq Replace/Delete/Insert),
                    rows.rs (where a block's rows are, and the splice that adds or
                    removes one without touching the rest),
                    flow.rs (`{ … }`/`[ … ]` flow-collection edits), mutations.rs
                    (Rename/Remark/EditComment/InsertComment/Move/SetTrailingComment),
                    convert.rs (ConvertKind: flow/block toggle + scalar notation),
                    resolve.rs (reindent engine, path resolver, opaque guard), spans.rs
                    (node_text_spans; verbatim indentation, opaque nodes get a Block)
  session/         §5 state-machine lift (Slice 4) — the complete headless Session, split
                   further across single-purpose files (Task 15, 2026-08-11 audit remediation)
    mod.rs         re-exports
    host.rs        Host trait (edit_text callback) + EditTextOutcome
    i18n.rs        Lang enum + tr/tr_args catalog lookup (include_str!'d i18n/*.json, en-fallback)
    intent.rs      Intent enum — every key-mapped action the TUI can dispatch
    notice.rs      Notice (single-slot transient message), Severity, NoticeSource, severity_of table
                   — see MESSAGES.md for the full message-system reference
    session.rs     Session struct (all CORE state + methods): visible_rows/compute_rows, navigation,
                   filter/type-filter, kind-switch, convert (no fs), edit routing,
                   escape, prompt-key dispatch, quit flow; the two span queries the hosts'
                   Raw panes bind through — `span_of(path)` (a Node's whole-member byte span,
                   comments included) and its inverse `node_at_offset(offset)` (the innermost
                   Node containing a byte offset, 2026-09-15) — plus free fns: node_type_label,
                   format_label
    clipboard.rs   cut/copy/paste + the paste collision/array-upgrade prompt sub-state-machine
    action_menu.rs core-owned Action menu: one item list + open/cursor state, read by every host
                   via `ModeView::ActionMenu` (ADR 0009) — replaces the desktop `⋮` popup, the
                   detail panel's action row, and the FAB's add-only decision
    add_picker.rs  `Mode::AddPicker`: the legal node kinds for the resolved insertion Target
                   (filtered by parent kind/format), seeding the picked kind's default literal
    datetime.rs    TOML datetime component surgery for the `K` datetime switch (ADR 0012):
                   parse_toml_datetime decomposes a literal (both separators, seconds-less
                   HH:MM, verbatim frac/offset so `.5` never becomes `.500`), retype re-renders
                   it as any of the four datetime types and reports each dropped/auto-filled
                   component. Fill policy: time → a fixed 00:00:00, offset → `Z`, and only an
                   absent date reads the (UTC) clock
    diag.rs        DiagLevel, DiagEvent (monotonic seq, kind, detail), DiagRing (bounded 256-event ring)
                   — see MESSAGES.md §4
    inline_edit.rs inline-editor buffer lifecycle (begin_inline_edit*/edit_*/edit_commit) +
                   value/rename/nudge/add-node mutation-application methods that commit through
                   it, plus `apply_document_text` — the empty-path whole-document `Replace`
                   (R20): commit-only — plus `block_text`/`apply_block_text`, the per-node
                   Block seed + splice commit (BEHAVIOR_MATRIX.md §6.3)
    schema_hint.rs nudge_scalar + format_nudged: the `←`/`→` value step (a schema `multipleOf`
                   becomes the step; bounds clamp inward to that grid), plus parse_repr /
                   format_nudged_like — the notation-aware decode/render the schema clamp
                   uses so a `0x`/`0o`/`0b` or `1_000`-grouped repr survives it
    undo_redo.rs   undo/redo
    status_fmt.rs  kind/type/format label formatting + small scalar-repr/string utilities;
                   `badge_label_note(kind, format, is_branch, scalar_type, doc)` is the one
                   source of every host's kind badge — a container's label is the outline
                   glyph, the notation goes in the note, and the `doc: DocFormat` exists so
                   YAML's `Format::Inline` reads `flow` while TOML/JSON read `inline`
                   (`datetime_note` gives the four TOML datetime types the note
                   `Format` can't: `date·odt`/`date·ldt`/`date·ldat`/`date·ltim`,
                   the TUI KIND column's own suffixes, and the `K` picker's rows
                   carry the bracketed `[D:…]` form as their second column just
                   as a table's carry `[T/D]`)
    state.rs       Mode, PendingCommit, PendingExternalEdit, EditKind, EditState, History,
                   Clipboard, PasteSlot, FilterLayer, …
    selection.rs   Selection (path-keyed multi-select + range rounds)
    search.rs      fuzzy_match / fuzzy_indices / haystack
    insertion.rs   resolve_target (pure insertion-target logic)
    type_filter.rs TypeFilter, TypeToken, layout/nav helpers
    view.rs        ViewRow (pure view row, no type_tag) +
                   Stage-2 full-state transport: SessionSnapshot (+clipboard_count), ModeView,
                   EditView, ConvertView, KindOptionView, PromptView, ExternalEdit/ExternalEditKind,
                   TypeFilterView/TypeFilterRow/TypeFilterCellView (the WASM wire contract)
    dispatch.rs    Stage-2 command channel: Session::dispatch(Intent) -> SessionSnapshot
                   (mode-dependent Intent→method routing; the only entry point the Web UI uses)
  schema/          JSON Schema detection/validation/constrained-editing: mod.rs (re-exports),
                   types.rs (SchemaSource/SchemaState/SchemaStatus/Violation/EditHint),
                   hints.rs (per-format hint
                   detection), value_bridge.rs (Node+Value → JSON projection with a Path per
                   node), validate.rs (`jsonschema`, draft 2020-12, ADR 0002), hints_edit.rs
                   (sub-schema resolution for the constrained-value picker + `schema_info`),
                   dirty_check.rs (per-mutation "does this path carry a constraint" skip)
crates/confy-core/benches/perf.rs   the `cargo bench -p confy-core` harness (no criterion;
                          plain `main()` + medians, `--nodes N` for a synthetic document)
crates/confy-core/tests/  29 integration suites + fixtures/. The gates named in the port design
                          record: no_fs_gate.rs (§7), serde_roundtrip.rs (§7 #3),
                          session_headless.rs (§7 #4 scripted Session tests, #5 fake-Host
                          `$EDITOR` flow, + dispatch() tests). Round-trip/byte-fidelity:
                          roundtrip.rs (incl. the multiline-array layout rules),
                          roundtrip_json.rs, roundtrip_yaml.rs, roundtrip_proptest.rs,
                          yaml_scratch.rs, toml_groups.rs (sub-tables of `[[…]]`
                          entries), yaml_values.rs (what a value reads as, and what is
                          refused), yaml_styles.rs (a string style switch keeps the
                          value), yaml_rows.rs (exact text after a YAML row edit),
                          edit_locality.rs (random edits touch only their own row, all
                          formats), key_repr.rs, hostile_input.rs (nesting cap),
                          insert_after_trailing_comment.rs,
                          external_edit_clears_trailing_comment.rs. Cross-format:
                          format_parity.rs (one behavior, three backends — 9 behaviors incl.
                          Remark's own-line rule and the `MutateError` variant taxonomy).
                          Session/schema/notice:
                          schema_headless.rs, session_schema_fetch_request.rs, session_notice.rs,
                          session_snapshot_notice.rs, prompt_question.rs, modal_lock.rs (every
                          guarded method no-ops + sets status while the clipboard is armed,
                          ADR 0005 §5), block_edit_identity.rs (unmodified Block buffer
                          byte-identity sweep over every fixture × node), block_edit_parity.rs
                          (the Block editor's cross-format matrix — 34 cases over 9 node shapes
                          x 3 formats, plus the re-anchor's linear-cost regression test).
                          Unit tests also live in-tree next to the code they cover:
                          model/cst_edit/tests.rs, model/json/edit/tests.rs,
                          model/yaml/edit/tests.rs (and
                          crates/confy-tui/src/tui/tests.rs for the TUI).

crates/confy-ffi/         Stage-2 WASM wrapper over confy-core (wasm-bindgen + serde-wasm-bindgen)
  src/lib.rs     ConfySession: from_text/dispatch/snapshot/serialize/visible_rows/kind_options
                 (the JS-facing handle; serde-wasm-bindgen marshals Intent/SessionSnapshot)
  functional_smoke.mjs     node verification of the Intent→snapshot contract (176 checks)
  (build: `wasm-pack build --target web`; getrandom wasm_js for the ahash-via-taplo chain)

web/                       TypeScript integration + **web-native** UI (see WEBUI.md) — a
                           pointer-first port of `design_index_model.html`, Session-driven
  types.ts       hand-written mirror of the confy-core serde contract (Intent/SessionSnapshot/…)
  confy.ts       typed wrapper around the wasm ConfySession (load + Session class; `kindOptions`)
  fs.ts          File System Access API open/save-in-place + download fallback + `fetchUrlFile`
                 (open a remote config; `?url=` deep-link & "Open from URL") — host-owned I/O
  menu.ts        Tauri native File/Edit/View/Help menu bar (`window.__TAURI__.menu`;
                 `isTauri()` no-op on the pure web build) — see TAURI.md §Desktop menu (Tauri)
  render.ts      pure `SessionSnapshot → DOM` tree: web-native row anatomy (drag grip, rotating
                 caret, key/`—`/value value-type-colored, item count, **kind badge** =
                 label+notation note+chevron, comment/trailing, hover ＋/⋮ actions). A
                 container's badge label is an **outline glyph** (`{}` every table/map
                 notation, `[]` every array/sequence one) with the notation in the note
                 (`{}·scope`, `[]·multi`, `[]·AoT`, YAML `·block`/`·flow`); scalars keep
                 short words (`str·"…"`, `int·0x`). The kind as a *word* lives only where
                 there is room for one — the badge's hover title (`ui.ts`) and the panel's
                 Kind field — via `kind-labels.ts`'s `kindWord`. `escapeAttr` for `data-path`
  highlight.ts   fuzzy-filter match marks: `highlightHtml(text, needle)` → escaped HTML with
                 `<mark class="fz">` runs (coalesced, char-indexed via `Array.from`). Web mirror
                 of the TUI's `highlight_spans`, driven by the SAME matcher — the wasm free export
                 `fuzzy_indices`, injected by confy.ts's `load()` via `setFuzzyMatcher` so
                 render.ts stays wasm-free and node-bundleable. Used by render.ts + touch/render.ts
  i18n.ts        catalog wrapper: t()/tArgs() over ../i18n/*.json, en-fallback chain,
                 getLang()/setLang() persisted in localStorage["confy-lang"]
  diag.ts        the `?diag=1` console drain, shared by BOTH orchestrators:
                 `drainDiagIfEnabled(session)` per render + `resetDiagCursor()` at each
                 host's session swap. One module because the copy that lived in ui.ts
                 made the trace desktop-only (F15)
  select.ts      pure pointer-selection logic → `SetSelection`/`SetCursor`: plain/⇧-range/
                 ⌘-toggle clicks (segmented additive range via an anchor+base snapshot) + marquee
  dnd.ts         HTML5 grip drag-reparent → `MoveSelectionTo {sources,slot,cut}`: the destination is
                 core's `pointerSlot(path,relY)` verbatim (`Into` outline / `After` `#dropLine`),
                 resolved by the same `slot_target` a keyboard Paste uses — no host-side
                 parent/index or band threshold (ADR 0010); self-subtree drop rejected
  slot-line.ts   the two shared rules for an insertion line's placement, used by the web
                 drag/armed cues and touch's `.reorder-line`. `slotLineIndentPx()` owns the
                 indent: `After(<expanded branch>)` inserts as its first child, so the line
                 sits one `--indent` step deeper (as the TUI draws it). `documentEdgeLine()`
                 owns the two **document-edge** slots — the Root is never a row (ADR 0013), so
                 they borrow a row edge: `After([])` (document top) the first row's top edge,
                 `Into([])` (append at the document end) the last row's bottom edge
  panel.ts       shared node detail/edit panel (`panelHTML`/`wirePanel`) — one module rendering
                 the desktop Detail aside AND the touch edit sheet identically (locked field order
                 Key/Value/Trailing comment/Kind/Path/Children/Sign/Blank after); a panel input's Enter/Escape
                 keydown `stopPropagation()`s so a synchronously-opened confirm prompt or the host's
                 global key handler doesn't re-read the same bubbling event
  prompt.ts      shared `Mode::Prompt` y/n(/o/r) answer buttons (`promptButtonsHTML`/
                 `promptQuestion`/`bindPromptClicks`) — desktop renders them in `#overlay`, touch in
                 a `.prompt-sheet`; both answer via the same `PromptKey` intent
  breadcrumb.ts  VS Code-style breadcrumb bar + mini-tree picker: segment click →
                 RevealPath ("Reveal": expand ancestors + set cursor + select, then
                 ui.ts center-scrolls the row; filter-hidden targets keep cursor +
                 report on status); `›` separator click (incl. trailing one) opens a
                 lazy mini document tree (ffi children(path)), row click → same
                 Reveal; popup state is ephemeral
  ui.ts          orchestrator: holds the latest snapshot, renders via render.ts + the modal
                 surfaces (detail aside, native search box, `#tfPop` type-filter grid, `#convDlg`
                 convert dialog, `#overlay` for Help/Prompt/KindSwitch only), Tree|Raw view|Raw
                 write (`rawState`; ONE `<textarea id="rawEdit">` for both Raw states —
                 `readonly` in view, writable at the empty path — plus the `#rawControls`
                 crumbs-row band of two same-size controls (the primary action, labelled
                 Edit in Raw view and Apply in Raw write, plus Cancel),
                 `docs/spec/2026-09-11-raw-write-mode-design.md`),
                 keyboard→Intent map (mirrors tui/keys.rs),
                 theme toggle, FS open/save, `#url-modal` Open-from-URL, external-edit modal,
                 paste-mode cursor target. Touch's `app.ts` mirrors this plus its own keyboard
                 `scrollFocusIntoView()` (minimal-scroll the tree pane to follow the cursor / the
                 paste-mode `.reorder-line`/`.drop-into` row past a viewport edge — `render()`
                 otherwise restores `scrollTop` verbatim across every re-render)
  toolbar-fold.ts shared header/filter-row "⋯ More" fold registry (`foldedEntries`/
                 `ToolbarEntry`), used identically by `ui.ts` and `touch/app.ts` — button
                 inventory, fold breakpoints, and per-host trimming are in **CHROME.md**
  host-io.ts     host-side I/O + theme flows shared by the two orchestrators (open/save/
                 open-from-URL/theme), so `ui.ts` and `touch/app.ts` don't fork them
  unsaved.ts     the in-page confirmation (`askConfirm`) and the close/reload guard
  key-intent.ts  pure "which Intent does this (mode, key) pair mean" resolution — the single
                 keymap source both orchestrators dispatch through (KEYMAP.md is its SSOT doc)
  mode.ts        shared `modeTag()` helper over the `ModeView` union
  path-utils.ts  shared path helpers (pathEq/parentOf/siblingIndex)
  text-offset.ts pure/DOM-free offset conversion, both directions: `byteToCodeUnit(text,
                 byteOffset)` turns core's UTF-8 byte `text_range` offsets into JS UTF-16
                 code-unit offsets (what the Raw pane's breadcrumb jump feeds
                 `setSelectionRange`, R14–R17), and `codeUnitToByte(text, codeUnit)` inverts it
                 for the caret → cursor direction added 2026-09-15 (`Session::node_at_offset`).
                 The path→node lookup that lived here is gone (2026-09-14): it walked
                 `outline()`, which omits Comment nodes, so a jump to a comment row was a
                 silent no-op; core answers per path now (`Session::span_of`, ffi `span_of`)
  vscode-protocol.ts  the typed host↔webview message contract (`HostToWebview`/`WebviewToHost`),
                 the ONE file both `web/vscode.ts` and the extension import — see VSCODE.md
  vscode.ts      the in-webview VS Code client: posts/receives that protocol, tracks the
                 editor theme, and routes schema reads through the extension host
  escape.ts      the one HTML escaper (`escapeHtml`/`escapeAttr`) every render module uses
  kind-labels.ts shared `ViewRow` lookups/predicates (value-hue labels, row-anatomy helpers,
                 `kindWord` — the kind as a word for the two surfaces with room for one,
                 correcting core's notation-named `type_label` "inline" back to `table`)
  samples.ts     built-in demo doc + sample-mode state (shared backbone tree + per-format
                 showcase branch); `schema-sample.json` is its `$schema` target
  help-content.ts shared Help/About/KIND-legend body for the Help overlay (all web hosts)
  convert-dialog.ts shared Save/Convert dialog, rendered identically desktop + touch
  typefilter.ts  shared `f` type-filter facet grid (same markup/wiring on both hosts)
  fab.ts         shared floating "actions / paste" button (FAB) behavior + markup
  action-menu-items.ts / add-picker-items.ts  shared item rendering for `Mode::ActionMenu` /
                 `Mode::AddPicker`, so the desktop popup and the touch sheet stay identical
  privacy.html   the PWA/store privacy page (also `docs/reference/PRIVACY.md`); manifest.webmanifest +
                 icons/ are the installable-app manifest and its icon set
  run-tests.mjs / *.spec.mjs  the plain-Node spec harness (`npm test`) and its 40 suites
  entry-desktop.js / entry-touch.js / register-sw.js / sw.js  the per-entry boot scripts
                 (pointer-based desktop↔touch router; https-only service-worker registration)
                 plus the service worker itself (offline app-shell cache). **External
                 files, never inline `<script>`** — the Tauri shell's CSP forbids inline script;
                 new ones must be added to `assemble-dist.mjs`'s copy list (TAURI.md §CSP)
  touch/         the touch host: app.ts (orchestrator), render.ts (row tree), style.css —
                 a separate UI over the SAME Session, sharing the modules marked shared above
  index.html / touch.html / style.css (design `<style>` **verbatim** + a fenced app-only
                 appendix; dark+light
                 via :root[data-theme]; header/filter-row button layout — see CHROME.md) /
                 build.mjs (esbuild) / assemble-dist.mjs (the runtime-only web/dist file list,
                 run by build.mjs) / serve.mjs / cf-build.sh
                 (Cloudflare Workers Builds build command → runtime-only web/dist; deployed with
                 root `wrangler.toml` to confy.turkeyang.net — see WEBUI.md §Deployment)

crates/confy-tui/src/    ratatui TUI + CLI; depends on confy-core, `pub use confy_core::model`
  main.rs          bin `confy`: parse args, load via load_document, run TUI
  lib.rs           `pub use confy_core::model;` + `pub mod cli; pub mod tui;` + the host fs boundary:
                   `load_document` (read → strip UTF-8 BOM → from_str_as → set_filename, returns
                   `LoadedDocument { doc, bom, text }`) and `write_document` (BOM re-emit + atomic
                   temp-file + rename, preserving the destination's Unix mode)
  cli.rs           clap args: default `confy <file> [--format]` (TUI) + `confy convert <in> <out>` subcommand
                   + `--lang <code>` (session-only language override)
  config.rs        host-owned config file I/O: load_config/save_config for
                   `~/.config/confy/config.toml` (`%APPDATA%\confy\config.toml` on Windows);
                   `lang = "…"` today, missing/unparsable file ⇒ defaults, never an error
  tui/
    mod.rs         re-exports; run() entry point + event loop (run_event_loop)
    app.rs         App = thin Host wrapper: `pub session: Session` + 7 HOST-only fields
                   (rows/source_path/bom/disk_text/detail_scroll/help_scroll/table_offset); App::save = serialize → write_document,
                   asking first (`SaveConflict`) when another program changed the file (`changed_on_disk`)
    state.rs       thin re-export of confy_core::session::state
    input.rs       what a key does in each mode (handle_key → KeyOutcome); needs no terminal
    keys.rs        KeyAction mapping + help text
    insertion.rs   thin re-export of confy_core::session::insertion
    selection.rs   thin re-export of confy_core::session::selection
    search.rs      thin re-export of confy_core::session::search
    type_filter.rs thin re-export of confy_core::session::type_filter
    editor.rs      $EDITOR integration (external edit for nested array/table)
    schema_io.rs   host-side schema-source resolution: a local hint resolves against the open
                   file's directory (a regular file, at most 10 MB); a URL hint fetches over a
                   blocking HTTP client (the one networking capability the schema feature adds
                   to this crate). `SchemaLoader` runs both on a thread, so the event loop keeps
                   drawing and taking keys; a failure is reported once per source
    ui.rs          ratatui rendering: title bar + NAME/TYPE/VALUE column header + tree Table;
                   popup rendering itself was split out into the overlay_*.rs siblings below
                   (Task 10, 2026-08-11 audit remediation — pure code motion)
    overlay_action_menu.rs  the Action menu popup (`Mode::ActionMenu`, ADR 0009)
    overlay_add_picker.rs   the `a` Add-type picker popup (`Mode::AddPicker`)
    overlay_convert.rs      the `C` convert-document popup
    overlay_detail.rs       the `i` Detail popup (+ appended Schema: violations section)
    overlay_diag.rs         the `~` read-only diag ring overlay
    overlay_help.rs         the `?` Help | About popup
    overlay_kind_switch.rs  the `K` kind-switch popup
    overlay_lang_picker.rs  the `l` language-picker popup
    overlay_schema_enum.rs  the schema-constrained enum/const picker (reuses `K`'s popup shape)
    overlay_type_filter.rs  the `f` type-filter facet popup
crates/confy-tui/tests/   convert_cli.rs (`confy convert` happy/lossy/abort/overwrite-guard paths,
                          source-unchanged), open_url_cli.rs, schema_io.rs

crates/confy-tauri/       desktop + Android app shell (Tauri v2) over the web UI — **native file
                          I/O only** (the native menu bar, recent-files, and Android
                          picker/file-association mechanics are in **`TAURI.md`**)
  src/lib.rs     `confy_tauri_lib` — the real crate body (mobile needs a `#[cfg_attr(mobile,
                 tauri::mobile_entry_point)] pub fn run()` in a `[lib]`, not `main.rs`): Tauri
                 builder + `tauri_plugin_fs`/`tauri_plugin_dialog` + 2 custom
                 `#[tauri::command]`s — `startup_file` (desktop CLI-arg open) and `opened_urls`
                 (Android cold-start "Open with" drain; a warm app instead gets an `"opened"`
                 window event). Editing stays in the in-webview wasm Session (dispatch is sync;
                 not moved over IPC) — Rust owns only real open/save/read/write. Real open/save
                 on desktop goes through `tauri_plugin_dialog`/`tauri_plugin_fs` directly (no
                 custom command needed, unlike the pre-M1 5-command design); Android's
                 write-in-place picker instead routes through `tauri-plugin-confy-picker`
                 (below) since stock `tauri-plugin-dialog`'s Android `open()` uses
                 `ACTION_GET_CONTENT`, which never grants write access (a confirmed, unresolved
                 upstream gap as of `tauri-plugin-dialog` 2.7.1).
  src/main.rs    thin bin `confy-desktop`, just calls `confy_tauri_lib::run()`.
  tauri.conf.json  frontendDist=../../web/dist, beforeBuildCommand=cf-build.sh (via git toplevel),
                   bundle targets ["dmg"], identifier net.turkeyang.confy.
                   `dragDropEnabled: false` on the main window is REQUIRED: Tauri v2
                   defaults it to `true`, and that OS-level file-drop handler swallows every
                   drag session before the webview sees it, killing `web/dnd.ts`'s HTML5
                   grip-drag (greyed rows + forbidden cursor, no `dragover`/`drop`) on
                   Windows and macOS alike. The app uses no native file drops, so leave it
                   off — re-enabling it regresses desktop node drag-and-drop.
                   `security.csp` is set (not Tauri's `null` default); it forbids inline
                   `<script>`, so every HTML entry's boot script must stay an external file
                   — see `docs/reference/TAURI.md §Content Security Policy`.
  tauri.windows.conf.json  Windows platform override (Tauri v2 auto-merge): empty
                   before-commands (bash/git rev-parse don't run under the Windows build
                   shell — build web/dist manually first) + bundle targets ["nsis"]
  tauri.android.conf.json  Android-only platform-merge override: `bundle.fileAssociations` for
                   `.toml`/`.json`/`.jsonc`/`.yaml`/`.yml` (kept out of the shared config —
                   `bundle` also governs the macOS `.dmg`, and Finder would register the
                   association there with nothing wired up to handle it). Several MIME entries
                   per extension (`text/plain` fallback, YAML's 4 near-synonym MIME strings) —
                   `.toml`/`.yaml` have no IANA-registered type, so different Android file
                   managers guess differently when resolving a file's MIME for intent matching;
                   this broadens the match without guaranteeing every one. Tauri's Android build
                   generates the intent-filter from this automatically — no manual
                   `AndroidManifest.xml` edit.
  capabilities/    default.json — core:default + dialog:default + explicit
                   `fs:allow-read-file`/`fs:allow-read-text-file`/`fs:allow-write-text-file` + scope, plus
                   `confy-picker:default` (Android only) for the custom plugin below. The
                   `**` scope covers dot-paths (`~/.config`, `.env.toml`) only because
                   `tauri.conf.json` sets `plugins.fs.requireLiteralLeadingDot: false`; the
                   plugin's default on macOS and Linux leaves them out.
  build.rs         `tauri_build::build()`; msix/ holds the Microsoft Store packaging inputs
                   (incl. the `listings/listingData-*.csv` release notes the release process
                   updates) and play/ the Google Play listing material.
  icons/           brand set (32/128/@2x png + icon.icns/.ico), regen via `cargo tauri icon`.
                   Android's launcher icon deliberately uses the plain per-density
                   `ic_launcher.png` mipmaps, **not** the adaptive-icon foreground/background
                   split `cargo tauri icon` also generates — the source PNG has zero alpha
                   transparency, so the adaptive foreground fills the entire icon with no margin
                   for a background color to show through and reads as a flat block; the
                   adaptive-icon resources are removed from `gen/android`.
  gen/android/     Tauri-generated Android Studio project (committed, generated `.gitignore`
                   already excludes build outputs/keystores). A few files are **hand-edited and
                   must be reapplied if `cargo tauri icon`/`android init` regenerates this
                   directory**: `values{,-night}/themes.xml` add
                   `android:windowOptOutEdgeToEdgeEnforcement` (targetSdk 36 forces edge-to-edge
                   by default, drawing content under the status bar otherwise); the
                   `mipmap-anydpi-v26/ic_launcher.xml` adaptive-icon definition (plus its
                   now-orphaned `drawable-v24`/`values` foreground/background resources) is
                   deleted per the icon note above.

crates/tauri-plugin-confy-picker/   first-party Tauri mobile plugin, Android-only real
                          implementation (desktop stub returns `Error::Unsupported` — desktop
                          keeps using `tauri-plugin-dialog` directly, which has no such gap)
  src/{lib,commands,desktop,mobile,error}.rs  plugin init + the two commands
                 (`pick_writable`, `create_writable`) with a mobile impl and a desktop stub;
                 guest-js/ + permissions/ + build.rs are the standard Tauri plugin scaffolding.
  src/models.rs  `PickWritableResponse { uri: Option<String>, name: Option<String> }` — **every
                 field the Kotlin side puts on its response object must be declared here**,
                 since mobile-plugin responses deserialize from the JNI/Kotlin JSON into this
                 typed Rust struct before being re-serialized back to JS; serde silently drops
                 anything undeclared (a real bug hit in M1: the Kotlin side computed `name`
                 correctly the whole time, but it never reached JS until this struct declared
                 the field).
  android/.../ConfyPickerPlugin.kt  one command, `pickWritable`: `ACTION_OPEN_DOCUMENT` +
                 `FLAG_GRANT_{READ,WRITE,PERSISTABLE_URI_PERMISSION}`, then
                 `takePersistableUriPermission` on the result so the URI survives a full app
                 restart, then queries the real display name via `ContentResolver`'s SAF
                 `DISPLAY_NAME` column (null projection — some providers, e.g. the Downloads
                 provider's `msf:` media-store-file passthrough IDs, don't honor a narrow one)
                 since `content://` URIs are opaque and don't reliably embed a filename/extension
                 for format detection.

editors/vscode/          third host shell, published to the VS Marketplace and Open VSX
                          (`wenanlin.confy-vscode`, versioned in lockstep with the app): a
                          `CustomTextEditorProvider` VS Code extension embedding `web/dist`
                          verbatim in a webview, over VS Code's own `TextDocument` (single source
                          of truth for content/dirty/undo/save/revert/hot-exit) via a shared
                          `web/vscode-protocol.ts` message contract — mechanics, the protocol
                          table, and the 0.2.1 tab-swap fix are in **`VSCODE.md`**.
                          `web/vscode-protocol.ts` is imported here as
                          `../../../web/vscode-protocol.js` (and by `web/vscode.ts` on the
                          webview side), so protocol drift is a compile error;
                          every other `web/` behavior difference is gated on `ui.ts`'s `VSHOST`
                          flag (`isVsCode()`). `media/` is a build-time copy of `web/dist`
                          (gitignored, staged by `build.mjs`) — the extension ships no web source
                          of its own. Like the web bundle, **the extension's esbuild must run from
                          a scratchpad copy**; see `editors/vscode/README.md` for the exact
                          commands.
  src/                   extension-host TypeScript + its co-located `*.test.ts`
  test-integration/      the real-VS-Code integration harness

scripts/
  sync-releases-md.sh    rewrites `docs/reference/RELEASES.md`'s four versioned rows and is
                         invoked from `release.yml`, `publish-msstore.yml`, and
                         `publish-vscode.yml`
```

## Host file I/O

**Desktop + mobile host I/O.** `web/fs.ts` detects Tauri (`window.__TAURI__`) and routes
open/save through `tauri_plugin_fs`/`tauri_plugin_dialog`'s JS bindings instead of the browser
File System Access API. The path/URI string is the durable "handle", wrapped in an object that
**conforms to the existing `FsHandle` shape** (getFile/createWritable → `invoke`), so `ui.ts`/
`touch/app.ts` (writeFile/readHandle/deriveName/convert) are unchanged regardless of platform.
`tauriStartupFile()` opens a CLI-arg file at boot (desktop only). `fs.ts::isTauriAndroid()` picks
the Android-specific forks: `pickOpenFile()` calls `plugin:confy-picker|pick_writable` instead of
`dialog.open()`, and `pickSaveFile()` calls `plugin:confy-picker|create_writable` instead of
`dialog.save()` (see the crate note above) — so `canSaveAs()` is `true` on every platform since
M2; [`TAURI.md`](TAURI.md) §Save As records why M1 had it hardcoded `false`.
`fileAssociations` + `opened_urls`/`"opened"` deliver a file picked from Android's "Open with"
chooser through the same `openTauriPath`-style read path.

`confy-core` is pure and **filesystem-free at runtime** (see [§Invariants](#invariants)); the host owns
all file I/O. `confy_tui::load_document(path, format)` reads the bytes, strips a leading UTF-8
BOM (remembered as `LoadedDocument::bom` — Windows tools write one routinely and no parser
accepts it as content), parses via `from_str_as`, and sets the path-derived display label.
`App::save` and `confy convert` write through `confy_tui::write_document`, which re-emits the
BOM and writes atomically (sibling temp file + rename, so a crash mid-write never truncates the
user's config). `detect_format(path)` is a pure extension match and stays in core.

## Build and packaging per host

A plain `cargo build -p confy-tauri --release` must add `--features custom-protocol` (embeds
`web/dist`; without it the exe loads devUrl → "localhost refused"); `cargo tauri build`/
`cargo tauri android build` enable it automatically. Build a desktop bundle with `cargo tauri
build` from `crates/confy-tauri` (the workspace `[profile.release]` uses
`opt-level 3`+`lto`+`codegen-units=1` — optimized for **runtime speed**, so the build
itself is slow; `--debug` is fast for local checks. Only the wasm leg wants a small
artifact, so `web/cf-build.sh` overrides that one build with
`CARGO_PROFILE_RELEASE_OPT_LEVEL=z`; dropping the override inflates the wasm by ~39%,
and applying `z` everywhere used to cost ~2.2x native runtime).
macOS produces `.app`/`.dmg`; **Windows must be built on a Windows host** (the
webview is WebView2; no cross-build); Android needs the SDK/NDK + `cargo tauri android build
--debug --apk` for a sideload-able debug APK (no keystore setup needed — debug builds auto-sign).
Linux is not targeted yet, nor is iOS.

## Dependency surface — `taplo` is unmaintained upstream

The maintainer stepped down in Dec 2024
([tamasfe/taplo#715](https://github.com/tamasfe/taplo/issues/715)); the repo is stalled but
not archived, no ownership transfer has happened, and `rowan =0.15.18` is exact-pinned to
match taplo's internal version. `confy`'s taplo surface is small and measurable —
`taplo::parser::parse`, called from `model/toml_parse.rs` (which works around keys and values the
parser wrongly refuses) and from `cst_edit/keys.rs` (which asks what other taplo-based tools can
read), and `taplo::syntax::*`/`taplo::rowan::*` (29 sites, last measured 2026-09-18). Neither
taplo's formatter nor its DOM is used, except by a test that compares `cst_edit/check_keys.rs`,
the TOML backend's duplicate-key check, with `Node::validate`.
Vendoring the used surface
(`parser/mod.rs` + `parser/macros.rs` + `syntax.rs`) is estimated at ~1,240 LOC and would
also unpin `rowan` and drop `globset`/`schemars`/`arc-swap`/`itertools`/`once_cell` from the
dependency tree. Estimate last measured **2026-09-15** (1,241 LOC exact, taplo 0.14.0);
recount before acting on it.
`tombi`, the community's suggested migration target, is **not** currently a
usable dependency (its crates.io entry is a reserved placeholder; sub-crates unpublished).
The **decision** built on this measurement — do not migrate now, with `rust-ci.yml`'s
`cargo audit` step as the trigger and vendoring the above surface as the pre-planned
contingency — is one *Watching* entry in
[`../plan/BACKLOG.md`](../plan/BACKLOG.md), the single
home for deferred dependency decisions. This section describes the code; the backlog carries
what to do and when.
